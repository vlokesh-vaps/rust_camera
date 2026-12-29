# RTSP VMS — Camera Management System

A high-performance, production-grade **Video Management System (VMS)** and **RTSP IP Camera Manager** built with a **Rust (Axum + Tokio + SQLite)** backend, **MediaMTX** media server (WebRTC WHEP + RTSP loopback), **React (TypeScript + Vite + Tailwind CSS)** frontend, and a **Tauri v2** native Windows desktop application with **D3D11 + GStreamer hardware-accelerated playback** and NSIS Setup Wizard installer. Engineered for **66–100+ simultaneous visible cameras** (and fleets up to **300 IP cameras**) with substream grid playback and main-stream solo zoom.

---

## 🏗️ Architecture

```
┌─────────────────────────────────────────────────────────────────────────┐
│             RTSP VMS Desktop App (Tauri v2 / WebView2 .exe)             │
│  • React Live Matrix UI (layouts, drag-drop, pagination, diagnostics)   │
│  • Native D3D11 Child HWND (Intel UHD 630 d3d11va + d3d11compositor)    │
│    └─ Pulls local RTSP loopback (:8554/cam_<id>_sub | _main) directly   │
└───────────────────────────────┬─────────────────────────────────────────┘
                                │ Embedded HTTP + WS (127.0.0.1:8080)
                                ▼
┌─────────────────────────────────────────────────────────────────────────┐
│                       Rust / Axum Backend Engine                        │
│  • Embedded React SPA (rust-embed)      • REST APIs (/api/*) + WS (/ws) │
│  • WHEP WebRTC Signaling Proxy          • AES-256-GCM Credential Vault  │
│  • Coalesced SQLite Batch Status Writer • Bulk MediaMTX Poller (2s)     │
│  • Stream Diagnostics & ffprobe Codec/FPS/Resolution Inspector          │
└───────────────┬───────────────────────────────────┬─────────────────────┘
                │ HTTP Keep-Alive Pool              │ SQLx Pool (WAL Mode)
                │ (:9997 API / :8889 WHEP)          │ + Batch Transactions
                ▼                                   ▼
┌───────────────────────────────┐       ┌─────────────────────────────────┐
│   MediaMTX (Job-Object Child) │       │     SQLite (cameras.db)         │
│  • RTSP Pull (TCP/UDP)        │       │  • cameras, camera_groups       │
│  • Local RTSP Loopback (:8554)│       │  • camera_status, settings      │
│  • WebRTC WHEP (:8889 / :8189)│       │  • grid_layouts                 │
│  • H.265→H.264 FFmpeg Fallback│       └─────────────────────────────────┘
└───────────────┬───────────────┘
                ▲
                │ Continuous RTSP Ingestion (Up to 300 Cameras)
       ┌────────┴────────┐
       │ IP Camera Fleet │  (H.264 Zero-Copy Default + H.265 Fallback)
       └─────────────────┘
```

---

## ✨ Key Engineering & Live-Feed Optimizations

1. **HTTP Keep-Alive MediaMTX Client ([mediamtx.rs](backend/src/camera/mediamtx.rs))**
   - Uses a pooled `reqwest::Client` (`tcp_nodelay`, idle connection reuse, full `Transfer-Encoding: chunked` and `Location` support) instead of raw per-request TCP sockets.
   - Replaces 300 per-camera HTTP metric requests with a single shared `GET /v3/paths/list` bulk poller every 2 seconds.
2. **Zero-Stall SQLite Batching ([queries.rs](backend/src/database/queries.rs), [camera/mod.rs](backend/src/camera/mod.rs))**
   - Coalesces concurrent status transitions across 300 camera workers via `StatusWriteQueue` and flushes them in **one SQLite transaction** (`flush_camera_status_batch`), eliminating 5+ second SQLite single-writer lock stalls (`SQLITE_BUSY` / slow-query warnings) while still pushing WebSocket updates instantaneously.
   - Camera and stream listing endpoints use a single `LEFT JOIN` query (`list_cameras_with_details`) instead of N+1 queries.
3. **Independent Main/Substream Readiness & Safe WHEP Lifecycle ([streams.rs](backend/src/api/streams.rs), [camera/mod.rs](backend/src/camera/mod.rs))**
   - Main and substream readiness are tracked independently so a failed substream never marks a healthy main stream offline.
   - Browser WHEP retries reuse existing healthy MediaMTX paths and never restart already-running camera workers (explicit user reconnect remains available via `POST /api/streams/:id/reconnect`).
   - `whep_offer_handler` waits briefly (up to 1.5s) via `wait_until_ready` if a camera is mid-handshake before returning `503`.
4. **H.264 Default + Bundled H.265/HEVC Fallback ([mediamtx.yml](config/mediamtx.yml))**
   - H.264 cameras stream via zero-copy WebRTC passthrough (`cam_<id>_main` / `cam_<id>_sub`).
   - On HTTP `400` (HEVC/H.265 codec mismatch), MediaMTX transparently triggers an on-demand low-latency FFmpeg H.264 transcoder (`-fflags nobuffer -flags low_delay -g 15 -keyint_min 15`) using the bundled `bin/ffmpeg.exe` over the local `:8554` RTSP loopback (`cam_<id>_sub_h264` / `cam_<id>_h264`).
   - Uses `webrtcIPsFromInterfaces: true` without stale hardcoded LAN IPs.
5. **Resilient WebRTC Player, Substream Grid & Diagnostics ([WebRtcPlayer.tsx](frontend/src/components/WebRtcPlayer.tsx), [LiveViewPage.tsx](frontend/src/pages/LiveViewPage.tsx))**
   - Removing or clearing a tile from the video wall **no longer disconnects** the backend RTSP ingestion worker (`disconnect` remains explicit on the Cameras page).
   - `WebRtcPlayer` enforces a single retry timer per player, cancels stale WHEP requests, marks a tile **Live** only after decoded video frames arrive (`RTCStatsReport`), and avoids false reconnects during browser background throttling.
   - Grid playback uses substreams (`sub`), while opening solo full-screen switches the same tile in-place to the main stream (`main`) without unmounting or creating a second player. `64` and `128` camera grids use **16-per-page (4×4) Paged Matrix** controls with persistent layout storage in SQLite (`/api/layouts/default`).
   - Built-in **Diagnostics** panel (`GET /api/streams/diagnostics`) reports per-camera codec (`H.264`/`H.265`), resolution, FPS, substream target compliance (`640×360 H.264 10–15fps`), CPU/RAM, active RTSP/WebRTC sessions, and FFmpeg count.
6. **Native Windows D3D11 + GStreamer Desktop Playback ([native_player.rs](src-tauri/src/native_player.rs))**
   - In the Tauri desktop app, `LiveViewPage` automatically detects native D3D11 playback (`is_native_playback_available`) and renders all visible tiles in a single borderless `WS_CHILD` HWND using `d3d11compositor` → `d3d11videosink` pinned to Intel UHD Graphics 630 (`0x8086`) with `d3d11va` hardware decoding for both H.264 and H.265.
   - Pulls directly from MediaMTX's local `:8554` RTSP loopback (`cam_<id>_sub` in grid, `cam_<id>_main` in solo full-screen), while browser clients continue using WebRTC/WHEP unchanged.
7. **Bulk Excel / CSV Camera Import ([CameraImportModal.tsx](frontend/src/components/CameraImportModal.tsx))**
   - Supports importing camera fleets from `.xlsx` or `.csv` using the bundled template ([sample_camera_list.xlsx](frontend/public/sample_camera_list.xlsx) / [sample_camera_list.csv](frontend/public/sample_camera_list.csv)) via `POST /api/cameras/bulk`.
8. **Windows Job-Object Process Safety**
   - `MediaMtxSupervisor` runs `bin/mediamtx.exe` hidden (`CREATE_NO_WINDOW`), writes logs to `logs/mediamtx.log`, prepends `bin/` to `PATH` for `ffmpeg.exe`, and binds the child process to a Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so `mediamtx.exe` never leaks on exit or crash.
9. **Multi-Vendor NVR Integration & HLS Playback ([nvr/mod.rs](backend/src/nvr/mod.rs), [nvrs.rs](backend/src/api/nvrs.rs), [NvrsPage.tsx](frontend/src/pages/NvrsPage.tsx), [HlsPlayer.tsx](frontend/src/components/HlsPlayer.tsx))**
   - Built-in vendor adapters for **Panasonic**, **Hikvision**, **CP Plus**, **Generic RTSP**, and **HLS** (`backend/src/nvr/adapters/`), supporting templated main/substream channel discovery, bulk NVR import, and duplicate channel detection.
   - NVR channels link directly to `cameras` (`003_nvr_integration.sql`), so Live View, MediaMTX workers, and native D3D11 playback handle standalone IP cameras and NVR channels uniformly, with HLS playback routed through `HlsPlayer.tsx` and `/api/streams/:id/hls/*asset`.

---

## 🚀 Quick Start (Development)

### Prerequisites
- **Rust 1.75+** (MSVC toolchain on Windows 10/11 x64 + Visual Studio Build Tools `vcvars64.bat`)
- **Node.js 18+** & **npm**
- **Microsoft Edge WebView2 Runtime** (pre-installed on Windows 10/11)
- **GStreamer 1.0 MSVC x86_64** (runtime + dev libraries, e.g. `C:\Users\admin\AppData\Local\Programs\gstreamer\1.0\msvc_x86_64`) for building/running the native D3D11 desktop player
- `bin/mediamtx.exe` and `bin/ffmpeg.exe` (included in `bin/`)

### 1. Start Backend Server (Dev)
```powershell
.\scripts\start-backend.ps1
```
Or manually:
```powershell
cargo run -p rtsp_camera_backend
```
*SQLite (`WAL` mode), schema migrations, and MediaMTX (`127.0.0.1:9997` / `:8554` / `:8889`) start automatically.*

### 2. Start Frontend Dev Server
```powershell
.\scripts\start-frontend.ps1
```
Or manually:
```powershell
cd frontend
npm install
npm run dev
```
Open **http://localhost:5173** (Vite proxies `/api` and `/ws` to `http://127.0.0.1:8080`).

---

## 🖥️ Windows Desktop `.exe` & Setup Wizard Installer

### Direct Release `.exe` Build (with Native D3D11 + GStreamer)
```powershell
npm.cmd --prefix frontend run build

cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" && set "PKG_CONFIG_PATH=C:\Users\admin\AppData\Local\Programs\gstreamer\1.0\msvc_x86_64\lib\pkgconfig" && set "PATH=C:\Users\admin\AppData\Local\Programs\gstreamer\1.0\msvc_x86_64\bin;%PATH%" && cargo build --release -p rtsp_vms_desktop --target-dir target/desktop'
```
Run the built desktop `.exe` with GStreamer `bin` on `PATH`:
```powershell
$env:PATH = "C:\Users\admin\AppData\Local\Programs\gstreamer\1.0\msvc_x86_64\bin;$env:PATH"
.\target\desktop\release\rtsp_vms_desktop.exe
```

### Packaged `.exe` & NSIS Setup Wizard Installer
Build the **Tauri v2 Desktop Application** (`RTSP-VMS.exe`) and the interactive **NSIS Setup Wizard Installer** (`RTSP VMS_0.1.0_x64-setup.exe`, featuring install progress, directory selection, and Desktop/Start Menu shortcut choices):

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\package-installer.ps1
```

Skip re-running the Rust test suite during packaging if already verified:
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\package-installer.ps1 -SkipTests
```

### Build Outputs (in `dist/`)
- `dist\RTSP-VMS.exe` — Standalone native desktop `.exe` (with embedded frontend assets and native Minimize / Maximize / Close window controls).
- `dist\RTSP VMS_0.1.0_x64-setup.exe` — Interactive Windows Setup Wizard installer bundling `RTSP-VMS.exe`, `bin/mediamtx.exe`, `bin/ffmpeg.exe`, and `config/mediamtx.yml`.

### Installed Runtime Paths
- When launched from a writable portable folder containing `data/`, SQLite is stored in `./data/cameras.db`.
- When installed via the Setup Wizard (e.g. under `Program Files`), writable database and logs are automatically stored under `%LOCALAPPDATA%\com.rtspvms.desktop\data\cameras.db` and `logs/` so no admin UAC prompt is required.

### Headless Server-Only Release Build
```powershell
.\scripts\build-release.ps1
```
Produces `target\release\rtsp_camera_backend.exe` with the built React UI embedded inside the binary.

---

## 🗄️ Database & Schema Management

Built on **SQLite** with `PRAGMA journal_mode=WAL;`, `PRAGMA synchronous=NORMAL;`, `PRAGMA foreign_keys=ON;`, `PRAGMA busy_timeout=5000;`, and `PRAGMA wal_autocheckpoint=1000;`.

| Table | Purpose |
|-------|---------|
| `camera_groups` | Camera groups with custom color tags |
| `cameras` | Registered RTSP cameras, IP/port, AES-256-GCM encrypted passwords, main/sub URLs |
| `camera_status` | Live connection & streaming state, reconnect counts, and last error |
| `camera_settings` | Per-camera timeouts, retry limits, backoff base, and codec preferences |
| `nvrs` | Registered multi-vendor NVRs, credentials, and RTSP URL templates |
| `nvr_channels` | Discovered NVR channels linked to `cameras` |
| `grid_layouts` | Persisted VMS wall grid size (`1`–`128`) and slot assignments |
| `_schema_migrations` | Applied migration tracking (`001_initial`, `002_ensure_schema`, `003_nvr_integration`) |

---

## 📁 Project Structure

```
camera_app/
├── Cargo.toml                         # Root Cargo workspace (backend + src-tauri)
├── .env                               # Runtime environment variables
├── run-app.bat                        # Interactive Windows launcher (web / desktop / dev / rebuild)
├── bin/
│   ├── mediamtx.exe                   # MediaMTX RTSP/WebRTC server binary
│   ├── ffmpeg.exe                     # Bundled FFmpeg for H.265→H.264 fallback
│   └── mediamtx.yml                   # Synced MediaMTX fallback config
├── config/
│   ├── default.toml                   # Default backend config
│   └── mediamtx.yml                   # Authoritative MediaMTX & WHEP config
├── backend/
│   ├── Cargo.toml                     # Backend dependencies (Axum, SQLx, Reqwest, RustEmbed)
│   ├── migrations/
│   │   ├── 001_initial.sql            # Core schema & default group/layout
│   │   ├── 002_ensure_schema.sql      # Idempotent schema assurance
│   │   └── 003_nvr_integration.sql    # Multi-vendor NVRs & NVR channels schema
│   ├── src/
│   │   ├── lib.rs                     # Shared AppState & exports
│   │   ├── main.rs                    # Standalone headless server entry point
│   │   ├── server.rs                  # Reusable server bootstrap + embedded SPA serving
│   │   ├── api/
│   │   │   ├── mod.rs                 # Route module registry
│   │   │   ├── cameras.rs             # Camera CRUD, test-url, connect/disconnect
│   │   │   ├── nvrs.rs                # NVR & channel CRUD, discovery, bulk import
│   │   │   ├── groups.rs              # Group CRUD & camera assignment
│   │   │   ├── streams.rs             # WebRTC WHEP proxy, HLS proxy, MJPEG fallback
│   │   │   ├── layouts.rs             # Persistent default grid layout API
│   │   │   ├── dashboard.rs           # Fleet summary statistics
│   │   │   └── system.rs              # Health & lightweight CPU/RAM/network metrics
│   │   ├── nvr/
│   │   │   ├── mod.rs                 # NVR module exports
│   │   │   ├── manager.rs             # NVR lifecycle, discovery & channel sync
│   │   │   ├── models.rs              # NVR, vendor, profile & channel DTOs
│   │   │   ├── traits.rs              # NvrAdapter trait & RTSP template renderer
│   │   │   └── adapters/              # Vendor adapters (panasonic, hikvision, cpplus, generic_rtsp, hls)
│   │   ├── camera/
│   │   │   ├── mod.rs                 # 300-camera worker manager, bulk poller, batch writer
│   │   │   └── mediamtx.rs            # Pooled MediaMTX HTTP client & Job-Object supervisor
│   │   ├── database/
│   │   │   ├── mod.rs                 # SQLite WAL pool, migrations & schema validation
│   │   │   ├── models.rs              # API, DB, and WebSocket message models
│   │   │   └── queries.rs             # LEFT JOIN queries, batch status flush, layout SQL
│   │   ├── monitoring/
│   │   │   ├── mod.rs                 # Periodic WS stats, resources & event relay tasks
│   │   │   └── health.rs              # Health status helper
│   │   ├── security/
│   │   │   └── mod.rs                 # AES-256-GCM encryption & RTSP URL sanitization
│   │   ├── websocket/
│   │   │   └── mod.rs                 # /ws upgrade & broadcast hub
│   │   └── config/
│   │       └── mod.rs                 # Config structs & loader
│   └── tests/
│       ├── database_test.rs           # Schema, CRUD, JOIN & batch flush tests
│       └── camera_load_test.rs        # 300-camera sustained scaling & WHEP load test
├── frontend/
│   ├── package.json                   # React 18, Vite, Zustand, TanStack Query, Tauri CLI
│   ├── vite.config.ts                 # Dev server (:5173) & /api + /ws proxy
│   └── src/
│       ├── App.tsx                    # Routes & global WebSocket listener
│       ├── components/
│       │   ├── Layout.tsx             # Collapsible sidebar, status bar & navigation
│       │   ├── WebRtcPlayer.tsx       # WHEP WebRTC player, stall watchdog & auto-recovery
│       │   ├── HlsPlayer.tsx          # HLS stream player for HLS-backed feeds
│       │   ├── CameraFormModal.tsx    # Add/Edit camera & live URL connection tester
│       │   ├── CameraImportModal.tsx  # Bulk Excel (.xlsx) / CSV camera importer
│       │   └── StatusBadge.tsx        # Connection/stream status pills
│       ├── pages/
│       │   ├── DashboardPage.tsx      # Fleet overview, group quick-launch & system usage
│       │   ├── CamerasPage.tsx        # Camera fleet table, test, connect/disconnect
│       │   ├── NvrsPage.tsx           # Multi-vendor NVR setup, channel discovery & import
│       │   ├── GroupsPage.tsx         # Group management & assignment
│       │   ├── LiveViewPage.tsx       # 1–128 video matrix, 4×4 paging, drag-drop, zoom
│       │   └── SettingsPage.tsx       # System health & connection defaults
│       ├── hooks/useStore.ts          # Zustand global store
│       ├── services/
│       │   ├── api.ts                 # Axios REST client (cameras, groups, streams, layouts)
│       │   └── websocket.ts           # Auto-reconnecting WebSocket client
│       └── types/index.ts             # TypeScript API & WS definitions
├── src-tauri/
│   ├── Cargo.toml                     # Tauri v2 desktop wrapper + GStreamer/Win32 D3D11 deps
│   ├── build.rs                       # Tauri build script
│   ├── tauri.conf.json                # Native window, resource bundling & NSIS config
│   ├── capabilities/default.json      # Tauri v2 window permissions
│   ├── icons/                         # Windows .ico & PNG app icons
│   └── src/
│       ├── main.rs                    # Desktop bootstrap, DataDir routing & clean shutdown
│       └── native_player.rs           # Native D3D11 + GStreamer RTSP grid/fullscreen engine
└── scripts/
    ├── start-backend.ps1              # Dev backend launcher
    ├── start-frontend.ps1             # Dev frontend launcher
    ├── build-release.ps1              # Release server / optional installer build
    └── package-installer.ps1          # Full desktop .exe & NSIS setup wizard packager
```

---

## 🧪 Testing & Verification

Run all backend unit, database, and 300-camera load tests:
```powershell
cargo test -p rtsp_camera_backend
```

Run frontend typecheck and production bundle:
```powershell
npm --prefix frontend run build
```

Typecheck the native desktop wrapper:
```powershell
cargo check -p rtsp_vms_desktop
```

---

## 🔒 Security

- **Credential Encryption at Rest**: Camera passwords are encrypted using **AES-256-GCM** (random 12-byte nonce per encryption) before writing to SQLite. Set `CAMERA_ENCRYPTION_KEY` in `.env` for production deployments.
- **Zero Password Exposure**: Passwords are never serialized in REST or WebSocket responses (`has_password: bool` only).
- **RTSP Stream Isolation**: Camera RTSP credentials stay server-side inside the Rust/MediaMTX pipeline; the browser receives only WebRTC (WHEP) media tracks.
- **Optional API Token Auth**: Set `VMS_API_TOKEN` in `.env` to require bearer/header authentication on NVR and channel management endpoints (`/api/nvrs/*`, `/api/channels/*`).

---

## 🔌 API & WebSocket Reference

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/dashboard/stats` | Camera fleet summary statistics |
| `GET` | `/api/cameras` | List cameras with group & status (`LEFT JOIN`) |
| `POST` | `/api/cameras` | Add camera (encrypts password, auto-connects if enabled) |
| `POST` | `/api/cameras/bulk` | Bulk import/update cameras & groups from Excel/CSV |
| `POST` | `/api/cameras/test-url` | Test RTSP host/port reachability before saving |
| `GET` | `/api/cameras/:id` | Get camera details |
| `PUT` | `/api/cameras/:id` | Update camera (reloads or stops worker automatically) |
| `DELETE` | `/api/cameras/:id` | Stop worker, clean MediaMTX paths, delete camera |
| `POST` | `/api/cameras/:id/test` | Test stored camera connection & latency |
| `POST` | `/api/cameras/:id/connect` | Start or wake camera worker |
| `POST` | `/api/cameras/:id/disconnect` | Disconnect camera worker & clean MediaMTX paths |
| `GET` | `/api/cameras/:id/status` | Get current camera status record |
| `GET` | `/api/streams` | List all streams with real-time MediaMTX metrics |
| `GET` | `/api/streams/diagnostics` | Stream codec/resolution/FPS, substream compliance, CPU/RAM & session counts |
| `POST` | `/api/streams/:id/start` | Start camera stream |
| `POST` | `/api/streams/:id/stop` | Stop camera stream |
| `POST` | `/api/streams/:id/reconnect` | Explicitly restart camera worker & MediaMTX ingestion |
| `GET` | `/api/streams/:id/status` | Get stream status & metrics |
| `POST` | `/api/streams/:id/whep` | WebRTC WHEP SDP offer (`?stream=main\|sub`, H.265 fallback on `400`) |
| `PATCH` | `/api/streams/:id/whep/:session` | WebRTC WHEP trickle-ICE candidate update |
| `DELETE` | `/api/streams/:id/whep/:session` | Tear down WebRTC WHEP viewing session |
| `GET` | `/api/streams/:id/live` | Multipart MJPEG fallback stream (`ffmpeg` via `:8554` loopback) |
| `GET` | `/api/streams/:id/hls/*asset` | HLS playlist and segment proxy |
| `GET` | `/api/streams/:id/snapshot` | Deprecated (`410 Gone` — use WebRTC live feed) |
| `GET` | `/api/nvrs` | List registered NVRs |
| `POST` | `/api/nvrs` | Register a new NVR |
| `GET` | `/api/nvrs/profiles` | List built-in vendor NVR profiles |
| `POST` | `/api/nvrs/import` | Bulk import NVRs |
| `POST` | `/api/nvrs/test-config` | Test NVR connection/template before saving |
| `GET` | `/api/nvrs/:id` | Get NVR details |
| `PUT` | `/api/nvrs/:id` | Update NVR configuration |
| `DELETE` | `/api/nvrs/:id` | Delete NVR and its linked channels |
| `POST` | `/api/nvrs/:id/test` | Test stored NVR connection |
| `POST` | `/api/nvrs/:id/discover-channels` | Discover and sync NVR channels |
| `GET` | `/api/nvrs/:id/channels` | List channels for an NVR |
| `POST` | `/api/nvrs/:id/channels` | Add a channel to an NVR |
| `GET` | `/api/channels/duplicates` | Detect duplicate channel/stream URLs |
| `PUT` | `/api/channels/:id` | Update an NVR channel |
| `DELETE` | `/api/channels/:id` | Delete an NVR channel |
| `POST` | `/api/channels/:id/test` | Test an NVR channel connection |
| `POST` | `/api/channels/:id/connect` | Connect an NVR channel worker |
| `POST` | `/api/channels/:id/disconnect` | Disconnect an NVR channel worker |
| `GET` | `/api/layouts/default` | Load persisted default grid size & slot positions |
| `PUT` | `/api/layouts/default` | Save default grid size & slot positions |
| `GET` | `/api/groups` | List all camera groups |
| `POST` | `/api/groups` | Create camera group |
| `PUT` | `/api/groups/:id` | Update camera group |
| `DELETE` | `/api/groups/:id` | Delete group (retains cameras as ungrouped) |
| `GET` | `/api/groups/:id/cameras` | List cameras in group |
| `POST` | `/api/groups/:id/cameras` | Assign camera to group |
| `GET` | `/api/system/health` | Backend & database health check |
| `GET` | `/api/system/resources` | CPU, RAM, network I/O, and active stream counts |
| `WS` | `/ws` | Real-time push (`CameraStatusUpdate`, `DashboardStats`, `SystemResources`, `CameraAdded`, `CameraRemoved`, `StreamStarted`, `StreamStopped`, `NvrStatusUpdate`, `NvrAdded`, `NvrRemoved`, `ChannelStatusUpdate`) |

---

## ⚡ One-Click Launcher (`run-app.bat`)

Run one of these from `E:\V LOKESH\camera_app`:

### Interactive Menu

**CMD:**
```bat
cd /d "E:\V LOKESH\camera_app" && run-app.bat
```

**PowerShell:**
```powershell
Set-Location "E:\V LOKESH\camera_app"; .\run-app.bat
```

### Direct One-Line Commands

| Action | Command (CMD / PowerShell) |
|--------|----------------------------|
| **Web App** (`http://127.0.0.1:8080`) | `.\run-app.bat web` |
| **Desktop App** (Tauri + D3D11/GStreamer) | `.\run-app.bat desktop` |
| **Dev Mode** (Backend + Vite `:5173`) | `.\run-app.bat dev` |
| **Rebuild & Run Web App** (latest fixes) | `.\run-app.bat rebuild` |
| **Rebuild & Run Desktop App** (latest fixes) | `.\run-app.bat rebuild-desktop` |

*(You can also double-click [run-app.bat](run-app.bat) in File Explorer.)*
