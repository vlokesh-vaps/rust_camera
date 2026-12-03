use axum::{
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Router,
    Json,
};
use std::sync::Arc;
use sysinfo::{System, Networks};

use crate::database::{models::*, queries::*};
use crate::AppState;

pub fn system_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/health", get(health_handler))
        .route("/resources", get(resources_handler))
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let db_ok = sqlx::query("SELECT 1").execute(&state.pool).await.is_ok();
    let uptime = state.start_time.elapsed().as_secs();

    let health = SystemHealth {
        status: if db_ok { "healthy".to_string() } else { "degraded".to_string() },
        uptime_seconds: uptime,
        database_ok: db_ok,
        version: env!("CARGO_PKG_VERSION").to_string(),
    };

    let status_code = if db_ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (status_code, Json(ApiResponse::success(health))).into_response()
}

async fn resources_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut sys = System::new();
    let mut networks = Networks::new_with_refreshed_list();
    sys.refresh_cpu();
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    sys.refresh_cpu();
    sys.refresh_memory();
    networks.refresh();

    let total_memory = sys.total_memory() / 1024 / 1024;
    let used_memory = sys.used_memory() / 1024 / 1024;
    let mem_pct = if total_memory > 0 {
        (used_memory as f32 / total_memory as f32) * 100.0
    } else {
        0.0
    };

    let cpu_usage = sys.global_cpu_info().cpu_usage();
    let total_cams = count_cameras(&state.pool).await.unwrap_or(0);
    let active = state.camera_manager.active_streaming_count();

    let (rx_bytes, tx_bytes) = networks.iter().fold((0u64, 0u64), |(rx, tx), (_name, net)| {
        (rx + net.received(), tx + net.transmitted())
    });

    let resources = SystemResources {
        cpu_usage_percent: cpu_usage,
        memory_total_mb: total_memory,
        memory_used_mb: used_memory,
        memory_usage_percent: mem_pct,
        network_rx_bytes: rx_bytes,
        network_tx_bytes: tx_bytes,
        active_streams: active,
        total_cameras: total_cams,
    };

    (StatusCode::OK, Json(ApiResponse::success(resources))).into_response()
}
