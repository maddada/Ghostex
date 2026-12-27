//! `ghostex theme save` (`/api/theme` `{ "op": "save" }`) with a connected desktop renderer, and
//! immediate error propagation when the renderer rejects an `updateSettingsPatch`.

use std::fs;

use ghostex_gx_core::{Core, RendererVerb};
use tokio::time::{timeout, Duration};

use super::*;

#[tokio::test]
async fn theme_save_dispatches_valid_saved_themes_patch_and_persists_through_renderer() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    fs::create_dir_all(&paths.app_config_dir).expect("config dir");
    let settings_path = paths.app_config_dir.join("native-sidebar-settings.json");
    fs::write(&settings_path, r#"{"sidebarTheme":"dark-2"}"#).expect("seed settings");

    let state = test_app_state(paths.clone());
    let (renderer_tx, mut renderer_rx) = state.event_hub.client_channel();
    state
        .event_hub
        .register_renderer_client("renderer-theme-save", renderer_tx)
        .await;

    let call = tokio::spawn({
        let state = state.clone();
        async move {
            let routed = route_http(
                state.clone(),
                rpc_request(
                    crate::theme::THEME_ENDPOINT,
                    &state.auth_token,
                    json!({ "params": { "op": "save", "name": "Test Profile Look" } }),
                ),
                "theme-save".to_string(),
            )
            .await;
            (
                routed.response.status(),
                response_json(routed.response).await,
            )
        }
    });

    let event = timeout(Duration::from_secs(2), renderer_rx.recv())
        .await
        .expect("renderer command timeout")
        .expect("renderer command event");
    assert_eq!(event["command"]["action"], json!("updateSettingsPatch"));
    let command_id = event["command"]["commandId"]
        .as_str()
        .expect("commandId")
        .to_string();
    let payload = event["command"]["payload"].clone();

    // Validate the exact dispatched payload through gx-core's desktop renderer parser.
    let verb =
        ghostex_gx_core::plan_renderer_command(&Core::new(), "updateSettingsPatch", &payload)
            .expect("desktop gx-core must accept savedThemes patch");
    let RendererVerb::UpdateSettingsPatch { patch, keys, .. } = verb else {
        panic!("expected UpdateSettingsPatch verb, got {verb:?}");
    };
    assert_eq!(keys, vec!["savedThemes".to_string()]);

    // Simulate the desktop app merging and persisting the patch into the isolated profile.
    let mut stored: serde_json::Map<String, Value> =
        serde_json::from_str(&fs::read_to_string(&settings_path).expect("read settings"))
            .expect("parse settings");
    for (key, value) in patch {
        stored.insert(key, value);
    }
    fs::write(
        &settings_path,
        serde_json::to_vec_pretty(&Value::Object(stored)).expect("encode settings"),
    )
    .expect("write settings");

    state
        .event_hub
        .handle_renderer_command_result(&serde_json::Map::from_iter([
            ("commandId".to_string(), json!(command_id)),
            ("ok".to_string(), json!(true)),
            (
                "result".to_string(),
                json!({ "accepted": true, "keys": ["savedThemes"], "ok": true }),
            ),
            ("type".to_string(), json!("rendererCommandResult")),
        ]))
        .await;

    let (status, body) = timeout(Duration::from_secs(2), call)
        .await
        .expect("theme save rpc timeout")
        .expect("theme save task");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["count"], json!(1), "{body}");
    assert_eq!(body["result"]["saved"]["name"], json!("Test Profile Look"));

    let persisted: Value =
        serde_json::from_str(&fs::read_to_string(&settings_path).expect("read persisted"))
            .expect("parse persisted");
    assert_eq!(persisted["savedThemes"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        persisted["savedThemes"][0]["name"],
        json!("Test Profile Look")
    );
}

#[tokio::test]
async fn save_settings_patch_surfaces_renderer_rejection_immediately() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths);
    let (renderer_tx, mut renderer_rx) = state.event_hub.client_channel();
    state
        .event_hub
        .register_renderer_client("renderer-reject", renderer_tx)
        .await;

    let call = tokio::spawn({
        let state = state.clone();
        async move {
            let routed = route_http(
                state.clone(),
                rpc_request(
                    crate::theme::THEME_ENDPOINT,
                    &state.auth_token,
                    json!({ "params": { "op": "save", "name": "Rejected Look" } }),
                ),
                "theme-save-reject".to_string(),
            )
            .await;
            (
                routed.response.status(),
                response_json(routed.response).await,
            )
        }
    });

    let event = timeout(Duration::from_secs(2), renderer_rx.recv())
        .await
        .expect("renderer command timeout")
        .expect("renderer command event");
    let command_id = event["command"]["commandId"]
        .as_str()
        .expect("commandId")
        .to_string();

    state
        .event_hub
        .handle_renderer_command_result(&serde_json::Map::from_iter([
            ("commandId".to_string(), json!(command_id)),
            ("ok".to_string(), json!(false)),
            ("error".to_string(), json!("Invalid settings patch.")),
            ("type".to_string(), json!("rendererCommandResult")),
        ]))
        .await;

    // Must fail promptly with the renderer's real rejection instead of waiting 3 seconds and
    // falsely claiming Ghostex accepted the change.
    let (status, body) = timeout(Duration::from_secs(1), call)
        .await
        .expect("rejection should not wait 3 seconds")
        .expect("theme save task");
    assert_ne!(status, StatusCode::OK, "{body}");
    assert_eq!(body["message"], json!("Invalid settings patch."), "{body}");
}
