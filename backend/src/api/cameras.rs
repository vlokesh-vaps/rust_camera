use axum::{
    extract::{Path, State, Json},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use std::sync::Arc;

use crate::database::{models::*, queries::*};
use crate::camera::test_rtsp_connection;
use crate::AppState;

pub fn camera_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(list_cameras_handler).post(create_camera_handler))
        .route("/bulk", post(bulk_create_cameras_handler))
        .route("/test-url", post(test_url_handler))
        .route("/:id", get(get_camera_handler).put(update_camera_handler).delete(delete_camera_handler))
        .route("/:id/test", post(test_camera_handler))
        .route("/:id/connect", post(connect_camera_handler))
        .route("/:id/disconnect", post(disconnect_camera_handler))
        .route("/:id/status", get(camera_status_handler))
}

async fn list_cameras_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match list_cameras_with_details(&state.pool).await {
        Ok(rows) => {
            let responses: Vec<CameraResponse> = rows
                .into_iter()
                .map(|r| {
                    let status = r.connection_status.as_deref().map(|conn| CameraStatusInfo {
                        connection_status: ConnectionStatus::from(conn),
                        stream_status: StreamStatus::from(r.stream_status.as_deref().unwrap_or("stopped")),
                        last_connected_at: r.last_connected_at,
                        last_error: r.last_error,
                        reconnect_count: r.reconnect_count.unwrap_or(0),
                        updated_at: r.status_updated_at.unwrap_or_default(),
                    });
                    CameraResponse {
                        id: r.id,
                        name: r.name,
                        ip_address: r.ip_address,
                        rtsp_port: r.rtsp_port,
                        rtsp_url: r.rtsp_url,
                        username: r.username,
                        has_password: r.password_encrypted.is_some(),
                        group_id: r.group_id,
                        group_name: r.group_name,
                        transport_protocol: r.transport_protocol,
                        main_stream_url: r.main_stream_url,
                        sub_stream_url: r.sub_stream_url,
                        location: r.location,
                        description: r.description,
                        enabled: r.enabled != 0,
                        nvr_id: r.nvr_id,
                        nvr_vendor: r.nvr_vendor,
                        nvr_model: r.nvr_model,
                        channel_number: r.channel_number,
                        status,
                        created_at: r.created_at,
                        updated_at: r.updated_at,
                    }
                })
                .collect();

            (StatusCode::OK, Json(ApiResponse::success(responses))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn get_camera_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match get_camera(&state.pool, &id).await {
        Ok(Some(cam)) => {
            let group_name = if let Some(ref gid) = cam.group_id {
                get_group(&state.pool, gid).await.ok().flatten().map(|g| g.group_name)
            } else {
                None
            };

            let status = get_camera_status(&state.pool, &cam.id).await
                .ok()
                .flatten()
                .map(|s| CameraStatusInfo {
                    connection_status: ConnectionStatus::from(s.connection_status.as_str()),
                    stream_status: StreamStatus::from(s.stream_status.as_str()),
                    last_connected_at: s.last_connected_at,
                    last_error: s.last_error,
                    reconnect_count: s.reconnect_count,
                    updated_at: s.updated_at,
                });

            (StatusCode::OK, Json(ApiResponse::success(CameraResponse::from_camera(cam, group_name, status)))).into_response()
        }
        Ok(None) => {
            (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera not found"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn create_camera_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateCameraRequest>,
) -> impl IntoResponse {
    if req.name.trim().is_empty() {
        return (StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error("Camera name cannot be empty"))).into_response();
    }
    if req.ip_address.trim().is_empty() {
        return (StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error("IP address cannot be empty"))).into_response();
    }
    if let Some(port) = req.rtsp_port {
        if !(1..=65535).contains(&port) {
            return (StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error("Port must be between 1 and 65535"))).into_response();
        }
    }
    if let Err(e) = crate::security::validate_stream_url_format(&req.rtsp_url) {
        return (StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string()))).into_response();
    }
    if let Some(ref main_u) = req.main_stream_url {
        if !main_u.trim().is_empty() {
            if let Err(e) = crate::security::validate_stream_url_format(main_u) {
                return (StatusCode::BAD_REQUEST,
                    Json(ApiResponse::<()>::error(&format!("Invalid main_stream_url: {}", e)))).into_response();
            }
        }
    }
    if let Some(ref sub_u) = req.sub_stream_url {
        if !sub_u.trim().is_empty() {
            if let Err(e) = crate::security::validate_stream_url_format(sub_u) {
                return (StatusCode::BAD_REQUEST,
                    Json(ApiResponse::<()>::error(&format!("Invalid sub_stream_url: {}", e)))).into_response();
            }
        }
    }

    let password_encrypted = if let Some(ref pwd) = req.password {
        if !pwd.is_empty() {
            match state.encryption.encrypt(pwd) {
                Ok(enc) => Some(enc),
                Err(e) => {
                    return (StatusCode::INTERNAL_SERVER_ERROR,
                        Json(ApiResponse::<()>::error(&format!("Encryption error: {}", e)))).into_response();
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    match create_camera(&state.pool, &req, password_encrypted).await {
        Ok(cam) => {
            let cam_id = cam.id.clone();
            let enabled = cam.enabled != 0;
            if enabled {
                let mgr = state.camera_manager.clone();
                tokio::spawn(async move {
                    let _ = mgr.connect_camera(&cam_id).await;
                });
            }
            let _ = state.ws_tx.send(WsMessage::CameraAdded { camera_id: cam.id.clone() });
            let response = CameraResponse::from_camera(cam, None, None);
            (StatusCode::CREATED, Json(ApiResponse::success_with_message(response, "Camera created successfully"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn bulk_create_cameras_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BulkImportRequest>,
) -> impl IntoResponse {
    match bulk_create_cameras(&state.pool, &req.cameras, req.overwrite_existing, &state.encryption).await {
        Ok(result) => {
            let mgr = state.camera_manager.clone();
            let ids = result.imported_camera_ids.clone();
            tokio::spawn(async move {
                for id in ids {
                    let _ = mgr.connect_camera(&id).await;
                }
            });

            for id in &result.imported_camera_ids {
                let _ = state.ws_tx.send(WsMessage::CameraAdded { camera_id: id.clone() });
            }

            (StatusCode::OK, Json(ApiResponse::success_with_message(result, "Bulk camera import completed"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn update_camera_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateCameraRequest>,
) -> impl IntoResponse {
    if let Some(ref name) = req.name {
        if name.trim().is_empty() {
            return (StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error("Camera name cannot be empty"))).into_response();
        }
    }
    if let Some(ref ip) = req.ip_address {
        if ip.trim().is_empty() {
            return (StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error("IP address cannot be empty"))).into_response();
        }
    }
    if let Some(port) = req.rtsp_port {
        if !(1..=65535).contains(&port) {
            return (StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error("Port must be between 1 and 65535"))).into_response();
        }
    }
    if let Some(ref rtsp_url) = req.rtsp_url {
        if let Err(e) = crate::security::validate_stream_url_format(rtsp_url) {
            return (StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error(&e.to_string()))).into_response();
        }
    }
    if let Some(ref main_u) = req.main_stream_url {
        if !main_u.trim().is_empty() {
            if let Err(e) = crate::security::validate_stream_url_format(main_u) {
                return (StatusCode::BAD_REQUEST,
                    Json(ApiResponse::<()>::error(&format!("Invalid main_stream_url: {}", e)))).into_response();
            }
        }
    }
    if let Some(ref sub_u) = req.sub_stream_url {
        if !sub_u.trim().is_empty() {
            if let Err(e) = crate::security::validate_stream_url_format(sub_u) {
                return (StatusCode::BAD_REQUEST,
                    Json(ApiResponse::<()>::error(&format!("Invalid sub_stream_url: {}", e)))).into_response();
            }
        }
    }

    let password_encrypted = if let Some(ref pwd) = req.password {
        if !pwd.is_empty() {
            match state.encryption.encrypt(pwd) {
                Ok(enc) => Some(Some(enc)),
                Err(e) => {
                    return (StatusCode::INTERNAL_SERVER_ERROR,
                        Json(ApiResponse::<()>::error(&format!("Encryption error: {}", e)))).into_response();
                }
            }
        } else {
            Some(None)
        }
    } else {
        None
    };

    let config_changed = req.rtsp_url.is_some()
        || req.ip_address.is_some()
        || req.rtsp_port.is_some()
        || req.username.is_some()
        || req.password.is_some()
        || req.transport_protocol.is_some()
        || req.main_stream_url.is_some()
        || req.sub_stream_url.is_some()
        || req.enabled.is_some();

    match update_camera(&state.pool, &id, &req, password_encrypted).await {
        Ok(Some(cam)) => {
            if cam.enabled == 0 {
                let _ = state.camera_manager.remove_camera(&id).await;
                let _ = update_camera_status(&state.pool, &id, "disabled", "stopped", None).await;
            } else if config_changed {
                let _ = state.camera_manager.reload_camera_config(&id).await;
            }

            (StatusCode::OK, Json(ApiResponse::success_with_message(
                CameraResponse::from_camera(cam, None, None),
                "Camera updated successfully"
            ))).into_response()
        }
        Ok(None) => {
            (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera not found"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn delete_camera_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    if let Err(e) = state.camera_manager.remove_camera(&id).await {
        tracing::warn!("Error removing camera worker for {}: {}", id, e);
    }

    match delete_camera(&state.pool, &id).await {
        Ok(true) => {
            let _ = state.ws_tx.send(WsMessage::CameraRemoved { camera_id: id.clone() });
            (StatusCode::OK, Json(ApiResponse::<()>::message("Camera deleted successfully"))).into_response()
        }
        Ok(false) => {
            (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera not found"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn test_url_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TestConnectionRequest>,
) -> impl IntoResponse {
    let result = test_rtsp_connection(&req, &state.encryption).await;
    (StatusCode::OK, Json(ApiResponse::success(result))).into_response()
}

async fn test_camera_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    body: Option<Json<TestConnectionRequest>>,
) -> impl IntoResponse {
    let req = if let Some(Json(r)) = body {
        r
    } else {
        match get_camera(&state.pool, &id).await {
            Ok(Some(cam)) => TestConnectionRequest {
                rtsp_url: cam.rtsp_url,
                username: cam.username,
                password: cam.password_encrypted.and_then(|enc| {
                    state.encryption.decrypt(&enc).ok()
                }),
                transport: Some(cam.transport_protocol),
                timeout: Some(10),
            },
            Ok(None) => {
                return (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera not found"))).into_response();
            }
            Err(e) => {
                return (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response();
            }
        }
    };

    let result = test_rtsp_connection(&req, &state.encryption).await;
    (StatusCode::OK, Json(ApiResponse::success(result))).into_response()
}

async fn connect_camera_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.camera_manager.connect_camera(&id).await {
        Ok(_) => {
            (StatusCode::OK, Json(ApiResponse::<()>::message("Camera connecting"))).into_response()
        }
        Err(e) => {
            (StatusCode::BAD_REQUEST, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn disconnect_camera_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.camera_manager.disconnect_camera(&id).await {
        Ok(_) => {
            (StatusCode::OK, Json(ApiResponse::<()>::message("Camera disconnected"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}

async fn camera_status_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match get_camera_status(&state.pool, &id).await {
        Ok(Some(s)) => {
            let info = CameraStatusInfo {
                connection_status: ConnectionStatus::from(s.connection_status.as_str()),
                stream_status: StreamStatus::from(s.stream_status.as_str()),
                last_connected_at: s.last_connected_at,
                last_error: s.last_error,
                reconnect_count: s.reconnect_count,
                updated_at: s.updated_at,
            };
            (StatusCode::OK, Json(ApiResponse::success(info))).into_response()
        }
        Ok(None) => {
            (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera status not found"))).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response()
        }
    }
}
