use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use axum::{
    body::Body,
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use rust_embed::RustEmbed;
use tokio::sync::{broadcast, Notify};
use tower_http::{cors::CorsLayer, trace::TraceLayer};
use tracing::info;

use crate::{
    api, config, database, monitoring, websocket,
    camera::{CameraConnectionManager, MediaMtxSupervisor},
    database::models::WsMessage,
    nvr::NvrManager,
    security::EncryptionService,
    AppState,
};

#[derive(RustEmbed)]
#[folder = "../frontend/dist"]
struct EmbeddedFrontend;

async fn serve_embedded_asset(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() { "index.html" } else { raw_path };

    if let Some(content) = EmbeddedFrontend::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime.as_ref())
            .body(Body::from(content.data.into_owned()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    // SPA fallback for client-side React Router routes (e.g. /live, /cameras)
    if let Some(index) = EmbeddedFrontend::get("index.html") {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(index.data.into_owned()))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    (StatusCode::NOT_FOUND, "Frontend assets not found").into_response()
}

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub host: String,
    pub port: u16,
    pub allow_ephemeral_fallback: bool,
    pub database_url: String,
    pub mediamtx_config: PathBuf,
    pub bin_dir: PathBuf,
    pub log_dir: PathBuf,
    pub frontend_dist: Option<PathBuf>,
}

pub struct RunningServer {
    pub bound_port: u16,
    pub addr: String,
    shutdown_notify: Arc<Notify>,
    join_handle: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
}

impl RunningServer {
    pub async fn shutdown(mut self) {
        self.shutdown_notify.notify_waiters();
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.await;
        }
    }

    pub async fn wait_until_exit(mut self) -> anyhow::Result<()> {
        if let Some(handle) = self.join_handle.take() {
            handle.await??;
        }
        Ok(())
    }
}

pub async fn start_backend_server(opts: ServerOptions) -> anyhow::Result<RunningServer> {
    let config = config::AppConfig::default();

    let encryption = Arc::new(EncryptionService::from_env()?);
    info!("Encryption service initialized");

    let pool = database::create_pool(&opts.database_url).await?;
    info!("Database connected: {}", opts.database_url);

    database::run_migrations(&pool).await?;
    database::validate_schema(&pool).await?;

    let mediamtx_supervisor = Arc::new(MediaMtxSupervisor::with_paths(
        opts.mediamtx_config.clone(),
        opts.bin_dir.clone(),
        opts.log_dir.clone(),
    ));

    let (ws_tx, _) = broadcast::channel::<WsMessage>(1024);

    let (camera_manager, status_rx) = CameraConnectionManager::new(
        pool.clone(),
        encryption.clone(),
        config.streaming.clone(),
        Arc::new(mediamtx_supervisor.client()),
    );
    let camera_manager = Arc::new(camera_manager);

    // Start MediaMTX and continuous camera ingestion in the background so the HTTP/UI
    // server binds immediately in <50ms without blocking the desktop window.
    let mtx_startup = mediamtx_supervisor.clone();
    let cm_startup = camera_manager.clone();
    tokio::spawn(async move {
        if let Err(e) = mtx_startup.ensure_started().await {
            tracing::warn!("MediaMTX supervisor note: {}", e);
        }
        if let Err(e) = cm_startup.start_enabled_cameras().await {
            tracing::warn!("Background camera startup error: {}", e);
        }
    });

    let nvr_manager = Arc::new(NvrManager::new(
        pool.clone(),
        encryption.clone(),
        camera_manager.clone(),
        ws_tx.clone(),
    ));

    let state = Arc::new(AppState {
        pool: pool.clone(),
        camera_manager: camera_manager.clone(),
        nvr_manager: nvr_manager.clone(),
        encryption: encryption.clone(),
        ws_tx: ws_tx.clone(),
        start_time: Instant::now(),
    });

    let stats_handle = {
        let s = state.clone();
        tokio::spawn(async move { monitoring::broadcast_stats_task(s).await })
    };
    let resources_handle = {
        let s = state.clone();
        tokio::spawn(async move { monitoring::broadcast_resources_task(s).await })
    };
    let relay_handle = {
        let s = state.clone();
        tokio::spawn(async move { monitoring::relay_camera_status_task(s, status_rx).await })
    };

    let cors = CorsLayer::permissive();

    let mut app = Router::new()
        .nest("/api/cameras", api::camera_routes())
        .nest("/api/nvrs", api::nvr_routes())
        .nest("/api/channels", api::channel_routes())
        .nest("/api/groups", api::group_routes())
        .nest("/api/streams", api::stream_routes())
        .nest("/api/dashboard", api::dashboard_routes())
        .nest("/api/system", api::system_routes())
        .nest("/api/layouts", api::layout_routes())
        .merge(websocket::ws_routes())
        .route("/health", get(|| async { "OK" }));

    if let Some(ref dist) = opts.frontend_dist {
        if dist.is_dir() {
            info!("Serving frontend assets from disk: {:?}", dist);
            let index_html = dist.join("index.html");
            let serve_dir = tower_http::services::ServeDir::new(dist)
                .fallback(tower_http::services::ServeFile::new(index_html));
            app = app.fallback_service(serve_dir);
        } else {
            info!("Serving embedded frontend assets");
            app = app.fallback(serve_embedded_asset);
        }
    } else {
        info!("Serving embedded frontend assets");
        app = app.fallback(serve_embedded_asset);
    }

    let app = app
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state);

    let desired_addr = format!("{}:{}", opts.host, opts.port);
    let listener = match tokio::net::TcpListener::bind(&desired_addr).await {
        Ok(l) => l,
        Err(e) if opts.allow_ephemeral_fallback => {
            tracing::warn!("Port {} unavailable ({}), binding to an ephemeral localhost port", desired_addr, e);
            tokio::net::TcpListener::bind(format!("{}:0", opts.host)).await?
        }
        Err(e) => return Err(e.into()),
    };

    let local_addr = listener.local_addr()?;
    let bound_port = local_addr.port();
    let addr_str = local_addr.to_string();

    info!("🚀 Server listening on http://{}", addr_str);
    info!("📡 WebSocket endpoint: ws://{}/ws", addr_str);
    info!("📺 WebRTC WHEP streaming available at /api/streams/:id/whep");

    let shutdown_notify = Arc::new(Notify::new());
    let shutdown_wait = shutdown_notify.clone();
    let supervisor_clone = mediamtx_supervisor.clone();
    let cam_mgr_clone = camera_manager.clone();

    let join_handle = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown_wait.notified().await;
                info!("Shutdown requested, draining workers and stopping MediaMTX...");
                stats_handle.abort();
                resources_handle.abort();
                relay_handle.abort();
                cam_mgr_clone.shutdown_all().await;
                supervisor_clone.shutdown().await;
                info!("Backend graceful shutdown complete");
            })
            .await?;
        Ok(())
    });

    Ok(RunningServer {
        bound_port,
        addr: addr_str,
        shutdown_notify,
        join_handle: Some(join_handle),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_frontend_contains_index_html() {
        let index = EmbeddedFrontend::get("index.html").expect("EmbeddedFrontend must contain index.html");
        let html = String::from_utf8_lossy(&index.data);
        assert!(html.contains("<div id=\"root\">"), "index.html must contain React root mount");
    }
}
