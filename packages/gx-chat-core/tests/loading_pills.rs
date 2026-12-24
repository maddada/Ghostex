//! What the pills bar above the chat box shows while a chat loads: only what is known to be true
//! (CDXC:SessionChat 2026-12-24 in `extras/saved_copy.rs`). Each test stops at one loading moment
//! (nothing read, a light read, a saved copy, another agent session, a reconnect) and then lets
//! Ghostex answer, so a pill that waits is also shown to come.

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatFrame, Effect, Event, RpcOutcome, StartConfig,
};
use serde_json::{json, Value};

fn context() -> ChatContext {
    ChatContext {
        now_ms: 1_798_070_400_000.0,
        ..Default::default()
    }
}

fn drive(core: &mut ChatCore, event: Event) {
    let mut pending = core.handle(event, context());
    while let Some(effect) = pending.pop() {
        let keys = match effect {
            Effect::ReadStorage { key } => vec![key],
            Effect::ReadStorageBatch { keys } => keys,
            _ => continue,
        };
        for key in keys {
            pending.extend(core.handle(Event::StorageLoaded { key, value: None }, context()));
        }
    }
}

/// A chat opened as the apps open one whose computer is already connected (a light seed).
fn open(light: bool, saved: Option<Value>, presentation: Option<Value>) -> ChatCore {
    let mut core = ChatCore::new();
    drive(
        &mut core,
        Event::Start(Box::new(StartConfig {
            project_id: "project-1".into(),
            session_id: "session-1".into(),
            initial_snapshot: saved,
            initial_presentation: presentation,
            light_seed: light,
            ..Default::default()
        })),
    );
    drive(&mut core, Event::ComposerBootRead(Box::default()));
    core
}

fn with(mut base: Value, more: Value) -> Value {
    for (key, value) in more.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

/// The fields a frame and a read share.
fn chat(native: bool, more: Value) -> Value {
    with(
        json!({
            "projectId": "project-1", "sessionId": "session-1", "serverId": "server-1",
            "protocolVersion": 1, "epoch": 1, "seq": 5, "status": "ready", "agent": "claude",
            "agentSessionId": "agent-1", "nonCliMode": native, "switchToNativeQueued": false,
            "messages": [{"id": "m1", "role": "user", "source": "transcript",
                "blocks": [{"type": "text", "text": "Hello"}]}],
            "hasMore": false, "beforeOffset": 0,
        }),
        more,
    )
}

/// What only a read carries.
fn read(native: bool, more: Value) -> Value {
    with(
        chat(native, more),
        json!({
            "nativeModeSwitchCapable": true, "nativeDefaultForAgent": true,
            "nativeSwitchDismissed": false, "preferredChatFirst": true,
            "isCoordinatorThread": false,
        }),
    )
}

fn seed(core: &mut ChatCore, result: Value) {
    let request_id = core.state().messages.reads[0].request_id;
    drive(
        core,
        Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok { result }),
        },
    );
}

fn snapshot(core: &mut ChatCore, frame: Value) {
    drive(
        core,
        Event::Frame(Box::new(ChatFrame::Snapshot(Box::new(
            serde_json::from_value(frame).unwrap(),
        )))),
    );
}

fn state_frame(core: &mut ChatCore, frame: Value) {
    drive(
        core,
        Event::Frame(Box::new(ChatFrame::State(Box::new(
            serde_json::from_value(frame).unwrap(),
        )))),
    );
}

fn switch_chip(core: &ChatCore) -> bool {
    core.document()
        .native_switch
        .as_ref()
        .is_some_and(|offer| offer.show_chip)
}

fn pills(core: &ChatCore) -> Vec<String> {
    let mut ids: Vec<String> = core
        .document()
        .chat_pills
        .iter()
        .map(|pill| pill.id.clone())
        .collect();
    ids.sort();
    ids
}

fn document(core: &ChatCore) -> Value {
    serde_json::to_value(core.document()).unwrap()
}

#[test]
fn a_loading_native_chat_never_offers_switch_to_native() {
    for light in [true, false] {
        let mut core = open(light, None, None);
        assert!(core.document().native_switch.is_none(), "nothing read yet");
        seed(&mut core, read(true, json!({})));
        assert!(core.document().native_switch.is_none(), "light: {light}");
        assert!(core.state().session.is_native());
        snapshot(&mut core, chat(true, json!({"seq": 6})));
        assert!(core.document().native_switch.is_none(), "light: {light}");
    }
}

#[test]
fn a_loading_terminal_chat_offers_it_with_the_first_read() {
    for agent in ["claude", "codex"] {
        for light in [true, false] {
            let mut core = open(light, None, None);
            assert!(!switch_chip(&core));
            seed(&mut core, read(false, json!({"agent": agent})));
            assert!(switch_chip(&core), "{agent}, light: {light}");
        }
    }
}

#[test]
fn a_read_outrun_by_the_snapshot_keeps_the_chat_native() {
    // The read names an agent session the snapshot did not, which used to reset the mode.
    let mut core = open(false, None, None);
    snapshot(&mut core, chat(true, json!({"seq": 6})));
    seed(
        &mut core,
        read(true, json!({"agentSessionId": "agent-2", "seq": 5})),
    );
    assert!(core.state().session.is_native());
    assert!(core.document().native_switch.is_none());
}

#[test]
fn a_new_agent_session_keeps_the_mode_and_another_agent_leaves_it_unknown() {
    use ghostex_gx_chat_core::extras::native_switch::project;
    use ghostex_gx_chat_core::session::apply::{apply_agent_identity, AgentIdentity};
    let identity = |agent: &str, session: &str| AgentIdentity {
        agent: Some(agent.into()),
        agent_session_id: Some(session.into()),
        ..Default::default()
    };
    let mut core = open(false, None, None);
    seed(&mut core, read(true, json!({})));
    let mut state = core.state().clone();
    // A compaction or a fresh start.
    apply_agent_identity(&mut state, &identity("claude", "agent-2"));
    assert_eq!(state.session.non_cli_mode, Some(true));
    assert!(project(&state).is_none());

    apply_agent_identity(&mut state, &identity("codex", "agent-3"));
    assert_eq!(state.session.non_cli_mode, None);
    assert!(project(&state).is_none());
}

#[test]
fn every_unknown_fact_of_the_offer_hides_the_chip() {
    for fact in [
        "nonCliMode",
        "nativeModeSwitchCapable",
        "nativeSwitchDismissed",
        "preferredChatFirst",
        "isCoordinatorThread",
    ] {
        let mut result = read(false, json!({}));
        result.as_object_mut().unwrap().remove(fact);
        let mut core = open(true, None, None);
        seed(&mut core, result);
        assert!(!switch_chip(&core), "{fact} unknown");
    }
}

#[test]
fn a_reconnect_keeps_what_was_known_and_takes_the_new_mode() {
    let mut core = open(true, None, None);
    seed(&mut core, read(false, json!({})));
    snapshot(&mut core, chat(false, json!({"seq": 6})));
    assert!(switch_chip(&core));
    drive(
        &mut core,
        Event::Connection(serde_json::from_value(json!("lost")).unwrap()),
    );
    assert!(switch_chip(&core), "it was true when the link dropped");
    drive(
        &mut core,
        Event::Connection(serde_json::from_value(json!("resubscribed")).unwrap()),
    );
    // Switched on another device meanwhile.
    snapshot(&mut core, chat(true, json!({"epoch": 2, "seq": 1})));
    assert!(!switch_chip(&core));
}

/// Everything the saved copy can say about work that was going on.
fn busy() -> Value {
    json!({
        "agentTasks": {"tasks": [{"id": "1", "subject": "Fix it", "status": "in_progress"}]},
        "agentFleet": {"agents": [{"id": "a", "name": "Explore", "status": "running", "running": true}]},
        "autopilot": {"on": true, "covered": true},
        "collab": {"available": true, "shared": true, "viewers": []},
        "sideChats": {"rows": [{"projectId": "project-1", "sessionId": "side-1", "title": "Side", "state": "working"}]},
        "coordinatorThreads": {"rows": [], "total": 0, "revision": 1,
            "v2Upgrade": {"eligible": true, "idle": true}},
    })
}

#[test]
fn a_saved_copy_shows_no_pill_that_may_have_ended_and_the_answer_brings_them() {
    let mut saved = chat(false, busy());
    saved["nativeModeSwitchCapable"] = json!(true);
    saved["preferredChatFirst"] = json!(true);
    saved["nativeSwitchDismissed"] = json!(false);
    saved["isCoordinatorThread"] = json!(false);
    let mut core = open(true, Some(saved), None);
    assert_eq!(core.state().messages.list.len(), 1, "the copy is drawn");
    assert_eq!(pills(&core), Vec::<String>::new());
    assert!(core.document().native_switch.is_none());
    let shown = document(&core);
    assert_eq!(shown["openQuestions"]["pillCount"], 0);
    assert_eq!(shown["coordinatorV2"], Value::Null);
    assert_eq!(shown["compactHint"], Value::Null);

    snapshot(&mut core, chat(false, with(busy(), json!({"seq": 9}))));
    let live = pills(&core);
    println!("{live:?}");
    assert!(live.contains(&"autopilot".to_string()), "{live:?}");
    assert!(live.len() >= 2, "{live:?}");
    assert_eq!(document(&core)["coordinatorV2"]["eligible"], true);
    assert!(!switch_chip(&core), "the read has not said it can switch");
    seed(&mut core, read(false, json!({"seq": 9})));
    assert!(switch_chip(&core));
}

#[test]
fn the_first_read_brings_the_offer_to_a_chat_still_drawn_from_its_copy() {
    let mut core = open(true, Some(chat(false, json!({}))), None);
    assert!(!switch_chip(&core));
    seed(&mut core, read(false, json!({"seq": 9})));
    assert!(switch_chip(&core), "the read is live");
    let mut core = open(true, Some(chat(false, json!({}))), None);
    seed(&mut core, read(true, json!({"seq": 9})));
    assert!(
        !switch_chip(&core),
        "switched to Native since the copy was saved"
    );
}

#[test]
fn a_saved_copy_never_undoes_a_mode_the_sidebar_or_a_read_gave() {
    let core = open(
        true,
        Some(chat(false, json!({}))),
        Some(json!({"agent": "claude", "nonCliMode": true})),
    );
    assert!(core.state().session.is_native());

    let mut core = open(true, None, None);
    seed(&mut core, read(true, json!({"seq": 9})));
    let record = json!({
        "key": "retained-1", "savedAt": context().now_ms as i64, "requestedWindow": 300,
        "snapshot": chat(false, json!({})),
    });
    drive(
        &mut core,
        Event::RetainedSnapshotLoaded {
            value: Some(record.to_string()),
        },
    );
    assert_eq!(core.state().messages.list.len(), 1, "the copy is drawn");
    assert!(core.state().session.is_native());
}

#[test]
fn a_codex_saved_copy_does_not_say_the_chat_has_been_idle() {
    let old = context().now_ms as i64 - 2 * 60 * 60 * 1000;
    let rows = json!([{"id": "m1", "role": "assistant", "source": "transcript",
        "timestamp": old, "blocks": [{"type": "text", "text": "Done"}]}]);
    let codex = |seq: i64| {
        chat(
            false,
            json!({"agent": "codex", "messages": rows, "seq": seq, "queue": []}),
        )
    };
    let mut core = open(true, Some(codex(5)), None);
    assert_eq!(document(&core)["compactHint"], Value::Null);
    snapshot(&mut core, codex(9));
    assert!(document(&core)["compactHint"].is_object());
}

#[test]
fn the_where_pill_waits_for_the_computer_and_for_knowing_it_is_no_draft() {
    use ghostex_gx_chat_core::extras::where_pill;
    use ghostex_gx_chat_core::session::computer::SessionComputer;
    let mut core = open(true, None, None);
    let mut state = core.state().clone();
    state.extras.where_pill.data = Some(json!({"project": "shop", "folder": "/shop",
        "location": {"kind": "local", "computer": "Studio"}}));
    let mut remote = state.clone();
    remote.session.computer.computer = Some(SessionComputer {
        remote: true,
        ..Default::default()
    });
    assert_eq!(
        where_pill::document(&remote),
        Value::Null,
        "it may still be a draft"
    );
    seed(&mut core, read(false, json!({})));
    state.session.agent_fields_known = core.state().session.agent_fields_known;
    assert_eq!(
        where_pill::document(&state),
        Value::Null,
        "the computer is not known"
    );
    remote.session.agent_fields_known = true;
    let pill = where_pill::document(&remote);
    assert_eq!(pill["machine"]["kind"], "remote");
    assert_eq!(pill["machine"]["name"], "Studio");
    assert!(!pill.to_string().contains("openFolder"));
}

#[test]
fn the_model_pill_waits_for_the_agent_instead_of_naming_the_default() {
    let catalog = json!({
        "schemaVersion": 1, "updatedAt": "2026-12-22", "effortLabels": {},
        "agents": {"claude": {"name": "Claude Code", "efforts": ["low", "high"], "models": [
            {"value": "opus[1m]", "label": "Opus 5.6", "efforts": ["low", "high"]},
            {"value": "sonnet", "label": "Sonnet 5.6", "efforts": ["low", "high"]},
        ]}}
    });
    let label = |core: &ChatCore| {
        let mut state = core.state().clone();
        *state.menus.model_catalog =
            ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog(&catalog).unwrap();
        ghostex_gx_chat_core::menus::options::compute_native_chat_options(&state, &context())
            .option_labels
            .model
    };
    let mut core = open(false, None, None);
    seed(&mut core, read(false, json!({})));
    assert_eq!(label(&core).as_deref(), Some("Model"), "screen not read");
    state_frame(
        &mut core,
        chat(false, json!({"seq": 6, "screenProbed": true})),
    );
    assert_ne!(label(&core).as_deref(), Some("Model"));
}

#[test]
fn the_view_chip_waits_for_the_chats_own_pick() {
    let mut core = ChatCore::new();
    let mut state = core.state().clone();
    state.transcript_view.detailed_default = true;
    let chips = |state: &ghostex_gx_chat_core::ChatState| {
        let mut document = Default::default();
        ghostex_gx_chat_core::extras::document::document(state, &context(), &mut document);
        document.view_chips.len()
    };
    assert_eq!(chips(&state), 0, "the chat's pick is not read yet");
    state.core.controller_started = true;
    assert_eq!(chips(&state), 1);
    drive(&mut core, Event::Start(Box::default()));
    assert!(document(&core)["viewChips"]
        .as_array()
        .is_none_or(Vec::is_empty));
}
