use axum::{
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Router,
    Json,
};
use std::sync::Arc;

use crate::database::{models::*, queries::*};
use crate::AppState;

pub fn dashboard_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/stats", get(dashboard_stats_handler))
}

async fn dashboard_stats_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match get_dashboard_stats(&state.pool).await {
        Ok(stats) => (StatusCode::OK, Json(ApiResponse::success(stats))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}
