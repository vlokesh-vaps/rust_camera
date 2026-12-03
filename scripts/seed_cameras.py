#!/usr/bin/env python3
"""
Seed camera app database with user-provided RTSP cameras and organized groups.
Uses AES-256-GCM encryption compatible with backend EncryptionService.
"""
import os
import re
import uuid
import base64
import hashlib
import sqlite3
from datetime import datetime, timezone
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

RAW_CAMERAS = [
    "rtsp://user1:Admin123@172.16.15.123:554/1/1",
    "rtsp://user1:Admin123@172.16.15.120:554/1/1",
    "rtsp://user1:Admin123@172.16.15.121:554/1/1",
    "rtsp://user1:Admin123@172.16.15.113:554/1/1",
    "rtsp://user1:Admin123@172.16.15.131:554/1/1",
    "rtsp://user1:Admin123@172.16.15.129:554/1/1",
    "rtsp://user1:Admin123@172.16.15.133:554/1/1",
    "rtsp://user1:Admin123@172.16.15.162:554/1/1",
    "rtsp://user1:Admin123@172.16.15.162:554/1/1",
    "rtsp://user1:Admin123@172.16.15.249:554/1/1",
    "rtsp://user1:Admin123@172.16.15.111:554/1/1",
    "rtsp://user1:Admin123@172.16.15.182:554/1/1",
    "rtsp://admin:@172.16.20.145:554/ch0_0.264",
    "rtsp://user1:Admin123@172.16.15.64:554/stream1",
    "rtsp://user1:Admin123@172.16.15.119:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.122:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.132:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.146:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.151:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.154:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.157:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.155:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.156:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.152:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.137:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.136:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.159:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.160:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.161:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.143:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.141:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.148:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.166:554/MediaInput/h264",
    "rtsp://user1:Admin123@172.16.15.147:554/MediaInput/h264",
]

def get_encryption_key():
    env_file = os.path.join(os.path.dirname(__file__), "..", "backend", ".env")
    if os.path.exists(env_file):
        with open(env_file, "r") as f:
            for line in f:
                if line.startswith("CAMERA_ENCRYPTION_KEY="):
                    return line.strip().split("=", 1)[1]
    return os.environ.get("CAMERA_ENCRYPTION_KEY", "dev-encryption-key-change-in-production-32chars")

def encrypt_password(password, key_str):
    if not password:
        return None
    key_bytes = hashlib.sha256(key_str.encode("utf-8")).digest()
    aesgcm = AESGCM(key_bytes)
    nonce = os.urandom(12)
    ciphertext = aesgcm.encrypt(nonce, password.encode("utf-8"), None)
    return base64.b64encode(nonce + ciphertext).decode("utf-8")

def parse_rtsp(url):
    m = re.match(r"rtsp://(?:([^:@]+)(?::([^@]*))?@)?([^:/]+)(?::(\d+))?(/.*)?", url)
    if not m:
        raise ValueError(f"Invalid RTSP URL: {url}")
    username = m.group(1) or None
    password = m.group(2) if m.group(2) is not None else None
    host = m.group(3)
    port = int(m.group(4)) if m.group(4) else 554
    path = m.group(5) or "/"
    clean_url = f"rtsp://{host}:{port}{path}"
    return username, password, host, port, path, clean_url

def seed_db(db_path):
    os.makedirs(os.path.dirname(os.path.abspath(db_path)), exist_ok=True)
    conn = sqlite3.connect(db_path)
    cur = conn.cursor()

    now = datetime.now(timezone.utc).isoformat()
    enc_key = get_encryption_key()

    # Define Groups
    groups = {
        "channel1": {
            "id": "group-channel1",
            "name": "Channel 1 (/1/1)",
            "desc": "Primary Channel 1 cameras (12 feeds)",
            "color": "#3b82f6",  # Blue
        },
        "mediainput": {
            "id": "group-mediainput",
            "name": "MediaInput (H.264)",
            "desc": "MediaInput H.264 camera feeds (20 feeds)",
            "color": "#10b981",  # Emerald
        },
        "single": {
            "id": "group-single",
            "name": "Single Streams",
            "desc": "Individual channel streams (2 feeds)",
            "color": "#f59e0b",  # Amber
        },
    }

    for g in groups.values():
        cur.execute(
            """
            INSERT INTO camera_groups (id, group_name, description, color, created_at, updated_at)
            VALUES (?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET group_name=excluded.group_name, color=excluded.color, updated_at=excluded.updated_at
            """,
            (g["id"], g["name"], g["desc"], g["color"], now, now),
        )

    # Process cameras
    seen_ips = {}
    inserted = 0

    for raw_url in RAW_CAMERAS:
        username, password, host, port, path, clean_url = parse_rtsp(raw_url)

        # Handle duplicates / multiple feeds per IP
        idx = seen_ips.get(host, 0) + 1
        seen_ips[host] = idx

        suffix = f" #{idx}" if idx > 1 else ""
        name = f"CAM-{host.split('.')[-1]}{suffix}"

        # Assign Group based on stream path and determine SD substream
        sub_stream_clean_url = clean_url
        if "/1/1" in path:
            group_id = groups["channel1"]["id"]
            sub_stream_clean_url = f"rtsp://{host}:{port}/1/2"
        elif "/MediaInput" in path:
            group_id = groups["mediainput"]["id"]
            sub_stream_clean_url = clean_url
        else:
            group_id = groups["single"]["id"]
            if "ch0_0.264" in path:
                sub_stream_clean_url = f"rtsp://{host}:{port}/ch0_1.264"
            elif "stream1" in path:
                sub_stream_clean_url = f"rtsp://{host}:{port}/stream2"

        cam_id = str(uuid.uuid4())
        pwd_enc = encrypt_password(password, enc_key) if password else None

        # Insert Camera
        cur.execute(
            """
            INSERT INTO cameras (
                id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
                group_id, transport_protocol, main_stream_url, sub_stream_url,
                location, description, enabled, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'tcp', ?, ?, ?, ?, 1, ?, ?)
            """,
            (
                cam_id,
                name,
                host,
                port,
                clean_url,
                username,
                pwd_enc,
                group_id,
                clean_url,
                sub_stream_clean_url,
                f"Subnet {host.rsplit('.', 1)[0]}",
                f"RTSP stream at {path}",
                now,
                now,
            ),
        )

        # Insert Camera Status
        status_id = str(uuid.uuid4())
        cur.execute(
            """
            INSERT INTO camera_status (
                id, camera_id, connection_status, stream_status, reconnect_count, updated_at
            ) VALUES (?, ?, 'disconnected', 'stopped', 0, ?)
            """,
            (status_id, cam_id, now),
        )

        # Insert Camera Settings
        settings_id = str(uuid.uuid4())
        cur.execute(
            """
            INSERT INTO camera_settings (
                id, camera_id, connection_timeout, reconnect_enabled, max_retries,
                retry_backoff_base, stream_profile, video_codec, created_at, updated_at
            ) VALUES (?, ?, 10, 1, 10, 2, 'main', 'h264', ?, ?)
            """,
            (settings_id, cam_id, now, now),
        )
        inserted += 1

    conn.commit()
    conn.close()
    print(f"Successfully seeded {inserted} cameras into {db_path}")

if __name__ == "__main__":
    import shutil
    base_dir = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    backend_db = os.path.join(base_dir, "backend", "data", "cameras.db")
    root_db = os.path.join(base_dir, "data", "cameras.db")

    if os.path.exists(backend_db):
        conn = sqlite3.connect(backend_db)
        cur = conn.cursor()
        cur.execute("DELETE FROM camera_settings")
        cur.execute("DELETE FROM camera_status")
        cur.execute("DELETE FROM cameras")
        conn.commit()
        conn.close()

    seed_db(backend_db)

    # Sync to root data/ directory as well
    os.makedirs(os.path.dirname(root_db), exist_ok=True)
    shutil.copy2(backend_db, root_db)
    print(f"Synced database to {root_db}")
