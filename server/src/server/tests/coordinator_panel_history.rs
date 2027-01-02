//! A change in a coordinator's Control panel counts at once and can be undone
//! (coordinators/control_history.rs), also while a suggestion of the coordinator waits.

use super::coordinator_panel_switches::Panel;
use super::*;

impl Panel {
    fn user(&self) -> String {
        self.state.auth_token.clone()
    }

    async fn read(&self) -> Value {
        self.call(&self.user(), "read", json!({}))
            .await
            .expect("read")
    }

    /// Saves as the user what `edit` makes of the draft.
    async fn save(&self, edit: impl FnOnce(&mut Value), more: Value) -> Result<Value, String> {
        let view = self.read().await;
        let mut draft = view["draft"].clone();
        edit(&mut draft);
        let mut params = json!({"revision": view["revision"], "draft": draft});
        params
            .as_object_mut()
            .expect("params")
            .extend(more.as_object().expect("params").clone());
        self.call(&self.user(), "save", params).await
    }

    async fn undo(&self, number: &Value) -> Result<Value, String> {
        self.call(&self.user(), "undo", json!({ "number": number }))
            .await
    }

    async fn propose(&self, patch: Value) {
        let me = self.agent(&self.coordinator);
        let view = self.call(&me, "show", json!({})).await.expect("show");
        let params = json!({"revision": view["revision"], "patch": patch});
        self.call(&me, "propose", params).await.expect("propose");
    }
}

fn texts(view: &Value) -> Vec<&str> {
    view["history"]
        .as_array()
        .expect("history")
        .iter()
        .map(|change| change["text"].as_str().expect("text"))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_change_of_the_user_is_listed_and_undone_by_itself() {
    let panel = Panel::new();
    let saved = panel
        .save(|draft| draft["goal"] = json!("Ship the shop"), json!({}))
        .await
        .expect("goal");
    assert_eq!(texts(&saved), ["Goal added"]);
    let saved = panel
        .save(
            |draft| {
                draft["memory"] = json!(["Deploys go out on Tuesdays"]);
                draft["config"]["workerRules"] = json!("Say what you tested");
                draft["config"]["stepLines"] = json!(false);
            },
            json!({}),
        )
        .await
        .expect("a note, a text and a switch");
    let list = texts(&saved);
    assert_eq!(list.len(), 4, "{list:?}");
    for text in [
        "Note added: Deploys go out on Tuesdays",
        "What every thread is told changed",
        "Updates in the chat turned off",
    ] {
        assert!(list.contains(&text), "{text} in {list:?}");
    }
    let history = saved["history"].as_array().expect("history");
    let mut numbers: Vec<_> = history.iter().map(|row| row["number"].as_u64()).collect();
    numbers.dedup();
    assert_eq!(numbers.len(), 4, "each has a number of its own");
    for row in history {
        assert_eq!((&row["by"], &row["canUndo"]), (&json!("you"), &json!(true)));
    }

    // The oldest goes back alone; what came after it stays.
    let goal = history.last().expect("the goal")["number"].clone();
    panel.undo(&goal).await.expect("undo");
    let view = panel.read().await;
    assert_eq!(view["draft"]["goal"], "");
    assert_eq!(
        view["draft"]["memory"],
        json!(["Deploys go out on Tuesdays"])
    );
    assert_eq!(view["draft"]["config"]["stepLines"], false);
    let row = view["history"]
        .as_array()
        .expect("history")
        .last()
        .expect("the goal")
        .clone();
    assert_eq!(
        (&row["undoneBy"], &row["canUndo"]),
        (&json!("you"), &json!(false))
    );
    assert!(panel.undo(&goal).await.is_err(), "once");

    // A switch goes back by its number too.
    let switch = view["history"]
        .as_array()
        .expect("history")
        .iter()
        .find(|row| row["text"] == "Updates in the chat turned off")
        .expect("the switch")["number"]
        .clone();
    panel.undo(&switch).await.expect("undo");
    assert!(panel.read().await["draft"]["config"]["stepLines"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_never_takes_back_what_changed_since() {
    let panel = Panel::new();
    for goal in ["First", "Second"] {
        panel
            .save(|draft| draft["goal"] = json!(goal), json!({}))
            .await
            .expect("goal");
    }
    let view = panel.read().await;
    assert_eq!(texts(&view), ["Goal changed", "Goal added"]);
    let (newest, oldest) = (&view["history"][0], &view["history"][1]);
    assert_eq!(oldest["canUndo"], false);
    assert!(panel.undo(&oldest["number"]).await.is_err());
    assert_eq!(panel.read().await["draft"]["goal"], "Second");

    // The user's change is not the coordinator's to take back.
    let me = panel.agent(&panel.coordinator);
    let number = json!({"number": newest["number"]});
    assert!(panel.call(&me, "undo", number).await.is_err());

    panel.undo(&newest["number"]).await.expect("undo");
    let view = panel.read().await;
    assert_eq!(view["draft"]["goal"], "First");
    assert_eq!(
        view["history"][1]["canUndo"], true,
        "its own turn comes again"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn using_settings_for_everything_is_one_change() {
    let panel = Panel::new();
    panel
        .save(
            |draft| {
                draft["config"]["extraRules"] = json!("Photos go to the shop's folder");
                draft["config"]["stepLines"] = json!(false);
            },
            json!({}),
        )
        .await
        .expect("save");
    let saved = panel
        .save(
            |draft| {
                draft["config"]["extraRules"] = Value::Null;
                draft["config"]["stepLines"] = Value::Null;
            },
            json!({"together": "settings"}),
        )
        .await
        .expect("use settings");
    assert_eq!(saved["history"].as_array().expect("history").len(), 3);
    assert_eq!(
        saved["history"][0]["text"],
        "Everything as in Settings again"
    );
    panel
        .undo(&saved["history"][0]["number"])
        .await
        .expect("undo");
    let config = panel.read().await["draft"]["config"].clone();
    assert_eq!(config["extraRules"], "Photos go to the shop's folder");
    assert_eq!(config["stepLines"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_waits_while_the_user_changes_something_else() {
    let panel = Panel::new();
    panel
        .propose(json!({"goal": "Ship it by Friday", "config": {"workItems": false}}))
        .await;
    let view = panel.read().await;
    let waiting = view["pending"].clone();
    let told: Vec<_> = waiting["changes"]
        .as_array()
        .expect("what it would change")
        .iter()
        .map(|change| (change["text"].as_str(), change["page"].as_str()))
        .collect();
    assert_eq!(
        told,
        [
            (Some("Goal added"), Some("overview")),
            (Some("Work items turned off"), Some("playbook")),
        ]
    );
    assert_eq!(waiting["changes"][0]["words"], "Ship it by Friday");

    // The user's own change is saved beside it, and it stays usable on top.
    let saved = panel
        .save(
            |draft| draft["instructions"] = json!("Branch from main"),
            json!({}),
        )
        .await
        .expect("the user's own change");
    assert_eq!(saved["pending"]["id"], waiting["id"]);
    assert_eq!(saved["pending"]["revision"], saved["revision"]);
    assert_eq!(
        saved["pending"]["draft"]["instructions"],
        "Branch from main"
    );

    let wrong = json!({
        "revision": saved["revision"],
        "proposalId": "another",
        "draft": saved["pending"]["draft"],
    });
    let refused = panel.call(&panel.user(), "save", wrong).await;
    assert_eq!(
        refused.expect_err("another one"),
        "The suggestion changed. Look at it again."
    );
    let used = panel
        .call(
            &panel.user(),
            "save",
            json!({
                "revision": saved["revision"],
                "proposalId": waiting["id"],
                "draft": saved["pending"]["draft"],
            }),
        )
        .await
        .expect("use it");
    assert!(used["pending"]["id"].is_null());
    assert_eq!(used["draft"]["goal"], "Ship it by Friday");
    assert_eq!(used["draft"]["instructions"], "Branch from main");
    assert_eq!(used["draft"]["config"]["workItems"], false);
    let goal = used["history"]
        .as_array()
        .expect("history")
        .iter()
        .find(|row| row["text"] == "Goal added")
        .expect("the goal")
        .clone();
    assert_eq!(goal["suggested"], true);
    panel.undo(&goal["number"]).await.expect("undo");
    assert_eq!(panel.read().await["draft"]["goal"], "");
}

/// The switch rewrites the suggestion that waits; the note after it puts it on top once more.
#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_stays_usable_after_a_switch_and_a_note() {
    let panel = Panel::new();
    panel.propose(json!({"goal": "Ship it by Friday"})).await;
    let id = panel.read().await["pending"]["id"].clone();
    panel
        .set(&panel.user(), "work-items", "off")
        .await
        .expect("the switch");
    let saved = panel
        .save(
            |draft| draft["memory"] = json!(["Deploys on Tuesdays"]),
            json!({}),
        )
        .await
        .expect("the note");
    assert_eq!(saved["pending"]["id"], id);
    assert_eq!(saved["pending"]["revision"], saved["revision"]);

    // Still one at a time, also after those changes.
    let another = json!({
        "revision": saved["revision"],
        "patch": {"goal": "Ship it today"},
    });
    let me = panel.agent(&panel.coordinator);
    let second = panel.call(&me, "propose", another).await;
    assert_eq!(
        second.expect_err("a second one"),
        "A change already awaits review in the control panel."
    );

    let used = panel
        .call(
            &panel.user(),
            "save",
            json!({
                "revision": saved["revision"],
                "proposalId": id,
                "draft": saved["pending"]["draft"],
            }),
        )
        .await
        .expect("use it");
    assert_eq!(used["draft"]["goal"], "Ship it by Friday");
    assert_eq!(used["draft"]["memory"], json!(["Deploys on Tuesdays"]));
    assert_eq!(used["draft"]["config"]["workItems"], false);
}

/// When usage runs low is several choices in one: a suggestion changes only its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_for_low_usage_leaves_the_users_other_choices() {
    let panel = Panel::new();
    panel
        .propose(json!({"config": {"lowUsage": {"choice": "ask"}}}))
        .await;
    let waiting = panel.read().await["pending"]["changes"].clone();
    assert_eq!(
        waiting[0]["from"]["config"]["lowUsage"]["choice"],
        Value::Null
    );
    assert_eq!(waiting[0]["to"]["config"]["lowUsage"]["choice"], "ask");
    let saved = panel
        .save(
            |draft| draft["config"]["lowUsage"]["carryOn"] = json!(false),
            json!({}),
        )
        .await
        .expect("the user's own choice");
    let low = &saved["pending"]["draft"]["config"]["lowUsage"];
    assert_eq!(low["choice"], "ask");
    assert_eq!(low["carryOn"], false);
}

/// The user changes another part of the very row the suggestion changes: both stay.
#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_leaves_the_rest_of_its_row_as_the_user_has_it() {
    let panel = Panel::new();
    let kind = json!({"id": "release", "name": "Releases", "when": "A release", "only": true, "models": []});
    let saved = panel
        .save(|draft| draft["config"]["work"] = json!([kind]), json!({}))
        .await
        .expect("the kind of work");
    let mut work = saved["draft"]["config"]["work"].clone();
    work[0]["name"] = json!("Releases and notes");
    panel.propose(json!({"config": {"work": work}})).await;
    let saved = panel
        .save(
            |draft| draft["config"]["work"][0]["when"] = json!("A release or a hotfix"),
            json!({}),
        )
        .await
        .expect("another part of it");
    let row = &saved["pending"]["draft"]["config"]["work"][0];
    assert_eq!(row["name"], "Releases and notes");
    assert_eq!(row["when"], "A release or a hotfix");
}

/// A rule the coordinator heard is none until the user keeps it, here or on its card.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_the_user_keeps_on_its_card_is_listed_and_undone() {
    let panel = Panel::new();
    let coordinator = (panel.project().to_string(), panel.coordinator.clone());
    for shared in [false, true] {
        let me = panel.agent(&panel.coordinator);
        let params = json!({"when": "always", "text": "Run the tests first", "shared": shared});
        let added = panel.call(&me, "ruleAdd", params).await.expect("the rule");
        assert_eq!(added["needsConfirm"], true);
        let heard = panel.read().await;
        let before = texts(&heard).len();
        let tag = added["confirmTag"].as_str().expect("its card").to_string();
        let db = crate::storage::open_gxserver_database(&panel.state.paths).expect("db");
        let kept = crate::coordinators::standing_rules::handle_confirm_answer(
            &db,
            &coordinator,
            &tag,
            "answered",
            "Confirm rule",
            "",
            true,
        );
        drop(db);
        assert!(kept.is_some_and(|(_, active)| active));
        let view = panel.read().await;
        assert_eq!(texts(&view).len(), before + 1);
        assert_eq!(texts(&view)[0], "Rule added: Run the tests first");
        panel
            .undo(&view["history"][0]["number"])
            .await
            .expect("undo");
        let list = if shared {
            "sharedStandingRules"
        } else {
            "standingRules"
        };
        assert_eq!(panel.read().await["draft"][list], json!([]));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_the_user_did_themselves_is_gone() {
    let panel = Panel::new();
    panel.propose(json!({"goal": "Ship it by Friday"})).await;
    let saved = panel
        .save(
            |draft| draft["goal"] = json!("Ship it by Friday"),
            json!({}),
        )
        .await
        .expect("save");
    assert!(
        saved["pending"]["id"].is_null(),
        "nothing is left to suggest"
    );
    assert!(panel.read().await["pending"]["id"].is_null());

    // Dismissed, it is gone as well, and nothing of it was saved.
    panel.propose(json!({"goal": "Ship it today"})).await;
    let id = panel.read().await["pending"]["id"].clone();
    panel
        .call(&panel.user(), "dismiss", json!({"proposalId": id}))
        .await
        .expect("dismiss");
    let view = panel.read().await;
    assert!(view["pending"]["id"].is_null());
    assert_eq!(view["draft"]["goal"], "Ship it by Friday");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_changed_outside_the_panel_is_listed_too() {
    let panel = Panel::new();
    let params = json!({
        "projectId": panel.project(),
        "sessionId": panel.coordinator,
        "goal": "From the chat",
    });
    let request = rpc_request(
        "/api/updateCoordinator",
        &panel.user(),
        json!({ "protocolVersion": 1, "params": params }),
    );
    let response = handle_http_request(panel.state.clone(), request)
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let view = panel.read().await;
    assert_eq!(texts(&view), ["Goal added"]);
    panel
        .undo(&view["history"][0]["number"])
        .await
        .expect("undo");
    assert_eq!(panel.read().await["draft"]["goal"], "");
}

/// A coordinator that isn't started yet begins with the rules and notes of all the project's
/// coordinators: its panel gets them beside the draft, so that its start never writes them back.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_coordinator_sees_what_the_project_gives_it_outside_its_draft() {
    let panel = Panel::new();
    panel
        .save(
            |draft| {
                draft["sharedMemory"] = json!(["Deploys go out on Tuesdays"]);
                draft["sharedStandingRules"] = json!([
                    {"id": "", "when": "always", "text": "Check phone width", "confirmed": true}
                ]);
                draft["memory"] = json!(["Only this one knows"]);
            },
            json!({}),
        )
        .await
        .expect("shared rule and note");
    let view = panel
        .call(&panel.user(), "read", json!({"sessionId": ""}))
        .await
        .expect("a new coordinator's panel");
    let given = &view["projectShared"];
    assert_eq!(given["sharedMemory"], json!(["Deploys go out on Tuesdays"]));
    assert_eq!(
        given["sharedStandingRules"][0]["text"],
        json!("Check phone width")
    );
    assert!(!view["draft"]["sharedMemory"].is_array(), "{view}");
    assert!(!view["draft"]["sharedStandingRules"].is_array(), "{view}");
    assert!(panel.read().await.get("projectShared").is_none());
}
