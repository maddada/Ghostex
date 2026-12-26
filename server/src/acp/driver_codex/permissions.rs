//! Permission levels: the profiles Codex gets, its policies, and changing them while it runs.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CodexDenyMode {
    None,
    HomeOrGbot,
    GbotApi,
}

/// Compute the Ghostex server-generated Codex permission profile name for `(deny_mode, level,
/// read_only)`: always the MOST restrictive of the level's sandbox, `--read-only`, and the deny
/// profile (a deny profile adds denies on top of the level and NEVER widens `readOnly` or
/// `workspaceWrite` to `"/"="write"` or network-enabled).
pub(super) fn desired_codex_profile(
    deny_mode: CodexDenyMode,
    level: AcpApprovalLevel,
    read_only: bool,
) -> Option<&'static str> {
    match deny_mode {
        CodexDenyMode::None => None,
        CodexDenyMode::GbotApi => {
            if read_only {
                Some("ghostex-api-ro")
            } else {
                Some("ghostex-api-ws")
            }
        }
        CodexDenyMode::HomeOrGbot => {
            if read_only {
                Some("ghostex-ro")
            } else if level == AcpApprovalLevel::FullAccess {
                Some("ghostex-full")
            } else {
                Some("ghostex-ws")
            }
        }
    }
}

/// A chat on Ghostex's deny profiles, as `codex_deny_paths_for_session` takes it.
pub(super) struct CodexDenyChat {
    pub(super) gbot_chat: bool,
    pub(super) gbot_api_chat: bool,
}

/// Ghostex's permission profiles as one start of Codex gets them.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #900, finding 2: the profiles were written once, when the session's host started, and every later start of Codex by that host (a level change, a crash, a settle restart) reused them. The deny list on Linux holds the paths that exist when it is read, so a folder made after the host started stayed open for as long as the host lived, which can be days. Each start of Codex reads the list and the disk again (`CodexSpawnConfig::deny_profiles`), and the reply of the thread it opens is checked against the roots of that same reading.
pub(super) struct CodexDenyProfiles {
    /// The paths the profiles hide.
    pub(super) deny_paths: Vec<String>,
    /// Plain name and inline TOML body of each profile.
    defs: Vec<(&'static str, String)>,
    /// The roots each writable profile lists besides its fixed entries: what a thread open's
    /// reply may show for it.
    pub(super) roots: Vec<(&'static str, crate::agents::CodexProfileRoots)>,
}

impl CodexDenyProfiles {
    pub(super) fn read(cwd: &str, is_api: bool, deny_paths: Vec<String>) -> Self {
        let linux = cfg!(target_os = "linux");
        let denies: Vec<String> = deny_paths
            .iter()
            .map(|p| format!("{}=\"deny\"", crate::agents::codex_toml_string(p)))
            .collect();
        let mut ro_entries = vec!["\"/\"=\"read\"".to_string()];
        ro_entries.extend(denies.iter().cloned());
        let read_only = format!(
            "{{filesystem={{{}}}, network={{enabled=false}}}}",
            ro_entries.join(", ")
        );
        // The folders each writable profile lists so they stay in place, and the chat's folder
        // where it needs an entry (server/src/agents/codex_profile_roots.rs).
        let (defs, roots) = if is_api {
            let api_roots = crate::agents::codex_api_workspace_roots(Some(cwd), &deny_paths, linux);
            let filesystem =
                crate::agents::codex_api_workspace_filesystem(Some(cwd), &api_roots, &deny_paths);
            (
                vec![
                    ("ghostex-api-ro", read_only),
                    (
                        "ghostex-api-ws",
                        format!("{{filesystem={{{filesystem}}}, network={{enabled=true}}}}"),
                    ),
                ],
                vec![("ghostex-api-ws", api_roots)],
            )
        } else {
            let full_roots = crate::agents::codex_full_roots(Some(cwd), &deny_paths, linux);
            let full_fs =
                crate::agents::codex_bypass_filesystem_for(&full_roots, &deny_paths, linux);
            let ws_roots = crate::agents::codex_workspace_roots(Some(cwd), &deny_paths, linux);
            let ws_profile = crate::agents::codex_workspace_profile(&ws_roots, &deny_paths, true);
            (
                vec![
                    ("ghostex-ro", read_only),
                    ("ghostex-ws", ws_profile),
                    (
                        "ghostex-full",
                        format!("{{filesystem={{{full_fs}}}, network={{enabled=true}}}}"),
                    ),
                ],
                vec![("ghostex-ws", ws_roots), ("ghostex-full", full_roots)],
            )
        };
        Self {
            deny_paths,
            defs,
            roots,
        }
    }

    /// The profile `plain` as the JSON table a thread open carries
    /// (`keep_default::thread_profile_config`).
    pub(super) fn table(&self, plain: &str) -> Option<Value> {
        let (_, body) = self.defs.iter().find(|(name, _)| *name == plain)?;
        crate::agents::codex_profile_table(body)
    }
}

impl CodexSpawnConfig {
    /// The deny profiles for a start of Codex now: the list and the disk as they are at this
    /// moment. `None` for a chat that has none.
    pub(super) fn deny_profiles(&self) -> Option<CodexDenyProfiles> {
        let chat = self.deny.as_ref()?;
        let (is_api, deny_paths) = crate::agents::codex_deny_paths_for_session(
            Some(&self.cwd),
            chat.gbot_chat,
            chat.gbot_api_chat,
        )
        // The list was emptied in Settings since the host started: the chat keeps its profiles,
        // which the host's requests name, with nothing denied.
        .unwrap_or((chat.gbot_api_chat, Vec::new()));
        Some(CodexDenyProfiles::read(&self.cwd, is_api, deny_paths))
    }
}

/// Ask Codex for the config it would use in `cwd` and for the managed limits on this computer,
/// and read the sandbox out of them. A failed read of either is read-only: the chat still starts,
/// on the tightest profile, and the user can raise it.
pub(super) fn read_codex_own_sandbox(
    transport: &CodexTransport,
    cwd: &str,
) -> (KeepDefaultPick, Option<String>) {
    let read = transport
        .call(
            "config/read",
            json!({ "cwd": cwd, "includeLayers": true }),
            CODEX_RPC_TIMEOUT,
        )
        .and_then(|config| {
            transport
                .call("configRequirements/read", json!({}), CODEX_RPC_TIMEOUT)
                .map(|requirements| (config, requirements))
        });
    match read {
        Ok((config, requirements)) => {
            let folder = std::path::Path::new(cwd);
            (
                KeepDefaultPick {
                    sandbox: keep_default::codex_own_sandbox(&config, &requirements, folder),
                    workspace: keep_default::codex_workspace_extras(&config, &requirements, folder),
                },
                None,
            )
        }
        Err(err) => {
            let err = shown_codex_error(&err);
            eprintln!(
                "[Codex Native] Could not read Codex's config for this folder ({err}); starting read-only."
            );
            (
                KeepDefaultPick {
                    sandbox: keep_default::CodexOwnSandbox::ReadOnly,
                    workspace: crate::agents::CodexWorkspaceExtras::default(),
                },
                Some(err),
            )
        }
    }
}

/// The folders a chat on `ghostex-keep` holds in place, with the folders looked at for that: one
/// command run on the extended profile (`parent`) itself, in Codex's own sandbox
/// (`keep_default::keep_profile_held` says why).
pub(super) fn read_keep_held(
    transport: &CodexTransport,
    cwd: &str,
    parent: &str,
    deny_paths: &[String],
) -> Result<(Vec<String>, Vec<std::path::PathBuf>), KeepUnheld> {
    // `/bin/sh` and its own words only, with a fixed environment: the profile this runs on has no
    // deny list yet, so nothing the chat could have left behind may run here.
    let answer = transport
        .call(
            "command/exec",
            json!({
                "command": ["/bin/sh", "-c", keep_default::KEEP_MOUNTS_SCRIPT],
                "cwd": cwd,
                "permissionProfile": parent,
                "timeoutMs": 10_000,
                "env": {
                    "PATH": "/usr/bin:/bin",
                    "LD_PRELOAD": "",
                    "LD_LIBRARY_PATH": "",
                    "ENV": "",
                    "BASH_ENV": "",
                },
            }),
            CODEX_RPC_TIMEOUT,
        )
        .map_err(|err| KeepUnheld::Unread(shown_codex_error(&err)))?;
    keep_default::keep_profile_held(
        answer
            .get("stdout")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        std::path::Path::new(cwd),
        crate::accounts::launch::home().ok().as_deref(),
        deny_paths,
    )
    .map_err(|reason| {
        KeepUnheld::Unfit(format!(
            "The Codex profile {parent} was not used for this chat: {reason}."
        ))
    })
}

/// Why the folders of a chat on `ghostex-keep` are not known.
pub(super) enum KeepUnheld {
    /// Codex ran no command on the profile: the thread's own answer decides what follows.
    Unread(String),
    /// The profile cannot be run with the deny list in force: the chat starts read-only. Holds
    /// the sentence the card's Details show.
    Unfit(String),
}

/// What a Keep default chat reads from Codex's own config for its folder: the sandbox, and what
/// `[sandbox_workspace_write]` adds when that is the workspace level.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct KeepDefaultPick {
    pub(super) sandbox: keep_default::CodexOwnSandbox,
    pub(super) workspace: crate::agents::CodexWorkspaceExtras,
}

/// Build `(approvalPolicy, approvalsReviewer, sandboxPolicy)` for Codex `turn/start` matching
/// Ghostex's four approval levels (plus `--read-only` threads when at `Ask`).
pub(super) fn codex_turn_policies(
    level: AcpApprovalLevel,
    read_only: bool,
    writable_roots: &[PathBuf],
) -> (Value, &'static str, Value) {
    let roots: Vec<String> = writable_roots
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    match level {
        // A `--read-only` thread is Codex's own Read Only preset, as in a terminal
        // (CDXC:Coordinators 2026-11-13 in coordinators/read_only.rs): the sandbox lets reads run
        // and stops writes, so Codex asks only to leave it. `untrusted` asked before nearly every
        // read (GitHub #2293). The reviewer stays the user: `auto_review` could approve leaving
        // read-only mode without them.
        AcpApprovalLevel::Ask if read_only => {
            (json!("on-request"), "user", json!({ "type": "readOnly" }))
        }
        // In Ask, keep `workspaceWrite` + `approvalPolicy: "untrusted"` so Codex proposes file
        // edits via `apply_patch` (sending `item/fileChange/requestApproval`) and shell commands
        // via `item/commandExecution/requestApproval` for Ghostex's user approval gate, rather
        // than rejecting writes in `readOnly` mode (which stays reserved for `--read-only` threads).
        AcpApprovalLevel::Ask => (
            json!("untrusted"),
            "user",
            json!({ "type": "workspaceWrite", "writableRoots": roots }),
        ),
        // In Auto-edits, keep approvalPolicy = "untrusted" so Codex asks `driver_codex` for both
        // file changes and shell commands; `driver_codex` evaluates them via `acp/approval.rs`,
        // auto-approving workspace-contained edits with one-time `"accept"` and asking the user
        // for commands and outside-workspace edits.
        AcpApprovalLevel::AutoEdits => (
            json!("untrusted"),
            "user",
            json!({ "type": "workspaceWrite", "writableRoots": roots }),
        ),
        AcpApprovalLevel::Auto => (
            json!("on-request"),
            "auto_review",
            json!({ "type": "workspaceWrite", "writableRoots": roots }),
        ),
        // Granular policy with `mcp_elicitations: true` (never `"never"`, which silently rejects
        // elicitation prompts before the user sees them).
        AcpApprovalLevel::FullAccess => (
            json!({
                "granular": {
                    "mcp_elicitations": true,
                    "request_permissions": false,
                    "rules": false,
                    "sandbox_approval": false,
                    "skill_approval": false
                }
            }),
            "user",
            json!({ "type": "dangerFullAccess" }),
        ),
    }
}

/// Map the effective `(approvalPolicy, approvalsReviewer, sandbox)` that Codex `thread/start` or
/// `thread/resume` reported back from `~/.codex/config.toml` to Ghostex's approval level.
pub(super) fn codex_thread_policy_to_approval_level(
    approval_policy: Option<&Value>,
    reviewer: Option<&str>,
    sandbox: Option<&Value>,
) -> AcpApprovalLevel {
    let sandbox_type = sandbox.and_then(|s| s.get("type")).and_then(Value::as_str);
    let is_never = match approval_policy {
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("never"),
        Some(Value::Object(map)) => {
            map.get("granular")
                .and_then(Value::as_object)
                .is_some_and(|g| {
                    g.get("sandbox_approval").and_then(Value::as_bool) == Some(false)
                        && g.get("rules").and_then(Value::as_bool) == Some(false)
                        && g.get("request_permissions").and_then(Value::as_bool) == Some(false)
                })
        }
        _ => false,
    };
    let is_auto_reviewer = matches!(
        reviewer.map(str::trim),
        Some("auto_review" | "guardian_subagent")
    );
    if is_never && sandbox_type == Some("dangerFullAccess") {
        AcpApprovalLevel::FullAccess
    } else if is_auto_reviewer || is_never {
        AcpApprovalLevel::Auto
    } else {
        AcpApprovalLevel::Ask
    }
}

fn approval_level_rank(level: AcpApprovalLevel) -> u8 {
    match level {
        AcpApprovalLevel::Ask => 0,
        AcpApprovalLevel::AutoEdits => 1,
        AcpApprovalLevel::Auto => 2,
        AcpApprovalLevel::FullAccess => 3,
    }
}

/// Apply a new approval level on Codex deterministically:
/// 1. Mid-turn upgrade: record the new level and defer any profile change (`pending_profile_reload`)
///    to the next turn boundary without disrupting the running turn.
/// 2. Mid-turn downgrade: wait briefly if `awaiting_turn_start`, cancel pending approvals, interrupt
///    the running turn (`turn/interrupt`), and wait up to 5s for `turn/completed`. Fail closed: if
///    the turn does not end in time (or `turn/interrupt` fails / no turn ID arrived), immediately
///    stop the `app-server` process so the stronger policy cannot keep running.
/// 3. Idle (or after stopping `app-server`): if the server-generated deny profile changed or the
///    process was stopped, restart `app-server` and resume the thread under the new profile. Never
///    falls back to a deny-dropping `sandboxPolicy`; returns `Err` visibly on failure.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_codex_approval_level(
    proc_opt: &mut Option<CodexProcess>,
    cfg: &CodexSpawnConfig,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    desired: AcpApprovalLevel,
) -> Result<(), String> {
    let (
        prev_level,
        prev_use_cli_default,
        effective_read_only,
        deny_mode,
        prev_profile,
        is_working,
    ) = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        let next_ro = if desired != AcpApprovalLevel::Ask {
            false
        } else {
            s.read_only
        };
        (
            s.approval_level,
            s.use_cli_default,
            next_ro,
            s.deny_mode,
            s.active_profile,
            s.working,
        )
    };
    let is_downgrade = approval_level_rank(desired) < approval_level_rank(prev_level)
        || (prev_use_cli_default && desired == AcpApprovalLevel::Ask);
    let next_profile = desired_codex_profile(deny_mode, desired, effective_read_only);

    if is_working && !is_downgrade {
        // Mid-turn upgrade: keep the running turn undisturbed and reload the profile cleanly at
        // the next turn boundary.
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.approval_level = desired;
        s.use_cli_default = false;
        s.read_only = effective_read_only;
        if next_profile != prev_profile {
            s.pending_profile_reload = true;
        }
        return Ok(());
    }

    let mut must_restart = false;
    if is_working && is_downgrade {
        interrupt_active_codex_turn(proc_opt, state);

        // Fail closed: if the stronger turn is still running after interrupt/wait, immediately
        // stop the app-server process so it cannot execute anything further under the stronger level.
        if state.lock().unwrap_or_else(|p| p.into_inner()).working {
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            if let Some(mut old) = proc_opt.take() {
                cancel_all_pending_codex(&old.transport, state);
                stop_codex_gracefully(&old.transport, &mut old.child, &mut old.lifetime, child_pid);
            }
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.working = false;
            s.child_pid = 0;
            s.active_turn_id = None;
            s.awaiting_turn_start = false;
            s.file_change_items.clear();
            s.clear_live_turn_output();
            drop(s);
            must_restart = true;
        }
        activity.sync();
    }

    let need_reload = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.approval_level = desired;
        s.use_cli_default = false;
        s.read_only = effective_read_only;
        // Reconnecting clients can resend a preference before there is a writer.
        must_restart
            || (proc_opt.is_some() && (next_profile != s.active_profile || s.fatal_error.is_some()))
    };

    if need_reload {
        restart_codex_process(
            proc_opt,
            cfg,
            state,
            activity,
            child_pid,
            active_transport,
            process_gen,
            OpenReason::Maintenance,
        )?;
    }
    Ok(())
}
