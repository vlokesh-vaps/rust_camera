use rtsp_camera_backend::database::{
    create_pool, run_migrations, validate_schema,
    models::*, queries::*,
};

#[tokio::test]
async fn test_schema_migrations_and_validation() {
    // 1. Create an isolated in-memory database pool
    let pool = create_pool("sqlite::memory:")
        .await
        .expect("Failed to create in-memory pool");

    // 2. Run migrations
    run_migrations(&pool)
        .await
        .expect("Failed to run migrations");

    // 3. Validate schema - must pass without errors
    validate_schema(&pool)
        .await
        .expect("Schema validation failed");

    // 4. Verify all required tables exist
    let tables: Vec<(String,)> = sqlx::query_as(
        "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"
    )
    .fetch_all(&pool)
    .await
    .expect("Failed to fetch tables");

    let table_names: Vec<String> = tables.into_iter().map(|(t,)| t).collect();
    assert!(table_names.contains(&"camera_groups".to_string()), "camera_groups table missing");
    assert!(table_names.contains(&"cameras".to_string()), "cameras table missing");
    assert!(table_names.contains(&"camera_status".to_string()), "camera_status table missing");
    assert!(table_names.contains(&"camera_settings".to_string()), "camera_settings table missing");
    assert!(table_names.contains(&"grid_layouts".to_string()), "grid_layouts table missing");
    assert!(table_names.contains(&"_schema_migrations".to_string()), "_schema_migrations table missing");

    // 5. Verify default group was created
    let groups = list_groups(&pool).await.expect("Failed to list groups");
    assert!(!groups.is_empty(), "Default camera group was not created");
    assert_eq!(groups[0].group_name, "Default");
}

#[tokio::test]
async fn test_camera_groups_crud_and_dashboard_stats() {
    let pool = create_pool("sqlite::memory:")
        .await
        .expect("Failed to create in-memory pool");

    run_migrations(&pool)
        .await
        .expect("Failed to run migrations");

    validate_schema(&pool)
        .await
        .expect("Schema validation failed");

    // Test initial dashboard stats
    let initial_stats = get_dashboard_stats(&pool)
        .await
        .expect("Failed to get initial dashboard stats");
    assert_eq!(initial_stats.total_cameras, 0);
    assert_eq!(initial_stats.total_groups, 1); // 1 default group

    // Test creating a new camera group
    let create_req = CreateGroupRequest {
        group_name: "Entrance Cameras".to_string(),
        description: Some("Main gate entrance".to_string()),
        color: Some("#3b82f6".to_string()),
    };
    let group = create_group(&pool, &create_req)
        .await
        .expect("Failed to create group");
    assert_eq!(group.group_name, "Entrance Cameras");

    // Test get_group
    let fetched = get_group(&pool, &group.id)
        .await
        .expect("Failed to get group")
        .expect("Group not found");
    assert_eq!(fetched.id, group.id);

    // Test updating group
    let update_req = UpdateGroupRequest {
        group_name: Some("Gate & Entrance Cameras".to_string()),
        description: Some("Updated description".to_string()),
        color: None,
    };
    let updated = update_group(&pool, &group.id, &update_req)
        .await
        .expect("Failed to update group")
        .expect("Group not found for update");
    assert_eq!(updated.group_name, "Gate & Entrance Cameras");

    // Test creating a camera associated with this group
    let cam_req = CreateCameraRequest {
        name: "Gate Cam 1".to_string(),
        ip_address: "192.168.1.101".to_string(),
        rtsp_port: Some(554),
        rtsp_url: "rtsp://192.168.1.101:554/live".to_string(),
        username: Some("admin".to_string()),
        password: None,
        group_id: Some(group.id.clone()),
        transport_protocol: Some("tcp".to_string()),
        main_stream_url: None,
        sub_stream_url: None,
        location: Some("Front Gate".to_string()),
        description: None,
        enabled: Some(true),
    };
    let cam = create_camera(&pool, &cam_req, None)
        .await
        .expect("Failed to create camera");
    assert_eq!(cam.group_id, Some(group.id.clone()));

    // Test list_cameras_by_group
    let group_cams = list_cameras_by_group(&pool, &group.id)
        .await
        .expect("Failed to list cameras by group");
    assert_eq!(group_cams.len(), 1);
    assert_eq!(group_cams[0].id, cam.id);

    // Test dashboard stats with camera and groups
    let stats = get_dashboard_stats(&pool)
        .await
        .expect("Failed to query dashboard stats with data");
    assert_eq!(stats.total_cameras, 1);
    assert_eq!(stats.total_groups, 2); // default group + Entrance Cameras
    assert_eq!(stats.offline_cameras, 1);

    // Test deleting group - camera should be retained with group_id = NULL
    let deleted = delete_group(&pool, &group.id)
        .await
        .expect("Failed to delete group");
    assert!(deleted);

    let cam_after = get_camera(&pool, &cam.id)
        .await
        .expect("Failed to get camera")
        .expect("Camera was unexpectedly deleted");
    assert_eq!(cam_after.group_id, None, "Camera group_id should be NULL after group deletion");
}

#[tokio::test]
async fn test_migrations_idempotency() {
    let pool = create_pool("sqlite::memory:")
        .await
        .expect("Failed to create in-memory pool");

    // Run first time
    run_migrations(&pool).await.expect("First migration run failed");

    // Insert dummy record into camera_groups
    let req = CreateGroupRequest {
        group_name: "Building A".to_string(),
        description: None,
        color: None,
    };
    let group = create_group(&pool, &req).await.expect("Failed to create group");

    // Run migrations second time (should be a no-op without wiping data)
    run_migrations(&pool).await.expect("Second migration run failed");

    // Verify existing group is preserved
    let fetched = get_group(&pool, &group.id).await.expect("Query failed");
    assert!(fetched.is_some(), "Existing record was not preserved across migration runs");

    // Validate schema
    validate_schema(&pool).await.expect("Schema validation failed after second run");
}

#[tokio::test]
async fn test_joined_camera_list_and_default_grid_layout() {
    let pool = create_pool("sqlite::memory:")
        .await
        .expect("Failed to create in-memory pool");
    run_migrations(&pool).await.expect("Migrations failed");

    let cam_req = CreateCameraRequest {
        name: "Lobby Cam".to_string(),
        ip_address: "192.168.1.50".to_string(),
        rtsp_port: Some(554),
        rtsp_url: "rtsp://192.168.1.50:554/stream1".to_string(),
        username: Some("admin".to_string()),
        password: None,
        group_id: Some("default-group-id".to_string()),
        transport_protocol: Some("tcp".to_string()),
        main_stream_url: None,
        sub_stream_url: None,
        location: None,
        description: None,
        enabled: Some(true),
    };
    let cam = create_camera(&pool, &cam_req, None).await.expect("Create camera failed");

    let joined = list_cameras_with_details(&pool).await.expect("Joined query failed");
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].id, cam.id);
    assert_eq!(joined[0].group_name.as_deref(), Some("Default"));
    assert_eq!(joined[0].connection_status.as_deref(), Some("disconnected"));

    let positions_json = serde_json::json!([
        {"slot": 0, "camera_id": cam.id},
        {"slot": 1, "camera_id": null}
    ])
    .to_string();
    let saved = save_default_grid_layout(&pool, 9, &positions_json)
        .await
        .expect("Save layout failed");
    assert_eq!(saved.grid_size, 9);

    let loaded = get_default_grid_layout(&pool)
        .await
        .expect("Load layout failed")
        .expect("Default layout missing");
    assert_eq!(loaded.grid_size, 9);
    assert!(loaded.camera_positions.contains(&cam.id));

    let batch = vec![CameraStatusWrite {
        camera_id: cam.id.clone(),
        connection_status: "connected".to_string(),
        stream_status: "streaming".to_string(),
        last_error: None,
        reconnect_count: 0,
    }];
    flush_camera_status_batch(&pool, &batch)
        .await
        .expect("Batch status flush failed");
    let st = get_camera_status(&pool, &cam.id)
        .await
        .expect("Get status failed")
        .expect("Status missing");
    assert_eq!(st.connection_status, "connected");
    assert_eq!(st.stream_status, "streaming");
}

#[tokio::test]
async fn test_fresh_file_database_create_if_missing() {
    let temp_dir = std::env::temp_dir().join(format!("rtsp_vms_fresh_{}", uuid::Uuid::new_v4()));
    let db_file = temp_dir.join("nested").join("cameras.db");
    let db_url = format!("sqlite:{}", db_file.to_string_lossy().replace('\\', "/"));

    let pool = create_pool(&db_url)
        .await
        .expect("create_pool must create missing SQLite file on fresh install");
    run_migrations(&pool).await.expect("Migrations failed on fresh file DB");
    validate_schema(&pool).await.expect("Validation failed on fresh file DB");
    assert!(db_file.exists(), "Expected SQLite DB file to exist on disk");

    pool.close().await;
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_bulk_camera_import_and_deduplication() {
    let pool = create_pool("sqlite::memory:")
        .await
        .expect("Failed to create in-memory pool");
    run_migrations(&pool)
        .await
        .expect("Failed to run migrations");
    let encryption = rtsp_camera_backend::security::EncryptionService::new("test-encryption-key-32chars-long!!").unwrap();

    let items = vec![
        BulkCameraInput {
            name: "Bulk-Cam-1".to_string(),
            ip_address: "192.168.1.101".to_string(),
            rtsp_port: Some(554),
            rtsp_url: "rtsp://192.168.1.101:554/live".to_string(),
            username: Some("admin".to_string()),
            password: Some("secret123".to_string()),
            transport_protocol: Some("tcp".to_string()),
            main_stream_url: Some("rtsp://192.168.1.101:554/live".to_string()),
            sub_stream_url: None,
            group_name: Some("Auto Zone A".to_string()),
            location: Some("Entrance".to_string()),
            description: Some("Gate 1".to_string()),
            enabled: Some(true),
        },
        BulkCameraInput {
            name: "Bulk-Cam-2".to_string(),
            ip_address: "192.168.1.102".to_string(),
            rtsp_port: Some(554),
            rtsp_url: "rtsp://192.168.1.102:554/1/1".to_string(),
            username: Some("user".to_string()),
            password: Some("pwd456".to_string()),
            transport_protocol: Some("tcp".to_string()),
            main_stream_url: None,
            sub_stream_url: None,
            group_name: Some("Auto Zone A".to_string()),
            location: Some("Corridor".to_string()),
            description: None,
            enabled: Some(false),
        },
        BulkCameraInput {
            name: "Invalid-Cam".to_string(),
            ip_address: "192.168.1.103".to_string(),
            rtsp_port: Some(554),
            rtsp_url: "not-a-valid-rtsp-url".to_string(),
            username: None,
            password: None,
            transport_protocol: None,
            main_stream_url: None,
            sub_stream_url: None,
            group_name: None,
            location: None,
            description: None,
            enabled: None,
        },
    ];

    let result = bulk_create_cameras(&pool, &items, false, &encryption)
        .await
        .expect("Bulk create failed");

    assert_eq!(result.total, 3);
    assert_eq!(result.imported, 2);
    assert_eq!(result.updated, 0);
    assert_eq!(result.skipped, 0);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].name, "Invalid-Cam");

    // Verify auto-created group
    let groups = list_groups(&pool).await.expect("List groups failed");
    let zone_a = groups.iter().find(|g| g.group_name == "Auto Zone A");
    assert!(zone_a.is_some(), "Expected group 'Auto Zone A' to be auto-created");

    // Verify password was encrypted with AES-256-GCM
    let cam1 = get_camera(&pool, &result.imported_camera_ids[0])
        .await
        .expect("Get cam1 failed")
        .expect("cam1 missing");
    assert!(cam1.password_encrypted.is_some());
    let decrypted = encryption.decrypt(cam1.password_encrypted.as_ref().unwrap()).expect("Decryption failed");
    assert_eq!(decrypted, "secret123");

    // Test deduplication: re-import with overwrite = false
    let result_dup = bulk_create_cameras(&pool, &items, false, &encryption)
        .await
        .expect("Bulk re-import failed");
    assert_eq!(result_dup.imported, 0);
    assert_eq!(result_dup.skipped, 2);

    // Test deduplication: re-import with overwrite = true
    let result_overwrite = bulk_create_cameras(&pool, &items, true, &encryption)
        .await
        .expect("Bulk overwrite failed");
    assert_eq!(result_overwrite.imported, 0);
    assert_eq!(result_overwrite.updated, 2);
}

#[test]
fn test_split_sql_statements_respects_quotes() {
    let sql = "-- Leading comment\n\
               INSERT INTO t (a, b) VALUES ('http://x--y/z;w', 'it''s fine'); -- trailing\n\
               SELECT 1;";
    let stmts = rtsp_camera_backend::database::split_sql_statements(sql);
    assert_eq!(stmts.len(), 2);
    assert!(stmts[0].contains("http://x--y/z;w"));
    assert!(stmts[0].contains("it''s fine"));
    assert_eq!(stmts[1], "SELECT 1");
}


