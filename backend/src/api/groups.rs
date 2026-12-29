use axum::{
    extract::{Path, State, Json},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, put},
    Router,
};
use std::sync::Arc;

use crate::database::{models::*, queries::*};
use crate::AppState;

pub fn group_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(list_groups_handler).post(create_group_handler))
        .route("/:id", put(update_group_handler).delete(delete_group_handler))
        .route("/:id/cameras", get(list_group_cameras_handler).post(add_camera_to_group_handler))
}

async fn list_groups_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match list_groups(&state.pool).await {
        Ok(groups) => (StatusCode::OK, Json(ApiResponse::success(groups))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

async fn create_group_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateGroupRequest>,
) -> impl IntoResponse {
    if req.group_name.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(ApiResponse::<()>::error("Group name cannot be empty"))).into_response();
    }

    match create_group(&state.pool, &req).await {
        Ok(group) => (StatusCode::CREATED, Json(ApiResponse::success_with_message(group, "Group created"))).into_response(),
        Err(e) => {
            let err_str = e.to_string();
            if err_str.contains("UNIQUE") {
                (StatusCode::CONFLICT, Json(ApiResponse::<()>::error("Group name already exists"))).into_response()
            } else {
                (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&err_str))).into_response()
            }
        }
    }
}

async fn update_group_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateGroupRequest>,
) -> impl IntoResponse {
    if let Some(ref name) = req.group_name {
        if name.trim().is_empty() {
            return (StatusCode::BAD_REQUEST, Json(ApiResponse::<()>::error("Group name cannot be empty"))).into_response();
        }
    }
    match update_group(&state.pool, &id, &req).await {
        Ok(Some(group)) => (StatusCode::OK, Json(ApiResponse::success(group))).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Group not found"))).into_response(),
        Err(e) => {
            let err_str = e.to_string();
            if err_str.contains("UNIQUE") {
                (StatusCode::CONFLICT, Json(ApiResponse::<()>::error("Group name already exists"))).into_response()
            } else {
                (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&err_str))).into_response()
            }
        }
    }
}

async fn delete_group_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match delete_group(&state.pool, &id).await {
        Ok(true) => (StatusCode::OK, Json(ApiResponse::<()>::message("Group deleted, cameras moved to ungrouped"))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Group not found"))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

async fn list_group_cameras_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match list_cameras_by_group(&state.pool, &id).await {
        Ok(cameras) => {
            let responses: Vec<CameraResponse> = cameras.into_iter()
                .map(|cam| CameraResponse::from_camera(cam, None, None))
                .collect();
            (StatusCode::OK, Json(ApiResponse::success(responses))).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

#[derive(serde::Deserialize)]
pub struct AddCameraToGroupRequest {
    pub camera_id: String,
}

async fn add_camera_to_group_handler(
    Path(group_id): Path<String>,
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddCameraToGroupRequest>,
) -> impl IntoResponse {
    match get_group(&state.pool, &group_id).await {
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Group not found"))).into_response();
        }
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response();
        }
        Ok(Some(_)) => {}
    }
    match get_camera(&state.pool, &req.camera_id).await {
        Ok(None) => {
            return (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera not found"))).into_response();
        }
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response();
        }
        Ok(Some(_)) => {}
    }
    match move_camera_to_group(&state.pool, &req.camera_id, Some(&group_id)).await {
        Ok(_) => (StatusCode::OK, Json(ApiResponse::<()>::message("Camera added to group"))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}
