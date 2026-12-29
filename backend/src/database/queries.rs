use sqlx::SqlitePool;
use uuid::Uuid;
use anyhow::Result;
use chrono::Utc;

use super::models::*;

// =================== Camera Group Queries ===================

pub async fn create_group(pool: &SqlitePool, req: &CreateGroupRequest) -> Result<CameraGroup> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let color = req.color.clone().unwrap_or_else(|| "#f97316".to_string());

    sqlx::query(
        "INSERT INTO camera_groups (id, group_name, description, color, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&req.group_name)
    .bind(&req.description)
    .bind(&color)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;

    get_group(pool, &id).await?.ok_or_else(|| anyhow::anyhow!("Failed to retrieve created group"))
}

pub async fn get_group(pool: &SqlitePool, id: &str) -> Result<Option<CameraGroup>> {
    let group = sqlx::query_as::<_, CameraGroup>(
        "SELECT id, group_name, description, color, created_at, updated_at 
         FROM camera_groups WHERE id = ?"
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(group)
}

pub async fn list_groups(pool: &SqlitePool) -> Result<Vec<CameraGroup>> {
    let groups = sqlx::query_as::<_, CameraGroup>(
        "SELECT id, group_name, description, color, created_at, updated_at 
         FROM camera_groups ORDER BY group_name"
    )
    .fetch_all(pool)
    .await?;
    Ok(groups)
}

pub async fn update_group(pool: &SqlitePool, id: &str, req: &UpdateGroupRequest) -> Result<Option<CameraGroup>> {
    let now = Utc::now().to_rfc3339();
    
    let existing = get_group(pool, id).await?;
    if existing.is_none() {
        return Ok(None);
    }
    let existing = existing.unwrap();

    let group_name = req.group_name.clone().unwrap_or(existing.group_name);
    let description = req.description.clone().or(existing.description);
    let color = req.color.clone().or(existing.color);

    sqlx::query(
        "UPDATE camera_groups SET group_name = ?, description = ?, color = ?, updated_at = ?
         WHERE id = ?"
    )
    .bind(&group_name)
    .bind(&description)
    .bind(&color)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;

    get_group(pool, id).await
}

pub async fn delete_group(pool: &SqlitePool, id: &str) -> Result<bool> {
    let mut tx = pool.begin().await?;

    // Move cameras to no group before deleting
    sqlx::query("UPDATE cameras SET group_id = NULL WHERE group_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;

    let result = sqlx::query("DELETE FROM camera_groups WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(result.rows_affected() > 0)
}

pub async fn count_groups(pool: &SqlitePool) -> Result<i64> {
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM camera_groups")
        .fetch_one(pool)
        .await?;
    Ok(count.0)
}

// =================== Camera Queries ===================

pub async fn create_camera(
    pool: &SqlitePool, 
    req: &CreateCameraRequest, 
    password_encrypted: Option<String>
) -> Result<Camera> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let port = req.rtsp_port.unwrap_or(554);
    let transport = req.transport_protocol.clone().unwrap_or_else(|| "tcp".to_string());
    let enabled = if req.enabled.unwrap_or(true) { 1i64 } else { 0i64 };

    let mut tx = pool.begin().await?;

    sqlx::query(
        "INSERT INTO cameras (id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
         group_id, transport_protocol, main_stream_url, sub_stream_url, location, description, enabled,
         created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&req.name)
    .bind(&req.ip_address)
    .bind(port)
    .bind(&req.rtsp_url)
    .bind(&req.username)
    .bind(&password_encrypted)
    .bind(&req.group_id)
    .bind(&transport)
    .bind(&req.main_stream_url)
    .bind(&req.sub_stream_url)
    .bind(&req.location)
    .bind(&req.description)
    .bind(enabled)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    // Create initial status record
    let status_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO camera_status (id, camera_id, connection_status, stream_status, reconnect_count, updated_at)
         VALUES (?, ?, 'disconnected', 'stopped', 0, ?)"
    )
    .bind(&status_id)
    .bind(&id)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    // Create default settings
    let settings_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO camera_settings (id, camera_id, connection_timeout, reconnect_enabled, max_retries,
         retry_backoff_base, stream_profile, video_codec, created_at, updated_at)
         VALUES (?, ?, 10, 1, 10, 2, 'main', 'h264', ?, ?)"
    )
    .bind(&settings_id)
    .bind(&id)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    get_camera(pool, &id).await?.ok_or_else(|| anyhow::anyhow!("Failed to retrieve created camera"))
}

pub async fn get_camera(pool: &SqlitePool, id: &str) -> Result<Option<Camera>> {
    let camera = sqlx::query_as::<_, Camera>(
        "SELECT id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
         group_id, transport_protocol, main_stream_url, sub_stream_url, location, description, 
         enabled, nvr_id, nvr_vendor, nvr_model, channel_number, created_at, updated_at
         FROM cameras WHERE id = ?"
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(camera)
}

pub async fn list_cameras(pool: &SqlitePool) -> Result<Vec<Camera>> {
    let cameras = sqlx::query_as::<_, Camera>(
        "SELECT id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
         group_id, transport_protocol, main_stream_url, sub_stream_url, location, description,
         enabled, nvr_id, nvr_vendor, nvr_model, channel_number, created_at, updated_at
         FROM cameras ORDER BY name"
    )
    .fetch_all(pool)
    .await?;
    Ok(cameras)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CameraJoinedRow {
    pub id: String,
    pub name: String,
    pub ip_address: String,
    pub rtsp_port: i64,
    pub rtsp_url: String,
    pub username: Option<String>,
    pub password_encrypted: Option<String>,
    pub group_id: Option<String>,
    pub group_name: Option<String>,
    pub transport_protocol: String,
    pub main_stream_url: Option<String>,
    pub sub_stream_url: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: i64,
    pub nvr_id: Option<String>,
    pub nvr_vendor: Option<String>,
    pub nvr_model: Option<String>,
    pub channel_number: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub connection_status: Option<String>,
    pub stream_status: Option<String>,
    pub last_connected_at: Option<String>,
    pub last_error: Option<String>,
    pub reconnect_count: Option<i64>,
    pub status_updated_at: Option<String>,
}

/// Fetch all cameras with group names and status in a single LEFT JOIN query (eliminates N+1)
pub async fn list_cameras_with_details(pool: &SqlitePool) -> Result<Vec<CameraJoinedRow>> {
    let rows = sqlx::query_as::<_, CameraJoinedRow>(
        "SELECT c.id, c.name, c.ip_address, c.rtsp_port, c.rtsp_url, c.username, c.password_encrypted,
                c.group_id, g.group_name, c.transport_protocol, c.main_stream_url, c.sub_stream_url,
                c.location, c.description, c.enabled, c.nvr_id, c.nvr_vendor, c.nvr_model, c.channel_number,
                c.created_at, c.updated_at,
                s.connection_status, s.stream_status, s.last_connected_at, s.last_error,
                s.reconnect_count, s.updated_at AS status_updated_at
         FROM cameras c
         LEFT JOIN camera_groups g ON c.group_id = g.id
         LEFT JOIN camera_status s ON c.id = s.camera_id
         ORDER BY c.name"
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn list_cameras_by_group(pool: &SqlitePool, group_id: &str) -> Result<Vec<Camera>> {
    let cameras = sqlx::query_as::<_, Camera>(
        "SELECT id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
         group_id, transport_protocol, main_stream_url, sub_stream_url, location, description,
         enabled, nvr_id, nvr_vendor, nvr_model, channel_number, created_at, updated_at
         FROM cameras WHERE group_id = ? ORDER BY name"
    )
    .bind(group_id)
    .fetch_all(pool)
    .await?;
    Ok(cameras)
}

pub async fn update_camera(
    pool: &SqlitePool, 
    id: &str, 
    req: &UpdateCameraRequest,
    password_encrypted: Option<Option<String>>,
) -> Result<Option<Camera>> {
    let existing = get_camera(pool, id).await?;
    if existing.is_none() {
        return Ok(None);
    }
    let existing = existing.unwrap();
    let now = Utc::now().to_rfc3339();

    let name = req.name.clone().unwrap_or(existing.name);
    let ip_address = req.ip_address.clone().unwrap_or(existing.ip_address);
    let rtsp_port = req.rtsp_port.unwrap_or(existing.rtsp_port);
    let rtsp_url = req.rtsp_url.clone().unwrap_or(existing.rtsp_url);
    let username = req.username.clone().or(existing.username);
    let pwd_enc = match password_encrypted {
        Some(new_pwd) => new_pwd,
        None => existing.password_encrypted,
    };
    let group_id = match &req.group_id {
        Some(gid) => Some(gid.clone()),
        None => existing.group_id,
    };
    let transport = req.transport_protocol.clone().unwrap_or(existing.transport_protocol);
    let main_stream_url = req.main_stream_url.clone().or(existing.main_stream_url);
    let sub_stream_url = req.sub_stream_url.clone().or(existing.sub_stream_url);
    let location = req.location.clone().or(existing.location);
    let description = req.description.clone().or(existing.description);
    let enabled = req.enabled.map(|e| if e { 1i64 } else { 0i64 }).unwrap_or(existing.enabled);

    sqlx::query(
        "UPDATE cameras SET name=?, ip_address=?, rtsp_port=?, rtsp_url=?, username=?,
         password_encrypted=?, group_id=?, transport_protocol=?, main_stream_url=?,
         sub_stream_url=?, location=?, description=?, enabled=?, updated_at=?
         WHERE id=?"
    )
    .bind(&name)
    .bind(&ip_address)
    .bind(rtsp_port)
    .bind(&rtsp_url)
    .bind(&username)
    .bind(&pwd_enc)
    .bind(&group_id)
    .bind(&transport)
    .bind(&main_stream_url)
    .bind(&sub_stream_url)
    .bind(&location)
    .bind(&description)
    .bind(enabled)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;

    get_camera(pool, id).await
}

pub async fn delete_camera(pool: &SqlitePool, id: &str) -> Result<bool> {
    let result = sqlx::query("DELETE FROM cameras WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn count_cameras(pool: &SqlitePool) -> Result<i64> {
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM cameras")
        .fetch_one(pool)
        .await?;
    Ok(count.0)
}

// =================== Camera Status Queries ===================

pub async fn get_camera_status(pool: &SqlitePool, camera_id: &str) -> Result<Option<CameraStatusRow>> {
    let status = sqlx::query_as::<_, CameraStatusRow>(
        "SELECT id, camera_id, connection_status, stream_status, last_connected_at, 
         last_error, reconnect_count, updated_at
         FROM camera_status WHERE camera_id = ?"
    )
    .bind(camera_id)
    .fetch_optional(pool)
    .await?;
    Ok(status)
}

#[derive(Debug, Clone)]
pub struct CameraStatusWrite {
    pub camera_id: String,
    pub connection_status: String,
    pub stream_status: String,
    pub last_error: Option<String>,
    pub reconnect_count: i64,
}

/// Flushes coalesced camera status updates inside a single SQLite transaction.
/// Eliminates single-writer lock contention when up to 300 camera workers update concurrently.
pub async fn flush_camera_status_batch(pool: &SqlitePool, batch: &[CameraStatusWrite]) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }

    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;

    for item in batch {
        let last_connected = if item.connection_status == "connected" {
            Some(now.clone())
        } else {
            None
        };

        sqlx::query(
            "UPDATE camera_status
             SET connection_status = ?, stream_status = ?, last_error = ?,
                 reconnect_count = ?,
                 last_connected_at = COALESCE(?, last_connected_at), updated_at = ?
             WHERE camera_id = ?"
        )
        .bind(&item.connection_status)
        .bind(&item.stream_status)
        .bind(&item.last_error)
        .bind(item.reconnect_count)
        .bind(last_connected)
        .bind(&now)
        .bind(&item.camera_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}

pub async fn update_camera_status(
    pool: &SqlitePool,
    camera_id: &str,
    connection_status: &str,
    stream_status: &str,
    last_error: Option<&str>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let last_connected = if connection_status == "connected" { Some(now.clone()) } else { None };

    sqlx::query(
        "UPDATE camera_status 
         SET connection_status = ?, stream_status = ?, last_error = ?,
             last_connected_at = COALESCE(?, last_connected_at), updated_at = ?
         WHERE camera_id = ?"
    )
    .bind(connection_status)
    .bind(stream_status)
    .bind(last_error)
    .bind(last_connected)
    .bind(&now)
    .bind(camera_id)
    .execute(pool)
    .await?;

    Ok(())
}

pub async fn increment_reconnect_count(pool: &SqlitePool, camera_id: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE camera_status SET reconnect_count = reconnect_count + 1, updated_at = ?
         WHERE camera_id = ?"
    )
    .bind(&now)
    .bind(camera_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn reset_reconnect_count(pool: &SqlitePool, camera_id: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE camera_status SET reconnect_count = 0, updated_at = ? WHERE camera_id = ?"
    )
    .bind(&now)
    .bind(camera_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_dashboard_stats(pool: &SqlitePool) -> Result<DashboardStats> {
    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM cameras")
        .fetch_one(pool).await?;
    
    let online: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM camera_status WHERE connection_status = 'connected'"
    ).fetch_one(pool).await?;
    
    let connecting: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM camera_status WHERE connection_status IN ('connecting', 'reconnecting')"
    ).fetch_one(pool).await?;
    
    let error: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM camera_status WHERE connection_status = 'failed'"
    ).fetch_one(pool).await?;
    
    let disabled: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM cameras WHERE enabled = 0"
    ).fetch_one(pool).await?;
    
    let active_streams: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM camera_status WHERE stream_status = 'streaming'"
    ).fetch_one(pool).await?;
    
    let total_groups: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM camera_groups")
        .fetch_one(pool).await?;

    let offline = total.0 - online.0 - connecting.0 - error.0 - disabled.0;

    Ok(DashboardStats {
        total_cameras: total.0,
        online_cameras: online.0,
        offline_cameras: offline.max(0),
        connecting_cameras: connecting.0,
        error_cameras: error.0,
        disabled_cameras: disabled.0,
        active_streams: active_streams.0,
        total_groups: total_groups.0,
    })
}

pub async fn get_camera_settings(pool: &SqlitePool, camera_id: &str) -> Result<Option<CameraSettings>> {
    let settings = sqlx::query_as::<_, CameraSettings>(
        "SELECT id, camera_id, connection_timeout, reconnect_enabled, max_retries,
         retry_backoff_base, stream_profile, video_codec, created_at, updated_at
         FROM camera_settings WHERE camera_id = ?"
    )
    .bind(camera_id)
    .fetch_optional(pool)
    .await?;
    Ok(settings)
}

pub async fn get_grid_layouts(pool: &SqlitePool) -> Result<Vec<GridLayout>> {
    let layouts = sqlx::query_as::<_, GridLayout>(
        "SELECT id, name, grid_size, camera_positions, is_default, created_at, updated_at
         FROM grid_layouts ORDER BY is_default DESC, name"
    )
    .fetch_all(pool)
    .await?;
    Ok(layouts)
}

pub async fn save_grid_layout(pool: &SqlitePool, layout_id: &str, camera_positions: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE grid_layouts SET camera_positions = ?, updated_at = ? WHERE id = ?"
    )
    .bind(camera_positions)
    .bind(&now)
    .bind(layout_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_default_grid_layout(pool: &SqlitePool) -> Result<Option<GridLayout>> {
    let layout = sqlx::query_as::<_, GridLayout>(
        "SELECT id, name, grid_size, camera_positions, is_default, created_at, updated_at
         FROM grid_layouts ORDER BY is_default DESC, updated_at DESC LIMIT 1"
    )
    .fetch_optional(pool)
    .await?;
    Ok(layout)
}

pub async fn save_default_grid_layout(pool: &SqlitePool, grid_size: i64, camera_positions: &str) -> Result<GridLayout> {
    let now = Utc::now().to_rfc3339();
    let existing = get_default_grid_layout(pool).await?;
    if let Some(layout) = existing {
        sqlx::query(
            "UPDATE grid_layouts SET grid_size = ?, camera_positions = ?, updated_at = ? WHERE id = ?"
        )
        .bind(grid_size)
        .bind(camera_positions)
        .bind(&now)
        .bind(&layout.id)
        .execute(pool)
        .await?;
        get_default_grid_layout(pool)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Failed to fetch updated default grid layout"))
    } else {
        let id = "default-layout-id".to_string();
        sqlx::query(
            "INSERT INTO grid_layouts (id, name, grid_size, camera_positions, is_default, created_at, updated_at)
             VALUES (?, 'Default Wall', ?, ?, 1, ?, ?)"
        )
        .bind(&id)
        .bind(grid_size)
        .bind(camera_positions)
        .bind(&now)
        .bind(&now)
        .execute(pool)
        .await?;
        get_default_grid_layout(pool)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Failed to fetch created default grid layout"))
    }
}

pub async fn move_camera_to_group(pool: &SqlitePool, camera_id: &str, group_id: Option<&str>) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query("UPDATE cameras SET group_id = ?, updated_at = ? WHERE id = ?")
        .bind(group_id)
        .bind(&now)
        .bind(camera_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn bulk_create_cameras(
    pool: &SqlitePool,
    items: &[BulkCameraInput],
    overwrite_existing: bool,
    encryption: &crate::security::EncryptionService,
) -> Result<BulkImportResult> {
    let total = items.len();
    let mut imported = 0;
    let mut updated = 0;
    let mut skipped = 0;
    let mut errors = Vec::new();
    let mut imported_camera_ids = Vec::new();

    let mut tx = pool.begin().await?;

    for (idx, item) in items.iter().enumerate() {
        let row_num = idx + 1;
        let name = item.name.trim();
        let ip = item.ip_address.trim();
        let rtsp = item.rtsp_url.trim();

        if name.is_empty() {
            errors.push(BulkRowError {
                row: row_num,
                name: name.to_string(),
                error: "Camera name cannot be empty".to_string(),
            });
            continue;
        }

        if ip.is_empty() {
            errors.push(BulkRowError {
                row: row_num,
                name: name.to_string(),
                error: "IP address cannot be empty".to_string(),
            });
            continue;
        }

        if rtsp.is_empty() || crate::security::validate_stream_url_format(rtsp).is_err() {
            errors.push(BulkRowError {
                row: row_num,
                name: name.to_string(),
                error: "Invalid stream URL format (expected rtsp://, rtsps://, http://, or https://)".to_string(),
            });
            continue;
        }

        if let Some(ref main_u) = item.main_stream_url {
            if !main_u.trim().is_empty() && crate::security::validate_stream_url_format(main_u).is_err() {
                errors.push(BulkRowError {
                    row: row_num,
                    name: name.to_string(),
                    error: "Invalid main_stream_url format".to_string(),
                });
                continue;
            }
        }
        if let Some(ref sub_u) = item.sub_stream_url {
            if !sub_u.trim().is_empty() && crate::security::validate_stream_url_format(sub_u).is_err() {
                errors.push(BulkRowError {
                    row: row_num,
                    name: name.to_string(),
                    error: "Invalid sub_stream_url format".to_string(),
                });
                continue;
            }
        }
        if let Some(p) = item.rtsp_port {
            if !(1..=65535).contains(&p) {
                errors.push(BulkRowError {
                    row: row_num,
                    name: name.to_string(),
                    error: "Port must be between 1 and 65535".to_string(),
                });
                continue;
            }
        }

        // Resolve group_id if group_name is provided
        let mut group_id: Option<String> = None;
        if let Some(ref gname) = item.group_name {
            let clean_gname = gname.trim();
            if !clean_gname.is_empty() {
                let existing_group: Option<(String,)> = sqlx::query_as(
                    "SELECT id FROM camera_groups WHERE LOWER(group_name) = LOWER(?)"
                )
                .bind(clean_gname)
                .fetch_optional(&mut *tx)
                .await?;

                if let Some(eg) = existing_group {
                    group_id = Some(eg.0);
                } else {
                    let new_gid = Uuid::new_v4().to_string();
                    let now = Utc::now().to_rfc3339();
                    sqlx::query(
                        "INSERT INTO camera_groups (id, group_name, description, color, created_at, updated_at)
                         VALUES (?, ?, 'Auto-created from camera import', '#3b82f6', ?, ?)"
                    )
                    .bind(&new_gid)
                    .bind(clean_gname)
                    .bind(&now)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    group_id = Some(new_gid);
                }
            }
        }

        let password_encrypted = if let Some(ref pwd) = item.password {
            if !pwd.is_empty() {
                match encryption.encrypt(pwd) {
                    Ok(enc) => Some(enc),
                    Err(e) => {
                        errors.push(BulkRowError {
                            row: row_num,
                            name: name.to_string(),
                            error: format!("Password encryption failed: {}", e),
                        });
                        continue;
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        let port = item.rtsp_port.unwrap_or(554);
        let transport = item.transport_protocol.as_deref().unwrap_or("tcp");
        let enabled = if item.enabled.unwrap_or(true) { 1i64 } else { 0i64 };
        let now = Utc::now().to_rfc3339();

        let existing_cam: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM cameras WHERE name = ? OR (ip_address = ? AND rtsp_port = ?)"
        )
        .bind(name)
        .bind(ip)
        .bind(port)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(existing) = existing_cam {
            if overwrite_existing {
                let cam_id = existing.0;
                sqlx::query(
                    "UPDATE cameras SET name = ?, ip_address = ?, rtsp_port = ?, rtsp_url = ?,
                     username = ?, password_encrypted = COALESCE(?, password_encrypted),
                     group_id = COALESCE(?, group_id), transport_protocol = ?,
                     main_stream_url = ?, sub_stream_url = ?, location = ?, description = ?,
                     enabled = ?, updated_at = ?
                     WHERE id = ?"
                )
                .bind(name)
                .bind(ip)
                .bind(port)
                .bind(rtsp)
                .bind(&item.username)
                .bind(&password_encrypted)
                .bind(&group_id)
                .bind(transport)
                .bind(&item.main_stream_url)
                .bind(&item.sub_stream_url)
                .bind(&item.location)
                .bind(&item.description)
                .bind(enabled)
                .bind(&now)
                .bind(&cam_id)
                .execute(&mut *tx)
                .await?;

                updated += 1;
                imported_camera_ids.push(cam_id);
            } else {
                skipped += 1;
            }
        } else {
            let new_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO cameras (id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
                 group_id, transport_protocol, main_stream_url, sub_stream_url, location, description, enabled,
                 created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
            )
            .bind(&new_id)
            .bind(name)
            .bind(ip)
            .bind(port)
            .bind(rtsp)
            .bind(&item.username)
            .bind(&password_encrypted)
            .bind(&group_id)
            .bind(transport)
            .bind(&item.main_stream_url)
            .bind(&item.sub_stream_url)
            .bind(&item.location)
            .bind(&item.description)
            .bind(enabled)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            let status_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO camera_status (id, camera_id, connection_status, stream_status, reconnect_count, updated_at)
                 VALUES (?, ?, 'disconnected', 'stopped', 0, ?)"
            )
            .bind(&status_id)
            .bind(&new_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            let settings_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO camera_settings (id, camera_id, connection_timeout, reconnect_enabled, max_retries,
                 retry_backoff_base, stream_profile, video_codec, created_at, updated_at)
                 VALUES (?, ?, 10, 1, 10, 2, 'main', 'h264', ?, ?)"
            )
            .bind(&settings_id)
            .bind(&new_id)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            imported += 1;
            imported_camera_ids.push(new_id);
        }
    }

    tx.commit().await?;

    Ok(BulkImportResult {
        total,
        imported,
        updated,
        skipped,
        errors,
        imported_camera_ids,
    })
}
