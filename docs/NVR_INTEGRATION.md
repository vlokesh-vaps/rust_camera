# Multi-Vendor NVR Integration Guide

## Overview

This VMS integrates **Panasonic**, **Hikvision**, **CP PLUS**, and **Generic RTSP** NVRs into one unified Rust streaming engine (`CameraConnectionManager`) and **MediaMTX** media router.

- **Single Streaming Engine**: All NVR channels are normalized into the `cameras` table and managed by `CameraConnectionManager` (`backend/src/camera/mod.rs`) and `MediaMtxClient` (`backend/src/camera/mediamtx.rs`).
- **Live Streaming Only**: No NVR recording, video archive, playback, AI analytics, or PTZ is implemented.
- **Unified Playback**: Both WebRTC/WHEP browser playback and native GStreamer/D3D11 desktop playback work identically across all NVR vendors.

## Supported Vendors & Configurable RTSP Templates

Vendor URL generation is isolated in `backend/src/nvr/adapters/`:

| Vendor | Profile / Series | Main Stream Template | Substream Template | Default Start Index |
| :--- | :--- | :--- | :--- | :---: |
| **Panasonic** | `WJ-NX Series` (`WJ-NX100..400`) | `rtsp://{host}:{port}/MediaInput/h264/stream_1?ch={channel}` | `rtsp://{host}:{port}/MediaInput/h264/stream_2?ch={channel}` | `1` |
| **Panasonic** | `WJ-ND / DG-ND Series` | `rtsp://{host}:{port}/nphMpeg4/g726-640x480?ch={channel}` | `rtsp://{host}:{port}/nphMpeg4/g726-320x240?ch={channel}` | `1` |
| **Hikvision** | `DS-76xx / DS-77xx / DS-86xx` | `rtsp://{host}:{port}/Streaming/Channels/{channel}01` | `rtsp://{host}:{port}/Streaming/Channels/{channel}02` | `1` |
| **Hikvision** | `Hikvision Legacy (h264/chXX)` | `rtsp://{host}:{port}/h264/ch{channel_pad2}/main/av_stream` | `rtsp://{host}:{port}/h264/ch{channel_pad2}/sub/av_stream` | `1` |
| **CP PLUS** | `CP-UNR / Guard+ Series` | `rtsp://{host}:{port}/cam/realmonitor?channel={channel}&subtype=0` | `rtsp://{host}:{port}/cam/realmonitor?channel={channel}&subtype=1` | `1` |
| **CP PLUS** | `CP PLUS Unicam / Alternate` | `rtsp://{host}:{port}/unicast/c{channel}/s0/live` | `rtsp://{host}:{port}/unicast/c{channel}/s1/live` | `1` |
| **HLS Camera** | `HLS HTTP (.m3u8)` | `http://{host}:{port}/stream/{channel}/index.m3u8` | `http://{host}:{port}/stream/{channel}/sub.m3u8` | `1` |
| **HLS Camera** | `HLS HTTPS (.m3u8)` | `https://{host}:{port}/stream/{channel}/index.m3u8` | — | `1` |
| **Generic RTSP** | `Generic RTSP Template` | `rtsp://{host}:{port}/ch{channel}/main` | `rtsp://{host}:{port}/ch{channel}/sub` | `1` |

### Template Placeholders
- `{host}` — NVR IPv4, IPv6 (auto-bracketed), or hostname
- `{port}` — RTSP port (default `554`)
- `{channel}` — Channel number (`channel_start_index + offset`)
- `{channel_pad2}` — Zero-padded 2-digit channel number (`01`, `02`, ...)
- `{channel_zero}` — Zero-based offset (`0`, `1`, ...)

Every NVR supports custom `main_url_template` / `sub_url_template` overrides as well as per-channel manual RTSP URL overrides (`PUT /api/channels/:id`).

## Security & Network Controls

- **Credentials at Rest**: Encrypted using AES-256-GCM (`EncryptionService`, configured via `CAMERA_ENCRYPTION_KEY`). Passwords are never returned in API responses (`has_password: true/false` only) and are sanitized in logs (`sanitize_rtsp_url`).
- **SSRF Protection**: `validate_nvr_host` and `validate_rtsp_url` block loopback (`127.0.0.0/8`, `::1`, `localhost`), link-local/metadata (`169.254.0.0/16`, `fe80::/10`), multicast, and unspecified (`0.0.0.0`, `::`) targets.
- **Network Allowlist (Optional)**: Set `ALLOWED_RTSP_CIDRS` (e.g., `192.168.0.0/16,10.0.0.0/8`) to restrict NVR/RTSP destinations to authorized subnets.
- **API Authentication (Optional)**: Set `VMS_API_TOKEN` to require `Authorization: Bearer <token>` or `X-API-Key: <token>` on `/api/nvrs` and `/api/channels` endpoints.
- **MediaMTX API**: Bound to `127.0.0.1:9997` in `config/mediamtx.yml`.

## Limitations & Hardware Verification Notes

- Unit and integration tests use mocked/in-memory SQLite and adapter unit verification; **live connectivity against physical Panasonic, Hikvision, and CP PLUS NVR hardware must be verified on-site** for exact firmware RTSP path compatibility.
- Performance targets (16/32/64/100/300 tiles) depend on physical NVR substream encoding (recommended H.264 baseline/main, 640x360, 15fps) and host hardware; run `camera_load_test` against target hardware to benchmark.
