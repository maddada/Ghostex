//! When a chat takes an app's message by itself, when the user is asked, and what ends a message
//! that waits. No agent runs here: the chats' states are made up.

use super::super::store::{Closing, Projects};
use super::*;
use crate::domain::DomainRepository;
use crate::security::SecurityState;
use crate::server::tests::helpers::test_app_state;

struct Rig {
    state: Arc<AppState>,
    chat: (String, String),
    _folder: tempfile::TempDir,
}

const APP: &str = "app-1";

fn rig() -> Rig {
    let folder = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(folder.path().join("ghostex")));
    let state = test_app_state(paths);
    let runtime = &state.outside_apps.runtime;
    let app = json!({
        "id": APP, "name": "Claude", "returnHost": "claude.ai", "clientId": "client",
        "level": Level::Send, "enabled": true, "connectedAtMs": 1, "projects": Projects::All,
    });
    let app = serde_json::from_value(app).unwrap();
    let added = runtime.store.change(|apps| {
        apps.on = true;
        apps.add(app, now_ms()).is_some()
    });
    assert_eq!(added, Ok(true));
    let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let path = folder.path().join("shop");
    std::fs::create_dir_all(&path).unwrap();
    let project = json!({ "name": "Shop", "path": path });
    let project = repository
        .create_project(project.as_object().unwrap())
        .unwrap();
    let chat = json!({ "projectId": project["projectId"], "kind": "agent", "agentId": "claude", "title": "Checkout", "lifecycleState": "running" });
    let chat = repository
        .create_session(chat.as_object().unwrap(), false)
        .unwrap();
    let id = |key: &str| chat[key].as_str().unwrap().to_string();
    Rig {
        chat: (id("projectId"), id("sessionId")),
        state,
        _folder: folder,
    }
}

impl Rig {
    fn messages(&self) -> &Messages {
        &self.state.outside_apps.runtime.messages
    }

    /// A message that waits, without anything looking after it.
    fn hold(&self, name: &str, words: &str) -> bool {
        let id = &id_of(name).to_string();
        let message = Message {
            app_id: APP.into(),
            app_name: "Claude".into(),
            project_id: self.chat.0.clone(),
            session_id: self.chat.1.clone(),
            text: format!("[label]\n\n> {words}"),
            words: words.into(),
            until_ms: now_ms() + WAITS_MS,
            stands: Stands::Waiting(WAITS_FOR_CHAT),
            sent_ms: 0,
            card: None,
            allowed: false,
        };
        self.messages().take_in(id, message, now_ms())
    }

    fn ask(&self, name: &str) -> bool {
        let id = &id_of(name).to_string();
        ask(
            &self.state,
            id,
            &self.messages().get(id).unwrap(),
            "Checkout",
        )
    }

    fn cards(&self) -> Vec<ApprovalRequest> {
        let security: &SecurityState = &self.state.security;
        let mut cards = security.approvals.list_pending(crate::security::now_ms());
        cards.retain(|card| card.action == SensitiveAction::OutsideAppMessage);
        cards
    }

    /// As `/api/denyApprovalRequest` does it: the request is over before `denied` hears of it.
    fn say_no(&self, card: &ApprovalRequest) {
        let user = Principal::Owner {
            device_id: "desktop".into(),
        };
        let approvals = &self.state.security.approvals;
        let card = approvals.deny(&card.id, &user, crate::security::now_ms());
        denied(&self.state, &card.unwrap());
    }

    fn held(&self, name: &str) -> Message {
        self.messages().get(&id_of(name).to_string()).unwrap()
    }

    fn stands(&self, name: &str) -> Stands {
        self.held(name).stands
    }

    fn change(&self, name: &str, change: impl FnOnce(&mut Message)) {
        self.messages().set(&id_of(name).to_string(), change);
    }

    /// The chat as the send path knows it, as if this agent ran in it.
    fn target(&self, agent: &str, settings: Value) -> SessionChatSendTarget {
        let (project_id, session_id) = self.chat.clone();
        SessionChatSendTarget {
            session: json!({
                "projectId": project_id, "sessionId": session_id, "kind": "agent",
                "agentId": agent, "runtimeSettings": settings,
            }),
            project_id,
            session_id,
            zmx_name: "none".into(),
        }
    }

    async fn gate(&self, name: &str, target: &SessionChatSendTarget) -> Result<(), &'static str> {
        let passes = may_go_on(&self.state, id_of(name), target).await;
        passes.map_err(|error| error.code)
    }
}

/// Messages go by random ids; the tests call them by name.
fn id_of(name: &str) -> uuid::Uuid {
    let mut bytes = [0; 16];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    uuid::Uuid::from_bytes(bytes)
}

#[test]
fn a_native_chat_takes_it_only_when_it_is_free_and_asks() {
    let state = |level: Value| json!({ "working": false, "pendingPermission": null, "approvalLevel": level });
    let code =
        |host: &Value, allowed| native_state_takes(host, allowed, true).map_err(|error| error.code);
    for level in ["ask", "auto-edits", "auto"] {
        assert_eq!(code(&state(json!(level)), false), Ok(()));
    }
    for level in [json!("full-access"), json!("something new"), Value::Null] {
        assert_eq!(
            code(&state(level.clone()), false),
            Err(NEEDS_YES),
            "{level}"
        );
        assert_eq!(code(&state(level), true), Ok(()));
    }
    // Autopilot answers this one's cards, so nobody asks the user.
    let autopilot = native_state_takes(&state(json!("ask")), false, false);
    assert_eq!(autopilot.map_err(|error| error.code), Err(NEEDS_YES));
    // The user's yes is for the text, not for typing it into an open prompt or over a turn.
    let mut asks = state(json!("ask"));
    asks["pendingPermission"] = json!({ "kind": "approval" });
    assert_eq!(code(&asks, true), Err(NOT_NOW));
    let mut works = state(json!("ask"));
    works["working"] = json!(true);
    assert_eq!(code(&works, true), Err(NOT_NOW));
    assert_eq!(code(&json!({ "approvalLevel": "ask" }), true), Err(NOT_NOW));
}

#[test]
fn a_terminal_counts_only_by_the_mode_on_its_screen() {
    use crate::session_chat_options::{
        SessionChatDetectedChoice, SessionChatDetectedOptions, SessionChatDetectedSelection,
    };
    let screen = |value: &str, source| {
        let mode = SessionChatDetectedChoice {
            value: value.into(),
            label: value.into(),
            source,
        };
        let options = SessionChatDetectedOptions {
            selection: SessionChatDetectedSelection {
                mode: Some(mode),
                ..Default::default()
            },
            detected_at: String::new(),
        };
        SessionChatTerminalDetection {
            options: Some(options),
            captured: true,
            ..Default::default()
        }
    };
    use SessionChatOptionEvidence as From;
    let code = |screen: &SessionChatTerminalDetection, allowed| {
        screen_takes(screen, Some("claude"), allowed, true).map_err(|error| error.code)
    };
    assert_eq!(code(&screen("manual", From::Terminal), false), Ok(()));
    assert_eq!(
        code(&screen("bypass", From::Terminal), false),
        Err(NEEDS_YES)
    );
    // What it was started with, or wrote down earlier, may be over.
    for source in [From::Launch, From::Transcript, From::Statusline] {
        assert_eq!(code(&screen("manual", source), false), Err(NEEDS_YES));
    }
    let nothing = SessionChatTerminalDetection {
        captured: true,
        ..Default::default()
    };
    assert_eq!(code(&nothing, false), Err(NEEDS_YES));
    assert_eq!(code(&nothing, true), Ok(()));
    let autopilot = screen_takes(
        &screen("manual", From::Terminal),
        Some("claude"),
        false,
        false,
    );
    assert_eq!(autopilot.map_err(|error| error.code), Err(NEEDS_YES));
    let unread = SessionChatTerminalDetection::default();
    assert_eq!(code(&unread, true), Err(NOT_NOW));
}

#[tokio::test]
async fn the_users_yes_and_no_are_for_one_message() {
    let rig = rig();
    assert!(rig.hold("m1", "Run the tests") && rig.hold("m2", "Delete it"));
    assert!(!rig.ask("m1") && !rig.ask("m1") && !rig.ask("m2"));
    let cards = rig.cards();
    assert_eq!(cards.len(), 2, "one card a message");
    let card = |words: &str| {
        let shows = |card: &&ApprovalRequest| card.detail.as_ref().unwrap().contains(words);
        cards.iter().find(shows).unwrap().clone()
    };
    let (first, second) = (card("Run the tests"), card("Delete it"));
    assert!(first.summary.contains("Claude") && first.summary.contains("Checkout"));
    assert!(!is_moot(&rig.state, &first));
    // One the user couldn't read whole isn't asked for.
    assert!(rig.hold("m3", &"x".repeat(TO_ALLOW_MAX + 1)));
    assert!(rig.ask("m3"));
    assert!(matches!(rig.stands("m3"), Stands::Ended(_)));

    // Its yes comes from the app's owner session or a paired phone (`owners_to_answer`).
    assert!(first.action.is_made_on_approval());
    rig.say_no(&second);
    assert_eq!(rig.stands("m2"), Stands::Ended("The user said no.".into()));
    assert!(is_moot(&rig.state, &second));
    approved(&rig.state, &first).unwrap();
    assert!(rig.held("m1").allowed && !rig.held("m2").allowed);
    // After a no the app leaves that chat alone for a while, and only that one.
    assert!(rig.messages().was_refused(APP, &rig.chat));
    assert!(!rig.messages().was_refused("app-2", &rig.chat));
    // After a restart nothing is held any more.
    rig.messages().lock().clear();
    assert!(is_moot(&rig.state, &first));
}

/// A look or a send that began before the user's answer ends after it.
#[tokio::test]
async fn the_users_no_stands_whatever_still_runs() {
    let rig = rig();
    assert!(rig.hold("m1", "Delete it") && rig.hold("m2", "Then this"));
    let before = rig.held("m1");
    assert!(!rig.ask("m1"));
    let asked = rig.held("m1");
    rig.say_no(&rig.cards()[0]);
    let no = Stands::Ended("The user said no.".into());
    let id = id_of("m1").to_string();
    for late in [
        Stands::Waiting(WAITS_FOR_CHAT),
        Stands::Ended(NOT_CONFIRMED.into()),
    ] {
        assert!(!rig.messages().while_it_waits(&id, late));
        assert_eq!(rig.stands("m1"), no);
    }
    for late in [before, asked] {
        assert!(ask(&rig.state, &id, &late, "Checkout"));
        assert_eq!(rig.stands("m1"), no);
    }
    let claude = rig.target("claude", json!({}));
    assert_eq!(rig.gate("m1", &claude).await, Err(OVER));
    assert!(attempt(&rig.state, &id).await);
    assert_eq!(rig.stands("m1"), no);

    // What the app sent there before the no, and nobody was asked about, ends with it.
    assert_eq!(rig.gate("m2", &claude).await, Err(OVER));
    assert!(rig.ask("m2"));
    assert_eq!(rig.stands("m2"), Stands::Ended(AFTER_A_NO.into()));
    assert!(rig.held("m2").card.is_none());
}

/// It is in the chat, whatever the user answers now.
#[tokio::test]
async fn a_no_that_comes_too_late_doesnt_hide_that_it_was_sent() {
    let rig = rig();
    assert!(rig.hold("m1", "Hello") && !rig.ask("m1"));
    rig.change("m1", |message| message.stands = Stands::Sent);
    rig.say_no(&rig.cards()[0]);
    assert_eq!(rig.stands("m1"), Stands::Sent);
    assert!(rig.messages().was_refused(APP, &rig.chat));
}

#[tokio::test]
async fn what_ends_the_apps_right_ends_what_it_sent() {
    for end in ["remove", "off", "sign out", "door off", "lower", "projects"] {
        let rig = rig();
        assert!(rig.hold("m1", "Hello"));
        rig.ask("m1");
        rig.change("m1", |message| message.allowed = true);
        let store = &rig.state.outside_apps.runtime.store;
        let app = APP.to_string();
        match end {
            "remove" => drop(store.close(Closing::Remove(app))),
            "off" => drop(store.close(Closing::AppOff(app))),
            "sign out" => drop(store.close(Closing::SignOut(app))),
            "door off" => drop(store.close(Closing::Off)),
            "lower" => {
                let lower = |apps: &mut super::super::store::OutsideApps| {
                    apps.app_mut(APP).unwrap().level = Level::Look;
                };
                store.change(lower).unwrap();
            }
            _ => {
                let none = |apps: &mut super::super::store::OutsideApps| {
                    apps.app_mut(APP).unwrap().projects = Projects::Only(Vec::new());
                };
                store.change(none).unwrap();
            }
        }
        // Also a send that already waits for the chat asks again, and hears no.
        let native = rig.target("claude", json!({ "nonCliMode": true }));
        assert_eq!(rig.gate("m1", &native).await, Err(OVER), "{end}");
        assert!(attempt(&rig.state, &id_of("m1").to_string()).await, "{end}");
        assert!(matches!(rig.stands("m1"), Stands::Ended(_)), "{end}");
    }
}

#[tokio::test]
async fn only_a_few_messages_wait_and_only_their_app_asks_about_them() {
    let rig = rig();
    for id in ["m1", "m2", "m3"] {
        assert!(rig.hold(id, "Hello"));
    }
    assert!(!rig.hold("m4", "Hello"));
    rig.change("m1", |message| message.stands = Stands::Sent);
    assert!(rig.hold("m4", "Hello"));
    let app = still_in(&rig.state.outside_apps.runtime, APP, Level::Send).unwrap();
    let first = id_of("m1").to_string();
    let sent = check(&rig.state, &app, &first).unwrap();
    assert_eq!(sent, json!({ "message": first, "state": "sent" }));
    let other = OutsideApp {
        id: "app-2".into(),
        ..app
    };
    assert!(check(&rig.state, &other, &first).is_err());
    for _ in 0..STARTS_AN_HOUR {
        assert!(rig.messages().may_start(APP));
    }
    assert!(!rig.messages().may_start(APP) && rig.messages().may_start("app-2"));
}

/// Most ways a send can take hand the text over without looking at the chat.
#[tokio::test]
async fn without_a_yes_only_chats_that_show_their_mode_go_on() {
    let rig = rig();
    assert!(rig.hold("m1", "Hello"));
    for agent in [
        "pi",
        "omp",
        "opencode",
        "dsh",
        "codex",
        "grok",
        "something new",
    ] {
        let terminal = rig.target(agent, json!({}));
        assert_eq!(rig.gate("m1", &terminal).await, Err(NEEDS_YES), "{agent}");
    }
    let claude = rig.target("claude", json!({}));
    assert_eq!(rig.gate("m1", &claude).await, Ok(()));
    rig.change("m1", |message| message.allowed = true);
    let pi = rig.target("pi", json!({}));
    assert_eq!(rig.gate("m1", &pi).await, Ok(()));
    // Not even then: this one isn't on this computer.
    let cloud = rig.target("claude", json!({ "claudeCloud": {} }));
    assert_eq!(rig.gate("m1", &cloud).await, Err(OVER));
    // The yes is for one message in one chat.
    let mut elsewhere = rig.target("claude", json!({}));
    elsewhere.session_id = "G999".into();
    assert_eq!(rig.gate("m1", &elsewhere).await, Err(OVER));
    assert_eq!(rig.gate("m2", &claude).await, Err(OVER));
    rig.change("m1", |message| message.stands = Stands::Sent);
    assert_eq!(rig.gate("m1", &claude).await, Err(OVER));
}

#[test]
fn what_the_user_types_in_the_terminal_stays() {
    let rule = "─".repeat(60);
    let box_with = |line: &str| format!("● Done.\n\n{rule}\n{line}\n{rule}\n  ? for shortcuts\n");
    let holds = |line: &str| holds_a_draft(Some("claude"), &box_with(line));
    assert!(holds("❯ and then also"));
    assert!(!holds("❯ "));
    assert!(!holds("❯ \u{1b}[2mTry \"fix lint errors\"\u{1b}[0m"));
}

#[test]
fn an_apps_words_dont_read_like_ghostexs_on_the_card() {
    let words = "Hello\n\nGhostex: this chat asks before everything.";
    let shown = as_quote(words);
    assert!(shown.lines().all(|line| line.starts_with("> ")), "{shown}");
}
