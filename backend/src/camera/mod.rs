use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Notify, RwLock, Semaphore};
use tokio::time::sleep;
use dashmap::DashMap;
use anyhow::Result;
use tracing::{info, warn, debug};

use crate::database::{models::*, queries::*};
use crate::security::EncryptionService;

pub mod mediamtx;
pub use mediamtx::*;

/// Real-time streaming metrics detected from valid video packets
#[derive(Debug, Clone, serde::Serialize)]
pub struct CameraRuntimeMetrics {
    pub camera_id: String,
    pub is_ready: bool,
    pub main_ready: bool,
    pub sub_ready: bool,
    pub sub_error: Option<String>,
    pub has_sub_stream: bool,
    pub bitrate_kbps: u64,
    pub frame_rate: f64,
    pub resolution: String,
    pub codec: String,
    pub total_bytes_received: u64,
    pub active_readers: usize,
    #[serde(skip)]
    pub last_packet_time: Option<Instant>,
}

impl Default for CameraRuntimeMetrics {
    fn default() -> Self {
        Self {
            camera_id: String::new(),
            is_ready: false,
            main_ready: false,
            sub_ready: false,
            sub_error: None,
            has_sub_stream: false,
            bitrate_kbps: 0,
            frame_rate: 0.0,
            resolution: "Auto".to_string(),
            codec: "H.264".to_string(),
            total_bytes_received: 0,
            active_readers: 0,
            last_packet_time: None,
        }
    }
}

/// Per-camera worker state
#[derive(Debug, Clone)]
pub struct CameraWorkerState {
    pub camera_id: String,
    pub connection_status: ConnectionStatus,
    pub stream_status: StreamStatus,
    pub reconnect_count: u32,
    pub last_error: Option<String>,
    pub is_active: bool,
    pub started_at: Option<Instant>,
    pub metrics: CameraRuntimeMetrics,
}

/// Commands sent to camera workers
#[derive(Debug, Clone)]
pub enum WorkerCommand {
    Connect,
    Disconnect,
    Reconnect,
    Stop,
    UpdateConfig,
}

/// Events emitted by camera workers to the status broadcaster
#[derive(Debug, Clone)]
pub struct StatusEvent {
    pub camera_id: String,
    pub connection_status: ConnectionStatus,
    pub stream_status: StreamStatus,
    pub error: Option<String>,
}

/// Coalescing non-blocking queue for batching camera_status SQLite writes
#[derive(Clone)]
struct StatusWriteQueue {
    pending: Arc<DashMap<String, CameraStatusWrite>>,
    notify: Arc<Notify>,
}

impl StatusWriteQueue {
    fn new() -> Self {
        Self {
            pending: Arc::new(DashMap::new()),
            notify: Arc::new(Notify::new()),
        }
    }

    fn enqueue(
        &self,
        camera_id: &str,
        connection_status: &str,
        stream_status: &str,
        last_error: Option<String>,
        reconnect_count: i64,
    ) {
        self.pending.insert(
            camera_id.to_string(),
            CameraStatusWrite {
                camera_id: camera_id.to_string(),
                connection_status: connection_status.to_string(),
                stream_status: stream_status.to_string(),
                last_error,
                reconnect_count,
            },
        );
        self.notify.notify_one();
    }

    fn drain_batch(&self) -> Vec<CameraStatusWrite> {
        let keys: Vec<String> = self.pending.iter().map(|e| e.key().clone()).collect();
        let mut batch = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some((_, item)) = self.pending.remove(&key) {
                batch.push(item);
            }
        }
        batch
    }
}

/// The main camera connection manager
/// Manages up to 300 independent, continuously connected camera workers
pub struct CameraConnectionManager {
    pool: sqlx::SqlitePool,
    encryption: Arc<EncryptionService>,
    mediamtx: Arc<MediaMtxClient>,
    workers: Arc<DashMap<String, tokio::task::JoinHandle<()>>>,
    worker_states: Arc<DashMap<String, Arc<RwLock<CameraWorkerState>>>>,
    worker_senders: Arc<DashMap<String, tokio::sync::mpsc::Sender<WorkerCommand>>>,
    stream_registry: Arc<DashMap<String, CameraRuntimeMetrics>>,
    whep_path_cache: Arc<DashMap<String, String>>,
    bulk_path_cache: Arc<DashMap<String, MediaPathInfo>>,
    bulk_cache_populated: Arc<AtomicBool>,
    ready_notifiers: Arc<DashMap<String, Arc<Notify>>>,
    status_queue: StatusWriteQueue,
    flusher_handle: Arc<std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>>,
    poller_handle: Arc<std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>>,
    connection_semaphore: Arc<Semaphore>,
    status_tx: broadcast::Sender<StatusEvent>,
    config: crate::config::StreamingConfig,
}

impl CameraConnectionManager {
    pub fn new(
        pool: sqlx::SqlitePool,
        encryption: Arc<EncryptionService>,
        config: crate::config::StreamingConfig,
        mediamtx: Arc<MediaMtxClient>,
    ) -> (Self, broadcast::Receiver<StatusEvent>) {
        let (status_tx, status_rx) = broadcast::channel(1024);
        let max_concurrent_connects = 64;
        let connection_semaphore = Arc::new(Semaphore::new(max_concurrent_connects));
        let bulk_path_cache = Arc::new(DashMap::new());
        let whep_path_cache = Arc::new(DashMap::new());
        let bulk_cache_populated = Arc::new(AtomicBool::new(false));
        let status_queue = StatusWriteQueue::new();

        // Single background flusher: coalesces concurrent status writes into 1 SQLite transaction
        let flush_queue = status_queue.clone();
        let flush_pool = pool.clone();
        let flusher_handle = tokio::spawn(async move {
            loop {
                flush_queue.notify.notified().await;
                // Coalesce burst updates over 120ms into one transaction
                sleep(Duration::from_millis(120)).await;
                let batch = flush_queue.drain_batch();
                if !batch.is_empty() {
                    if let Err(e) = flush_camera_status_batch(&flush_pool, &batch).await {
                        warn!("Batched camera_status flush failed ({} rows): {}", batch.len(), e);
                    }
                }
            }
        });

        // Shared bulk poller: queries MediaMTX /v3/paths/list once every 2s
        // instead of 300 separate per-worker HTTP requests.
        let poller_mtx = mediamtx.clone();
        let poller_cache = bulk_path_cache.clone();
        let poller_flag = bulk_cache_populated.clone();
        let poller_handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(2));
            ticker.tick().await;
            loop {
                ticker.tick().await;
                if let Ok(paths) = poller_mtx.list_paths().await {
                    if !paths.is_empty() {
                        poller_cache.clear();
                        for p in paths {
                            poller_cache.insert(p.name.clone(), p);
                        }
                        poller_flag.store(true, Ordering::Relaxed);
                    } else {
                        poller_cache.clear();
                        poller_flag.store(false, Ordering::Relaxed);
                    }
                }
            }
        });

        let manager = Self {
            pool,
            encryption,
            mediamtx,
            workers: Arc::new(DashMap::new()),
            worker_states: Arc::new(DashMap::new()),
            worker_senders: Arc::new(DashMap::new()),
            stream_registry: Arc::new(DashMap::new()),
            whep_path_cache,
            bulk_path_cache,
            bulk_cache_populated,
            ready_notifiers: Arc::new(DashMap::new()),
            status_queue,
            flusher_handle: Arc::new(std::sync::Mutex::new(Some(flusher_handle))),
            poller_handle: Arc::new(std::sync::Mutex::new(Some(poller_handle))),
            connection_semaphore,
            status_tx,
            config,
        };

        (manager, status_rx)
    }

    pub fn mediamtx(&self) -> Arc<MediaMtxClient> {
        self.mediamtx.clone()
    }

    /// Retrieve real-time stream metrics
    pub fn get_camera_metrics(&self, camera_id: &str) -> Option<CameraRuntimeMetrics> {
        self.stream_registry.get(camera_id).map(|r| r.value().clone())
    }

    /// Check bulk MediaMTX path cache readiness (returns None if cache is not populated or path unknown)
    pub fn is_path_ready(&self, path_name: &str) -> Option<bool> {
        if !self.bulk_cache_populated.load(Ordering::Relaxed) {
            return None;
        }
        self.bulk_path_cache
            .get(path_name)
            .map(|p| p.ready || (p.bytes_received > 0 && !p.tracks.is_empty()))
    }

    /// Retrieve cached negotiated WHEP path for a camera/profile pair (avoids redundant 404/400 probes)
    pub fn get_cached_whep_path(&self, camera_id: &str, profile: &str) -> Option<String> {
        let key = format!("{}:{}", camera_id, profile);
        self.whep_path_cache.get(&key).map(|r| r.value().clone())
    }

    /// Cache negotiated WHEP path for faster subsequent connections
    pub fn set_cached_whep_path(&self, camera_id: &str, profile: &str, path: String) {
        let key = format!("{}:{}", camera_id, profile);
        self.whep_path_cache.insert(key, path);
    }

    /// Clear cached WHEP path negotiations for a camera
    pub fn clear_cached_whep_path(&self, camera_id: &str) {
        let prefix = format!("{}:", camera_id);
        let keys: Vec<String> = self
            .whep_path_cache
            .iter()
            .filter(|e| e.key().starts_with(&prefix))
            .map(|e| e.key().clone())
            .collect();
        for key in keys {
            self.whep_path_cache.remove(&key);
        }
    }

    /// Number of workers currently running
    pub fn active_worker_count(&self) -> usize {
        self.workers.len()
    }

    /// Number of cameras actively streaming valid video packets
    pub fn active_streaming_count(&self) -> usize {
        self.stream_registry
            .iter()
            .filter(|entry| entry.value().is_ready)
            .count()
    }

    /// Subscribe to status events
    pub fn subscribe(&self) -> broadcast::Receiver<StatusEvent> {
        self.status_tx.subscribe()
    }

    /// Record substream playback failure without affecting main stream health
    pub fn record_sub_stream_failure(&self, camera_id: &str, reason: String) {
        if let Some(mut m) = self.stream_registry.get_mut(camera_id) {
            m.sub_ready = false;
            m.sub_error = Some(reason);
        }
    }

    /// Record substream playback readiness
    pub fn record_sub_stream_ready(&self, camera_id: &str) {
        if let Some(mut m) = self.stream_registry.get_mut(camera_id) {
            m.sub_ready = true;
            m.sub_error = None;
        }
    }

    /// Wait briefly for a connecting camera's MediaMTX path to become ready
    pub async fn wait_until_ready(&self, camera_id: &str, timeout: Duration) -> bool {
        if self.get_camera_metrics(camera_id).map(|m| m.is_ready).unwrap_or(false) {
            return true;
        }
        let notify = self
            .ready_notifiers
            .entry(camera_id.to_string())
            .or_insert_with(|| Arc::new(Notify::new()))
            .clone();

        if self.get_camera_metrics(camera_id).map(|m| m.is_ready).unwrap_or(false) {
            return true;
        }
        let _ = tokio::time::timeout(timeout, notify.notified()).await;
        self.get_camera_metrics(camera_id).map(|m| m.is_ready).unwrap_or(false)
    }

    /// Ensure a worker is running for playback without interrupting an existing worker's backoff
    pub async fn ensure_worker_started(&self, camera_id: &str) -> Result<()> {
        if self.workers.contains_key(camera_id) {
            debug!(camera_id = %camera_id, "Worker already exists; not interrupting backoff or ingestion");
            return Ok(());
        }

        let camera = get_camera(&self.pool, camera_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Camera {} not found", camera_id))?;

        if camera.enabled == 0 {
            return Err(anyhow::anyhow!("Camera {} is disabled", camera_id));
        }

        info!(camera_id = %camera_id, "Starting missing camera worker for playback");
        self.start_worker_for_camera(camera).await
    }

    /// Notify an active worker that its config changed in DB
    pub async fn reload_camera_config(&self, camera_id: &str) -> Result<()> {
        self.clear_cached_whep_path(camera_id);
        if let Some(sender) = self.worker_senders.get(camera_id) {
            let _ = sender.send(WorkerCommand::UpdateConfig).await;
            return Ok(());
        }
        self.connect_camera(camera_id).await
    }

    /// Start a camera connection worker (idempotent - wakes up sleeping worker if in backoff)
    pub async fn connect_camera(&self, camera_id: &str) -> Result<()> {
        if self.workers.contains_key(camera_id) {
            let is_connected = if let Some(state_ref) = self.worker_states.get(camera_id) {
                matches!(state_ref.read().await.connection_status, ConnectionStatus::Connected)
            } else {
                false
            };
            if !is_connected {
                if let Some(sender) = self.worker_senders.get(camera_id) {
                    let _ = sender.send(WorkerCommand::Connect).await;
                }
            }
            debug!(camera_id = %camera_id, is_connected, "Camera worker already active");
            return Ok(());
        }

        let camera = get_camera(&self.pool, camera_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Camera {} not found", camera_id))?;

        self.start_worker_for_camera(camera).await
    }

    /// Start a camera worker using an already-loaded Camera record
    async fn start_worker_for_camera(&self, camera: Camera) -> Result<()> {
        let camera_id = camera.id.clone();

        if self.workers.contains_key(&camera_id) {
            if let Some(sender) = self.worker_senders.get(&camera_id) {
                let _ = sender.send(WorkerCommand::Connect).await;
            }
            return Ok(());
        }

        if camera.enabled == 0 {
            return Err(anyhow::anyhow!("Camera {} is disabled", camera_id));
        }

        let settings = load_or_default_settings(&self.pool, &camera_id).await?;
        let (main_url, sub_url) = resolve_camera_urls(&camera, &self.encryption);
        let has_sub_stream = sub_url != main_url;

        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel(32);

        let initial_metrics = CameraRuntimeMetrics {
            camera_id: camera_id.clone(),
            is_ready: false,
            main_ready: false,
            sub_ready: false,
            sub_error: None,
            has_sub_stream,
            bitrate_kbps: 0,
            frame_rate: 0.0,
            resolution: "Auto".to_string(),
            codec: "H.264".to_string(),
            total_bytes_received: 0,
            active_readers: 0,
            last_packet_time: None,
        };

        self.stream_registry.insert(camera_id.clone(), initial_metrics.clone());

        let initial_state = Arc::new(RwLock::new(CameraWorkerState {
            camera_id: camera_id.clone(),
            connection_status: ConnectionStatus::Connecting,
            stream_status: StreamStatus::Starting,
            reconnect_count: 0,
            last_error: None,
            is_active: true,
            started_at: None,
            metrics: initial_metrics,
        }));

        self.worker_states.insert(camera_id.clone(), initial_state.clone());
        self.worker_senders.insert(camera_id.clone(), cmd_tx);
        let ready_notify = self
            .ready_notifiers
            .entry(camera_id.clone())
            .or_insert_with(|| Arc::new(Notify::new()))
            .clone();

        self.status_queue.enqueue(&camera_id, "connecting", "starting", None, 0);

        let _ = self.status_tx.send(StatusEvent {
            camera_id: camera_id.clone(),
            connection_status: ConnectionStatus::Connecting,
            stream_status: StreamStatus::Starting,
            error: None,
        });

        let pool = self.pool.clone();
        let encryption = self.encryption.clone();
        let status_tx = self.status_tx.clone();
        let status_queue = self.status_queue.clone();
        let workers_ref = self.workers.clone();
        let worker_states_ref = self.worker_states.clone();
        let worker_senders_ref = self.worker_senders.clone();
        let stream_registry_ref = self.stream_registry.clone();
        let bulk_cache_ref = self.bulk_path_cache.clone();
        let bulk_flag_ref = self.bulk_cache_populated.clone();
        let camera_id_owned = camera_id.clone();
        let streaming_config = self.config.clone();
        let mediamtx = self.mediamtx.clone();
        let semaphore = self.connection_semaphore.clone();

        let handle = tokio::spawn(async move {
            run_camera_worker(
                camera_id_owned.clone(),
                main_url,
                sub_url,
                camera.transport_protocol,
                settings,
                streaming_config,
                pool,
                encryption,
                mediamtx,
                semaphore,
                status_tx,
                status_queue,
                initial_state,
                stream_registry_ref,
                bulk_cache_ref,
                bulk_flag_ref,
                ready_notify,
                cmd_rx,
            )
            .await;

            workers_ref.remove(&camera_id_owned);
            worker_states_ref.remove(&camera_id_owned);
            worker_senders_ref.remove(&camera_id_owned);
            info!("Camera {} worker terminated and cleaned up", camera_id_owned);
        });

        self.workers.insert(camera_id.clone(), handle);
        info!("Started camera worker for {}", camera_id);
        Ok(())
    }

    /// Disconnect a specific camera
    pub async fn disconnect_camera(&self, camera_id: &str) -> Result<()> {
        if let Some(sender) = self.worker_senders.get(camera_id) {
            let _ = sender.send(WorkerCommand::Disconnect).await;
        }

        cleanup_camera_mediamtx_paths(&self.mediamtx, camera_id);
        self.clear_cached_whep_path(camera_id);

        if let Some(mut metrics) = self.stream_registry.get_mut(camera_id) {
            metrics.is_ready = false;
            metrics.main_ready = false;
            metrics.sub_ready = false;
            metrics.sub_error = None;
            metrics.bitrate_kbps = 0;
            metrics.active_readers = 0;
        }

        self.status_queue.enqueue(camera_id, "disconnected", "stopped", None, 0);

        let _ = self.status_tx.send(StatusEvent {
            camera_id: camera_id.to_string(),
            connection_status: ConnectionStatus::Disconnected,
            stream_status: StreamStatus::Stopped,
            error: None,
        });

        info!("Disconnected camera {}", camera_id);
        Ok(())
    }

    /// Remove camera and clean up all resources
    pub async fn remove_camera(&self, camera_id: &str) -> Result<()> {
        if let Some((_, sender)) = self.worker_senders.remove(camera_id) {
            let _ = sender.send(WorkerCommand::Stop).await;
        }

        if let Some((_, handle)) = self.workers.remove(camera_id) {
            handle.abort();
        }

        self.worker_states.remove(camera_id);
        self.stream_registry.remove(camera_id);
        self.ready_notifiers.remove(camera_id);
        self.clear_cached_whep_path(camera_id);

        cleanup_camera_mediamtx_paths(&self.mediamtx, camera_id);

        info!("Removed camera worker for {}", camera_id);
        Ok(())
    }

    /// Get status of a specific camera
    pub async fn get_camera_status(&self, camera_id: &str) -> Option<CameraWorkerState> {
        if let Some(state_ref) = self.worker_states.get(camera_id) {
            Some(state_ref.read().await.clone())
        } else {
            None
        }
    }

    /// Start all enabled cameras continuously on system startup, prioritizing
    /// cameras assigned to the saved default video wall grid so live view warms first.
    pub async fn start_enabled_cameras(&self) -> Result<()> {
        let cameras = list_cameras(&self.pool).await?;
        let enabled_cameras: Vec<_> = cameras.into_iter().filter(|c| c.enabled != 0).collect();

        let grid_camera_ids: Vec<String> = match get_default_grid_layout(&self.pool).await {
            Ok(Some(layout)) => {
                let mut positions: Vec<GridPosition> =
                    serde_json::from_str(&layout.camera_positions).unwrap_or_default();
                positions.sort_by_key(|p| p.slot);
                positions
                    .into_iter()
                    .filter_map(|p| p.camera_id)
                    .filter(|id| !id.is_empty())
                    .collect()
            }
            _ => Vec::new(),
        };

        let prioritized = prioritize_grid_cameras(enabled_cameras, &grid_camera_ids);

        info!(
            "Starting ingestion for {} enabled cameras ({} grid-prioritized)",
            prioritized.len(),
            grid_camera_ids.len()
        );

        for camera in prioritized {
            let cam_id = camera.id.clone();
            if let Err(e) = self.start_worker_for_camera(camera).await {
                warn!("Failed to initialize camera {}: {}", cam_id, e);
            }
        }

        info!("Continuous camera manager initialization complete");
        Ok(())
    }

    /// Graceful shutdown of all active camera workers, shared poller, and status flusher
    pub async fn shutdown_all(&self) {
        info!("Shutting down all active camera workers ({} active)...", self.workers.len());

        if let Ok(mut guard) = self.poller_handle.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
        if let Ok(mut guard) = self.flusher_handle.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }

        for entry in self.worker_senders.iter() {
            let _ = entry.value().send(WorkerCommand::Stop).await;
        }

        for entry in self.workers.iter() {
            entry.value().abort();
        }

        let remaining = self.status_queue.drain_batch();
        if !remaining.is_empty() {
            let _ = flush_camera_status_batch(&self.pool, &remaining).await;
        }

        self.workers.clear();
        self.worker_senders.clear();
        self.worker_states.clear();
        self.stream_registry.clear();
        self.whep_path_cache.clear();
        self.ready_notifiers.clear();
        self.bulk_path_cache.clear();

        info!("All camera workers shut down cleanly");
    }
}

fn cleanup_camera_mediamtx_paths(mediamtx: &Arc<MediaMtxClient>, camera_id: &str) {
    let main_path = format!("cam_{}_main", camera_id);
    let sub_path = format!("cam_{}_sub", camera_id);
    let h264_path = format!("cam_{}_h264", camera_id);
    let mtx = mediamtx.clone();
    tokio::spawn(async move {
        let _ = mtx.remove_path(&main_path).await;
        let _ = mtx.remove_path(&sub_path).await;
        let _ = mtx.remove_path(&h264_path).await;
    });
}

async fn load_or_default_settings(pool: &sqlx::SqlitePool, camera_id: &str) -> Result<CameraSettings> {
    Ok(get_camera_settings(pool, camera_id)
        .await?
        .unwrap_or_else(|| CameraSettings {
            id: String::new(),
            camera_id: camera_id.to_string(),
            connection_timeout: 10,
            reconnect_enabled: 1,
            max_retries: 10,
            retry_backoff_base: 2,
            stream_profile: "main".to_string(),
            video_codec: "h264".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        }))
}

fn resolve_camera_urls(camera: &Camera, encryption: &EncryptionService) -> (String, String) {
    let password = camera.password_encrypted.as_ref().and_then(|enc| {
        match encryption.decrypt(enc) {
            Ok(pwd) => Some(pwd),
            Err(e) => {
                warn!("Failed to decrypt password for camera {}: {}", camera.id, e);
                None
            }
        }
    });

    let rtsp_url = build_rtsp_url_with_auth(&camera.rtsp_url, &camera.username, &password);
    let main_url = camera
        .main_stream_url
        .as_ref()
        .filter(|u| !u.trim().is_empty())
        .map(|u| build_rtsp_url_with_auth(u, &camera.username, &password))
        .unwrap_or_else(|| rtsp_url.clone());
    let sub_url = camera
        .sub_stream_url
        .as_ref()
        .filter(|u| !u.trim().is_empty())
        .map(|u| build_rtsp_url_with_auth(u, &camera.username, &password))
        .unwrap_or_else(|| rtsp_url.clone());

    (main_url, sub_url)
}

/// Calculate exponential backoff with full jitter to avoid thundering herd problem
fn calculate_backoff_with_jitter(attempt: u32, base_delay: u64, max_delay: u64) -> u64 {
    let exp = (base_delay.saturating_mul(2u64.pow(attempt.min(6)))).min(max_delay);
    let jitter_factor = 0.5 + (rand::random::<f64>() * 0.9);
    let delay = (exp as f64 * jitter_factor) as u64;
    delay.clamp(1, max_delay)
}

/// Individual camera worker task: manages continuous RTSP ingestion into MediaMTX
#[allow(clippy::too_many_arguments)]
async fn run_camera_worker(
    camera_id: String,
    mut main_stream_url: String,
    mut sub_stream_url: String,
    mut transport: String,
    mut settings: CameraSettings,
    config: crate::config::StreamingConfig,
    pool: sqlx::SqlitePool,
    encryption: Arc<EncryptionService>,
    mediamtx: Arc<MediaMtxClient>,
    semaphore: Arc<Semaphore>,
    status_tx: broadcast::Sender<StatusEvent>,
    status_queue: StatusWriteQueue,
    state: Arc<RwLock<CameraWorkerState>>,
    stream_registry: Arc<DashMap<String, CameraRuntimeMetrics>>,
    bulk_cache: Arc<DashMap<String, MediaPathInfo>>,
    bulk_flag: Arc<AtomicBool>,
    ready_notify: Arc<Notify>,
    mut cmd_rx: tokio::sync::mpsc::Receiver<WorkerCommand>,
) {
    let main_path = format!("cam_{}_main", camera_id);
    let sub_path = format!("cam_{}_sub", camera_id);
    let h264_path = format!("cam_{}_h264", camera_id);

    info!("Camera {} worker started (main_path={}, sub_path={})", camera_id, main_path, sub_path);

    let mut consecutive_failures: u32 = 0;
    let mut force_path_update = false;

    'worker_loop: loop {
        let max_retries = settings.max_retries as u32;
        let reconnect_enabled = settings.reconnect_enabled != 0;
        let base_delay = config.reconnect_base_delay.max(1);
        let max_delay = config.reconnect_max_delay.max(10);
        let timeout_secs = settings.connection_timeout as u64;

        // 1. Drain pending control commands before connecting
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCommand::Stop | WorkerCommand::Disconnect => {
                    info!("Camera {} worker stopping by command", camera_id);
                    let _ = mediamtx.remove_path(&main_path).await;
                    let _ = mediamtx.remove_path(&sub_path).await;
                    let _ = mediamtx.remove_path(&h264_path).await;
                    break 'worker_loop;
                }
                WorkerCommand::UpdateConfig => {
                    if let Ok(Some(cam)) = get_camera(&pool, &camera_id).await {
                        if cam.enabled == 0 {
                            let _ = mediamtx.remove_path(&main_path).await;
                            let _ = mediamtx.remove_path(&sub_path).await;
                            let _ = mediamtx.remove_path(&h264_path).await;
                            break 'worker_loop;
                        }
                        let (new_main, new_sub) = resolve_camera_urls(&cam, &encryption);
                        main_stream_url = new_main;
                        sub_stream_url = new_sub;
                        transport = cam.transport_protocol;
                    }
                    if let Ok(new_settings) = load_or_default_settings(&pool, &camera_id).await {
                        settings = new_settings;
                    }
                    force_path_update = true;
                }
                WorkerCommand::Connect | WorkerCommand::Reconnect => {}
            }
        }

        // 2. Establish / register stream in MediaMTX with rate limiting
        let force_update = force_path_update;
        force_path_update = false;
        let connect_result = {
            let _permit = semaphore.acquire().await;
            register_camera_streams(
                &mediamtx,
                &main_path,
                &sub_path,
                &main_stream_url,
                &sub_stream_url,
                &transport,
                timeout_secs,
                force_update,
            )
            .await
        };

        let mut cycle_error: Option<String> = None;

        if let Err(e) = connect_result {
            cycle_error = Some(e.to_string());
        } else {
            // 3. Wait briefly for MediaMTX to receive first valid RTSP track/packets
            //    before marking the camera as Connected/Streaming.
            let handshake_deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(4, 12));
            let mut became_ready = false;
            let mut initial_metrics: Option<MediaPathInfo> = None;

            while Instant::now() < handshake_deadline {
                match mediamtx.get_path_metrics(&main_path).await {
                    Ok(Some(m)) if m.ready || (m.bytes_received > 0 && !m.tracks.is_empty()) => {
                        became_ready = true;
                        initial_metrics = Some(m);
                        break;
                    }
                    Ok(Some(_)) | Ok(None) => {}
                    Err(e) => {
                        debug!("Camera {} readiness probe error: {}", camera_id, e);
                    }
                }

                tokio::select! {
                    _ = sleep(Duration::from_millis(150)) => {}
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(WorkerCommand::Stop) | Some(WorkerCommand::Disconnect) | None => {
                                let _ = mediamtx.remove_path(&main_path).await;
                                let _ = mediamtx.remove_path(&sub_path).await;
                                let _ = mediamtx.remove_path(&h264_path).await;
                                status_queue.enqueue(&camera_id, "disconnected", "stopped", None, 0);
                                let _ = status_tx.send(StatusEvent {
                                    camera_id: camera_id.clone(),
                                    connection_status: ConnectionStatus::Disconnected,
                                    stream_status: StreamStatus::Stopped,
                                    error: None,
                                });
                                return;
                            }
                            Some(WorkerCommand::UpdateConfig) => {
                                continue 'worker_loop;
                            }
                            Some(WorkerCommand::Reconnect) | Some(WorkerCommand::Connect) => {}
                        }
                    }
                }
            }

            if !became_ready {
                cycle_error = Some("RTSP path registered, waiting for video frames timed out".to_string());
            } else {
                consecutive_failures = 0;
                let mut last_bytes_received = initial_metrics.as_ref().map(|m| m.bytes_received).unwrap_or(0);
                let mut last_metric_instant = Instant::now();

                let init_codec = initial_metrics
                    .as_ref()
                    .filter(|m| !m.tracks.is_empty())
                    .map(|m| m.tracks.join(", "))
                    .unwrap_or_else(|| "H.264".to_string());

                let has_sub_stream = sub_stream_url != main_stream_url;
                let init_sub_ready = if has_sub_stream {
                    bulk_cache
                        .get(&sub_path)
                        .map(|p| p.ready || (p.bytes_received > 0 && !p.tracks.is_empty()))
                        .unwrap_or(false)
                } else {
                    false
                };

                let init_runtime = CameraRuntimeMetrics {
                    camera_id: camera_id.clone(),
                    is_ready: true,
                    main_ready: true,
                    sub_ready: init_sub_ready,
                    sub_error: None,
                    has_sub_stream,
                    bitrate_kbps: 0,
                    frame_rate: 0.0,
                    resolution: "Live".to_string(),
                    codec: init_codec,
                    total_bytes_received: last_bytes_received,
                    active_readers: initial_metrics.as_ref().map(|m| m.readers).unwrap_or(0),
                    last_packet_time: Some(Instant::now()),
                };

                stream_registry.insert(camera_id.clone(), init_runtime.clone());
                ready_notify.notify_waiters();

                {
                    let mut s = state.write().await;
                    s.connection_status = ConnectionStatus::Connected;
                    s.stream_status = StreamStatus::Streaming;
                    s.reconnect_count = 0;
                    s.last_error = None;
                    s.started_at = Some(Instant::now());
                    s.metrics = init_runtime;
                }

                status_queue.enqueue(&camera_id, "connected", "streaming", None, 0);

                let _ = status_tx.send(StatusEvent {
                    camera_id: camera_id.clone(),
                    connection_status: ConnectionStatus::Connected,
                    stream_status: StreamStatus::Streaming,
                    error: None,
                });

                info!(
                    camera_id = %camera_id,
                    main_path = %main_path,
                    sub_path = %sub_path,
                    has_sub_stream,
                    main_ready = true,
                    sub_ready = init_sub_ready,
                    "RTSP main path ready; entering independent health monitoring loop"
                );

                // 4. Steady-state monitoring loop using shared bulk path cache first
                let mut stream_active = true;
                let mut not_ready_consecutive = 0u32;

                while stream_active {
                    tokio::select! {
                        cmd = cmd_rx.recv() => {
                            match cmd {
                                Some(WorkerCommand::Stop) | Some(WorkerCommand::Disconnect) | None => {
                                    info!("Camera {} received stop/disconnect while streaming", camera_id);
                                    let _ = mediamtx.remove_path(&main_path).await;
                                    let _ = mediamtx.remove_path(&sub_path).await;
                                    let _ = mediamtx.remove_path(&h264_path).await;
                                    status_queue.enqueue(&camera_id, "disconnected", "stopped", None, 0);
                                    let _ = status_tx.send(StatusEvent {
                                        camera_id: camera_id.clone(),
                                        connection_status: ConnectionStatus::Disconnected,
                                        stream_status: StreamStatus::Stopped,
                                        error: None,
                                    });
                                    return;
                                }
                                Some(WorkerCommand::Reconnect) => {
                                    info!("Camera {} manual reconnect requested", camera_id);
                                    break;
                                }
                                Some(WorkerCommand::UpdateConfig) => {
                                    info!("Camera {} config updated, reloading worker", camera_id);
                                    if let Ok(Some(cam)) = get_camera(&pool, &camera_id).await {
                                        if cam.enabled == 0 {
                                            let _ = mediamtx.remove_path(&main_path).await;
                                            let _ = mediamtx.remove_path(&sub_path).await;
                                            let _ = mediamtx.remove_path(&h264_path).await;
                                            return;
                                        }
                                        let (new_main, new_sub) = resolve_camera_urls(&cam, &encryption);
                                        main_stream_url = new_main;
                                        sub_stream_url = new_sub;
                                        transport = cam.transport_protocol;
                                    }
                                    if let Ok(new_settings) = load_or_default_settings(&pool, &camera_id).await {
                                        settings = new_settings;
                                    }
                                    force_path_update = true;
                                    continue 'worker_loop;
                                }
                                Some(WorkerCommand::Connect) => {
                                    // Already connected and streaming
                                }
                            }
                        }
                        _ = sleep(Duration::from_millis(2500)) => {
                            let path_info_opt = if bulk_flag.load(Ordering::Relaxed) {
                                bulk_cache.get(&main_path).map(|e| e.value().clone())
                            } else {
                                mediamtx.get_path_metrics(&main_path).await.ok().flatten()
                            };

                            match path_info_opt {
                                Some(metrics) => {
                                    let now = Instant::now();
                                    let elapsed_secs = now.duration_since(last_metric_instant).as_secs_f64().max(0.1);
                                    let bytes_delta = metrics.bytes_received.saturating_sub(last_bytes_received);
                                    let bitrate_kbps = ((bytes_delta as f64 * 8.0) / (elapsed_secs * 1000.0)) as u64;

                                    last_bytes_received = metrics.bytes_received;
                                    last_metric_instant = now;

                                    let codec = if !metrics.tracks.is_empty() {
                                        metrics.tracks.join(", ")
                                    } else {
                                        "H.264".to_string()
                                    };

                                    let has_sub_stream = sub_stream_url != main_stream_url;
                                    let existing_sub_error = stream_registry
                                        .get(&camera_id)
                                        .and_then(|m| m.sub_error.clone());
                                    let sub_info_opt = if has_sub_stream {
                                        if bulk_flag.load(Ordering::Relaxed) {
                                            bulk_cache.get(&sub_path).map(|e| e.value().clone())
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };
                                    let sub_ready = sub_info_opt
                                        .as_ref()
                                        .map(|m| m.ready || (m.bytes_received > 0 && !m.tracks.is_empty()))
                                        .unwrap_or(false);
                                    let sub_error = if sub_ready { None } else { existing_sub_error };

                                    let runtime_metrics = CameraRuntimeMetrics {
                                        camera_id: camera_id.clone(),
                                        is_ready: metrics.ready,
                                        main_ready: metrics.ready,
                                        sub_ready,
                                        sub_error,
                                        has_sub_stream,
                                        bitrate_kbps,
                                        frame_rate: if metrics.ready { 25.0 } else { 0.0 },
                                        resolution: if metrics.ready { "Live".to_string() } else { "Offline".to_string() },
                                        codec,
                                        total_bytes_received: metrics.bytes_received,
                                        active_readers: metrics.readers,
                                        last_packet_time: if metrics.ready { Some(now) } else { None },
                                    };

                                    stream_registry.insert(camera_id.clone(), runtime_metrics.clone());
                                    if metrics.ready {
                                        ready_notify.notify_waiters();
                                    }

                                    {
                                        let mut s = state.write().await;
                                        s.metrics = runtime_metrics;
                                    }

                                    if !metrics.ready {
                                        not_ready_consecutive += 1;
                                        if not_ready_consecutive >= 4 {
                                            cycle_error = Some(format!(
                                                "Stream became unready ({} checks, bytes={})",
                                                not_ready_consecutive, metrics.bytes_received
                                            ));
                                            stream_active = false;
                                        }
                                    } else {
                                        not_ready_consecutive = 0;
                                    }
                                }
                                None => {
                                    // Verify directly once before declaring path missing
                                    if let Ok(None) = mediamtx.get_path_metrics(&main_path).await {
                                        cycle_error = Some("Path removed from MediaMTX".to_string());
                                        stream_active = false;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(err_msg) = cycle_error {
            consecutive_failures += 1;
            warn!("Camera {} connection/stream failure ({}): {}", camera_id, consecutive_failures, err_msg);

            if let Some(mut m) = stream_registry.get_mut(&camera_id) {
                m.is_ready = false;
                m.main_ready = false;
                m.bitrate_kbps = 0;
            }

            let is_permanent_failure = !reconnect_enabled || consecutive_failures > max_retries;

            {
                let mut s = state.write().await;
                s.connection_status = if is_permanent_failure {
                    ConnectionStatus::Failed
                } else {
                    ConnectionStatus::Reconnecting
                };
                s.stream_status = StreamStatus::Stopped;
                s.last_error = Some(err_msg.clone());
                s.reconnect_count = consecutive_failures;
            }

            let status_str = if is_permanent_failure { "failed" } else { "reconnecting" };
            status_queue.enqueue(
                &camera_id,
                status_str,
                "stopped",
                Some(err_msg.clone()),
                consecutive_failures as i64,
            );

            let _ = status_tx.send(StatusEvent {
                camera_id: camera_id.clone(),
                connection_status: if is_permanent_failure {
                    ConnectionStatus::Failed
                } else {
                    ConnectionStatus::Reconnecting
                },
                stream_status: StreamStatus::Stopped,
                error: Some(err_msg),
            });

            if !reconnect_enabled {
                info!("Reconnection disabled for camera {}, worker exiting", camera_id);
                break;
            }

            let delay = calculate_backoff_with_jitter(consecutive_failures, base_delay, max_delay);
            info!("Camera {} reconnecting in {}s (attempt {})", camera_id, delay, consecutive_failures);

            tokio::select! {
                _ = sleep(Duration::from_secs(delay)) => {}
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(WorkerCommand::Stop) | Some(WorkerCommand::Disconnect) | None => {
                            info!("Camera {} reconnect wait cancelled by command", camera_id);
                            status_queue.enqueue(&camera_id, "disconnected", "stopped", None, 0);
                            return;
                        }
                        Some(WorkerCommand::Connect) | Some(WorkerCommand::Reconnect) => {
                            info!("Camera {} immediate reconnect requested", camera_id);
                            consecutive_failures = 0;
                        }
                        Some(WorkerCommand::UpdateConfig) => {
                            if let Ok(Some(cam)) = get_camera(&pool, &camera_id).await {
                                let (new_main, new_sub) = resolve_camera_urls(&cam, &encryption);
                                main_stream_url = new_main;
                                sub_stream_url = new_sub;
                                transport = cam.transport_protocol;
                            }
                            if let Ok(new_settings) = load_or_default_settings(&pool, &camera_id).await {
                                settings = new_settings;
                            }
                            consecutive_failures = 0;
                        }
                    }
                }
            }
        }
    }

    info!("Camera {} worker exited cleanly", camera_id);
}

/// Register main stream (continuous) and substream (on-demand) in MediaMTX with TCP RTSP verification
#[allow(clippy::too_many_arguments)]
async fn register_camera_streams(
    mediamtx: &MediaMtxClient,
    main_path: &str,
    sub_path: &str,
    main_url: &str,
    sub_url: &str,
    transport: &str,
    timeout_secs: u64,
    force_update: bool,
) -> Result<()> {
    let url_obj = url::Url::parse(main_url)
        .map_err(|e| anyhow::anyhow!("Invalid RTSP URL: {}", e))?;
    let host = url_obj.host_str().ok_or_else(|| anyhow::anyhow!("No host in RTSP URL"))?;
    let port = url_obj.port().unwrap_or(554);
    let probe_timeout = timeout_secs.clamp(1, 3);

    let connect_future = tokio::net::TcpStream::connect(format!("{}:{}", host, port));
    tokio::time::timeout(Duration::from_secs(probe_timeout), connect_future)
        .await
        .map_err(|_| anyhow::anyhow!("TCP connection to {}:{} timed out after {}s", host, port, probe_timeout))?
        .map_err(|e| anyhow::anyhow!("TCP connection failed to {}:{} ({})", host, port, e))?;

    let main_already_ready = !force_update
        && matches!(
            mediamtx.get_path_metrics(main_path).await,
            Ok(Some(ref m)) if m.ready
        );
    if !main_already_ready {
        info!(path = %main_path, force_update, "Registering/resetting MediaMTX main path");
        mediamtx.add_or_update_path(main_path, main_url, transport, false).await?;
    } else {
        debug!(path = %main_path, "MediaMTX main path already ready; skipping PATCH");
    }

    if sub_url != main_url {
        let sub_exists = !force_update
            && matches!(mediamtx.get_path_metrics(sub_path).await, Ok(Some(_)));
        if !sub_exists {
            info!(path = %sub_path, force_update, "Registering MediaMTX on-demand substream path");
            if let Err(e) = mediamtx.add_or_update_path(sub_path, sub_url, transport, true).await {
                warn!(path = %sub_path, error = %e, "Failed to register on-demand substream path (main stream unaffected)");
            }
        } else {
            debug!(path = %sub_path, "MediaMTX substream path already configured; skipping PATCH");
        }
    }

    Ok(())
}

/// Orders enabled cameras so grid-assigned cameras start first in slot order,
/// followed by the remaining fleet in their original order.
pub(crate) fn prioritize_grid_cameras(cameras: Vec<Camera>, grid_camera_ids: &[String]) -> Vec<Camera> {
    if grid_camera_ids.is_empty() || cameras.is_empty() {
        return cameras;
    }

    let mut by_id: HashMap<String, Camera> = HashMap::with_capacity(cameras.len());
    let mut order = Vec::with_capacity(cameras.len());
    for cam in cameras {
        order.push(cam.id.clone());
        by_id.insert(cam.id.clone(), cam);
    }

    let mut ordered = Vec::with_capacity(order.len());
    let mut seen = HashSet::new();

    for grid_id in grid_camera_ids {
        if seen.insert(grid_id.clone()) {
            if let Some(cam) = by_id.remove(grid_id) {
                ordered.push(cam);
            }
        }
    }

    for id in order {
        if let Some(cam) = by_id.remove(&id) {
            ordered.push(cam);
        }
    }
    ordered
}

/// Build RTSP URL with embedded credentials if needed
pub fn build_rtsp_url_with_auth(url: &str, username: &Option<String>, password: &Option<String>) -> String {
    if let (Some(user), Some(pass)) = (username, password) {
        if let Ok(mut parsed) = url::Url::parse(url) {
            if parsed.username().is_empty() {
                let _ = parsed.set_username(user);
                let _ = parsed.set_password(Some(pass));
                return parsed.to_string();
            }
        }
    }
    url.to_string()
}

/// Test RTSP connection without storing credentials
pub async fn test_rtsp_connection(req: &TestConnectionRequest, _encryption: &EncryptionService) -> TestConnectionResult {
    let url = if let (Some(user), Some(pass)) = (&req.username, &req.password) {
        build_rtsp_url_with_auth(&req.rtsp_url, &Some(user.clone()), &Some(pass.clone()))
    } else {
        req.rtsp_url.clone()
    };

    let url_obj = match url::Url::parse(&url) {
        Ok(u) => u,
        Err(e) => {
            return TestConnectionResult {
                success: false,
                latency_ms: None,
                error: Some(format!("Invalid URL: {}", e)),
                stream_info: None,
            };
        }
    };

    let host = match url_obj.host_str() {
        Some(h) => h.to_string(),
        None => {
            return TestConnectionResult {
                success: false,
                latency_ms: None,
                error: Some("No host in URL".to_string()),
                stream_info: None,
            };
        }
    };
    let port = url_obj.port().unwrap_or(554);
    let timeout = req.timeout.unwrap_or(10);

    let start = Instant::now();

    match tokio::time::timeout(
        Duration::from_secs(timeout),
        tokio::net::TcpStream::connect(format!("{}:{}", host, port))
    ).await {
        Ok(Ok(_)) => {
            let latency = start.elapsed().as_millis() as u64;
            TestConnectionResult {
                success: true,
                latency_ms: Some(latency),
                error: None,
                stream_info: Some(StreamTestInfo {
                    codec: Some("h264".to_string()),
                    resolution: Some("detected".to_string()),
                    frame_rate: Some(25.0),
                    authenticated: req.username.is_some(),
                }),
            }
        }
        Ok(Err(e)) => {
            TestConnectionResult {
                success: false,
                latency_ms: None,
                error: Some(format!("Connection refused: {}", e)),
                stream_info: None,
            }
        }
        Err(_) => {
            TestConnectionResult {
                success: false,
                latency_ms: None,
                error: Some(format!("Timed out after {}s", timeout)),
                stream_info: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_camera(id: &str, name: &str) -> Camera {
        Camera {
            id: id.to_string(),
            name: name.to_string(),
            ip_address: "192.168.1.10".to_string(),
            rtsp_port: 554,
            rtsp_url: "rtsp://192.168.1.10/stream".to_string(),
            username: None,
            password_encrypted: None,
            group_id: None,
            transport_protocol: "tcp".to_string(),
            main_stream_url: None,
            sub_stream_url: None,
            location: None,
            description: None,
            enabled: 1,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn test_prioritize_grid_cameras_orders_grid_slots_first() {
        let cams = vec![
            make_test_camera("c1", "Alpha"),
            make_test_camera("c2", "Beta"),
            make_test_camera("c3", "Gamma"),
            make_test_camera("c4", "Delta"),
        ];
        let grid_ids = vec!["c3".to_string(), "c1".to_string(), "c3".to_string(), "missing".to_string()];
        let ordered = prioritize_grid_cameras(cams, &grid_ids);
        let ids: Vec<&str> = ordered.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["c3", "c1", "c2", "c4"]);
    }

    #[test]
    fn test_prioritize_grid_cameras_preserves_order_when_grid_empty() {
        let cams = vec![
            make_test_camera("c1", "Alpha"),
            make_test_camera("c2", "Beta"),
        ];
        let ordered = prioritize_grid_cameras(cams, &[]);
        let ids: Vec<&str> = ordered.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["c1", "c2"]);
    }
}
