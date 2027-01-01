use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::paths::get_gxserver_paths;

use super::api::{
    install_agent_hooks, read_agent_hook_status, repair_installed_agent_hook_paths,
    uninstall_agent_hooks,
};
use super::config::{
    all_hook_events, HookDefinition, HookPaths, AMP_PLUGIN_MARKER, NOTIFY_HOOK_MARKER,
    NOTIFY_HOOK_VERSION, OMP_EXTENSION_MARKER, OPENCODE_PLUGIN_MARKER, PI_EXTENSION_MARKER,
};
use super::event_mapping::activity_for_hook_event;
use super::install::{
    ghostex_theme_file, inspect_agent_hook_installation, install_agent_hook,
    install_ghostex_opencode_theme, install_notify_hook, is_notify_hook_current,
    json_contains_hook_command, migrate_hook_session_sidecars, read_json_object, remove_json_hook,
    remove_retired_opencode_plugin, set_executable_permissions, uninstall_marked_yaml_hook,
    uninstall_plugin_file_hook,
};
use super::notify_runtime::{read_hook_state, read_state_string, run_notify_hook};
use super::plugin_sources::{
    build_plugin_file_source, command_for_agent, shell_quote, yaml_double_quote,
};
use super::probing::{command_exists, decode_base64_text, path_string, read_file_text};
use super::resolution::{provider_hook_paths, text_contains_ghostex_owned_hook_command};
use super::statusline::{install_statusline_hook, statusline_command};

#[test]
fn hook_status_uses_home_scoped_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let status = read_agent_hook_status(
        &paths,
        json!({ "agentIds": ["qoder"], "autoUpgradeInstalled": false })
            .as_object()
            .expect("params"),
    )
    .expect("status");
    assert_eq!(status.get("type"), Some(&json!("agentHookStatus")));
    assert!(status
        .get("notifyHookPath")
        .and_then(Value::as_str)
        .expect("notify path")
        .starts_with(temp.path().to_str().expect("temp path")));
}

#[test]
fn hook_status_reports_profile_only_provider_hook_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::from_paths(&paths);
    seed_real_cli(&hook_paths.home_dir, "claude");
    write_test_executable(&temp.path().join(".local").join("bin").join("claude"));
    install_notify_hook(&hook_paths).expect("notify hook");
    let profile_path = temp
        .path()
        .join(".claude-profiles")
        .join("work")
        .join("settings.json");
    let claude = HookDefinition {
        agent_id: "claude",
        cli_command: "claude",
    };
    let command = command_for_agent(&claude, &hook_paths.notify_hook_path);
    // A current install must carry the whole shipped event catalog, so the
    // fixture registers every event Ghostex writes for Claude today.
    let hooks = all_hook_events("claude")
        .into_iter()
        .map(|event_name| {
            (
                event_name.to_string(),
                json!([{ "hooks": [{ "type": "command", "command": command,
                    "timeout": super::config::nested_event_timeout("claude", event_name) }] }]),
            )
        })
        .collect::<serde_json::Map<String, Value>>();
    install_statusline_hook(&hook_paths).expect("statusline hook");
    write_test_file(
        &profile_path,
        &format!(
            "{}\n",
            json!({
                "hooks": Value::Object(hooks),
                "statusLine": {
                    "type": "command",
                    "command": statusline_command(&hook_paths, None),
                    "padding": 0,
                },
            })
        ),
    );
    let expected_paths = provider_hook_paths("claude", &hook_paths)
        .iter()
        .map(|path| path_string(path))
        .collect::<Vec<_>>();
    assert!(json_contains_hook_command(
        &read_json_object(&read_file_text(&profile_path)),
        &command
    ));
    let claude_paths = provider_hook_paths("claude", &hook_paths);
    let inspection = inspect_agent_hook_installation(&claude, &hook_paths, &claude_paths);
    assert!(is_notify_hook_current(
        &hook_paths,
        &read_file_text(&hook_paths.notify_hook_path)
    ));
    assert!(inspection.current_hook_installed);

    let status = read_agent_hook_status(
        &paths,
        json!({ "agentIds": ["claude"], "autoUpgradeInstalled": false })
            .as_object()
            .expect("params"),
    )
    .expect("status");
    let row = status
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("claude row");
    assert_eq!(row.get("status"), Some(&json!("installed")));
    assert_eq!(row.get("hookInstalled"), Some(&json!(true)));
    assert_eq!(row.get("paths"), Some(&json!(expected_paths)));
    assert!(row
        .get("paths")
        .and_then(Value::as_array)
        .expect("paths")
        .contains(&json!(path_string(&profile_path))));
}

#[test]
fn hook_status_detects_stale_profile_only_provider_hook() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    write_test_executable(&temp.path().join(".local").join("bin").join("codex"));
    let profile_path = temp
        .path()
        .join(".codex-profiles")
        .join("work")
        .join("hooks.json");
    write_test_file(
        &profile_path,
        r#"{"ghostex":{"command":"legacy ~/.ghostexterm/agent-shell-notify.sh","agent":"codex"}}"#,
    );

    let status = read_agent_hook_status(
        &paths,
        json!({ "agentIds": ["codex"], "autoUpgradeInstalled": false })
            .as_object()
            .expect("params"),
    )
    .expect("status");
    let row = status
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("codex row");
    assert_eq!(row.get("status"), Some(&json!("updateRequired")));
    assert_eq!(row.get("hookInstalled"), Some(&json!(false)));
    assert!(row
        .get("paths")
        .and_then(Value::as_array)
        .expect("paths")
        .contains(&json!(path_string(&profile_path))));
}

#[test]
fn hook_status_uses_pi_agent_extension_before_legacy_root_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::from_paths(&paths);
    seed_real_cli(&hook_paths.home_dir, "pi");
    write_test_executable(&temp.path().join(".local").join("bin").join("pi"));
    install_notify_hook(&hook_paths).expect("notify hook");
    let pi = HookDefinition {
        agent_id: "pi",
        cli_command: "pi",
    };
    let legacy_root_extension_path = temp
        .path()
        .join(".pi")
        .join("extensions")
        .join("ghostex-session.ts");
    let agent_extension_path = temp
        .path()
        .join(".pi")
        .join("agent")
        .join("extensions")
        .join("ghostex-session.ts");
    write_test_file(
        &agent_extension_path,
        &format!(
            "// {PI_EXTENSION_MARKER} v10\nconst hook = \"{}\";\n",
            path_string(&hook_paths.notify_hook_path)
        ),
    );
    write_test_file(
        &legacy_root_extension_path,
        &format!("// {PI_EXTENSION_MARKER} v7\n"),
    );

    let provider_paths = provider_hook_paths("pi", &hook_paths);
    let inspection = inspect_agent_hook_installation(&pi, &hook_paths, &provider_paths);
    assert!(inspection.current_hook_installed);
    assert_eq!(
        provider_paths.first().map(|path| path_string(path)),
        Some(path_string(&agent_extension_path))
    );
    assert!(provider_paths.contains(&legacy_root_extension_path));

    let status = read_agent_hook_status(
        &paths,
        json!({ "agentIds": ["pi"], "autoUpgradeInstalled": false })
            .as_object()
            .expect("params"),
    )
    .expect("status");
    let row = status
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("pi row");
    assert_eq!(row.get("status"), Some(&json!("installed")));
    assert_eq!(row.get("hookInstalled"), Some(&json!(true)));
    assert!(row
        .get("paths")
        .and_then(Value::as_array)
        .expect("paths")
        .contains(&json!(path_string(&legacy_root_extension_path))));
}

#[test]
fn hook_status_reports_legacy_pi_agent_extension_as_update_required() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::new(paths.home_dir.clone());
    seed_real_cli(&hook_paths.home_dir, "pi");
    write_test_executable(&temp.path().join(".local").join("bin").join("pi"));
    install_notify_hook(&hook_paths).expect("notify hook");
    let legacy_agent_extension_path = temp
        .path()
        .join(".pi")
        .join("agent")
        .join("extensions")
        .join("ghostex-session")
        .join("index.ts");
    write_test_file(
        &legacy_agent_extension_path,
        &format!("// {PI_EXTENSION_MARKER} v2\n"),
    );

    let status = read_agent_hook_status(
        &paths,
        json!({ "agentIds": ["pi"], "autoUpgradeInstalled": false })
            .as_object()
            .expect("params"),
    )
    .expect("status");
    let row = status
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("pi row");
    assert_eq!(row.get("status"), Some(&json!("updateRequired")));
    assert_eq!(row.get("hookInstalled"), Some(&json!(false)));
}

/// An OMP extension installed before question/approval forwarding or ordered hook delivery
/// (markers v4 to v10) is rewritten by the status read the desktop makes before every agent launch.
#[test]
fn hook_status_upgrades_an_omp_extension_installed_before_ask_and_approval_forwarding() {
    for previous in ["v4", "v5", "v6", "v7", "v8", "v9", "v10"] {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let hook_paths = HookPaths::from_paths(&paths);
        seed_real_cli(&hook_paths.home_dir, "omp");
        write_test_executable(&temp.path().join(".local").join("bin").join("omp"));
        install_notify_hook(&hook_paths).expect("notify hook");
        let extension_path = provider_hook_paths("omp", &hook_paths)
            .into_iter()
            .next()
            .expect("omp extension path");
        write_test_file(
            &extension_path,
            &format!(
                "// {OMP_EXTENSION_MARKER} {previous}\nconst hook = \"{}\";\n",
                path_string(&hook_paths.notify_hook_path)
            ),
        );

        let status = read_agent_hook_status(
            &paths,
            json!({ "agentIds": ["omp"] }).as_object().expect("params"),
        )
        .expect("status");
        assert!(
            status["autoUpgradedPaths"]
                .as_array()
                .is_some_and(|upgraded| upgraded.contains(&json!(path_string(&extension_path)))),
            "{previous}: {status}"
        );
        assert_eq!(
            status["agents"][0]["status"],
            json!("installed"),
            "{previous}"
        );
        assert_eq!(
            read_file_text(&extension_path),
            build_plugin_file_source("omp", &hook_paths.notify_hook_path),
            "{previous}"
        );
        assert!(
            read_file_text(&extension_path).contains("sendHook(\"PermissionRequest\""),
            "{previous}"
        );
        assert!(
            read_file_text(&extension_path)
                .contains("callInputs.set(id, (event as { input?: unknown }).input)"),
            "{previous}"
        );
    }
}

#[cfg(unix)]
#[test]
fn omp_extension_delivers_hooks_in_event_order_without_blocking_handlers() {
    for answer in ["approved", "denied", "aborted"] {
        let delivered = omp_dialog_hook_sequence(answer, false);
        let order: Vec<Value> = delivered
            .iter()
            .map(|payload| json!([payload["hook_event_name"], payload["tool_use_id"]]))
            .collect();
        assert_eq!(
            Value::Array(order),
            json!([
                ["SessionStart", null],
                ["UserPromptSubmit", null],
                ["PreToolUse", "first"],
                ["PermissionRequest", "first"],
                ["post_approval_response", "first"],
                ["SubagentStart", "second"],
                ["PreToolUse", "third"],
                ["PermissionRequest", "second"],
                ["post_approval_response", "second"],
                ["PostToolUse", "first"],
                ["PreToolUse", "unrestricted"],
                ["PostToolUse", "unrestricted"],
                ["PermissionRequest", "third"],
                ["post_approval_response", "third"],
                ["SubagentStop", "second"],
                ["PostToolUse", "third"],
                [
                    if answer == "aborted" {
                        "Interrupt"
                    } else {
                        "Stop"
                    },
                    null
                ],
            ]),
            "answer: {answer}"
        );
    }
}

#[cfg(unix)]
#[test]
fn omp_extension_drains_hooks_before_explicit_shutdown() {
    for held in [false, true] {
        let delivered = omp_dialog_hook_sequence(if held { "aborted" } else { "approved" }, true);
        let order: Vec<Value> = delivered
            .iter()
            .map(|payload| json!([payload["hook_event_name"], payload["tool_use_id"]]))
            .collect();
        let expected = if held {
            json!([
                ["SessionStart", null],
                ["UserPromptSubmit", null],
                ["PreToolUse", "first"],
                ["PermissionRequest", "first"],
                ["PreToolUse", "unrestricted"],
                ["PostToolUse", "unrestricted"],
                ["Interrupt", null],
            ])
        } else {
            json!([
                ["SessionStart", null],
                ["UserPromptSubmit", null],
                ["PreToolUse", "first"],
                ["PostToolUse", "first"],
                ["Stop", null],
            ])
        };
        assert_eq!(Value::Array(order), expected, "held: {held}");
    }
}

#[cfg(unix)]
/// CDXC:AgentHooks 2026-11-07 WHY:
/// PR #469's hook-order tests run real `bun` processes, and on 2026-11-07 one sat at 0% CPU for 14 minutes and held up every other thread's test run (kache's runner runs one test job at a time). The driver is killed after `limit` and the test fails with what it printed, so these tests can never hang.
fn output_within(
    mut command: std::process::Command,
    limit: std::time::Duration,
) -> std::process::Output {
    use std::io::Read;
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run generated extension with bun");
    let mut stdout = child.stdout.take().expect("stdout");
    let mut stderr = child.stderr.take().expect("stderr");
    let out = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let err = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        bytes
    });
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for bun") {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "the generated extension did not finish within {limit:?}:\n{}",
                String::from_utf8_lossy(&err.join().unwrap_or_default())
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    }
}

/// Execute the generated extension once; the server tests replay these received payloads too.
#[cfg(unix)]
pub(crate) fn omp_dialog_hook_sequence(answer: &str, shutdown: bool) -> Vec<Value> {
    let temp = tempfile::tempdir().expect("tempdir");
    let notify = temp.path().join("notify");
    // The extension starts the hook through /bin/bash (CDXC:AgentHooks 2026-12-17), so the hook is
    // a bash script that hands the payload to the Bun recorder beside it.
    write_test_file(
        &notify,
        "#!/bin/bash\nexec bun \"$(dirname \"$0\")/notify.ts\"\n",
    );
    write_test_file(
        &temp.path().join("notify.ts"),
        r#"import { appendFileSync, existsSync } from "node:fs";

const payload = JSON.parse(await Bun.stdin.text());
const event = payload.hook_event_name;
if (event === "PreToolUse" || event === "SubagentStart") {
  // The driver must finish emitting events before a start hook can finish.
  // Bounded, so a driver that died early never leaves this hook running.
  const giveUp = Date.now() + 20000;
  while (!existsSync(process.env.GHOSTEX_HOOK_RELEASE_FILE)) {
    if (Date.now() > giveUp) process.exit(1);
    await Bun.sleep(5);
  }
  await Bun.sleep(250);
} else if (event === "post_approval_response") {
  await Bun.sleep(80);
}
appendFileSync(
  process.env.GHOSTEX_HOOK_ORDER_FILE,
  JSON.stringify(payload) + "\n",
);
"#,
    );
    set_executable_permissions(&notify).expect("chmod notify hook");
    write_test_file(
        &temp.path().join("extension.ts"),
        &build_plugin_file_source("omp", &notify),
    );
    write_test_file(
        &temp.path().join("driver.ts"),
        r#"import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import extension from "./extension.ts";

const handlers = new Map();
extension({ on: (name, handler) => handlers.set(name, handler) });
const ctx = {
  cwd: process.cwd(),
  sessionManager: {
    getSessionId: () => "hook-order-session",
    getSessionFile: () => "transcript.jsonl",
  },
};
const emit = async (name, event = {}) => {
  assert(handlers.has(name), `missing handler: ${name}`);
  await handlers.get(name)(event, ctx);
};
const count = 17;
const watchdog = setTimeout(() => {
  console.error("hook delivery timed out or an event handler waited for a hook process");
  process.exit(1);
}, 15000);
try {
  await emit("session_start");
  await emit("before_agent_start", { prompt: "Check hook order" });
  const shutdown = process.env.GHOSTEX_TEST_SHUTDOWN === "1";
  const aborted = process.env.GHOSTEX_TEST_ANSWER === "aborted";
  const denied = process.env.GHOSTEX_TEST_ANSWER === "denied";
  if (shutdown) {
    const first = { toolCallId: "first", toolName: "bash" };
    await emit("tool_execution_start", first);
    if (aborted) {
      await emit("tool_approval_requested", first);
      await emit("tool_execution_start", { toolCallId: "unrestricted", toolName: "bash" });
      await emit("tool_execution_end", { toolCallId: "unrestricted", toolName: "bash" });
    } else {
      await emit("tool_execution_end", first);
    }
    await emit("agent_end", { messages: aborted ? [{ role: "assistant", stopReason: "aborted" }] : [] });
    writeFileSync(process.env.GHOSTEX_HOOK_RELEASE_FILE, "");
    // The runner awaits registered shutdown handlers, then the explicit quit ends the process.
    await handlers.get("session_shutdown")?.({}, ctx);
    const rows = existsSync(process.env.GHOSTEX_HOOK_ORDER_FILE)
      ? readFileSync(process.env.GHOSTEX_HOOK_ORDER_FILE, "utf8").trim().split("\n").filter(Boolean).map(JSON.parse)
      : [];
    console.log(JSON.stringify(rows));
    process.exit(0);
  }
  const first = { toolCallId: "first", toolName: "bash", input: { command: "true" } };
  const second = { toolCallId: "second", toolName: "Task", input: { task: "Check" } };
  const third = { toolCallId: "third", toolName: "bash", input: { command: "true" } };
  for (const call of [first, second, third]) await emit("tool_call", call);
  await emit("tool_execution_start", first);
  await emit("tool_approval_requested", first);
  await emit("tool_execution_start", second);
  await emit("tool_approval_requested", second);
  await emit("tool_execution_start", third);
  await emit("tool_approval_requested", third);
  const answer = (call) => ({
    ...call, approved: !aborted && !denied,
    reason: aborted ? "dialog aborted" : denied ? "denied by user" : undefined,
  });
  await emit("tool_approval_resolved", answer(first));
  // The first answered call ends while the second dialog is already open.
  await emit("tool_execution_end", first);
  const unrestricted = { toolCallId: "unrestricted", toolName: "bash" };
  await emit("tool_execution_start", unrestricted);
  await emit("tool_execution_end", unrestricted);
  await emit("tool_approval_resolved", answer(second));
  await emit("tool_execution_end", second);
  await emit("tool_approval_resolved", answer(third));
  await emit("tool_execution_end", third);
  await emit("agent_end", { messages: aborted ? [{ role: "assistant", stopReason: "aborted" }] : [] });
  // A hook cannot complete a start until every handler above has returned.
  writeFileSync(process.env.GHOSTEX_HOOK_RELEASE_FILE, "");
  let received = [];
  while (received.length < count) {
    await Bun.sleep(5);
    if (existsSync(process.env.GHOSTEX_HOOK_ORDER_FILE)) {
      received = readFileSync(process.env.GHOSTEX_HOOK_ORDER_FILE, "utf8")
        .trim().split("\n").filter(Boolean).map((line) => JSON.parse(line));
    }
  }
  console.log(JSON.stringify(received));
} finally {
  clearTimeout(watchdog);
}
// Without a shutdown the extension's chat channel keeps running, as in a live OMP, which would
// keep this process alive; the driver has its answer, so it ends here.
process.exit(0);
"#,
    );
    let mut driver = std::process::Command::new("bun");
    driver
        .arg(temp.path().join("driver.ts"))
        .current_dir(temp.path())
        .env_remove("GHOSTEX_OMP_HOOKS_DISABLED")
        .env("GHOSTEX_HOOK_ORDER_FILE", temp.path().join("order.jsonl"))
        .env("GHOSTEX_HOOK_RELEASE_FILE", temp.path().join("release"))
        .env("GHOSTEX_TEST_ANSWER", answer)
        .env("GHOSTEX_TEST_SHUTDOWN", if shutdown { "1" } else { "0" });
    let output = output_within(driver, std::time::Duration::from_secs(60));
    println!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(
        output.status.success(),
        "generated extension failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("received hook payloads")
}

#[test]
fn notify_hook_current_requires_marker_and_resolved_state_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let hook_paths = HookPaths::new(temp.path().to_path_buf());
    let hook_path = hook_paths.notify_hook_path.clone();
    write_test_file(
        &hook_path,
        &format!(
            "#!/bin/zsh\n# {NOTIFY_HOOK_MARKER} v{NOTIFY_HOOK_VERSION}\nDEFAULT_HOOK_STATE_DIR={}\n",
            shell_quote(&path_string(&hook_paths.hook_state_directory))
        ),
    );
    assert!(is_notify_hook_current(
        &hook_paths,
        &read_file_text(&hook_path)
    ));

    write_test_file(
        &hook_path,
        &format!(
            "#!/bin/zsh\n# {NOTIFY_HOOK_MARKER} v{NOTIFY_HOOK_VERSION}\nDEFAULT_HOOK_STATE_DIR='/stale/ghostex/state'\n"
        ),
    );
    assert!(!is_notify_hook_current(
        &hook_paths,
        &read_file_text(&hook_path)
    ));
}

#[test]
fn codex_stop_persists_attention_in_the_hook_sidecar() {
    assert_eq!(
        activity_for_hook_event("codex", "Stop", &json!({})),
        Some("attention".to_string())
    );
    assert_eq!(
        activity_for_hook_event("codex", "SessionEnd", &json!({})),
        Some("idle".to_string())
    );
}

/// OMP's `ask` waits for the user as Claude's AskUserQuestion does; its other tools, the same event
/// of other agents' ask tools (which raise their wait through a PermissionRequest or a stop) and
/// OMP's approval pair keep their mapping.
#[test]
fn an_omp_ask_needs_the_user_and_other_pre_tool_events_keep_working() {
    let pre = |agent: &str, tool: &str| {
        activity_for_hook_event(agent, "PreToolUse", &json!({ "tool_name": tool }))
    };
    assert_eq!(pre("omp", "ask"), Some("attention".to_string()));
    assert_eq!(pre("omp", "bash"), Some("working".to_string()));
    assert_eq!(
        pre("claude", "AskUserQuestion"),
        Some("working".to_string())
    );
    assert_eq!(
        pre("codex", "request_user_input"),
        Some("working".to_string())
    );
    assert_eq!(pre("pi", "ask"), Some("working".to_string()));
    assert_eq!(
        activity_for_hook_event("omp", "PermissionRequest", &json!({ "tool_name": "bash" })),
        Some("attention".to_string())
    );
    assert_eq!(
        activity_for_hook_event("omp", "post_approval_response", &json!({})),
        Some("working".to_string())
    );
}

/// Rovo Dev's `on_tool_permission` fires while it waits for the user to allow a tool, the wait
/// Claude's and Codex's PermissionRequest report; its finished and failed turns stay idle.
#[test]
fn rovo_devs_tool_permission_request_needs_the_user() {
    let activity = |event: &str| {
        activity_for_hook_event(
            "rovodev",
            event,
            &json!({
                "session_id": "5f0c2a8e-1b7d-4c39-9e64-2d8a7b3f1c05",
                "transcript_path": null,
                "cwd": "/tmp/project",
                "timestamp": "2026-12-21T04:30:00.000000+00:00",
                "hook_event_name": event,
                "attributes": {}
            }),
        )
    };
    assert_eq!(
        activity("on_tool_permission"),
        Some("attention".to_string())
    );
    assert_eq!(activity("on_complete"), Some("idle".to_string()));
    assert_eq!(activity("on_error"), Some("idle".to_string()));
}

#[test]
fn hook_session_sidecar_migration_keeps_the_newest_identity_rows() {
    let temp = tempfile::tempdir().expect("tempdir");
    let source_directory = temp.path().join("legacy").join("agent-hooks");
    let destination_directory = temp.path().join("current").join("agent-hooks");
    let file_name = "codex-hook-sessions.json";
    write_test_file(
        &source_directory.join(file_name),
        &format!(
            "{}\n",
            json!({
                "sessions": {
                    "incoming": { "updatedAt": 20.0, "surfaceId": "surface-a" },
                    "shared": { "updatedAt": 10.0, "surfaceId": "legacy" }
                }
            })
        ),
    );
    write_test_file(
        &destination_directory.join(file_name),
        &format!(
            "{}\n",
            json!({
                "sessions": {
                    "shared": { "updatedAt": 30.0, "surfaceId": "current" }
                }
            })
        ),
    );

    let migrated = migrate_hook_session_sidecars(&source_directory, &destination_directory)
        .expect("migrate sidecars");
    assert_eq!(
        migrated,
        vec![path_string(&destination_directory.join(file_name))]
    );
    let result = read_json_object(&read_file_text(&destination_directory.join(file_name)));
    assert_eq!(
        result["sessions"]["incoming"]["surfaceId"],
        json!("surface-a")
    );
    assert_eq!(result["sessions"]["shared"]["surfaceId"], json!("current"));
}

#[test]
fn install_writes_notify_hook_without_payload_content() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let result = install_agent_hooks(
        &paths,
        json!({ "agentIds": ["qoder"] })
            .as_object()
            .expect("params"),
    )
    .expect("install");
    let installed = result
        .get("installedPaths")
        .and_then(Value::as_array)
        .expect("installed paths");
    // The shared notify hook and Claude statusline script.
    assert_eq!(installed.len(), 2);
    let hook_text = fs::read_to_string(installed[0].as_str().expect("path")).expect("hook");
    assert!(hook_text.contains(NOTIFY_HOOK_MARKER));
    assert!(!hook_text.contains("firstUserMessage"));
    assert!(!hook_text.contains("rawTitle"));
}

/// A `claude -p` that a program started from a Ghostex terminal spawned inherits the pane's
/// session ref, so its SessionStart named its own conversation as the session's (user report
/// 2026-10-30). The session's own interactive Claude is not headless and keeps reporting.
#[test]
fn a_headless_claude_hook_never_names_the_sessions_conversation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state_path = temp.path().join("session.state");
    let hook_store = temp.path().join("hook-store");
    let saved = [
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_PID",
        "CLAUDE_JOB_DIR",
        "CLAUDE_CODE_SESSION_KIND",
        "GHOSTEX_GXSERVER_BASE_URL",
        "GHOSTEX_GLOBAL_SESSION_REF",
    ]
    .map(|key| (key, std::env::var_os(key)));
    for (key, _) in &saved {
        std::env::remove_var(key);
    }
    std::env::set_var("CLAUDE_CODE_ENTRYPOINT", "sdk-cli");
    let answer = run_notify_hook(vec![
        path_string(&state_path),
        json!({
            "agent": "claude",
            "hook_event_name": "SessionStart",
            "source": "startup",
            "session_id": "0a1a3b9b-12c2-45cb-8eb9-398303ade53f",
            "transcript_path": "/tmp/0a1a3b9b-12c2-45cb-8eb9-398303ade53f.jsonl"
        })
        .to_string(),
        path_string(&hook_store),
    ]);
    for (key, value) in saved {
        match value {
            Some(value) => std::env::set_var(key, value),
            None => std::env::remove_var(key),
        }
    }
    assert!(answer.expect("notify helper").is_none());
    assert!(
        !state_path.exists(),
        "a headless Claude's hook must not record a conversation for the session"
    );
    assert!(!hook_store.join("claude-hook-sessions.json").exists());
}

#[test]
fn notify_hook_helper_records_working_status_and_first_prompt() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state_path = temp.path().join("session.state");
    let hook_store = temp.path().join("hook-store");
    assert!(
        run_notify_hook(vec![
            path_string(&state_path),
            json!({
                "agent": "codex",
                "event": "UserPromptSubmit",
                "hook_event_name": "UserPromptSubmit",
                "prompt": "Please fix flaky tests",
                "session_id": "codex-session-1"
            })
            .to_string(),
            path_string(&hook_store),
        ])
        .expect("notify helper")
        .is_none(),
        "a codex event never answers with coordinator context"
    );
    let state = read_hook_state(&state_path);
    assert_eq!(
        read_state_string(&state, "status").as_deref(),
        Some("working")
    );
    assert_eq!(read_state_string(&state, "agent").as_deref(), Some("codex"));
    assert_eq!(
        read_state_string(&state, "agentSessionId").as_deref(),
        Some("codex-session-1")
    );
    assert_eq!(
        decode_base64_text(
            read_state_string(&state, "firstUserMessageBase64")
                .as_deref()
                .expect("first prompt")
        ),
        "Please fix flaky tests"
    );
    assert_eq!(
        read_state_string(&state, "pendingFirstPromptAutoRenamePrompt").as_deref(),
        Some("Please fix flaky tests")
    );
}

#[test]
fn uninstall_agent_hooks_removes_notify_and_flat_json_without_autoupgrade() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::new(paths.home_dir.clone());
    write_test_file(&hook_paths.notify_hook_path, "#!/bin/zsh\n# old notify\n");
    let cursor_path = temp.path().join(".cursor").join("hooks.json");
    write_test_file(
        &cursor_path,
        &format!(
            "{}\n",
            json!({
                "hooks": {
                    "beforeSubmitPrompt": [
                        { "command": format!("node {}/.ghostexterm/agent-shell-notify.sh", temp.path().display()) },
                        { "command": "user-managed-cursor-hook" }
                    ]
                },
                "version": 1
            })
        ),
    );

    let result = uninstall_agent_hooks(
        &paths,
        json!({ "agentIds": ["cursor"] })
            .as_object()
            .expect("params"),
    )
    .expect("uninstall");
    let removed = result
        .get("removedPaths")
        .and_then(Value::as_array)
        .expect("removed paths");
    assert!(removed.contains(&json!(path_string(&cursor_path))));
    assert!(removed.contains(&json!(path_string(&hook_paths.notify_hook_path))));
    assert!(result.get("autoUpgradedPaths").is_none());
    assert_eq!(result.get("type"), Some(&json!("agentHookStatus")));
    assert!(!hook_paths.notify_hook_path.exists());
    let cursor_text = fs::read_to_string(cursor_path).expect("cursor config");
    assert!(!cursor_text.contains("agent-shell-notify"));
    assert!(cursor_text.contains("user-managed-cursor-hook"));
}

#[test]
fn rovo_dev_hooks_go_into_the_rovo_cli_config() {
    let temp = tempfile::tempdir().expect("tempdir");
    let hook_paths = HookPaths::new(temp.path().to_path_buf());
    let rovo_config = temp.path().join(".rovo").join("config.yml");
    assert_eq!(
        provider_hook_paths("rovodev", &hook_paths),
        vec![rovo_config.clone()]
    );

    // An existing Rovo Dev CLI config keeps its hooks for `acli rovodev` sessions.
    let acli_config = temp.path().join(".rovodev").join("config.yml");
    write_test_file(&acli_config, "agent:\n  modelId: auto\n");
    assert_eq!(
        provider_hook_paths("rovodev", &hook_paths),
        vec![rovo_config, acli_config]
    );
}

#[test]
fn rovo_dev_cli_config_keeps_its_hooks_and_the_notify_script() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::from_paths(&paths);
    // Install re-probes PATH, so the fake `rovo` must be executable to count as installed on Linux.
    write_test_executable(&temp.path().join(".local").join("bin").join("rovo"));
    let rovo_config = temp.path().join(".rovo/config.yml");
    let acli_config = temp.path().join(".rovodev/config.yml");
    write_test_file(&acli_config, "agent:\n  modelId: auto\n");
    let params = |agent: &str| {
        json!({ "agentIds": [agent] })
            .as_object()
            .cloned()
            .expect("params")
    };

    install_agent_hooks(&paths, &params("rovodev")).expect("install");
    let notify_path = path_string(&hook_paths.notify_hook_path);
    for config in [&rovo_config, &acli_config] {
        assert_eq!(
            read_file_text(config).matches(&notify_path).count(),
            3,
            "{config:?}: one hook per event"
        );
    }

    // Only `acli rovodev` still runs the notify script, so removing another agent's hooks keeps it.
    fs::remove_file(&rovo_config).expect("remove rovo config");
    uninstall_agent_hooks(&paths, &params("qoder")).expect("uninstall qoder");
    assert!(hook_paths.notify_hook_path.is_file());

    uninstall_agent_hooks(&paths, &params("rovodev")).expect("uninstall rovodev");
    assert!(!read_file_text(&acli_config).contains(&notify_path));
    assert!(read_file_text(&acli_config).contains("modelId: auto"));
}

#[test]
fn uninstall_marked_yaml_matches_typescript_missing_end_marker_behavior() {
    let temp = tempfile::tempdir().expect("tempdir");
    let rovodev = HookDefinition {
        agent_id: "rovodev",
        cli_command: "acli",
    };
    let yaml_path = temp.path().join("config.yml");
    let yaml_text = "user_before: true\n# ghostex hooks rovodev begin\nnotify: ~/.ghostex/hooks/agent-shell-notify.sh\nuser_after: true\n";
    write_test_file(&yaml_path, yaml_text);

    let removed =
        uninstall_marked_yaml_hook(&rovodev, vec![yaml_path.clone()]).expect("yaml uninstall");
    assert_eq!(removed, vec![path_string(&yaml_path)]);
    assert_eq!(
        fs::read_to_string(&yaml_path).expect("yaml text"),
        "user_before: true\n"
    );
}

#[test]
fn rovo_dev_hooks_join_the_users_event_hooks_and_survive_rovo_dev_rewriting_the_config() {
    let temp = tempfile::tempdir().expect("tempdir");
    let hook_paths = HookPaths::new(temp.path().to_path_buf());
    let rovodev = HookDefinition {
        agent_id: "rovodev",
        cli_command: "rovo",
    };
    let config = provider_hook_paths("rovodev", &hook_paths)[0].clone();
    let config_paths = vec![config.clone()];
    let command = command_for_agent(&rovodev, &hook_paths.notify_hook_path);
    let entry = format!("- command: {}", yaml_double_quote(&command));
    let user = "eventHooks:\n  logFile: ~/.rovo/event_hooks.log\n  events:\n    - name: on_complete\n      commands:\n        - command: afplay /System/Library/Sounds/Glass.aiff\n";
    // What an earlier Ghostex wrote: a second `eventHooks:` after the user's, which YAML reads
    // instead of theirs.
    write_test_file(
        &config,
        &format!(
            "{user}# ghostex hooks rovodev begin\neventHooks:\n  events:\n    - name: on_complete\n      commands:\n        {entry}\n# ghostex hooks rovodev end\n"
        ),
    );

    install_agent_hook(&rovodev, &hook_paths).expect("install");
    let text = read_file_text(&config);
    assert_eq!(text.matches("eventHooks:").count(), 1, "{text}");
    assert!(
        text.contains("afplay /System/Library/Sounds/Glass.aiff"),
        "{text}"
    );
    assert_eq!(
        text.matches(&entry).count(),
        3,
        "one command per event: {text}"
    );
    assert!(
        inspect_agent_hook_installation(&rovodev, &hook_paths, &config_paths)
            .current_hook_installed
    );

    // Rovo Dev's rewrite on its next start: no comments, list items at their key's indent and
    // the command folded onto a second line.
    let (head, tail) = command.split_at(command.rfind(' ').expect("space"));
    let folded = format!("{head}\n        {}", tail.trim_start());
    let rewritten = format!(
        "eventHooks:\n  logFile: ~/.rovo/event_hooks.log\n  events:\n  - name: on_complete\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: afplay /System/Library/Sounds/Glass.aiff\n    - command: {folded}\n  - name: on_error\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: {folded}\n  - name: on_tool_permission\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: {folded}\n"
    );
    write_test_file(&config, &rewritten);
    let inspection = inspect_agent_hook_installation(&rovodev, &hook_paths, &config_paths);
    assert!(inspection.current_hook_installed && inspection.ghostex_hook_present);

    uninstall_marked_yaml_hook(&rovodev, config_paths).expect("uninstall");
    let text = read_file_text(&config);
    assert!(!text_contains_ghostex_owned_hook_command(&text), "{text}");
    assert_eq!(
        text,
        "eventHooks:\n  logFile: ~/.rovo/event_hooks.log\n  events:\n  - name: on_complete\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: afplay /System/Library/Sounds/Glass.aiff\n"
    );
}

/// The notify script, with a stand-in for gxserver that keeps the payload it is given
/// (`agent-hook-notify <state> <payload> <dir>`) in the returned file.
#[cfg(unix)]
fn recording_notify_script(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let received = dir.join("received");
    let helper = dir.join("gxserver");
    write_test_file(
        &helper,
        &format!(
            "#!/bin/sh\nprintf '%s' \"$3\" > {}\n",
            shell_quote(&path_string(&received))
        ),
    );
    set_executable_permissions(&helper).expect("chmod helper");
    let script = dir.join("agent-shell-notify.sh");
    write_test_file(
        &script,
        &super::plugin_sources::build_notify_hook_script(&path_string(&helper), &dir.join("state")),
    );
    (script, received)
}

#[cfg(unix)]
fn notify_script_command(script: &Path, dir: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("/bin/bash");
    command
        .arg(script)
        .env("GHOSTEX_AGENT", "rovodev")
        .env("GHOSTEX_SESSION_STATE_FILE", dir.join("session.state"))
        .env_remove("VSMUX_SESSION_STATE_FILE")
        .env_remove("GHOSTEX_INTERNAL_PROMPT_GENERATION")
        .env_remove("GHOSTEX_INTERNAL_TITLE_GENERATION");
    command
}

#[cfg(unix)]
#[test]
fn the_notify_script_passes_on_a_payload_written_over_several_lines() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (script, received) = recording_notify_script(temp.path());
    // The Rovo CLI (202612.18.1) writes its payload indented, one key per line, with no line break at the end.
    let rovo_payload = serde_json::to_string_pretty(&json!({
        "session_id": "e09841a4-2606-4287-acca-6a429fe2ee48",
        "transcript_path": "/tmp/rovodev_hook_transcript_x/message_history.json",
        "cwd": "/work",
        "timestamp": "2026-12-20T23:50:00.067949+00:00",
        "hook_event_name": "on_complete",
        "attributes": { "status": "completed" },
    }))
    .expect("payload");
    let one_line = r#"{"session_id":"one-line","hook_event_name":"Stop"}"#.to_string();
    for payload in [rovo_payload, one_line] {
        let input = temp.path().join("payload");
        write_test_file(&input, &payload);
        let _ = fs::remove_file(&received);
        let mut command = notify_script_command(&script, temp.path());
        command.stdin(fs::File::open(&input).expect("payload file"));
        let output = output_within(command, std::time::Duration::from_secs(20));
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            r#"{"continue":true}"#
        );
        assert_eq!(read_file_text(&received), payload);
    }
}

#[cfg(unix)]
#[test]
fn the_notify_script_stops_reading_an_agent_that_keeps_writing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (script, _received) = recording_notify_script(temp.path());
    // Opens an object, then writes a line every 0.3 seconds and never closes stdin.
    let mut writer = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "printf '{\\n'; while :; do printf '\\n'; sleep 0.3; done",
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("start writer");
    let mut command = notify_script_command(&script, temp.path());
    command.stdin(writer.stdout.take().expect("writer stdout"));
    let output = output_within(command, std::time::Duration::from_secs(10));
    let _ = writer.kill();
    let _ = writer.wait();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        r#"{"continue":true}"#
    );
}

#[test]
fn a_marked_yaml_config_ghostex_cannot_read_is_left_alone() {
    let temp = tempfile::tempdir().expect("tempdir");
    let hook_paths = HookPaths::new(temp.path().to_path_buf());
    // Not UTF-8: a Latin-1 "é", as an editor set to the wrong encoding saves it.
    let bytes = b"# caf\xe9\nsetting: true\n".to_vec();
    for (agent_id, cli_command) in [
        ("rovodev", "rovo"),
        ("hermes-agent", "hermes"),
        ("kimi", "kimi"),
    ] {
        let definition = HookDefinition {
            agent_id,
            cli_command,
        };
        let config = provider_hook_paths(agent_id, &hook_paths)[0].clone();
        fs::create_dir_all(config.parent().expect("parent")).expect("config dir");
        fs::write(&config, &bytes).expect("write config");
        assert!(
            install_agent_hook(&definition, &hook_paths).is_err(),
            "{agent_id} install"
        );
        assert_eq!(
            fs::read(&config).expect("read"),
            bytes,
            "{agent_id} install"
        );
        assert!(
            uninstall_marked_yaml_hook(&definition, vec![config.clone()]).is_err(),
            "{agent_id} uninstall"
        );
        assert_eq!(
            fs::read(&config).expect("read"),
            bytes,
            "{agent_id} uninstall"
        );
    }
}

#[test]
fn remove_json_hook_preserves_user_entries_for_supported_json_formats() {
    let temp = tempfile::tempdir().expect("tempdir");
    let notify_hook_path = temp
        .path()
        .join(".ghostex")
        .join("hooks")
        .join("agent-shell-notify.sh");
    let notify_hook = path_string(&notify_hook_path);

    let nested_path = temp.path().join("nested.json");
    write_test_file(
        &nested_path,
        &format!(
            "{}\n",
            json!({
                "hooks": {
                    "SessionStart": [
                        {
                            "matcher": "*",
                            "hooks": [
                                { "type": "command", "command": notify_hook },
                                { "type": "command", "command": "user-nested-hook" }
                            ]
                        },
                        {
                            "hooks": [
                                { "type": "command", "command": "legacy ~/.ghostexterm/agent-shell-notify.sh" }
                            ]
                        }
                    ]
                },
                "other": true
            })
        ),
    );
    let codex = HookDefinition {
        agent_id: "codex",
        cli_command: "codex",
    };
    assert!(remove_json_hook(&nested_path, &codex, &notify_hook).expect("nested remove"));
    let nested_text = fs::read_to_string(&nested_path).expect("nested text");
    assert!(!nested_text.contains("agent-shell-notify"));
    assert!(nested_text.contains("user-nested-hook"));

    let flat_path = temp.path().join("flat.json");
    let cursor = HookDefinition {
        agent_id: "cursor",
        cli_command: "cursor-agent",
    };
    let cursor_command = command_for_agent(&cursor, &notify_hook_path);
    write_test_file(
        &flat_path,
        &format!(
            "{}\n",
            json!({
                "hooks": {
                    "beforeSubmitPrompt": [
                        { "command": cursor_command },
                        { "command": "user-flat-hook" }
                    ],
                    "beforeShellExecution": [
                        { "command": "legacy ~/.ghostex/hooks/agent-shell-notify.sh" }
                    ]
                }
            })
        ),
    );
    assert!(remove_json_hook(&flat_path, &cursor, &cursor_command).expect("flat remove"));
    let flat_text = fs::read_to_string(&flat_path).expect("flat text");
    assert!(!flat_text.contains("agent-shell-notify"));
    assert!(flat_text.contains("user-flat-hook"));

    let kiro_path = temp.path().join("kiro.json");
    let kiro = HookDefinition {
        agent_id: "kiro",
        cli_command: "kiro-cli",
    };
    let kiro_command = command_for_agent(&kiro, &notify_hook_path);
    write_test_file(
        &kiro_path,
        &format!(
            "{}\n",
            json!({
                "hooks": {
                    "agentSpawn": [
                        { "command": kiro_command, "timeout_ms": 5000 },
                        { "command": "user-kiro-hook" }
                    ]
                },
                "name": "ghostex"
            })
        ),
    );
    assert!(remove_json_hook(&kiro_path, &kiro, &kiro_command).expect("kiro remove"));
    let kiro_text = fs::read_to_string(&kiro_path).expect("kiro text");
    assert!(!kiro_text.contains("agent-shell-notify"));
    assert!(kiro_text.contains("user-kiro-hook"));

    let antigravity_path = temp.path().join("antigravity.json");
    let antigravity = HookDefinition {
        agent_id: "antigravity",
        cli_command: "agy",
    };
    let antigravity_command = command_for_agent(&antigravity, &notify_hook_path);
    write_test_file(
        &antigravity_path,
        &format!(
            "{}\n",
            json!({
                "ghostex": {
                    "SessionStart": [
                        { "type": "command", "command": antigravity_command },
                        { "type": "command", "command": "user-antigravity-hook" }
                    ],
                    "PreToolUse": [
                        {
                            "matcher": "*",
                            "hooks": [
                                { "type": "command", "command": "legacy ~/.ghostex/hooks/agent-shell-notify.sh" },
                                { "type": "command", "command": "user-antigravity-feed-hook" }
                            ]
                        }
                    ]
                }
            })
        ),
    );
    assert!(
        remove_json_hook(&antigravity_path, &antigravity, &antigravity_command)
            .expect("antigravity remove")
    );
    let antigravity_text = fs::read_to_string(&antigravity_path).expect("antigravity text");
    assert!(!antigravity_text.contains("agent-shell-notify"));
    assert!(antigravity_text.contains("user-antigravity-hook"));
    assert!(antigravity_text.contains("user-antigravity-feed-hook"));
}

#[test]
fn uninstall_removes_plugin_yaml_and_opencode_ghostex_content_only() {
    let temp = tempfile::tempdir().expect("tempdir");
    let amp = HookDefinition {
        agent_id: "amp",
        cli_command: "amp",
    };
    let amp_path = temp.path().join("ghostex-session.ts");
    write_test_file(
        &amp_path,
        &format!("// {AMP_PLUGIN_MARKER} v3\nexport default {{}};\n"),
    );
    let removed_amp =
        uninstall_plugin_file_hook(&amp, vec![amp_path.clone()]).expect("amp uninstall");
    assert_eq!(removed_amp, vec![path_string(&amp_path)]);
    assert!(!amp_path.exists());

    let pi = HookDefinition {
        agent_id: "pi",
        cli_command: "pi",
    };
    let pi_path = temp.path().join("user-owned-ghostex-session.ts");
    write_test_file(&pi_path, "export default function userPlugin() {}\n");
    let removed_pi = uninstall_plugin_file_hook(&pi, vec![pi_path.clone()]).expect("pi uninstall");
    assert!(removed_pi.is_empty());
    assert!(pi_path.exists());

    let rovodev = HookDefinition {
        agent_id: "rovodev",
        cli_command: "acli",
    };
    let yaml_path = temp.path().join("config.yml");
    write_test_file(
        &yaml_path,
        "user_before: true\n# ghostex hooks rovodev begin\nnotify: ~/.ghostex/hooks/agent-shell-notify.sh\n# ghostex hooks rovodev end\nuser_after: true\n",
    );
    let removed_yaml =
        uninstall_marked_yaml_hook(&rovodev, vec![yaml_path.clone()]).expect("yaml uninstall");
    assert_eq!(removed_yaml, vec![path_string(&yaml_path)]);
    let yaml_text = fs::read_to_string(&yaml_path).expect("yaml text");
    assert!(!yaml_text.contains("ghostex hooks rovodev"));
    assert!(yaml_text.contains("user_before"));
    assert!(yaml_text.contains("user_after"));

    let opencode_config_path = temp.path().join("opencode.json");
    let opencode_plugin_path = temp.path().join("plugins").join("ghostex-session.js");
    write_test_file(
        &opencode_config_path,
        &format!(
            "{}\n",
            json!({
                "other": true,
                "plugin": [
                    "./plugins/other.js",
                    "./plugins/ghostex-session.js",
                    ["ghostex-session", { "enabled": true }],
                    "/tmp/plugins/ghostex-session.js",
                    "/tmp/ghostex-session.js",
                    "not-ghostex"
                ]
            })
        ),
    );
    write_test_file(
        &opencode_plugin_path,
        &format!("// {OPENCODE_PLUGIN_MARKER} v3\nexport default {{}};\n"),
    );
    let removed_opencode = remove_retired_opencode_plugin(temp.path()).expect("opencode uninstall");
    assert!(removed_opencode.contains(&path_string(&opencode_config_path)));
    assert!(removed_opencode.contains(&path_string(&opencode_plugin_path)));
    assert!(!opencode_plugin_path.exists());
    let opencode_config = serde_json::from_str::<Value>(
        &fs::read_to_string(opencode_config_path).expect("opencode config"),
    )
    .expect("opencode json");
    assert_eq!(
        opencode_config.get("plugin"),
        Some(&json!(["./plugins/other.js", "not-ghostex"]))
    );
}

#[test]
fn opencode_theme_is_named_only_when_no_theme_is_chosen() {
    let temp = tempfile::tempdir().expect("tempdir");

    // No cli.json yet: the theme file is written and named.
    let fresh = temp.path().join("fresh");
    install_ghostex_opencode_theme(&fresh).expect("fresh install");
    let theme = serde_json::from_str::<Value>(
        &fs::read_to_string(ghostex_theme_file(&fresh)).expect("theme file"),
    )
    .expect("theme json");
    assert_eq!(theme["base"]["background"]["base"], "transparent");
    let config = serde_json::from_str::<Value>(
        &fs::read_to_string(fresh.join("cli.json")).expect("fresh cli.json"),
    )
    .expect("fresh json");
    assert_eq!(config["theme"], json!({ "name": "ghostex" }));

    // A cli.json without a theme name keeps its other settings, comments and theme mode.
    let unnamed = temp.path().join("unnamed");
    write_test_file(
        &unnamed.join("cli.json"),
        "{\n  // keep this note\n  \"plugins\": [\"file:///plugins/other/\"],\n  \"theme\": { \"mode\": \"light\" },\n  \"keybinds\": { \"editor_open\": \"ctrl+g\" }\n}\n",
    );
    install_ghostex_opencode_theme(&unnamed).expect("unnamed install");
    let text = fs::read_to_string(unnamed.join("cli.json")).expect("unnamed cli.json");
    assert!(text.contains("// keep this note"));
    let config = crate::session_chat_opencode::read_config(&text).expect("unnamed json");
    assert_eq!(
        config["theme"],
        json!({ "mode": "light", "name": "ghostex" })
    );
    assert_eq!(config["plugins"], json!(["file:///plugins/other/"]));
    assert_eq!(config["keybinds"]["editor_open"], "ctrl+g");

    // A theme the user picked (Ctrl+P saves it as theme.name) is never replaced.
    let chosen = temp.path().join("chosen");
    let chosen_text = "{\n  \"theme\": { \"name\": \"github\", \"mode\": \"dark\" }\n}\n";
    write_test_file(&chosen.join("cli.json"), chosen_text);
    install_ghostex_opencode_theme(&chosen).expect("chosen install");
    assert_eq!(
        fs::read_to_string(chosen.join("cli.json")).expect("chosen cli.json"),
        chosen_text
    );
    assert!(ghostex_theme_file(&chosen).is_file());
}

#[test]
fn command_exists_uses_typescript_default_tool_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let command = format!("ghostex-test-cli-{}", std::process::id());
    write_test_executable(
        &temp
            .path()
            .join(".local")
            .join("share")
            .join("mise")
            .join("shims")
            .join(&command),
    );

    assert!(command_exists(&command, temp.path()));
}

#[test]
fn hermes_hooks_cover_every_profile_config() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::from_paths(&paths);
    let hermes = HookDefinition {
        agent_id: "hermes-agent",
        cli_command: "hermes",
    };
    let hermes_home = temp.path().join(".hermes");
    let root = hermes_home.join("config.yaml");
    let content = hermes_home.join("profiles/content/config.yaml");
    let dobby = hermes_home.join("profiles/dobby/config.yaml");
    write_test_file(&root, "model:\n  provider: openai-codex\n");
    write_test_file(&content, "model:\n  provider: openai-codex\n");
    fs::create_dir_all(hermes_home.join("profiles/no-config")).expect("profile without config");
    // A hand-copied, unmarked hook as the agent's own YAML writer leaves it:
    // the plain scalar folded onto a second line, beside the user's own hook.
    let shell_command = format!(
        "sh -c {}",
        shell_quote(&command_for_agent(&hermes, &hook_paths.notify_hook_path))
    );
    let (head, tail) = shell_command.split_at(shell_command.rfind(' ').expect("space"));
    write_test_file(
        &dobby,
        &format!(
            "model:\n  provider: openai-codex\nhooks:\n  on_session_start:\n    - command: {head} \n        {}\n      timeout: 5\n  pre_tool_call:\n    - command: my-audit-hook\n      timeout: 3\n",
            tail.trim_start()
        ),
    );

    let hermes_paths = provider_hook_paths("hermes-agent", &hook_paths);
    assert_eq!(
        hermes_paths,
        vec![root.clone(), content.clone(), dobby.clone()]
    );

    let notify_path = path_string(&hook_paths.notify_hook_path);
    let repaired = repair_installed_agent_hook_paths(&paths).expect("repair");
    for config in &hermes_paths {
        assert!(
            repaired.contains(&path_string(config)),
            "{config:?} repaired"
        );
        let text = read_file_text(config);
        assert!(text.contains("# ghostex hooks hermes-agent begin"));
        assert_eq!(
            text.matches(&notify_path).count(),
            10,
            "{config:?}: one hook per event"
        );
        let allowlist = read_json_object(&read_file_text(
            &config.with_file_name("shell-hooks-allowlist.json"),
        ));
        assert_eq!(allowlist["approvals"].as_array().map(Vec::len), Some(10));
    }
    assert!(read_file_text(&dobby).contains("my-audit-hook"));
    assert!(
        inspect_agent_hook_installation(&hermes, &hook_paths, &hermes_paths).current_hook_installed
    );
    assert!(repair_installed_agent_hook_paths(&paths)
        .expect("repair again")
        .is_empty());

    uninstall_agent_hooks(
        &paths,
        json!({ "agentIds": ["hermes-agent"] })
            .as_object()
            .expect("params"),
    )
    .expect("uninstall");
    for config in &hermes_paths {
        assert!(
            !read_file_text(config).contains(&notify_path),
            "{config:?} uninstalled"
        );
    }
    assert!(read_file_text(&dobby).contains("my-audit-hook"));
}

/// A real (not install-on-first-run) `command` in the test's own home, so hook status reads it
/// as installed whatever CLIs the machine running the tests has.
fn seed_real_cli(home: &Path, command: &str) {
    let path = home.join(".local/bin").join(command);
    write_test_file(&path, "#!/bin/sh\nexit 0\n");
    super::probe_cache::seed_command_path_for_test(command, home, Some(path_string(&path)));
}

fn write_test_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent");
    }
    fs::write(path, text).expect("write test file");
}

fn write_test_executable(path: &Path) {
    write_test_file(path, "#!/bin/sh\nexit 0\n");
    set_executable_permissions(path).expect("chmod test executable");
}

#[test]
fn an_install_on_first_run_launcher_is_not_an_installed_cli() {
    use super::on_demand::{classify, Kind};
    use super::probing::{cli_presence_with, CliPresence};
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path();
    // Omarchy's ~/.local/bin/gemini: installs the agent with mise the first time it runs.
    let launcher = home.join(".local/bin/gemini");
    write_test_file(
        &launcher,
        "#!/bin/bash\nmise use -g npm:@google/gemini-cli >/dev/null 2>&1\nexec mise x -- gemini \"$@\"\n",
    );
    let real = home.join(".local/bin/claude");
    write_test_file(&real, &"\0binary".repeat(4096));
    // The probe rule with no mise install behind the launcher.
    let probe =
        |path: &str| (classify(Path::new(path), home) == Kind::Real).then(|| path.to_string());
    assert_eq!(
        cli_presence_with(Some(&launcher.to_string_lossy()), probe),
        CliPresence::InstallsOnDemand
    );
    assert_eq!(
        cli_presence_with(Some(&real.to_string_lossy()), probe),
        CliPresence::Installed
    );
    assert_eq!(cli_presence_with(None, probe), CliPresence::Missing);
    // Once mise has installed it, the launcher resolves to the real install: installed.
    assert_eq!(
        cli_presence_with(Some(&launcher.to_string_lossy()), |_| Some(
            real.to_string_lossy().into_owned()
        )),
        CliPresence::Installed
    );
}

#[test]
fn uninstall_agent_hooks_forgets_fallback_record_and_keeps_user_hooks() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let hook_paths = HookPaths::from_paths(&paths);
    let claude = super::config::HOOK_DEFINITIONS
        .iter()
        .find(|definition| definition.agent_id == "claude")
        .expect("claude definition");
    let ghostex_cmd = command_for_agent(claude, &hook_paths.notify_hook_path);
    let settings_path = temp.path().join(".claude").join("settings.json");
    let user_hook = json!({ "type": "command", "command": "~/bin/user-stop-hook.sh" });
    write_test_file(
        &settings_path,
        &serde_json::to_string_pretty(&json!({
            "hooks": {
                "Stop": [
                    { "hooks": [user_hook.clone()] },
                    { "hooks": [{ "type": "command", "command": ghostex_cmd }] },
                ],
            },
        }))
        .unwrap(),
    );

    super::hook_free::record_fallback(&paths, "claude", "P1", "G1", "noSessionRecord");
    super::hook_free::record_fallback(&paths, "codex", "P1", "G2", "noRollout");
    assert!(super::hook_free::session_fell_back(&paths, "P1", "G1"));
    assert!(super::hook_free::fallback_agents(&paths).contains("claude"));

    uninstall_agent_hooks(
        &paths,
        json!({ "agentIds": ["claude"] })
            .as_object()
            .expect("params"),
    )
    .expect("uninstall claude");

    // Fallback record forgot claude and its session, while codex stays.
    assert!(!super::hook_free::session_fell_back(&paths, "P1", "G1"));
    assert!(!super::hook_free::fallback_agents(&paths).contains("claude"));
    assert!(super::hook_free::session_fell_back(&paths, "P1", "G2"));
    assert!(super::hook_free::fallback_agents(&paths).contains("codex"));

    // User hook stayed intact; Ghostex hook was removed.
    let after: Value = serde_json::from_str(&read_file_text(&settings_path)).expect("json");
    assert_eq!(after["hooks"]["Stop"], json!([{ "hooks": [user_hook] }]));
    assert!(!after.to_string().contains("agent-shell-notify"));
}
