use std::{collections::HashMap, fs, path::Path};

use serde_json::{json, Value};

use super::*;
use crate::{
    domain::DomainRepository,
    paths::get_gxserver_paths,
    storage::{initialize_gxserver_storage, open_gxserver_database},
};

fn open_test_database() -> (tempfile::TempDir, crate::storage::GxserverDatabase) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    initialize_gxserver_storage(&paths).expect("storage init");
    let db = open_gxserver_database(&paths).expect("open db");
    (temp, db)
}

#[test]
fn wake_requires_session_provider_start_only_for_missing_zmx_provider() {
    assert!(wake_requires_session_provider_start(&json!({
        "provider": "zmx",
        "providerState": { "lifecycleState": "missing" },
    })));
    assert!(!wake_requires_session_provider_start(&json!({
        "provider": "zmx",
        "providerState": { "lifecycleState": "exists" },
    })));
    assert!(!wake_requires_session_provider_start(&json!({
        "provider": "zmx",
        "providerState": { "lifecycleState": "unknown" },
    })));
    assert!(!wake_requires_session_provider_start(&json!({
        "provider": "local",
        "providerState": { "lifecycleState": "missing" },
    })));
}

#[cfg(unix)]
#[test]
fn ghostex_attach_command_requires_a_prestarted_provider() {
    let command = build_zmx_attach_command(ZmxAttachCommandInput {
        cwd: "/tmp/project".to_string(),
        global_session_ref: Some("S7k:P100:G100".to_string()),
        gxserver_auth_token_file: Some("/tmp/home/.ghostex/gxserver/auth/token".to_string()),
        gxserver_base_url: Some("http://127.0.0.1:58746".to_string()),
        gxserver_protocol_version: Some(1),
        prompt_editor: Some("monaco".to_string()),
        session_name: "S7k-P100-G100".to_string(),
        title: Some("Terminal".to_string()),
        zmx_executable_path: "/repo/zmx/zig-out/bin/zmx".to_string(),
    });
    assert_eq!(command.matches("attach --require-existing").count(), 2);
    assert!(command.contains("--prompt-editor=monaco"));

    let remote_command = build_zmx_attach_command(ZmxAttachCommandInput {
        prompt_editor: Some("code-server".to_string()),
        ..ZmxAttachCommandInput {
            cwd: "/srv/project".to_string(),
            global_session_ref: Some("S7k:P100:G100".to_string()),
            gxserver_auth_token_file: Some("/tmp/ghostex/token".to_string()),
            gxserver_base_url: Some("http://127.0.0.1:58744".to_string()),
            gxserver_protocol_version: Some(1),
            prompt_editor: None,
            session_name: "S7k-P100-G100".to_string(),
            title: Some("Remote terminal".to_string()),
            zmx_executable_path: "/srv/ghostex/zmx".to_string(),
        }
    });
    assert!(remote_command.contains("--prompt-editor=code-server"));
}

#[cfg(unix)]
#[test]
fn zmx_run_command_uses_initial_command_and_ghostex_identity() {
    let command = build_zmx_run_command(ZmxRunCommandInput {
        cwd: "/tmp/project".to_string(),
        global_session_ref: Some("S7k:P100:G100".to_string()),
        gxserver_auth_token_file: Some("/tmp/home/.ghostex/gxserver/auth/token".to_string()),
        gxserver_base_url: Some("http://127.0.0.1:58746".to_string()),
        gxserver_protocol_version: Some(1),
        prompt_editor: None,
        session_name: "S7k-P100-G100".to_string(),
        startup_text: "codex --yolo\r".to_string(),
        zmx_executable_path: "/repo/zmx/zig-out/bin/zmx".to_string(),
        coordinator_environment: Vec::new(),
        session_token_file: None,
    });
    // The script shell is this computer's own: `/bin/zsh` on macOS, the first bash, zsh or sh
    // found elsewhere (`command_shell`).
    let shell = crate::platform::shell::command_shell();
    assert!(command.contains(&format!(
        "run \"$zmx_session\" -d --initial-command {} {} \"$zmx_startup_command\"",
        shell.executable,
        shell.command_flag(true)
    )));
    assert!(command.contains("zmx_startup_text=' codex --yolo'"));
    assert!(command.contains("export GHOSTEX_GLOBAL_SESSION_REF=\"$zmx_global_session_ref\""));
    assert!(command.contains(
        "ghostex_prompt_editor_wrapper=\"$ghostex_prompt_editor_state_dir/prompt-editor\""
    ));
    assert!(command.contains("GHOSTEX_PROMPT_EDITOR_MACHINE_EDITOR"));
    assert!(!command.contains("export GHOSTEX_PROMPT_EDITOR_BACKEND=monaco"));
    assert!(!command.contains("PATH zmx"));
}

/// Issue #463: a thread's and a coordinator's agent start with their coordinator markers, after the
/// identity reset that clears any inherited copy; a session a person starts gets neither.
#[cfg(not(windows))]
#[test]
fn zmx_run_command_exports_coordinator_markers_only_for_coordinators_and_threads() {
    let run = |coordinator_environment: Vec<(&'static str, String)>| {
        build_zmx_run_command(ZmxRunCommandInput {
            cwd: "/tmp/project".to_string(),
            global_session_ref: Some("S7k:P100:G101".to_string()),
            gxserver_auth_token_file: None,
            gxserver_base_url: None,
            gxserver_protocol_version: Some(1),
            prompt_editor: None,
            session_name: "S7k-P100-G101".to_string(),
            startup_text: "claude".to_string(),
            zmx_executable_path: "/repo/zmx/zig-out/bin/zmx".to_string(),
            coordinator_environment,
            session_token_file: None,
        })
    };
    let thread = run(vec![
        (
            crate::coordinators::COORDINATOR_ROLE_ENV,
            "thread".to_string(),
        ),
        (
            crate::coordinators::COORDINATOR_SESSION_ENV,
            "S7k:P100:G100".to_string(),
        ),
    ]);
    let role = thread
        .find("export GHOSTEX_COORDINATOR_ROLE='thread'\n")
        .expect("thread role exported");
    assert!(thread.contains("export GHOSTEX_COORDINATOR_SESSION='S7k:P100:G100'\n"));
    let reset = thread.find("unset GHOSTEX_AGENT").expect("identity reset");
    assert!(
        reset < role,
        "the reset must not clear the thread's own markers"
    );
    assert!(thread[reset..].contains("GHOSTEX_COORDINATOR_ROLE GHOSTEX_COORDINATOR_SESSION"));
    assert!(thread[role..].contains("exec \"$zmx_bin\" run"));

    let coordinator = run(vec![(
        crate::coordinators::COORDINATOR_ROLE_ENV,
        "coordinator".to_string(),
    )]);
    assert!(coordinator.contains("export GHOSTEX_COORDINATOR_ROLE='coordinator'\n"));
    assert!(!coordinator.contains("export GHOSTEX_COORDINATOR_SESSION"));

    let plain = run(Vec::new());
    assert!(!plain.contains("export GHOSTEX_COORDINATOR_ROLE"));
    assert!(!plain.contains("export GHOSTEX_COORDINATOR_SESSION"));
}

#[test]
fn zmx_child_environment_strips_only_disabling_force_color_values() {
    let mut environment = HashMap::from([
        ("FORCE_COLOR".to_string(), "0".to_string()),
        ("OTHER_KEY".to_string(), "kept".to_string()),
    ]);
    remove_gxserver_zmx_color_disabling_environment_values(&mut environment);
    assert!(!environment.contains_key("FORCE_COLOR"));
    assert_eq!(
        environment.get("OTHER_KEY").map(String::as_str),
        Some("kept")
    );

    environment.insert("FORCE_COLOR".to_string(), "2".to_string());
    remove_gxserver_zmx_color_disabling_environment_values(&mut environment);
    assert_eq!(
        environment.get("FORCE_COLOR").map(String::as_str),
        Some("2")
    );

    environment.insert("FORCE_COLOR".to_string(), " false ".to_string());
    remove_gxserver_zmx_color_disabling_environment_values(&mut environment);
    assert!(!environment.contains_key("FORCE_COLOR"));
}

#[test]
fn provider_state_patches_preserve_unknown_failed_kill_route() {
    let session = json!({
        "providerState": { "lifecycleState": "exists", "provider": "zmx" },
        "zmxName": "S7k-P100-G100",
    });
    let kill = ProviderKill {
        error: Some("zmx kill failed".to_string()),
        exit_code: 42,
        killed: false,
        stderr: "zmx kill failed".to_string(),
        stdout: String::new(),
        zmx_name: "S7k-P100-G100".to_string(),
    };
    let patch = failed_kill_provider_state_patch(&session, &kill, "2026-06-15T18:06:00.000Z")
        .expect("patch");
    assert_eq!(patch.get("lifecycleState"), Some(&json!("unknown")));
    assert_eq!(patch.get("zmxName"), Some(&json!("S7k-P100-G100")));
    assert_eq!(patch.get("killError"), Some(&json!("zmx kill failed")));
}

#[test]
fn provider_metadata_does_not_create_unsupported_session_route() {
    for (session, expected_zmx_name, expected_provider) in [
        (
            json!({
                "providerState": {
                    "lifecycleState": "exists",
                    "provider": "off",
                    "zmxName": "legacy-provider-name"
                },
                "runtimeSettings": { "sessionPersistenceProvider": "off" },
                "zmxName": "S7k-P100-G100"
            }),
            "S7k-P100-G100",
            Some("off"),
        ),
        (
            json!({
                "providerState": {
                    "lifecycleState": "missing",
                    "provider": "tmux",
                    "zmxName": "legacy-tmux-name"
                },
                "runtimeSettings": { "sessionPersistenceProvider": "tmux" },
                "zmxName": "S7k-P100-G101"
            }),
            "S7k-P100-G101",
            Some("tmux"),
        ),
        (
            json!({
                "runtimeSettings": {},
                "zmxName": "S7k-P100-G102"
            }),
            "S7k-P100-G102",
            None,
        ),
    ] {
        assert_eq!(
            provider_zmx_session_name(&session).expect("zmx name"),
            expected_zmx_name
        );
        let probe = ProviderProbe {
            error: None,
            lifecycle_state: "exists".to_string(),
            probed_at: "2026-06-22T07:30:00.000Z".to_string(),
            zmx_name: provider_zmx_session_name(&session).expect("zmx name"),
        };
        let patch = provider_state_patch(&session, &probe).expect("provider patch");
        assert_eq!(patch.get("zmxName"), Some(&json!(probe.zmx_name)));
        assert_eq!(patch.get("lifecycleState"), Some(&json!("exists")));
        assert_eq!(
            patch.get("provider").and_then(Value::as_str),
            expected_provider
        );
    }
}

#[test]
fn wake_activity_suppression_resets_stale_working_state() {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(
            json!({ "name": "Wake Activity", "path": std::env::temp_dir() })
                .as_object()
                .expect("project params"),
        )
        .expect("project");
    let project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .expect("project id")
        .to_string();
    let session = repository
        .create_session(
            json!({
                "agentId": "codex",
                "kind": "agent",
                "lifecycleState": "running",
                "projectId": project_id,
                "providerState": { "lifecycleState": "missing", "provider": "zmx" },
                "runtimeSettings": {
                    "agentActivity": {
                        "activity": "working",
                        "agentName": "codex",
                        "hasSeenWorking": true,
                        "isAcknowledged": false,
                        "lastChangedAt": "2026-06-10T06:50:00.000Z",
                        "workingStartedAt": "2026-06-10T06:50:00.000Z"
                    },
                    "titleSource": "user"
                },
                "title": "Sleeping private session"
            })
            .as_object()
            .expect("session params"),
            true,
        )
        .expect("session");
    let before_wake_ms = chrono::Utc::now().timestamp_millis();

    let updated =
        apply_wake_session_activity_suppression(&repository, &session).expect("suppression");
    let activity = updated
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentActivity"))
        .and_then(Value::as_object)
        .expect("agent activity");

    assert_eq!(activity.get("activity"), Some(&json!("idle")));
    assert_eq!(activity.get("hasSeenWorking"), Some(&json!(false)));
    assert_eq!(activity.get("isAcknowledged"), Some(&json!(true)));
    let suppressed_until = activity
        .get("suppressedUntil")
        .and_then(Value::as_str)
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .expect("suppressedUntil")
        .timestamp_millis();
    assert!(suppressed_until - before_wake_ms > 10_000);
}

#[test]
fn transition_action_errors_use_javascript_stringification() {
    assert_eq!(js_string(Some(&json!("pause"))), "pause");
    assert_eq!(
        js_string(Some(&json!({ "action": "pause" }))),
        "[object Object]"
    );
    assert_eq!(js_string(None), "undefined");
}

/// The cold start captured on 2026-10-16 (session G9l9l): Claude started its daemon below the
/// terminal's own `claude`, and the daemon's spare 580e4309 and conversation f0903321 hung below it.
#[test]
fn zmx_process_identity_scan_stops_at_claudes_daemon() {
    let session_name = "S90-P3lv0-G9l9l".to_string();
    let identities = parse_zmx_session_process_identities(
        r#"
10229     1 /bundle/zmx run S90-P3lv0-G9l9l -d --initial-command /bin/zsh -lic claude
10230 10229 /bin/zsh -li
10376 10230 claude --model sonnet
10702 10376 /Users/madda/.local/share/mise/installs/claude/2.1.296/claude daemon run --origin transient --spawned-by {"label":"claude"}
10741 10702 /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --bg-pty-host /tmp/cc-daemon-501/441605e2/pty/580e4309.sock 200 50 -- /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --session-id 580e4309-0707-4b1b-a18d-18f47bde0635
10755 10741 /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --session-id 580e4309-0707-4b1b-a18d-18f47bde0635 --agent claude --inherit-permission-mode auto
10745 10702 /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --bg-pty-host /tmp/cc-daemon-501/441605e2/pty/f0903321.sock 200 50 -- /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --session-id f0903321-3f03-4814-812d-a288571b369b
10757 10745 /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --session-id f0903321-3f03-4814-812d-a288571b369b
10760 10702 claude bg-pty-host --bg-pty-host /tmp/cc-daemon-501/441605e2/spare/a7849f4b.pty.sock 200 50 -- /Users/madda/.local/share/mise/installs/claude/2.1.296/claude --bg-spare /tmp/cc-daemon-501/441605e2/spare/a7849f4b.claim.sock
10761 10760 claude bg-spare --bg-spare /tmp/cc-daemon-501/441605e2/spare/a7849f4b.claim.sock
"#
        .trim(),
        std::slice::from_ref(&session_name),
        &format!(
            "  name={session_name}\tpid=10230\tclients=1\tcreated=1792101080\tstart_dir=/repo"
        ),
    );
    let identity = identities.get(&session_name).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("claude"));
    assert_eq!(identity.agent_session_id, None);
}

/// The 2026-10-30 reproduction: a long-lived app started from a Ghostex terminal (python standing in
/// for a desktop app) runs `claude -p`; one pane holds only the app, the other the session's own
/// Claude too. Neither pane takes the headless run, or its `--resume` id, as its agent.
#[test]
fn zmx_process_identity_scan_skips_a_headless_claude_an_app_started() {
    let terminal = "S90-P2g64-G11n7".to_string();
    let agent = "S90-P2g64-G1iza".to_string();
    let identities = parse_zmx_session_process_identities(
        r#"
68955     1 /bundle/zmx run S90-P2g64-G11n7 -d --initial-command /bin/zsh -lic python3
68956 68955 /bin/zsh -li
69063 68956 python3 -I /work/fake_desktop_app.py /work/t2 /work/repro
69130 69063 /Users/madda/.local/share/mise/installs/claude/2.1.311/claude -p --model haiku run the shell command sleep 15
57046     1 /bundle/zmx run S90-P2g64-G1iza -d --initial-command /bin/zsh -lic claude
57047 57046 /bin/zsh -li
57188 57047 /Users/madda/.local/share/mise/installs/claude/2.1.311/claude --model haiku --resume 6b43ae3a-683d-4a5a-a561-8e076d95b2cd
57300 57047 node /work/desktop-app/main.js
57310 57300 /Users/madda/.local/share/mise/installs/claude/2.1.311/claude --output-format stream-json --verbose --input-format stream-json --resume 0a1a3b9b-12c2-45cb-8eb9-398303ade53f
"#
        .trim(),
        &[terminal.clone(), agent.clone()],
        "  name=S90-P2g64-G11n7\tpid=68956\tclients=1\tcreated=1792101080\tstart_dir=/repo\n  name=S90-P2g64-G1iza\tpid=57047\tclients=1\tcreated=1792101080\tstart_dir=/repo",
    );
    assert!(identities
        .get(&terminal)
        .is_none_or(|identity| identity.agent_id.is_none()));
    let identity = identities.get(&agent).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("claude"));
    assert_eq!(
        identity.agent_session_id.as_deref(),
        Some("6b43ae3a-683d-4a5a-a561-8e076d95b2cd")
    );
}

#[test]
fn zmx_process_identity_parser_prefers_live_codex_child() {
    let session_name = "S90-P3lv0-G0p1k".to_string();
    let identities = parse_zmx_session_process_identities(
        r#"
81395     1 /bundle/zmx run S90-P3lv0-G0p1k -d --initial-command /bin/zsh -lic gx f
81396 81395 /bin/zsh -lic gx f
81557 81396 node /Applications/Ghostex.app/Contents/Resources/CLI/ghostex-cli.mjs f
81582 81557 /Applications/Ghostex.app/Contents/Resources/Web/bin/zehn --accept-all
82148 81582 node /Users/madda/.local/bin/codex --yolo resume 019EB8D0-D27B-7F30-B6D7-7A04AB8FAE78
82149 82148 /Users/madda/.local/lib/codex --yolo resume 019eb8d0-d27b-7f30-b6d7-7a04ab8fae78
94784 93944 /Users/madda/.local/bin/claude --resume 303d77cf-4871-48da-871f-47782e834307
"#
        .trim(),
        std::slice::from_ref(&session_name),
        &format!(
            "  name={session_name}\tpid=81396\tclients=1\tcreated=1781219985\tstart_dir=/repo"
        ),
    );
    let identity = identities.get(&session_name).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("codex"));
    assert_eq!(
        identity.agent_session_id.as_deref(),
        Some("019eb8d0-d27b-7f30-b6d7-7a04ab8fae78")
    );
    assert_eq!(identity.agent_session_path, None);
}

#[test]
fn codex_rollout_path_resolves_exact_session_identity() {
    let path = Path::new(
            "/home/person/.codex/sessions/2026/08/07/rollout-2026-08-07T08-15-34-019fda6e-fdbe-7570-a4fd-347e9e0bfb40.jsonl",
        );
    assert_eq!(
        codex_session_id_from_transcript_path(path).as_deref(),
        Some("019fda6e-fdbe-7570-a4fd-347e9e0bfb40")
    );
    assert_eq!(
            codex_session_id_from_transcript_path(Path::new(
                "/home/person/.codex/archive/rollout-2026-08-07T08-15-34-019fda6e-fdbe-7570-a4fd-347e9e0bfb40.jsonl"
            )),
            None
        );
}

#[cfg(unix)]
#[test]
fn codex_process_open_rollout_resolves_exact_session_identity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let sessions = temp
        .path()
        .join("sessions")
        .join("2026")
        .join("08")
        .join("11");
    fs::create_dir_all(&sessions).expect("sessions directory");
    let rollout =
        sessions.join("rollout-2026-08-11T20-15-34-019fda6e-fdbe-7570-a4fd-347e9e0bfb40.jsonl");
    let mut open_rollout = fs::File::create(&rollout).expect("open rollout");
    std::io::Write::write_all(&mut open_rollout, b"{\"type\":\"session_meta\",\"payload\":{\"id\":\"019fda6e-fdbe-7570-a4fd-347e9e0bfb40\",\"source\":\"cli\"}}\n").expect("rollout metadata");
    let identity = read_codex_process_session_identity(Some(i64::from(std::process::id())))
        .expect("process rollout identity");
    assert_eq!(identity.0, "019fda6e-fdbe-7570-a4fd-347e9e0bfb40");
    assert_eq!(
        fs::canonicalize(&identity.1).expect("canonical observed rollout"),
        fs::canonicalize(rollout).expect("canonical expected rollout")
    );
}

/// After `/new` Codex holds the conversation it left open beside the new one, neither naming the
/// other: the one written last is the conversation the TUI is on.
#[test]
fn codex_process_with_two_open_root_rollouts_names_the_one_written_last() {
    let temp = tempfile::tempdir().expect("tempdir");
    let sessions = temp
        .path()
        .join("sessions")
        .join("2026")
        .join("11")
        .join("11");
    fs::create_dir_all(&sessions).expect("sessions directory");
    let write = |id: &str| {
        let path = sessions.join(format!("rollout-2026-11-11T17-41-35-{id}.jsonl"));
        fs::write(
            &path,
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"source\":\"cli\"}}}}\n"),
        )
        .expect("rollout");
        path
    };
    let old = write("01a1cad7-aea0-7a60-8e25-fac7d7f2ac40");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let new = write("01a1cad8-1187-7f80-9c06-8236a85f6550");
    let identity =
        codex_process_session_identity_from_paths([old.clone(), new.clone()]).expect("an identity");
    assert_eq!(identity.0, "01a1cad8-1187-7f80-9c06-8236a85f6550");
    assert_eq!(std::path::PathBuf::from(identity.1), new);
    // The old one written again (a resume back to it) is the conversation again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::OpenOptions::new()
        .append(true)
        .open(&old)
        .and_then(|mut file| std::io::Write::write_all(&mut file, b"{}\n"))
        .expect("append");
    assert_eq!(
        codex_process_session_identity_from_paths([new, old])
            .expect("an identity")
            .0,
        "01a1cad7-aea0-7a60-8e25-fac7d7f2ac40"
    );
}

#[test]
fn zmx_process_identity_parser_keeps_omp_terminal_name() {
    let session_name = "S90-P3lv0-G0omp".to_string();
    let identities = parse_zmx_session_process_identities(
        r#"
100     1 ttys006 /bundle/zmx run S90-P3lv0-G0omp -d --initial-command /bin/zsh -lic omp
101   100 ttys006 /bin/zsh -lic omp
102   101 ttys006 bun /Users/person/.bun/bin/omp
"#
        .trim(),
        std::slice::from_ref(&session_name),
        &format!("  name={session_name}\tpid=100\tclients=1\tcreated=1781219985\tstart_dir=/repo"),
    );
    let identity = identities.get(&session_name).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("omp"));
    assert_eq!(identity.agent_session_id, None);
    assert_eq!(identity.terminal_name.as_deref(), Some("ttys006"));
}

#[test]
fn zmx_process_identity_parser_recognizes_the_rovo_cli_binary() {
    // `rovo run` typed into the session's shell runs as the binary the `rovo` launchers exec.
    let session_name = "S90-P3lv0-G0r0v".to_string();
    let identities = parse_zmx_session_process_identities(
        r#"
100     1 ttys006 /bundle/zmx run S90-P3lv0-G0r0v -d --initial-command /bin/zsh -li
101   100 ttys006 /bin/zsh -li
102   101 ttys006 /Users/person/.local/share/rovo/generations/rovo-202612.17.1-4a60199bbddf/atlassian_cli_rovodev run
"#
        .trim(),
        std::slice::from_ref(&session_name),
        &format!("  name={session_name}\tpid=100\tclients=1\tcreated=1781219985\tstart_dir=/repo"),
    );
    let identity = identities.get(&session_name).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("rovodev"));
}

#[test]
fn omp_terminal_record_resolves_exact_transcript_identity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let agent_dir = temp.path().join(".omp").join("agent");
    let transcript_path = agent_dir
        .join("sessions")
        .join("repo")
        .join("2026-08-05T20-29-13-027Z_019fd39d-a9c3-7000-b87f-5ac5c34a9778.jsonl");
    fs::create_dir_all(transcript_path.parent().expect("transcript parent"))
        .expect("transcript directory");
    fs::write(&transcript_path, "{}\n").expect("transcript");
    let terminal_records = agent_dir.join("terminal-sessions");
    fs::create_dir_all(&terminal_records).expect("terminal records");
    fs::write(
        terminal_records.join("ttys006"),
        format!(
            "{}\n{}\nfresh\n",
            temp.path().display(),
            transcript_path.display()
        ),
    )
    .expect("terminal record");

    let identity = read_omp_terminal_session_identity_from_agent_dir(
        &agent_dir,
        "ttys006",
        temp.path(),
        temp.path(),
        std::time::UNIX_EPOCH,
    )
    .expect("OMP transcript identity");
    assert_eq!(identity.0, "019fd39d-a9c3-7000-b87f-5ac5c34a9778");
    assert_eq!(identity.1, transcript_path.to_string_lossy());
}

#[test]
fn zmx_process_identity_parser_recognizes_attached_codex_resume_without_thread_id() {
    let session_name = "S2o-P7n77-G8wrt".to_string();
    let identities = parse_zmx_session_process_identities(
            r#"
52961     1 /home/ghostex/.ghostex/gxserver/package/bin/zmx attach --prompt-editor=monaco S2o-P7n77-G8wrt
52962 52961 -bash
52966 52962 codex --yolo resume
"#
            .trim(),
            std::slice::from_ref(&session_name),
            &format!(
                "  name={session_name}\tpid=52962\tclients=1\tcreated=1782781010\tstart_dir=/home/ghostex/ghostex"
            ),
        );
    /*
    CDXC:SessionIdentity 2026-06-30-11:15:
    Attached remote zmx terminals can run Codex as a shell child without a
    resume thread id argument. The live-process scanner still needs to
    identify the agent so gxserver can project the sidebar agent icon.
    */
    let identity = identities.get(&session_name).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("codex"));
    assert_eq!(identity.agent_session_id, None);
    assert_eq!(identity.agent_session_path, None);
}

#[test]
fn zmx_process_identity_parser_ignores_helper_payload_agent_mentions() {
    let session_name = "S90-P3lv0-G8cl2".to_string();
    let identities = parse_zmx_session_process_identities(
            r#"
23572     1 -zsh
23754 23572 node /Users/person/.local/share/mise/installs/node/24.14.1/bin/codex --yolo
23755 23754 /Users/person/.local/share/mise/installs/node/24.14.1/lib/node_modules/@openai/codex/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex --yolo
34225 23755 /Users/person/.codex/computer-use/Codex Computer Use.app/Contents/SharedSupport/SkyComputerUseClient.app/Contents/MacOS/SkyComputerUseClient turn-ended {"input-messages":["compare codex hotkeys with claude code"]}
"#
            .trim(),
            std::slice::from_ref(&session_name),
            &format!("  name={session_name}\tpid=23572\tclients=1\tcreated=1781317239\tstart_dir=/repo"),
        );
    /*
    CDXC:SessionIdentity 2026-06-21-18:25:
    Rust process identity parsing must copy TypeScript's helper-process guard. Agent labels come from actual executable tokens, not serialized helper payloads that may mention other CLIs in user-owned text.
    */
    let identity = identities.get(&session_name).expect("identity");
    assert_eq!(identity.agent_id.as_deref(), Some("codex"));
    assert_eq!(identity.agent_session_id, None);
    assert_eq!(identity.agent_session_path, None);
}

#[test]
fn send_payload_validation_uses_utf8_byte_cap() {
    assert!(read_interaction_text(Some(&json!("hello")), "sendSessionText").is_ok());
    let error = read_interaction_text(Some(&json!("")), "sendSessionText")
        .expect_err("empty text rejected");
    assert_eq!(error.code, "badRequest");
    let rocket = "\u{1F680}";
    assert!(read_interaction_text(
        Some(&json!(rocket.repeat(GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES / 4))),
        "sendSessionText",
    )
    .is_ok());
    let oversized = "x".repeat(GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES + 1);
    let error = read_interaction_text(Some(&json!(oversized)), "sendSessionText")
        .expect_err("oversized text rejected");
    assert!(error.message.contains("zmx send limit"));
}

#[test]
fn send_result_text_length_matches_javascript_string_length() {
    let result = send_result(
        0,
        json!({ "projectId": "P7abc", "sessionId": "G8def" }),
        "go \u{1F680}",
        false,
        "S7k-P7abc-G8def".to_string(),
    );
    assert_eq!(result["textBytes"], json!(7));
    assert_eq!(result["textLength"], json!(5));
}

#[test]
fn queued_launch_startup_text_is_explicit_and_consumable() {
    let session = json!({
        "launchSettings": {
            "agentLaunchPlan": {
                "startupText": " cursor-agent --yolo\r"
            },
            "runtimeRelevant": {
                "queueProviderStartupText": true
            }
        }
    });
    assert_eq!(
        get_queued_agent_launch_startup_text_for_session(&session),
        Some(" cursor-agent --yolo\r".to_string())
    );
    let consumed =
        launch_settings_with_consumed_agent_launch_startup_text(&session).expect("consumed");
    assert_eq!(
        consumed
            .get("runtimeRelevant")
            .and_then(Value::as_object)
            .and_then(|runtime| runtime.get("queueProviderStartupText")),
        Some(&Value::Bool(false))
    );
}

#[test]
fn startup_text_disposition_never_replays_live_provider_text() {
    assert_eq!(
        decide_startup_text_disposition("exists", Some(" codex --yolo")),
        "discardExistingProvider"
    );
    assert_eq!(
        decide_startup_text_disposition("unknown", Some(" codex --yolo")),
        "discardUnknownProvider"
    );
    assert_eq!(
        decide_startup_text_disposition("missing", Some(" codex --yolo")),
        "queueAfterTerminalReady"
    );
    assert_eq!(decide_startup_text_disposition("missing", None), "none");
}

/// Every text a session's start shows to a process listing: the script or arguments it runs, and
/// the variables it sets (on Windows the start text is in variables too, in base64).
fn shown_by_start(command: &str) -> String {
    #[cfg(windows)]
    {
        use base64::Engine as _;
        let start: Value = serde_json::from_str(&command[command.find('{').unwrap()..]).unwrap();
        let decoded = |text: &str| {
            base64::engine::general_purpose::STANDARD
                .decode(text)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default()
        };
        let environment = start["environment"].as_object().unwrap();
        let startup: String = (0..)
            .map_while(|index| environment.get(&format!("GHOSTEX_NATIVE_STARTUP_{index}")))
            .filter_map(Value::as_str)
            .collect();
        let arguments: String = start["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .map(decoded)
            .collect();
        format!("{command}{}{arguments}", decoded(&startup))
    }
    #[cfg(not(windows))]
    command.to_string()
}

/// A process listing with environments puts what it shows into chats and logs, so neither key of a
/// session may be in what starts it. Failures here must not print one.
#[test]
fn a_started_session_shows_neither_of_its_keys() {
    let temp = tempfile::tempdir().unwrap();
    let auth_dir = temp.path().join("gxserver/auth");
    fs::create_dir_all(&auth_dir).unwrap();
    let security = crate::security::SecurityState::load(&auth_dir, "S7k").unwrap();
    let token = security
        .issue_session_token("P100", "G100", crate::security::SessionRole::Agent, false)
        .unwrap();
    let token_file = security.session_token_file("P100", "G100").unwrap();
    let secret = crate::acp::channel::channel_secret_for_token("main-token", &token).unwrap();
    let secret_file = crate::acp::channel::write_one_shot_channel_secret_file(
        &auth_dir,
        "main-token",
        Some(&token),
        "P100",
        "G100",
    )
    .unwrap()
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            (mode(&secret_file), mode(secret_file.parent().unwrap())),
            (0o600, 0o700)
        );
    }

    let agent = build_zmx_run_command(ZmxRunCommandInput {
        cwd: "/tmp/project".to_string(),
        global_session_ref: Some("S7k:P100:G100".to_string()),
        gxserver_auth_token_file: None,
        gxserver_base_url: None,
        gxserver_protocol_version: Some(1),
        prompt_editor: None,
        session_name: "S7k-P100-G100".to_string(),
        startup_text: "ghostex acp-host --agent claude".to_string(),
        zmx_executable_path: "/repo/zmx".to_string(),
        coordinator_environment: vec![(
            crate::acp::channel::ACP_CHANNEL_SECRET_FILE_ENV,
            secret_file.to_string_lossy().into_owned(),
        )],
        session_token_file: Some(token_file.clone()),
    });
    let terminal = build_zmx_shell_provider_command(ZmxShellProviderCommandInput {
        cwd: "/tmp/project".to_string(),
        global_session_ref: Some("S7k:P100:G100".to_string()),
        gxserver_auth_token_file: None,
        gxserver_base_url: None,
        gxserver_protocol_version: Some(1),
        prompt_editor: None,
        session_name: "S7k-P100-G100".to_string(),
        zmx_executable_path: "/repo/zmx".to_string(),
        session_token_file: Some(token_file.clone()),
    });
    let file_name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
    let marker = crate::security::SESSION_TOKEN_IN_FILE;
    for start in [&agent, &terminal] {
        let shown = shown_by_start(start);
        assert!(shown.contains(&file_name(&token_file)));
        assert!(shown.contains(marker));
        assert!(!shown.contains(&token) && !shown.contains(&secret));
        let without_marker = shown.replace(marker, "");
        assert!(!without_marker.contains("gxs_") && !without_marker.contains("gxacp_"));
    }
    // The host's file is named to the host's start only, and taken away after it.
    let shown = shown_by_start(&agent);
    let named = crate::acp::channel::ACP_CHANNEL_SECRET_FILE_ENV;
    assert!(shown.contains(&file_name(&secret_file)));
    assert!(
        shown.contains(&format!("\nunset {named}"))
            || shown.contains(&format!("Remove-Item -LiteralPath 'Env:{named}'"))
    );
}

/// A fork of a GBot API chat runs in that chat's sandbox without its mark in the settings, so the
/// start reads it from the command; the key would else be in the folder the sandbox closes.
#[test]
fn a_start_in_an_api_chats_sandbox_is_known_by_its_command() {
    use crate::agents::starts_in_api_chat_sandbox;
    let profile = crate::acp::spec::AcpLaunchProfile {
        gbot_api_chat: true,
        ..Default::default()
    };
    for family in ["claude", "codex"] {
        let host = |profile: &crate::acp::spec::AcpLaunchProfile| {
            crate::acp::spec::build_acp_host_launch_command_with_profile(
                family,
                None,
                None,
                None,
                &[],
                None,
                None,
                false,
                false,
                profile,
            )
        };
        assert!(starts_in_api_chat_sandbox(&host(&profile)));
        assert!(!starts_in_api_chat_sandbox(&host(&Default::default())));
    }
    assert!(starts_in_api_chat_sandbox(
        "codex -c 'default_permissions=\"ghostex-gbot-api-0123\"'"
    ));
    assert!(!starts_in_api_chat_sandbox(
        "codex -c 'default_permissions=\"ghostex-home-0123\"'"
    ));
}
