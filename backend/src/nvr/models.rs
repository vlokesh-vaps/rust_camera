use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NvrVendor {
    Panasonic,
    Hikvision,
    CpPlus,
    GenericRtsp,
    Hls,
}

impl NvrVendor {
    pub fn as_str(&self) -> &'static str {
        match self {
            NvrVendor::Panasonic => "panasonic",
            NvrVendor::Hikvision => "hikvision",
            NvrVendor::CpPlus => "cpplus",
            NvrVendor::GenericRtsp => "generic_rtsp",
            NvrVendor::Hls => "hls",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            NvrVendor::Panasonic => "Panasonic",
            NvrVendor::Hikvision => "Hikvision",
            NvrVendor::CpPlus => "CP PLUS",
            NvrVendor::GenericRtsp => "Generic RTSP",
            NvrVendor::Hls => "HLS Camera",
        }
    }
}

impl FromStr for NvrVendor {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "panasonic" => Ok(NvrVendor::Panasonic),
            "hikvision" => Ok(NvrVendor::Hikvision),
            "cpplus" | "cp_plus" | "cp plus" | "cp-plus" => Ok(NvrVendor::CpPlus),
            "generic" | "generic_rtsp" | "rtsp" => Ok(NvrVendor::GenericRtsp),
            "hls" | "m3u8" | "http_hls" => Ok(NvrVendor::Hls),
            other => Err(anyhow::anyhow!("Unsupported NVR vendor: '{}'", other)),
        }
    }
}

/// Configurable vendor/model RTSP profile.
/// Uses template placeholders: `{host}`, `{port}`, `{channel}`, `{channel_pad2}`, `{channel_zero}`.
/// Credentials are NEVER embedded into stored/API templates; they are injected only at RTSP ingestion time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvrProfile {
    pub vendor: NvrVendor,
    pub model: String,
    pub description: String,
    pub default_port: i64,
    pub channel_start_index: i64,
    pub main_url_template: String,
    pub sub_url_template: Option<String>,
    pub supported_models: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct NvrRecord {
    pub id: String,
    pub vendor: String,
    pub model: Option<String>,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: i64,
    pub username: Option<String>,
    #[serde(skip_serializing)]
    pub password_encrypted: Option<String>,
    pub channel_count: i64,
    pub channel_start_index: i64,
    pub main_url_template: Option<String>,
    pub sub_url_template: Option<String>,
    pub transport_protocol: String,
    pub connection_status: String,
    pub last_error: Option<String>,
    pub last_connected_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvrResponse {
    pub id: String,
    pub vendor: String,
    pub model: Option<String>,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: i64,
    pub username: Option<String>,
    pub has_password: bool,
    pub channel_count: i64,
    pub channel_start_index: i64,
    pub main_url_template: Option<String>,
    pub sub_url_template: Option<String>,
    pub transport_protocol: String,
    pub connection_status: String,
    pub last_error: Option<String>,
    pub last_connected_at: Option<String>,
    pub active_channels: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl NvrResponse {
    pub fn from_record(rec: NvrRecord, active_channels: i64) -> Self {
        Self {
            has_password: rec.password_encrypted.is_some(),
            id: rec.id,
            vendor: rec.vendor,
            model: rec.model,
            name: rec.name,
            ip_address: rec.ip_address,
            rtsp_port: rec.rtsp_port,
            username: rec.username,
            channel_count: rec.channel_count,
            channel_start_index: rec.channel_start_index,
            main_url_template: rec.main_url_template,
            sub_url_template: rec.sub_url_template,
            transport_protocol: rec.transport_protocol,
            connection_status: rec.connection_status,
            last_error: rec.last_error,
            last_connected_at: rec.last_connected_at,
            active_channels,
            created_at: rec.created_at,
            updated_at: rec.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvrConfig {
    pub vendor: NvrVendor,
    pub model: Option<String>,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: i64,
    pub username: Option<String>,
    pub channel_count: i64,
    pub channel_start_index: i64,
    pub main_url_template: Option<String>,
    pub sub_url_template: Option<String>,
    pub transport_protocol: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateNvrRequest {
    pub vendor: String,
    pub model: Option<String>,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: Option<i64>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub channel_count: Option<i64>,
    pub channel_start_index: Option<i64>,
    pub main_url_template: Option<String>,
    pub sub_url_template: Option<String>,
    pub transport_protocol: Option<String>,
    #[serde(default)]
    pub auto_create_channels: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateNvrRequest {
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub name: Option<String>,
    pub ip_address: Option<String>,
    pub rtsp_port: Option<i64>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub channel_count: Option<i64>,
    pub channel_start_index: Option<i64>,
    pub main_url_template: Option<String>,
    pub sub_url_template: Option<String>,
    pub transport_protocol: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportNvrRequest {
    pub nvrs: Vec<CreateNvrRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestNvrConfigRequest {
    pub vendor: String,
    pub model: Option<String>,
    pub ip_address: String,
    pub rtsp_port: Option<i64>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub channel_number: Option<i64>,
    pub channel_start_index: Option<i64>,
    pub main_url_template: Option<String>,
    pub sub_url_template: Option<String>,
    pub transport_protocol: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct NvrChannelRecord {
    pub id: String,
    pub nvr_id: String,
    pub camera_id: String,
    pub channel_number: i64,
    pub camera_name: String,
    pub main_stream_url: String,
    pub sub_stream_url: Option<String>,
    pub codec: Option<String>,
    pub resolution: Option<String>,
    pub fps: Option<f64>,
    pub enabled: i64,
    pub connection_status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvrChannelResponse {
    pub id: String,
    pub nvr_id: String,
    pub camera_id: String,
    pub nvr_name: Option<String>,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub channel_number: i64,
    pub camera_name: String,
    pub main_stream_url: String,
    pub sub_stream_url: Option<String>,
    pub codec: Option<String>,
    pub resolution: Option<String>,
    pub fps: Option<f64>,
    pub enabled: bool,
    pub connection_status: String,
    pub group_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedChannelConfig {
    pub channel_number: i64,
    pub camera_name: String,
    pub main_stream_url: String,
    pub sub_stream_url: Option<String>,
    pub transport_protocol: String,
    pub codec: String,
    pub resolution: String,
    pub fps: f64,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannelRequest {
    pub channel_number: i64,
    pub camera_name: Option<String>,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub group_id: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateChannelRequest {
    pub channel_number: Option<i64>,
    pub camera_name: Option<String>,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub group_id: Option<String>,
    pub enabled: Option<bool>,
    pub codec: Option<String>,
    pub resolution: Option<String>,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoverChannelsRequest {
    pub channel_count: Option<i64>,
    pub channel_start_index: Option<i64>,
    pub probe_streams: Option<bool>,
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvrTestResult {
    pub success: bool,
    pub tcp_reachable: bool,
    pub rtsp_authenticated: bool,
    pub latency_ms: Option<u64>,
    pub tested_url: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateStreamGroup {
    pub normalized_url: String,
    pub count: usize,
    pub channels: Vec<DuplicateChannelRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateChannelRef {
    pub channel_id: String,
    pub nvr_id: String,
    pub camera_id: String,
    pub camera_name: String,
    pub channel_number: i64,
}
