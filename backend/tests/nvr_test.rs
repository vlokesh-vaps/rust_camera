use std::sync::Arc;
use tokio::sync::broadcast;

use rtsp_camera_backend::camera::{CameraConnectionManager, MediaMtxClient};
use rtsp_camera_backend::config::AppConfig;
use rtsp_camera_backend::database::{create_pool, list_cameras, run_migrations, validate_schema, WsMessage};
use rtsp_camera_backend::nvr::{
    get_adapter, CreateChannelRequest, CreateNvrRequest, NvrConfig, NvrManager, NvrVendor,
    UpdateChannelRequest,
};
use rtsp_camera_backend::security::{
    sanitize_rtsp_url, validate_nvr_host, validate_rtsp_url, EncryptionService,
};

async fn setup_nvr_manager() -> (sqlx::SqlitePool, Arc<NvrManager>) {
    let pool = create_pool("sqlite::memory:").await.unwrap();
    run_migrations(&pool).await.unwrap();
    validate_schema(&pool).await.unwrap();

    let encryption = Arc::new(EncryptionService::new("test-key-32-chars-for-aes256gcm!").unwrap());
    let mtx = Arc::new(MediaMtxClient::default());
    let (cam_mgr, _rx) = CameraConnectionManager::new(
        pool.clone(),
        encryption.clone(),
        AppConfig::default().streaming,
        mtx,
    );
    let cam_mgr = Arc::new(cam_mgr);
    let (ws_tx, _) = broadcast::channel::<WsMessage>(64);

    let nvr_mgr = Arc::new(NvrManager::new(pool.clone(), encryption, cam_mgr, ws_tx));
    (pool, nvr_mgr)
}

#[test]
fn test_panasonic_rtsp_url_generation() {
    let adapter = get_adapter(&NvrVendor::Panasonic);
    let cfg = NvrConfig {
        vendor: NvrVendor::Panasonic,
        model: Some("WJ-NX200".to_string()),
        name: "Panasonic NVR".to_string(),
        ip_address: "192.168.10.50".to_string(),
        rtsp_port: 554,
        username: Some("admin".to_string()),
        channel_count: 2,
        channel_start_index: 1,
        main_url_template: None,
        sub_url_template: None,
        transport_protocol: "tcp".to_string(),
    };

    let channels = adapter.map_channels(&cfg).unwrap();
    assert_eq!(channels.len(), 2);
    assert_eq!(
        channels[0].main_stream_url,
        "rtsp://192.168.10.50:554/MediaInput/h264/stream_1?ch=1"
    );
    assert_eq!(
        channels[0].sub_stream_url.as_deref(),
        Some("rtsp://192.168.10.50:554/MediaInput/h264/stream_2?ch=1")
    );
    assert_eq!(
        channels[1].main_stream_url,
        "rtsp://192.168.10.50:554/MediaInput/h264/stream_1?ch=2"
    );
}

#[test]
fn test_hikvision_rtsp_url_generation() {
    let adapter = get_adapter(&NvrVendor::Hikvision);
    let cfg = NvrConfig {
        vendor: NvrVendor::Hikvision,
        model: Some("DS-7716NI".to_string()),
        name: "Hikvision NVR".to_string(),
        ip_address: "192.168.10.60".to_string(),
        rtsp_port: 554,
        username: Some("admin".to_string()),
        channel_count: 3,
        channel_start_index: 1,
        main_url_template: None,
        sub_url_template: None,
        transport_protocol: "tcp".to_string(),
    };

    let channels = adapter.map_channels(&cfg).unwrap();
    assert_eq!(channels.len(), 3);
    assert_eq!(
        channels[0].main_stream_url,
        "rtsp://192.168.10.60:554/Streaming/Channels/101"
    );
    assert_eq!(
        channels[0].sub_stream_url.as_deref(),
        Some("rtsp://192.168.10.60:554/Streaming/Channels/102")
    );
    assert_eq!(
        channels[2].main_stream_url,
        "rtsp://192.168.10.60:554/Streaming/Channels/301"
    );
}

#[test]
fn test_cpplus_rtsp_url_generation() {
    let adapter = get_adapter(&NvrVendor::CpPlus);
    let cfg = NvrConfig {
        vendor: NvrVendor::CpPlus,
        model: Some("CP-UNR-4K4162".to_string()),
        name: "CP PLUS NVR".to_string(),
        ip_address: "192.168.10.70".to_string(),
        rtsp_port: 554,
        username: Some("admin".to_string()),
        channel_count: 2,
        channel_start_index: 1,
        main_url_template: None,
        sub_url_template: None,
        transport_protocol: "tcp".to_string(),
    };

    let channels = adapter.map_channels(&cfg).unwrap();
    assert_eq!(channels.len(), 2);
    assert_eq!(
        channels[0].main_stream_url,
        "rtsp://192.168.10.70:554/cam/realmonitor?channel=1&subtype=0"
    );
    assert_eq!(
        channels[0].sub_stream_url.as_deref(),
        Some("rtsp://192.168.10.70:554/cam/realmonitor?channel=1&subtype=1")
    );
}

#[test]
fn test_configurable_channel_numbering_zero_based() {
    let adapter = get_adapter(&NvrVendor::GenericRtsp);
    let cfg = NvrConfig {
        vendor: NvrVendor::GenericRtsp,
        model: None,
        name: "ZeroBased NVR".to_string(),
        ip_address: "10.0.0.55".to_string(),
        rtsp_port: 8554,
        username: None,
        channel_count: 2,
        channel_start_index: 0,
        main_url_template: Some("rtsp://{host}:{port}/ch{channel}/main".to_string()),
        sub_url_template: Some("rtsp://{host}:{port}/ch{channel}/sub".to_string()),
        transport_protocol: "tcp".to_string(),
    };

    let channels = adapter.map_channels(&cfg).unwrap();
    assert_eq!(channels[0].channel_number, 0);
    assert_eq!(channels[0].main_stream_url, "rtsp://10.0.0.55:8554/ch0/main");
    assert_eq!(channels[1].channel_number, 1);
    assert_eq!(channels[1].main_stream_url, "rtsp://10.0.0.55:8554/ch1/main");
}

#[test]
fn test_ssrf_and_invalid_host_url_validation() {
    assert!(validate_nvr_host("127.0.0.1").is_err());
    assert!(validate_nvr_host("localhost").is_err());
    assert!(validate_nvr_host("169.254.169.254").is_err());
    assert!(validate_nvr_host("0.0.0.0").is_err());
    assert!(validate_nvr_host("::1").is_err());
    assert!(validate_nvr_host("fe80::1").is_err());
    assert!(validate_nvr_host("192.168.1.10/evil").is_err());

    assert!(validate_nvr_host("192.168.1.200").is_ok());
    assert!(validate_nvr_host("nvr-01.corp.local").is_ok());

    assert!(validate_rtsp_url("ftp://192.168.1.200/stream").is_err());
    assert!(validate_rtsp_url("file:///etc/passwd").is_err());
    assert!(validate_rtsp_url("http://192.168.1.200/live.m3u8").is_ok());
    assert!(validate_rtsp_url("rtsp://127.0.0.1:554/stream1").is_err());
    assert!(validate_rtsp_url("rtsp://192.168.1.200:554/Streaming/Channels/101").is_ok());
}

#[test]
fn test_url_credential_sanitization() {
    let raw = "rtsp://operator:SuperSecret99@192.168.1.200:554/Streaming/Channels/101";
    let sanitized = sanitize_rtsp_url(raw);
    assert!(!sanitized.contains("SuperSecret99"));
    assert!(!sanitized.contains("operator"));
}

#[tokio::test]
async fn test_multi_vendor_nvr_registration_and_unified_channels() {
    let (pool, nvr_mgr) = setup_nvr_manager().await;

    let panasonic = nvr_mgr
        .create_nvr(&CreateNvrRequest {
            vendor: "panasonic".to_string(),
            model: Some("WJ-NX200".to_string()),
            name: "Lobby Panasonic".to_string(),
            ip_address: "192.168.1.101".to_string(),
            rtsp_port: Some(554),
            username: Some("admin".to_string()),
            password: Some("SecretPass1!".to_string()),
            channel_count: Some(2),
            channel_start_index: None,
            main_url_template: None,
            sub_url_template: None,
            transport_protocol: Some("tcp".to_string()),
            auto_create_channels: Some(true),
        })
        .await
        .unwrap();

    let hikvision = nvr_mgr
        .create_nvr(&CreateNvrRequest {
            vendor: "hikvision".to_string(),
            model: Some("DS-7616NI".to_string()),
            name: "Gate Hikvision".to_string(),
            ip_address: "192.168.1.102".to_string(),
            rtsp_port: Some(554),
            username: Some("admin".to_string()),
            password: Some("SecretPass2!".to_string()),
            channel_count: Some(2),
            channel_start_index: None,
            main_url_template: None,
            sub_url_template: None,
            transport_protocol: Some("tcp".to_string()),
            auto_create_channels: Some(true),
        })
        .await
        .unwrap();

    let cpplus = nvr_mgr
        .create_nvr(&CreateNvrRequest {
            vendor: "cpplus".to_string(),
            model: Some("CP-UNR-4K4162".to_string()),
            name: "Warehouse CP PLUS".to_string(),
            ip_address: "192.168.1.103".to_string(),
            rtsp_port: Some(554),
            username: Some("admin".to_string()),
            password: Some("SecretPass3!".to_string()),
            channel_count: Some(2),
            channel_start_index: None,
            main_url_template: None,
            sub_url_template: None,
            transport_protocol: Some("tcp".to_string()),
            auto_create_channels: Some(true),
        })
        .await
        .unwrap();

    // Verify passwords are never exposed in serialized NvrResponse
    let json = serde_json::to_string(&panasonic).unwrap();
    assert!(!json.contains("SecretPass1!"));
    assert!(panasonic.has_password);

    // All 6 channels across all 3 manufacturers should be in the unified cameras table
    let cameras = list_cameras(&pool).await.unwrap();
    assert_eq!(cameras.len(), 6);
    assert!(cameras.iter().any(|c| c.nvr_vendor.as_deref() == Some("panasonic")));
    assert!(cameras.iter().any(|c| c.nvr_vendor.as_deref() == Some("hikvision")));
    assert!(cameras.iter().any(|c| c.nvr_vendor.as_deref() == Some("cpplus")));

    // Test manual URL override & duplicate stream detection
    let hik_channels = nvr_mgr.list_nvr_channels(&hikvision.id).await.unwrap();
    let ch1 = &hik_channels[0];
    let ch2 = &hik_channels[1];
    nvr_mgr
        .update_channel(
            &ch2.id,
            &UpdateChannelRequest {
                channel_number: None,
                camera_name: Some("Duplicate Feed Test".to_string()),
                main_stream_url: Some(ch1.main_stream_url.clone()),
                sub_stream_url: None,
                group_id: None,
                enabled: None,
                codec: None,
                resolution: None,
                fps: None,
            },
        )
        .await
        .unwrap();

    let duplicates = nvr_mgr.find_duplicate_streams().await.unwrap();
    assert_eq!(duplicates.len(), 1);
    assert_eq!(duplicates[0].count, 2);

    // Test adding a manual channel and deleting an NVR cleans up its cameras
    let manual_ch = nvr_mgr
        .create_channel(
            &cpplus.id,
            &CreateChannelRequest {
                channel_number: 99,
                camera_name: Some("Manual Override CH99".to_string()),
                main_stream_url: Some("rtsp://192.168.1.103:554/custom/ch99/main".to_string()),
                sub_stream_url: Some("rtsp://192.168.1.103:554/custom/ch99/sub".to_string()),
                group_id: None,
                enabled: Some(false),
            },
        )
        .await
        .unwrap();
    assert_eq!(manual_ch.channel_number, 99);

    assert!(nvr_mgr.delete_nvr(&panasonic.id).await.unwrap());
    let cameras_after = list_cameras(&pool).await.unwrap();
    assert_eq!(cameras_after.len(), 5); // 2 hikvision + 3 cpplus
}

#[tokio::test]
async fn test_invalid_credentials_and_connection_failure() {
    use rtsp_camera_backend::camera::test_rtsp_connection;
    use rtsp_camera_backend::database::models::TestConnectionRequest;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let encryption = EncryptionService::new("test-key-32-chars-for-aes256gcm!").unwrap();

    // 1. Mock RTSP server returning 401 Unauthorized
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"RTSP/1.0 401 Unauthorized\r\nCSeq: 1\r\nWWW-Authenticate: Basic realm=\"NVR\"\r\n\r\n")
                .await;
        }
    });

    let auth_fail = test_rtsp_connection(
        &TestConnectionRequest {
            rtsp_url: format!("rtsp://127.0.0.1:{}/Streaming/Channels/101", port),
            username: Some("admin".to_string()),
            password: Some("wrong_password".to_string()),
            transport: Some("tcp".to_string()),
            timeout: Some(3),
        },
        &encryption,
    )
    .await;
    assert!(!auth_fail.success);
    assert!(
        auth_fail
            .error
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("401")
            || auth_fail
                .error
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("auth")
    );

    // 2. Closed port connection failure
    let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);

    let conn_fail = test_rtsp_connection(
        &TestConnectionRequest {
            rtsp_url: format!("rtsp://127.0.0.1:{}/Streaming/Channels/101", closed_port),
            username: None,
            password: None,
            transport: Some("tcp".to_string()),
            timeout: Some(2),
        },
        &encryption,
    )
    .await;
    assert!(!conn_fail.success);
    assert!(conn_fail.error.is_some());
}

#[tokio::test]
async fn test_mediamtx_path_cleanup_and_concurrent_channel_startup() {
    use axum::{extract::Path, routing::delete, routing::get, routing::post, Json, Router};
    use std::sync::Mutex;

    let deleted_paths: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let deleted_clone = deleted_paths.clone();

    let mock_mtx = Router::new()
        .route(
            "/v3/paths/list",
            get(|| async { Json(serde_json::json!({ "items": [] })) }),
        )
        .route(
            "/v3/config/paths/add/:name",
            post(|| async { axum::http::StatusCode::OK }),
        )
        .route(
            "/v3/config/paths/delete/:name",
            delete(move |Path(name): Path<String>| {
                let d = deleted_clone.clone();
                async move {
                    d.lock().unwrap().push(name);
                    axum::http::StatusCode::OK
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mtx_addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_mtx).await;
    });

    let pool = create_pool("sqlite::memory:").await.unwrap();
    run_migrations(&pool).await.unwrap();
    let encryption = Arc::new(EncryptionService::new("test-key-32-chars-for-aes256gcm!").unwrap());
    let mtx = Arc::new(MediaMtxClient::new(&mtx_addr, &mtx_addr));
    let (cam_mgr, _rx) = CameraConnectionManager::new(
        pool.clone(),
        encryption.clone(),
        AppConfig::default().streaming,
        mtx,
    );
    let cam_mgr = Arc::new(cam_mgr);
    let (ws_tx, _) = broadcast::channel::<WsMessage>(64);
    let nvr_mgr = Arc::new(NvrManager::new(pool.clone(), encryption, cam_mgr.clone(), ws_tx));

    let nvr = nvr_mgr
        .create_nvr(&CreateNvrRequest {
            vendor: "hikvision".to_string(),
            model: Some("DS-7616NI".to_string()),
            name: "Concurrent Test NVR".to_string(),
            ip_address: "192.168.50.10".to_string(),
            rtsp_port: Some(554),
            username: Some("admin".to_string()),
            password: Some("Pass123!".to_string()),
            channel_count: Some(4),
            channel_start_index: Some(1),
            main_url_template: None,
            sub_url_template: None,
            transport_protocol: Some("tcp".to_string()),
            auto_create_channels: Some(true),
        })
        .await
        .unwrap();

    let channels = nvr_mgr.list_nvr_channels(&nvr.id).await.unwrap();
    assert_eq!(channels.len(), 4);

    // Concurrent channel startup
    let mut handles = Vec::new();
    for ch in &channels {
        let mgr = nvr_mgr.clone();
        let ch_id = ch.id.clone();
        handles.push(tokio::spawn(async move { mgr.connect_channel(&ch_id).await }));
    }
    for h in handles {
        h.await.unwrap().unwrap();
    }

    // Delete NVR and verify MediaMTX path cleanup was invoked for its channels
    assert!(nvr_mgr.delete_nvr(&nvr.id).await.unwrap());
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let cleaned = deleted_paths.lock().unwrap();
    assert!(
        !cleaned.is_empty(),
        "Expected MediaMTX delete path calls on NVR removal"
    );
}

#[tokio::test]
async fn test_nvr_disconnection_and_recovery_status() {
    let (_pool, nvr_mgr) = setup_nvr_manager().await;
    let nvr = nvr_mgr
        .create_nvr(&CreateNvrRequest {
            vendor: "cpplus".to_string(),
            model: None,
            name: "Recovery NVR".to_string(),
            ip_address: "192.168.50.20".to_string(),
            rtsp_port: Some(59999),
            username: None,
            password: None,
            channel_count: Some(1),
            channel_start_index: Some(1),
            main_url_template: None,
            sub_url_template: None,
            transport_protocol: Some("tcp".to_string()),
            auto_create_channels: Some(true),
        })
        .await
        .unwrap();

    // Testing unreachable NVR marks connection_status = 'failed'
    let res = nvr_mgr.test_nvr(&nvr.id).await.unwrap();
    assert!(!res.success);
    let updated = nvr_mgr.get_nvr(&nvr.id).await.unwrap().unwrap();
    assert_eq!(updated.connection_status, "failed");
}

#[test]
fn test_hls_camera_url_generation_and_validation() {
    let adapter = get_adapter(&NvrVendor::Hls);
    let cfg = NvrConfig {
        vendor: NvrVendor::Hls,
        model: Some("HLS HTTP (.m3u8)".to_string()),
        name: "HLS Camera Feed".to_string(),
        ip_address: "192.168.10.80".to_string(),
        rtsp_port: 8080,
        username: None,
        channel_count: 2,
        channel_start_index: 1,
        main_url_template: None,
        sub_url_template: None,
        transport_protocol: "tcp".to_string(),
    };

    let channels = adapter.map_channels(&cfg).unwrap();
    assert_eq!(channels.len(), 2);
    assert_eq!(
        channels[0].main_stream_url,
        "http://192.168.10.80:8080/stream/1/index.m3u8"
    );
    assert_eq!(
        channels[0].sub_stream_url.as_deref(),
        Some("http://192.168.10.80:8080/stream/1/sub.m3u8")
    );

    assert!(validate_rtsp_url("http://192.168.10.80:8080/live/stream.m3u8").is_ok());
    assert!(validate_rtsp_url("https://cam.corp.local/hls/index.m3u8").is_ok());
    // SSRF protection still blocks loopback/link-local for HTTP/HTTPS HLS URLs
    assert!(validate_rtsp_url("http://127.0.0.1:8080/stream.m3u8").is_err());
    assert!(validate_rtsp_url("http://169.254.169.254/latest/meta-data").is_err());
}

#[tokio::test]
async fn test_hls_stream_connection_test_against_mock_m3u8() {
    use axum::{routing::get, Router};
    use rtsp_camera_backend::camera::test_rtsp_connection;
    use rtsp_camera_backend::database::models::TestConnectionRequest;

    let app = Router::new()
        .route(
            "/live/index.m3u8",
            get(|| async { "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n" }),
        )
        .route("/not-hls", get(|| async { "<html>not a playlist</html>" }));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let encryption = EncryptionService::new("test-key-32-chars-for-aes256gcm!").unwrap();

    let ok_res = test_rtsp_connection(
        &TestConnectionRequest {
            rtsp_url: format!("http://{}/live/index.m3u8", addr),
            username: None,
            password: None,
            transport: None,
            timeout: Some(3),
        },
        &encryption,
    )
    .await;
    assert!(ok_res.success, "Expected valid #EXTM3U HLS check to succeed");

    let bad_res = test_rtsp_connection(
        &TestConnectionRequest {
            rtsp_url: format!("http://{}/not-hls", addr),
            username: None,
            password: None,
            transport: None,
            timeout: Some(3),
        },
        &encryption,
    )
    .await;
    assert!(!bad_res.success);
    assert!(bad_res.error.unwrap_or_default().contains("#EXTM3U"));
}

#[tokio::test]
async fn test_duplicate_channel_create_does_not_leak_orphan_camera() {
    let (pool, nvr_mgr) = setup_nvr_manager().await;
    let nvr = nvr_mgr
        .create_nvr(&CreateNvrRequest {
            vendor: "hikvision".to_string(),
            model: Some("DS-7616NI".to_string()),
            name: "No Leak NVR".to_string(),
            ip_address: "192.168.1.150".to_string(),
            rtsp_port: Some(554),
            username: None,
            password: None,
            channel_count: Some(2),
            channel_start_index: Some(1),
            main_url_template: None,
            sub_url_template: None,
            transport_protocol: Some("tcp".to_string()),
            auto_create_channels: Some(true),
        })
        .await
        .unwrap();

    let before_count = list_cameras(&pool).await.unwrap().len();
    assert_eq!(before_count, 2);

    // Attempting to create channel 1 again must fail AND leave cameras count unchanged
    let dup_res = nvr_mgr
        .create_channel(
            &nvr.id,
            &CreateChannelRequest {
                channel_number: 1,
                camera_name: Some("Duplicate CH1".to_string()),
                main_stream_url: None,
                sub_stream_url: None,
                group_id: None,
                enabled: Some(false),
            },
        )
        .await;
    assert!(dup_res.is_err());

    let after_count = list_cameras(&pool).await.unwrap().len();
    assert_eq!(after_count, before_count, "Duplicate channel creation must not leak orphan camera rows");
}


