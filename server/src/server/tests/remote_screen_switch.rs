//! Remote screen's switch (`/api/remoteScreenSwitch`, remote_screen/switch.rs) over a real
//! connection.

use super::*;
use std::process::Command;
use tokio::{io::AsyncWriteExt as _, time::timeout};

const NAME: &str =
    "server::tests::remote_screen_switch::a_change_is_logged_when_its_caller_is_gone";
const CHILD: &str = "GX_TEST_SCREEN_SWITCH_CHILD";

/// What the security log holds of the caller on `device`: how each entry ended and its summary.
fn logged(device: &str) -> Vec<(String, String)> {
    crate::audit::live_log()
        .read_recent(50)
        .into_iter()
        .filter(|entry| entry.action == "remoteScreen.enable" && entry.actor.label.contains(device))
        .map(|entry| (entry.outcome, entry.summary))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_logged_when_its_caller_is_gone() {
    // The screen's switches are kept once per process, so it runs in one of its own.
    if std::env::var_os(CHILD).is_none() {
        let out = Command::new(std::env::current_exe().expect("test program"))
            .env(CHILD, "1")
            // Named, so turning it on doesn't download the helper.
            .env("GHOSTEX_SCREEN_HELPER", "/nonexistent/screen-helper")
            .args(["--exact", NAME, "--nocapture"])
            .output()
            .expect("run");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    for saved_before_it_left in [false, true] {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).expect("settings folder");
        let state = test_app_state_for(paths, "S3s");
        let device = format!("gone-{saved_before_it_left}");
        let token = state.security.session_tokens.mint_owner(&device);
        let (app, mut asked) = state.event_hub.client_channel();
        state.event_hub.register_renderer_client("app", app).await;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let served = state.clone();
        let router = axum::Router::new().fallback_service(tower::service_fn(move |request| {
            handle_http_request(served.clone(), request)
        }));
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let body = json!({
            "protocolVersion": 1,
            "params": { "action": "set", "on": true, "byDefault": true },
        })
        .to_string();
        let mut caller = tokio::net::TcpStream::connect(address)
            .await
            .expect("connect");
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n{}: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT,
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION,
            body.len()
        );
        caller
            .write_all(format!("{head}{body}").as_bytes())
            .await
            .expect("send");

        let command = timeout(Duration::from_secs(10), asked.recv())
            .await
            .expect("the app is asked to save")
            .expect("command");
        let save = || {
            std::fs::write(
                crate::shared_settings_file::shared_settings_path(&state.paths),
                r#"{"remoteScreenEnabled":true}"#,
            )
            .expect("save")
        };
        if saved_before_it_left {
            save();
        }
        drop(caller);
        tokio::time::sleep(Duration::from_millis(300)).await;
        if !saved_before_it_left {
            save();
        }
        state
            .event_hub
            .handle_renderer_command_result(&serde_json::Map::from_iter([
                ("type".to_string(), json!("rendererCommandResult")),
                (
                    "commandId".to_string(),
                    command["command"]["commandId"].clone(),
                ),
                ("ok".to_string(), json!(true)),
                (
                    "result".to_string(),
                    json!({ "ok": true, "accepted": true }),
                ),
            ]))
            .await;

        for _ in 0..50 {
            if !logged(&device).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let entries = logged(&device);
        assert_eq!(entries.len(), 1, "{device}: {entries:?}");
        assert_eq!(entries[0].0, "done", "{device}");
        assert!(entries[0].1.contains("by itself"), "{}", entries[0].1);
    }
}
