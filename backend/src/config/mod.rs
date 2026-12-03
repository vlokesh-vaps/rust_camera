use serde::Deserialize;
use anyhow::Result;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub security: SecurityConfig,
    pub streaming: StreamingConfig,
    pub monitoring: MonitoringConfig,
    pub rtsp: RtspConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub workers: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub min_connections: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SecurityConfig {
    pub encryption_key_env: String,
    pub jwt_secret_env: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StreamingConfig {
    pub max_concurrent_streams: usize,
    pub default_stream_timeout: u64,
    pub reconnect_enabled: bool,
    pub max_reconnect_attempts: u32,
    pub reconnect_base_delay: u64,
    pub reconnect_max_delay: u64,
    pub stream_buffer_size: usize,
    pub connection_timeout: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MonitoringConfig {
    pub health_check_interval: u64,
    pub status_broadcast_interval: u64,
    pub resource_check_interval: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RtspConfig {
    pub default_port: u16,
    pub default_transport: String,
    pub default_timeout: u64,
    pub user_agent: String,
}

impl AppConfig {
    pub fn load() -> Result<Self> {
        let config_path = std::env::var("CONFIG_PATH")
            .unwrap_or_else(|_| "config/default.toml".to_string());

        let settings = config::Config::builder()
            .add_source(config::File::with_name(&config_path).required(false))
            .add_source(config::Environment::with_prefix("RTSP_CAM").separator("__"))
            .build()?;

        Ok(settings.try_deserialize()?)
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 8080,
                workers: 4,
            },
            database: DatabaseConfig {
                url: "sqlite:./data/cameras.db".to_string(),
                max_connections: 20,
                min_connections: 2,
            },
            security: SecurityConfig {
                encryption_key_env: "CAMERA_ENCRYPTION_KEY".to_string(),
                jwt_secret_env: "JWT_SECRET".to_string(),
            },
            streaming: StreamingConfig {
                max_concurrent_streams: 256,
                default_stream_timeout: 30,
                reconnect_enabled: true,
                max_reconnect_attempts: 10,
                reconnect_base_delay: 2,
                reconnect_max_delay: 300,
                stream_buffer_size: 4096,
                connection_timeout: 10,
            },
            monitoring: MonitoringConfig {
                health_check_interval: 30,
                status_broadcast_interval: 5,
                resource_check_interval: 10,
            },
            rtsp: RtspConfig {
                default_port: 554,
                default_transport: "tcp".to_string(),
                default_timeout: 10,
                user_agent: "RTSP-Camera-Manager/1.0".to_string(),
            },
        }
    }
}
