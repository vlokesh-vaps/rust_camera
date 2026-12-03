-- Migration 002: Ensure camera_groups, tables, indexes, and initial records exist

CREATE TABLE IF NOT EXISTS camera_groups (
    id TEXT PRIMARY KEY NOT NULL,
    group_name TEXT NOT NULL UNIQUE,
    description TEXT,
    color TEXT DEFAULT '#f97316',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS cameras (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    ip_address TEXT NOT NULL,
    rtsp_port INTEGER NOT NULL DEFAULT 554,
    rtsp_url TEXT NOT NULL,
    username TEXT,
    password_encrypted TEXT,
    group_id TEXT REFERENCES camera_groups(id) ON DELETE SET NULL,
    transport_protocol TEXT NOT NULL DEFAULT 'tcp',
    main_stream_url TEXT,
    sub_stream_url TEXT,
    location TEXT,
    description TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS camera_status (
    id TEXT PRIMARY KEY NOT NULL,
    camera_id TEXT NOT NULL UNIQUE REFERENCES cameras(id) ON DELETE CASCADE,
    connection_status TEXT NOT NULL DEFAULT 'disconnected',
    stream_status TEXT NOT NULL DEFAULT 'stopped',
    last_connected_at TEXT,
    last_error TEXT,
    reconnect_count INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS camera_settings (
    id TEXT PRIMARY KEY NOT NULL,
    camera_id TEXT NOT NULL UNIQUE REFERENCES cameras(id) ON DELETE CASCADE,
    connection_timeout INTEGER NOT NULL DEFAULT 10,
    reconnect_enabled INTEGER NOT NULL DEFAULT 1,
    max_retries INTEGER NOT NULL DEFAULT 10,
    retry_backoff_base INTEGER NOT NULL DEFAULT 2,
    stream_profile TEXT NOT NULL DEFAULT 'main',
    video_codec TEXT NOT NULL DEFAULT 'h264',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS grid_layouts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    grid_size INTEGER NOT NULL DEFAULT 4,
    camera_positions TEXT NOT NULL DEFAULT '[]',
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Indexes
CREATE INDEX IF NOT EXISTS idx_cameras_group_id ON cameras(group_id);
CREATE INDEX IF NOT EXISTS idx_cameras_enabled ON cameras(enabled);
CREATE INDEX IF NOT EXISTS idx_camera_status_camera_id ON camera_status(camera_id);
CREATE INDEX IF NOT EXISTS idx_camera_status_connection ON camera_status(connection_status);
CREATE INDEX IF NOT EXISTS idx_camera_settings_camera_id ON camera_settings(camera_id);

-- Ensure Default Group
INSERT OR IGNORE INTO camera_groups (id, group_name, description, color)
VALUES ('default-group-id', 'Default', 'Default camera group', '#f97316');

-- Ensure Default Grid Layout
INSERT OR IGNORE INTO grid_layouts (id, name, grid_size, camera_positions, is_default)
VALUES ('default-layout-id', 'Default 4x4', 4, '[]', 1);
