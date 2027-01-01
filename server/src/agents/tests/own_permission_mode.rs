//! An agent's own permission mode (Settings > Agents) decides how its chats start, wake and fork.

use serde_json::{json, Map, Value};

use super::*;
use crate::domain::DomainRepository;

fn map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object")
}

/// What a Terminal chat of an agent with `command` and `mode` runs: at its start, when it wakes
/// and when it is forked.
fn runs(agent_id: &str, icon: &str, command: &str, mode: &str) -> [String; 3] {
    runs_in(false, agent_id, icon, command, mode)
}

fn runs_in(native: bool, agent_id: &str, icon: &str, command: &str, mode: &str) -> [String; 3] {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(&map(json!({
            "customAgents": [{
                "agentId": agent_id, "name": "Work", "icon": icon, "command": command,
                "acceptAllMode": mode,
            }],
            "name": "Work",
            "path": std::env::temp_dir()
        })))
        .expect("project");
    let key = crate::acp::SESSION_NON_CLI_ACTIVE_KEY;
    let params = create_agent_session_params_for_project(
        &db,
        &project,
        &map(json!({
            "agentId": agent_id, "projectId": project["projectId"], key: native,
            "runtimeSettings": { key: native },
        })),
    )
    .expect("create params");
    let mut session = repository.create_session(&params, false).expect("session");
    session["runtimeSettings"]["agentSessionId"] = json!("12345678-1234-1234-1234-123456789abc");
    let settings = normalize_agent_settings(None);
    let wake = if native {
        "primaryCommand"
    } else {
        "runtimeCommand"
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    [
        text(&session["launchSettings"]["agentLaunchPlan"]["command"]),
        text(&build_agent_resume_plan(&project, &session, &settings)[wake]),
        text(&build_agent_fork_plan(&project, &session, &settings)["primaryCommand"]),
    ]
}

#[test]
fn an_agents_own_mode_decides_how_it_starts() {
    let cases = [
        (
            "codex",
            "codex",
            "--dangerously-bypass-approvals-and-sandbox",
            "--approve-for-me",
        ),
        (
            "custom-work",
            "claude",
            "--permission-mode bypassPermissions",
            "--permission-mode auto",
        ),
        (
            "claude",
            "claude",
            "--permission-mode=bypassPermissions",
            "--permission-mode auto",
        ),
    ];
    for (agent_id, family, switch, auto) in cases {
        let command = format!("{family} {switch} --verbose");
        for run in runs(agent_id, family, &command, "disabled") {
            assert!(!run.contains(switch) && !run.contains(auto), "{run}");
            assert!(run.contains("--verbose"), "{run}");
        }
        for run in runs(agent_id, family, &command, "auto") {
            assert!(!run.contains(switch) && run.contains(auto), "{run}");
        }
        for run in runs(agent_id, family, &command, "inherit") {
            assert!(run.contains(switch), "{run}");
        }
    }
}

#[test]
fn an_agents_single_settings_step_back_for_ask_for_everything() {
    let cases = [
        ("codex", "-a never"),
        ("codex", "-anever"),
        ("codex", "-sdanger-full-access"),
        ("codex", "-capproval_policy=never"),
        ("codex", "--sandbox danger-full-access"),
        ("codex", "-c approval_policy=never"),
        ("codex", "-c 'approval_policy=\"never\"'"),
        ("codex", "--config=sandbox_mode=danger-full-access"),
        ("codex", "-c sandbox_mode=danger-full-access"),
        ("copilot", "--allow-all-tools"),
        ("copilot", "--allow-all-paths"),
        ("copilot", "--allow-all-urls"),
    ];
    for (agent_id, switch) in cases {
        let command = format!("{agent_id} {switch} --verbose");
        for run in runs(agent_id, agent_id, &command, "disabled") {
            assert!(!run.contains(switch), "{run}");
        }
        for mode in ["auto", "inherit"] {
            let [start, wake, _] = runs(agent_id, agent_id, &command, mode);
            assert!(start.contains(switch), "{mode}: {start}");
            assert!(wake.contains(switch), "{mode}: {wake}");
        }
    }
}

#[test]
fn a_mode_in_the_command_steps_back_for_ask_for_everything() {
    let cases = [
        ("antigravity", "agy", "--mode auto"),
        ("antigravity", "agy", "--mode=auto"),
        ("antigravity", "agy", "--mode accept-edits"),
        ("claude", "claude", "--permission-mode auto"),
        ("claude", "claude", "--permission-mode acceptEdits"),
        ("codex", "codex", "--approve-for-me"),
        ("codex", "codex", "--full-auto"),
    ];
    for (agent_id, program, switch) in cases {
        let command = format!("{program} {switch} --verbose");
        for run in runs(agent_id, agent_id, &command, "disabled") {
            assert!(!run.contains(switch), "{run}");
        }
        for mode in ["auto", "inherit"] {
            let [start, wake, _] = runs(agent_id, agent_id, &command, mode);
            assert!(start.contains(switch), "{mode}: {start}");
            assert!(wake.contains(switch), "{mode}: {wake}");
        }
    }
}

#[test]
fn the_rest_of_a_command_stays_as_written() {
    let asked = |command: &str| with_own_mode(command, "codex", None, Some("disabled"));
    assert_eq!(
        asked(
            "codex  --profile 'a  b' \"--yolo\" --ask-for-approval=never -s read-only; exec bash"
        ),
        "codex  --profile 'a  b' -s read-only; exec bash"
    );
    for command in [
        "codex -c 'note=\"never --yolo here\"'",
        "codex -a on-request --sandbox workspace-write",
        "codex -c approval_policy=on-request -c model=never",
    ] {
        assert_eq!(asked(command), command);
    }
}

#[test]
fn a_native_chat_is_told_that_ask_for_everything_is_its_own() {
    let _store = crate::acp::custom_command::tests::save("custom-other", "work");
    let native = |mode: &str| runs_in(true, "custom-work", "claude", "/opt/none/work", mode);
    for run in native("disabled") {
        assert!(
            run.contains("--custom-agent custom-work --custom-agent-asks"),
            "{run}"
        );
    }
    for mode in ["auto", "inherit"] {
        for run in native(mode) {
            assert!(run.contains("--custom-agent custom-work"), "{run}");
            assert!(!run.contains("--custom-agent-asks"), "{run}");
        }
    }
}
