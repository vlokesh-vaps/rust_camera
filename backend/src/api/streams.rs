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
use serde::Deserialize;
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
        .route("/:camera_id/start", post(start_stream_handler))
        .route("/:camera_id/stop", post(stop_stream_handler))
        .route("/:camera_id/status", get(stream_status_handler))
        .route("/:camera_id/live", get(live_stream_handler))
        .route("/:camera_id/feed", get(live_stream_handler))
        .route("/:camera_id/snapshot", get(snapshot_handler))
        // WebRTC Live Distribution (WHEP Protocol)
        .route("/:camera_id/whep", post(whep_offer_handler))
        .route("/:camera_id/whep/:session_id", patch(whep_patch_handler).delete(whep_delete_handler))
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

fn select_whep_paths(
    camera_id: &str,
    profile: &str,
    has_sub_stream: Option<bool>,
    sub_ready: Option<bool>,
    main_ready: Option<bool>,
) -> (String, String, String) {
    let main_path = format!("cam_{}_main", camera_id);
    let sub_path = format!("cam_{}_sub", camera_id);
    let h264_transcode_path = format!("cam_{}_h264", camera_id);

    let (primary_path, fallback_path) = if profile == "main" {
        (main_path, sub_path)
    } else if has_sub_stream == Some(false) {
        // Single-stream camera shares main_url; avoid guaranteed 404 probe on _sub
        (main_path, sub_path)
    } else if sub_ready == Some(false) && main_ready == Some(true) {
        // Substream not ready while main is already streaming -> serve main immediately
        (main_path, sub_path)
    } else {
        (sub_path, main_path)
    };

    (primary_path, fallback_path, h264_transcode_path)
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

    // 2. If 404 or 5xx (single-stream camera or broken on-demand substream), try alternate profile
    if answer.status == 404 || answer.status >= 500 {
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

    // 3. On HTTP 400 (codec mismatch like H.265/HEVC or bad substream SDP), try on-demand H.264 transcoder,
    //    and if that fails, fall back to the alternate profile path (e.g., _main) when different.
    if answer.status == 400 {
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
        if !h264_ok && negotiated_path != fallback_path {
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
    let already_ready = main_ready == Some(true)
        || sub_ready_raw == Some(true)
        || metrics.as_ref().map(|m| m.is_ready).unwrap_or(false);

    tracing::info!(
        camera_id = %camera_id,
        profile = %profile,
        main_ready = ?main_ready,
        sub_ready = ?sub_ready_raw,
        sub_failed,
        "WHEP offer received"
    );

    // Ensure a worker exists only if none is running; never interrupt an existing worker's backoff
    if !already_ready {
        if let Err(e) = state.camera_manager.ensure_worker_started(&camera_id).await {
            tracing::warn!(camera_id = %camera_id, error = %e, "Ensure worker started failed on WHEP");
        }
    }

    // For on-demand substreams, treat idle (not-yet-pulled) as None so we still try _sub first,
    // unless a previous substream attempt already recorded an error.
    let effective_sub_ready = if sub_ready_raw == Some(true) {
        Some(true)
    } else if sub_failed {
        Some(false)
    } else {
        None
    };

    let (primary_path, fallback_path, h264_transcode_path) =
        select_whep_paths(&camera_id, profile, has_sub_stream, effective_sub_ready, main_ready);

    // Fast path: reuse cached negotiated path (e.g., _h264 for HEVC cameras or _main for single-stream)
    let mut attempt_res = None;
    if let Some(cached_path) = state.camera_manager.get_cached_whep_path(&camera_id, profile) {
        if let Ok(cached_ans) = mtx.whep_offer(&cached_path, &body).await {
            if cached_ans.status == 201 {
                attempt_res = Some(Ok((cached_path, cached_ans)));
            } else {
                state.camera_manager.clear_cached_whep_path(&camera_id);
            }
        } else {
            state.camera_manager.clear_cached_whep_path(&camera_id);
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
                if negotiated_path.ends_with("_sub") {
                    state.camera_manager.record_sub_stream_ready(&camera_id);
                } else if profile == "sub" && has_sub_stream == Some(true) && primary_path.ends_with("_sub") {
                    state.camera_manager.record_sub_stream_failure(
                        &camera_id,
                        "Substream unavailable; using main fallback".to_string(),
                    );
                }

                let is_permanent_override = (profile == "sub" && has_sub_stream == Some(false))
                    || negotiated_path.ends_with("_h264");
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
            tracing::error!(camera_id = %camera_id, profile = %profile, error = %e, "MediaMTX WHEP negotiation failed");
            (StatusCode::BAD_GATEWAY, format!("MediaMTX WHEP negotiation failed: {}", e)).into_response()
        }
    }
}

/// WebRTC WHEP PATCH endpoint for ICE candidate updates
async fn whep_patch_handler(
    Path((camera_id, session_id)): Path<(String, String)>,
    Query(query): Query<WhepQuery>,
    State(state): State<Arc<AppState>>,
    body: String,
) -> Response {
    if let Some(ref exact_path) = query.path {
        let _ = state.camera_manager.mediamtx().whep_patch(exact_path, &session_id, &body).await;
        return StatusCode::NO_CONTENT.into_response();
    }

    let profile = query.stream.as_deref().unwrap_or("sub");
    let primary_path = format!("cam_{}_{}", camera_id, if profile == "main" { "main" } else { "sub" });
    let h264_path = format!("cam_{}_h264", camera_id);
    let fallback_path = format!("cam_{}_{}", camera_id, if profile == "main" { "sub" } else { "main" });

    if state.camera_manager.mediamtx().whep_patch(&primary_path, &session_id, &body).await.is_ok() {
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
    tracing::info!(
        camera_id = %camera_id,
        session_id = %session_id,
        path = ?query.path,
        "WHEP playback session deleted"
    );
    if let Some(ref exact_path) = query.path {
        let _ = state.camera_manager.mediamtx().whep_delete(exact_path, &session_id).await;
        return StatusCode::NO_CONTENT.into_response();
    }

    let profile = query.stream.as_deref().unwrap_or("sub");
    let primary_path = format!("cam_{}_{}", camera_id, if profile == "main" { "main" } else { "sub" });
    let h264_path = format!("cam_{}_h264", camera_id);
    let fallback_path = format!("cam_{}_{}", camera_id, if profile == "main" { "sub" } else { "main" });

    let _ = state.camera_manager.mediamtx().whep_delete(&primary_path, &session_id).await;
    let _ = state.camera_manager.mediamtx().whep_delete(&fallback_path, &session_id).await;
    let _ = state.camera_manager.mediamtx().whep_delete(&h264_path, &session_id).await;
    StatusCode::NO_CONTENT.into_response()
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

    let local_rtsp = format!("rtsp://127.0.0.1:8554/cam_{}_sub", camera_id);
    let camera_rtsp = build_rtsp_url_with_auth(&camera.rtsp_url, &camera.username, &password);

    let rtsp_source = if state.camera_manager.get_camera_metrics(&camera_id).map(|m| m.is_ready).unwrap_or(false) {
        local_rtsp
    } else {
        camera_rtsp
    };

    let transport = if camera.transport_protocol.to_lowercase() == "udp" { "udp" } else { "tcp" };
    tracing::info!("Starting MJPEG transcode for camera {} from {}", camera_id, crate::security::sanitize_rtsp_url(&rtsp_source));

    let mut child = match Command::new("ffmpeg")
        .args(&[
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
        .spawn()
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
        let (primary, fallback, h264) = select_whep_paths("cam1", "sub", Some(false), None, None);
        assert_eq!(primary, "cam_cam1_main");
        assert_eq!(fallback, "cam_cam1_sub");
        assert_eq!(h264, "cam_cam1_h264");
    }

    #[test]
    fn test_select_whep_paths_uses_sub_when_dual_stream() {
        let (primary, fallback, _) = select_whep_paths("cam1", "sub", Some(true), Some(true), Some(true));
        assert_eq!(primary, "cam_cam1_sub");
        assert_eq!(fallback, "cam_cam1_main");
    }

    #[test]
    fn test_select_whep_paths_falls_back_to_main_when_sub_unready() {
        let (primary, fallback, _) = select_whep_paths("cam1", "sub", Some(true), Some(false), Some(true));
        assert_eq!(primary, "cam_cam1_main");
        assert_eq!(fallback, "cam_cam1_sub");
    }

    #[test]
    fn test_select_whep_paths_main_profile() {
        let (primary, fallback, _) = select_whep_paths("cam1", "main", Some(true), Some(true), Some(true));
        assert_eq!(primary, "cam_cam1_main");
        assert_eq!(fallback, "cam_cam1_sub");
    }

    #[test]
    fn test_select_whep_paths_tries_idle_ondemand_sub_first() {
        let (primary, fallback, _) = select_whep_paths("cam1", "sub", Some(true), None, Some(true));
        assert_eq!(primary, "cam_cam1_sub");
        assert_eq!(fallback, "cam_cam1_main");
    }
}
