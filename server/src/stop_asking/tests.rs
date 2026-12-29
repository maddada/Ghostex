use serde_json::{json, Map, Value};

use super::why::{level_asked, why};
use crate::session_chat::{derive_session_chat_prompt, SessionChatInteractivePrompt};

fn card(tool: &str, reason: Option<&str>, id: Option<&str>) -> SessionChatInteractivePrompt {
    derive_session_chat_prompt(
        Some(tool),
        Some(&json!({ "command": "git push origin gift-cards" })),
        Some("PermissionRequest"),
    )
    .expect("an approval")
    .with_approval_reason(reason.map(str::to_string))
    .with_tool_use_id(id.map(str::to_string))
}

fn chat(family: &str, runtime: Value) -> Value {
    let mut settings = json!({ "nonCliMode": true, "acpFamily": family });
    settings
        .as_object_mut()
        .unwrap()
        .extend(runtime.as_object().cloned().unwrap());
    json!({ "projectId": "p", "sessionId": "s", "agentId": family, "runtimeSettings": settings })
}

fn settings(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

fn risky() -> Map<String, Value> {
    settings(json!({ "agentPermissionLevel": "ask-risky" }))
}

fn project() -> Value {
    json!({ "projectId": "p", "agents": [{ "id": "claude", "acceptAllMode": "inherit" }] })
}

#[test]
fn the_card_names_what_set_the_level() {
    let auto = json!({ "acpApprovalLevel": "auto" });
    let prompt = card("Bash", None, Some("t1"));
    let from = |runtime: Value, settings: &Map<String, Value>| {
        why(
            &chat("claude", runtime),
            Some(&project()),
            settings,
            &prompt,
        )
        .map(|why| why.from)
    };
    assert_eq!(from(auto.clone(), &risky()), Some("computer"));
    let own = settings(json!({
        "agentPermissionLevel": "ask-everything",
        "agentPermissionLevelProjects": { "p": "ask-risky" },
    }));
    assert_eq!(from(auto.clone(), &own), Some("project"));
    let picked = json!({ "acpApprovalLevel": "auto", "acpApprovalLevelPicked": true });
    assert_eq!(from(picked, &risky()), Some("chat"));
    // The computer's level changed after the chat started: the card must not blame it.
    let everything = settings(json!({ "agentPermissionLevel": "ask-everything" }));
    assert_eq!(from(auto, &everything), Some("chat"));
}

#[test]
fn only_a_request_the_level_asked_for_offers_the_switch() {
    let runtime = json!({ "acpApprovalLevel": "auto" });
    let offered = |family: &str, tool: &str, reason: Option<&str>| {
        why(
            &chat(family, runtime.clone()),
            None,
            &risky(),
            &card(tool, reason, Some("t1")),
        )
        .is_some_and(|why| why.can_stop)
    };
    assert!(offered("claude", "Bash", None));
    assert!(offered(
        "claude",
        "Read",
        Some(crate::acp::CLAUDE_OUTSIDE_FOLDER_NOTE)
    ));
    assert!(offered(
        "antigravity",
        "Bash",
        Some("Always allow would let it run any git command.")
    ));
    for (family, tool, reason) in [
        ("claude", "ExitPlanMode", None),
        ("codex", "MCP (figma)", None),
        ("fx", "Bash", None),
        ("claude", "Bash", Some("One of your own Claude rules asks before this. Skip permissions doesn't change that.")),
        ("claude", "Bash", Some("Claude asked because this needs your own answer.")),
        ("claude", "Edit", Some("Claude's own safety check flagged this.")),
        ("claude", "Bash", Some(crate::acp::CLAUDE_FLAGGED_REMOVAL_NOTE)),
        ("codex", "Bash", Some(crate::acp::CODEX_NETWORK_ASK_REASON)),
        ("pi", "bash", Some(crate::acp::PI_EXTENSION_ASK_REASON)),
        ("antigravity", "Bash", Some("Antigravity asked because a hook needs your own answer.\nMy hook")),
        ("antigravity", "Bash", Some("Antigravity asked because Secure mode needs your own answer.")),
        ("antigravity", "Bash", Some("This agent only offered a saved allow option, so Ghostex asked you instead of saving it.")),
        ("opencode", "bash", Some("Something new")),
    ] {
        assert!(!level_asked(family, tool, reason), "{family} {tool} {reason:?}");
        assert!(!offered(family, tool, reason), "{family} {tool} {reason:?}");
    }
}

#[test]
fn a_card_without_an_id_names_the_level_but_offers_no_switch() {
    let chat = chat("claude", json!({ "acpApprovalLevel": "ask" }));
    let found = why(&chat, None, &risky(), &card("Bash", None, None)).expect("a reason");
    assert!(!found.can_stop);
}

#[test]
fn chats_that_must_keep_asking_have_no_switch() {
    let prompt = card("Bash", None, Some("t1"));
    for runtime in [
        json!({ "acpApprovalLevel": "full-access" }),
        json!({ "acpApprovalLevel": "auto", "readOnlyThread": true }),
        json!({ "acpApprovalLevel": "auto", "sideChatParentSessionId": "main" }),
    ] {
        assert_eq!(
            why(&chat("claude", runtime.clone()), None, &risky(), &prompt),
            None,
            "{runtime}"
        );
    }
    let mut terminal = chat("claude", json!({ "acpApprovalLevel": "auto" }));
    terminal["runtimeSettings"]["nonCliMode"] = json!(false);
    assert_eq!(why(&terminal, None, &risky(), &prompt), None);
}

#[test]
fn a_stored_card_cannot_bring_its_own_switch() {
    let stored = json!({
        "kind": "approval", "tool": "Bash", "toolUseId": "t1",
        "why": { "level": "auto", "from": "chat", "canStop": true, "counts": "now", "deletesChecked": true },
    });
    let read = crate::session_chat::parse_stored_session_chat_prompt(&stored.to_string()).unwrap();
    assert!(matches!(
        read,
        SessionChatInteractivePrompt::Approval { why: None, .. }
    ));
}

#[test]
fn grok_and_codex_say_when_the_switch_counts() {
    let prompt = card("Bash", None, Some("t1"));
    let counts = |family: &str| {
        why(
            &chat(family, json!({ "acpApprovalLevel": "auto" })),
            None,
            &risky(),
            &prompt,
        )
        .map(|why| why.counts)
    };
    assert_eq!(counts("claude"), Some("now"));
    assert_eq!(counts("codex"), Some("nextMessage"));
    assert_eq!(counts("grok"), Some("afterReply"));
}

#[test]
fn the_users_own_claude_rule_opens_its_file_and_has_no_switch() {
    let folder = std::env::temp_dir().join(format!("ghostex-own-rule-{}", std::process::id()));
    std::fs::create_dir_all(folder.join(".claude")).unwrap();
    let file = folder.join(".claude/settings.json");
    std::fs::write(&file, r#"{"permissions":{"ask":["Bash(git push:*)"]}}"#).unwrap();
    let mut chat = chat("claude", json!({ "acpApprovalLevel": "auto" }));
    chat["cwd"] = json!(folder);
    let reason = "Claude asked because your Claude ask rule Bash(git push:*) matches this. Skip permissions doesn't change that.";
    let found = why(
        &chat,
        None,
        &risky(),
        &card("Bash", Some(reason), Some("t1")),
    );
    std::fs::remove_dir_all(&folder).unwrap();
    let found = found.expect("the rule's card");
    assert_eq!((found.from, found.can_stop), ("claudeRule", false));
    assert_eq!(found.rules_file.as_deref(), file.to_str());
}

#[test]
fn only_the_users_own_devices_may_press_it() {
    use crate::security::{Principal, SessionRole};
    let read = settings(json!({ "confirmed": true }));
    let may = |caller: Principal| super::endpoint::may_press(&caller, &read).is_ok();
    assert!(may(Principal::Owner {
        device_id: "desk".into()
    }));
    assert!(may(Principal::Device {
        device_id: "phone".into()
    }));
    for role in [
        SessionRole::Agent,
        SessionRole::Coordinator,
        SessionRole::Thread,
        SessionRole::Head,
    ] {
        assert!(!may(Principal::Session {
            project_id: "p".into(),
            session_id: "s".into(),
            role,
        }));
    }
    assert!(!may(Principal::Peer {
        server_id: "other".into(),
        name: "Other".into()
    }));
    assert!(!may(Principal::Guest {
        share_id: "share".into()
    }));
    assert!(!may(Principal::Extension {
        extension_id: "ext".into()
    }));
    assert!(!may(Principal::Anonymous));
    assert!(!crate::connected_computers::is_peer_allowed(
        "/api/stopAskingInChat"
    ));
}

#[test]
fn nothing_happens_before_the_notice_was_read() {
    let you = crate::security::Principal::Owner {
        device_id: "desk".into(),
    };
    for params in [
        json!({}),
        json!({ "confirmed": false }),
        json!({ "confirmed": "true" }),
    ] {
        assert!(super::endpoint::may_press(&you, &settings(params)).is_err());
    }
}

#[test]
fn a_press_names_one_request_of_one_chat() {
    let press = |params: Value| super::endpoint::Press::read(&settings(params)).ok();
    let own = json!({ "projectId": "p", "sessionId": "s", "toolUseId": "t1" });
    let found = press(own.clone()).expect("a full press");
    assert_eq!(
        (found.session_id.as_str(), found.named.as_str()),
        ("s", "t1")
    );
    // A worker's card never raises the coordinator's chat it is shown in.
    let mut relayed = own.clone();
    relayed["thread"] = json!({ "projectId": "p2", "sessionId": "worker" });
    let found = press(relayed).expect("a worker's press");
    assert_eq!(
        (found.project_id.as_str(), found.session_id.as_str()),
        ("p2", "worker")
    );
    let mut half = own.clone();
    half["thread"] = json!({ "projectId": "p2" });
    assert!(press(half).is_none());
    assert!(press(json!({ "projectId": "p", "sessionId": "s", "toolUseId": " " })).is_none());
}
