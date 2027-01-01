//! The Ghostex session a hook belongs to, read from the hook's process tree.

use std::env;
use std::path::{Path, PathBuf};

use ghostex_agent_tools::claude_daemon::{self, DaemonResolution};
use ghostex_agent_tools::session_token::{self, Held};

/// CDXC:AgentHooks 2026-10-06 WHY:
/// Empryo 3.9.0-beta runs every hook with a filtered environment (its `*_PROJECT_DIR` variables plus a fixed safe list), so no GHOSTEX_* routing variable reaches a hook in `~/.empryo/hooks.json`. Instead, an Empryo hook finds its session by walking up its process tree to the `zmx run S60-<project>-<session>` daemon that owns the pane, and reaches gxserver at the machine-wide local address and token file the `ghostex` CLI uses. Routing variables already in the environment win, so this retires on its own once Empryo passes host variables through (the upstream ask). Native Windows (wmx) has no lookup yet: an Empryo hook there reports nothing.
/// SEE-ALSO: server/src/agent_hooks/plugin_sources.rs (the notify script lets an `empryo` hook through without routing variables), server/src/accounts/codex_blockers.rs `zmx_owners` (the same daemon walk for live Codex processes), server/src/ghostex_cli/mod.rs `adopt_caller_session_from_process_tree` (every `ghostex` command run from Empryo's or Codex's shell tool, which filter the same variables).
pub(crate) fn adopt_ancestor_session_routing() {
    if env::var_os("GHOSTEX_GLOBAL_SESSION_REF").is_some() {
        return;
    }
    if let Some((zmx_name, _)) = ancestor_zmx_session() {
        adopt_ancestor_routing(&zmx_name);
    }
}

/// The session variables the `ghostex` CLI reads its own session from, in the order it reads them
/// (ghostex_cli/rpc.rs `caller_session_from_env`).
const SESSION_VARIABLES: [&str; 4] = [
    "GHOSTEX_GLOBAL_SESSION_REF",
    "GHOSTEX_NATIVE_SESSION_ID",
    "GHOSTEX_SESSION_ID",
    "ZMX_SESSION",
];

/// The `ghostex` CLI's lookup (ghostex_cli/mod.rs), for a command whose environment lacks its
/// session or its session's token:
/// - no session variable: the session's routing, as for a hook, and, when the token is missing too,
///   the session's own `gxs_` token from the agent process that owns this process tree;
/// - a session variable but no token (a Codex that drops only `*TOKEN*` variables): that token, only
///   when this tree's pane is the session the variable names. The variable's routing stays.
pub fn adopt_ancestor_session_for_cli(argv: &[String]) {
    if adopt_claude_daemon_session_for_cli(argv) {
        return;
    }
    let has_token = has_session_token();
    let named = SESSION_VARIABLES.into_iter().find_map(|key| {
        env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(|value| (key, value))
    });
    if named.is_some() && has_token {
        return;
    }
    let Some((zmx_name, agent)) = ancestor_zmx_session().or_else(ancestor_native_host) else {
        return;
    };
    let same_session = match &named {
        None => adopt_ancestor_routing(&zmx_name),
        Some((key, value)) => pane_is_session(&zmx_name, key, value),
    };
    if same_session && !has_token {
        adopt_agent_session_token(agent, &zmx_name);
    }
}

/// Long-lived MCP helpers (`connectors mcp`, `tools mcp`) resolve the live open chat per call
/// inside `ghostex-agent-tools` (`Link`). Rewriting their environment at startup would replace
/// their starting-chat fallback with whichever chat happened to be attached when the helper
/// started.
fn is_long_lived_mcp_command(argv: &[String]) -> bool {
    let Some((command, rest)) = argv.split_first() else {
        return false;
    };
    if !matches!(command.as_str(), "connectors" | "tools") {
        return false;
    }
    let parsed = crate::ghostex_cli::args::parse_args(rest);
    parsed.rest.first().map(String::as_str) == Some("mcp")
}

/// When the CLI runs inside Claude Code's background daemon, re-bind the process to the single
/// live Ghostex chat attached to that job when one is proven.
///
/// CDXC:Connectors 2026-12-29 DECISION (Q3515):
/// The user chose "Leave it as today" for background Claudes without an open Ghostex chat using
/// `ghostex` commands: nothing that works today is refused, and such a process gets no more rights
/// than today. When a single Ghostex chat is proven attached and has an active `gxs_` token, the
/// CLI re-binds to that chat; otherwise the existing process environment stays untouched.
/// Returns `true` when daemon-hosted.
fn adopt_claude_daemon_session_for_cli(argv: &[String]) -> bool {
    adopt_claude_daemon_session_for_cli_with(
        argv,
        claude_daemon::detect_hosted_context,
        claude_daemon::resolve_current_daemon_session,
        claude_daemon::parent_is_ghostex_tools_mcp,
    )
}

fn adopt_claude_daemon_session_for_cli_with(
    argv: &[String],
    detect_hosted: impl FnOnce() -> claude_daemon::HostedContext,
    resolve_daemon: impl FnOnce() -> DaemonResolution,
    parent_is_tools_mcp: impl FnOnce() -> bool,
) -> bool {
    if is_long_lived_mcp_command(argv) {
        return detect_hosted() != claude_daemon::HostedContext::NotDaemonHosted;
    }
    let marked_bound = env::var("GHOSTEX_DAEMON_TARGET_BOUND").ok().as_deref() == Some("1");
    env::remove_var("GHOSTEX_DAEMON_TARGET_BOUND");
    // When `ghostex-mcp tools mcp` (or `ghostex tools mcp`) already resolved the target chat and
    // got approval for it before spawning this child, keep that bound target even if the user
    // switched or detached the background chat while waiting on the approval card. Checking the
    // immediate parent avoids accidental reuse by ordinary shell commands; a process still needs a
    // valid `gxs_` session token for whatever chat it speaks as.
    if marked_bound
        && parent_is_tools_mcp()
        && has_session_token()
        && env::var("GHOSTEX_GLOBAL_SESSION_REF")
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    {
        return true;
    }
    let resolution = resolve_daemon();
    match resolution {
        DaemonResolution::NotDaemonHosted => false,
        DaemonResolution::Attached(attached) => {
            let daemon_server_id = env::var("GHOSTEX_GLOBAL_SESSION_REF")
                .ok()
                .and_then(|v| v.split(':').next().map(|s| s.trim().to_string()))
                .or_else(|| {
                    env::var("GHOSTEX_SESSION_ID")
                        .ok()
                        .and_then(|v| v.split('-').next().map(|s| s.trim().to_string()))
                });
            let same_server = daemon_server_id.as_deref() == Some(attached.server_id.as_str());
            let auth_file = attached.auth_token_file.clone().or_else(|| {
                same_server
                    .then(|| {
                        env::var("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")
                            .ok()
                            .map(PathBuf::from)
                    })
                    .flatten()
            });
            let held = attached
                .session_token
                .clone()
                .map(|token| (token, attached.session_token_file.clone()))
                .or_else(|| {
                    claude_daemon::read_saved_session_token(
                        auth_file.as_deref()?,
                        &attached.project_id,
                        &attached.session_id,
                    )
                });
            let Some((token, token_file)) = held else {
                // Keep existing env untouched rather than stripping a session token or refusing.
                return true;
            };

            env::set_var("GHOSTEX_GLOBAL_SESSION_REF", attached.global_ref());
            env::set_var("GHOSTEX_SESSION_ID", attached.zmx_name());
            env::remove_var("GHOSTEX_NATIVE_SESSION_ID");
            env::remove_var("ZMX_SESSION");
            env::remove_var("GHOSTEX_SESSION_STATE_FILE");

            if let Some(home) = &attached.ghostex_home {
                env::set_var("GHOSTEX_HOME", home);
            } else if !same_server {
                env::remove_var("GHOSTEX_HOME");
            }
            if let Some(base_url) = &attached.base_url {
                env::set_var("GHOSTEX_GXSERVER_BASE_URL", base_url);
                let port = attached.dev_port.clone().or_else(|| {
                    base_url
                        .strip_prefix("http://")
                        .and_then(|rest| rest.split('/').next())
                        .and_then(|host_port| host_port.rsplit_once(':'))
                        .map(|(_, port)| port.to_string())
                });
                if let Some(port) = port {
                    env::set_var(crate::constants::GXSERVER_DEV_LOCAL_API_PORT_ENV, port);
                }
            } else if !same_server {
                env::remove_var("GHOSTEX_GXSERVER_BASE_URL");
                env::remove_var(crate::constants::GXSERVER_DEV_LOCAL_API_PORT_ENV);
            }
            if let Some(file) = &auth_file {
                env::set_var("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE", file);
            } else if !same_server {
                env::remove_var("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE");
            }
            hold_session_token(&token, token_file.as_deref());
            true
        }
        DaemonResolution::Unattached { .. }
        | DaemonResolution::OutsideGhostex { .. }
        | DaemonResolution::Ambiguous { .. } => {
            // Q3515: leave existing env untouched so background Claudes without one open Ghostex
            // chat keep using `ghostex` commands as today without gaining extra rights.
            true
        }
    }
}

/// Whether this process already holds a session token the CLI would use: the same test as
/// ghostex_cli/rpc.rs `read_local_gxserver_auth_token`, so an empty or malformed one counts as none.
/// One that has ended is still its own: it takes no other session's.
fn has_session_token() -> bool {
    session_token::held().is_of_a_session()
}

/// Makes this process speak with `token`, by its file where it has one, so that the value is in the
/// environment of nothing this process starts.
fn hold_session_token(token: &str, file: Option<&Path>) {
    for (name, value) in session_token::variables(token, file) {
        match value {
            Some(value) => env::set_var(name, value),
            None => env::remove_var(name),
        }
    }
}

/// Whether the zmx pane `zmx_name` (`S90-P3lv0-G4sp7`) is the session `value` of variable `key`
/// names, in that variable's own form.
fn pane_is_session(zmx_name: &str, key: &str, value: &str) -> bool {
    let Some((server, project, session)) = ghostex_session_parts(zmx_name) else {
        return false;
    };
    match key {
        "GHOSTEX_GLOBAL_SESSION_REF" => {
            value == crate::ids::create_global_session_ref(server, project, session)
        }
        "GHOSTEX_NATIVE_SESSION_ID" => value == format!("{project}:{session}"),
        _ => value == zmx_name,
    }
}

/// The server, project and session ids of a Ghostex zmx session name; `None` for any other name.
fn ghostex_session_parts(zmx_name: &str) -> Option<(&str, &str, &str)> {
    let mut parts = zmx_name.split('-');
    let (Some(server), Some(project), Some(session), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    (server.starts_with('S') && project.starts_with('P') && session.starts_with('G'))
        .then_some((server, project, session))
}

/*
CDXC:Secrets 2026-11-18 DECISION:
User (GitHub #669, 18 Nov): `ghostex secret request` must work from a Codex whose environment policy
hides Ghostex's variables (`shell_environment_policy.inherit = "core"`), so the CLI there reads its
session's own `gxs_` token from the pane's environment. The 8 Nov rule stands: only the asking
session makes and waits for its request (secret_requests/api.rs `require_own_session`). The token is
taken only from the `codex` or `empryo` process this command runs under, the agent of the pane the
walk above found, and only when that process's own `ZMX_SESSION` names that same pane; never from
the token file, another pane or any process outside this tree. WHY it adds no reach: Codex itself
was started with the token in its environment and only drops it from its tool's shells, and any
process of the same user could already read it there (`ps eww`); the lookup only ever finds the
token of the session whose agent ran the command.
Since 2026-12-29 that environment names the token's file instead of holding the token (ghostex_agent_tools
`session_token`). The rule is the same: the file is taken only from that process, and "the token file"
above is gxserver's own `auth/token`.
*/
fn adopt_agent_session_token(agent: u32, zmx_name: &str) {
    if has_session_token() {
        return;
    }
    let Some(launch) = crate::accounts::process_launch(i64::from(agent)) else {
        return;
    };
    let value = |key: &str| {
        launch
            .environment
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.trim())
    };
    if value("ZMX_SESSION") != Some(zmx_name) {
        return;
    }
    if let Held::Token { token, file } =
        session_token::held_in(|key| value(key).map(str::to_string))
    {
        hold_session_token(&token, file.as_deref());
    }
}

/// What runs above this process: a Ghostex session pane (a `zmx`/`wmx` process anywhere up the
/// tree, whatever runs in it) and whether the Grok Bot desktop app started it.
pub struct CallerAncestry {
    pub in_session_pane: bool,
    pub(crate) grok_bot: bool,
}

/// CDXC:GrokBot 2026-11-19 WHY: `agents send --as-user` speaks as the user, so it must not run
/// anywhere under a Ghostex session, even one whose variables were dropped (`env -u`, Codex's
/// `inherit = "core"`, a backgrounded command): unlike `ancestor_zmx_session`, this walk doesn't
/// stop at the first process that isn't a shell or an agent, it looks all the way up.
pub fn caller_ancestry() -> CallerAncestry {
    let mut ancestry = CallerAncestry {
        in_session_pane: false,
        grok_bot: false,
    };
    let table = super::nested_agent::ProcessTable::read();
    let mut current = std::process::id();
    for _ in 0..128 {
        let Some(parent) = table.parent(current) else {
            break;
        };
        if let Some(stem) = table.executable_stem(parent) {
            let stem = stem.trim_start_matches('-').to_ascii_lowercase();
            if stem == "zmx" || stem == "wmx" || runs_for_chats(parent, &stem) {
                ancestry.in_session_pane = true;
            }
            if stem.starts_with("grok bot") {
                ancestry.grok_bot = true;
            }
        }
        current = parent;
    }
    if responsible_app_is_session(&table) {
        ancestry.in_session_pane = true;
    }
    ancestry
}

/// CDXC:AgentProviders 2026-12-28 WHY: the Codex that Native chats share is a child of no session's `zmx`, so a command one of those chats runs has none above it. Without this an agent there that dropped its variables could speak as the user, turn Autopilot on or clear a chat, which every other agent is kept from. A command that detached itself is found too for as long as the shared Codex runs, whichever chats are closed: the sharing program takes in what loses its parent below it (`codex_share/serve.rs`, `platform/orphans.rs`), so on Linux the walk up from there ends at it and not at init. The same goes for a command an agent left running with `ghostex wait --wake-me`, whose runner has left the session's `zmx` (kept_commands/runner.rs).
#[cfg(unix)]
fn runs_for_chats(pid: u32, stem: &str) -> bool {
    NATIVE_HOST_NAMES.contains(&stem)
        && crate::accounts::process_arguments(i64::from(pid)).is_some_and(|arguments| {
            crate::acp::is_share_arguments(&arguments)
                || crate::kept_commands::is_runner_arguments(&arguments)
        })
}

/// Windows has no shared Codex (acp/codex_share/identity.rs).
#[cfg(not(unix))]
fn runs_for_chats(_pid: u32, _stem: &str) -> bool {
    false
}

/// CDXC:GrokBot 2026-11-20 WHY (Fable's review of 4e4dbf7c6): a command an agent detaches from its
/// pane (double fork, `setsid`, a clean environment) has launchd as its parent, so the walk above
/// finds no `zmx`, yet macOS still holds the session's `zmx` responsible for it (checked in a real
/// pane before and after detaching). Not covered, since macOS then holds something else
/// responsible: a job started through launchd (`launchctl`, `open`, cron), which is responsible
/// for itself; a process spawned with the "disclaim responsibility" spawn attribute; and commands
/// handed to a server started outside Ghostex, such as a tmux server the user started or Terminal
/// driven through AppleScript. Linux and Windows have no such record either; there only the
/// variables and the parent walk count. The program that shares a Codex counts like a `zmx`, for
/// when it is started as a job of its own on a Mac (it is not used there yet, acp/codex_share/
/// identity.rs): started from a chat's `zmx`, that chat's end would leave nobody responsible.
#[cfg(target_os = "macos")]
fn responsible_app_is_session(table: &super::nested_agent::ProcessTable) -> bool {
    extern "C" {
        fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
    }
    // SAFETY: a libSystem call that takes a pid and only returns a pid (or -1).
    let responsible =
        unsafe { responsibility_get_pid_responsible_for_pid(std::process::id() as libc::pid_t) };
    u32::try_from(responsible)
        .ok()
        .filter(|pid| *pid > 1)
        .and_then(|pid| Some((pid, table.executable_stem(pid)?)))
        .is_some_and(|(pid, stem)| {
            let stem = stem.trim_start_matches('-').to_ascii_lowercase();
            stem == "zmx" || runs_for_chats(pid, &stem)
        })
}

#[cfg(not(target_os = "macos"))]
fn responsible_app_is_session(_table: &super::nested_agent::ProcessTable) -> bool {
    false
}

/// Points this process at the Ghostex session `zmx_name` names, with the local gxserver address.
/// False when the name is not a Ghostex session name.
fn adopt_ancestor_routing(zmx_name: &str) -> bool {
    let Some((server, project, session)) = ghostex_session_parts(zmx_name) else {
        return false;
    };
    env::set_var(
        "GHOSTEX_GLOBAL_SESSION_REF",
        crate::ids::create_global_session_ref(server, project, session),
    );
    adopt_local_gxserver_address();
    true
}

/// Fills in the machine-wide local gxserver address and token file the `ghostex` CLI uses, where
/// the hook's environment carries none.
pub(crate) fn adopt_local_gxserver_address() {
    if env::var_os("GHOSTEX_GXSERVER_BASE_URL").is_none() {
        env::set_var(
            "GHOSTEX_GXSERVER_BASE_URL",
            format!(
                "http://{}:{}",
                crate::constants::GXSERVER_LOCAL_API_HOST,
                crate::ghostex_cli::rpc::local_gxserver_api_port()
            ),
        );
    }
    if env::var_os("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE").is_none() {
        env::set_var(
            "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE",
            crate::ghostex_cli::rpc::gxserver_auth_token_path(),
        );
    }
}

/// CDXC:AgentSandbox 2026-11-18 WHY:
/// GitHub #655: a Codex whose own config says `[shell_environment_policy] inherit = "core"` runs
/// its shell commands without any GHOSTEX_* variable, so `ghostex agents whoami` and `ghostex agents
/// send` answered "Cannot identify the caller". A `ghostex` command run from Codex's shell tool
/// finds its pane the way one from Empryo's does, from the `zmx run` daemon above the `codex`
/// process. Codex installed from npm starts its native `codex` from `node`, so a `node` right
/// above `codex` is let through too; anywhere else a `node` is another agent (an npm Claude, say)
/// and the walk gives up, as for any other program.
const ANCESTOR_AGENTS: &[&str] = &["empryo", "em", "codex"];

/// CDXC:AgentSandbox 2026-11-26 WHY:
/// GitHub #755: a Native Codex runs under Ghostex's own `ghostex acp-host`, not straight under
/// the pane's shell, so the walk met `ghostex` above `codex`, took it for another program and gave
/// up: inside its sandbox `ghostex agents whoami` answered "Cannot identify the caller". The Native
/// host is let through above a Codex (and above the `node` that starts an npm Codex), as the pane's
/// own program; a `ghostex` anywhere else still ends the walk.
///
/// CDXC:AgentSandbox 2026-12-16 WHY:
/// GitHub #1693: `ghostex` is a link to gxserver (CDXC:Release 2026-10-23 in main.rs). Linux names a
/// process after the link it was started through, but macOS names it after the file the link points
/// to, so on a Mac the Native host runs as `gxserver acp-host` and the walks below never met a
/// `ghostex`: a Native Codex that hides Ghostex's variables still answered "Cannot identify the
/// caller" on 13.5.0. Either name counts, and a `gxserver` only when its own arguments say
/// `acp-host`, so the gxserver daemon never passes for a session's host.
/// SEE-ALSO: server/src/accounts/exit.rs (the same two names for the host's own process).
const NATIVE_HOST_NAMES: [&str; 2] = ["ghostex", "gxserver"];

/// Whether `pid`, whose short name is `stem`, is a Native host: `ghostex acp-host`, which macOS
/// shows as `gxserver acp-host`.
#[cfg(unix)]
fn is_native_host_process(pid: u32, stem: &str) -> bool {
    match stem {
        "ghostex" => true,
        "gxserver" => is_native_host(pid),
        _ => false,
    }
}

/// The session name of the closest `zmx run <name>` above this process, when that pane runs
/// Empryo or Codex itself: above the agent's process only shells may stand before the daemon. An
/// agent another agent started from its tool (Claude's Bash tool, say) belongs to that agent's
/// pane, not to a session of its own, so its hooks report nothing. With it, the pid of the agent
/// process closest to this one (the native `codex`, below any `node` that started it).
#[cfg(unix)]
fn ancestor_zmx_session() -> Option<(String, u32)> {
    const SHELLS: &[&str] = &[
        "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "env", "login",
    ];
    let table = super::nested_agent::ProcessTable::read();
    let mut current = std::process::id();
    let mut agent = None;
    let mut right_above_codex = false;
    // The `node` just passed started a Codex (an npm install), so the Native host may stand above it.
    let mut launched_codex = false;
    for _ in 0..64 {
        let parent = table.parent(current)?;
        let stem = table
            .executable_stem(parent)?
            .trim_start_matches('-')
            .to_ascii_lowercase();
        if stem == "zmx" {
            return zmx_run_session_name(parent).zip(agent);
        }
        let launcher_of_codex = right_above_codex && stem == "node";
        let host_of_codex =
            (right_above_codex || launched_codex) && is_native_host_process(parent, &stem);
        right_above_codex = stem == "codex";
        launched_codex = launcher_of_codex;
        if ANCESTOR_AGENTS.contains(&stem.as_str()) {
            agent = agent.or(Some(parent));
        } else if agent.is_some()
            && !launcher_of_codex
            && !host_of_codex
            && !SHELLS.contains(&stem.as_str())
        {
            return None;
        }
        current = parent;
    }
    None
}

#[cfg(not(unix))]
fn ancestor_zmx_session() -> Option<(String, u32)> {
    None
}

/// CDXC:AgentSandbox 2026-12-03 WHY:
/// GitHub #985: a Native Codex that hides Ghostex's variables (`inherit = "core"`) still answered
/// "Cannot identify the caller" on 12.6.0, because `ancestor_zmx_session` only knows the agents
/// by their process name: a Codex binary named after its platform (`codex-x86_64-unknown-linux-musl`,
/// as some installs name it) failed the same way on Linux. A Native session's agent runs
/// under Ghostex's own `ghostex acp-host`, which Ghostex started in the pane with the session's
/// variables, so for the `ghostex` CLI that host names the session whatever the agent and the
/// programs between it and the command are called. The host must sit straight under its pane
/// (only shells between it and `zmx run`), and the session's token is still taken only from the
/// host's own environment when that names the same pane (`adopt_agent_session_token`). Hooks keep
/// the stricter walk: an agent another agent started reports nothing.
#[cfg(unix)]
fn ancestor_native_host() -> Option<(String, u32)> {
    let table = super::nested_agent::ProcessTable::read();
    let mut current = std::process::id();
    for _ in 0..64 {
        let parent = table.parent(current)?;
        let stem = table
            .executable_stem(parent)?
            .trim_start_matches('-')
            .to_ascii_lowercase();
        if stem == "zmx" {
            return None;
        }
        if NATIVE_HOST_NAMES.contains(&stem.as_str()) && is_native_host(parent) {
            if !host_shares_server(parent) {
                return None;
            }
            return zmx_session_owning_agent(parent).map(|zmx_name| (zmx_name, parent));
        }
        current = parent;
    }
    None
}

#[cfg(not(unix))]
fn ancestor_native_host() -> Option<(String, u32)> {
    None
}

/// Whether this command talks to the gxserver the Native host at `pid` belongs to: every server
/// variable this command sets (`GHOSTEX_HOME`, the address, the port) has the host's value.
///
/// CDXC:AgentSandbox 2026-12-03 WHY: an agent in a Native session points the CLI at a throwaway
/// test gxserver by dropping its session variables and setting that server's (`cargo xtask
/// test-server`'s env.sh). The host lookup then found the agent's own session and sent its token
/// to the test server, which refused every call. A command set up for another server is not the
/// session's own; one that only lost the variables (Codex's `inherit = "core"`) sets none of them.
#[cfg(unix)]
fn host_shares_server(pid: u32) -> bool {
    let Some(launch) = crate::accounts::process_launch(i64::from(pid)) else {
        return false;
    };
    [
        "GHOSTEX_HOME",
        "GHOSTEX_GXSERVER_BASE_URL",
        crate::constants::GXSERVER_DEV_LOCAL_API_PORT_ENV,
    ]
    .into_iter()
    .all(|key| {
        let Some(own) = env::var(key).ok().filter(|value| !value.trim().is_empty()) else {
            return true;
        };
        launch
            .environment
            .iter()
            .any(|(name, value)| name == key && value.trim() == own.trim())
    })
}

/// Whether `pid` runs `ghostex acp-host`, read from its own arguments.
#[cfg(unix)]
fn is_native_host(pid: u32) -> bool {
    crate::accounts::process_arguments(i64::from(pid))
        .is_some_and(|arguments| arguments.get(1).is_some_and(|word| word == "acp-host"))
}

/// Points this hook at the Ghostex session the zmx pane `zmx_name` belongs to, replacing whatever
/// routing the environment carried. False when the name is not a Ghostex session name.
pub(crate) fn adopt_zmx_session_routing(zmx_name: &str) -> bool {
    let mut parts = zmx_name.split('-');
    let (Some(server), Some(project), Some(session), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if !(server.starts_with('S') && project.starts_with('P') && session.starts_with('G')) {
        return false;
    }
    env::set_var(
        "GHOSTEX_GLOBAL_SESSION_REF",
        crate::ids::create_global_session_ref(server, project, session),
    );
    env::set_var("GHOSTEX_SESSION_ID", zmx_name);
    // A state file in this environment belongs to the session that started Claude's daemon.
    env::remove_var("GHOSTEX_SESSION_STATE_FILE");
    true
}

/// The session name of the `zmx run <name>` pane whose own agent is `agent`: above it only shells
/// may stand before the daemon, the same rule `nested_agent` applies to a hook's own agent.
#[cfg(unix)]
pub(crate) fn zmx_session_owning_agent(agent: u32) -> Option<String> {
    const SHELLS: &[&str] = &[
        "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "env", "login",
    ];
    let table = super::nested_agent::ProcessTable::read();
    let mut current = agent;
    for _ in 0..64 {
        let parent = table.parent(current)?;
        let stem = table
            .executable_stem(parent)?
            .trim_start_matches('-')
            .to_ascii_lowercase();
        if stem == "zmx" {
            return zmx_run_session_name(parent);
        }
        if !SHELLS.contains(&stem.as_str()) {
            return None;
        }
        current = parent;
    }
    None
}

/// Native Windows: the wmx pane host above `agent` (wmx_pane.rs).
#[cfg(windows)]
pub(crate) fn zmx_session_owning_agent(agent: u32) -> Option<String> {
    super::wmx_pane::wmx_session_owning_agent(agent)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn zmx_session_owning_agent(_agent: u32) -> Option<String> {
    None
}

/// The `<name>` of a `zmx run <name> …` command line; a `zmx attach` client yields nothing.
///
/// CDXC:AgentSandbox 2026-11-18 WHY:
/// Read from the process's own arguments (`KERN_PROCARGS2` on macOS, `/proc` on Linux), not by
/// running `/bin/ps`: Codex's macOS sandbox refuses `ps`, so a `ghostex` command it ran inside the
/// sandbox found no session (security review of #669), while the arguments read is allowed there.
#[cfg(unix)]
fn zmx_run_session_name(pid: u32) -> Option<String> {
    // Arguments only: on Linux an unreadable `/proc/<pid>/environ` must not hide the name.
    let arguments = crate::accounts::process_arguments(i64::from(pid))?;
    let mut words = arguments.iter();
    words.next()?;
    (words.next()? == "run").then(|| words.next().cloned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs;

    use ghostex_agent_tools::claude_daemon::{
        detect_hosted_context_with_inspector, resolve_current_daemon_session_with_inspector,
        ProcessInspector,
    };
    use ghostex_agent_tools::link::{CallError, Link};

    #[derive(Clone)]
    struct FakeProc {
        parent: Option<u32>,
        stem: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    }

    struct FakeInspector {
        self_pid: u32,
        procs: HashMap<u32, FakeProc>,
    }

    impl ProcessInspector for FakeInspector {
        fn current_pid(&self) -> u32 {
            self.self_pid
        }
        fn parent(&self, pid: u32) -> Option<u32> {
            self.procs.get(&pid).and_then(|p| p.parent)
        }
        fn executable_stem(&self, pid: u32) -> Option<String> {
            self.procs.get(&pid).map(|p| p.stem.clone())
        }
        fn executable_path(&self, _pid: u32) -> Option<String> {
            None
        }
        fn arguments(&self, pid: u32) -> Option<Vec<String>> {
            self.procs.get(&pid).map(|p| p.args.clone())
        }
        fn environment(&self, pid: u32) -> Option<Vec<(String, String)>> {
            self.procs.get(&pid).map(|p| p.env.clone())
        }
        fn is_alive(&self, pid: u32, _proc_start: Option<&str>) -> bool {
            self.procs.contains_key(&pid)
        }
        fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)> {
            Vec::new()
        }
    }

    const TRACKED_ENV_KEYS: &[&str] = &[
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_JOB_DIR",
        "CLAUDE_CODE_SESSION_KIND",
        "GHOSTEX_DAEMON_TARGET_BOUND",
        "GHOSTEX_GLOBAL_SESSION_REF",
        "GHOSTEX_SESSION_ID",
        "GHOSTEX_NATIVE_SESSION_ID",
        "ZMX_SESSION",
        "GHOSTEX_SESSION_STATE_FILE",
        "GHOSTEX_GXSERVER_BASE_URL",
        "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE",
        "GHOSTEX_SESSION_TOKEN",
        "GHOSTEX_SESSION_TOKEN_FILE",
        crate::constants::GXSERVER_DEV_LOCAL_API_PORT_ENV,
    ];

    struct EnvGuard {
        saved: Vec<(&'static str, Option<OsString>)>,
        ghostex_home: Option<OsString>,
    }

    impl EnvGuard {
        fn clear_all() -> Self {
            let ghostex_home = env::var_os("GHOSTEX_HOME");
            let saved = TRACKED_ENV_KEYS
                .iter()
                .map(|&key| {
                    let prev = env::var_os(key);
                    env::remove_var(key);
                    (key, prev)
                })
                .collect();
            Self {
                saved,
                ghostex_home,
            }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in &self.saved {
                match value {
                    Some(v) => env::set_var(key, v),
                    None => env::remove_var(key),
                }
            }
            match &self.ghostex_home {
                Some(v) => env::set_var("GHOSTEX_HOME", v),
                None => env::remove_var("GHOSTEX_HOME"),
            }
        }
    }

    fn daemon_inspector_with_chat_b(config_dir: &Path) -> FakeInspector {
        let mut procs = HashMap::new();
        // Daemon process tree: 10 (claude --bg-pty-host) -> 11 (ghostex connectors/tools mcp)
        procs.insert(
            10,
            FakeProc {
                parent: Some(1),
                stem: "claude".to_string(),
                args: vec!["claude".to_string(), "--bg-pty-host".to_string()],
                env: Vec::new(),
            },
        );
        procs.insert(
            11,
            FakeProc {
                parent: Some(10),
                stem: "ghostex".to_string(),
                args: vec!["ghostex".to_string()],
                env: Vec::new(),
            },
        );
        // Chat B viewer: 200 (zmx run S1-P2-Gb) -> 201 (claude interactive parked on job1)
        procs.insert(
            200,
            FakeProc {
                parent: Some(1),
                stem: "zmx".to_string(),
                args: vec!["zmx".to_string(), "run".to_string(), "S1-P2-Gb".to_string()],
                env: Vec::new(),
            },
        );
        procs.insert(
            201,
            FakeProc {
                parent: Some(200),
                stem: "claude".to_string(),
                args: vec!["claude".to_string()],
                env: vec![
                    (
                        "CLAUDE_CONFIG_DIR".to_string(),
                        config_dir.to_string_lossy().into_owned(),
                    ),
                    (
                        "GHOSTEX_GXSERVER_BASE_URL".to_string(),
                        "http://127.0.0.1:45200".to_string(),
                    ),
                    (
                        "GHOSTEX_SESSION_TOKEN".to_string(),
                        "gxs_token_b".to_string(),
                    ),
                ],
            },
        );
        FakeInspector {
            self_pid: 11,
            procs,
        }
    }

    fn write_parked_chat_b(config_dir: &Path, job: &str) {
        let sessions = config_dir.join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::write(
            sessions.join("201.json"),
            format!(
                r#"{{"pid":201,"sessionId":"sess-b","kind":"interactive","parkedJobId":"{job}","updatedAt":1700000000000}}"#
            ),
        )
        .unwrap();
    }

    fn run_cli_daemon_adoption(argv: &[&str], inspector: &FakeInspector) -> bool {
        let args: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
        adopt_claude_daemon_session_for_cli_with(
            &args,
            || detect_hosted_context_with_inspector(inspector),
            || resolve_current_daemon_session_with_inspector(inspector),
            || false,
        )
    }

    #[test]
    fn mcp_helpers_keep_starting_chat_fallback_after_attached_chat_leaves() {
        let _lock = crate::agent_hooks::claude_daemon::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for command in [["connectors", "mcp"], ["tools", "mcp"]] {
            let _guard = EnvGuard::clear_all();
            let temp = tempfile::tempdir().unwrap();
            let config_dir = temp.path();
            write_parked_chat_b(config_dir, "job1");
            env::set_var("CLAUDE_JOB_DIR", config_dir.join("jobs").join("job1"));
            env::set_var("GHOSTEX_GLOBAL_SESSION_REF", "S1:P1:Ga");
            env::set_var("GHOSTEX_SESSION_ID", "S1-P1-Ga");
            env::set_var("GHOSTEX_GXSERVER_BASE_URL", "http://127.0.0.1:45100");
            env::set_var("GHOSTEX_SESSION_TOKEN", "gxs_token_a");

            let inspector = daemon_inspector_with_chat_b(config_dir);
            assert!(run_cli_daemon_adoption(&command, &inspector));
            // Startup must not overwrite chat A's inherited environment with chat B.
            assert_eq!(
                env::var("GHOSTEX_GLOBAL_SESSION_REF").ok().as_deref(),
                Some("S1:P1:Ga")
            );
            assert_eq!(
                env::var("GHOSTEX_SESSION_TOKEN").ok().as_deref(),
                Some("gxs_token_a")
            );

            let link = Link::from_env_with_inspector(&inspector);
            // While chat B is open, calls route to chat B.
            let target_b = link.resolve_target_in(&inspector).unwrap();
            assert_eq!(target_b.caller_session.as_deref(), Some("S1:P2:Gb"));
            assert_eq!(target_b.token, "gxs_token_b");

            // Once chat B leaves, calls fall back to the starting chat A.
            fs::remove_file(config_dir.join("sessions/201.json")).unwrap();
            let target_a = link.resolve_target_in(&inspector).unwrap();
            assert_eq!(target_a.caller_session.as_deref(), Some("S1:P1:Ga"));
            assert_eq!(target_a.token, "gxs_token_a");
        }
    }

    #[test]
    fn mcp_helpers_without_starting_chat_refuse_after_attached_chat_leaves() {
        let _lock = crate::agent_hooks::claude_daemon::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for command in [["connectors", "mcp"], ["tools", "mcp"]] {
            let _guard = EnvGuard::clear_all();
            let temp = tempfile::tempdir().unwrap();
            let config_dir = temp.path();
            write_parked_chat_b(config_dir, "job1");
            env::set_var("CLAUDE_JOB_DIR", config_dir.join("jobs").join("job1"));

            let inspector = daemon_inspector_with_chat_b(config_dir);
            assert!(run_cli_daemon_adoption(&command, &inspector));
            assert!(env::var_os("GHOSTEX_GLOBAL_SESSION_REF").is_none());
            assert!(env::var_os("GHOSTEX_SESSION_TOKEN").is_none());

            let link = Link::from_env_with_inspector(&inspector);
            // While chat B is open, calls route to chat B.
            let target_b = link.resolve_target_in(&inspector).unwrap();
            assert_eq!(target_b.caller_session.as_deref(), Some("S1:P2:Gb"));

            // Once chat B leaves, no starting chat existed so calls refuse as in 14.3.0.
            fs::remove_file(config_dir.join("sessions/201.json")).unwrap();
            let err = link.resolve_target_in(&inspector).unwrap_err();
            assert_eq!(
                err,
                CallError::Refused("These tools only work inside a Ghostex chat.".to_string())
            );
        }
    }

    /// The open chat's key takes the place of the starting chat's whole, by file or by value: with
    /// both left the command would speak as one chat and be named after the other.
    #[test]
    fn the_open_chats_key_file_replaces_the_starting_chats() {
        let _lock = crate::agent_hooks::claude_daemon::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let config_dir = temp.path();
        write_parked_chat_b(config_dir, "job1");
        let (file_a, file_b) = (config_dir.join("a.key"), config_dir.join("b.key"));
        fs::write(&file_a, "gxs_file_a").unwrap();
        fs::write(&file_b, "gxs_file_b").unwrap();
        let mut inspector = daemon_inspector_with_chat_b(config_dir);
        for by_file in [true, false] {
            let _guard = EnvGuard::clear_all();
            env::set_var("CLAUDE_JOB_DIR", config_dir.join("jobs").join("job1"));
            env::set_var("GHOSTEX_GLOBAL_SESSION_REF", "S1:P1:Ga");
            env::set_var("GHOSTEX_SESSION_TOKEN_FILE", &file_a);
            if by_file {
                let chat_b = &mut inspector.procs.get_mut(&201).unwrap().env;
                chat_b.push((
                    "GHOSTEX_SESSION_TOKEN_FILE".to_string(),
                    file_b.to_string_lossy().into_owned(),
                ));
            } else {
                inspector = daemon_inspector_with_chat_b(config_dir);
            }
            assert!(run_cli_daemon_adoption(&["agents", "whoami"], &inspector));
            let expected = if by_file { "gxs_file_b" } else { "gxs_token_b" };
            assert_eq!(session_token::held().token().as_deref(), Some(expected));
            assert_eq!(
                env::var("GHOSTEX_SESSION_TOKEN").ok().as_deref(),
                Some(if by_file {
                    session_token::IN_FILE
                } else {
                    "gxs_token_b"
                })
            );
            assert_eq!(env::var_os("GHOSTEX_SESSION_TOKEN_FILE").is_some(), by_file);
        }
    }

    #[test]
    fn ordinary_cli_still_adopts_and_ordinary_pane_mcp_keeps_pane_lookup() {
        let _lock = crate::agent_hooks::claude_daemon::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _guard = EnvGuard::clear_all();
        let temp = tempfile::tempdir().unwrap();
        let config_dir = temp.path();
        write_parked_chat_b(config_dir, "job1");
        env::set_var("CLAUDE_JOB_DIR", config_dir.join("jobs").join("job1"));
        env::set_var("GHOSTEX_GLOBAL_SESSION_REF", "S1:P1:Ga");
        env::set_var("GHOSTEX_SESSION_ID", "S1-P1-Ga");
        env::set_var("GHOSTEX_GXSERVER_BASE_URL", "http://127.0.0.1:45100");
        env::set_var("GHOSTEX_SESSION_TOKEN", "gxs_token_a");

        // An ordinary CLI command inside Claude's daemon still adopts chat B.
        let daemon_inspector = daemon_inspector_with_chat_b(config_dir);
        assert!(run_cli_daemon_adoption(
            &["agents", "whoami"],
            &daemon_inspector
        ));
        assert_eq!(
            env::var("GHOSTEX_GLOBAL_SESSION_REF").ok().as_deref(),
            Some("S1:P2:Gb")
        );
        assert_eq!(
            env::var("GHOSTEX_SESSION_TOKEN").ok().as_deref(),
            Some("gxs_token_b")
        );

        // In an ordinary Ghostex pane (Codex/etc.), `connectors mcp` and `tools mcp` return false
        // so the pane lookup still runs.
        let mut pane_procs = HashMap::new();
        pane_procs.insert(
            300,
            FakeProc {
                parent: Some(1),
                stem: "zmx".to_string(),
                args: vec!["zmx".to_string(), "run".to_string(), "S1-P1-Ga".to_string()],
                env: Vec::new(),
            },
        );
        pane_procs.insert(
            301,
            FakeProc {
                parent: Some(300),
                stem: "ghostex".to_string(),
                args: vec!["ghostex".to_string()],
                env: Vec::new(),
            },
        );
        let pane_inspector = FakeInspector {
            self_pid: 301,
            procs: pane_procs,
        };
        assert!(!run_cli_daemon_adoption(
            &["connectors", "mcp"],
            &pane_inspector
        ));
        assert!(!run_cli_daemon_adoption(&["tools", "mcp"], &pane_inspector));
    }
}
