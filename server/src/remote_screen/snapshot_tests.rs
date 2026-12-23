use super::*;

#[test]
fn zoom_rect_maps_window_bounds_into_display_and_png_pixels() {
    let display = WindowBounds {
        x: 1440.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let window = WindowBounds {
        x: 1920.0,
        y: 270.0,
        width: 960.0,
        height: 540.0,
    };
    let rect = compute_zoom_rect(window, display, 1920, 1080).expect("zoom rect");
    assert!((rect.x - 0.25).abs() < 1e-6);
    assert!((rect.y - 0.25).abs() < 1e-6);
    assert!((rect.width - 0.5).abs() < 1e-6);
    assert!((rect.height - 0.5).abs() < 1e-6);
    assert_eq!(rect.pixel_x, 480);
    assert_eq!(rect.pixel_y, 270);
    assert_eq!(rect.pixel_width, 960);
    assert_eq!(rect.pixel_height, 540);
}

#[test]
fn zoom_rect_clamps_partially_offscreen_window() {
    let display = WindowBounds {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 1000.0,
    };
    let window = WindowBounds {
        x: -200.0,
        y: 500.0,
        width: 600.0,
        height: 800.0,
    };
    let rect = compute_zoom_rect(window, display, 1000, 1000).expect("clamped");
    assert_eq!(rect.pixel_x, 0);
    assert_eq!(rect.pixel_width, 400);
    assert_eq!(rect.pixel_y, 500);
    assert_eq!(rect.pixel_height, 500);
}

#[test]
fn parse_cli_snapshot_decodes_window_payload() {
    let payload = json!({
        "ok": true,
        "scope": "window",
        "width": 800,
        "height": 600,
        "bytes": 1234,
        "capturedAtMs": 1_800_000_000_000u64,
        "displayId": 1,
        "displayBounds": { "x": 0.0, "y": 0.0, "width": 1440.0, "height": 900.0 },
        "window": {
            "id": 77,
            "displayId": 1,
            "appName": "Installer",
            "bundleId": "com.apple.installer",
            "title": "Install",
            "pid": 444,
            "bounds": { "x": 200.0, "y": 150.0, "width": 800.0, "height": 600.0 },
            "onScreen": true,
            "active": true,
            "protected": false
        },
        "pngBase64": "iVBORw0KGgo="
    });
    let snap = parse_cli_snapshot(&payload).unwrap();
    assert_eq!(snap.scope, "window");
    assert_eq!(snap.width, 800);
    assert_eq!(snap.height, 600);
    assert_eq!(snap.window.as_ref().unwrap().id, 77);
}

async fn read_body_json(routed: RoutedResponse) -> (StatusCode, Option<String>, Value) {
    let status = routed.response.status();
    let cache = routed
        .response
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = axum::body::to_bytes(routed.response.into_body(), 8 << 20)
        .await
        .expect("body bytes");
    let json: Value = serde_json::from_slice(&bytes).expect("json body");
    (status, cache, json)
}

#[tokio::test]
async fn snapshot_never_widens_unverified_target_and_surfaces_live_typed_approval() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    // Note: remoteScreenAgentAccess is intentionally OFF to prove owner/device snapshots do not require it.
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true,"remoteScreenAgentAccess":false}"#,
    )
    .unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths.clone());

    // Seed a project + running session holding a live hook-stored Approval card.
    let db = open_gxserver_database(&paths).unwrap();
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_params = json!({
        "name": "SnapProj",
        "path": temp.path().to_string_lossy().to_string(),
    })
    .as_object()
    .unwrap()
    .clone();
    let project = repo.create_project(&project_params).unwrap();
    let project_id = project["projectId"].as_str().unwrap().to_string();
    let session_params = json!({
        "projectId": project_id,
        "title": "Snap Session",
    })
    .as_object()
    .unwrap()
    .clone();
    let session = repo.create_session(&session_params, false).unwrap();
    let session_id = session["sessionId"].as_str().unwrap().to_string();
    let prompt = json!({
        "kind": "approval",
        "tool": "Bash",
        "summary": "npm test",
        "toolUseId": "toolu_snap_1",
        "reason": "Run test suite"
    })
    .to_string();
    db.execute(
        "UPDATE sessions SET lifecycleState = 'running', runtimeSettingsJson = ?1 WHERE sessionId = ?2",
        rusqlite::params![
            json!({
                "activity": "attention",
                "agentActivity": {
                    "activity": "attention",
                    "sessionChatPrompt": prompt,
                }
            })
            .to_string(),
            session_id
        ],
    )
    .unwrap();
    drop(db);

    let _unlocked = crate::remote_screen::lock::set_test_locked_override(false);
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };
    let mut params = Map::new();
    params.insert("projectId".into(), json!(project_id));
    params.insert("sessionId".into(), json!(session_id));

    let routed = handle_snapshot_http(
        &state,
        &owner,
        REMOTE_SCREEN_SNAPSHOT_ENDPOINT.to_string(),
        "req-1".to_string(),
        &params,
    )
    .await;
    let (status, cache, body) = read_body_json(routed).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some("no-store"));
    assert_eq!(body["result"]["status"], "targetUnverified");
    assert!(body["result"]["pngBase64"].is_null());
    assert_eq!(body["result"]["inputEnabled"], false);
    assert_eq!(body["result"]["notificationTargetMode"], "windowOnly");
    assert_eq!(body["result"]["typedApproval"]["tool"], "Bash");
    assert_eq!(body["result"]["typedApproval"]["summary"], "npm test");
    assert_eq!(body["result"]["typedApproval"]["toolUseId"], "toolu_snap_1");
    assert_eq!(
        body["result"]["typedApproval"]["answerEndpoint"],
        "/api/answerSessionChatPrompt"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn snapshot_honors_window_only_and_full_display_zoom_modes() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    if std::env::var_os("GX_TEST_SNAP_CHILD").is_none() {
        let stub = temp.path().join("fake-screen-snap");
        std::fs::write(
            &stub,
            r#"#!/usr/bin/python3
import json, sys
args = sys.argv[1:]
win77 = {
    "id": 77, "displayId": 1, "appName": "Installer", "bundleId": "com.apple.installer",
    "title": "Install Ghostex", "pid": 444,
    "bounds": {"x": 200.0, "y": 150.0, "width": 800.0, "height": 600.0},
    "onScreen": True, "active": True, "protected": False
}
if "--list-windows" in args:
    print(json.dumps({"ok": True, "windowCaptureSupported": True, "windows": [win77]}))
elif any(a == "--snapshot-window=77" for a in args):
    print(json.dumps({
        "ok": True, "scope": "window", "width": 800, "height": 600, "bytes": 8,
        "capturedAtMs": 1800000000000, "displayId": 1,
        "displayBounds": {"x": 0.0, "y": 0.0, "width": 1600.0, "height": 1200.0},
        "window": win77, "pngBase64": "iVBORw0KGgo="
    }))
elif any(a == "--snapshot-window=88" for a in args):
    print(json.dumps({"ok": False, "error": "windowClosed", "message": "window 88 is closed", "windowId": 88}))
elif any(a == "--snapshot-window=99" for a in args):
    print(json.dumps({"ok": False, "error": "windowProtected", "message": "window 99 is protected", "windowId": 99}))
elif any(a.startswith("--snapshot-display=") for a in args):
    print(json.dumps({
        "ok": True, "scope": "display", "width": 1600, "height": 1200, "bytes": 12,
        "capturedAtMs": 1800000000001, "displayId": 1,
        "displayBounds": {"x": 0.0, "y": 0.0, "width": 1600.0, "height": 1200.0},
        "window": None, "pngBase64": "iVBORw0KGgoAAA=="
    }))
else:
    print(json.dumps({"ok": False, "error": "badArgs", "message": "unexpected"}))
"#,
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("GHOSTEX_HOME", temp.path())
            .env("GHOSTEX_SCREEN_HELPER", &stub)
            .env("GX_TEST_SNAP_CHILD", "1")
            .arg("--exact")
            .arg("remote_screen::snapshot::tests::snapshot_honors_window_only_and_full_display_zoom_modes")
            .status()
            .unwrap();
        assert!(status.success(), "child test failed");
        return;
    }

    let _unlocked = crate::remote_screen::lock::set_test_locked_override(false);
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
    std::fs::write(&settings_path, r#"{"remoteScreenEnabled":true}"#).unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };

    // 1. Default `windowOnly` mode: captures only window 77; desktop stays hidden.
    let mut p = Map::new();
    p.insert("windowId".into(), json!(77));
    let (st, cache, body) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r1".into(),
            &p,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some("no-store"));
    assert_eq!(body["result"]["status"], "ok");
    assert_eq!(body["result"]["scope"], "window");
    assert_eq!(body["result"]["notificationTargetMode"], "windowOnly");
    assert_eq!(body["result"]["window"]["id"], 77);
    assert_eq!(body["result"]["pngBase64"], "iVBORw0KGgo=");

    // 2. Closed window fails closed without widening to desktop.
    let mut p_closed = Map::new();
    p_closed.insert("windowId".into(), json!(88));
    let (st, _, body) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r2".into(),
            &p_closed,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["result"]["status"], "windowClosed");
    assert!(body["result"]["pngBase64"].is_null());

    // 3. Protected window fails closed without widening to desktop.
    let mut p_prot = Map::new();
    p_prot.insert("windowId".into(), json!(99));
    let (st, _, body) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r3".into(),
            &p_prot,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["result"]["status"], "windowProtected");
    assert!(body["result"]["pngBase64"].is_null());

    // 4. Opt-in `fullDisplayZoom`: captures display 1 and returns exact zoomRect for window 77.
    std::fs::write(
        &settings_path,
        r#"{"remoteScreenEnabled":true,"remoteScreenNotificationTarget":"fullDisplayZoom"}"#,
    )
    .unwrap();
    let (st, _, body) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r4".into(),
            &p,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["result"]["status"], "ok");
    assert_eq!(body["result"]["scope"], "display");
    assert_eq!(body["result"]["notificationTargetMode"], "fullDisplayZoom");
    assert_eq!(body["result"]["zoomRect"]["pixelX"], 200);
    assert_eq!(body["result"]["zoomRect"]["pixelY"], 150);
    assert_eq!(body["result"]["zoomRect"]["pixelWidth"], 800);
    assert_eq!(body["result"]["zoomRect"]["pixelHeight"], 600);
}

#[test]
fn typed_approval_builds_gx_chat_core_command_and_reason_display_with_hidden_markers() {
    let long_cmd = format!(
        "line1\nline2\nline3\nline4\nline5\nline6\n{}\n\u{202E}echo ok && rm -rf ~/x",
        "echo padding; ".repeat(25)
    );
    let target = build_typed_approval_target(
        "p1",
        "s1",
        "Bash".into(),
        Some(long_cmd.clone()),
        Some("tu-1".into()),
        Some("Runs \u{200B}tests".into()),
        None,
        None,
    );
    // Raw summary stays untouched for /api/answerSessionChatPrompt prompt binding.
    assert_eq!(target.summary.as_deref(), Some(long_cmd.as_str()));

    let cmd_disp = target.command_display.expect("commandDisplay");
    assert!(cmd_disp.has_hidden);
    assert!(cmd_disp.hidden_count >= 1);
    assert!(
        cmd_disp.compact.is_some(),
        "long multi-line command must produce compact start+gap+end spans"
    );
    let compact_joined: String = cmd_disp
        .compact
        .as_ref()
        .unwrap()
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        compact_joined.contains("rm -rf ~/x"),
        "compact view must expose real trailing command end: {compact_joined}"
    );
    assert!(
        cmd_disp
            .full
            .iter()
            .any(|s| s.kind == "marker" && s.text.contains("U+202E")),
        "full spans must mark bidi override RLO"
    );

    let reason_disp = target.reason_display.expect("reasonDisplay");
    assert!(reason_disp.has_hidden);
    assert!(reason_disp
        .full
        .iter()
        .any(|s| s.kind == "marker" && s.text.contains("U+200B")));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn snapshot_fails_closed_on_recycled_window_and_never_inherits_old_bundle() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    if std::env::var_os("GX_TEST_RECYCLED_SNAP_CHILD").is_none() {
        let stub = temp.path().join("fake-screen-recycled");
        std::fs::write(
            &stub,
            r#"#!/usr/bin/python3
import json, sys
args = sys.argv[1:]
win77_other = {
    "id": 77, "displayId": 1, "appName": "Mail", "bundleId": "com.apple.mail",
    "title": "Secret Inbox", "pid": 999,
    "bounds": {"x": 100.0, "y": 100.0, "width": 800.0, "height": 600.0},
    "onScreen": True, "active": True, "protected": False
}
win88_toctou_list = {
    "id": 88, "displayId": 1, "appName": "TextEdit", "bundleId": "com.apple.TextEdit",
    "title": "Waiting", "pid": 500,
    "bounds": {"x": 100.0, "y": 100.0, "width": 600.0, "height": 400.0},
    "onScreen": True, "active": True, "protected": False
}
win88_toctou_shot = {
    "id": 88, "displayId": 1, "appName": "Notes", "bundleId": "com.apple.Notes",
    "title": "Private", "pid": 777,
    "bounds": {"x": 100.0, "y": 100.0, "width": 600.0, "height": 400.0},
    "onScreen": True, "active": True, "protected": False
}
win200_nobundle = {
    "id": 200, "displayId": 1, "appName": "CustomTool", "bundleId": None,
    "title": "Prompt", "pid": 600,
    "bounds": {"x": 100.0, "y": 100.0, "width": 600.0, "height": 400.0},
    "onScreen": True, "active": True, "protected": False
}
if "--list-windows" in args:
    print(json.dumps({"ok": True, "windowCaptureSupported": True, "windows": [win77_other, win88_toctou_list, win200_nobundle]}))
elif any(a == "--snapshot-window=77" for a in args):
    print(json.dumps({
        "ok": True, "scope": "window", "width": 800, "height": 600, "bytes": 8,
        "capturedAtMs": 1800000000000, "displayId": 1,
        "displayBounds": {"x": 0.0, "y": 0.0, "width": 1600.0, "height": 1200.0},
        "window": win77_other, "pngBase64": "LEAKED_MAIL_PNG"
    }))
elif any(a == "--snapshot-window=88" for a in args):
    print(json.dumps({
        "ok": True, "scope": "window", "width": 600, "height": 400, "bytes": 8,
        "capturedAtMs": 1800000000001, "displayId": 1,
        "displayBounds": {"x": 0.0, "y": 0.0, "width": 1600.0, "height": 1200.0},
        "window": win88_toctou_shot, "pngBase64": "LEAKED_NOTES_PNG"
    }))
elif any(a == "--snapshot-window=200" for a in args):
    print(json.dumps({
        "ok": True, "scope": "window", "width": 600, "height": 400, "bytes": 8,
        "capturedAtMs": 1800000000002, "displayId": 1,
        "displayBounds": {"x": 0.0, "y": 0.0, "width": 1600.0, "height": 1200.0},
        "window": win200_nobundle, "pngBase64": "CUSTOM_TOOL_PNG"
    }))
else:
    print(json.dumps({"ok": False, "error": "badArgs", "message": "unexpected"}))
"#,
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .env("GHOSTEX_HOME", temp.path())
            .env("GHOSTEX_SCREEN_HELPER", &stub)
            .env("GX_TEST_RECYCLED_SNAP_CHILD", "1")
            .arg("--exact")
            .arg("remote_screen::snapshot::tests::snapshot_fails_closed_on_recycled_window_and_never_inherits_old_bundle")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "child test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    let _unlocked = crate::remote_screen::lock::set_test_locked_override(false);
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true}"#,
    )
    .unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths);
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };

    // 1. Stale push (notificationId + windowId, no pid/bundle) after cleanup or restart -> windowClosed, 0 pixels.
    let mut stale_push = Map::new();
    stale_push.insert("notificationId".into(), json!("notif-stale-77"));
    stale_push.insert("sessionId".into(), json!("sess-stale"));
    stale_push.insert("windowId".into(), json!(77));
    let (st, _, body) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r-stale".into(),
            &stale_push,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["result"]["status"], "windowClosed");
    assert!(body["result"]["pngBase64"].is_null());

    // 2. Recorded target pinned to TextEdit (pid 500) when window 77 now belongs to Mail (pid 999) -> windowClosed.
    screen_target::record_target(
        "notif-recycled-77",
        "sess-recycled",
        screen_target::ScreenTarget {
            reason: screen_target::REASON_WAITING_WINDOW.into(),
            window_id: Some(77),
            display_id: Some(1),
            app_name: Some("TextEdit".into()),
            bundle_id: Some("com.apple.TextEdit".into()),
            pid: Some(500),
            verified: true,
            mode: Some("windowOnly".into()),
            has_typed_approval: false,
        },
    );
    let mut recycled = Map::new();
    recycled.insert("notificationId".into(), json!("notif-recycled-77"));
    recycled.insert("windowId".into(), json!(77));
    let (_, _, body_m) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r-recycled".into(),
            &recycled,
        )
        .await,
    )
    .await;
    assert_eq!(body_m["result"]["status"], "windowClosed");
    assert!(body_m["result"]["pngBase64"].is_null());

    // 3. Post-capture TOCTOU: verify_window saw TextEdit (88, pid 500), capture saw Notes (pid 777) -> windowClosed, PNG discarded.
    screen_target::record_target(
        "notif-toctou-88",
        "sess-toctou",
        screen_target::ScreenTarget {
            reason: screen_target::REASON_WAITING_WINDOW.into(),
            window_id: Some(88),
            display_id: Some(1),
            app_name: Some("TextEdit".into()),
            bundle_id: Some("com.apple.TextEdit".into()),
            pid: Some(500),
            verified: true,
            mode: Some("windowOnly".into()),
            has_typed_approval: false,
        },
    );
    let mut toctou = Map::new();
    toctou.insert("notificationId".into(), json!("notif-toctou-88"));
    toctou.insert("windowId".into(), json!(88));
    let (_, _, body_t) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r-toctou".into(),
            &toctou,
        )
        .await,
    )
    .await;
    assert_eq!(body_t["result"]["status"], "windowClosed");
    assert!(body_t["result"]["pngBase64"].is_null());

    // 4. Choosing Window 200 (bundleId=None, pid=600) while notificationId still points at Window 77 (com.apple.TextEdit)
    //    never inherits TextEdit's bundle_id onto Window 200.
    screen_target::record_target(
        "notif-win-a",
        "sess-picker",
        screen_target::ScreenTarget {
            reason: screen_target::REASON_WAITING_WINDOW.into(),
            window_id: Some(77),
            display_id: Some(1),
            app_name: Some("TextEdit".into()),
            bundle_id: Some("com.apple.TextEdit".into()),
            pid: Some(500),
            verified: true,
            mode: Some("windowOnly".into()),
            has_typed_approval: false,
        },
    );
    let mut pick_b = Map::new();
    pick_b.insert("notificationId".into(), json!("notif-win-a"));
    pick_b.insert("windowId".into(), json!(200));
    pick_b.insert("expectedPid".into(), json!(600));
    let (_, _, body_b) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r-pick-b".into(),
            &pick_b,
        )
        .await,
    )
    .await;
    assert_eq!(body_b["result"]["status"], "ok");
    assert_eq!(body_b["result"]["pngBase64"], "CUSTOM_TOOL_PNG");

    // 5. Same unified rule on /api/remoteScreenStart: stale notificationId + windowId fails closed with 404 remoteScreenWindowClosed.
    let start_body_req = json!({
        "params": {
            "notificationId": "notif-stale-77",
            "windowId": 77,
        }
    });
    let start_err = super::super::endpoint::handle_remote_screen_http(
        &state,
        &owner,
        super::super::endpoint::REMOTE_SCREEN_START_ENDPOINT.into(),
        "r-start-stale".into(),
        &start_body_req,
    )
    .await;
    let (start_st, _, start_body) = read_body_json(start_err).await;
    assert_eq!(start_st, StatusCode::NOT_FOUND);
    assert_eq!(start_body["error"], "remoteScreenWindowClosed");

    // 6. Same unified rule on /api/remoteScreenWindows: mismatched expectedPid/bundleId fails closed with 404 remoteScreenWindowClosed.
    let mut win_switch = Map::new();
    win_switch.insert("windowId".into(), json!(77));
    win_switch.insert("expectedPid".into(), json!(500));
    win_switch.insert("expectedBundleId".into(), json!("com.apple.TextEdit"));
    let (win_st, _, win_body) = read_body_json(
        windows::handle_windows_http(
            &state,
            &owner,
            windows::REMOTE_SCREEN_WINDOWS_ENDPOINT.into(),
            "r-win-mismatch".into(),
            &win_switch,
        )
        .await,
    )
    .await;
    assert_eq!(win_st, StatusCode::NOT_FOUND);
    assert_eq!(win_body["error"], "remoteScreenWindowClosed");

    screen_target::clear_for_session("sess-recycled");
    screen_target::clear_for_session("sess-toctou");
    screen_target::clear_for_session("sess-picker");
}

#[tokio::test]
async fn stale_notification_tap_answers_closed_without_erasing_live_sibling_window_tie() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    let _unlocked = crate::remote_screen::lock::set_test_locked_override(false);
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true}"#,
    )
    .unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };
    let live_target = screen_target::ScreenTarget {
        reason: screen_target::REASON_WAITING_WINDOW.into(),
        window_id: Some(501),
        display_id: Some(1),
        app_name: Some("Safari".into()),
        bundle_id: Some("com.apple.Safari".into()),
        pid: Some(700),
        verified: true,
        mode: Some("windowOnly".into()),
        has_typed_approval: false,
    };
    screen_target::record_target_with_tag(
        "notif-live-501",
        "sess-live-501",
        Some("Q2".into()),
        live_target,
    );

    // 1. Stale snapshot tap answers windowClosed without touching the live sibling tie on 501.
    let mut stale_snap = Map::new();
    stale_snap.insert("notificationId".into(), json!("notif-old-settled-501"));
    stale_snap.insert("windowId".into(), json!(501));
    let (_, _, snap_body) = read_body_json(
        handle_snapshot_http(
            &state,
            &owner,
            REMOTE_SCREEN_SNAPSHOT_ENDPOINT.into(),
            "r-n1-snap".into(),
            &stale_snap,
        )
        .await,
    )
    .await;
    assert_eq!(snap_body["result"]["status"], "windowClosed");
    assert_eq!(
        screen_target::target_for_notification("notif-live-501").and_then(|t| t.window_id),
        Some(501),
        "stale snapshot tap must not erase another open to-do's tie on window 501"
    );

    // 2. Stale /api/remoteScreenWindows switch answers 404 without touching live tie on 501.
    let mut stale_win = Map::new();
    stale_win.insert("notificationId".into(), json!("notif-old-settled-501"));
    stale_win.insert("windowId".into(), json!(501));
    let (win_st, _, win_body) = read_body_json(
        windows::handle_windows_http(
            &state,
            &owner,
            windows::REMOTE_SCREEN_WINDOWS_ENDPOINT.into(),
            "r-n1-win".into(),
            &stale_win,
        )
        .await,
    )
    .await;
    assert_eq!(win_st, StatusCode::NOT_FOUND);
    assert_eq!(win_body["error"], "remoteScreenWindowClosed");
    assert_eq!(
        screen_target::target_for_notification("notif-live-501").and_then(|t| t.window_id),
        Some(501),
        "stale window switch must not erase another open to-do's tie on window 501"
    );

    // 3. Stale /api/remoteScreenStart answers 404 without touching live tie on 501.
    let stale_start = json!({
        "params": {
            "notificationId": "notif-old-settled-501",
            "windowId": 501,
        }
    });
    let (start_st, _, start_body) = read_body_json(
        super::super::endpoint::handle_remote_screen_http(
            &state,
            &owner,
            super::super::endpoint::REMOTE_SCREEN_START_ENDPOINT.into(),
            "r-n1-start".into(),
            &stale_start,
        )
        .await,
    )
    .await;
    assert_eq!(start_st, StatusCode::NOT_FOUND);
    assert_eq!(start_body["error"], "remoteScreenWindowClosed");
    assert_eq!(
        screen_target::target_for_notification("notif-live-501").and_then(|t| t.window_id),
        Some(501),
        "stale remoteScreenStart must not erase another open to-do's tie on window 501"
    );

    screen_target::clear_for_session("sess-live-501");
}
