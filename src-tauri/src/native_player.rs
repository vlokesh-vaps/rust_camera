use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use anyhow::{anyhow, Result};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_video::prelude::*;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ViewportRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NativeGridSlot {
    pub slot: u32,
    pub camera_id: String,
    pub has_sub_stream: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativePlaybackStats {
    pub available: bool,
    pub adapter_name: String,
    pub adapter_luid: Option<i64>,
    pub active_streams: usize,
    pub sub_streams: usize,
    pub main_streams: usize,
    pub fullscreen_slot: Option<u32>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
struct HitTestState {
    cols: u32,
    rows: u32,
    width: i32,
    height: i32,
    page_start: u32,
    fullscreen_slot: Option<u32>,
}

impl Default for HitTestState {
    fn default() -> Self {
        Self {
            cols: 2,
            rows: 2,
            width: 0,
            height: 0,
            page_start: 0,
            fullscreen_slot: None,
        }
    }
}

struct SlotStream {
    camera_id: String,
    profile: String, // "sub" | "main"
    has_sub_stream: bool,
    bin: gst::Bin,
    comp_pad: gst::Pad,
}

struct NativeEngineInner {
    available: bool,
    adapter_name: String,
    adapter_luid: Option<i64>,
    last_error: Option<String>,
    hwnd: isize,
    pipeline: Option<gst::Pipeline>,
    compositor: Option<gst::Element>,
    capsfilter: Option<gst::Element>,
    streams: HashMap<u32, SlotStream>,
    desired_slots: Vec<NativeGridSlot>,
    cols: u32,
    rows: u32,
    page_start: u32,
    viewport: ViewportRect,
    visible: bool,
    fullscreen_slot: Option<u32>,
    hit_test: Arc<Mutex<HitTestState>>,
}

// SAFETY: Access to NativeEngineInner is serialized behind a single Mutex and GStreamer objects are thread-safe.
unsafe impl Send for NativeEngineInner {}

pub struct NativePlayerState {
    inner: Mutex<NativeEngineInner>,
}

impl NativePlayerState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(NativeEngineInner {
                available: false,
                adapter_name: "Not initialized".to_string(),
                adapter_luid: None,
                last_error: None,
                hwnd: 0,
                pipeline: None,
                compositor: None,
                capsfilter: None,
                streams: HashMap::new(),
                desired_slots: Vec::new(),
                cols: 2,
                rows: 2,
                page_start: 0,
                viewport: ViewportRect {
                    x: 0,
                    y: 0,
                    width: 640,
                    height: 360,
                },
                visible: false,
                fullscreen_slot: None,
                hit_test: Arc::new(Mutex::new(HitTestState::default())),
            }),
        }
    }

    pub fn initialize(&self, app: &AppHandle) {
        bootstrap_gstreamer_env();
        if let Err(e) = gst::init() {
            warn!("GStreamer initialization failed (native D3D11 playback disabled): {}", e);
            if let Ok(mut g) = self.inner.lock() {
                g.available = false;
                g.last_error = Some(format!("GStreamer init failed: {}", e));
            }
            return;
        }

        let (adapter_luid, adapter_name) = find_intel_uhd_adapter_luid();
        info!(
            adapter_name = %adapter_name,
            adapter_luid = ?adapter_luid,
            "Native D3D11 playback adapter selected"
        );

        let hit_test = {
            let g = self.inner.lock().unwrap();
            g.hit_test.clone()
        };

        let hwnd = match create_video_child_hwnd(app, hit_test) {
            Ok(h) => h,
            Err(e) => {
                warn!("Failed creating native D3D11 child HWND: {}", e);
                if let Ok(mut g) = self.inner.lock() {
                    g.available = false;
                    g.last_error = Some(format!("Child HWND creation failed: {}", e));
                }
                return;
            }
        };

        match build_compositor_pipeline(hwnd, adapter_luid) {
            Ok((pipeline, compositor, capsfilter)) => {
                if let Ok(mut g) = self.inner.lock() {
                    g.available = true;
                    g.adapter_name = adapter_name;
                    g.adapter_luid = adapter_luid;
                    g.hwnd = hwnd;
                    g.pipeline = Some(pipeline);
                    g.compositor = Some(compositor);
                    g.capsfilter = Some(capsfilter);
                    g.last_error = None;
                }
                info!("Native D3D11 single-swapchain compositor ready (HWND=0x{:X})", hwnd);
            }
            Err(e) => {
                warn!("Failed creating D3D11 compositor pipeline: {}", e);
                if let Ok(mut g) = self.inner.lock() {
                    g.available = false;
                    g.adapter_name = adapter_name;
                    g.adapter_luid = adapter_luid;
                    g.hwnd = hwnd;
                    g.last_error = Some(format!("D3D11 pipeline error: {}", e));
                }
            }
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut g) = self.inner.lock() {
            let slot_keys: Vec<u32> = g.streams.keys().copied().collect();
            for s in slot_keys {
                if let Some(stream) = g.streams.remove(&s) {
                    let _ = stream.bin.set_state(gst::State::Null);
                    if let Some(ref comp) = g.compositor {
                        let _ = comp.release_request_pad(&stream.comp_pad);
                    }
                    if let Some(ref p) = g.pipeline {
                        let _ = p.remove(&stream.bin);
                    }
                }
            }
            if let Some(p) = g.pipeline.take() {
                let _ = p.set_state(gst::State::Null);
            }
            g.compositor = None;
            g.capsfilter = None;
            destroy_child_hwnd(g.hwnd);
            g.hwnd = 0;
            g.available = false;
        }
    }
}

fn bootstrap_gstreamer_env() {
    let mut bin_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            bin_candidates.push(parent.join("gstreamer").join("bin"));
            bin_candidates.push(parent.join("resources").join("gstreamer").join("bin"));
        }
    }
    if let Ok(root) = std::env::var("GSTREAMER_1_0_ROOT_MSVC_X86_64") {
        bin_candidates.push(PathBuf::from(root).join("bin"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        bin_candidates.push(
            PathBuf::from(local)
                .join("Programs")
                .join("gstreamer")
                .join("1.0")
                .join("msvc_x86_64")
                .join("bin"),
        );
    }
    bin_candidates.push(PathBuf::from(r"C:\gstreamer\1.0\msvc_x86_64\bin"));

    if let Some(gst_bin) = bin_candidates.into_iter().find(|p| p.is_dir()) {
        let current_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![gst_bin.clone()];
        paths.extend(std::env::split_paths(&current_path));
        if let Ok(joined) = std::env::join_paths(paths) {
            std::env::set_var("PATH", joined);
        }
        if let Some(root) = gst_bin.parent() {
            let plugin_dir = root.join("lib").join("gstreamer-1.0");
            if plugin_dir.is_dir() && std::env::var_os("GST_PLUGIN_PATH").is_none() {
                std::env::set_var("GST_PLUGIN_PATH", plugin_dir);
            }
        }
    }
}

#[cfg(windows)]
fn find_intel_uhd_adapter_luid() -> (Option<i64>, String) {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return (None, "Default DXGI Adapter".to_string());
    };

    let mut fallback_name = "Default DXGI Adapter".to_string();
    let mut fallback_luid = None;

    for idx in 0..8u32 {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(idx) }) else {
            break;
        };
        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            let name_len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..name_len]);
            let luid = ((desc.AdapterLuid.HighPart as i64) << 32)
                | ((desc.AdapterLuid.LowPart as u32) as i64);

            if fallback_luid.is_none() {
                fallback_name = name.clone();
                fallback_luid = Some(luid);
            }

            // VendorId 0x8086 = Intel (Intel UHD Graphics 630 supports H.264 & H.265 D3D11VA)
            if desc.VendorId == 0x8086 {
                return (Some(luid), name);
            }
        }
    }

    (fallback_luid, fallback_name)
}

#[cfg(not(windows))]
fn find_intel_uhd_adapter_luid() -> (Option<i64>, String) {
    (None, "Unsupported OS".to_string())
}

#[cfg(windows)]
struct ChildWindowUserData {
    app: AppHandle,
    hit_test: Arc<Mutex<HitTestState>>,
}

#[cfg(windows)]
fn map_point_to_slot(hit: &HitTestState, x: i32, y: i32) -> Option<u32> {
    if let Some(fs) = hit.fullscreen_slot {
        return Some(fs);
    }
    if hit.width <= 0 || hit.height <= 0 || hit.cols == 0 || hit.rows == 0 {
        return None;
    }
    if x < 0 || y < 0 || x >= hit.width || y >= hit.height {
        return None;
    }
    let col = ((x as u64 * hit.cols as u64) / hit.width as u64) as u32;
    let row = ((y as u64 * hit.rows as u64) / hit.height as u64) as u32;
    let local_idx = row * hit.cols + col;
    Some(hit.page_start + local_idx)
}

#[cfg(windows)]
unsafe extern "system" fn video_child_wndproc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, FillRect, HDC};
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetClientRect, GetWindowLongPtrW, SetWindowLongPtrW, CREATESTRUCTW,
        GWLP_USERDATA, WM_CREATE, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCDESTROY,
    };

    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        if !cs.lpCreateParams.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ChildWindowUserData;

    match msg {
        WM_ERASEBKGND => {
            let mut rc = std::mem::zeroed();
            if GetClientRect(hwnd, &mut rc).is_ok() {
                let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x000B0909));
                FillRect(HDC(wparam.0 as *mut std::ffi::c_void), &rc, brush);
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(brush);
            }
            LRESULT(1)
        }
        WM_LBUTTONDBLCLK => {
            if !ptr.is_null() {
                let data = &*ptr;
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if let Ok(ht) = data.hit_test.lock() {
                    if let Some(slot) = map_point_to_slot(&ht, x, y) {
                        let _ = data.app.emit("native-slot-dblclick", slot);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let data = &*ptr;
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if let Ok(ht) = data.hit_test.lock() {
                    if let Some(slot) = map_point_to_slot(&ht, x, y) {
                        let _ = data.app.emit("native-slot-click", slot);
                    }
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(windows)]
fn create_video_child_hwnd(app: &AppHandle, hit_test: Arc<Mutex<HitTestState>>) -> Result<isize> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, RegisterClassW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, WINDOW_EX_STYLE,
        WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS,
    };

    let main_win = app
        .get_webview_window("main")
        .ok_or_else(|| anyhow!("Main Tauri window not found"))?;
    let parent_raw = main_win.hwnd()?.0 as *mut std::ffi::c_void;
    let parent_hwnd = HWND(parent_raw);

    let class_name: Vec<u16> = "RTSP_VMS_D3D11_HOST\0".encode_utf16().collect();
    let hinstance = unsafe { GetModuleHandleW(None) }?;

    let wc = WNDCLASSW {
        style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(video_child_wndproc),
        hInstance: hinstance.into(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let user_data = Box::into_raw(Box::new(ChildWindowUserData {
        app: app.clone(),
        hit_test,
    }));

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            640,
            360,
            parent_hwnd,
            None,
            hinstance,
            Some(user_data as *const std::ffi::c_void),
        )
    }?;

    Ok(hwnd.0 as isize)
}

#[cfg(windows)]
fn update_child_hwnd_bounds(hwnd: isize, rect: &ViewportRect, visible: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, HWND_TOP, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    };

    if hwnd == 0 {
        return;
    }
    let h = HWND(hwnd as *mut std::ffi::c_void);
    unsafe {
        if visible && rect.width > 0 && rect.height > 0 {
            let _ = SetWindowPos(
                h,
                HWND_TOP,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

#[cfg(windows)]
fn destroy_child_hwnd(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

    if hwnd != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(hwnd as *mut std::ffi::c_void));
        }
    }
}

#[cfg(not(windows))]
fn create_video_child_hwnd(_app: &AppHandle, _hit_test: Arc<Mutex<HitTestState>>) -> Result<isize> {
    Err(anyhow!("Native D3D11 HWND is only supported on Windows"))
}

#[cfg(not(windows))]
fn update_child_hwnd_bounds(_hwnd: isize, _rect: &ViewportRect, _visible: bool) {}

#[cfg(not(windows))]
fn destroy_child_hwnd(_hwnd: isize) {}

fn set_adapter_luid_if_supported(elem: &gst::Element, adapter_luid: Option<i64>) {
    if let Some(luid) = adapter_luid {
        if elem.find_property("adapter-luid").is_some() {
            elem.set_property("adapter-luid", luid);
        }
    }
}

fn build_compositor_pipeline(
    hwnd: isize,
    adapter_luid: Option<i64>,
) -> Result<(gst::Pipeline, gst::Element, gst::Element)> {
    let pipeline = gst::Pipeline::with_name("vms_d3d11_pipeline");

    let compositor = gst::ElementFactory::make("d3d11compositor")
        .name("comp")
        .build()
        .map_err(|e| anyhow!("d3d11compositor unavailable: {}", e))?;
    set_adapter_luid_if_supported(&compositor, adapter_luid);
    if compositor.find_property("background").is_some() {
        compositor.set_property_from_str("background", "black");
    }

    let caps = gst::Caps::builder("video/x-raw")
        .features(["memory:D3D11Memory"])
        .field("width", 1280i32)
        .field("height", 720i32)
        .build();
    let capsfilter = gst::ElementFactory::make("capsfilter")
        .name("comp_caps")
        .property("caps", &caps)
        .build()?;

    let sink = gst::ElementFactory::make("d3d11videosink")
        .name("sink")
        .build()
        .map_err(|e| anyhow!("d3d11videosink unavailable: {}", e))?;
    set_adapter_luid_if_supported(&sink, adapter_luid);
    if sink.find_property("sync").is_some() {
        sink.set_property("sync", false);
    }
    if sink.find_property("async").is_some() {
        sink.set_property("async", false);
    }

    pipeline.add_many([&compositor, &capsfilter, &sink])?;
    gst::Element::link_many([&compositor, &capsfilter, &sink])?;

    if let Some(overlay) = sink.dynamic_cast_ref::<gstreamer_video::VideoOverlay>() {
        unsafe {
            overlay.set_window_handle(hwnd as usize);
        }
    } else {
        return Err(anyhow!("d3d11videosink does not implement VideoOverlay"));
    }

    pipeline.set_state(gst::State::Playing)?;
    Ok((pipeline, compositor, capsfilter))
}

fn create_rtsp_slot_bin(
    slot: u32,
    rtsp_url: &str,
    adapter_luid: Option<i64>,
) -> Result<gst::Bin> {
    static NEXT_BIN_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let bin_id = NEXT_BIN_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let bin = gst::Bin::with_name(&format!("slot_{}_{}", slot, bin_id));

    let rtspsrc = gst::ElementFactory::make("rtspsrc")
        .property("location", rtsp_url)
        .property("latency", 80u32)
        .property("drop-on-latency", true)
        .build()?;
    if rtspsrc.find_property("protocols").is_some() {
        rtspsrc.set_property_from_str("protocols", "tcp");
    }
    if rtspsrc.find_property("do-rtsp-keep-alive").is_some() {
        rtspsrc.set_property("do-rtsp-keep-alive", true);
    }

    let queue = gst::ElementFactory::make("queue")
        .property("max-size-buffers", 2u32)
        .build()?;
    if queue.find_property("leaky").is_some() {
        queue.set_property_from_str("leaky", "downstream");
    }

    bin.add_many([&rtspsrc, &queue])?;

    let queue_src = queue
        .static_pad("src")
        .ok_or_else(|| anyhow!("Missing queue src pad"))?;
    let ghost = gst::GhostPad::with_target(&queue_src)?;
    ghost.set_active(true)?;
    bin.add_pad(&ghost)?;

    let bin_weak = bin.downgrade();
    let queue_weak = queue.downgrade();
    let linked = Arc::new(Mutex::new(false));

    rtspsrc.connect_pad_added(move |_src, src_pad| {
        let Ok(mut already) = linked.lock() else {
            return;
        };
        if *already {
            return;
        }
        let Some(caps) = src_pad.current_caps() else {
            return;
        };
        let Some(s) = caps.structure(0) else {
            return;
        };
        if !s.name().starts_with("application/x-rtp") {
            return;
        }
        let media = s.get::<&str>("media").unwrap_or("");
        if media != "video" {
            return;
        }
        let encoding = s.get::<&str>("encoding-name").unwrap_or("").to_ascii_uppercase();
        let (depay_name, parse_name, dec_name) = if encoding == "H265" || encoding == "HEVC" {
            ("rtph265depay", "h265parse", "d3d11h265dec")
        } else if encoding == "H264" {
            ("rtph264depay", "h264parse", "d3d11h264dec")
        } else {
            warn!("Unsupported RTP video encoding '{}' for slot {}", encoding, slot);
            return;
        };

        let (Some(b), Some(q)) = (bin_weak.upgrade(), queue_weak.upgrade()) else {
            return;
        };
        let Ok(depay) = gst::ElementFactory::make(depay_name).build() else {
            return;
        };
        let Ok(parse) = gst::ElementFactory::make(parse_name).build() else {
            return;
        };
        let Ok(dec) = gst::ElementFactory::make(dec_name).build() else {
            warn!("Failed creating hardware decoder {}", dec_name);
            return;
        };
        set_adapter_luid_if_supported(&dec, adapter_luid);

        if b.add_many([&depay, &parse, &dec]).is_err() {
            return;
        }
        if gst::Element::link_many([&depay, &parse, &dec, &q]).is_err() {
            return;
        }
        let _ = depay.sync_state_with_parent();
        let _ = parse.sync_state_with_parent();
        let _ = dec.sync_state_with_parent();

        if let Some(sink_pad) = depay.static_pad("sink") {
            if src_pad.link(&sink_pad).is_ok() {
                *already = true;
                debug!(slot, encoding = %encoding, decoder = %dec_name, "Linked native D3D11 decoder");
            }
        }
    });

    Ok(bin)
}

fn update_compositor_caps(inner: &NativeEngineInner) {
    if let Some(ref cf) = inner.capsfilter {
        let w = inner.viewport.width.max(320);
        let h = inner.viewport.height.max(180);
        let caps = gst::Caps::builder("video/x-raw")
            .features(["memory:D3D11Memory"])
            .field("width", w)
            .field("height", h)
            .build();
        cf.set_property("caps", &caps);
    }
}

fn apply_compositor_geometry(inner: &NativeEngineInner) {
    let vw = inner.viewport.width.max(320);
    let vh = inner.viewport.height.max(180);
    let cols = inner.cols.max(1) as i32;
    let rows = inner.rows.max(1) as i32;
    let cell_w = (vw / cols).max(32);
    let cell_h = (vh / rows).max(18);

    for (slot, stream) in &inner.streams {
        let pad = &stream.comp_pad;
        if let Some(fs_slot) = inner.fullscreen_slot {
            if *slot == fs_slot {
                pad.set_property("xpos", 0i32);
                pad.set_property("ypos", 0i32);
                pad.set_property("width", vw);
                pad.set_property("height", vh);
                pad.set_property("zorder", 100u32);
                pad.set_property("alpha", 1.0f64);
            } else {
                pad.set_property("xpos", 0i32);
                pad.set_property("ypos", 0i32);
                pad.set_property("width", 1i32);
                pad.set_property("height", 1i32);
                pad.set_property("zorder", 0u32);
                pad.set_property("alpha", 0.0f64);
            }
        } else {
            let local_idx = slot.saturating_sub(inner.page_start) as i32;
            let col = local_idx % cols;
            let row = local_idx / cols;
            pad.set_property("xpos", col * cell_w);
            pad.set_property("ypos", row * cell_h);
            pad.set_property("width", cell_w);
            pad.set_property("height", cell_h);
            pad.set_property("zorder", 0u32);
            pad.set_property("alpha", 1.0f64);
        }
    }

    if let Ok(mut ht) = inner.hit_test.lock() {
        ht.cols = inner.cols;
        ht.rows = inner.rows;
        ht.width = inner.viewport.width;
        ht.height = inner.viewport.height;
        ht.page_start = inner.page_start;
        ht.fullscreen_slot = inner.fullscreen_slot;
    }
}

fn attach_slot_stream(
    inner: &mut NativeEngineInner,
    slot: u32,
    camera_id: &str,
    profile: &str,
    has_sub_stream: bool,
) -> Result<()> {
    let (Some(pipeline), Some(compositor)) = (inner.pipeline.as_ref(), inner.compositor.as_ref()) else {
        return Err(anyhow!("Native pipeline not initialized"));
    };

    let suffix = if profile == "main" || !has_sub_stream {
        "main"
    } else {
        "sub"
    };
    let rtsp_url = format!("rtsp://127.0.0.1:8554/cam_{}_{}", camera_id, suffix);
    let bin = create_rtsp_slot_bin(slot, &rtsp_url, inner.adapter_luid)?;

    pipeline.add(&bin)?;
    let comp_pad = compositor
        .request_pad_simple("sink_%u")
        .ok_or_else(|| anyhow!("Failed requesting d3d11compositor sink pad"))?;

    if comp_pad.find_property("sizing-policy").is_some() {
        comp_pad.set_property_from_str("sizing-policy", "keep-aspect-ratio");
    }

    let bin_src = bin
        .static_pad("src")
        .ok_or_else(|| anyhow!("Missing bin src ghost pad"))?;
    bin_src.link(&comp_pad)?;
    bin.sync_state_with_parent()?;

    inner.streams.insert(
        slot,
        SlotStream {
            camera_id: camera_id.to_string(),
            profile: profile.to_string(),
            has_sub_stream,
            bin,
            comp_pad,
        },
    );
    Ok(())
}

fn detach_slot_stream(inner: &mut NativeEngineInner, slot: u32) {
    if let Some(stream) = inner.streams.remove(&slot) {
        let _ = stream.bin.set_state(gst::State::Null);
        if let Some(ref comp) = inner.compositor {
            let _ = comp.release_request_pad(&stream.comp_pad);
        }
        if let Some(ref pipeline) = inner.pipeline {
            let _ = pipeline.remove(&stream.bin);
        }
    }
}

fn sync_streams_with_desired(inner: &mut NativeEngineInner) {
    if !inner.available {
        return;
    }

    let desired_map: HashMap<u32, NativeGridSlot> = inner
        .desired_slots
        .iter()
        .filter(|s| s.enabled && !s.camera_id.is_empty())
        .map(|s| (s.slot, s.clone()))
        .collect();

    // 1. Remove slots no longer present or whose camera/profile changed
    let existing_keys: Vec<u32> = inner.streams.keys().copied().collect();
    for slot in existing_keys {
        let target_profile = if inner.fullscreen_slot == Some(slot) {
            "main"
        } else {
            "sub"
        };
        let keep = desired_map.get(&slot).is_some_and(|d| {
            let effective_profile = if target_profile == "main" || !d.has_sub_stream {
                "main"
            } else {
                "sub"
            };
            inner
                .streams
                .get(&slot)
                .is_some_and(|cur| cur.camera_id == d.camera_id && cur.profile == effective_profile)
        });
        if !keep {
            detach_slot_stream(inner, slot);
        }
    }

    // 2. Add missing slots
    for (slot, d) in desired_map {
        if !inner.streams.contains_key(&slot) {
            let effective_profile = if inner.fullscreen_slot == Some(slot) || !d.has_sub_stream {
                "main"
            } else {
                "sub"
            };
            if let Err(e) = attach_slot_stream(
                inner,
                slot,
                &d.camera_id,
                effective_profile,
                d.has_sub_stream,
            ) {
                warn!(slot, camera_id = %d.camera_id, error = %e, "Failed attaching native RTSP slot");
                inner.last_error = Some(e.to_string());
            }
        }
    }

    update_compositor_caps(inner);
    apply_compositor_geometry(inner);
}

#[tauri::command]
pub fn is_native_playback_available(state: tauri::State<'_, NativePlayerState>) -> bool {
    state.inner.lock().map(|g| g.available).unwrap_or(false)
}

#[tauri::command]
pub fn update_native_grid(
    slots: Vec<NativeGridSlot>,
    cols: u32,
    rows: u32,
    page_start: u32,
    bounds: ViewportRect,
    visible: bool,
    state: tauri::State<'_, NativePlayerState>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().map_err(|e| e.to_string())?;
    inner.desired_slots = slots;
    inner.cols = cols.max(1);
    inner.rows = rows.max(1);
    inner.page_start = page_start;
    inner.viewport = bounds.clone();
    inner.visible = visible;

    if inner.available {
        update_child_hwnd_bounds(inner.hwnd, &bounds, visible);
        sync_streams_with_desired(&mut inner);
    }
    Ok(())
}

#[tauri::command]
pub fn set_viewport_rect(
    bounds: ViewportRect,
    state: tauri::State<'_, NativePlayerState>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().map_err(|e| e.to_string())?;
    inner.viewport = bounds.clone();
    if inner.available {
        update_child_hwnd_bounds(inner.hwnd, &bounds, inner.visible);
        update_compositor_caps(&inner);
        apply_compositor_geometry(&inner);
    }
    Ok(())
}

#[tauri::command]
pub fn set_native_visible(
    visible: bool,
    state: tauri::State<'_, NativePlayerState>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().map_err(|e| e.to_string())?;
    inner.visible = visible;
    if inner.available {
        let rect = inner.viewport.clone();
        update_child_hwnd_bounds(inner.hwnd, &rect, visible);
    }
    Ok(())
}

#[tauri::command]
pub fn set_fullscreen_slot(
    slot: Option<u32>,
    camera_id: Option<String>,
    state: tauri::State<'_, NativePlayerState>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().map_err(|e| e.to_string())?;
    inner.fullscreen_slot = slot;
    if let (Some(fs_slot), Some(cam_id)) = (slot, camera_id) {
        if !inner.desired_slots.iter().any(|s| s.slot == fs_slot && s.camera_id == cam_id) {
            inner.desired_slots.push(NativeGridSlot {
                slot: fs_slot,
                camera_id: cam_id,
                has_sub_stream: true,
                enabled: true,
            });
        }
    }
    if inner.available {
        sync_streams_with_desired(&mut inner);
    }
    Ok(())
}

#[tauri::command]
pub fn get_native_playback_stats(
    state: tauri::State<'_, NativePlayerState>,
) -> Result<NativePlaybackStats, String> {
    let inner = state.inner.lock().map_err(|e| e.to_string())?;
    let sub_streams = inner.streams.values().filter(|s| s.profile == "sub").count();
    let main_streams = inner.streams.values().filter(|s| s.profile == "main").count();
    Ok(NativePlaybackStats {
        available: inner.available,
        adapter_name: inner.adapter_name.clone(),
        adapter_luid: inner.adapter_luid,
        active_streams: inner.streams.len(),
        sub_streams,
        main_streams,
        fullscreen_slot: inner.fullscreen_slot,
        last_error: inner.last_error.clone(),
    })
}
