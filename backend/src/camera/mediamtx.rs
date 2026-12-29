use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tracing::{debug, error, info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaPathInfo {
    pub name: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub tracks: Vec<String>,
    #[serde(default)]
    pub bytes_received: u64,
    #[serde(default)]
    pub bytes_sent: u64,
    #[serde(default)]
    pub readers: usize,
    #[serde(default)]
    pub webrtc_readers: usize,
    #[serde(default)]
    pub rtsp_readers: usize,
    #[serde(default)]
    pub source_active: bool,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaPathConfig {
    pub source: Option<String>,
    pub source_on_demand: bool,
    pub rtsp_transport: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WhepAnswer {
    pub sdp: String,
    pub location: Option<String>,
    pub status: u16,
}

/// High-performance asynchronous client for MediaMTX control API and WHEP signaling.
/// Uses HTTP keep-alive connection pooling via reqwest to eliminate per-call TCP setup
/// and properly handle chunked/content-length responses.
#[derive(Debug, Clone)]
pub struct MediaMtxClient {
    http: Client,
    api_base: String,
    whep_base: String,
    hls_base: String,
    whep_timeout: Duration,
}

impl Default for MediaMtxClient {
    fn default() -> Self {
        Self::new("127.0.0.1:9997", "127.0.0.1:8889")
    }
}

impl MediaMtxClient {
    pub fn new(api_addr: &str, whep_addr: &str) -> Self {
        Self::with_hls(api_addr, whep_addr, "127.0.0.1:8888")
    }

    pub fn with_hls(api_addr: &str, whep_addr: &str, hls_addr: &str) -> Self {
        let http = Client::builder()
            .pool_max_idle_per_host(32)
            .pool_idle_timeout(Duration::from_secs(60))
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(5))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            http,
            api_base: normalize_http_base(api_addr),
            whep_base: normalize_http_base(whep_addr),
            hls_base: normalize_http_base(hls_addr),
            whep_timeout: Duration::from_secs(12),
        }
    }

    /// Check if MediaMTX API is reachable and healthy
    pub async fn ping(&self) -> bool {
        let url = format!("{}/v3/paths/list?page=0&itemsPerPage=1", self.api_base);
        match self
            .http
            .get(url)
            .timeout(Duration::from_millis(1200))
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    /// Read the configured path settings from MediaMTX (returns None if 404 or unsupported by mock)
    pub async fn get_path_config(&self, name: &str) -> Result<Option<MediaPathConfig>> {
        let get_url = format!("{}/v3/config/paths/get/{}", self.api_base, name);
        let resp = self
            .http
            .get(&get_url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| anyhow!("MediaMTX get path config failed: {}", e))?;

        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if status != 200 {
            return Err(anyhow!("MediaMTX get path config HTTP {}", status));
        }

        let val: serde_json::Value = resp.json().await?;
        let source = val.get("source").and_then(|v| v.as_str()).map(|s| s.to_string());
        if source.is_none() {
            return Ok(None);
        }
        Ok(Some(MediaPathConfig {
            source,
            source_on_demand: val
                .get("sourceOnDemand")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            rtsp_transport: val
                .get("rtspTransport")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        }))
    }

    /// Add or update a camera RTSP ingestion path in MediaMTX
    pub async fn add_or_update_path(
        &self,
        name: &str,
        source_url: &str,
        transport: &str,
        on_demand: bool,
    ) -> Result<()> {
        self.add_or_update_path_with_close_after(name, source_url, transport, on_demand, "30s")
            .await
    }

    /// Add or update a camera RTSP ingestion path in MediaMTX with configurable on-demand close timeout.
    /// Avoids issuing a PATCH (which reloads the source reader in MediaMTX) if the existing config already matches.
    pub async fn add_or_update_path_with_close_after(
        &self,
        name: &str,
        source_url: &str,
        transport: &str,
        on_demand: bool,
        close_after: &str,
    ) -> Result<()> {
        let is_hls = is_hls_source(source_url);
        let rtsp_transport = if transport.eq_ignore_ascii_case("udp") {
            "udp"
        } else {
            "tcp"
        };

        let payload = if is_hls {
            serde_json::json!({
                "source": source_url,
                "sourceOnDemand": on_demand,
                "sourceOnDemandStartTimeout": "10s",
                "sourceOnDemandCloseAfter": close_after
            })
        } else {
            serde_json::json!({
                "source": source_url,
                "sourceOnDemand": on_demand,
                "rtspTransport": rtsp_transport,
                "sourceOnDemandStartTimeout": "10s",
                "sourceOnDemandCloseAfter": close_after
            })
        };

        let add_url = format!("{}/v3/config/paths/add/{}", self.api_base, name);
        let resp = self
            .http
            .post(&add_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| anyhow!("MediaMTX add request failed: {}", e))?;

        let status = resp.status().as_u16();
        if status == 200 || status == 201 {
            debug!("MediaMTX added path '{}'", name);
            return Ok(());
        }

        if status == 400 || status == 409 {
            if let Ok(Some(existing)) = self.get_path_config(name).await {
                let transport_matches = is_hls
                    || existing.rtsp_transport.as_deref() == Some(rtsp_transport);
                if existing.source.as_deref() == Some(source_url)
                    && existing.source_on_demand == on_demand
                    && transport_matches
                {
                    debug!("MediaMTX path '{}' config unchanged; skipping PATCH to keep ingestion intact", name);
                    return Ok(());
                }
            }

            let patch_url = format!("{}/v3/config/paths/patch/{}", self.api_base, name);
            let patch_resp = self
                .http
                .patch(&patch_url)
                .json(&payload)
                .send()
                .await
                .map_err(|e| anyhow!("MediaMTX patch request failed: {}", e))?;

            let patch_status = patch_resp.status().as_u16();
            if patch_status == 200 {
                debug!("MediaMTX patched path '{}'", name);
                return Ok(());
            }
            let err = patch_resp.text().await.unwrap_or_default();
            return Err(anyhow!("MediaMTX patch failed (HTTP {}): {}", patch_status, err));
        }

        let err = resp.text().await.unwrap_or_default();
        Err(anyhow!("MediaMTX add path failed (HTTP {}): {}", status, err))
    }

    /// Remove a camera ingestion path from MediaMTX
    pub async fn remove_path(&self, name: &str) -> Result<()> {
        let delete_url = format!("{}/v3/config/paths/delete/{}", self.api_base, name);
        let resp = self
            .http
            .delete(&delete_url)
            .send()
            .await
            .map_err(|e| anyhow!("MediaMTX delete request failed: {}", e))?;

        let status = resp.status().as_u16();
        if status == 200 || status == 404 {
            debug!("MediaMTX removed path '{}'", name);
            Ok(())
        } else {
            let err = resp.text().await.unwrap_or_default();
            Err(anyhow!("MediaMTX delete path failed (HTTP {}): {}", status, err))
        }
    }

    /// Get real-time status and metrics of a single path
    pub async fn get_path_metrics(&self, name: &str) -> Result<Option<MediaPathInfo>> {
        let get_url = format!("{}/v3/paths/get/{}", self.api_base, name);
        let resp = self
            .http
            .get(&get_url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| anyhow!("MediaMTX get path failed: {}", e))?;

        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if status != 200 {
            return Err(anyhow!("MediaMTX get path status error: HTTP {}", status));
        }

        let val: serde_json::Value = resp.json().await?;
        Ok(Some(parse_path_info(name.to_string(), &val)))
    }

    /// List all active paths and their real-time metrics in a single bulk HTTP call
    pub async fn list_paths(&self) -> Result<Vec<MediaPathInfo>> {
        let list_url = format!("{}/v3/paths/list?itemsPerPage=1000", self.api_base);
        let resp = self
            .http
            .get(&list_url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| anyhow!("MediaMTX list paths failed: {}", e))?;

        let status = resp.status().as_u16();
        if status != 200 {
            return Err(anyhow!("MediaMTX list paths error: HTTP {}", status));
        }

        let val: serde_json::Value = resp.json().await?;
        let mut results = Vec::new();

        if let Some(items) = val.get("items").and_then(|i| i.as_array()) {
            for item in items {
                let name = match item.get("name").and_then(|n| n.as_str()) {
                    Some(n) if n != "all_others" => n.to_string(),
                    _ => continue,
                };
                results.push(parse_path_info(name, item));
            }
        }

        Ok(results)
    }

    /// Count items returned by a MediaMTX v3 list endpoint (returns None if unavailable)
    async fn count_v3_list_items(&self, endpoint: &str) -> Option<usize> {
        let url = format!("{}{}?itemsPerPage=1000", self.api_base, endpoint);
        let resp = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val: serde_json::Value = resp.json().await.ok()?;
        if let Some(count) = val.get("itemCount").and_then(|v| v.as_u64()) {
            return Some(count as usize);
        }
        val.get("items").and_then(|i| i.as_array()).map(|a| a.len())
    }

    /// Query MediaMTX active WebRTC sessions count
    pub async fn count_webrtc_sessions(&self) -> Option<usize> {
        self.count_v3_list_items("/v3/webrtcsessions/list").await
    }

    /// Query MediaMTX active RTSP client sessions count
    pub async fn count_rtsp_sessions(&self) -> Option<usize> {
        self.count_v3_list_items("/v3/rtspsessions/list").await
    }

    /// WebRTC WHEP negotiation: forwards browser SDP offer to MediaMTX
    pub async fn whep_offer(&self, path_name: &str, sdp_offer: &str) -> Result<WhepAnswer> {
        let whep_url = format!("{}/{}/whep", self.whep_base, path_name);
        let started = std::time::Instant::now();
        let resp = self
            .http
            .post(&whep_url)
            .timeout(self.whep_timeout)
            .header("Content-Type", "application/sdp")
            .body(sdp_offer.to_owned())
            .send()
            .await
            .map_err(|e| {
                let elapsed = started.elapsed().as_secs_f32();
                if e.is_connect() {
                    anyhow!(
                        "MediaMTX WHEP unreachable at {} after {:.1}s (is MediaMTX running on port 8889? Check logs/mediamtx.log): {}",
                        self.whep_base,
                        elapsed,
                        e
                    )
                } else if e.is_timeout() && elapsed < 3.0 {
                    anyhow!(
                        "MediaMTX WHEP connect timed out at {} after {:.1}s (is MediaMTX running on port 8889? Check logs/mediamtx.log)",
                        self.whep_base,
                        elapsed
                    )
                } else if e.is_timeout() {
                    anyhow!(
                        "MediaMTX WHEP timed out after {:.1}s (limit {}s) for path '{}' (source stream or FFmpeg transcoder not ready)",
                        elapsed,
                        self.whep_timeout.as_secs(),
                        path_name
                    )
                } else {
                    anyhow!("MediaMTX WHEP offer failed for '{}': {}", whep_url, e)
                }
            })?;

        let status = resp.status().as_u16();
        let location = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let sdp = resp.text().await.unwrap_or_default();

        Ok(WhepAnswer {
            sdp,
            location,
            status,
        })
    }

    /// WebRTC WHEP PATCH: forwards trickle-ICE candidate updates to MediaMTX
    pub async fn whep_patch(&self, path_name: &str, session_id: &str, candidate: &str) -> Result<()> {
        let whep_url = format!("{}/{}/whep/{}", self.whep_base, path_name, session_id);
        let resp = self
            .http
            .patch(&whep_url)
            .header("Content-Type", "application/trickle-ice-sdpfrag")
            .body(candidate.to_owned())
            .send()
            .await
            .map_err(|e| anyhow!("WHEP PATCH request failed: {}", e))?;

        let status = resp.status().as_u16();
        if status == 200 || status == 204 {
            Ok(())
        } else {
            Err(anyhow!("WHEP PATCH failed (HTTP {})", status))
        }
    }

    /// WebRTC WHEP DELETE: gracefully closes an active WebRTC viewing session
    pub async fn whep_delete(&self, path_name: &str, session_id: &str) -> Result<()> {
        let whep_url = format!("{}/{}/whep/{}", self.whep_base, path_name, session_id);
        let resp = self
            .http
            .delete(&whep_url)
            .send()
            .await
            .map_err(|e| anyhow!("WHEP DELETE request failed: {}", e))?;

        let status = resp.status().as_u16();
        if status == 200 || status == 204 || status == 404 {
            Ok(())
        } else {
            Err(anyhow!("WHEP DELETE failed (HTTP {})", status))
        }
    }

    /// Fetch an HLS playlist (.m3u8) or segment (.m4s/.ts/.mp4) from MediaMTX's local HLS server.
    pub async fn fetch_hls_asset(
        &self,
        path_name: &str,
        asset: &str,
        query: Option<&str>,
    ) -> Result<(u16, String, Vec<u8>)> {
        let clean_asset = asset.trim_start_matches('/');
        if path_name.contains("..")
            || path_name.contains('/')
            || path_name.contains('\\')
            || clean_asset.contains("..")
            || clean_asset.contains('\\')
        {
            return Err(anyhow!("Invalid HLS path or asset"));
        }
        let mut hls_url = format!("{}/{}/{}", self.hls_base, path_name, clean_asset);
        if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
            hls_url.push('?');
            hls_url.push_str(q);
        }

        let resp = self
            .http
            .get(&hls_url)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|e| anyhow!("MediaMTX HLS fetch failed for '{}': {}", hls_url, e))?;

        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_else(|| {
                if clean_asset.ends_with(".m3u8") {
                    "application/vnd.apple.mpegurl"
                } else if clean_asset.ends_with(".ts") {
                    "video/mp2t"
                } else {
                    "video/mp4"
                }
            })
            .to_string();
        let body = resp.bytes().await.unwrap_or_default().to_vec();

        Ok((status, content_type, body))
    }
}

fn is_hls_source(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn normalize_http_base(addr: &str) -> String {
    let trimmed = addr.trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    }
}

fn parse_path_info(name: String, val: &serde_json::Value) -> MediaPathInfo {
    let ready = val.get("ready").and_then(|v| v.as_bool()).unwrap_or(false);
    let bytes_received = val.get("bytesReceived").and_then(|v| v.as_u64()).unwrap_or(0);
    let bytes_sent = val.get("bytesSent").and_then(|v| v.as_u64()).unwrap_or(0);
    let reader_arr = val.get("readers").and_then(|v| v.as_array());
    let readers = reader_arr.map(|a| a.len()).unwrap_or(0);
    let mut webrtc_readers = 0usize;
    let mut rtsp_readers = 0usize;
    if let Some(arr) = reader_arr {
        for item in arr {
            if let Some(kind) = item.get("type").and_then(|t| t.as_str()) {
                if kind.eq_ignore_ascii_case("webRTCSession") {
                    webrtc_readers += 1;
                } else if kind.eq_ignore_ascii_case("rtspSession") || kind.eq_ignore_ascii_case("rtspsSession") {
                    rtsp_readers += 1;
                }
            }
        }
    }
    let tracks = val
        .get("tracks")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    if let Some(s) = item.as_str() {
                        Some(s.to_string())
                    } else if let Some(obj) = item.as_object() {
                        obj.get("codec")
                            .and_then(|c| c.as_str())
                            .or_else(|| obj.get("type").and_then(|t| t.as_str()))
                            .map(|s| s.to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let source_val = val.get("source");
    // In MediaMTX v1.x, an idle on-demand path can still include a source object without an active id
    // or with ready=false and bytesReceived=0. Only count it as actively ingesting when ready or bytes > 0.
    let source_active = ready || bytes_received > 0;
    let source = source_val.and_then(|v| {
        v.as_str().map(|s| s.to_string()).or_else(|| {
            v.get("type").and_then(|t| t.as_str()).map(|s| s.to_string())
        })
    });

    MediaPathInfo {
        name,
        ready,
        tracks,
        bytes_received,
        bytes_sent,
        readers,
        webrtc_readers,
        rtsp_readers,
        source_active,
        source,
    }
}

#[cfg(windows)]
mod win_job {
    use tokio::process::Child;
    use tracing::warn;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    pub struct JobGuard(HANDLE);

    // SAFETY: Windows Job Object handles can be closed/held across threads.
    unsafe impl Send for JobGuard {}
    unsafe impl Sync for JobGuard {}

    impl Drop for JobGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    /// Binds child process to a Windows Job Object configured with KILL_ON_JOB_CLOSE
    /// so MediaMTX can never remain orphaned if the parent desktop app crashes or exits.
    pub fn assign_kill_on_close(child: &Child) -> Option<JobGuard> {
        let raw_proc = child.raw_handle()? as HANDLE;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                warn!("Failed to create Windows Job Object for MediaMTX");
                return None;
            }

            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                warn!("SetInformationJobObject failed for MediaMTX");
                CloseHandle(job);
                return None;
            }

            if AssignProcessToJobObject(job, raw_proc) == 0 {
                warn!("AssignProcessToJobObject failed for MediaMTX");
                CloseHandle(job);
                return None;
            }

            Some(JobGuard(job))
        }
    }
}

/// Process supervisor for MediaMTX binary on Windows
pub struct MediaMtxSupervisor {
    child: Arc<Mutex<Option<Child>>>,
    #[cfg(windows)]
    job_guard: Arc<Mutex<Option<win_job::JobGuard>>>,
    client: MediaMtxClient,
    config_path: PathBuf,
    bin_dir: Option<PathBuf>,
    log_dir: Option<PathBuf>,
}

impl MediaMtxSupervisor {
    pub fn new(config_path: PathBuf) -> Self {
        Self {
            child: Arc::new(Mutex::new(None)),
            #[cfg(windows)]
            job_guard: Arc::new(Mutex::new(None)),
            client: MediaMtxClient::default(),
            config_path,
            bin_dir: None,
            log_dir: None,
        }
    }

    pub fn with_paths(config_path: PathBuf, bin_dir: PathBuf, log_dir: PathBuf) -> Self {
        Self {
            child: Arc::new(Mutex::new(None)),
            #[cfg(windows)]
            job_guard: Arc::new(Mutex::new(None)),
            client: MediaMtxClient::default(),
            config_path,
            bin_dir: Some(bin_dir),
            log_dir: Some(log_dir),
        }
    }

    pub fn client(&self) -> MediaMtxClient {
        self.client.clone()
    }

    fn resolve_binary_path(&self) -> PathBuf {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(ref bin) = self.bin_dir {
            candidates.push(bin.join("mediamtx.exe"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join("bin").join("mediamtx.exe"));
                candidates.push(parent.join("mediamtx.exe"));
                candidates.push(parent.join("resources").join("bin").join("mediamtx.exe"));
            }
        }
        candidates.push(PathBuf::from("bin/mediamtx.exe"));
        candidates.push(PathBuf::from("./mediamtx.exe"));
        candidates.push(PathBuf::from("../bin/mediamtx.exe"));

        candidates
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("mediamtx.exe"))
    }

    fn open_log_stdio(&self) -> (std::process::Stdio, std::process::Stdio) {
        let log_dir = self
            .log_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from("logs"));

        if std::fs::create_dir_all(&log_dir).is_ok() {
            let log_file = log_dir.join("mediamtx.log");
            if let Ok(file_out) = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&log_file)
            {
                if let Ok(file_err) = file_out.try_clone() {
                    return (
                        std::process::Stdio::from(file_out),
                        std::process::Stdio::from(file_err),
                    );
                }
            }
        }

        (std::process::Stdio::null(), std::process::Stdio::null())
    }

    /// Ensures MediaMTX server is running. Spawns if not already reachable.
    pub async fn ensure_started(&self) -> Result<()> {
        if self.client.ping().await {
            info!("MediaMTX is already active and responding on API port 9997");
            return Ok(());
        }

        let binary_path = self.resolve_binary_path();
        info!("Starting MediaMTX media server from {:?}...", binary_path);

        if !binary_path.exists() {
            warn!("MediaMTX binary not found at {:?}, attempting PATH lookup", binary_path);
        }

        let mut cmd = Command::new(&binary_path);
        if self.config_path.exists() {
            cmd.arg(&self.config_path);
        }

        // Prepend bin directory to PATH so MediaMTX's runOnDemand FFmpeg finds bundled ffmpeg.exe
        if let Some(bin_parent) = binary_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let abs_bin = std::fs::canonicalize(bin_parent).unwrap_or_else(|_| bin_parent.to_path_buf());
            let current_path = std::env::var_os("PATH").unwrap_or_default();
            let mut paths = vec![abs_bin];
            paths.extend(std::env::split_paths(&current_path));
            if let Ok(joined) = std::env::join_paths(paths) {
                cmd.env("PATH", joined);
            }
        }

        if let Some(work_dir) = binary_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = work_dir;
        }

        let (stdout_cfg, stderr_cfg) = self.open_log_stdio();
        cmd.stdout(stdout_cfg);
        cmd.stderr(stderr_cfg);

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        match cmd.spawn() {
            Ok(child_proc) => {
                #[cfg(windows)]
                {
                    let job = win_job::assign_kill_on_close(&child_proc);
                    let mut job_guard = self.job_guard.lock().await;
                    *job_guard = job;
                }
                let mut guard = self.child.lock().await;
                *guard = Some(child_proc);
                info!("Spawned MediaMTX process successfully");
            }
            Err(e) => {
                error!("Failed to spawn MediaMTX binary {:?}: {}", binary_path, e);
                return Err(anyhow!("Failed to start MediaMTX: {}", e));
            }
        }

        // Wait up to 6 seconds for API to be ready
        for attempt in 1..=30 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if self.client.ping().await {
                info!("MediaMTX API is ready and listening after {} attempts", attempt);
                return Ok(());
            }
        }

        warn!("MediaMTX spawned but API did not respond within 6 seconds");
        Ok(())
    }

    /// Graceful shutdown of MediaMTX process
    pub async fn shutdown(&self) {
        let mut guard = self.child.lock().await;
        if let Some(mut child_proc) = guard.take() {
            info!("Shutting down MediaMTX media server...");
            let _ = child_proc.kill().await;
            let _ = child_proc.wait().await;
            info!("MediaMTX media server terminated");
        }
        #[cfg(windows)]
        {
            let mut job_guard = self.job_guard.lock().await;
            *job_guard = None;
        }
    }
}

/// Resolve first existing path among candidates
pub fn first_existing_path(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| Path::new(p).exists()).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_path_info_handles_string_and_object_tracks() {
        let val = serde_json::json!({
            "name": "cam_1_main",
            "ready": true,
            "bytesReceived": 102400,
            "readers": [{"type": "webRTCSession"}],
            "tracks": ["H264", {"codec": "AAC", "type": "audio"}]
        });
        let info = parse_path_info("cam_1_main".to_string(), &val);
        assert!(info.ready);
        assert_eq!(info.bytes_received, 102400);
        assert_eq!(info.readers, 1);
        assert_eq!(info.webrtc_readers, 1);
        assert_eq!(info.rtsp_readers, 0);
        assert!(info.source_active);
        assert_eq!(info.tracks, vec!["H264".to_string(), "AAC".to_string()]);
    }

    #[test]
    fn test_normalize_http_base() {
        assert_eq!(normalize_http_base("127.0.0.1:9997"), "http://127.0.0.1:9997");
        assert_eq!(normalize_http_base("http://127.0.0.1:9997/"), "http://127.0.0.1:9997");
    }
}
