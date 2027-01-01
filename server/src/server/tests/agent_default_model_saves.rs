//! Who may save an agent's default model through `/api/agentDefaultModelMenu` (`op: "save"`,
//! CDXC:AgentProviders 2026-12-27 in server/agent_default_model_menu.rs): the user's own computer
//! and the phones they paired, one model this computer has, for one agent. Nobody else, and
//! nothing else with it.

use super::*;
use crate::auth::{hash_device_api_token, mint_device_api_token, DeviceTokenEntry};
use crate::security::SessionRole;
use ghostex_gx_protocol::collab_component::ShareScope;

const PATH: &str = "/api/agentDefaultModelMenu";
const PANE: &str = "S1:P1:G1";

struct Computer {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
}

impl Computer {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths);
        Self { _temp: temp, state }
    }

    /// The tokens of a paired phone and of one whose pairing lapsed.
    fn phones(&self) -> (String, String) {
        let (paired, lapsed) = (mint_device_api_token(), mint_device_api_token());
        let entry = |id: &str, expires_at_ms| DeviceTokenEntry {
            device_id: Some(id.to_string()),
            expires_at_ms,
        };
        self.state.device_api_tokens.replace_entries([
            (hash_device_api_token(&paired), entry("phone", None)),
            (hash_device_api_token(&lapsed), entry("old-phone", Some(1))),
        ]);
        (paired, lapsed)
    }

    async fn call(
        &self,
        path: &str,
        token: &str,
        in_session: Option<&str>,
        params: Value,
    ) -> (StatusCode, Value) {
        let mut request = rpc_request(
            path,
            token,
            json!({ "protocolVersion": 1, "params": params }),
        );
        if let Some(session) = in_session {
            request.headers_mut().insert(
                crate::audit::CALLER_SESSION_HEADER,
                session.parse().expect("header value"),
            );
        }
        let response = handle_http_request(self.state.clone(), request)
            .await
            .expect("response");
        (response.status(), response_json(response).await)
    }

    /// Two models the sheet offers for `agent`, by the row key a tap sends.
    async fn rows(&self, token: &str, agent: &str) -> Vec<String> {
        let (status, body) = self
            .call(PATH, token, None, json!({ "op": "menu", "agent": agent }))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let rows: Vec<String> = body["result"]["menu"]["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter_map(|row| row["key"].as_str().map(str::to_string))
            .collect();
        assert!(rows.len() >= 2, "{agent}: {rows:?}");
        rows
    }

    fn saved(&self) -> (Value, Value) {
        let settings = crate::shared_settings_file::read_shared_settings(&self.state.paths)
            .unwrap_or(Value::Null);
        (
            settings["agentDefaultModels"].clone(),
            settings["agentDefaultEfforts"].clone(),
        )
    }
}

fn save(agent: &str, key: &str) -> Value {
    json!({ "op": "save", "agent": agent, "key": key })
}

#[tokio::test(flavor = "multi_thread")]
async fn your_own_devices_save_one_agents_default() {
    let computer = Computer::new();
    let (phone, _) = computer.phones();
    let owner = computer.state.security.session_tokens.mint_owner("mac");
    let app = computer.state.auth_token.clone();
    let claude = computer.rows(&phone, "claude").await;
    let codex = computer.rows(&phone, "codex").await;

    let (status, body) = computer
        .call(PATH, &phone, None, save("claude", &claude[0]))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = body["result"]["pick"]["model"].clone();
    assert_eq!(computer.saved().0, json!({ "claude": first }));

    let (status, body) = computer
        .call(PATH, &app, None, save("codex", &codex[1]))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let second = body["result"]["pick"]["model"].clone();
    assert_eq!(
        computer.saved().0,
        json!({ "claude": first, "codex": second }),
        "the other agent's pick stays"
    );

    // The effort is saved with it, and a new chat starts on both.
    let (status, body) = computer
        .call(
            PATH,
            &phone,
            None,
            json!({
                "op": "save", "agent": "claude", "model": first,
                "trait": { "id": "effort", "value": "low" },
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let settings = crate::shared_settings_file::read_shared_settings(&computer.state.paths);
    let pin = crate::agent_model_pins::resolve_launch_default(
        "claude",
        settings.as_ref().and_then(Value::as_object),
    )
    .expect("a start model");
    assert_eq!(
        (json!(pin.model), pin.effort.as_deref()),
        (first.clone(), Some("low"))
    );

    // The desktop app once it proved the owner key.
    let (status, body) = computer
        .call(PATH, &owner, None, save("claude", &claude[1]))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        computer.saved().0,
        json!({ "claude": body["result"]["pick"]["model"], "codex": second })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_saves_one() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let computer = Computer::new();
    let (phone, lapsed) = computer.phones();
    let app = computer.state.auth_token.clone();
    let key = computer.rows(&phone, "claude").await[0].clone();
    let sessions = &computer.state.security.session_tokens;
    let agent = sessions.mint_session("P1", "G1", SessionRole::Agent);
    let coordinator = sessions.mint_session("P1", "G2", SessionRole::Coordinator);
    let (status, granted) = computer
        .call(
            "/api/issueComputerGrant",
            &app,
            None,
            json!({ "serverId": "S6h", "name": "Laptop", "agentAccess": true, "rotate": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    let peer = granted["result"]["peerToken"]
        .as_str()
        .expect("a token")
        .to_string();
    let _shares = crate::collab_shim::registry::test_lock().lock().await;
    let guest = format!("gxshare_{}", "a".repeat(43));
    crate::collab_shim::registry::set(vec![ShareScope {
        share_id: "share".into(),
        project_id: "P1".into(),
        session_id: "G1".into(),
        token: guest.clone(),
        viewer_ids: vec!["visitor".into()],
        images: Vec::new(),
    }]);
    assert!(crate::collab_shim::registry::authorize_token(&guest).is_some());

    let unpaired = mint_device_api_token();
    for (who, token, in_session) in [
        ("an agent", agent.as_str(), None),
        ("a coordinator", coordinator.as_str(), None),
        ("the token file in a pane", app.as_str(), Some(PANE)),
        ("another computer's agents", peer.as_str(), None),
        ("a visitor who may only look", guest.as_str(), None),
        ("a phone that never paired", unpaired.as_str(), None),
        ("a phone whose pairing lapsed", lapsed.as_str(), None),
        ("no token", "", None),
    ] {
        let (status, body) = computer
            .call(PATH, token, in_session, save("claude", &key))
            .await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED,
            "{who}: {status} {body}"
        );
        assert_eq!(computer.saved(), (Value::Null, Value::Null), "{who}");
    }

    // A phone the user removed loses it with the pairing.
    computer.state.device_api_tokens.revoke_device("phone");
    let (status, _) = computer
        .call(PATH, &phone, None, save("claude", &key))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(computer.saved(), (Value::Null, Value::Null));
    crate::collab_shim::registry::clear();
    crate::connected_computers::tests::reset();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_this_computer_lacks_is_refused_and_so_is_every_other_way_in() {
    let computer = Computer::new();
    let (phone, _) = computer.phones();
    let level = |model: &str, effort: &str| {
        json!({
            "op": "save", "agent": "claude", "model": model,
            "trait": { "id": "effort", "value": effort },
        })
    };
    for params in [
        save("claude", "claude:no-such-model"),
        level("no-such-model", "high"),
        json!({
            "op": "save", "agent": "claude",
            "trait": { "id": "context", "value": "no-such-model" },
        }),
        save("no-such-agent", "claude:opus"),
    ] {
        let (status, body) = computer.call(PATH, &phone, None, params.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{params}: {body}");
    }
    let key = computer.rows(&phone, "claude").await[0].clone();
    let (_, body) = computer
        .call(
            PATH,
            &phone,
            None,
            json!({ "op": "pick", "agent": "claude", "key": key }),
        )
        .await;
    let model = body["result"]["pick"]["model"].as_str().expect("model");
    let (status, _) = computer
        .call(PATH, &phone, None, level(model, "no-such-effort"))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The settings route takes neither key, from a paired phone or anyone else.
    for (key, value) in [
        ("agentDefaultModels", json!({ "claude": model })),
        ("agentDefaultEfforts", json!({ "claude": "high" })),
    ] {
        let (status, body) = computer
            .call(
                "/api/dispatchRendererCommand",
                &phone,
                None,
                json!({
                    "action": "updateSettingsPatch",
                    "payload": { "patch": { key: value }, "source": "mobile:agents" },
                }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{key}: {body}");
    }
    assert_eq!(computer.saved(), (Value::Null, Value::Null));
}
