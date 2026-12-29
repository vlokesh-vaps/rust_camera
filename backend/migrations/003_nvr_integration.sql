-- Migration 003: Multi-Vendor NVR Integration

CREATE TABLE IF NOT EXISTS nvrs (
    id TEXT PRIMARY KEY NOT NULL,
    vendor TEXT NOT NULL,
    model TEXT,
    name TEXT NOT NULL,
    ip_address TEXT NOT NULL,
    rtsp_port INTEGER NOT NULL DEFAULT 554,
    username TEXT,
    password_encrypted TEXT,
    channel_count INTEGER NOT NULL DEFAULT 1,
    channel_start_index INTEGER NOT NULL DEFAULT 1,
    main_url_template TEXT,
    sub_url_template TEXT,
    transport_protocol TEXT NOT NULL DEFAULT 'tcp',
    connection_status TEXT NOT NULL DEFAULT 'disconnected',
    last_error TEXT,
    last_connected_at TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS nvr_channels (
    id TEXT PRIMARY KEY NOT NULL,
    nvr_id TEXT NOT NULL REFERENCES nvrs(id) ON DELETE CASCADE,
    camera_id TEXT NOT NULL REFERENCES cameras(id) ON DELETE CASCADE,
    channel_number INTEGER NOT NULL,
    camera_name TEXT NOT NULL,
    main_stream_url TEXT NOT NULL,
    sub_stream_url TEXT,
    codec TEXT DEFAULT 'H.264',
    resolution TEXT DEFAULT 'Auto',
    fps REAL DEFAULT 0.0,
    enabled INTEGER NOT NULL DEFAULT 1,
    connection_status TEXT NOT NULL DEFAULT 'disconnected',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(nvr_id, channel_number)
);

-- Extend cameras table with optional NVR metadata so unified Live View and
-- CameraConnectionManager seamlessly handle both standalone and NVR cameras.
ALTER TABLE cameras ADD COLUMN nvr_id TEXT REFERENCES nvrs(id) ON DELETE CASCADE;
ALTER TABLE cameras ADD COLUMN nvr_vendor TEXT;
ALTER TABLE cameras ADD COLUMN nvr_model TEXT;
ALTER TABLE cameras ADD COLUMN channel_number INTEGER;

-- Indexes
CREATE INDEX IF NOT EXISTS idx_nvrs_vendor ON nvrs(vendor);
CREATE INDEX IF NOT EXISTS idx_nvrs_ip ON nvrs(ip_address);
CREATE INDEX IF NOT EXISTS idx_nvr_channels_nvr_id ON nvr_channels(nvr_id);
CREATE INDEX IF NOT EXISTS idx_nvr_channels_camera_id ON nvr_channels(camera_id);
CREATE INDEX IF NOT EXISTS idx_cameras_nvr_id ON cameras(nvr_id);
