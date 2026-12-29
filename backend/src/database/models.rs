use serde::{Deserialize, Serialize};

// =================== Camera Group ===================

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct CameraGroup {
    pub id: String,
    pub group_name: String,
    pub description: Option<String>,
    pub color: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateGroupRequest {
    pub group_name: String,
    pub description: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateGroupRequest {
    pub group_name: Option<String>,
    pub description: Option<String>,
    pub color: Option<String>,
}

// =================== Camera ===================

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Camera {
    pub id: String,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: i64,
    pub rtsp_url: String,
    pub username: Option<String>,
    #[serde(skip_serializing)]  // Never return password in API
    pub password_encrypted: Option<String>,
    pub group_id: Option<String>,
    pub transport_protocol: String,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: i64,
    pub nvr_id: Option<String>,
    pub nvr_vendor: Option<String>,
    pub nvr_model: Option<String>,
    pub channel_number: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraResponse {
    pub id: String,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: i64,
    pub rtsp_url: String,
    pub username: Option<String>,
    pub has_password: bool,  // Safe: just indicates if password is set
    pub group_id: Option<String>,
    pub group_name: Option<String>,
    pub transport_protocol: String,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: bool,
    pub nvr_id: Option<String>,
    pub nvr_vendor: Option<String>,
    pub nvr_model: Option<String>,
    pub channel_number: Option<i64>,
    pub status: Option<CameraStatusInfo>,
    pub created_at: String,
    pub updated_at: String,
}

impl CameraResponse {
    pub fn from_camera(cam: Camera, group_name: Option<String>, status: Option<CameraStatusInfo>) -> Self {
        Self {
            has_password: cam.password_encrypted.is_some(),
            id: cam.id,
            name: cam.name,
            ip_address: cam.ip_address,
            rtsp_port: cam.rtsp_port,
            rtsp_url: cam.rtsp_url,
            username: cam.username,
            group_id: cam.group_id,
            group_name,
            transport_protocol: cam.transport_protocol,
            main_stream_url: cam.main_stream_url,
            sub_stream_url: cam.sub_stream_url,
            location: cam.location,
            description: cam.description,
            enabled: cam.enabled != 0,
            nvr_id: cam.nvr_id,
            nvr_vendor: cam.nvr_vendor,
            nvr_model: cam.nvr_model,
            channel_number: cam.channel_number,
            status,
            created_at: cam.created_at,
            updated_at: cam.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCameraRequest {
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: Option<i64>,
    pub rtsp_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub group_id: Option<String>,
    pub transport_protocol: Option<String>,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCameraRequest {
    pub name: Option<String>,
    pub ip_address: Option<String>,
    pub rtsp_port: Option<i64>,
    pub rtsp_url: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub group_id: Option<String>,
    pub transport_protocol: Option<String>,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestConnectionRequest {
    pub rtsp_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub transport: Option<String>,
    pub timeout: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkImportRequest {
    pub cameras: Vec<BulkCameraInput>,
    #[serde(default)]
    pub overwrite_existing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkCameraInput {
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: Option<i64>,
    pub rtsp_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub transport_protocol: Option<String>,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub group_name: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkImportResult {
    pub total: usize,
    pub imported: usize,
    pub updated: usize,
    pub skipped: usize,
    pub errors: Vec<BulkRowError>,
    pub imported_camera_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkRowError {
    pub row: usize,
    pub name: String,
    pub error: String,
}

// =================== Camera Status ===================

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct CameraStatusRow {
    pub id: String,
    pub camera_id: String,
    pub connection_status: String,
    pub stream_status: String,
    pub last_connected_at: Option<String>,
    pub last_error: Option<String>,
    pub reconnect_count: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraStatusInfo {
    pub connection_status: ConnectionStatus,
    pub stream_status: StreamStatus,
    pub last_connected_at: Option<String>,
    pub last_error: Option<String>,
    pub reconnect_count: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    Failed,
    Disabled,
}

impl ConnectionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConnectionStatus::Disconnected => "disconnected",
            ConnectionStatus::Connecting => "connecting",
            ConnectionStatus::Connected => "connected",
            ConnectionStatus::Reconnecting => "reconnecting",
            ConnectionStatus::Failed => "failed",
            ConnectionStatus::Disabled => "disabled",
        }
    }
}

impl From<&str> for ConnectionStatus {
    fn from(s: &str) -> Self {
        match s {
            "connecting" => ConnectionStatus::Connecting,
            "connected" => ConnectionStatus::Connected,
            "reconnecting" => ConnectionStatus::Reconnecting,
            "failed" => ConnectionStatus::Failed,
            "disabled" => ConnectionStatus::Disabled,
            _ => ConnectionStatus::Disconnected,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StreamStatus {
    Stopped,
    Starting,
    Streaming,
    Error,
    Buffering,
}

impl StreamStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            StreamStatus::Stopped => "stopped",
            StreamStatus::Starting => "starting",
            StreamStatus::Streaming => "streaming",
            StreamStatus::Error => "error",
            StreamStatus::Buffering => "buffering",
        }
    }
}

impl From<&str> for StreamStatus {
    fn from(s: &str) -> Self {
        match s {
            "starting" => StreamStatus::Starting,
            "streaming" => StreamStatus::Streaming,
            "error" => StreamStatus::Error,
            "buffering" => StreamStatus::Buffering,
            _ => StreamStatus::Stopped,
        }
    }
}

// =================== Camera Settings ===================

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct CameraSettings {
    pub id: String,
    pub camera_id: String,
    pub connection_timeout: i64,
    pub reconnect_enabled: i64,
    pub max_retries: i64,
    pub retry_backoff_base: i64,
    pub stream_profile: String,
    pub video_codec: String,
    pub created_at: String,
    pub updated_at: String,
}

// =================== Grid Layout ===================

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct GridLayout {
    pub id: String,
    pub name: String,
    pub grid_size: i64,
    pub camera_positions: String,
    pub is_default: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GridPosition {
    pub slot: usize,
    pub camera_id: Option<String>,
}

// =================== Dashboard ===================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardStats {
    pub total_cameras: i64,
    pub online_cameras: i64,
    pub offline_cameras: i64,
    pub connecting_cameras: i64,
    pub error_cameras: i64,
    pub disabled_cameras: i64,
    pub active_streams: i64,
    pub total_groups: i64,
}

// =================== API Responses ===================

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiResponse<T> {
    pub success: bool,
    pub data: Option<T>,
    pub error: Option<String>,
    pub message: Option<String>,
}

impl<T: Serialize> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            message: None,
        }
    }

    pub fn success_with_message(data: T, message: &str) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            message: Some(message.to_string()),
        }
    }
}

impl ApiResponse<()> {
    pub fn error(error: &str) -> Self {
        Self {
            success: false,
            data: None,
            error: Some(error.to_string()),
            message: None,
        }
    }

    pub fn message(msg: &str) -> Self {
        Self {
            success: true,
            data: None,
            error: None,
            message: Some(msg.to_string()),
        }
    }
}

// =================== Stream Info ===================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamInfo {
    pub camera_id: String,
    pub camera_name: String,
    pub stream_status: StreamStatus,
    pub connection_status: ConnectionStatus,
    pub is_active: bool,
    pub frame_rate: Option<f64>,
    pub bitrate_kbps: Option<u64>,
    pub resolution: Option<String>,
    pub codec: Option<String>,
    pub uptime_seconds: Option<u64>,
    pub dropped_frames: Option<u64>,
}

// =================== Test Connection Result ===================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestConnectionResult {
    pub success: bool,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
    pub stream_info: Option<StreamTestInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamTestInfo {
    pub codec: Option<String>,
    pub resolution: Option<String>,
    pub frame_rate: Option<f64>,
    pub authenticated: bool,
}

// =================== System Health ===================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemHealth {
    pub status: String,
    pub uptime_seconds: u64,
    pub database_ok: bool,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemResources {
    pub cpu_usage_percent: f32,
    pub memory_total_mb: u64,
    pub memory_used_mb: u64,
    pub memory_usage_percent: f32,
    pub network_rx_bytes: u64,
    pub network_tx_bytes: u64,
    pub active_streams: usize,
    pub total_cameras: i64,
}

// =================== WebSocket Messages ===================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum WsMessage {
    CameraStatusUpdate {
        camera_id: String,
        status: ConnectionStatus,
        stream_status: StreamStatus,
        error: Option<String>,
    },
    DashboardStats(DashboardStats),
    SystemResources(SystemResources),
    CameraAdded { camera_id: String },
    CameraRemoved { camera_id: String },
    StreamStarted { camera_id: String },
    StreamStopped { camera_id: String },
    NvrStatusUpdate {
        nvr_id: String,
        status: String,
        error: Option<String>,
    },
    NvrAdded { nvr_id: String },
    NvrRemoved { nvr_id: String },
    ChannelStatusUpdate {
        channel_id: String,
        nvr_id: String,
        camera_id: String,
        status: String,
        error: Option<String>,
    },
    Ping,
    Pong,
}
