use serde_json::{json, Map, Value};

use super::after_reply::{begin, end, level_was_picked, look, still_waits, Look};
use super::endpoint::{raised_of, Raised};
use super::why::{level_asked, why, HostSays};
use crate::acp::approval::AcpApprovalLevel;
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

/// A host of this version, outside Plan.
fn host() -> HostSays {
    HostSays {
        in_plan: false,
        keeps_waiting: true,
    }
}

fn project() -> Value {
    json!({ "projectId": "p", "customAgents": [{ "agentId": "claude", "acceptAllMode": "inherit" }] })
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
            host(),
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
            host(),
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
    let found = why(&chat, None, &risky(), &card("Bash", None, None), host()).expect("a reason");
    assert!(!found.can_stop);
}

#[test]
fn chats_that_must_keep_asking_have_no_switch() {
    let prompt = card("Bash", None, Some("t1"));
    for runtime in [
        json!({ "acpApprovalLevel": "full-access", "readOnlyThread": true }),
        json!({ "acpApprovalLevel": "auto", "readOnlyThread": true }),
        json!({ "acpApprovalLevel": "auto", "sideChatParentSessionId": "main" }),
    ] {
        assert_eq!(
            why(
                &chat("claude", runtime.clone()),
                None,
                &risky(),
                &prompt,
                host()
            ),
            None,
            "{runtime}"
        );
    }
    let mut terminal = chat("claude", json!({ "acpApprovalLevel": "auto" }));
    terminal["runtimeSettings"]["nonCliMode"] = json!(false);
    assert_eq!(why(&terminal, None, &risky(), &prompt, host()), None);
}

#[test]
fn a_request_from_before_the_switch_says_so() {
    let chat = chat("claude", json!({ "acpApprovalLevel": "full-access" }));
    let at = |reason| {
        why(
            &chat,
            None,
            &risky(),
            &card("Bash", reason, Some("t2")),
            host(),
        )
    };
    let found = at(None).expect("it says why it still waits");
    assert_eq!((found.from, found.can_stop), ("earlier", false));
    // One that asks at every level keeps its own reason.
    assert_eq!(at(Some("Something new")), None);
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
            host(),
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
        host(),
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
    assert!(may(Principal::LocalAgent));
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
    for user_acted in [None, Some(false), Some(true)] {
        assert!(!may(Principal::Peer {
            server_id: "other".into(),
            name: "Other".into(),
            user_acted,
        }));
    }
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

#[test]
fn plan_and_an_older_opencode_host_offer_no_switch() {
    let offered = |family: &str, host: HostSays| {
        let chat = chat(family, json!({ "acpApprovalLevel": "auto" }));
        let found = why(&chat, None, &risky(), &card("Bash", None, Some("t1")), host);
        found.expect("the card still says why it came").can_stop
    };
    let older = HostSays::default();
    let in_plan = HostSays {
        in_plan: true,
        ..host()
    };
    for family in ["claude", "opencode", "kiro"] {
        assert!(offered(family, host()), "{family}");
        assert!(!offered(family, in_plan), "{family}");
    }
    assert!(offered("claude", older));
    assert!(!offered("opencode", older));
}

#[test]
fn a_saved_level_is_never_told_as_still_asking() {
    let busy = || Some("The agent is busy or reconnecting.".to_string());
    assert_eq!(raised_of(None, None), Raised::Now);
    assert_eq!(
        raised_of(busy(), Some(AcpApprovalLevel::FullAccess)),
        Raised::Saved
    );
    for stored in [Some(AcpApprovalLevel::Auto), None] {
        assert_eq!(raised_of(busy(), stored), Raised::Failed(busy().unwrap()));
    }
}

#[test]
fn a_pick_of_the_users_own_ends_the_waiting_switch() {
    let (project, session) = ("wait-p", "wait-s");
    let first = begin(project, session, false).expect("a wait");
    assert!(still_waits(project, session, first));
    // A second card of the same reply joins it, so a failed answer there can't end it.
    assert_eq!(begin(project, session, false), None);
    assert!(still_waits(project, session, first));
    // Also a pick of the level the chat already has.
    level_was_picked(project, session);
    assert!(!still_waits(project, session, first));
    // The first one's loop, still running, neither counts for a newer wait nor ends it.
    let second = begin(project, session, false).expect("a new wait");
    assert!(!still_waits(project, session, first));
    end(project, session, first);
    assert!(still_waits(project, session, second));
    end(project, session, second);
    assert!(!still_waits(project, session, second));

    // One that only follows the computer gives way to a press for the chat itself, not the other
    // way round.
    let following = begin(project, session, true).expect("a wait");
    let own = begin(project, session, false).expect("the chat's own press");
    assert!(!still_waits(project, session, following));
    assert_eq!(begin(project, session, true), None);
    end(project, session, own);
}

#[test]
fn the_wait_ends_with_the_reply_and_drops_for_another_level_or_plan() {
    let asked_at = AcpApprovalLevel::Auto;
    let at = |level: AcpApprovalLevel, host: Value| look(Some(level), asked_at, Some(&host));
    assert_eq!(at(asked_at, json!({ "working": true })), Look::Wait);
    assert_eq!(at(asked_at, json!({ "working": false })), Look::Raise);
    assert_eq!(look(Some(asked_at), asked_at, None), Look::Wait);
    assert_eq!(
        at(AcpApprovalLevel::Ask, json!({ "working": false })),
        Look::Drop
    );
    assert_eq!(look(None, asked_at, None), Look::Drop);
    assert_eq!(
        at(asked_at, json!({ "working": false, "nativeMode": "plan" })),
        Look::Drop
    );
}

#[test]
fn only_chats_the_computer_names_follow_it() {
    use super::why::follows_computer;
    let skip = settings(json!({
        "agentPermissionLevel": "skip-permissions",
        "agentPermissionLevelConfirmedAt": "2026-12-30T00:00:00Z",
    }));
    let follows = |runtime: Value, project: &Value, settings: &Map<String, Value>| {
        follows_computer(&chat("claude", runtime), Some(project), settings)
    };
    let auto = json!({ "acpApprovalLevel": "auto" });
    assert!(follows(auto.clone(), &project(), &skip));
    let picked = json!({ "acpApprovalLevel": "auto", "acpApprovalLevelPicked": true });
    assert!(!follows(picked, &project(), &skip));
    let kept = json!({ "acpApprovalLevel": "ask", "acpApprovalLevelKept": true });
    assert!(!follows(kept, &project(), &skip));
    let gbot = |follows_level: bool| json!({ "acpApprovalLevel": "auto", "gbot": { "botId": "b", "followsLevel": follows_level } });
    assert!(follows(gbot(true), &project(), &skip));
    assert!(!follows(gbot(false), &project(), &skip));
    let agent = json!({
        "projectId": "p",
        "customAgents": [{ "agentId": "claude", "acceptAllMode": "auto" }],
    });
    assert!(!follows(auto.clone(), &agent, &skip));
    let mut own = skip.clone();
    own.insert(
        "agentPermissionLevelProjects".into(),
        json!({ "p": "ask-risky" }),
    );
    assert!(!follows(auto, &project(), &own));
}

/// Its project may name a level of its own, so a chat whose project can't be read is left alone.
#[tokio::test]
async fn a_chat_without_a_readable_project_follows_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = crate::server::tests::helpers::test_app_state(paths);
    let auto = chat("claude", json!({ "acpApprovalLevel": "auto" }));
    assert!(super::why::follows_computer(&auto, None, &risky()));
    assert!(!super::everywhere::follows(&state, &auto));
}

#[test]
fn a_chat_in_plan_or_out_of_reach_is_not_raised_with_the_others() {
    use super::everywhere::look as ready;
    let host = |working: bool, mode: &str| json!({ "working": working, "nativeMode": mode });
    assert_eq!(ready("claude", None, true), Look::Wait);
    assert_eq!(ready("claude", Some(&host(true, "plan")), true), Look::Drop);
    assert_eq!(
        ready("claude", Some(&host(true, "default")), false),
        Look::Raise
    );
    assert_eq!(
        ready("opencode", Some(&host(false, "build")), false),
        Look::Drop
    );
    assert_eq!(
        ready("opencode", Some(&host(false, "build")), true),
        Look::Raise
    );
    assert_eq!(
        ready("grok", Some(&host(true, "default")), true),
        Look::Wait
    );
    assert_eq!(
        ready("grok", Some(&host(false, "default")), true),
        Look::Raise
    );
}
