// Health check utilities
use crate::database::models::SystemHealth;

pub fn get_basic_health(start_time: &std::time::Instant, db_ok: bool) -> SystemHealth {
    SystemHealth {
        status: if db_ok { "healthy".to_string() } else { "degraded".to_string() },
        uptime_seconds: start_time.elapsed().as_secs(),
        database_ok: db_ok,
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}
