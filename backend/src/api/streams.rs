use axum::{
    body::Body,
    extract::{Path, Query, State, Json},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Router,
};
use std::sync::Arc;
use std::time::Duration;
use serde::{Deserialize, Serialize};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_stream::wrappers::ReceiverStream;

use crate::camera::build_rtsp_url_with_auth;
use crate::database::{models::*, queries::*};
use crate::AppState;

#[derive(Debug, Deserialize)]
pub struct WhepQuery {
    pub stream: Option<String>,
    pub path: Option<String>,
}

pub fn stream_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(list_streams_handler))
        .route("/diagnostics", get(streams_diagnostics_handler))
        .route("/:camera_id/start", post(start_stream_handler))
        .route("/:camera_id/stop", post(stop_stream_handler))
        .route("/:camera_id/reconnect", post(reconnect_stream_handler))
        .route("/:camera_id/status", get(stream_status_handler))
        .route("/:camera_id/live", get(live_stream_handler))
        .route("/:camera_id/feed", get(live_stream_handler))
        .route("/:camera_id/snapshot", get(snapshot_handler))
        // WebRTC Live Distribution (WHEP Protocol)
        .route("/:camera_id/whep", post(whep_offer_handler))
        .route("/:camera_id/whep/:session_id", patch(whep_patch_handler).delete(whep_delete_handler))
        // HLS Live Distribution (MediaMTX :8888 Proxy)
        .route("/:camera_id/hls/*asset", get(hls_proxy_handler))
}

#[derive(Debug, Serialize)]
pub struct CameraStreamDiagnostic {
    pub camera_id: String,
    pub camera_name: String,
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
    pub active_readers: usize,
}

#[derive(Debug, Serialize)]
pub struct StreamsDiagnosticsResponse {
    pub cpu_usage_percent: f32,
    pub memory_total_mb: u64,
    pub memory_used_mb: u64,
    pub memory_usage_percent: f32,
    pub active_workers: usize,
    pub active_streaming_cameras: usize,
    pub active_rtsp_sources: usize,
    pub main_rtsp_sources: usize,
    pub sub_rtsp_sources: usize,
    pub transcode_sources: usize,
    pub active_rtsp_sessions: usize,
    pub active_webrtc_sessions: usize,
    pub active_ffmpeg_processes: usize,
    pub h265_camera_count: usize,
    pub h264_camera_count: usize,
    pub substream_compliant_count: usize,
    pub cameras: Vec<CameraStreamDiagnostic>,
}

async fn streams_diagnostics_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (cpu_usage, total_memory, used_memory, mem_pct, active_ffmpeg_processes) =
        tokio::task::spawn_blocking(|| {
            let mut sys = System::new_with_specifics(
                RefreshKind::new()
                    .with_cpu(CpuRefreshKind::everything())
                    .with_memory(MemoryRefreshKind::everything()),
            );
            std::thread::sleep(Duration::from_millis(60));
            sys.refresh_cpu();
            sys.refresh_memory();

            let total_memory = sys.total_memory() / 1024 / 1024;
            let used_memory = sys.used_memory() / 1024 / 1024;
            let mem_pct = if total_memory > 0 {
                (used_memory as f32 / total_memory as f32) * 100.0
            } else {
                0.0
            };
            let cpu_usage = sys.global_cpu_info().cpu_usage();

            // Fast targeted lookup for ffmpeg.exe without scanning all OS processes via sysinfo
            #[cfg(windows)]
            let ffmpeg_count = {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x08000000;
                std::process::Command::new("tasklist")
                    .args(["/FI", "IMAGENAME eq ffmpeg.exe", "/FO", "CSV", "/NH"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .ok()
                    .map(|out| {
                        String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .filter(|ln| ln.to_ascii_lowercase().contains("ffmpeg.exe"))
                            .count()
                    })
                    .unwrap_or(0)
            };
            #[cfg(not(windows))]
            let ffmpeg_count = 0usize;

            (cpu_usage, total_memory, used_memory, mem_pct, ffmpeg_count)
        })
        .await
        .unwrap_or((0.0, 0, 0, 0.0, 0));

    let mtx = state.camera_manager.mediamtx();
    let cached_paths = state.camera_manager.list_cached_paths();
    let paths = if cached_paths.is_empty() {
        tokio::time::timeout(Duration::from_millis(1500), mtx.list_paths())
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default()
    } else {
        cached_paths
    };

    let mut main_rtsp_sources = 0usize;
    let mut sub_rtsp_sources = 0usize;
    let mut transcode_sources = 0usize;
    let mut path_webrtc_readers = 0usize;
    let mut path_rtsp_readers = 0usize;

    for p in &paths {
        let active = p.source_active || p.ready;
        if active {
            if p.name.ends_with("_sub_h264") || p.name.ends_with("_h264") {
                transcode_sources += 1;
            } else if p.name.ends_with("_sub") {
                sub_rtsp_sources += 1;
            } else if p.name.ends_with("_main") {
                main_rtsp_sources += 1;
            }
        }
        path_webrtc_readers += p.webrtc_readers;
        path_rtsp_readers += p.rtsp_readers;
    }

    let (webrtc_opt, rtsp_opt) = tokio::join!(
        tokio::time::timeout(Duration::from_millis(1200), mtx.count_webrtc_sessions()),
        tokio::time::timeout(Duration::from_millis(1200), mtx.count_rtsp_sessions()),
    );
    let active_webrtc_sessions = webrtc_opt.ok().flatten().unwrap_or(path_webrtc_readers);
    let active_rtsp_sessions = rtsp_opt.ok().flatten().unwrap_or(path_rtsp_readers);

    let db_cameras = list_cameras(&state.pool).await.unwrap_or_default();
    let metrics_map: std::collections::HashMap<String, crate::camera::CameraRuntimeMetrics> = state
        .camera_manager
        .list_camera_metrics()
        .into_iter()
        .map(|m| (m.camera_id.clone(), m))
        .collect();

    let mut h265_camera_count = 0usize;
    let mut h264_camera_count = 0usize;
    let mut substream_compliant_count = 0usize;
    let mut cameras_diag = Vec::with_capacity(db_cameras.len());

    for cam in db_cameras {
        if let Some(m) = metrics_map.get(&cam.id) {
            let is_h265 = m
                .sub_codec
                .as_deref()
                .or(m.main_codec.as_deref())
                .map(|c| c.contains("H.265") || c.contains("HEVC"))
                .unwrap_or(false);
            if is_h265 {
                h265_camera_count += 1;
            } else if m.is_ready {
                h264_camera_count += 1;
            }
            if m.substream_target_ok == Some(true) {
                substream_compliant_count += 1;
            }
            cameras_diag.push(CameraStreamDiagnostic {
                camera_id: cam.id,
                camera_name: cam.name,
                is_ready: m.is_ready,
                main_ready: m.main_ready,
                sub_ready: m.sub_ready,
                main_error: m.main_error.clone(),
                sub_error: m.sub_error.clone(),
                has_sub_stream: m.has_sub_stream,
                main_source_active: m.main_source_active,
                sub_source_active: m.sub_source_active,
                main_codec: m.main_codec.clone(),
                sub_codec: m.sub_codec.clone(),
                main_resolution: m.main_resolution.clone(),
                sub_resolution: m.sub_resolution.clone(),
                main_fps: m.main_fps,
                sub_fps: m.sub_fps,
                main_bitrate_kbps: m.main_bitrate_kbps,
                sub_bitrate_kbps: m.sub_bitrate_kbps,
                substream_target_ok: m.substream_target_ok,
                substream_validation_note: m.substream_validation_note.clone(),
                active_readers: m.active_readers,
            });
        } else {
            cameras_diag.push(CameraStreamDiagnostic {
                camera_id: cam.id,
                camera_name: cam.name,
                is_ready: false,
                main_ready: false,
                sub_ready: false,
                main_error: None,
                sub_error: None,
                has_sub_stream: cam.sub_stream_url.as_ref().is_some_and(|s| !s.is_empty() && Some(s) != cam.main_stream_url.as_ref()),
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
                active_readers: 0,
            });
        }
    }

    let payload = StreamsDiagnosticsResponse {
        cpu_usage_percent: cpu_usage,
        memory_total_mb: total_memory,
        memory_used_mb: used_memory,
        memory_usage_percent: mem_pct,
        active_workers: state.camera_manager.active_worker_count(),
        active_streaming_cameras: state.camera_manager.active_streaming_count(),
        active_rtsp_sources: main_rtsp_sources + sub_rtsp_sources,
        main_rtsp_sources,
        sub_rtsp_sources,
        transcode_sources,
        active_rtsp_sessions,
        active_webrtc_sessions,
        active_ffmpeg_processes,
        h265_camera_count,
        h264_camera_count,
        substream_compliant_count,
        cameras: cameras_diag,
    };

    (StatusCode::OK, Json(ApiResponse::success(payload))).into_response()
}

async fn list_streams_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match list_cameras_with_details(&state.pool).await {
        Ok(rows) => {
            let mut streams = Vec::with_capacity(rows.len());
            for row in rows {
                let conn_status = ConnectionStatus::from(row.connection_status.as_deref().unwrap_or("disconnected"));
                let stream_status = StreamStatus::from(row.stream_status.as_deref().unwrap_or("stopped"));

                let metrics = state.camera_manager.get_camera_metrics(&row.id);
                let is_active = metrics.as_ref().map(|m| m.is_ready).unwrap_or(false);

                streams.push(StreamInfo {
                    camera_id: row.id,
                    camera_name: row.name,
                    stream_status,
                    connection_status: conn_status,
                    is_active,
                    frame_rate: metrics.as_ref().filter(|m| m.is_ready).map(|m| m.frame_rate),
                    bitrate_kbps: metrics.as_ref().filter(|m| m.is_ready).map(|m| m.bitrate_kbps),
                    resolution: metrics.as_ref().filter(|m| m.is_ready).map(|m| m.resolution.clone()),
                    codec: metrics.as_ref().map(|m| m.codec.clone()),
                    uptime_seconds: None,
                    dropped_frames: None,
                });
            }
            (StatusCode::OK, Json(ApiResponse::success(streams))).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

async fn start_stream_handler(
    Path(camera_id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.camera_manager.connect_camera(&camera_id).await {
        Ok(_) => {
            let _ = state.ws_tx.send(WsMessage::StreamStarted { camera_id: camera_id.clone() });
            (StatusCode::OK, Json(ApiResponse::<()>::message("Stream starting"))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

async fn stop_stream_handler(
    Path(camera_id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.camera_manager.disconnect_camera(&camera_id).await {
        Ok(_) => {
            let _ = state.ws_tx.send(WsMessage::StreamStopped { camera_id: camera_id.clone() });
            (StatusCode::OK, Json(ApiResponse::<()>::message("Stream stopped"))).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

async fn reconnect_stream_handler(
    Path(camera_id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.camera_manager.reconnect_camera(&camera_id).await {
        Ok(_) => {
            let _ = state.ws_tx.send(WsMessage::StreamStarted { camera_id: camera_id.clone() });
            (StatusCode::OK, Json(ApiResponse::<()>::message("Explicit stream reconnect initiated"))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

async fn stream_status_handler(
    Path(camera_id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match get_camera_status(&state.pool, &camera_id).await {
        Ok(Some(s)) => {
            let conn = ConnectionStatus::from(s.connection_status.as_str());
            let stream = StreamStatus::from(s.stream_status.as_str());
            let metrics = state.camera_manager.get_camera_metrics(&camera_id);
            let is_active = metrics.as_ref().map(|m| m.is_ready).unwrap_or(false);

            let info = StreamInfo {
                camera_id,
                camera_name: String::new(),
                stream_status: stream,
                connection_status: conn,
                is_active,
                frame_rate: metrics.as_ref().filter(|m| m.is_ready).map(|m| m.frame_rate),
                bitrate_kbps: metrics.as_ref().filter(|m| m.is_ready).map(|m| m.bitrate_kbps),
                resolution: metrics.as_ref().filter(|m| m.is_ready).map(|m| m.resolution.clone()),
                codec: metrics.as_ref().map(|m| m.codec.clone()),
                uptime_seconds: None,
                dropped_frames: None,
            };
            (StatusCode::OK, Json(ApiResponse::success(info))).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::error("Camera not found"))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiResponse::<()>::error(&e.to_string()))).into_response(),
    }
}

fn is_hevc_codec(codec: Option<&str>) -> bool {
    codec
        .map(|c| {
            let u = c.to_ascii_uppercase();
            u.contains("H265") || u.contains("H.265") || u.contains("HEVC")
        })
        .unwrap_or(false)
}

fn select_whep_paths(
    camera_id: &str,
    profile: &str,
    has_sub_stream: Option<bool>,
    sub_ready: Option<bool>,
    main_ready: Option<bool>,
    sub_codec: Option<&str>,
    main_codec: Option<&str>,
) -> (String, String, String) {
    let main_path = format!("cam_{}_main", camera_id);
    let sub_path = format!("cam_{}_sub", camera_id);
    let main_h264_path = format!("cam_{}_h264", camera_id);
    let sub_h264_path = format!("cam_{}_sub_h264", camera_id);

    if profile == "main" {
        let primary = if is_hevc_codec(main_codec) {
            main_h264_path.clone()
        } else {
            main_path.clone()
        };
        let fallback = if has_sub_stream == Some(true) {
            sub_path
        } else {
            main_path
        };
        return (primary, fallback, main_h264_path);
    }

    if has_sub_stream == Some(false) {
        // Single-stream camera shares main_url; avoid guaranteed 404 probe on _sub
        let primary = if is_hevc_codec(main_codec) {
            main_h264_path.clone()
        } else {
            main_path.clone()
        };
        return (primary, main_path, main_h264_path);
    }

    if sub_ready == Some(false) && main_ready == Some(true) {
        // Substream genuinely failed while main is streaming -> serve main fallback
        let primary = if is_hevc_codec(main_codec) {
            main_h264_path.clone()
        } else {
            main_path.clone()
        };
        return (primary, sub_path, main_h264_path);
    }

    let primary = if is_hevc_codec(sub_codec) {
        sub_h264_path.clone()
    } else {
        sub_path
    };
    (primary, main_path, sub_h264_path)
}

async fn negotiate_whep_paths(
    mediamtx: &crate::camera::MediaMtxClient,
    primary_path: &str,
    fallback_path: &str,
    h264_transcode_path: &str,
    sdp_offer: &str,
) -> anyhow::Result<(String, crate::camera::WhepAnswer)> {
    // 1. Try requested profile path (H.264 default zero-copy passthrough)
    let mut negotiated_path = primary_path.to_string();
    let mut answer = mediamtx.whep_offer(primary_path, sdp_offer).await?;

    // 2. If 404 or 5xx (single-stream camera or unavailable primary path), try alternate profile if different
    if (answer.status == 404 || answer.status >= 500) && fallback_path != primary_path {
        tracing::warn!(
            primary_path = %primary_path,
            fallback_path = %fallback_path,
            status = answer.status,
            "Primary WHEP path unavailable; attempting controlled fallback"
        );
        if let Ok(alt_ans) = mediamtx.whep_offer(fallback_path, sdp_offer).await {
            if alt_ans.status != 404 && alt_ans.status < 500 {
                negotiated_path = fallback_path.to_string();
                answer = alt_ans;
            }
        }
    }

    // 3. On HTTP 400 (codec mismatch like H.265/HEVC), try on-demand H.264 transcoder for this profile,
    //    and if that fails, fall back to the alternate profile path when different.
    if answer.status == 400 && negotiated_path != h264_transcode_path {
        tracing::warn!(
            path = %negotiated_path,
            error_body = %answer.sdp.trim(),
            "WHEP returned 400; trying on-demand H.264 transcoder"
        );
        let mut h264_ok = false;
        if let Ok(h264_ans) = mediamtx.whep_offer(h264_transcode_path, sdp_offer).await {
            if h264_ans.status == 201 {
                negotiated_path = h264_transcode_path.to_string();
                answer = h264_ans;
                h264_ok = true;
            } else {
                tracing::warn!(
                    h264_path = %h264_transcode_path,
                    status = h264_ans.status,
                    error_body = %h264_ans.sdp.trim(),
                    "On-demand H.264 transcoder fallback did not return 201"
                );
            }
        }
        if !h264_ok && negotiated_path != fallback_path && fallback_path != primary_path {
            if let Ok(alt_ans) = mediamtx.whep_offer(fallback_path, sdp_offer).await {
                if alt_ans.status == 201 {
                    negotiated_path = fallback_path.to_string();
                    answer = alt_ans;
                }
            }
        }
    }

    Ok((negotiated_path, answer))
}

/// WebRTC WHEP negotiation endpoint: proxies browser SDP offer to MediaMTX
async fn whep_offer_handler(
    Path(camera_id): Path<String>,
    Query(query): Query<WhepQuery>,
    State(state): State<Arc<AppState>>,
    body: String,
) -> Response {
    let profile = query.stream.as_deref().unwrap_or("sub");
    let metrics = state.camera_manager.get_camera_metrics(&camera_id);
    let has_sub_stream = metrics.as_ref().map(|m| m.has_sub_stream);
    let sub_failed = metrics.as_ref().and_then(|m| m.sub_error.as_ref()).is_some();

    let mtx = state.camera_manager.mediamtx();
    let main_path_name = format!("cam_{}_main", camera_id);
    let sub_path_name = format!("cam_{}_sub", camera_id);
    let main_ready = state.camera_manager.is_path_ready(&main_path_name);
    let sub_ready_raw = state.camera_manager.is_path_ready(&sub_path_name);
    let worker_running = state.camera_manager.is_worker_running(&camera_id);
    let already_ready = main_ready == Some(true)
        || sub_ready_raw == Some(true)
        || metrics.as_ref().map(|m| m.is_ready).unwrap_or(false);

    tracing::info!(
        camera_id = %camera_id,
        profile = %profile,
        worker_running,
        main_ready = ?main_ready,
        sub_ready = ?sub_ready_raw,
        sub_failed,
        "WHEP offer received"
    );

    // Only start a worker if it is genuinely absent; a browser WHEP retry MUST NOT restart or interrupt a running worker.
    if !worker_running && !already_ready {
        if let Err(e) = state.camera_manager.ensure_worker_started(&camera_id).await {
            tracing::warn!(camera_id = %camera_id, error = %e, "Ensure worker started failed on WHEP");
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    }

    // For substreams, treat idle/starting as None so we try _sub first unless substream actually recorded an error.
    let effective_sub_ready = if sub_ready_raw == Some(true) {
        Some(true)
    } else if sub_failed {
        Some(false)
    } else {
        None
    };

    let sub_codec = metrics.as_ref().and_then(|m| m.sub_codec.as_deref());
    let main_codec = metrics.as_ref().and_then(|m| m.main_codec.as_deref());

    let (primary_path, fallback_path, h264_transcode_path) = select_whep_paths(
        &camera_id,
        profile,
        has_sub_stream,
        effective_sub_ready,
        main_ready,
        sub_codec,
        main_codec,
    );

    // Fast path: reuse cached negotiated path (e.g., _sub_h264 / _h264 for HEVC cameras or _main for single-stream)
    let mut attempt_res = None;
    if let Some(cached_path) = state.camera_manager.get_cached_whep_path(&camera_id, profile) {
        if let Ok(cached_ans) = mtx.whep_offer(&cached_path, &body).await {
            if cached_ans.status == 201 {
                attempt_res = Some(Ok((cached_path, cached_ans)));
            } else {
                state.camera_manager.clear_cached_whep_path_for_profile(&camera_id, profile);
            }
        } else {
            state.camera_manager.clear_cached_whep_path_for_profile(&camera_id, profile);
        }
    }

    let mut attempt_res = match attempt_res {
        Some(res) => res,
        None => {
            negotiate_whep_paths(
                &mtx,
                &primary_path,
                &fallback_path,
                &h264_transcode_path,
                &body,
            )
            .await
        }
    };

    // If path is still initializing (404), wait briefly for worker readiness and retry once
    if let Ok((_, ref ans)) = attempt_res {
        if ans.status == 404 {
            let ready = state
                .camera_manager
                .wait_until_ready(&camera_id, Duration::from_millis(1500))
                .await;
            if ready {
                attempt_res = negotiate_whep_paths(
                    &mtx,
                    &primary_path,
                    &fallback_path,
                    &h264_transcode_path,
                    &body,
                )
                .await;
            }
        }
    }

    match attempt_res {
        Ok((negotiated_path, answer)) => {
            if answer.status == 201 {
                if negotiated_path.ends_with("_sub") || negotiated_path.ends_with("_sub_h264") {
                    state.camera_manager.record_sub_stream_ready(&camera_id);
                } else if negotiated_path.ends_with("_main") || negotiated_path.ends_with("_h264") {
                    if profile == "main" {
                        state.camera_manager.record_main_stream_ready(&camera_id);
                    } else if profile == "sub" && has_sub_stream == Some(true) && primary_path.ends_with("_sub") {
                        state.camera_manager.record_sub_stream_failure(
                            &camera_id,
                            "Substream unavailable; using main fallback".to_string(),
                        );
                    }
                }

                let is_permanent_override = (profile == "sub" && has_sub_stream == Some(false))
                    || negotiated_path.ends_with("_h264")
                    || negotiated_path.ends_with("_sub_h264");
                if is_permanent_override {
                    state.camera_manager.set_cached_whep_path(
                        &camera_id,
                        profile,
                        negotiated_path.clone(),
                    );
                }

                let session_id = answer.location.as_deref()
                    .and_then(|loc| loc.trim_end_matches('/').rsplit('/').next())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("session");
                let location_header = format!("/api/streams/{}/whep/{}?path={}", camera_id, session_id, negotiated_path);

                tracing::info!(
                    camera_id = %camera_id,
                    profile = %profile,
                    negotiated_path = %negotiated_path,
                    session_id = %session_id,
                    status = 201,
                    "WHEP playback session created"
                );

                Response::builder()
                    .status(StatusCode::CREATED)
                    .header(header::CONTENT_TYPE, "application/sdp")
                    .header(header::LOCATION, location_header)
                    .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Location")
                    .body(Body::from(answer.sdp))
                    .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Failed building response").into_response())
            } else if answer.status == 404 {
                tracing::warn!(
                    camera_id = %camera_id,
                    profile = %profile,
                    negotiated_path = %negotiated_path,
                    status = 404,
                    "WHEP offer returned 404 (stream initializing)"
                );
                Response::builder()
                    .status(StatusCode::SERVICE_UNAVAILABLE)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"error":"Stream initializing"}"#))
                    .unwrap_or_else(|_| (StatusCode::SERVICE_UNAVAILABLE, "Stream initializing").into_response())
            } else {
                if profile == "sub" && primary_path.ends_with("_sub") {
                    state.camera_manager.record_sub_stream_failure(
                        &camera_id,
                        format!("WHEP HTTP {}", answer.status),
                    );
                } else if profile == "main" {
                    state.camera_manager.record_main_stream_failure(
                        &camera_id,
                        format!("Main stream WHEP HTTP {}", answer.status),
                    );
                }
                tracing::warn!(
                    camera_id = %camera_id,
                    profile = %profile,
                    negotiated_path = %negotiated_path,
                    status = answer.status,
                    error_body = %answer.sdp.trim(),
                    "WHEP offer failed"
                );
                let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
                Response::builder()
                    .status(status)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(answer.sdp))
                    .unwrap_or_else(|_| (status, "WHEP error").into_response())
            }
        }
        Err(e) => {
            state.camera_manager.clear_cached_whep_path_for_profile(&camera_id, profile);
            let msg = e.to_string();
            tracing::error!(camera_id = %camera_id, profile = %profile, error = %msg, "MediaMTX WHEP negotiation failed");
            let status = if msg.contains("timed out") {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::BAD_GATEWAY
            };
            (status, format!("MediaMTX WHEP negotiation failed: {}", msg)).into_response()
        }
    }
}

fn is_allowed_camera_path(camera_id: &str, candidate: &str) -> bool {
    candidate == format!("cam_{}_main", camera_id)
        || candidate == format!("cam_{}_sub", camera_id)
        || candidate == format!("cam_{}_h264", camera_id)
        || candidate == format!("cam_{}_sub_h264", camera_id)
}

fn is_safe_path_segment(seg: &str) -> bool {
    !seg.is_empty()
        && !seg.contains("..")
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains('?')
        && !seg.contains('#')
        && !seg.contains('%')
        && !seg.chars().any(|c| c.is_control())
}

fn is_safe_hls_asset(asset: &str) -> bool {
    let trimmed = asset.trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('%')
        || trimmed.chars().any(|c| c.is_control())
    {
        return false;
    }
    trimmed
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// WebRTC WHEP PATCH endpoint for ICE candidate updates
async fn whep_patch_handler(
    Path((camera_id, session_id)): Path<(String, String)>,
    Query(query): Query<WhepQuery>,
    State(state): State<Arc<AppState>>,
    body: String,
) -> Response {
    if !is_safe_path_segment(&session_id) {
        return (StatusCode::BAD_REQUEST, "Invalid session_id").into_response();
    }
    if let Some(ref exact_path) = query.path {
        if !is_allowed_camera_path(&camera_id, exact_path) {
            return (StatusCode::BAD_REQUEST, "Invalid stream path for camera").into_response();
        }
        let _ = state.camera_manager.mediamtx().whep_patch(exact_path, &session_id, &body).await;
        return StatusCode::NO_CONTENT.into_response();
    }

    let profile = query.stream.as_deref().unwrap_or("sub");
    let primary_path = format!("cam_{}_{}", camera_id, if profile == "main" { "main" } else { "sub" });
    let sub_h264_path = format!("cam_{}_sub_h264", camera_id);
    let h264_path = format!("cam_{}_h264", camera_id);
    let fallback_path = format!("cam_{}_{}", camera_id, if profile == "main" { "sub" } else { "main" });

    if state.camera_manager.mediamtx().whep_patch(&primary_path, &session_id, &body).await.is_ok() {
        return StatusCode::NO_CONTENT.into_response();
    }
    if state.camera_manager.mediamtx().whep_patch(&sub_h264_path, &session_id, &body).await.is_ok() {
        return StatusCode::NO_CONTENT.into_response();
    }
    if state.camera_manager.mediamtx().whep_patch(&fallback_path, &session_id, &body).await.is_ok() {
        return StatusCode::NO_CONTENT.into_response();
    }
    let _ = state.camera_manager.mediamtx().whep_patch(&h264_path, &session_id, &body).await;
    StatusCode::NO_CONTENT.into_response()
}

/// WebRTC WHEP DELETE endpoint for graceful WebRTC session teardown
async fn whep_delete_handler(
    Path((camera_id, session_id)): Path<(String, String)>,
    Query(query): Query<WhepQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !is_safe_path_segment(&session_id) {
        return (StatusCode::BAD_REQUEST, "Invalid session_id").into_response();
    }
    tracing::info!(
        camera_id = %camera_id,
        session_id = %session_id,
        path = ?query.path,
        "WHEP playback session deleted"
    );
    if let Some(ref exact_path) = query.path {
        if !is_allowed_camera_path(&camera_id, exact_path) {
            return (StatusCode::BAD_REQUEST, "Invalid stream path for camera").into_response();
        }
        let _ = state.camera_manager.mediamtx().whep_delete(exact_path, &session_id).await;
        return StatusCode::NO_CONTENT.into_response();
    }

    let profile = query.stream.as_deref().unwrap_or("sub");
    let primary_path = format!("cam_{}_{}", camera_id, if profile == "main" { "main" } else { "sub" });
    let sub_h264_path = format!("cam_{}_sub_h264", camera_id);
    let h264_path = format!("cam_{}_h264", camera_id);
    let fallback_path = format!("cam_{}_{}", camera_id, if profile == "main" { "sub" } else { "main" });

    let _ = state.camera_manager.mediamtx().whep_delete(&primary_path, &session_id).await;
    let _ = state.camera_manager.mediamtx().whep_delete(&sub_h264_path, &session_id).await;
    let _ = state.camera_manager.mediamtx().whep_delete(&fallback_path, &session_id).await;
    let _ = state.camera_manager.mediamtx().whep_delete(&h264_path, &session_id).await;
    StatusCode::NO_CONTENT.into_response()
}

/// HLS Live Distribution Proxy (forwards MediaMTX :8888 playlists & segments)
async fn hls_proxy_handler(
    Path((camera_id, asset)): Path<(String, String)>,
    Query(query): Query<WhepQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let clean_asset = asset.trim_start_matches('/');
    if !is_safe_hls_asset(clean_asset) {
        return (StatusCode::BAD_REQUEST, "Invalid HLS asset path").into_response();
    }

    let profile = query.stream.as_deref().unwrap_or("sub");
    let metrics = state.camera_manager.get_camera_metrics(&camera_id);
    let has_sub = metrics.as_ref().map(|m| m.has_sub_stream);
    let sub_ready = metrics.as_ref().map(|m| m.sub_ready);
    let main_ready = metrics.as_ref().map(|m| m.main_ready);
    let main_codec = metrics.as_ref().and_then(|m| m.main_codec.as_deref());
    let sub_codec = metrics.as_ref().and_then(|m| m.sub_codec.as_deref());

    let (primary_path, _, _) = select_whep_paths(
        &camera_id,
        profile,
        has_sub,
        sub_ready,
        main_ready,
        sub_codec,
        main_codec,
    );

    let path_name = match query.path.as_deref() {
        Some(p) => {
            if !is_allowed_camera_path(&camera_id, p) {
                return (StatusCode::BAD_REQUEST, "Invalid stream path for camera").into_response();
            }
            p
        }
        None => &primary_path,
    };

    match state
        .camera_manager
        .mediamtx()
        .fetch_hls_asset(path_name, clean_asset, None)
        .await
    {
        Ok((status, content_type, body)) => {
            let code = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            Response::builder()
                .status(code)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CACHE_CONTROL, "no-store")
                .body(Body::from(body))
                .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "HLS response error").into_response())
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            format!("MediaMTX HLS proxy failed: {}", e),
        )
            .into_response(),
    }
}

fn resolve_ffmpeg_binary() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            for rel in ["bin/ffmpeg.exe", "ffmpeg.exe", "resources/bin/ffmpeg.exe"] {
                let p = parent.join(rel);
                if p.exists() {
                    return p;
                }
            }
        }
    }
    for rel in ["bin/ffmpeg.exe", "../bin/ffmpeg.exe"] {
        let p = std::path::PathBuf::from(rel);
        if p.exists() {
            return p;
        }
    }
    std::path::PathBuf::from("ffmpeg")
}

/// Streams live video converted to multipart MJPEG for optional debugging.
async fn live_stream_handler(
    Path(camera_id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let camera = match get_camera(&state.pool, &camera_id).await {
        Ok(Some(cam)) => cam,
        _ => return (StatusCode::NOT_FOUND, "Camera not found").into_response(),
    };

    let password = camera.password_encrypted.as_ref().and_then(|enc| {
        state.encryption.decrypt(enc).ok()
    });

    let metrics = state.camera_manager.get_camera_metrics(&camera_id);
    let camera_rtsp = build_rtsp_url_with_auth(&camera.rtsp_url, &camera.username, &password);

    let rtsp_source = if let Some(ref m) = metrics {
        if m.sub_ready {
            format!("rtsp://127.0.0.1:8554/cam_{}_sub", camera_id)
        } else if m.main_ready {
            format!("rtsp://127.0.0.1:8554/cam_{}_main", camera_id)
        } else {
            camera_rtsp
        }
    } else {
        camera_rtsp
    };

    let transport = if camera.transport_protocol.to_lowercase() == "udp" { "udp" } else { "tcp" };
    tracing::info!("Starting MJPEG transcode for camera {} from {}", camera_id, crate::security::sanitize_rtsp_url(&rtsp_source));

    let ffmpeg_bin = resolve_ffmpeg_binary();
    let mut cmd = Command::new(&ffmpeg_bin);
    cmd.args([
        "-rtsp_transport", transport,
        "-fflags", "nobuffer+discardcorrupt",
        "-flags", "low_delay",
        "-err_detect", "ignore_err",
        "-analyzeduration", "1500000",
        "-probesize", "1500000",
        "-i", &rtsp_source,
        "-an",
        "-c:v", "mjpeg",
        "-q:v", "5",
        "-r", "15",
        "-f", "mpjpeg",
        "-boundary_tag", "ffmpeg",
        "-",
    ])
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("Failed to spawn FFmpeg for camera {}: {}", camera_id, e);
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to start stream: {}", e)).into_response();
        }
    };

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to capture stream stdout").into_response(),
    };

    let (tx, rx) = tokio::sync::mpsc::channel(16);

    tokio::spawn(async move {
        let mut buffer = vec![0u8; 8192];
        loop {
            match stdout.read(&mut buffer).await {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = axum::body::Bytes::copy_from_slice(&buffer[..n]);
                    if tx.send(Ok(chunk)).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e)).await;
                    break;
                }
            }
        }
        let _ = child.kill().await;
        tracing::debug!("MJPEG stream stopped and FFmpeg child killed");
    });

    let body = Body::from_stream(ReceiverStream::new(rx));

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "multipart/x-mixed-replace; boundary=ffmpeg")
        .header(header::CACHE_CONTROL, "no-cache, no-store, must-revalidate")
        .header(header::PRAGMA, "no-cache")
        .header(header::EXPIRES, "0")
        .header(header::CONNECTION, "close")
        .body(body)
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Failed to create stream response").into_response())
}

async fn snapshot_handler() -> Response {
    (
        StatusCode::GONE,
        "Snapshot feature has been removed. Use WebRTC live feed instead.",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_select_whep_paths_skips_sub_when_single_stream() {
        let (primary, fallback, h264) = select_whep_paths("cam1", "sub", Some(false), None, None, None, None);
        assert_eq!(primary, "cam_cam1_main");
        assert_eq!(fallback, "cam_cam1_main");
        assert_eq!(h264, "cam_cam1_h264");
    }

    #[test]
    fn test_select_whep_paths_uses_sub_when_dual_stream() {
        let (primary, fallback, h264) = select_whep_paths("cam1", "sub", Some(true), Some(true), Some(true), None, None);
        assert_eq!(primary, "cam_cam1_sub");
        assert_eq!(fallback, "cam_cam1_main");
        assert_eq!(h264, "cam_cam1_sub_h264");
    }

    #[test]
    fn test_select_whep_paths_routes_hevc_substream_to_sub_h264() {
        let (primary, fallback, h264) = select_whep_paths("cam1", "sub", Some(true), Some(true), None, Some("H.265"), Some("H.265"));
        assert_eq!(primary, "cam_cam1_sub_h264");
        assert_eq!(fallback, "cam_cam1_main");
        assert_eq!(h264, "cam_cam1_sub_h264");
    }

    #[test]
    fn test_select_whep_paths_falls_back_to_main_when_sub_unready() {
        let (primary, fallback, _) = select_whep_paths("cam1", "sub", Some(true), Some(false), Some(true), None, None);
        assert_eq!(primary, "cam_cam1_main");
        assert_eq!(fallback, "cam_cam1_sub");
    }

    #[test]
    fn test_select_whep_paths_main_profile() {
        let (primary, fallback, _) = select_whep_paths("cam1", "main", Some(true), Some(true), Some(true), None, None);
        assert_eq!(primary, "cam_cam1_main");
        assert_eq!(fallback, "cam_cam1_sub");
    }

    #[test]
    fn test_select_whep_paths_tries_idle_ondemand_sub_first() {
        let (primary, fallback, _) = select_whep_paths("cam1", "sub", Some(true), None, Some(true), None, None);
        assert_eq!(primary, "cam_cam1_sub");
        assert_eq!(fallback, "cam_cam1_main");
    }

    #[tokio::test]
    async fn test_hls_proxy_fetches_m3u8_from_mock_mediamtx() {
        use axum::{routing::get, Router};
        use crate::camera::MediaMtxClient;

        let mock = Router::new().route(
            "/cam_cam1_sub/index.m3u8",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
                    "#EXTM3U\n#EXT-X-VERSION:3\n",
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let _ = axum::serve(listener, mock).await;
        });

        let client = MediaMtxClient::with_hls("127.0.0.1:9997", "127.0.0.1:8889", &addr);
        let (status, ct, body) = client
            .fetch_hls_asset("cam_cam1_sub", "index.m3u8", None)
            .await
            .unwrap();
        assert_eq!(status, 200);
        assert!(ct.contains("mpegurl"));
        assert!(String::from_utf8_lossy(&body).contains("#EXTM3U"));
    }

    #[test]
    fn test_stream_path_and_asset_validation() {
        assert!(is_allowed_camera_path("abc", "cam_abc_main"));
        assert!(is_allowed_camera_path("abc", "cam_abc_sub"));
        assert!(is_allowed_camera_path("abc", "cam_abc_h264"));
        assert!(is_allowed_camera_path("abc", "cam_abc_sub_h264"));
        assert!(!is_allowed_camera_path("abc", "cam_other_main"));
        assert!(!is_allowed_camera_path("abc", "../v3/paths/list"));

        assert!(is_safe_path_segment("sess-123_abc"));
        assert!(!is_safe_path_segment(""));
        assert!(!is_safe_path_segment("../admin"));
        assert!(!is_safe_path_segment("a/b"));
        assert!(!is_safe_path_segment("a?b=1"));

        assert!(is_safe_hls_asset("index.m3u8"));
        assert!(is_safe_hls_asset("video1_part0.mp4"));
        assert!(!is_safe_hls_asset("../secret.m3u8"));
        assert!(!is_safe_hls_asset("a/../../b"));
        assert!(!is_safe_hls_asset("index.m3u8?foo=bar"));
    }
}
