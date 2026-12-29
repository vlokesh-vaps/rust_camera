use std::sync::Arc;
use std::time::Instant;
use tokio::sync::broadcast;

pub mod api;
pub mod camera;
pub mod config;
pub mod database;
pub mod monitoring;
pub mod nvr;
pub mod security;
pub mod server;
pub mod websocket;

pub use camera::CameraConnectionManager;
pub use database::models::*;
pub use database::queries::*;
pub use nvr::NvrManager;
pub use security::EncryptionService;
pub use server::{start_backend_server, RunningServer, ServerOptions};

/// Shared application state
pub struct AppState {
    pub pool: sqlx::SqlitePool,
    pub camera_manager: Arc<CameraConnectionManager>,
    pub nvr_manager: Arc<NvrManager>,
    pub encryption: Arc<EncryptionService>,
    pub ws_tx: broadcast::Sender<WsMessage>,
    pub start_time: Instant,
}
