#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod native_player;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tracing::{error, info};

use rtsp_camera_backend::{start_backend_server, RunningServer, ServerOptions};

struct LogFileWriter(Arc<Mutex<std::fs::File>>);

impl Write for LogFileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut f) = self.0.lock() {
            f.write(buf)
        } else {
            Ok(buf.len())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Ok(mut f) = self.0.lock() {
            f.flush()
        } else {
            Ok(())
        }
    }
}

fn init_file_logging(log_dir: &PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(log_dir);
    let log_file_path = log_dir.join("app.log");
    let log_level = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "rtsp_camera_backend=info,rtsp_vms_desktop=info,sqlx=warn".to_string());

    if let Ok(file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_file_path)
    {
        let shared = Arc::new(Mutex::new(file));
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(&log_level))
            .with_ansi(false)
            .with_writer(move || LogFileWriter(shared.clone()))
            .compact()
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(&log_level))
            .compact()
            .try_init();
    }

    log_file_path
}

fn resolve_writable_data_dir(app: &tauri::AppHandle, exe_dir: &PathBuf) -> PathBuf {
    // Prefer portable ./data if it already exists and is writable (e.g. portable folder run),
    // otherwise use %LOCALAPPDATA%\com.rtspvms.desktop\data so Program Files installs work without UAC.
    let portable_data = exe_dir.join("data");
    if portable_data.is_dir() {
        let probe = portable_data.join(".write_test");
        if std::fs::write(&probe, b"ok").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return portable_data;
        }
    }

    let local_data = app
        .path()
        .app_local_data_dir()
        .unwrap_or_else(|_| exe_dir.join("data"))
        .join("data");
    let _ = std::fs::create_dir_all(&local_data);
    local_data
}

fn resolve_resource_file(app: &tauri::AppHandle, exe_dir: &PathBuf, rel: &str) -> PathBuf {
    if let Ok(res_dir) = app.path().resource_dir() {
        let p = res_dir.join(rel);
        if p.exists() {
            return p;
        }
    }
    let direct = exe_dir.join(rel);
    if direct.exists() {
        return direct;
    }
    let parent_rel = PathBuf::from("..").join(rel);
    if parent_rel.exists() {
        return parent_rel;
    }
    PathBuf::from(rel)
}

fn build_error_data_url(error_msg: &str, log_path: &PathBuf) -> String {
    let escaped_err = error_msg
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let escaped_log = log_path
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");

    let html = format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<title>RTSP VMS — Startup Error</title>
<style>
  body {{ margin:0; font-family:Segoe UI,sans-serif; background:#09090b; color:#f4f4f5; display:flex; align-items:center; justify-content:center; height:100vh; }}
  .card {{ max-width:680px; background:#18181b; border:1px solid #3f3f46; border-radius:12px; padding:28px; box-shadow:0 20px 50px rgba(0,0,0,.5); }}
  h1 {{ margin:0 0 10px; font-size:20px; color:#f87171; }}
  p {{ color:#a1a1aa; font-size:14px; line-height:1.5; }}
  pre {{ background:#09090b; border:1px solid #27272a; padding:12px; border-radius:8px; color:#fca5a5; white-space:pre-wrap; word-break:break-word; font-size:12px; }}
  code {{ color:#fb923c; }}
</style>
</head>
<body>
  <div class="card">
    <h1>RTSP VMS Backend Failed to Start</h1>
    <p>The embedded VMS server encountered an error during initialization:</p>
    <pre>{escaped_err}</pre>
    <p>Diagnostic log file: <code>{escaped_log}</code></p>
  </div>
</body>
</html>"#
    );

    // Simple percent encoding for data URL
    let mut encoded = String::from("data:text/html;charset=utf-8,");
    for b in html.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(b as char);
            }
            _ => encoded.push_str(&format!("%{:02X}", b)),
        }
    }
    encoded
}

fn main() {
    let _ = dotenvy::from_filename("backend/.env");
    let _ = dotenvy::dotenv();

    let running_server: Arc<Mutex<Option<RunningServer>>> = Arc::new(Mutex::new(None));
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed to create Tokio runtime"),
    );

    let server_slot = running_server.clone();
    let rt_setup = rt.clone();

    let app = tauri::Builder::default()
        .manage(native_player::NativePlayerState::new())
        .invoke_handler(tauri::generate_handler![
            native_player::is_native_playback_available,
            native_player::update_native_grid,
            native_player::set_viewport_rect,
            native_player::set_native_visible,
            native_player::set_fullscreen_slot,
            native_player::get_native_playback_stats
        ])
        .setup(move |app| {
            let handle = app.handle();
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| PathBuf::from("."));

            let data_dir = resolve_writable_data_dir(handle, &exe_dir);
            let log_dir = data_dir
                .parent()
                .map(|p| p.join("logs"))
                .unwrap_or_else(|| exe_dir.join("logs"));
            let log_file_path = init_file_logging(&log_dir);

            info!("Starting RTSP VMS Desktop v{}", env!("CARGO_PKG_VERSION"));
            info!("Data directory: {:?}", data_dir);

            let db_path = data_dir.join("cameras.db");
            let database_url = format!("sqlite:{}", db_path.to_string_lossy().replace('\\', "/"));

            let mediamtx_config = resolve_resource_file(handle, &exe_dir, "config/mediamtx.yml");
            let mediamtx_bin = resolve_resource_file(handle, &exe_dir, "bin/mediamtx.exe");
            let bin_dir = mediamtx_bin
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| exe_dir.join("bin"));

            // Bind exclusively on 127.0.0.1:0 so this desktop app never collides with dev port 8080
            let opts = ServerOptions {
                host: "127.0.0.1".to_string(),
                port: 0,
                allow_ephemeral_fallback: true,
                database_url,
                mediamtx_config,
                bin_dir,
                log_dir,
                frontend_dist: None,
            };

            let target_url: WebviewUrl = match rt_setup.block_on(start_backend_server(opts)) {
                Ok(server) => {
                    let port = server.bound_port;
                    if let Ok(mut guard) = server_slot.lock() {
                        *guard = Some(server);
                    }
                    let url_str = format!("http://127.0.0.1:{}", port);
                    info!("Opening RTSP VMS desktop window at {}", url_str);
                    WebviewUrl::External(url_str.parse()?)
                }
                Err(e) => {
                    let err_msg = format!("{:#}", e);
                    error!("Failed to start RTSP VMS backend engine: {}", err_msg);
                    let data_url = build_error_data_url(&err_msg, &log_file_path);
                    WebviewUrl::External(data_url.parse()?)
                }
            };

            WebviewWindowBuilder::new(app, "main", target_url)
                .title("RTSP VMS — Camera Management System")
                .inner_size(1440.0, 900.0)
                .min_inner_size(1024.0, 680.0)
                .resizable(true)
                .maximizable(true)
                .minimizable(true)
                .closable(true)
                .decorations(true)
                .center()
                .build()?;

            app.state::<native_player::NativePlayerState>()
                .initialize(app.handle());

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Failed to build RTSP VMS desktop application");

    let server_shutdown = running_server.clone();
    let rt_shutdown = rt.clone();
    let cleaned_up = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cleaned_up_exit = cleaned_up.clone();

    app.run(move |app_handle, event| {
        if let RunEvent::Exit = event {
            if !cleaned_up_exit.swap(true, std::sync::atomic::Ordering::SeqCst) {
                app_handle
                    .state::<native_player::NativePlayerState>()
                    .shutdown();
                if let Ok(mut guard) = server_shutdown.lock() {
                    if let Some(server) = guard.take() {
                        rt_shutdown.block_on(server.shutdown());
                    }
                }
            }
        }
    });
}
