use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use std::sync::Arc;

use crate::database::models::ApiResponse;
use crate::nvr::{
    list_all_profiles, CreateChannelRequest, CreateNvrRequest, DiscoverChannelsRequest,
    ImportNvrRequest, TestNvrConfigRequest, UpdateChannelRequest, UpdateNvrRequest,
};
use crate::security::verify_api_auth;
use crate::AppState;

async fn nvr_auth_middleware(
    headers: HeaderMap,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    if !verify_api_auth(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ApiResponse::<()>::error(
                "Unauthorized: invalid or missing API token",
            )),
        )
            .into_response();
    }
    next.run(request).await
}

pub fn nvr_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(list_nvrs_handler).post(create_nvr_handler))
        .route("/profiles", get(list_profiles_handler))
        .route("/import", post(import_nvrs_handler))
        .route("/test-config", post(test_nvr_config_handler))
        .route(
            "/:id",
            get(get_nvr_handler)
                .put(update_nvr_handler)
                .delete(delete_nvr_handler),
        )
        .route("/:id/test", post(test_nvr_handler))
        .route("/:id/discover-channels", post(discover_channels_handler))
        .route(
            "/:id/channels",
            get(list_nvr_channels_handler).post(create_nvr_channel_handler),
        )
        .layer(middleware::from_fn(nvr_auth_middleware))
}

pub fn channel_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/duplicates", get(find_duplicates_handler))
        .route(
            "/:id",
            put(update_channel_handler).delete(delete_channel_handler),
        )
        .route("/:id/test", post(test_channel_handler))
        .route("/:id/connect", post(connect_channel_handler))
        .route("/:id/disconnect", post(disconnect_channel_handler))
        .layer(middleware::from_fn(nvr_auth_middleware))
}

async fn list_profiles_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(ApiResponse::success(list_all_profiles())),
    )
        .into_response()
}

async fn list_nvrs_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.nvr_manager.list_nvrs().await {
        Ok(nvrs) => (StatusCode::OK, Json(ApiResponse::success(nvrs))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn get_nvr_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.get_nvr(&id).await {
        Ok(Some(nvr)) => (StatusCode::OK, Json(ApiResponse::success(nvr))).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<()>::error("NVR not found")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn create_nvr_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateNvrRequest>,
) -> impl IntoResponse {
    match state.nvr_manager.create_nvr(&req).await {
        Ok(nvr) => (
            StatusCode::CREATED,
            Json(ApiResponse::success_with_message(
                nvr,
                "NVR registered successfully",
            )),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn update_nvr_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateNvrRequest>,
) -> impl IntoResponse {
    match state.nvr_manager.update_nvr(&id, &req).await {
        Ok(Some(nvr)) => (StatusCode::OK, Json(ApiResponse::success(nvr))).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<()>::error("NVR not found")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn delete_nvr_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.delete_nvr(&id).await {
        Ok(true) => (StatusCode::OK, Json(ApiResponse::message("NVR deleted"))).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<()>::error("NVR not found")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn import_nvrs_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ImportNvrRequest>,
) -> impl IntoResponse {
    match state.nvr_manager.import_nvrs(&req).await {
        Ok(nvrs) => (
            StatusCode::CREATED,
            Json(ApiResponse::success_with_message(
                nvrs,
                "NVRs imported successfully",
            )),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn test_nvr_config_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TestNvrConfigRequest>,
) -> impl IntoResponse {
    match state.nvr_manager.test_nvr_config(&req).await {
        Ok(res) => (StatusCode::OK, Json(ApiResponse::success(res))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn test_nvr_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.test_nvr(&id).await {
        Ok(res) => (StatusCode::OK, Json(ApiResponse::success(res))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn discover_channels_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    req: Option<Json<DiscoverChannelsRequest>>,
) -> impl IntoResponse {
    let body = req.map(|j| j.0);
    match state
        .nvr_manager
        .discover_channels(&id, body.as_ref())
        .await
    {
        Ok(channels) => (StatusCode::OK, Json(ApiResponse::success(channels))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn list_nvr_channels_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.list_nvr_channels(&id).await {
        Ok(channels) => (StatusCode::OK, Json(ApiResponse::success(channels))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn create_nvr_channel_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateChannelRequest>,
) -> impl IntoResponse {
    match state.nvr_manager.create_channel(&id, &req).await {
        Ok(channel) => (StatusCode::CREATED, Json(ApiResponse::success(channel))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn update_channel_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateChannelRequest>,
) -> impl IntoResponse {
    match state.nvr_manager.update_channel(&id, &req).await {
        Ok(Some(ch)) => (StatusCode::OK, Json(ApiResponse::success(ch))).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<()>::error("Channel not found")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn delete_channel_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.delete_channel(&id).await {
        Ok(true) => (
            StatusCode::OK,
            Json(ApiResponse::message("Channel deleted")),
        )
            .into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::<()>::error("Channel not found")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn test_channel_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.test_channel(&id).await {
        Ok(res) => (StatusCode::OK, Json(ApiResponse::success(res))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn connect_channel_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.connect_channel(&id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(ApiResponse::message("Channel connecting")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn disconnect_channel_handler(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.nvr_manager.disconnect_channel(&id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(ApiResponse::message("Channel disconnected")),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn find_duplicates_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.nvr_manager.find_duplicate_streams().await {
        Ok(dups) => (StatusCode::OK, Json(ApiResponse::success(dups))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}
