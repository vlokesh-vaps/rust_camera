use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use anyhow::{anyhow, Result};
use chrono::Utc;
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tracing::{info, warn};
use uuid::Uuid;

use crate::camera::{test_rtsp_connection, CameraConnectionManager};
use crate::database::models::{TestConnectionRequest, TestConnectionResult, WsMessage};
use crate::nvr::adapters::get_adapter;
use crate::nvr::models::*;
use crate::security::{normalize_stream_key, sanitize_rtsp_url, validate_rtsp_url, EncryptionService};

pub struct NvrManager {
    pool: SqlitePool,
    encryption: Arc<EncryptionService>,
    camera_manager: Arc<CameraConnectionManager>,
    ws_tx: broadcast::Sender<WsMessage>,
}

impl NvrManager {
    pub fn new(
        pool: SqlitePool,
        encryption: Arc<EncryptionService>,
        camera_manager: Arc<CameraConnectionManager>,
        ws_tx: broadcast::Sender<WsMessage>,
    ) -> Self {
        Self {
            pool,
            encryption,
            camera_manager,
            ws_tx,
        }
    }

    pub async fn list_nvrs(&self) -> Result<Vec<NvrResponse>> {
        let records = sqlx::query_as::<_, NvrRecord>(
            "SELECT id, vendor, model, name, ip_address, rtsp_port, username, password_encrypted,
                    channel_count, channel_start_index, main_url_template, sub_url_template,
                    transport_protocol, connection_status, last_error, last_connected_at,
                    created_at, updated_at
             FROM nvrs ORDER BY name"
        )
        .fetch_all(&self.pool)
        .await?;

        let mut results = Vec::with_capacity(records.len());
        for rec in records {
            let count: (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM nvr_channels WHERE nvr_id = ? AND enabled = 1"
            )
            .bind(&rec.id)
            .fetch_one(&self.pool)
            .await
            .unwrap_or((0,));
            results.push(NvrResponse::from_record(rec, count.0));
        }
        Ok(results)
    }

    pub async fn get_nvr(&self, id: &str) -> Result<Option<NvrResponse>> {
        let rec = self.get_nvr_record(id).await?;
        match rec {
            Some(r) => {
                let count: (i64,) = sqlx::query_as(
                    "SELECT COUNT(*) FROM nvr_channels WHERE nvr_id = ? AND enabled = 1"
                )
                .bind(&r.id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or((0,));
                Ok(Some(NvrResponse::from_record(r, count.0)))
            }
            None => Ok(None),
        }
    }

    async fn get_nvr_record(&self, id: &str) -> Result<Option<NvrRecord>> {
        let rec = sqlx::query_as::<_, NvrRecord>(
            "SELECT id, vendor, model, name, ip_address, rtsp_port, username, password_encrypted,
                    channel_count, channel_start_index, main_url_template, sub_url_template,
                    transport_protocol, connection_status, last_error, last_connected_at,
                    created_at, updated_at
             FROM nvrs WHERE id = ?"
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(rec)
    }

    pub async fn create_nvr(&self, req: &CreateNvrRequest) -> Result<NvrResponse> {
        let vendor = NvrVendor::from_str(&req.vendor)?;
        let adapter = get_adapter(&vendor);
        let profile = adapter.profile_for_model(req.model.as_deref());

        let config = NvrConfig {
            vendor: vendor.clone(),
            model: req.model.clone().or_else(|| Some(profile.model.clone())),
            name: req.name.trim().to_string(),
            ip_address: req.ip_address.trim().to_string(),
            rtsp_port: req.rtsp_port.unwrap_or(profile.default_port),
            username: req.username.clone().filter(|s| !s.trim().is_empty()),
            channel_count: req.channel_count.unwrap_or(4),
            channel_start_index: req.channel_start_index.unwrap_or(profile.channel_start_index),
            main_url_template: req.main_url_template.clone().filter(|s| !s.trim().is_empty()),
            sub_url_template: req.sub_url_template.clone().filter(|s| !s.trim().is_empty()),
            transport_protocol: req
                .transport_protocol
                .clone()
                .unwrap_or_else(|| "tcp".to_string())
                .to_ascii_lowercase(),
        };

        adapter.validate_nvr_config(&config)?;

        let password_encrypted = match req.password.as_deref() {
            Some(p) if !p.is_empty() => Some(self.encryption.encrypt(p)?),
            _ => None,
        };

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            "INSERT INTO nvrs (
                id, vendor, model, name, ip_address, rtsp_port, username, password_encrypted,
                channel_count, channel_start_index, main_url_template, sub_url_template,
                transport_protocol, connection_status, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'disconnected', ?, ?)"
        )
        .bind(&id)
        .bind(vendor.as_str())
        .bind(&config.model)
        .bind(&config.name)
        .bind(&config.ip_address)
        .bind(config.rtsp_port)
        .bind(&config.username)
        .bind(&password_encrypted)
        .bind(config.channel_count)
        .bind(config.channel_start_index)
        .bind(&config.main_url_template)
        .bind(&config.sub_url_template)
        .bind(&config.transport_protocol)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        if req.auto_create_channels.unwrap_or(true) {
            if let Err(e) = self.discover_channels(&id, None).await {
                warn!("Auto channel generation for NVR '{}' failed: {}", id, e);
            }
        }

        let _ = self.ws_tx.send(WsMessage::NvrAdded { nvr_id: id.clone() });
        self.get_nvr(&id)
            .await?
            .ok_or_else(|| anyhow!("Failed to retrieve created NVR"))
    }

    pub async fn update_nvr(&self, id: &str, req: &UpdateNvrRequest) -> Result<Option<NvrResponse>> {
        let Some(existing) = self.get_nvr_record(id).await? else {
            return Ok(None);
        };

        let vendor_str = req.vendor.as_deref().unwrap_or(&existing.vendor);
        let vendor = NvrVendor::from_str(vendor_str)?;
        let adapter = get_adapter(&vendor);
        let _profile = adapter.profile_for_model(req.model.as_deref().or(existing.model.as_deref()));

        let config = NvrConfig {
            vendor: vendor.clone(),
            model: req.model.clone().or(existing.model.clone()),
            name: req.name.clone().unwrap_or(existing.name.clone()),
            ip_address: req.ip_address.clone().unwrap_or(existing.ip_address.clone()),
            rtsp_port: req.rtsp_port.unwrap_or(existing.rtsp_port),
            username: req.username.clone().or(existing.username.clone()),
            channel_count: req.channel_count.unwrap_or(existing.channel_count),
            channel_start_index: req.channel_start_index.unwrap_or(existing.channel_start_index),
            main_url_template: req.main_url_template.clone().or(existing.main_url_template.clone()),
            sub_url_template: req.sub_url_template.clone().or(existing.sub_url_template.clone()),
            transport_protocol: req
                .transport_protocol
                .clone()
                .unwrap_or(existing.transport_protocol.clone())
                .to_ascii_lowercase(),
        };

        adapter.validate_nvr_config(&config)?;

        let password_encrypted = match req.password.as_deref() {
            Some(p) if !p.is_empty() => Some(self.encryption.encrypt(p)?),
            _ => existing.password_encrypted.clone(),
        };

        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE nvrs SET
                vendor = ?, model = ?, name = ?, ip_address = ?, rtsp_port = ?,
                username = ?, password_encrypted = ?, channel_count = ?, channel_start_index = ?,
                main_url_template = ?, sub_url_template = ?, transport_protocol = ?, updated_at = ?
             WHERE id = ?"
        )
        .bind(vendor.as_str())
        .bind(&config.model)
        .bind(&config.name)
        .bind(&config.ip_address)
        .bind(config.rtsp_port)
        .bind(&config.username)
        .bind(&password_encrypted)
        .bind(config.channel_count)
        .bind(config.channel_start_index)
        .bind(&config.main_url_template)
        .bind(&config.sub_url_template)
        .bind(&config.transport_protocol)
        .bind(&now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

        // Propagate updated credentials/host metadata to linked cameras
        sqlx::query(
            "UPDATE cameras SET
                ip_address = ?, rtsp_port = ?, username = ?, password_encrypted = ?,
                transport_protocol = ?, nvr_vendor = ?, nvr_model = ?, updated_at = ?
             WHERE nvr_id = ?"
        )
        .bind(&config.ip_address)
        .bind(config.rtsp_port)
        .bind(&config.username)
        .bind(&password_encrypted)
        .bind(&config.transport_protocol)
        .bind(vendor.as_str())
        .bind(&config.model)
        .bind(&now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

        let linked_camera_ids: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM cameras WHERE nvr_id = ? AND enabled = 1"
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;

        for (cam_id,) in linked_camera_ids {
            let _ = self.camera_manager.reload_camera_config(&cam_id).await;
        }

        self.get_nvr(id).await
    }

    pub async fn delete_nvr(&self, id: &str) -> Result<bool> {
        let camera_ids: Vec<(String,)> = sqlx::query_as(
            "SELECT camera_id FROM nvr_channels WHERE nvr_id = ?"
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;

        for (cam_id,) in camera_ids {
            let _ = self.camera_manager.remove_camera(&cam_id).await;
            let _ = sqlx::query("DELETE FROM cameras WHERE id = ?")
                .bind(&cam_id)
                .execute(&self.pool)
                .await;
            let _ = self.ws_tx.send(WsMessage::CameraRemoved { camera_id: cam_id });
        }

        let res = sqlx::query("DELETE FROM nvrs WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;

        if res.rows_affected() > 0 {
            let _ = self.ws_tx.send(WsMessage::NvrRemoved { nvr_id: id.to_string() });
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn import_nvrs(&self, req: &ImportNvrRequest) -> Result<Vec<NvrResponse>> {
        let mut created = Vec::with_capacity(req.nvrs.len());
        for item in &req.nvrs {
            let nvr = self.create_nvr(item).await?;
            created.push(nvr);
        }
        Ok(created)
    }

    pub async fn test_nvr_config(&self, req: &TestNvrConfigRequest) -> Result<NvrTestResult> {
        let vendor = NvrVendor::from_str(&req.vendor)?;
        let adapter = get_adapter(&vendor);
        let profile = adapter.profile_for_model(req.model.as_deref());

        let start_idx = req.channel_start_index.unwrap_or(profile.channel_start_index);
        let ch = req.channel_number.unwrap_or(start_idx);

        let config = NvrConfig {
            vendor,
            model: req.model.clone().or_else(|| Some(profile.model.clone())),
            name: "NVR Connectivity Test".to_string(),
            ip_address: req.ip_address.trim().to_string(),
            rtsp_port: req.rtsp_port.unwrap_or(profile.default_port),
            username: req.username.clone().filter(|s| !s.trim().is_empty()),
            channel_count: 1,
            channel_start_index: start_idx,
            main_url_template: req.main_url_template.clone().filter(|s| !s.trim().is_empty()),
            sub_url_template: req.sub_url_template.clone().filter(|s| !s.trim().is_empty()),
            transport_protocol: req
                .transport_protocol
                .clone()
                .unwrap_or_else(|| "tcp".to_string())
                .to_ascii_lowercase(),
        };

        adapter.validate_nvr_config(&config)?;
        let (main_url, _) = adapter.build_rtsp_urls(&config, ch, &profile)?;

        let test_req = TestConnectionRequest {
            rtsp_url: main_url.clone(),
            username: config.username.clone(),
            password: req.password.clone().filter(|s| !s.is_empty()),
            transport: Some(config.transport_protocol),
            timeout: Some(6),
        };

        let result = test_rtsp_connection(&test_req, &self.encryption).await;
        Ok(NvrTestResult {
            success: result.success,
            tcp_reachable: result.success || result.latency_ms.is_some(),
            rtsp_authenticated: result
                .stream_info
                .as_ref()
                .map(|s| s.authenticated)
                .unwrap_or(false),
            latency_ms: result.latency_ms,
            tested_url: sanitize_rtsp_url(&main_url),
            error: result.error,
        })
    }

    pub async fn test_nvr(&self, id: &str) -> Result<NvrTestResult> {
        let rec = self
            .get_nvr_record(id)
            .await?
            .ok_or_else(|| anyhow!("NVR not found"))?;

        let password = match rec.password_encrypted.as_deref() {
            Some(enc) => self.encryption.decrypt(enc).ok(),
            None => None,
        };

        let req = TestNvrConfigRequest {
            vendor: rec.vendor.clone(),
            model: rec.model.clone(),
            ip_address: rec.ip_address.clone(),
            rtsp_port: Some(rec.rtsp_port),
            username: rec.username.clone(),
            password,
            channel_number: Some(rec.channel_start_index),
            channel_start_index: Some(rec.channel_start_index),
            main_url_template: rec.main_url_template.clone(),
            sub_url_template: rec.sub_url_template.clone(),
            transport_protocol: Some(rec.transport_protocol.clone()),
        };

        let res = self.test_nvr_config(&req).await?;
        let now = Utc::now().to_rfc3339();
        let status = if res.success { "connected" } else { "failed" };

        sqlx::query(
            "UPDATE nvrs SET connection_status = ?, last_error = ?, last_connected_at = CASE WHEN ? THEN ? ELSE last_connected_at END, updated_at = ? WHERE id = ?"
        )
        .bind(status)
        .bind(&res.error)
        .bind(res.success)
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(&self.pool)
        .await?;

        let _ = self.ws_tx.send(WsMessage::NvrStatusUpdate {
            nvr_id: id.to_string(),
            status: status.to_string(),
            error: res.error.clone(),
        });

        Ok(res)
    }

    pub async fn discover_channels(
        &self,
        nvr_id: &str,
        req: Option<&DiscoverChannelsRequest>,
    ) -> Result<Vec<NvrChannelResponse>> {
        let rec = self
            .get_nvr_record(nvr_id)
            .await?
            .ok_or_else(|| anyhow!("NVR not found"))?;

        let vendor = NvrVendor::from_str(&rec.vendor)?;
        let adapter = get_adapter(&vendor);

        let channel_count = req.and_then(|r| r.channel_count).unwrap_or(rec.channel_count);
        let start_idx = req
            .and_then(|r| r.channel_start_index)
            .unwrap_or(rec.channel_start_index);
        let group_id = req.and_then(|r| r.group_id.clone());

        let config = NvrConfig {
            vendor: vendor.clone(),
            model: rec.model.clone(),
            name: rec.name.clone(),
            ip_address: rec.ip_address.clone(),
            rtsp_port: rec.rtsp_port,
            username: rec.username.clone(),
            channel_count,
            channel_start_index: start_idx,
            main_url_template: rec.main_url_template.clone(),
            sub_url_template: rec.sub_url_template.clone(),
            transport_protocol: rec.transport_protocol.clone(),
        };

        let mapped = adapter.map_channels(&config)?;
        let now = Utc::now().to_rfc3339();

        for ch in mapped {
            let existing: Option<(String, String)> = sqlx::query_as(
                "SELECT id, camera_id FROM nvr_channels WHERE nvr_id = ? AND channel_number = ?"
            )
            .bind(nvr_id)
            .bind(ch.channel_number)
            .fetch_optional(&self.pool)
            .await?;

            if let Some((_ch_id, _cam_id)) = existing {
                continue;
            }

            let camera_id = Uuid::new_v4().to_string();
            let channel_id = Uuid::new_v4().to_string();
            let status_id = Uuid::new_v4().to_string();
            let settings_id = Uuid::new_v4().to_string();

            let mut tx = self.pool.begin().await?;

            sqlx::query(
                "INSERT INTO cameras (
                    id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
                    group_id, transport_protocol, main_stream_url, sub_stream_url,
                    enabled, nvr_id, nvr_vendor, nvr_model, channel_number, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
            )
            .bind(&camera_id)
            .bind(&ch.camera_name)
            .bind(&rec.ip_address)
            .bind(rec.rtsp_port)
            .bind(&ch.main_stream_url)
            .bind(&rec.username)
            .bind(&rec.password_encrypted)
            .bind(&group_id)
            .bind(&ch.transport_protocol)
            .bind(&ch.main_stream_url)
            .bind(&ch.sub_stream_url)
            .bind(if ch.enabled { 1i64 } else { 0i64 })
            .bind(nvr_id)
            .bind(vendor.as_str())
            .bind(&rec.model)
            .bind(ch.channel_number)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "INSERT INTO camera_status (id, camera_id, connection_status, stream_status, updated_at)
                 VALUES (?, ?, 'disconnected', 'stopped', ?)"
            )
            .bind(&status_id)
            .bind(&camera_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "INSERT INTO camera_settings (id, camera_id, stream_profile, created_at, updated_at)
                 VALUES (?, ?, 'sub', ?, ?)"
            )
            .bind(&settings_id)
            .bind(&camera_id)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "INSERT INTO nvr_channels (
                    id, nvr_id, camera_id, channel_number, camera_name, main_stream_url,
                    sub_stream_url, codec, resolution, fps, enabled, connection_status,
                    created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'disconnected', ?, ?)"
            )
            .bind(&channel_id)
            .bind(nvr_id)
            .bind(&camera_id)
            .bind(ch.channel_number)
            .bind(&ch.camera_name)
            .bind(&ch.main_stream_url)
            .bind(&ch.sub_stream_url)
            .bind(&ch.codec)
            .bind(&ch.resolution)
            .bind(ch.fps)
            .bind(if ch.enabled { 1i64 } else { 0i64 })
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            tx.commit().await?;

            let _ = self.ws_tx.send(WsMessage::CameraAdded { camera_id: camera_id.clone() });
            if ch.enabled {
                let mgr = self.camera_manager.clone();
                let cid = camera_id.clone();
                tokio::spawn(async move {
                    let _ = mgr.connect_camera(&cid).await;
                });
            }
            info!(
                "Synced NVR '{}' ({}) CH{:02} -> camera {} ({})",
                rec.name,
                vendor.display_name(),
                ch.channel_number,
                camera_id,
                sanitize_rtsp_url(&ch.main_stream_url)
            );
        }

        self.list_nvr_channels(nvr_id).await
    }

    pub async fn list_nvr_channels(&self, nvr_id: &str) -> Result<Vec<NvrChannelResponse>> {
        let rows = sqlx::query_as::<_, NvrChannelJoinedRow>(
            "SELECT ch.id, ch.nvr_id, ch.camera_id, n.name AS nvr_name, n.vendor, n.model,
                    ch.channel_number, ch.camera_name, ch.main_stream_url, ch.sub_stream_url,
                    ch.codec, ch.resolution, ch.fps, ch.enabled,
                    COALESCE(cs.connection_status, ch.connection_status) AS connection_status,
                    c.group_id, ch.created_at, ch.updated_at
             FROM nvr_channels ch
             JOIN nvrs n ON ch.nvr_id = n.id
             LEFT JOIN cameras c ON ch.camera_id = c.id
             LEFT JOIN camera_status cs ON ch.camera_id = cs.camera_id
             WHERE ch.nvr_id = ?
             ORDER BY ch.channel_number"
        )
        .bind(nvr_id)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(NvrChannelResponse::from).collect())
    }

    pub async fn create_channel(
        &self,
        nvr_id: &str,
        req: &CreateChannelRequest,
    ) -> Result<NvrChannelResponse> {
        let rec = self
            .get_nvr_record(nvr_id)
            .await?
            .ok_or_else(|| anyhow!("NVR not found"))?;
        let vendor = NvrVendor::from_str(&rec.vendor)?;
        let adapter = get_adapter(&vendor);
        let profile = adapter.profile_for_model(rec.model.as_deref());

        let (default_main, default_sub) = {
            let cfg = NvrConfig {
                vendor: vendor.clone(),
                model: rec.model.clone(),
                name: rec.name.clone(),
                ip_address: rec.ip_address.clone(),
                rtsp_port: rec.rtsp_port,
                username: rec.username.clone(),
                channel_count: rec.channel_count,
                channel_start_index: rec.channel_start_index,
                main_url_template: rec.main_url_template.clone(),
                sub_url_template: rec.sub_url_template.clone(),
                transport_protocol: rec.transport_protocol.clone(),
            };
            adapter.build_rtsp_urls(&cfg, req.channel_number, &profile)?
        };

        let main_url = req
            .main_stream_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_main);
        let sub_url = req
            .sub_stream_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or(default_sub);

        adapter.validate_stream_config(&main_url, sub_url.as_deref())?;

        let camera_name = req
            .camera_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{} - CH{:02}", rec.name, req.channel_number));
        let enabled = req.enabled.unwrap_or(true);

        let duplicate_ch: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM nvr_channels WHERE nvr_id = ? AND channel_number = ?"
        )
        .bind(nvr_id)
        .bind(req.channel_number)
        .fetch_optional(&self.pool)
        .await?;
        if duplicate_ch.is_some() {
            return Err(anyhow!("Channel {} already exists on this NVR", req.channel_number));
        }

        let camera_id = Uuid::new_v4().to_string();
        let channel_id = Uuid::new_v4().to_string();
        let status_id = Uuid::new_v4().to_string();
        let settings_id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        let mut tx = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO cameras (
                id, name, ip_address, rtsp_port, rtsp_url, username, password_encrypted,
                group_id, transport_protocol, main_stream_url, sub_stream_url,
                enabled, nvr_id, nvr_vendor, nvr_model, channel_number, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        )
        .bind(&camera_id)
        .bind(&camera_name)
        .bind(&rec.ip_address)
        .bind(rec.rtsp_port)
        .bind(&main_url)
        .bind(&rec.username)
        .bind(&rec.password_encrypted)
        .bind(&req.group_id)
        .bind(&rec.transport_protocol)
        .bind(&main_url)
        .bind(&sub_url)
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(nvr_id)
        .bind(vendor.as_str())
        .bind(&rec.model)
        .bind(req.channel_number)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO camera_status (id, camera_id, connection_status, stream_status, updated_at)
             VALUES (?, ?, 'disconnected', 'stopped', ?)"
        )
        .bind(&status_id)
        .bind(&camera_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO camera_settings (id, camera_id, stream_profile, created_at, updated_at)
             VALUES (?, ?, 'sub', ?, ?)"
        )
        .bind(&settings_id)
        .bind(&camera_id)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO nvr_channels (
                id, nvr_id, camera_id, channel_number, camera_name, main_stream_url,
                sub_stream_url, codec, resolution, fps, enabled, connection_status,
                created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, 'H.264', 'Auto', 0.0, ?, 'disconnected', ?, ?)"
        )
        .bind(&channel_id)
        .bind(nvr_id)
        .bind(&camera_id)
        .bind(req.channel_number)
        .bind(&camera_name)
        .bind(&main_url)
        .bind(&sub_url)
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        let _ = self.ws_tx.send(WsMessage::CameraAdded { camera_id });
        self.get_channel(&channel_id)
            .await?
            .ok_or_else(|| anyhow!("Failed to fetch created channel"))
    }

    pub async fn get_channel(&self, channel_id: &str) -> Result<Option<NvrChannelResponse>> {
        let row = sqlx::query_as::<_, NvrChannelJoinedRow>(
            "SELECT ch.id, ch.nvr_id, ch.camera_id, n.name AS nvr_name, n.vendor, n.model,
                    ch.channel_number, ch.camera_name, ch.main_stream_url, ch.sub_stream_url,
                    ch.codec, ch.resolution, ch.fps, ch.enabled,
                    COALESCE(cs.connection_status, ch.connection_status) AS connection_status,
                    c.group_id, ch.created_at, ch.updated_at
             FROM nvr_channels ch
             JOIN nvrs n ON ch.nvr_id = n.id
             LEFT JOIN cameras c ON ch.camera_id = c.id
             LEFT JOIN camera_status cs ON ch.camera_id = cs.camera_id
             WHERE ch.id = ?"
        )
        .bind(channel_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(NvrChannelResponse::from))
    }

    pub async fn update_channel(
        &self,
        channel_id: &str,
        req: &UpdateChannelRequest,
    ) -> Result<Option<NvrChannelResponse>> {
        let existing = sqlx::query_as::<_, NvrChannelRecord>(
            "SELECT id, nvr_id, camera_id, channel_number, camera_name, main_stream_url,
                    sub_stream_url, codec, resolution, fps, enabled, connection_status,
                    created_at, updated_at
             FROM nvr_channels WHERE id = ?"
        )
        .bind(channel_id)
        .fetch_optional(&self.pool)
        .await?;

        let Some(existing) = existing else {
            return Ok(None);
        };

        let main_url = req
            .main_stream_url
            .clone()
            .unwrap_or(existing.main_stream_url);
        let sub_url = req.sub_stream_url.clone().or(existing.sub_stream_url);
        validate_rtsp_url(&main_url)?;
        if let Some(ref s) = sub_url {
            if !s.trim().is_empty() {
                validate_rtsp_url(s)?;
            }
        }

        let channel_number = req.channel_number.unwrap_or(existing.channel_number);
        let camera_name = req.camera_name.clone().unwrap_or(existing.camera_name);
        let enabled = req.enabled.unwrap_or(existing.enabled != 0);
        let codec = req.codec.clone().or(existing.codec);
        let resolution = req.resolution.clone().or(existing.resolution);
        let fps = req.fps.or(existing.fps);
        let now = Utc::now().to_rfc3339();

        let mut tx = self.pool.begin().await?;
        let conn_status = if enabled { existing.connection_status.as_str() } else { "disconnected" };

        sqlx::query(
            "UPDATE nvr_channels SET
                channel_number = ?, camera_name = ?, main_stream_url = ?, sub_stream_url = ?,
                codec = ?, resolution = ?, fps = ?, enabled = ?, connection_status = ?, updated_at = ?
             WHERE id = ?"
        )
        .bind(channel_number)
        .bind(&camera_name)
        .bind(&main_url)
        .bind(&sub_url)
        .bind(&codec)
        .bind(&resolution)
        .bind(fps)
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(conn_status)
        .bind(&now)
        .bind(channel_id)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE cameras SET
                name = ?, rtsp_url = ?, main_stream_url = ?, sub_stream_url = ?,
                group_id = COALESCE(?, group_id), enabled = ?, channel_number = ?, updated_at = ?
             WHERE id = ?"
        )
        .bind(&camera_name)
        .bind(&main_url)
        .bind(&main_url)
        .bind(&sub_url)
        .bind(&req.group_id)
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(channel_number)
        .bind(&now)
        .bind(&existing.camera_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        if enabled {
            let _ = self.camera_manager.reload_camera_config(&existing.camera_id).await;
        } else {
            let _ = self.camera_manager.disconnect_camera(&existing.camera_id).await;
        }

        self.get_channel(channel_id).await
    }

    pub async fn delete_channel(&self, channel_id: &str) -> Result<bool> {
        let existing: Option<(String,)> = sqlx::query_as(
            "SELECT camera_id FROM nvr_channels WHERE id = ?"
        )
        .bind(channel_id)
        .fetch_optional(&self.pool)
        .await?;

        let Some((camera_id,)) = existing else {
            return Ok(false);
        };

        let _ = self.camera_manager.remove_camera(&camera_id).await;
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM nvr_channels WHERE id = ?")
            .bind(channel_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM cameras WHERE id = ?")
            .bind(&camera_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let _ = self.ws_tx.send(WsMessage::CameraRemoved { camera_id });
        Ok(true)
    }

    pub async fn test_channel(&self, channel_id: &str) -> Result<TestConnectionResult> {
        let row: Option<(String, String, Option<String>, Option<String>, String)> = sqlx::query_as(
            "SELECT ch.main_stream_url, n.transport_protocol, n.username, n.password_encrypted, ch.nvr_id
             FROM nvr_channels ch
             JOIN nvrs n ON ch.nvr_id = n.id
             WHERE ch.id = ?"
        )
        .bind(channel_id)
        .fetch_optional(&self.pool)
        .await?;

        let (main_url, transport, username, pwd_enc, _nvr_id) =
            row.ok_or_else(|| anyhow!("Channel not found"))?;
        let password = pwd_enc.as_deref().and_then(|e| self.encryption.decrypt(e).ok());

        let test_req = TestConnectionRequest {
            rtsp_url: main_url,
            username,
            password,
            transport: Some(transport),
            timeout: Some(6),
        };
        Ok(test_rtsp_connection(&test_req, &self.encryption).await)
    }

    pub async fn connect_channel(&self, channel_id: &str) -> Result<()> {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT camera_id, nvr_id FROM nvr_channels WHERE id = ?"
        )
        .bind(channel_id)
        .fetch_optional(&self.pool)
        .await?;

        let (camera_id, nvr_id) = row.ok_or_else(|| anyhow!("Channel not found"))?;
        let now = Utc::now().to_rfc3339();

        sqlx::query("UPDATE nvr_channels SET enabled = 1, connection_status = 'connecting', updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(channel_id)
            .execute(&self.pool)
            .await?;
        sqlx::query("UPDATE cameras SET enabled = 1, updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(&camera_id)
            .execute(&self.pool)
            .await?;

        self.camera_manager.connect_camera(&camera_id).await?;
        let _ = self.ws_tx.send(WsMessage::ChannelStatusUpdate {
            channel_id: channel_id.to_string(),
            nvr_id,
            camera_id,
            status: "connecting".to_string(),
            error: None,
        });
        Ok(())
    }

    pub async fn disconnect_channel(&self, channel_id: &str) -> Result<()> {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT camera_id, nvr_id FROM nvr_channels WHERE id = ?"
        )
        .bind(channel_id)
        .fetch_optional(&self.pool)
        .await?;

        let (camera_id, nvr_id) = row.ok_or_else(|| anyhow!("Channel not found"))?;
        let now = Utc::now().to_rfc3339();

        self.camera_manager.disconnect_camera(&camera_id).await?;
        sqlx::query("UPDATE nvr_channels SET connection_status = 'disconnected', updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(channel_id)
            .execute(&self.pool)
            .await?;

        let _ = self.ws_tx.send(WsMessage::ChannelStatusUpdate {
            channel_id: channel_id.to_string(),
            nvr_id,
            camera_id,
            status: "disconnected".to_string(),
            error: None,
        });
        Ok(())
    }

    /// Identify duplicate RTSP stream sources across all registered NVR channels.
    pub async fn find_duplicate_streams(&self) -> Result<Vec<DuplicateStreamGroup>> {
        let rows = sqlx::query_as::<_, (String, String, String, String, i64, String)>(
            "SELECT id, nvr_id, camera_id, camera_name, channel_number, main_stream_url FROM nvr_channels"
        )
        .fetch_all(&self.pool)
        .await?;

        let mut map: HashMap<String, Vec<DuplicateChannelRef>> = HashMap::new();
        for (id, nvr_id, camera_id, camera_name, channel_number, url) in rows {
            let key = normalize_stream_key(&url);
            map.entry(key).or_default().push(DuplicateChannelRef {
                channel_id: id,
                nvr_id,
                camera_id,
                camera_name,
                channel_number,
            });
        }

        let duplicates = map
            .into_iter()
            .filter(|(_, refs)| refs.len() > 1)
            .map(|(normalized_url, channels)| DuplicateStreamGroup {
                normalized_url,
                count: channels.len(),
                channels,
            })
            .collect();

        Ok(duplicates)
    }
}

#[derive(Debug, sqlx::FromRow)]
struct NvrChannelJoinedRow {
    id: String,
    nvr_id: String,
    camera_id: String,
    nvr_name: Option<String>,
    vendor: Option<String>,
    model: Option<String>,
    channel_number: i64,
    camera_name: String,
    main_stream_url: String,
    sub_stream_url: Option<String>,
    codec: Option<String>,
    resolution: Option<String>,
    fps: Option<f64>,
    enabled: i64,
    connection_status: String,
    group_id: Option<String>,
    created_at: String,
    updated_at: String,
}

impl From<NvrChannelJoinedRow> for NvrChannelResponse {
    fn from(r: NvrChannelJoinedRow) -> Self {
        Self {
            id: r.id,
            nvr_id: r.nvr_id,
            camera_id: r.camera_id,
            nvr_name: r.nvr_name,
            vendor: r.vendor,
            model: r.model,
            channel_number: r.channel_number,
            camera_name: r.camera_name,
            main_stream_url: r.main_stream_url,
            sub_stream_url: r.sub_stream_url,
            codec: r.codec,
            resolution: r.resolution,
            fps: r.fps,
            enabled: r.enabled != 0,
            connection_status: r.connection_status,
            group_id: r.group_id,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}
