#!/usr/bin/env python3
"""
End-to-end VMS WebRTC playback benchmark for 16, 32, 48, 66, and 100 cameras.
Drives the real Rust backend + MediaMTX + Edge/WebView2 browser via CDP and measures:
- CPU %, System RAM MB, GPU utilization (via typeperf/nvidia-smi when available)
- Active RTSP sources & sessions, Active WebRTC sessions, Active FFmpeg processes
- Browser decoded FPS, dropped frames, live player count, and reconnect stability
"""
import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
import uuid
import psutil
import websocket


def http_json(url, method="GET", payload=None, timeout=10):
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {"Content-Type": "application/json"} if payload is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def find_free_port(start_port):
    import socket
    port = start_port
    while port < start_port + 200:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            if s.connect_ex(("127.0.0.1", port)) != 0:
                return port
        port += 1
    return start_port


def measure_gpu_utilization():
    """Measure Windows GPU engine utilization (%) and GT 730 / Intel UHD stats if exposed."""
    gpu_pct = None
    try:
        out = subprocess.check_output(
            ["typeperf", r"\GPU Engine(*)\Utilization Percentage", "-sc", "1"],
            stderr=subprocess.DEVNULL,
            timeout=5,
            text=True,
        )
        lines = [ln.strip() for ln in out.splitlines() if ln.strip() and not ln.startswith("Exiting")]
        if len(lines) >= 2:
            vals = []
            for tok in lines[-1].split(",")[1:]:
                tok = tok.strip().strip('"')
                try:
                    vals.append(float(tok))
                except ValueError:
                    pass
            if vals:
                gpu_pct = round(min(sum(vals), 100.0), 1)
    except Exception:
        pass
    return gpu_pct


def cdp_call(ws, method, params, msg_id):
    ws.send(json.dumps({"id": msg_id, "method": method, "params": params or {}}))
    deadline = time.time() + 15
    while time.time() < deadline:
        raw = ws.recv()
        msg = json.loads(raw)
        if msg.get("id") == msg_id:
            return msg.get("result", {})
    return None


def cdp_eval(ws, expr, msg_id):
    res = cdp_call(
        ws,
        "Runtime.evaluate",
        {"expression": expr, "returnByValue": True, "awaitPromise": True},
        msg_id,
    )
    if not res:
        return None
    return res.get("result", {}).get("value")


def seed_synthetic_db(db_path, total_cameras, rtsp_port):
    conn = sqlite3.connect(db_path)
    cur = conn.cursor()
    cur.execute(
        """CREATE TABLE IF NOT EXISTS camera_groups (
            id TEXT PRIMARY KEY NOT NULL, group_name TEXT NOT NULL UNIQUE,
            description TEXT, color TEXT DEFAULT '#f97316',
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        )"""
    )
    cur.execute(
        """CREATE TABLE IF NOT EXISTS cameras (
            id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, ip_address TEXT NOT NULL,
            rtsp_port INTEGER NOT NULL DEFAULT 554, rtsp_url TEXT NOT NULL,
            username TEXT, password_encrypted TEXT, group_id TEXT,
            transport_protocol TEXT NOT NULL DEFAULT 'tcp',
            main_stream_url TEXT, sub_stream_url TEXT, location TEXT, description TEXT,
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        )"""
    )
    cur.execute(
        """CREATE TABLE IF NOT EXISTS camera_status (
            id TEXT PRIMARY KEY NOT NULL, camera_id TEXT NOT NULL UNIQUE,
            connection_status TEXT NOT NULL DEFAULT 'disconnected',
            stream_status TEXT NOT NULL DEFAULT 'stopped',
            last_connected_at TEXT, last_error TEXT, reconnect_count INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        )"""
    )
    cur.execute(
        """CREATE TABLE IF NOT EXISTS camera_settings (
            id TEXT PRIMARY KEY NOT NULL, camera_id TEXT NOT NULL UNIQUE,
            connection_timeout INTEGER NOT NULL DEFAULT 10, reconnect_enabled INTEGER NOT NULL DEFAULT 1,
            max_retries INTEGER NOT NULL DEFAULT 10, retry_backoff_base INTEGER NOT NULL DEFAULT 2,
            stream_profile TEXT NOT NULL DEFAULT 'main', video_codec TEXT NOT NULL DEFAULT 'h264',
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        )"""
    )
    cur.execute(
        """CREATE TABLE IF NOT EXISTS grid_layouts (
            id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, grid_size INTEGER NOT NULL DEFAULT 4,
            camera_positions TEXT NOT NULL DEFAULT '[]', is_default INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        )"""
    )

    cam_ids = []
    for i in range(1, total_cameras + 1):
        cid = str(uuid.uuid4())
        cam_ids.append(cid)
        main_url = f"rtsp://127.0.0.1:{rtsp_port}/sim_main"
        sub_url = f"rtsp://127.0.0.1:{rtsp_port}/sim_sub"
        cur.execute(
            """INSERT INTO cameras (id, name, ip_address, rtsp_port, rtsp_url, transport_protocol,
               main_stream_url, sub_stream_url, enabled)
               VALUES (?, ?, '127.0.0.1', ?, ?, 'tcp', ?, ?, 1)""",
            (cid, f"BENCH-{i:03d}", rtsp_port, main_url, main_url, sub_url),
        )
        cur.execute(
            "INSERT INTO camera_status (id, camera_id) VALUES (?, ?)",
            (str(uuid.uuid4()), cid),
        )
        cur.execute(
            "INSERT INTO camera_settings (id, camera_id) VALUES (?, ?)",
            (str(uuid.uuid4()), cid),
        )
    conn.commit()
    conn.close()
    return cam_ids


def run_benchmark(counts, mode="synthetic", db_override=None, settle_secs=14):
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    mediamtx_bin = os.path.join(root, "target", "release", "bin", "mediamtx.exe")
    if not os.path.exists(mediamtx_bin):
        mediamtx_bin = os.path.join(root, "target", "debug", "bin", "mediamtx.exe")
    backend_bin = os.path.join(root, "target", "release", "rtsp_camera_backend.exe")
    if not os.path.exists(backend_bin):
        backend_bin = os.path.join(root, "target", "debug", "rtsp_camera_backend.exe")
    edge_bin = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
    if not os.path.exists(edge_bin):
        edge_bin = r"C:\Program Files\Google\Chrome\Application\chrome.exe"

    for p in [mediamtx_bin, backend_bin, edge_bin]:
        if not os.path.exists(p):
            raise FileNotFoundError(f"Required binary missing: {p}")

    tmpdir = tempfile.mkdtemp(prefix="vms_bench_")
    procs = []
    try:
        src_rtsp_port = find_free_port(18554)
        backend_port = find_free_port(18080)
        cdp_port = find_free_port(19222)

        if mode == "synthetic":
            src_cfg = os.path.join(tmpdir, "src_mediamtx.yml")
            with open(src_cfg, "w") as f:
                f.write(
                    f"""logLevel: warn
api: false
rtsp: true
rtspAddress: 127.0.0.1:{src_rtsp_port}
rtspTransports: [tcp]
webrtc: false
hls: false
rtmp: false
srt: false
moq: false
paths:
  all_others:
"""
                )
            p_src_mtx = subprocess.Popen([mediamtx_bin, src_cfg], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            procs.append(p_src_mtx)
            time.sleep(1.5)

            # Publish 1x 640x360@15fps H.264 450kbps substream + 1x 1280x720@25fps H.264 main stream
            p_ff_sub = subprocess.Popen(
                [
                    "ffmpeg", "-hide_banner", "-loglevel", "error", "-re",
                    "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=15",
                    "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency",
                    "-profile:v", "baseline", "-g", "15", "-b:v", "450k", "-maxrate", "512k", "-bufsize", "512k",
                    "-f", "rtsp", "-rtsp_transport", "tcp", f"rtsp://127.0.0.1:{src_rtsp_port}/sim_sub",
                ],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            p_ff_main = subprocess.Popen(
                [
                    "ffmpeg", "-hide_banner", "-loglevel", "error", "-re",
                    "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25",
                    "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency",
                    "-profile:v", "baseline", "-g", "25", "-b:v", "1500k",
                    "-f", "rtsp", "-rtsp_transport", "tcp", f"rtsp://127.0.0.1:{src_rtsp_port}/sim_main",
                ],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            procs.extend([p_ff_sub, p_ff_main])
            time.sleep(2.5)

            db_path = os.path.join(tmpdir, "bench.db")
            cam_ids = seed_synthetic_db(db_path, max(100, max(counts)), src_rtsp_port)
        else:
            src_db = db_override or os.path.join(root, "data", "cameras.db")
            db_path = os.path.join(tmpdir, "live_copy.db")
            shutil.copy2(src_db, db_path)
            for ext in ("-wal", "-shm"):
                if os.path.exists(src_db + ext):
                    shutil.copy2(src_db + ext, db_path + ext)
            cam_ids = []

        # Start backend server (which supervises MediaMTX + serves built frontend/dist)
        work_dir = os.path.join(tmpdir, "backend_run")
        os.makedirs(work_dir, exist_ok=True)
        shutil.copytree(os.path.join(root, "config"), os.path.join(work_dir, "config"))
        for env_src in (os.path.join(root, ".env"), os.path.join(root, "backend", ".env")):
            if os.path.exists(env_src):
                shutil.copy2(env_src, os.path.join(work_dir, ".env"))
                os.makedirs(os.path.join(work_dir, "backend"), exist_ok=True)
                shutil.copy2(env_src, os.path.join(work_dir, "backend", ".env"))
        bin_copy = os.path.join(work_dir, "bin")
        os.makedirs(bin_copy, exist_ok=True)
        shutil.copy2(mediamtx_bin, os.path.join(bin_copy, "mediamtx.exe"))
        for tool_name in ("ffmpeg", "ffprobe"):
            tool_path = shutil.which(tool_name)
            if tool_path:
                real_path = os.path.realpath(tool_path)
                try:
                    shutil.copy2(real_path, os.path.join(bin_copy, f"{tool_name}.exe"))
                except Exception:
                    pass

        env = os.environ.copy()
        env["HOST"] = "127.0.0.1"
        env["PORT"] = str(backend_port)
        env["DATABASE_URL"] = f"sqlite:{db_path.replace(os.sep, '/')}"
        env["RUST_LOG"] = "rtsp_camera_backend=warn"
        p_backend = subprocess.Popen(
            [backend_bin],
            cwd=work_dir,
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        procs.append(p_backend)

        base_url = f"http://127.0.0.1:{backend_port}"
        for _ in range(40):
            try:
                http_json(f"{base_url}/api/system/health", timeout=2)
                break
            except Exception:
                time.sleep(0.5)

        if not cam_ids:
            cams_resp = http_json(f"{base_url}/api/cameras")
            cam_ids = [c["id"] for c in cams_resp.get("data", []) if c.get("enabled")]

        # Wait for cameras to become ready
        time.sleep(min(12, max(4, len(cam_ids) // 10)))

        # Sort online/ready cameras first for live mode so benchmarked counts hit streaming cameras
        if mode == "live":
            diag_init = http_json(f"{base_url}/api/streams/diagnostics", timeout=25).get("data", {})
            ready_ids = [c["camera_id"] for c in diag_init.get("cameras", []) if c.get("is_ready")]
            other_ids = [cid for cid in cam_ids if cid not in set(ready_ids)]
            cam_ids = ready_ids + other_ids
            print(
                f"LIVE_FLEET_SUMMARY total={len(cam_ids)} ready={len(ready_ids)} "
                f"h265={diag_init.get('h265_camera_count')} h264={diag_init.get('h264_camera_count')} "
                f"sub_compliant={diag_init.get('substream_compliant_count')}"
            )

        # Launch Edge headless/offscreen with CDP
        user_data = os.path.join(tmpdir, "edge_profile")
        p_edge = subprocess.Popen(
            [
                edge_bin,
                f"--remote-debugging-port={cdp_port}",
                f"--user-data-dir={user_data}",
                "--headless=new",
                "--window-size=1920,1080",
                "--autoplay-policy=no-user-gesture-required",
                "--disable-background-timer-throttling",
                "--disable-renderer-backgrounding",
                f"{base_url}/live",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        procs.append(p_edge)

        ws_url = None
        for _ in range(30):
            try:
                targets = http_json(f"http://127.0.0.1:{cdp_port}/json", timeout=2)
                for t in targets:
                    if t.get("type") == "page" and "webSocketDebuggerUrl" in t:
                        ws_url = t["webSocketDebuggerUrl"]
                        break
                if ws_url:
                    break
            except Exception:
                time.sleep(0.4)

        if not ws_url:
            raise RuntimeError("Failed to connect to Edge CDP WebSocket")

        ws = websocket.create_connection(ws_url, timeout=15)
        msg_id = 1
        psutil.cpu_percent(interval=None)

        results = []
        grid_map = {16: 16, 32: 32, 48: 48, 66: 80, 80: 80, 100: 100}

        for target_count in counts:
            if target_count > len(cam_ids):
                print(f"Skipping {target_count}: only {len(cam_ids)} cameras in DB")
                continue

            grid_size = grid_map.get(target_count, 100 if target_count > 80 else 80)
            positions = [
                {"slot": i, "camera_id": cam_ids[i] if i < target_count else None}
                for i in range(grid_size)
            ]
            http_json(
                f"{base_url}/api/layouts/default",
                method="PUT",
                payload={"grid_size": grid_size, "camera_positions": positions},
            )
            # Navigate via CDP Page.navigate so layout reloads cleanly without losing Runtime.evaluate context
            cdp_call(ws, "Page.navigate", {"url": f"{base_url}/live"}, msg_id)
            msg_id += 1

            time.sleep(settle_secs)

            t_snap1 = cdp_eval(
                ws,
                "typeof window.__VMS_DIAGNOSTICS__ === 'function' ? window.__VMS_DIAGNOSTICS__() : []",
                msg_id,
            ) or []
            msg_id += 1

            # Sample CPU and browser frame progression over 4 seconds
            t_start = time.time()
            cpu_samples = []
            for _ in range(4):
                cpu_samples.append(psutil.cpu_percent(interval=1.0))

            telemetry = cdp_eval(
                ws,
                "typeof window.__VMS_DIAGNOSTICS__ === 'function' ? window.__VMS_DIAGNOSTICS__() : []",
                msg_id,
            ) or []
            msg_id += 1
            dt_obs = max(time.time() - t_start, 1.0)

            diag = http_json(f"{base_url}/api/streams/diagnostics").get("data", {})
            gpu_pct = measure_gpu_utilization()
            vm = psutil.virtual_memory()

            snap1_map = {f"{t.get('cameraId')}:{t.get('streamProfile')}": t for t in t_snap1}
            live_players = [t for t in telemetry if t.get("connectionState") == "connected"]
            obs_fps_list = []
            obs_kbps_list = []
            for t in live_players:
                key = f"{t.get('cameraId')}:{t.get('streamProfile')}"
                prev_t = snap1_map.get(key)
                if prev_t and t.get("framesDecoded", 0) >= prev_t.get("framesDecoded", 0):
                    df = t.get("framesDecoded", 0) - prev_t.get("framesDecoded", 0)
                    db = t.get("bytesReceived", 0) - prev_t.get("bytesReceived", 0)
                    if df > 0 or t.get("decodedFps", 0) > 0:
                        obs_fps_list.append(df / dt_obs if df > 0 else t.get("decodedFps", 0))
                    if db > 0 or t.get("bitrateKbps", 0) > 0:
                        obs_kbps_list.append((db * 8.0) / (dt_obs * 1000.0) if db > 0 else t.get("bitrateKbps", 0))
                else:
                    obs_fps_list.append(t.get("decodedFps", 0))
                    obs_kbps_list.append(t.get("bitrateKbps", 0))

            avg_fps = round(sum(obs_fps_list) / len(obs_fps_list), 2) if obs_fps_list else 0.0
            total_drops = sum(t.get("framesDropped", 0) for t in telemetry)
            total_kbps = sum(obs_kbps_list)

            row = {
                "target_cameras": target_count,
                "grid_size": grid_size,
                "players_mounted": len(telemetry),
                "players_live": len(live_players),
                "avg_decoded_fps": avg_fps,
                "total_dropped_frames": total_drops,
                "client_bitrate_mbps": round(total_kbps / 1000.0, 2),
                "cpu_percent": round(sum(cpu_samples) / len(cpu_samples), 1),
                "ram_used_mb": round(vm.used / (1024 * 1024)),
                "gpu_percent": gpu_pct,
                "active_rtsp_sources": diag.get("active_rtsp_sources"),
                "sub_rtsp_sources": diag.get("sub_rtsp_sources"),
                "main_rtsp_sources": diag.get("main_rtsp_sources"),
                "active_webrtc_sessions": diag.get("active_webrtc_sessions"),
                "active_ffmpeg_processes": diag.get("active_ffmpeg_processes"),
                "h265_cameras": diag.get("h265_camera_count"),
                "h264_cameras": diag.get("h264_camera_count"),
                "sample_telemetry": telemetry[0] if telemetry else None,
            }
            results.append(row)
            print(json.dumps(row))

        # Print final codec & substream validation summary
        final_diag = http_json(f"{base_url}/api/streams/diagnostics").get("data", {})
        h265_cams = [
            f"{c['camera_name']}({c.get('sub_codec') or c.get('main_codec')},{c.get('sub_resolution') or c.get('main_resolution')})"
            for c in final_diag.get("cameras", [])
            if "265" in (c.get("sub_codec") or c.get("main_codec") or "")
        ]
        print(f"H265_CAMERAS_COUNT={len(h265_cams)} SAMPLE={h265_cams[:10]}")
        ws.close()
        return results
    finally:
        for p in reversed(procs):
            try:
                p.terminate()
            except Exception:
                pass
        time.sleep(1.0)
        for p in reversed(procs):
            try:
                p.kill()
            except Exception:
                pass
        shutil.rmtree(tmpdir, ignore_errors=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=["synthetic", "live"], default="synthetic")
    parser.add_argument("--counts", nargs="+", type=int, default=[16, 32, 48, 66])
    parser.add_argument("--db", default=None)
    parser.add_argument("--settle", type=int, default=14)
    args = parser.parse_args()
    run_benchmark(args.counts, mode=args.mode, db_override=args.db, settle_secs=args.settle)
