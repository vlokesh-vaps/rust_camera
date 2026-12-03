use std::path::PathBuf;
use tracing::info;

use rtsp_camera_backend::{start_backend_server, ServerOptions};

fn resolve_path(candidates: &[PathBuf], fallback: PathBuf) -> PathBuf {
    candidates.iter().find(|p| p.exists()).cloned().unwrap_or(fallback)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::from_filename("backend/.env");
    let _ = dotenvy::dotenv();

    let log_level = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "rtsp_camera_backend=info,axum=info,sqlx=warn".to_string());

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(&log_level))
        .with_target(true)
        .with_thread_ids(false)
        .with_line_number(false)
        .compact()
        .init();

    info!("🎥 RTSP Camera Management System v{}", env!("CARGO_PKG_VERSION"));
    info!("Starting backend server with MediaMTX WebRTC engine...");

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    let mut mtx_cfg_candidates = Vec::new();
    let mut bin_candidates = Vec::new();
    let mut dist_candidates = Vec::new();

    if let Some(ref dir) = exe_dir {
        mtx_cfg_candidates.push(dir.join("config/mediamtx.yml"));
        bin_candidates.push(dir.join("bin"));
        dist_candidates.push(dir.join("frontend/dist"));
    }
    mtx_cfg_candidates.extend([
        PathBuf::from("config/mediamtx.yml"),
        PathBuf::from("../config/mediamtx.yml"),
    ]);
    bin_candidates.extend([
        PathBuf::from("bin"),
        PathBuf::from("../bin"),
    ]);
    dist_candidates.extend([
        PathBuf::from("frontend/dist"),
        PathBuf::from("../frontend/dist"),
    ]);

    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "sqlite:./data/cameras.db".to_string());

    let opts = ServerOptions {
        host,
        port,
        allow_ephemeral_fallback: false,
        database_url,
        mediamtx_config: resolve_path(&mtx_cfg_candidates, PathBuf::from("config/mediamtx.yml")),
        bin_dir: resolve_path(&bin_candidates, PathBuf::from("bin")),
        log_dir: PathBuf::from("logs"),
        frontend_dist: dist_candidates.into_iter().find(|p| p.is_dir()),
    };

    let running = start_backend_server(opts).await?;

    let _ = tokio::signal::ctrl_c().await;
    running.shutdown().await;

    Ok(())
}
