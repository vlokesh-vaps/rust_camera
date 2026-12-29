use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

/// Real-time streaming metrics detected from valid video packets and stream probe
#[derive(Debug, Clone, serde::Serialize)]
pub struct CameraRuntimeMetrics {
    pub camera_id: String,
    pub is_ready: bool,
    pub main_ready: bool,
    pub sub_ready: bool,
    pub main_error: Option<String>,
    pub sub_error: Option<String>,
    pub has_sub_stream: bool,
    pub main_source_active: bool,
    pub sub_source_active: bool,
    pub main_codec: Option<String>,
    pub sub_codec: Option<String>,
    pub main_resolution: Option<String>,
    pub sub_resolution: Option<String>,
    pub main_fps: Option<f64>,
    pub sub_fps: Option<f64>,
    pub main_bitrate_kbps: u64,
    pub sub_bitrate_kbps: u64,
    pub substream_target_ok: Option<bool>,
    pub substream_validation_note: Option<String>,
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
            main_error: None,
            sub_error: None,
            has_sub_stream: false,
            main_source_active: false,
            sub_source_active: false,
            main_codec: None,
            sub_codec: None,
            main_resolution: None,
            sub_resolution: None,
            main_fps: None,
            sub_fps: None,
            main_bitrate_kbps: 0,
            sub_bitrate_kbps: 0,
            substream_target_ok: None,
            substream_validation_note: None,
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
    worker_tokens: Arc<DashMap<String, u64>>,
    next_worker_token: Arc<AtomicU64>,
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
    probe_semaphore: Arc<Semaphore>,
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
        let probe_semaphore = Arc::new(Semaphore::new(4));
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
            worker_tokens: Arc::new(DashMap::new()),
            next_worker_token: Arc::new(AtomicU64::new(1)),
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
            probe_semaphore,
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

    /// Snapshot all runtime camera metrics
    pub fn list_camera_metrics(&self) -> Vec<CameraRuntimeMetrics> {
        self.stream_registry
            .iter()
            .map(|r| r.value().clone())
            .collect()
    }

    /// Snapshot all currently cached MediaMTX path metrics
    pub fn list_cached_paths(&self) -> Vec<MediaPathInfo> {
        self.bulk_path_cache
            .iter()
            .map(|r| r.value().clone())
            .collect()
    }

    /// Check whether a worker task is already running for this camera
    pub fn is_worker_running(&self, camera_id: &str) -> bool {
        self.workers.contains_key(camera_id)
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
            m.is_ready = m.main_ready || m.sub_ready;
        }
    }

    /// Record substream playback readiness
    pub fn record_sub_stream_ready(&self, camera_id: &str) {
        if let Some(mut m) = self.stream_registry.get_mut(camera_id) {
            m.sub_ready = true;
            m.sub_error = None;
            m.is_ready = true;
        }
    }

    /// Record main stream playback failure without affecting substream health
    pub fn record_main_stream_failure(&self, camera_id: &str, reason: String) {
        if let Some(mut m) = self.stream_registry.get_mut(camera_id) {
            m.main_ready = false;
            m.main_error = Some(reason);
            m.is_ready = m.main_ready || m.sub_ready;
        }
    }

    /// Record main stream playback readiness
    pub fn record_main_stream_ready(&self, camera_id: &str) {
        if let Some(mut m) = self.stream_registry.get_mut(camera_id) {
            m.main_ready = true;
            m.main_error = None;
            m.is_ready = true;
        }
    }

    /// Clear cached WHEP path for a specific camera + profile pair
    pub fn clear_cached_whep_path_for_profile(&self, camera_id: &str, profile: &str) {
        let key = format!("{}:{}", camera_id, profile);
        self.whep_path_cache.remove(&key);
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

    /// Explicit user reconnect: forces worker to re-verify/re-establish streams and clears cached WHEP routes.
    pub async fn reconnect_camera(&self, camera_id: &str) -> Result<()> {
        self.clear_cached_whep_path(camera_id);
        if let Some(sender) = self.worker_senders.get(camera_id) {
            let _ = sender.send(WorkerCommand::Reconnect).await;
            info!(camera_id = %camera_id, "Explicit user reconnect dispatched to running worker");
            return Ok(());
        }

        let camera = get_camera(&self.pool, camera_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Camera {} not found", camera_id))?;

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
            has_sub_stream,
            resolution: "Auto".to_string(),
            codec: "H.264".to_string(),
            ..Default::default()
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
        let worker_tokens_ref = self.worker_tokens.clone();
        let worker_states_ref = self.worker_states.clone();
        let worker_senders_ref = self.worker_senders.clone();
        let stream_registry_ref = self.stream_registry.clone();
        let whep_cache_ref = self.whep_path_cache.clone();
        let bulk_cache_ref = self.bulk_path_cache.clone();
        let bulk_flag_ref = self.bulk_cache_populated.clone();
        let camera_id_owned = camera_id.clone();
        let streaming_config = self.config.clone();
        let mediamtx = self.mediamtx.clone();
        let semaphore = self.connection_semaphore.clone();
        let probe_semaphore = self.probe_semaphore.clone();
        let token = self.next_worker_token.fetch_add(1, Ordering::Relaxed);
        self.worker_tokens.insert(camera_id.clone(), token);
        let start_barrier = Arc::new(Notify::new());
        let start_barrier_worker = start_barrier.clone();

        let handle = tokio::spawn(async move {
            start_barrier_worker.notified().await;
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
                probe_semaphore,
                status_tx,
                status_queue,
                initial_state,
                stream_registry_ref,
                whep_cache_ref,
                bulk_cache_ref,
                bulk_flag_ref,
                ready_notify,
                cmd_rx,
            )
            .await;

            // Only clean up maps if we are still the active worker generation for this camera
            let is_current = worker_tokens_ref
                .get(&camera_id_owned)
                .map(|t| *t.value() == token)
                .unwrap_or(false);
            if is_current {
                worker_tokens_ref.remove(&camera_id_owned);
                workers_ref.remove(&camera_id_owned);
                worker_states_ref.remove(&camera_id_owned);
                worker_senders_ref.remove(&camera_id_owned);
            }
            info!("Camera {} worker terminated and cleaned up", camera_id_owned);
        });

        self.workers.insert(camera_id.clone(), handle);
        start_barrier.notify_one();
        info!("Started camera worker for {}", camera_id);
        Ok(())
    }

    /// Disconnect a specific camera
    pub async fn disconnect_camera(&self, camera_id: &str) -> Result<()> {
        self.worker_tokens.remove(camera_id);
        if let Some((_, sender)) = self.worker_senders.remove(camera_id) {
            let _ = sender.try_send(WorkerCommand::Disconnect);
        }
        if let Some((_, handle)) = self.workers.remove(camera_id) {
            handle.abort();
        }
        self.worker_states.remove(camera_id);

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
        self.worker_tokens.remove(camera_id);
        if let Some((_, sender)) = self.worker_senders.remove(camera_id) {
            let _ = sender.try_send(WorkerCommand::Stop);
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
        self.worker_tokens.clear();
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
    let sub_h264_path = format!("cam_{}_sub_h264", camera_id);
    let mtx = mediamtx.clone();
    tokio::spawn(async move {
        let _ = mtx.remove_path(&main_path).await;
        let _ = mtx.remove_path(&sub_path).await;
        let _ = mtx.remove_path(&h264_path).await;
        let _ = mtx.remove_path(&sub_h264_path).await;
    });
}

async fn load_or_default_settings(pool: &sqlx::SqlitePool, camera_id: &str) -> Result<CameraSettings> {
    let loaded = match get_camera_settings(pool, camera_id).await {
        Ok(opt) => opt,
        Err(e) => {
            warn!(
                camera_id = %camera_id,
                error = %e,
                "Failed to decode camera_settings row; falling back to defaults"
            );
            None
        }
    };
    Ok(loaded.unwrap_or_else(|| CameraSettings {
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

/// Probe a local MediaMTX or RTSP stream via ffprobe (bounded by caller semaphore or timeout).
#[derive(Debug, Clone)]
pub struct ProbedStreamDetails {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub resolution: String,
    pub fps: f64,
}

pub fn normalize_codec_name(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "hevc" || lower == "h265" || lower == "h.265" {
        "H.265".to_string()
    } else if lower == "h264" || lower == "avc" || lower == "h.264" {
        "H.264".to_string()
    } else if lower.is_empty() {
        "Unknown".to_string()
    } else {
        raw.trim().to_uppercase()
    }
}

pub fn parse_fps_fraction(fps_str: &str) -> f64 {
    let trimmed = fps_str.trim();
    if trimmed.is_empty() || trimmed == "0/0" {
        return 0.0;
    }
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        let num = num_s.parse::<f64>().unwrap_or(0.0);
        let den = den_s.parse::<f64>().unwrap_or(0.0);
        if den > 0.0 && num > 0.0 {
            let fps = (num / den * 100.0).round() / 100.0;
            if fps <= 120.0 {
                return fps;
            }
        }
        return 0.0;
    }
    let val = trimmed.parse::<f64>().unwrap_or(0.0);
    if val > 0.0 && val <= 120.0 {
        (val * 100.0).round() / 100.0
    } else {
        0.0
    }
}

pub fn validate_substream_target(codec: &str, width: u32, height: u32, fps: f64) -> (bool, String) {
    let mut notes = Vec::new();
    let norm_codec = normalize_codec_name(codec);
    if norm_codec != "H.264" {
        notes.push(format!("codec is {} (target H.264)", norm_codec));
    }
    if width > 0 && height > 0 && (width != 640 || height != 360) {
        notes.push(format!("resolution is {}x{} (target 640x360)", width, height));
    }
    if fps > 0.0 && !(9.5..=15.5).contains(&fps) {
        notes.push(format!("fps is {:.1} (target 10-15)", fps));
    }
    if notes.is_empty() {
        (true, "Matches grid target (H.264, 640x360, 10-15 fps)".to_string())
    } else {
        (false, notes.join("; "))
    }
}

fn resolve_ffprobe_binary() -> std::path::PathBuf {
    let candidates = [
        std::path::PathBuf::from("bin/ffprobe.exe"),
        std::path::PathBuf::from("../bin/ffprobe.exe"),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let p1 = parent.join("bin").join("ffprobe.exe");
            if p1.exists() {
                return p1;
            }
            let p2 = parent.join("ffprobe.exe");
            if p2.exists() {
                return p2;
            }
        }
    }
    for c in candidates {
        if c.exists() {
            return c;
        }
    }
    std::path::PathBuf::from("ffprobe")
}

async fn probe_rtsp_stream_details(rtsp_url: &str, transport: &str, timeout_secs: u64) -> Option<ProbedStreamDetails> {
    let ffprobe_bin = resolve_ffprobe_binary();
    let rtsp_transport = if transport.eq_ignore_ascii_case("udp") { "udp" } else { "tcp" };
    let socket_timeout_us = (timeout_secs.clamp(2, 6) * 1_000_000).to_string();

    let lower_url = rtsp_url.trim().to_ascii_lowercase();
    let is_hls = lower_url.starts_with("http://") || lower_url.starts_with("https://");
    let mut cmd = tokio::process::Command::new(&ffprobe_bin);
    let mut args: Vec<&str> = vec!["-v", "error"];
    if !is_hls {
        args.extend(["-rtsp_transport", rtsp_transport, "-timeout", &socket_timeout_us]);
    } else {
        args.extend(["-rw_timeout", &socket_timeout_us]);
    }
    args.extend([
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=codec_name,width,height,avg_frame_rate,r_frame_rate",
        "-of",
        "json",
        "-analyzeduration",
        "1000000",
        "-probesize",
        "500000",
        rtsp_url,
    ]);
    cmd.args(&args);
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(
        Duration::from_secs(timeout_secs.clamp(2, 6)),
        cmd.output(),
    )
    .await
    .ok()?
    .ok()?;

    if !output.status.success() {
        return None;
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let stream = val.get("streams")?.as_array()?.first()?;
    let codec_raw = stream.get("codec_name").and_then(|v| v.as_str()).unwrap_or("");
    let width = stream.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = stream.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let avg_fps = stream
        .get("avg_frame_rate")
        .and_then(|v| v.as_str())
        .map(parse_fps_fraction)
        .unwrap_or(0.0);
    let r_fps = stream
        .get("r_frame_rate")
        .and_then(|v| v.as_str())
        .map(parse_fps_fraction)
        .unwrap_or(0.0);
    let fps = if avg_fps > 0.0 { avg_fps } else { r_fps };
    let resolution = if width > 0 && height > 0 {
        format!("{}x{}", width, height)
    } else {
        "Unknown".to_string()
    };

    Some(ProbedStreamDetails {
        codec: normalize_codec_name(codec_raw),
        width,
        height,
        resolution,
        fps,
    })
}

fn spawn_local_stream_probe(
    camera_id: String,
    is_sub: bool,
    local_rtsp_url: String,
    probe_semaphore: Arc<Semaphore>,
    stream_registry: Arc<DashMap<String, CameraRuntimeMetrics>>,
) {
    tokio::spawn(async move {
        let Ok(_permit) = probe_semaphore.acquire().await else {
            return;
        };
        if let Some(details) = probe_rtsp_stream_details(&local_rtsp_url, "tcp", 4).await {
            if let Some(mut m) = stream_registry.get_mut(&camera_id) {
                if is_sub {
                    let (ok, note) = validate_substream_target(
                        &details.codec,
                        details.width,
                        details.height,
                        details.fps,
                    );
                    m.sub_codec = Some(details.codec.clone());
                    m.sub_resolution = Some(details.resolution.clone());
                    m.sub_fps = if details.fps > 0.0 { Some(details.fps) } else { None };
                    m.substream_target_ok = Some(ok);
                    m.substream_validation_note = Some(note);
                    if !m.main_ready || m.main_codec.is_none() {
                        m.codec = details.codec;
                        m.resolution = details.resolution;
                        if details.fps > 0.0 {
                            m.frame_rate = details.fps;
                        }
                    }
                } else {
                    m.main_codec = Some(details.codec.clone());
                    m.main_resolution = Some(details.resolution.clone());
                    m.main_fps = if details.fps > 0.0 { Some(details.fps) } else { None };
                    m.codec = details.codec;
                    m.resolution = details.resolution;
                    if details.fps > 0.0 {
                        m.frame_rate = details.fps;
                    }
                }
            }
        }
    });
}

fn is_media_path_ready(info: &MediaPathInfo) -> bool {
    info.ready || (info.bytes_received > 0 && !info.tracks.is_empty())
}

fn format_tracks_codec(tracks: &[String]) -> String {
    if tracks.is_empty() {
        return "H.264".to_string();
    }
    tracks
        .iter()
        .map(|t| {
            let u = t.to_ascii_uppercase();
            if u.contains("H265") || u.contains("HEVC") {
                "H.265".to_string()
            } else if u.contains("H264") || u.contains("AVC") {
                "H.264".to_string()
            } else {
                t.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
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
    probe_semaphore: Arc<Semaphore>,
    status_tx: broadcast::Sender<StatusEvent>,
    status_queue: StatusWriteQueue,
    state: Arc<RwLock<CameraWorkerState>>,
    stream_registry: Arc<DashMap<String, CameraRuntimeMetrics>>,
    whep_cache: Arc<DashMap<String, String>>,
    bulk_cache: Arc<DashMap<String, MediaPathInfo>>,
    bulk_flag: Arc<AtomicBool>,
    ready_notify: Arc<Notify>,
    mut cmd_rx: tokio::sync::mpsc::Receiver<WorkerCommand>,
) {
    let main_path = format!("cam_{}_main", camera_id);
    let sub_path = format!("cam_{}_sub", camera_id);
    let h264_path = format!("cam_{}_h264", camera_id);
    let sub_h264_path = format!("cam_{}_sub_h264", camera_id);

    info!("Camera {} worker started (main_path={}, sub_path={})", camera_id, main_path, sub_path);

    let mut consecutive_failures: u32 = 0;
    let mut force_path_update = false;

    'worker_loop: loop {
        let max_retries = settings.max_retries as u32;
        let reconnect_enabled = settings.reconnect_enabled != 0;
        let base_delay = config.reconnect_base_delay.max(1);
        let max_delay = config.reconnect_max_delay.max(10);
        let timeout_secs = settings.connection_timeout as u64;
        let has_sub_stream = sub_stream_url != main_stream_url;

        // 1. Drain pending control commands before connecting
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCommand::Stop | WorkerCommand::Disconnect => {
                    info!("Camera {} worker stopping by command", camera_id);
                    let _ = mediamtx.remove_path(&main_path).await;
                    let _ = mediamtx.remove_path(&sub_path).await;
                    let _ = mediamtx.remove_path(&h264_path).await;
                    let _ = mediamtx.remove_path(&sub_h264_path).await;
                    status_queue.enqueue(&camera_id, "disconnected", "stopped", None, 0);
                    let _ = status_tx.send(StatusEvent {
                        camera_id: camera_id.clone(),
                        connection_status: ConnectionStatus::Disconnected,
                        stream_status: StreamStatus::Stopped,
                        error: None,
                    });
                    break 'worker_loop;
                }
                WorkerCommand::UpdateConfig => {
                    if let Ok(Some(cam)) = get_camera(&pool, &camera_id).await {
                        if cam.enabled == 0 {
                            let _ = mediamtx.remove_path(&main_path).await;
                            let _ = mediamtx.remove_path(&sub_path).await;
                            let _ = mediamtx.remove_path(&h264_path).await;
                            let _ = mediamtx.remove_path(&sub_h264_path).await;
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
                WorkerCommand::Connect => {}
                WorkerCommand::Reconnect => {
                    force_path_update = true;
                }
            }
        }

        // 2. Establish / register stream in MediaMTX with rate limiting.
        //    When a camera has a separate substream, ingest sub continuously (grid default)
        //    and keep main on-demand so we avoid 2x simultaneous RTSP sessions per camera.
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
            //    on the primary active path (sub_path when dual-stream, main_path when single-stream).
            let handshake_deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(4, 12));
            let fallback_probe_at = Instant::now() + Duration::from_secs((timeout_secs / 2).clamp(2, 5));
            let mut main_fallback_promoted = false;
            let mut init_main_info: Option<MediaPathInfo> = None;
            let mut init_sub_info: Option<MediaPathInfo> = None;
            let mut sub_handshake_error: Option<String> = None;

            while Instant::now() < handshake_deadline {
                if has_sub_stream {
                    if let Ok(Some(m)) = mediamtx.get_path_metrics(&sub_path).await {
                        if is_media_path_ready(&m) {
                            init_sub_info = Some(m);
                            break;
                        }
                    }
                    if main_fallback_promoted || Instant::now() >= fallback_probe_at {
                        if !main_fallback_promoted {
                            main_fallback_promoted = true;
                            sub_handshake_error = Some("Substream timed out during handshake; falling back to main".to_string());
                            warn!(camera_id = %camera_id, sub_path = %sub_path, "Substream not ready yet; activating main fallback");
                            let _ = mediamtx
                                .add_or_update_path_with_close_after(&main_path, &main_stream_url, &transport, false, "15s")
                                .await;
                        }
                        if let Ok(Some(m)) = mediamtx.get_path_metrics(&main_path).await {
                            if is_media_path_ready(&m) {
                                init_main_info = Some(m);
                                break;
                            }
                        }
                    }
                } else {
                    match mediamtx.get_path_metrics(&main_path).await {
                        Ok(Some(m)) if is_media_path_ready(&m) => {
                            init_main_info = Some(m);
                            break;
                        }
                        Ok(Some(_)) | Ok(None) => {}
                        Err(e) => {
                            debug!("Camera {} readiness probe error: {}", camera_id, e);
                        }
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
                                let _ = mediamtx.remove_path(&sub_h264_path).await;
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
                                if let Ok(Some(cam)) = get_camera(&pool, &camera_id).await {
                                    if cam.enabled == 0 {
                                        let _ = mediamtx.remove_path(&main_path).await;
                                        let _ = mediamtx.remove_path(&sub_path).await;
                                        let _ = mediamtx.remove_path(&h264_path).await;
                                        let _ = mediamtx.remove_path(&sub_h264_path).await;
                                        status_queue.enqueue(&camera_id, "disabled", "stopped", None, 0);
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
                            Some(WorkerCommand::Reconnect) => {
                                force_path_update = true;
                                continue 'worker_loop;
                            }
                            Some(WorkerCommand::Connect) => {}
                        }
                    }
                }
            }

            let init_main_ready = init_main_info.as_ref().map(is_media_path_ready).unwrap_or(false);
            let init_sub_ready = init_sub_info.as_ref().map(is_media_path_ready).unwrap_or(false);
            let became_ready = init_main_ready || init_sub_ready;

            if !became_ready {
                cycle_error = Some("RTSP path registered, waiting for video frames timed out".to_string());
            } else {
                consecutive_failures = 0;
                let mut last_main_bytes = init_main_info.as_ref().map(|m| m.bytes_received).unwrap_or(0);
                let mut last_sub_bytes = init_sub_info.as_ref().map(|m| m.bytes_received).unwrap_or(0);
                let mut last_metric_instant = Instant::now();
                let mut sub_probed = false;
                let mut main_probed = false;

                let primary_info = init_sub_info.as_ref().or(init_main_info.as_ref());
                let init_codec = primary_info
                    .map(|m| format_tracks_codec(&m.tracks))
                    .unwrap_or_else(|| "H.264".to_string());

                let init_runtime = CameraRuntimeMetrics {
                    camera_id: camera_id.clone(),
                    is_ready: true,
                    main_ready: init_main_ready,
                    sub_ready: init_sub_ready,
                    main_error: None,
                    sub_error: if init_sub_ready { None } else { sub_handshake_error.clone() },
                    has_sub_stream,
                    main_source_active: init_main_info.as_ref().map(|m| m.source_active).unwrap_or(false),
                    sub_source_active: init_sub_info.as_ref().map(|m| m.source_active).unwrap_or(false),
                    main_codec: init_main_info.as_ref().map(|m| format_tracks_codec(&m.tracks)),
                    sub_codec: init_sub_info.as_ref().map(|m| format_tracks_codec(&m.tracks)),
                    main_resolution: None,
                    sub_resolution: None,
                    main_fps: None,
                    sub_fps: None,
                    main_bitrate_kbps: 0,
                    sub_bitrate_kbps: 0,
                    substream_target_ok: None,
                    substream_validation_note: None,
                    bitrate_kbps: 0,
                    frame_rate: 0.0,
                    resolution: "Probing...".to_string(),
                    codec: init_codec,
                    total_bytes_received: last_main_bytes + last_sub_bytes,
                    active_readers: init_main_info.as_ref().map(|m| m.readers).unwrap_or(0)
                        + init_sub_info.as_ref().map(|m| m.readers).unwrap_or(0),
                    last_packet_time: Some(Instant::now()),
                };

                stream_registry.insert(camera_id.clone(), init_runtime.clone());
                ready_notify.notify_waiters();

                if init_sub_ready {
                    sub_probed = true;
                    spawn_local_stream_probe(
                        camera_id.clone(),
                        true,
                        format!("rtsp://127.0.0.1:8554/{}", sub_path),
                        probe_semaphore.clone(),
                        stream_registry.clone(),
                    );
                }
                if init_main_ready {
                    main_probed = true;
                    spawn_local_stream_probe(
                        camera_id.clone(),
                        false,
                        format!("rtsp://127.0.0.1:8554/{}", main_path),
                        probe_semaphore.clone(),
                        stream_registry.clone(),
                    );
                }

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
                    main_ready = init_main_ready,
                    sub_ready = init_sub_ready,
                    "Camera stream ready; entering independent main/sub health monitoring loop"
                );

                // 4. Steady-state monitoring loop using shared bulk path cache first
                let mut stream_active = true;
                let mut not_ready_consecutive = 0u32;
                let mut sub_unready_consecutive = 0u32;
                let mut main_unready_consecutive = 0u32;
                let mut missing_consecutive = 0u32;

                while stream_active {
                    tokio::select! {
                        cmd = cmd_rx.recv() => {
                            match cmd {
                                Some(WorkerCommand::Stop) | Some(WorkerCommand::Disconnect) | None => {
                                    info!("Camera {} received stop/disconnect while streaming", camera_id);
                                    let _ = mediamtx.remove_path(&main_path).await;
                                    let _ = mediamtx.remove_path(&sub_path).await;
                                    let _ = mediamtx.remove_path(&h264_path).await;
                                    let _ = mediamtx.remove_path(&sub_h264_path).await;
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
                                    force_path_update = true;
                                    break;
                                }
                                Some(WorkerCommand::UpdateConfig) => {
                                    info!("Camera {} config updated, reloading worker", camera_id);
                                    if let Ok(Some(cam)) = get_camera(&pool, &camera_id).await {
                                        if cam.enabled == 0 {
                                            let _ = mediamtx.remove_path(&main_path).await;
                                            let _ = mediamtx.remove_path(&sub_path).await;
                                            let _ = mediamtx.remove_path(&h264_path).await;
                                            let _ = mediamtx.remove_path(&sub_h264_path).await;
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
                                    // Already connected and streaming; never interrupt healthy ingestion
                                }
                            }
                        }
                        _ = sleep(Duration::from_millis(2500)) => {
                            let use_bulk = bulk_flag.load(Ordering::Relaxed);
                            let main_info_opt = if use_bulk {
                                bulk_cache.get(&main_path).map(|e| e.value().clone())
                            } else {
                                mediamtx.get_path_metrics(&main_path).await.ok().flatten()
                            };
                            let sub_info_opt = if has_sub_stream {
                                if use_bulk {
                                    bulk_cache.get(&sub_path).map(|e| e.value().clone())
                                } else {
                                    mediamtx.get_path_metrics(&sub_path).await.ok().flatten()
                                }
                            } else {
                                None
                            };

                            // Handle missing path in MediaMTX (verify directly before tearing down)
                            let primary_missing = if has_sub_stream {
                                sub_info_opt.is_none() && main_info_opt.is_none()
                            } else {
                                main_info_opt.is_none()
                            };
                            if primary_missing {
                                let verified_none = if has_sub_stream {
                                    matches!(mediamtx.get_path_metrics(&sub_path).await, Ok(None))
                                        && matches!(mediamtx.get_path_metrics(&main_path).await, Ok(None))
                                } else {
                                    matches!(mediamtx.get_path_metrics(&main_path).await, Ok(None))
                                };
                                if verified_none {
                                    missing_consecutive += 1;
                                    if missing_consecutive >= 2 {
                                        cycle_error = Some("Path removed from MediaMTX".to_string());
                                        stream_active = false;
                                    }
                                    continue;
                                }
                            }
                            missing_consecutive = 0;

                            let now = Instant::now();
                            let elapsed_secs = now.duration_since(last_metric_instant).as_secs_f64().max(0.1);
                            last_metric_instant = now;

                            let main_bytes = main_info_opt.as_ref().map(|m| m.bytes_received).unwrap_or(0);
                            let sub_bytes = sub_info_opt.as_ref().map(|m| m.bytes_received).unwrap_or(0);
                            let main_bitrate_kbps = ((main_bytes.saturating_sub(last_main_bytes) as f64 * 8.0) / (elapsed_secs * 1000.0)) as u64;
                            let sub_bitrate_kbps = ((sub_bytes.saturating_sub(last_sub_bytes) as f64 * 8.0) / (elapsed_secs * 1000.0)) as u64;
                            last_main_bytes = main_bytes;
                            last_sub_bytes = sub_bytes;

                            let main_ready = main_info_opt.as_ref().map(is_media_path_ready).unwrap_or(false);
                            let sub_ready = sub_info_opt.as_ref().map(is_media_path_ready).unwrap_or(false);
                            let main_source_active = main_info_opt.as_ref().map(|m| m.source_active).unwrap_or(false);
                            let sub_source_active = sub_info_opt.as_ref().map(|m| m.source_active).unwrap_or(false);
                            let main_readers = main_info_opt.as_ref().map(|m| m.readers).unwrap_or(0);

                            // Probe local stream details once per ready stream without adding camera RTSP connections
                            if sub_ready && !sub_probed {
                                sub_probed = true;
                                spawn_local_stream_probe(
                                    camera_id.clone(),
                                    true,
                                    format!("rtsp://127.0.0.1:8554/{}", sub_path),
                                    probe_semaphore.clone(),
                                    stream_registry.clone(),
                                );
                            }
                            if main_ready && !main_probed {
                                main_probed = true;
                                spawn_local_stream_probe(
                                    camera_id.clone(),
                                    false,
                                    format!("rtsp://127.0.0.1:8554/{}", main_path),
                                    probe_semaphore.clone(),
                                    stream_registry.clone(),
                                );
                            }

                            let prev = stream_registry.get(&camera_id).map(|m| m.value().clone());
                            let mut sub_error = prev.as_ref().and_then(|m| m.sub_error.clone());
                            let mut main_error = prev.as_ref().and_then(|m| m.main_error.clone());

                            if has_sub_stream {
                                if sub_ready {
                                    if sub_error.is_some() {
                                        whep_cache.remove(&format!("{}:sub", camera_id));
                                    }
                                    sub_unready_consecutive = 0;
                                    sub_error = None;
                                    // If main was only promoted as fallback and now has no readers, return it to on-demand
                                    if main_fallback_promoted && main_readers == 0 {
                                        main_fallback_promoted = false;
                                        let _ = mediamtx
                                            .add_or_update_path_with_close_after(&main_path, &main_stream_url, &transport, true, "15s")
                                            .await;
                                    }
                                } else {
                                    sub_unready_consecutive += 1;
                                    if sub_unready_consecutive >= 3 {
                                        sub_error = Some(format!(
                                            "Substream unready ({} checks, bytes={})",
                                            sub_unready_consecutive, sub_bytes
                                        ));
                                        if !main_ready && !main_fallback_promoted {
                                            main_fallback_promoted = true;
                                            warn!(camera_id = %camera_id, "Substream down; promoting main path as fallback");
                                            let _ = mediamtx
                                                .add_or_update_path_with_close_after(&main_path, &main_stream_url, &transport, false, "15s")
                                                .await;
                                        }
                                    }
                                }

                                // Main path is on-demand when sub is healthy: idle (0 readers, source inactive) is NOT an error.
                                if main_ready {
                                    main_unready_consecutive = 0;
                                    main_error = None;
                                } else if main_source_active || main_readers > 0 || main_fallback_promoted {
                                    main_unready_consecutive += 1;
                                    if main_unready_consecutive >= 3 {
                                        main_error = Some(format!(
                                            "Main stream unready ({} checks, bytes={})",
                                            main_unready_consecutive, main_bytes
                                        ));
                                    }
                                } else {
                                    main_unready_consecutive = 0;
                                    main_error = None;
                                }
                            } else {
                                if main_ready {
                                    main_unready_consecutive = 0;
                                    main_error = None;
                                } else {
                                    main_unready_consecutive += 1;
                                    if main_unready_consecutive >= 3 {
                                        main_error = Some(format!(
                                            "Main stream unready ({} checks, bytes={})",
                                            main_unready_consecutive, main_bytes
                                        ));
                                    }
                                }
                            }

                            let any_ready = main_ready || sub_ready;
                            let prev_sub_codec = prev.as_ref().and_then(|m| m.sub_codec.clone());
                            let prev_main_codec = prev.as_ref().and_then(|m| m.main_codec.clone());
                            let prev_sub_res = prev.as_ref().and_then(|m| m.sub_resolution.clone());
                            let prev_main_res = prev.as_ref().and_then(|m| m.main_resolution.clone());
                            let prev_sub_fps = prev.as_ref().and_then(|m| m.sub_fps);
                            let prev_main_fps = prev.as_ref().and_then(|m| m.main_fps);

                            let tracks_codec = sub_info_opt
                                .as_ref()
                                .filter(|m| !m.tracks.is_empty())
                                .or_else(|| main_info_opt.as_ref().filter(|m| !m.tracks.is_empty()))
                                .map(|m| format_tracks_codec(&m.tracks));

                            let display_codec = if sub_ready {
                                prev_sub_codec.clone().or(tracks_codec.clone())
                            } else if main_ready {
                                prev_main_codec.clone().or(tracks_codec.clone())
                            } else {
                                prev.as_ref().map(|m| m.codec.clone())
                            }
                            .unwrap_or_else(|| "H.264".to_string());

                            let display_resolution = if main_ready {
                                prev_main_res.clone().or_else(|| prev_sub_res.clone())
                            } else if sub_ready {
                                prev_sub_res.clone().or_else(|| prev_main_res.clone())
                            } else {
                                None
                            }
                            .unwrap_or_else(|| if any_ready { "Live".to_string() } else { "Offline".to_string() });

                            let display_fps = if sub_ready {
                                prev_sub_fps.or(prev_main_fps)
                            } else if main_ready {
                                prev_main_fps.or(prev_sub_fps)
                            } else {
                                None
                            }
                            .unwrap_or(0.0);

                            let runtime_metrics = CameraRuntimeMetrics {
                                camera_id: camera_id.clone(),
                                is_ready: any_ready,
                                main_ready,
                                sub_ready,
                                main_error,
                                sub_error,
                                has_sub_stream,
                                main_source_active,
                                sub_source_active,
                                main_codec: prev_main_codec.or_else(|| {
                                    main_info_opt
                                        .as_ref()
                                        .filter(|m| !m.tracks.is_empty())
                                        .map(|m| format_tracks_codec(&m.tracks))
                                }),
                                sub_codec: prev_sub_codec.or_else(|| {
                                    sub_info_opt
                                        .as_ref()
                                        .filter(|m| !m.tracks.is_empty())
                                        .map(|m| format_tracks_codec(&m.tracks))
                                }),
                                main_resolution: prev_main_res,
                                sub_resolution: prev_sub_res,
                                main_fps: prev_main_fps,
                                sub_fps: prev_sub_fps,
                                main_bitrate_kbps,
                                sub_bitrate_kbps,
                                substream_target_ok: prev.as_ref().and_then(|m| m.substream_target_ok),
                                substream_validation_note: prev.as_ref().and_then(|m| m.substream_validation_note.clone()),
                                bitrate_kbps: if sub_ready && !main_ready {
                                    sub_bitrate_kbps
                                } else if main_ready && !sub_ready {
                                    main_bitrate_kbps
                                } else {
                                    main_bitrate_kbps + sub_bitrate_kbps
                                },
                                frame_rate: display_fps,
                                resolution: display_resolution,
                                codec: display_codec,
                                total_bytes_received: main_bytes + sub_bytes,
                                active_readers: main_readers + sub_info_opt.as_ref().map(|m| m.readers).unwrap_or(0),
                                last_packet_time: if any_ready { Some(now) } else { None },
                            };

                            stream_registry.insert(camera_id.clone(), runtime_metrics.clone());
                            if any_ready {
                                ready_notify.notify_waiters();
                            }

                            {
                                let mut s = state.write().await;
                                s.metrics = runtime_metrics;
                            }

                            if !any_ready {
                                not_ready_consecutive += 1;
                                if not_ready_consecutive >= 4 {
                                    cycle_error = Some(format!(
                                        "Stream became unready ({} checks, main_bytes={}, sub_bytes={})",
                                        not_ready_consecutive, main_bytes, sub_bytes
                                    ));
                                    stream_active = false;
                                }
                            } else {
                                not_ready_consecutive = 0;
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
                m.sub_ready = false;
                m.bitrate_kbps = 0;
                m.main_bitrate_kbps = 0;
                m.sub_bitrate_kbps = 0;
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
                            force_path_update = true;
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
                            force_path_update = true;
                        }
                    }
                }
            }
        }
    }

    info!("Camera {} worker exited cleanly", camera_id);
}

/// Register camera paths in MediaMTX with TCP RTSP verification.
/// When a separate substream URL exists, register `_sub` continuously and `_main` on-demand
/// to prevent unnecessary simultaneous main+sub RTSP sessions during grid playback.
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
        .map_err(|e| anyhow::anyhow!("Invalid stream URL: {}", e))?;
    let host = url_obj.host_str().ok_or_else(|| anyhow::anyhow!("No host in stream URL"))?;
    let default_port = match url_obj.scheme().to_ascii_lowercase().as_str() {
        "https" => 443,
        "http" => 80,
        "rtsps" => 322,
        _ => 554,
    };
    let port = url_obj.port().unwrap_or(default_port);
    let probe_timeout = timeout_secs.clamp(1, 3);

    let connect_future = tokio::net::TcpStream::connect(format!("{}:{}", host, port));
    tokio::time::timeout(Duration::from_secs(probe_timeout), connect_future)
        .await
        .map_err(|_| anyhow::anyhow!("TCP connection to {}:{} timed out after {}s", host, port, probe_timeout))?
        .map_err(|e| anyhow::anyhow!("TCP connection failed to {}:{} ({})", host, port, e))?;

    let has_sub_stream = sub_url != main_url;
    if has_sub_stream {
        let sub_already_ready = !force_update
            && matches!(
                mediamtx.get_path_metrics(sub_path).await,
                Ok(Some(ref m)) if is_media_path_ready(m)
            );
        if !sub_already_ready {
            info!(path = %sub_path, force_update, "Registering MediaMTX continuous substream path");
            if let Err(e) = mediamtx
                .add_or_update_path_with_close_after(sub_path, sub_url, transport, false, "30s")
                .await
            {
                warn!(path = %sub_path, error = %e, "Failed to register substream path");
            }
        } else {
            debug!(path = %sub_path, "MediaMTX substream path already ready; skipping PATCH");
        }

        let main_exists = !force_update
            && matches!(mediamtx.get_path_metrics(main_path).await, Ok(Some(_)));
        if !main_exists {
            info!(path = %main_path, force_update, "Registering MediaMTX on-demand main path");
            mediamtx
                .add_or_update_path_with_close_after(main_path, main_url, transport, true, "15s")
                .await?;
        } else {
            debug!(path = %main_path, "MediaMTX on-demand main path already configured; skipping PATCH");
        }
    } else {
        let main_already_ready = !force_update
            && matches!(
                mediamtx.get_path_metrics(main_path).await,
                Ok(Some(ref m)) if is_media_path_ready(m)
            );
        if !main_already_ready {
            info!(path = %main_path, force_update, "Registering/resetting MediaMTX main path");
            mediamtx
                .add_or_update_path_with_close_after(main_path, main_url, transport, false, "30s")
                .await?;
        } else {
            debug!(path = %main_path, "MediaMTX main path already ready; skipping PATCH");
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
    let scheme = url_obj.scheme().to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => 554,
    };
    let port = url_obj.port().unwrap_or(default_port);
    let timeout = req.timeout.unwrap_or(10);

    let start = Instant::now();

    if scheme == "http" || scheme == "https" {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let mut http_req = client.get(&url);
        if let (Some(u), Some(p)) = (&req.username, &req.password) {
            if !u.is_empty() {
                http_req = http_req.basic_auth(u, Some(p));
            }
        }
        return match http_req.send().await {
            Ok(resp) => {
                let latency = start.elapsed().as_millis() as u64;
                let status = resp.status();
                if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
                    return TestConnectionResult {
                        success: false,
                        latency_ms: Some(latency),
                        error: Some(format!("HLS authentication failed (HTTP {})", status.as_u16())),
                        stream_info: Some(StreamTestInfo {
                            codec: None,
                            resolution: None,
                            frame_rate: None,
                            authenticated: false,
                        }),
                    };
                }
                if !status.is_success() {
                    return TestConnectionResult {
                        success: false,
                        latency_ms: Some(latency),
                        error: Some(format!("HLS endpoint returned HTTP {}", status.as_u16())),
                        stream_info: None,
                    };
                }
                let body = resp.text().await.unwrap_or_default();
                if !body.contains("#EXTM3U") {
                    return TestConnectionResult {
                        success: false,
                        latency_ms: Some(latency),
                        error: Some("URL responded with HTTP 200 but did not return an #EXTM3U HLS playlist".to_string()),
                        stream_info: None,
                    };
                }
                let probed = probe_rtsp_stream_details(&url, "tcp", timeout.clamp(2, 5)).await;
                TestConnectionResult {
                    success: true,
                    latency_ms: Some(latency),
                    error: None,
                    stream_info: Some(StreamTestInfo {
                        codec: probed.as_ref().map(|p| p.codec.clone()),
                        resolution: probed.as_ref().map(|p| p.resolution.clone()),
                        frame_rate: probed.as_ref().and_then(|p| if p.fps > 0.0 { Some(p.fps) } else { None }),
                        authenticated: req.username.is_some(),
                    }),
                }
            }
            Err(e) => TestConnectionResult {
                success: false,
                latency_ms: None,
                error: Some(format!("HLS connection failed: {}", e)),
                stream_info: None,
            },
        };
    }

    match tokio::time::timeout(
        Duration::from_secs(timeout),
        tokio::net::TcpStream::connect(format!("{}:{}", host, port))
    ).await {
        Ok(Ok(mut stream)) => {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let latency = start.elapsed().as_millis() as u64;

            // Send lightweight RTSP DESCRIBE to detect 401/403 credential failures
            let rtsp_path = if url_obj.path().is_empty() { "/" } else { url_obj.path() };
            let query_part = url_obj.query().map(|q| format!("?{}", q)).unwrap_or_default();
            let auth_header = match (&req.username, &req.password) {
                (Some(u), Some(p)) if !u.is_empty() => {
                    use base64::{engine::general_purpose::STANDARD, Engine};
                    format!("Authorization: Basic {}\r\n", STANDARD.encode(format!("{}:{}", u, p)))
                }
                _ => String::new(),
            };
            let describe_req = format!(
                "DESCRIBE rtsp://{}:{}{}{} RTSP/1.0\r\nCSeq: 1\r\nAccept: application/sdp\r\n{}\r\n",
                host, port, rtsp_path, query_part, auth_header
            );
            let mut rtsp_authenticated = req.username.is_some();
            let mut digest_challenge = false;
            if stream.write_all(describe_req.as_bytes()).await.is_ok() {
                let mut buf = [0u8; 1024];
                if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(1200), stream.read(&mut buf)).await {
                    let resp_str = String::from_utf8_lossy(&buf[..n]);
                    if resp_str.starts_with("RTSP/1.") && (resp_str.contains(" 401 ") || resp_str.contains(" 403 ")) {
                        if resp_str.to_ascii_lowercase().contains("www-authenticate: digest") {
                            // Server requires RTSP Digest auth; verify via ffprobe which supports Digest natively
                            digest_challenge = true;
                        } else {
                            return TestConnectionResult {
                                success: false,
                                latency_ms: Some(latency),
                                error: Some("RTSP authentication failed (401/403 Unauthorized)".to_string()),
                                stream_info: Some(StreamTestInfo {
                                    codec: None,
                                    resolution: None,
                                    frame_rate: None,
                                    authenticated: false,
                                }),
                            };
                        }
                    } else if resp_str.starts_with("RTSP/1.") && resp_str.contains(" 200 ") {
                        rtsp_authenticated = true;
                    }
                }
            }

            let transport = req.transport.as_deref().unwrap_or("tcp");
            let probed = probe_rtsp_stream_details(&url, transport, timeout.clamp(2, 5)).await;
            if digest_challenge && probed.is_none() {
                let ffprobe_available = resolve_ffprobe_binary().exists()
                    || std::process::Command::new("ffprobe")
                        .arg("-version")
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok();
                let err_msg = if ffprobe_available {
                    "RTSP Digest authentication failed (401 Unauthorized)".to_string()
                } else {
                    "Server requires RTSP Digest authentication; install ffprobe to verify Digest credentials".to_string()
                };
                return TestConnectionResult {
                    success: false,
                    latency_ms: Some(latency),
                    error: Some(err_msg),
                    stream_info: Some(StreamTestInfo {
                        codec: None,
                        resolution: None,
                        frame_rate: None,
                        authenticated: false,
                    }),
                };
            }
            TestConnectionResult {
                success: true,
                latency_ms: Some(latency),
                error: None,
                stream_info: Some(StreamTestInfo {
                    codec: probed.as_ref().map(|p| p.codec.clone()),
                    resolution: probed.as_ref().map(|p| p.resolution.clone()),
                    frame_rate: probed.as_ref().and_then(|p| if p.fps > 0.0 { Some(p.fps) } else { None }),
                    authenticated: rtsp_authenticated,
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
            nvr_id: None,
            nvr_vendor: None,
            nvr_model: None,
            channel_number: None,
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

    #[test]
    fn test_validate_substream_target_and_codec_normalization() {
        assert_eq!(normalize_codec_name("hevc"), "H.265");
        assert_eq!(normalize_codec_name("h264"), "H.264");
        assert_eq!(parse_fps_fraction("15/1"), 15.0);
        assert_eq!(parse_fps_fraction("30000/1001"), 29.97);

        let (ok, _) = validate_substream_target("h264", 640, 360, 15.0);
        assert!(ok);

        let (bad_hevc, note) = validate_substream_target("hevc", 1920, 1080, 25.0);
        assert!(!bad_hevc);
        assert!(note.contains("H.265"));
        assert!(note.contains("1920x1080"));
    }

    #[tokio::test]
    async fn test_independent_main_and_substream_readiness_and_no_restart_on_whep() {
        let pool = crate::database::create_pool("sqlite::memory:").await.unwrap();
        crate::database::run_migrations(&pool).await.unwrap();
        let enc = Arc::new(EncryptionService::new("test-encryption-key-32chars-long!!").unwrap());
        let mtx = Arc::new(MediaMtxClient::new("127.0.0.1:19997", "127.0.0.1:18889"));
        let cfg = crate::config::StreamingConfig {
            max_concurrent_streams: 10,
            default_stream_timeout: 5,
            reconnect_enabled: true,
            max_reconnect_attempts: 3,
            reconnect_base_delay: 2,
            reconnect_max_delay: 10,
            stream_buffer_size: 1024,
            connection_timeout: 5,
        };
        let (mgr, _rx) = CameraConnectionManager::new(pool.clone(), enc, cfg, mtx);

        let cam = create_camera(
            &pool,
            &CreateCameraRequest {
                name: "Test Cam".to_string(),
                ip_address: "127.0.0.1".to_string(),
                rtsp_port: Some(554),
                rtsp_url: "rtsp://127.0.0.1:19554/main".to_string(),
                username: None,
                password: None,
                group_id: None,
                transport_protocol: Some("tcp".to_string()),
                main_stream_url: Some("rtsp://127.0.0.1:19554/main".to_string()),
                sub_stream_url: Some("rtsp://127.0.0.1:19554/sub".to_string()),
                location: None,
                description: None,
                enabled: Some(true),
            },
            None,
        )
        .await
        .unwrap();

        mgr.stream_registry.insert(
            cam.id.clone(),
            CameraRuntimeMetrics {
                camera_id: cam.id.clone(),
                is_ready: true,
                main_ready: true,
                sub_ready: true,
                has_sub_stream: true,
                ..Default::default()
            },
        );

        // Failing substream must NOT mark healthy main stream offline
        mgr.record_sub_stream_failure(&cam.id, "Substream timeout".to_string());
        let m1 = mgr.get_camera_metrics(&cam.id).unwrap();
        assert!(m1.main_ready);
        assert!(!m1.sub_ready);
        assert!(m1.is_ready);
        assert_eq!(m1.sub_error.as_deref(), Some("Substream timeout"));

        // Failing main stream must NOT mark healthy substream offline
        mgr.record_sub_stream_ready(&cam.id);
        mgr.record_main_stream_failure(&cam.id, "Main timeout".to_string());
        let m2 = mgr.get_camera_metrics(&cam.id).unwrap();
        assert!(!m2.main_ready);
        assert!(m2.sub_ready);
        assert!(m2.is_ready);

        // Simulated running worker must not be restarted by ensure_worker_started
        let dummy_handle = tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        mgr.workers.insert(cam.id.clone(), dummy_handle);
        assert!(mgr.is_worker_running(&cam.id));
        mgr.ensure_worker_started(&cam.id).await.unwrap();
        assert_eq!(mgr.active_worker_count(), 1);
        mgr.shutdown_all().await;
    }
}
