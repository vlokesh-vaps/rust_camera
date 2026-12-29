use axum::{
    extract::{State, Json},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::database::{models::*, queries::*};
use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GridLayoutPayload {
    pub id: String,
    pub name: String,
    pub grid_size: i64,
    pub camera_positions: Vec<GridPosition>,
    pub is_default: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveGridLayoutRequest {
    pub grid_size: i64,
    pub camera_positions: Vec<GridPosition>,
}

pub fn layout_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/default", get(get_default_layout_handler).put(save_default_layout_handler))
}

async fn get_default_layout_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match get_default_grid_layout(&state.pool).await {
        Ok(Some(layout)) => {
            let positions: Vec<GridPosition> = serde_json::from_str(&layout.camera_positions).unwrap_or_default();
            let payload = GridLayoutPayload {
                id: layout.id,
                name: layout.name,
                grid_size: layout.grid_size,
                camera_positions: positions,
                is_default: layout.is_default != 0,
            };
            (StatusCode::OK, Json(ApiResponse::success(payload))).into_response()
        }
        Ok(None) => {
            let payload = GridLayoutPayload {
                id: "default-layout-id".to_string(),
                name: "Default Wall".to_string(),
                grid_size: 4,
                camera_positions: Vec::new(),
                is_default: true,
            };
            (StatusCode::OK, Json(ApiResponse::success(payload))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}

async fn save_default_layout_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SaveGridLayoutRequest>,
) -> impl IntoResponse {
    if !(1..=256).contains(&req.grid_size) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::<()>::error("grid_size must be between 1 and 256")),
        )
            .into_response();
    }
    let positions_json = match serde_json::to_string(&req.camera_positions) {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error(&e.to_string())),
            )
                .into_response();
        }
    };

    match save_default_grid_layout(&state.pool, req.grid_size, &positions_json).await {
        Ok(layout) => {
            let positions: Vec<GridPosition> = serde_json::from_str(&layout.camera_positions).unwrap_or_default();
            let payload = GridLayoutPayload {
                id: layout.id,
                name: layout.name,
                grid_size: layout.grid_size,
                camera_positions: positions,
                is_default: layout.is_default != 0,
            };
            (StatusCode::OK, Json(ApiResponse::success(payload))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::<()>::error(&e.to_string())),
        )
            .into_response(),
    }
}
