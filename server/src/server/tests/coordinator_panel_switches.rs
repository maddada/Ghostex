//! Who may change a coordinator's Control panel switches directly (coordinators/control_direct.rs):
//! the coordinator its own harmless ones, the user every one, nobody else.

use super::*;
use crate::security::SessionRole;

pub(super) struct Panel {
    _temp: tempfile::TempDir,
    pub(super) state: Arc<AppState>,
    project: String,
    pub(super) coordinator: String,
    other: String,
    /// A session has one token at a time: a new one ends the last.
    tokens: std::collections::HashMap<String, String>,
    /// The panel lists the process's connected computers, and one that comes or goes between
    /// reading and changing it is refused as out of date, so no other test may add one meanwhile.
    _computers: std::sync::MutexGuard<'static, ()>,
}

impl Panel {
    pub(super) fn new() -> Self {
        let computers = crate::connected_computers::tests::serial();
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).expect("db");
        let repository = crate::domain::DomainRepository::new(&db, "S7k");
        let project = repository
            .create_project(
                json!({ "name": "App", "path": temp.path() })
                    .as_object()
                    .expect("params"),
            )
            .expect("project")["projectId"]
            .as_str()
            .expect("id")
            .to_string();
        let session = |title: &str| {
            let id = repository
                .create_session(
                    json!({"agentId": "claude", "kind": "agent", "projectId": project, "title": title})
                        .as_object()
                        .expect("params"),
                    true,
                )
                .expect("session")["sessionId"]
                .as_str()
                .expect("id")
                .to_string();
            crate::coordinators::insert_coordinator(&db, &project, &id, "", "")
                .expect("coordinator");
            id
        };
        let (coordinator, other) = (session("PM"), session("Other PM"));
        drop(db);
        let tokens = [&coordinator, &other]
            .map(|session| {
                let tokens = &state.security.session_tokens;
                (
                    session.clone(),
                    tokens.mint_session(&project, session, SessionRole::Agent),
                )
            })
            .into();
        Self {
            _temp: temp,
            state,
            project,
            coordinator,
            other,
            tokens,
            _computers: computers,
        }
    }

    pub(super) fn project(&self) -> &str {
        &self.project
    }

    pub(super) fn agent(&self, session: &str) -> String {
        self.tokens[session].clone()
    }

    /// One call on the coordinator's panel; `Err` is the message the caller reads.
    pub(super) async fn call(&self, token: &str, op: &str, more: Value) -> Result<Value, String> {
        let mut params =
            json!({"projectId": self.project, "sessionId": self.coordinator, "op": op});
        params
            .as_object_mut()
            .expect("params")
            .extend(more.as_object().expect("params").clone());
        let request = rpc_request(
            "/api/coordinatorControlPanel",
            token,
            json!({ "protocolVersion": 1, "params": params }),
        );
        let response = handle_http_request(self.state.clone(), request)
            .await
            .expect("response");
        let ok = response.status() == StatusCode::OK;
        let body = response_json(response).await;
        if ok {
            Ok(body["result"].clone())
        } else {
            Err(body["message"].as_str().unwrap_or_default().to_string())
        }
    }

    pub(super) async fn set(
        &self,
        token: &str,
        setting: &str,
        value: &str,
    ) -> Result<Value, String> {
        self.call(token, "set", json!({"setting": setting, "value": value}))
            .await
    }

    /// The value and "set here" of one row of `panel show`.
    async fn shown(&self, name: &str) -> (String, bool) {
        let me = self.agent(&self.coordinator);
        let view = self.call(&me, "show", json!({})).await.expect("show");
        let row = view["settings"]
            .as_array()
            .expect("settings")
            .iter()
            .find(|row| row["name"] == name)
            .expect("a row")
            .clone();
        (
            row["value"].as_str().expect("value").to_string(),
            row["setHere"] == true,
        )
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_coordinator_changes_its_own_switches_and_the_change_is_recorded() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    assert_eq!(
        panel.shown("automatic-recovery").await,
        ("on".into(), false)
    );

    let answer = panel
        .set(&me, "automatic-recovery", "off")
        .await
        .expect("set");
    assert_eq!(
        (&answer["value"], &answer["was"]),
        (&json!("off"), &json!("on"))
    );
    assert_eq!(
        panel.shown("automatic-recovery").await,
        ("off".into(), true)
    );
    let again = panel
        .set(&me, "Automatic recovery", "off")
        .await
        .expect("set");
    assert_eq!(again["changed"], false);

    let changes = panel
        .call(&me, "changes", json!({}))
        .await
        .expect("changes")["changes"]
        .clone();
    assert_eq!(changes.as_array().expect("rows").len(), 1);
    assert_eq!(changes[0]["by"], "coordinator");
    assert_eq!(changes[0]["canUndo"], true);
    assert!(!changes[0]["at"].as_str().expect("time").is_empty());

    let undone = panel.call(&me, "undo", json!({})).await.expect("undo");
    assert_eq!(undone["value"], "on");
    assert_eq!(
        panel.shown("automatic-recovery").await,
        ("on".into(), false)
    );
    assert!(panel.call(&me, "undo", json!({})).await.is_err());

    for switch in [
        "work-items",
        "inbox-and-pages",
        "automatic-recovery",
        "cloud-subworkers",
    ] {
        for value in ["off", "on", "default"] {
            panel.set(&me, switch, value).await.expect(switch);
        }
        assert!(!panel.shown(switch).await.1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_protects_the_user_is_refused_with_where_to_change_it() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    for switch in [
        "follow-up-reminders",
        "reply-length-check",
        "keep-work-in-threads",
    ] {
        panel.set(&me, switch, "on").await.expect(switch);
        for value in ["off", "default"] {
            // Following the default already is no change, so start from the user's own On.
            panel.set(&user, switch, "off").await.expect("the user");
            panel.set(&user, switch, "on").await.expect("the user");
            let refused = panel.set(&me, switch, value).await.expect_err(switch);
            assert!(refused.contains("Control panel > Playbook"), "{refused}");
        }
        assert_eq!(panel.shown(switch).await.0, "on");
        panel.set(&user, switch, "off").await.expect("the user");
        assert_eq!(panel.shown(switch).await.0, "off");
    }
    for (setting, place) in [
        ("thread-rules", "Control panel > Models"),
        ("mode", "Control panel > Playbook"),
        ("extraRules", "Control panel > Playbook"),
        ("workerRules", "Control panel > Playbook"),
        ("standingRules", "Control panel > Memory"),
        ("requireUiApprovalBeforeMerge", "always on"),
        ("serialHealthCheckedRestarts", "always on"),
        ("autopilotDraftOnly", "always on"),
        (
            "where threads run",
            "Settings > Coordinators > Where threads run",
        ),
        ("limit-resets", "Settings > Accounts"),
        ("approvals", "Settings > Agent Permissions"),
        ("pairing", "Settings > Devices"),
        ("nonsense", "work-items"),
    ] {
        let refused = panel.set(&me, setting, "off").await.expect_err(setting);
        assert!(refused.contains(place), "{setting}: {refused}");
    }
    // A coordinator still can't apply an edit through the panel's own save.
    assert!(panel.call(&me, "save", json!({"draft": {}})).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_coordinator_itself_or_the_user_changes_a_panel() {
    let panel = Panel::new();
    let stranger = panel.agent(&panel.other);
    for op in ["set", "undo"] {
        let refused = panel
            .call(
                &stranger,
                op,
                json!({"setting": "automatic-recovery", "value": "off"}),
            )
            .await
            .expect_err(op);
        assert!(
            refused.contains("only change its own Control panel"),
            "{refused}"
        );
    }
    assert_eq!(panel.shown("automatic-recovery").await.0, "on");
    let user = panel.state.auth_token.clone();
    let answer = panel
        .set(&user, "automatic-recovery", "off")
        .await
        .expect("the user");
    assert_eq!(answer["changed"], true);
    // The user's own change is not the coordinator's to undo.
    let me = panel.agent(&panel.coordinator);
    assert!(panel.call(&me, "undo", json!({})).await.is_err());
    assert!(panel.call(&me, "undo", json!({"number": 1})).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_the_user_turned_back_stays_theirs() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    panel
        .set(&me, "automatic-recovery", "off")
        .await
        .expect("set");
    panel
        .call(&user, "undo", json!({"number": 1}))
        .await
        .expect("undo");
    let refused = panel
        .set(&me, "automatic-recovery", "off")
        .await
        .expect_err("again");
    assert!(refused.contains("The user turned"), "{refused}");
    // Neither other changes in between nor many of them open it again.
    for value in ["off", "on"].repeat(15) {
        panel
            .set(&me, "work-items", value)
            .await
            .expect("work items");
    }
    assert!(panel.set(&me, "automatic-recovery", "off").await.is_err());

    // Turning it back in the panel itself counts the same as Undo.
    panel.set(&me, "inbox-and-pages", "off").await.expect("set");
    let view = panel.call(&user, "read", json!({})).await.expect("read");
    let mut draft = view["draft"].clone();
    draft["config"]["inboxAndPages"] = Value::Null;
    panel
        .call(
            &user,
            "save",
            json!({"revision": view["revision"], "draft": draft}),
        )
        .await
        .expect("save");
    assert!(panel.set(&me, "inbox-and-pages", "off").await.is_err());
    assert_eq!(panel.shown("inbox-and-pages").await.0, "on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_direct_change_clears_the_same_proposal_and_keeps_another() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    let propose = |config: Value| {
        let (panel, me) = (&panel, &me);
        async move {
            let view = panel.call(me, "show", json!({})).await.expect("show");
            panel
                .call(
                    me,
                    "propose",
                    json!({"revision": view["revision"], "patch": {"config": config}}),
                )
                .await
                .expect("propose");
        }
    };
    let read = || async { panel.call(&user, "read", json!({})).await.expect("read") };

    propose(json!({"autoHeal": false})).await;
    let stamp = read().await["stamp"].clone();
    let answer = panel
        .set(&me, "automatic-recovery", "off")
        .await
        .expect("set");
    assert_eq!(answer["clearedProposal"], true);
    let view = read().await;
    assert!(view["pending"]["id"].is_null());
    assert_ne!(view["stamp"], stamp, "an open panel must notice");
    let live = panel.call(&user, "stamp", json!({})).await.expect("stamp");
    assert_eq!(live["stamp"], view["stamp"]);

    // One from before proposals named their fields and what they were made on, outdated by a memory
    // note since.
    panel.call(&me, "undo", json!({})).await.expect("undo");
    propose(json!({"autoHeal": false})).await;
    let db = crate::storage::open_gxserver_database(&panel.state.paths).expect("db");
    let key = format!(
        "coordinatorControl/v1/{}/{}/pending",
        panel.project, panel.coordinator
    );
    db.execute(
        "UPDATE metadata SET value = json_set(json_remove(value, '$.fields', '$.base'), '$.revision', 'old', '$.draft.memory', json('[\"x\"]')) WHERE key = ?1",
        [&key],
    )
    .expect("an older proposal");
    drop(db);
    let answer = panel
        .set(&me, "automatic-recovery", "off")
        .await
        .expect("set");
    assert_eq!(answer["clearedProposal"], true);

    // A proposal for something else stays, ready to apply on top of the direct change.
    propose(json!({"rules": [{"when": "Design", "computer": "main"}]})).await;
    panel.set(&me, "work-items", "off").await.expect("set");
    let view = read().await;
    assert_eq!(view["pending"]["revision"], view["revision"]);
    panel
        .call(
            &user,
            "save",
            json!({"revision": view["revision"], "proposalId": view["pending"]["id"], "draft": view["pending"]["draft"]}),
        )
        .await
        .expect("apply");
    let config = read().await["draft"]["config"].clone();
    assert_eq!(config["rules"][0]["when"], "Design");
    assert_eq!(config["workItems"], false);
    assert_eq!(config["autoHeal"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_chat_keeps_what_the_user_turned_back() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    panel
        .set(&me, "automatic-recovery", "off")
        .await
        .expect("set");
    panel.call(&user, "undo", json!({})).await.expect("undo");
    let db = crate::storage::open_gxserver_database(&panel.state.paths).expect("db");
    db.execute(
        "DELETE FROM coordinators WHERE sessionId = ?1",
        [&panel.other],
    )
    .expect("a chat that is no coordinator yet");
    crate::coordinators::carry_coordinator_to_restored_session(
        &db,
        &(panel.project.clone(), panel.coordinator.clone()),
        &(panel.project.clone(), panel.other.clone()),
    )
    .expect("the coordinator's next chat");
    drop(db);
    let next = panel.agent(&panel.other);
    let refused = panel
        .call(
            &next,
            "set",
            json!({"sessionId": panel.other, "setting": "automatic-recovery", "value": "off"}),
        )
        .await
        .expect_err("still the user's");
    assert!(refused.contains("The user turned"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_user_sets_back_themselves_stays_theirs() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    let setting = "work-items";
    panel.set(&me, setting, "off").await.expect("set");
    panel.set(&user, setting, "on").await.expect("the user");
    let refused = panel
        .set(&me, setting, "off")
        .await
        .expect_err("the user's own on holds");
    assert!(refused.contains("The user turned"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_history_keeps_the_newest_change() {
    let panel = Panel::new();
    let user = panel.state.auth_token.clone();
    let setting = "work-items";
    for _ in 0..22 {
        panel.set(&user, setting, "off").await.expect("set");
        panel.call(&user, "undo", json!({})).await.expect("undo");
    }
    let last = panel.set(&user, setting, "off").await.expect("set")["number"].clone();
    let next = panel.set(&user, setting, "on").await.expect("set")["number"].clone();
    assert!(
        next.as_u64() > last.as_u64(),
        "a number is never used twice"
    );
    panel
        .call(&user, "undo", json!({ "number": next }))
        .await
        .expect("the newest can always be undone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_to_follow_the_default_waits_for_just_that() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    let setting = "work-items";
    panel.set(&me, setting, "off").await.expect("set");
    let view = panel.call(&me, "show", json!({})).await.expect("show");
    panel
        .call(
            &me,
            "propose",
            json!({"revision": view["revision"], "patch": {"config": {"workItems": null}}}),
        )
        .await
        .expect("propose");
    let answer = panel.set(&user, setting, "on").await.expect("set");
    assert_ne!(
        answer["clearedProposal"], true,
        "a fixed on is not the default"
    );
    let answer = panel.set(&user, setting, "default").await.expect("set");
    assert_eq!(answer["clearedProposal"], true);
}

/// One that came from another computer brings what its project shared there (coordinator_move/).
#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_is_too_long_already_can_be_saved_but_not_grow() {
    use crate::coordinators::{self, RuleTrigger};
    let panel = Panel::new();
    let user = panel.state.auth_token.clone();
    let key = (panel.project.clone(), panel.coordinator.clone());
    {
        let db = crate::storage::open_gxserver_database(&panel.state.paths).expect("db");
        let notes: Vec<Value> = (1..=coordinators::COORDINATOR_MEMORY_MAX_NOTES + 2)
            .map(|at| json!({ "id": format!("M{at}"), "text": format!("Note {at}") }))
            .collect();
        db.execute(
            "UPDATE coordinators SET memoryJson = ?3 WHERE projectId = ?1 AND sessionId = ?2",
            [&key.0, &key.1, &json!(notes).to_string()],
        )
        .expect("notes");
        let rules: Vec<Value> = (1..=coordinators::MAX_STANDING_RULES + 2)
            .map(|at| {
                json!({
                    "id": format!("SR{at}"), "when": RuleTrigger::default(),
                    "text": format!("Rule {at}"), "confirmed": true,
                })
            })
            .collect();
        let row = format!("coordinatorStandingRules/v1/{}/{}", key.0, key.1);
        let store = json!({ "nextId": rules.len(), "rules": rules });
        coordinators::write_metadata(&db, &row, &store).expect("rules");
    }
    let read = || panel.call(&user, "read", json!({}));
    let save = |view: &Value, draft: Value| {
        let with = json!({ "revision": view["revision"], "draft": draft });
        let (panel, user) = (&panel, &user);
        async move { panel.call(user, "save", with).await }
    };

    let view = read().await.expect("read");
    let mut draft = view["draft"].clone();
    draft["goal"] = json!("Open the shop");
    let saved = save(&view, draft).await.expect("only the goal changed");
    assert_eq!(saved["draft"]["memory"], view["draft"]["memory"]);
    assert_eq!(
        saved["draft"]["standingRules"].as_array().map(Vec::len),
        Some(coordinators::MAX_STANDING_RULES + 2)
    );

    let view = read().await.expect("read");
    let mut more = view["draft"].clone();
    let notes = more["memory"].as_array_mut().expect("notes");
    notes.push(json!("One more"));
    assert!(save(&view, more).await.is_err());
    let mut more = view["draft"].clone();
    let rules = more["standingRules"].as_array_mut().expect("rules");
    let mut rule = rules[0].clone();
    rule["id"] = json!("");
    rule["text"] = json!("One more");
    rules.push(rule);
    assert!(save(&view, more).await.is_err());
}

/// Version 15.0 refuses a whole `config` that holds a key it doesn't know, and the panel of an
/// older app sends the switch back missing.
#[tokio::test(flavor = "multi_thread")]
async fn the_cloud_switch_stays_out_of_config_and_survives_a_save_without_it() {
    let panel = Panel::new();
    let me = panel.agent(&panel.coordinator);
    let user = panel.state.auth_token.clone();
    panel.set(&me, "cloud-subworkers", "on").await.expect("set");
    panel
        .set(&user, "updates-in-chat", "off")
        .await
        .expect("set");
    let stored = || {
        let db = crate::storage::open_gxserver_database(&panel.state.paths).expect("db");
        let row: String = db
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                [format!(
                    "coordinatorControl/v1/{}/{}",
                    panel.project, panel.coordinator
                )],
                |row| row.get(0),
            )
            .expect("row");
        serde_json::from_str::<Value>(&row).expect("json")
    };
    assert_eq!(stored()["cloudSubworkers"], true);
    assert_eq!(stored()["stepLines"], false);
    for key in ["cloudSubworkers", "stepLines"] {
        assert!(stored()["config"].get(key).is_none(), "{key}");
    }

    let view = panel.call(&user, "read", json!({})).await.expect("read");
    let mut draft = view["draft"].clone();
    draft["config"]
        .as_object_mut()
        .expect("config")
        .remove("cloudSubworkers");
    let with = json!({ "revision": view["revision"], "draft": draft });
    panel.call(&user, "save", with).await.expect("save");
    assert_eq!(panel.shown("cloud-subworkers").await, ("on".into(), true));
}

#[tokio::test]
async fn a_missing_rule_allows_the_default_but_an_unreadable_panel_stops_a_start() {
    let panel = Panel::new();
    let caller = crate::security::Principal::Session {
        project_id: panel.project.clone(),
        session_id: panel.coordinator.clone(),
        role: SessionRole::Coordinator,
    };
    let body = json!({"params":{"startCheck":{"ownRule":"always"}}});
    let check = || crate::free_computers::check_create(&panel.state, &caller, &body);
    assert_eq!(check(), None);
    let db = crate::storage::open_gxserver_database(&panel.state.paths).unwrap();
    let key = format!(
        "coordinatorControl/v1/{}/{}",
        panel.project, panel.coordinator
    );
    let save = |value: Value| {
        db.execute(
            "INSERT OR REPLACE INTO metadata(key, value, updatedAt) VALUES (?1, ?2, '')",
            rusqlite::params![key, value.to_string()],
        )
        .unwrap();
    };
    save(
        json!({"ownRows":{"computerRules":{ (panel.state.metadata.server_id.clone()):{"rule":"never"} }}}),
    );
    assert!(check().is_some());
    save(json!({"ownRows":{"computerRules":false}}));
    assert_eq!(
        check().as_deref(),
        Some(crate::free_computers::RULES_UNAVAILABLE)
    );
}
