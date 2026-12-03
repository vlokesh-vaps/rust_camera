use sysinfo::{System, Networks};
use std::sync::Arc;
use tokio::time::{interval, Duration};
use tracing::{info, warn};

use crate::database::{models::*, queries::*};
use crate::AppState;

pub mod health;
pub use health::*;

/// Background task: broadcast dashboard stats periodically via WebSocket
pub async fn broadcast_stats_task(state: Arc<AppState>) {
    let mut ticker = interval(Duration::from_secs(5));
    ticker.tick().await;

    loop {
        ticker.tick().await;

        match get_dashboard_stats(&state.pool).await {
            Ok(mut stats) => {
                stats.active_streams = state.camera_manager.active_streaming_count() as i64;
                let _ = state.ws_tx.send(WsMessage::DashboardStats(stats));
            }
            Err(e) => {
                warn!("Failed to get dashboard stats: {}", e);
            }
        }
    }
}

/// Background task: broadcast lightweight system CPU, RAM, and network usage
pub async fn broadcast_resources_task(state: Arc<AppState>) {
    let mut ticker = interval(Duration::from_secs(5));
    let mut sys = System::new();
    let mut networks = Networks::new_with_refreshed_list();

    sys.refresh_cpu();
    sys.refresh_memory();
    ticker.tick().await;

    loop {
        ticker.tick().await;

        // Only refresh CPU, memory, and network counters (avoids full Windows process/disk scan)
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

        let (rx_bytes, tx_bytes) = networks.iter().fold((0u64, 0u64), |(rx, tx), (_name, net)| {
            (rx + net.received(), tx + net.transmitted())
        });

        let resources = SystemResources {
            cpu_usage_percent: sys.global_cpu_info().cpu_usage(),
            memory_total_mb: total_memory,
            memory_used_mb: used_memory,
            memory_usage_percent: mem_pct,
            network_rx_bytes: rx_bytes,
            network_tx_bytes: tx_bytes,
            active_streams: state.camera_manager.active_streaming_count(),
            total_cameras: count_cameras(&state.pool).await.unwrap_or(0),
        };

        let _ = state.ws_tx.send(WsMessage::SystemResources(resources));
    }
}

/// Background task: relay camera status events from the connection manager to WS clients
pub async fn relay_camera_status_task(
    state: Arc<AppState>,
    mut status_rx: tokio::sync::broadcast::Receiver<crate::camera::StatusEvent>,
) {
    loop {
        match status_rx.recv().await {
            Ok(event) => {
                let ws_msg = WsMessage::CameraStatusUpdate {
                    camera_id: event.camera_id,
                    status: event.connection_status,
                    stream_status: event.stream_status,
                    error: event.error,
                };
                let _ = state.ws_tx.send(ws_msg);
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                info!("Camera status relay task: channel closed");
                break;
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                warn!("Camera status relay lagged by {} events", n);
            }
        }
    }
}
