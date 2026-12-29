use std::fs;

use serde_json::{json, Map, Value};

use crate::{domain::DomainStateError, paths::GxserverPaths};

use super::codex_trust::{codex_hook_trust_status_for_paths, CodexHookTrustStatus};
use super::config::{
    hook_format, HookDefinition, HookFormat, HookPaths, CHECK_ONLY_AGENTS, HOOK_DEFINITIONS,
};
use super::foreign_owner::hooks_belong_to_another_ghostex;
use super::install::{
    antigravity_ghostex_hook_disabled, claude_all_hooks_disabled, inspect_agent_hook_installation,
    install_agent_hook, install_notify_hook, is_notify_hook_current, migrate_hook_session_sidecars,
    notify_hook_state_directory, repair_agent_hook_paths, uninstall_agent_hook,
};
use super::plugin_sources::command_for_agent;
use super::probing::{
    agent_cli_presence, display_path, io_error, now_iso, path_string, push_unique_path,
    read_file_text, CliPresence,
};
use super::resolution::{normalize_agent_ids, provider_hook_paths};
use super::statusline::{
    are_statusline_hooks_current, install_statusline_hook, is_statusline_hook_current,
};

/*
CDXC:AgentHooks 2026-06-16-10:00:
Rust Phase 6 exposes the same local-only hook status and install RPCs without putting raw hook payloads, terminal titles, paths, or command output into persistent logs. Status reports deterministic metadata, while explicit install writes only Ghostex-owned hook artifacts under the selected HOME.
*/
pub fn read_agent_hook_status(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let hook_paths = HookPaths::from_paths(paths);
    let agent_ids = normalize_agent_ids(params.get("agentIds"));
    let auto_upgrade = params.get("autoUpgradeInstalled").and_then(Value::as_bool) != Some(false);
    let read_rows = || -> Result<Vec<Value>, DomainStateError> {
        let mut rows = Vec::new();
        for agent_id in &agent_ids {
            if let Some(definition) = HOOK_DEFINITIONS
                .iter()
                .find(|definition| definition.agent_id == agent_id.as_str())
            {
                let hook_free = super::hook_free::hook_free(paths, definition.agent_id);
                rows.push(read_hook_status(definition, &hook_paths, hook_free)?);
            } else if let Some(definition) = CHECK_ONLY_AGENTS
                .iter()
                .find(|definition| definition.agent_id == agent_id.as_str())
            {
                rows.push(read_check_only_status(definition, &hook_paths));
            }
        }
        Ok(rows)
    };
    let mut rows = read_rows()?;
    /*
    CDXC:AgentHooks 2026-10-04 WHY:
    The desktop awaits this read before every agent launch, and the full repair scan (every agent's config files) took 170–600 ms on Windows while the status read takes about 3 ms, all of it in front of the agent starting. A repair can only turn a present-but-stale Ghostex hook (`updateRequired`) into a current one, so it runs, and the rows are read again, only when a requested agent reports that; daemon startup still repairs every installed hook.
    */
    let auto_upgraded_paths =
        if auto_upgrade && rows.iter().any(|row| row["status"] == "updateRequired") {
            let upgraded = repair_installed_agent_hook_paths(paths)?;
            rows = read_rows()?;
            upgraded
        } else {
            Vec::new()
        };
    // After the repair, so a stale hook of a Native agent is still repaired.
    if params
        .get(super::native_mode::IGNORE_SESSION_MODE_PARAM)
        .and_then(Value::as_bool)
        != Some(true)
    {
        super::native_mode::apply_native_session_mode(paths, &mut rows);
    }
    let mut result = Map::new();
    result.insert("agents".to_string(), Value::Array(rows));
    if !auto_upgraded_paths.is_empty() {
        result.insert("autoUpgradedPaths".to_string(), json!(auto_upgraded_paths));
    }
    result.insert("generatedAt".to_string(), json!(now_iso()));
    result.insert(
        "hookStateDirectory".to_string(),
        json!(path_string(&hook_paths.hook_state_directory)),
    );
    result.insert(
        "notifyHookPath".to_string(),
        json!(path_string(&hook_paths.notify_hook_path)),
    );
    result.insert("type".to_string(), json!("agentHookStatus"));
    Ok(Value::Object(result))
}

pub fn install_agent_hooks(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let hook_paths = HookPaths::from_paths(paths);
    let agent_ids = normalize_agent_ids(params.get("agentIds"));
    let mut installed_paths = Vec::new();
    let mut refused_agents = Vec::new();
    if agent_ids
        .iter()
        .any(|id| id != crate::agents::retired::CURSOR_AGENT_ID)
    {
        install_notify_hook(&hook_paths)?;
        installed_paths.push(path_string(&hook_paths.notify_hook_path));
        install_statusline_hook(&hook_paths)?;
        installed_paths.push(path_string(&hook_paths.statusline_hook_path));
    }
    for agent_id in agent_ids {
        let Some(definition) = HOOK_DEFINITIONS
            .iter()
            .find(|definition| definition.agent_id == agent_id)
        else {
            continue;
        };
        /*
        CDXC:AgentHooks 2026-09-01:
        Status reads accept a 60 second CLI-presence cache, but install skips a
        provider outright when its CLI is missing. A user who installs the CLI
        and immediately presses Install Hooks must not be told the provider is
        absent, so this call re-probes and refreshes the cache entry.
        */
        if agent_cli_presence(
            definition.agent_id,
            definition.cli_command,
            &hook_paths.home_dir,
            true,
        ) == CliPresence::Missing
        {
            continue;
        }
        // Ghostex follows this agent without its hook (CDXC:AgentHooks 2026-11-12 in
        // hook_free.rs): nothing to install unless Use agent hooks is on.
        if super::hook_free::hook_free(paths, definition.agent_id) {
            continue;
        }
        // Another Ghostex's hooks already serve this portable copy's sessions (foreign_owner.rs).
        if hooks_belong_to_another_ghostex(
            definition,
            &provider_hook_paths(definition.agent_id, &hook_paths),
        ) {
            continue;
        }
        // CDXC:AgentHooks 2026-11-18 WHY: review of 02b968dac: one agent whose config Ghostex
        // refuses to rewrite (not readable, not a JSON object) stopped the whole loop, so every
        // agent after it got no hook. It is reported in `refusedAgents` and the rest go on.
        match install_agent_hook(definition, &hook_paths) {
            Ok(paths) => installed_paths.extend(paths),
            Err(error) => refused_agents.push(json!({
                "agentId": definition.agent_id,
                "error": error.message,
            })),
        }
    }
    /*
    CDXC:AgentHooks 2026-09-02:
    Settings replaces its whole hook-status snapshot with this response, so a
    scoped install (one row's Install/Update hook button) must still report
    the complete catalog. Answering with only the requested agents made every
    other row fall back to "not checked" until the user pressed Refresh.
    */
    let mut status_params = params.clone();
    status_params.remove("agentIds");
    let mut status = read_agent_hook_status(paths, &status_params)?
        .as_object()
        .cloned()
        .unwrap_or_default();
    status.insert("installedPaths".to_string(), json!(installed_paths));
    note_refused_agents(&mut status, refused_agents);
    Ok(Value::Object(status))
}

/// Installs one agent's Ghostex hooks for a session that shows the agent running on this computer,
/// even when gxserver cannot find its CLI: `install_agent_hooks` skips a CLI it cannot find, which
/// left a Pi that only the user's shell startup puts on PATH without its extension, so its chat
/// never saw a conversation (CDXC:AgentHooks 2026-11-07 FIX at `node_tool_dirs` in
/// packages/paths/src/tool_path.rs). Returns the paths written.
pub(crate) fn install_agent_hooks_for_running_agent(
    paths: &GxserverPaths,
    agent_id: &str,
) -> Result<Vec<String>, DomainStateError> {
    let hook_paths = HookPaths::from_paths(paths);
    let definition = HOOK_DEFINITIONS
        .iter()
        .find(|definition| definition.agent_id == agent_id)
        .ok_or_else(|| {
            DomainStateError::bad_request(format!("Ghostex has no hooks for {agent_id}."))
        })?;
    if hooks_belong_to_another_ghostex(
        definition,
        &provider_hook_paths(definition.agent_id, &hook_paths),
    ) {
        return Err(DomainStateError::bad_request(
            "Another Ghostex on this computer owns this agent's hooks.",
        ));
    }
    install_notify_hook(&hook_paths)?;
    let mut installed = vec![path_string(&hook_paths.notify_hook_path)];
    installed.extend(install_agent_hook(definition, &hook_paths)?);
    Ok(installed)
}

/*
CDXC:AgentHooks 2026-08-05-03:35:
Platform-native storage moved the shared notify executable out of ~/.ghostex,
and older installers could write a current path without the shell quoting it
needs. Provider configuration files live outside Ghostex storage, so repair
every already-installed Ghostex hook at daemon startup without depending on
whether that provider CLI is visible on the launch daemon's PATH. A
Ghostex-owned command that does not exactly match the current generated command
is stale. This remains idempotent: absent providers and user-owned hooks stay
untouched, while main and profile configs that already contain Ghostex hooks
are upgraded in place.
*/
pub fn repair_installed_agent_hook_paths(
    paths: &GxserverPaths,
) -> Result<Vec<String>, DomainStateError> {
    let hook_paths = HookPaths::from_paths(paths);
    let mut stale_targets = Vec::new();
    let mut has_installed_ghostex_hook = false;

    for definition in HOOK_DEFINITIONS {
        let provider_paths = provider_hook_paths(definition.agent_id, &hook_paths);
        if hook_format(definition.agent_id) == HookFormat::Opencode {
            let inspection =
                inspect_agent_hook_installation(definition, &hook_paths, &provider_paths);
            if inspection.ghostex_hook_present {
                has_installed_ghostex_hook = true;
                if !inspection.current_hook_installed {
                    stale_targets.push((definition, provider_paths));
                }
            }
            continue;
        }

        /*
        CDXC:AgentHooks 2026-09-27 WHY:
        A marked-block install writes every file its provider lists (each Hermes profile's config), so hooks in any of them are consent for all: a profile without them (created later, or never copied) is repaired like a stale one.
        JSON providers' profile candidates stay opt-in per file.
        */
        let inspections = provider_paths
            .into_iter()
            .map(|provider_path| {
                let inspection = inspect_agent_hook_installation(
                    definition,
                    &hook_paths,
                    std::slice::from_ref(&provider_path),
                );
                (provider_path, inspection)
            })
            .collect::<Vec<_>>();
        let installed_for_every_path = matches!(
            hook_format(definition.agent_id),
            HookFormat::MarkedYaml | HookFormat::TomlMarked
        ) && inspections
            .iter()
            .any(|(_, inspection)| inspection.ghostex_hook_present);
        let mut stale_paths = Vec::new();
        for (provider_path, inspection) in inspections {
            if !inspection.ghostex_hook_present && !installed_for_every_path {
                continue;
            }
            has_installed_ghostex_hook = true;
            if !inspection.current_hook_installed {
                stale_paths.push(provider_path);
            }
        }
        if !stale_paths.is_empty() {
            stale_targets.push((definition, stale_paths));
        }
    }

    /*
    CDXC:AgentHooks 2026-11-12 WHY:
    Removing Claude's hooks keeps Ghostex's `statusLine` (hook_free_cleanup.rs): it is what names the model, effort and rate limits in the chat, not a hook. Its script is still kept current while no Ghostex hook is left.
    */
    let statusline_kept = provider_hook_paths("claude", &hook_paths)
        .iter()
        .any(|path| {
            super::statusline::ghostex_statusline_registered(&super::install::read_json_object(
                &read_file_text(path),
            ))
        });
    if !has_installed_ghostex_hook && !statusline_kept {
        return Ok(Vec::new());
    }

    let notify_hook_contents = read_file_text(&hook_paths.notify_hook_path);
    let notify_stale = !is_notify_hook_current(&hook_paths, &notify_hook_contents);
    let statusline_stale = !are_statusline_hooks_current(&hook_paths);
    if !notify_stale && !statusline_stale && stale_targets.is_empty() {
        return Ok(Vec::new());
    }

    let mut repaired_paths = Vec::new();
    if statusline_stale {
        install_statusline_hook(&hook_paths)?;
        push_unique_path(
            &mut repaired_paths,
            path_string(&hook_paths.statusline_hook_path),
        );
    }
    if notify_stale {
        if let Some(previous_state_directory) = notify_hook_state_directory(&notify_hook_contents) {
            for migrated_path in migrate_hook_session_sidecars(
                &previous_state_directory,
                &hook_paths.hook_state_directory,
            )? {
                push_unique_path(&mut repaired_paths, migrated_path);
            }
        }
        install_notify_hook(&hook_paths)?;
        push_unique_path(
            &mut repaired_paths,
            path_string(&hook_paths.notify_hook_path),
        );
    }
    // CDXC:AgentHooks 2026-11-18 WHY: review of 02b968dac: an agent config the repair refuses (an
    // Antigravity hooks.json that no longer parses but still names Ghostex) stopped gxserver's
    // startup and failed every hook status read. It is logged and skipped; never stop for one.
    // A config refused once is not tried (or logged) again in this gxserver run until it changes.
    for (definition, provider_paths) in stale_targets {
        let key = refusal_key(definition.agent_id, &provider_paths);
        if refused_repairs().contains(&key) {
            continue;
        }
        match repair_agent_hook_paths(definition, &hook_paths, provider_paths) {
            Ok(paths) => {
                for repaired_path in paths {
                    push_unique_path(&mut repaired_paths, repaired_path);
                }
            }
            Err(error) => {
                eprintln!(
                    "[gxserver] left {}'s hook config alone during repair: {}",
                    definition.agent_id, error.message
                );
                refused_repairs().insert(key);
            }
        }
    }
    Ok(repaired_paths)
}

/// Puts each refused agent's reason in its row's detail, which every client shows, and lists
/// them as `refusedAgents` (review of 86df410e5).
fn note_refused_agents(status: &mut Map<String, Value>, refused_agents: Vec<Value>) {
    if refused_agents.is_empty() {
        return;
    }
    if let Some(rows) = status.get_mut("agents").and_then(Value::as_array_mut) {
        for refused in &refused_agents {
            if let Some(row) = rows
                .iter_mut()
                .find(|row| row["agentId"] == refused["agentId"])
            {
                row["detail"] = refused["error"].clone();
            }
        }
    }
    status.insert("refusedAgents".to_string(), json!(refused_agents));
}

/// The repairs refused in this gxserver run, by agent and the size and time of its config files.
fn refused_repairs() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static REFUSED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::LazyLock::new(Default::default);
    REFUSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// An agent's config files as they are now: a file the user fixed is a new key.
fn refusal_key(agent_id: &str, provider_paths: &[std::path::PathBuf]) -> String {
    let mut key = agent_id.to_string();
    for path in provider_paths {
        let stamp = fs::metadata(path)
            .map(|meta| format!("{}:{:?}", meta.len(), meta.modified().ok()))
            .unwrap_or_default();
        key.push_str(&format!("|{}={stamp}", path_string(path)));
    }
    key
}

/// Prefix of the detail string when another Ghostex copy owns the agent's hooks.
pub(super) const FOREIGN_OWNER_DETAIL_PREFIX: &str = "Installed by another Ghostex";

pub fn uninstall_agent_hooks(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    uninstall_agent_hooks_with_notice(paths, params, |_| {})
}

pub(crate) fn uninstall_agent_hooks_for_server(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    uninstall_agent_hooks_with_notice(&state.paths, params, |pane| {
        crate::session_chat_options::session_chat_terminal_notice_publisher(
            state, &pane.0, &pane.1,
        )();
    })
}

fn uninstall_agent_hooks_with_notice(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    mut on_card_cleared: impl FnMut(&(String, String)),
) -> Result<Value, DomainStateError> {
    let hook_paths = HookPaths::from_paths(paths);
    let agent_ids = normalize_agent_ids(params.get("agentIds"));
    let mut removed_paths = Vec::new();
    let mut refused_agents = Vec::new();
    /*
    CDXC:AgentHooks 2026-06-19-14:15:
    Advanced Settings uninstall must remove only Ghostex-owned hook commands, marked YAML blocks, plugin registrations, and Ghostex extension files while leaving user-managed provider hooks intact. The notify executable is shared by every provider, so remove it only after the last Ghostex-owned provider hook is gone. Status is reread for the complete catalog with auto-upgrade disabled so a scoped uninstall returns an authoritative UI snapshot without recreating hooks it just removed.
    */
    for agent_id in &agent_ids {
        let Some(definition) = HOOK_DEFINITIONS
            .iter()
            .chain(std::iter::once(&super::cursor_retired::CURSOR_HOOK))
            .find(|definition| definition.agent_id == agent_id)
        else {
            continue;
        };
        // A portable copy never removes another Ghostex's hooks (foreign_owner.rs).
        if hooks_belong_to_another_ghostex(
            definition,
            &provider_hook_paths(definition.agent_id, &hook_paths),
        ) {
            continue;
        }
        // CDXC:AgentHooks 2026-11-18 WHY: review of 487b7cd2e: one config Ghostex refuses to
        // edit stopped Uninstall all, leaving every agent after it installed. Its reason goes in
        // refusedAgents (and the row's detail), and the rest are removed.
        match uninstall_agent_hook(definition, &hook_paths) {
            Ok(removed) => {
                for removed_path in removed {
                    push_unique_path(&mut removed_paths, removed_path);
                }
                let forgotten = super::hook_free::forget_agent(paths, definition.agent_id);
                let cleared = crate::hookless_activity::forget_fallback_agent_state(
                    definition.agent_id,
                    &forgotten,
                );
                for pane in &cleared {
                    on_card_cleared(pane);
                }
            }
            Err(error) => refused_agents.push(json!({
                "agentId": definition.agent_id,
                "error": error.message,
            })),
        }
    }
    let has_remaining_provider_hook = HOOK_DEFINITIONS
        .iter()
        .chain(std::iter::once(&super::cursor_retired::CURSOR_HOOK))
        .any(|definition| {
            let provider_paths = provider_hook_paths(definition.agent_id, &hook_paths);
            inspect_agent_hook_installation(definition, &hook_paths, &provider_paths)
                .ghostex_hook_present
        });
    // A config Ghostex refused to edit may still run the notify script, so it stays.
    if !has_remaining_provider_hook && refused_agents.is_empty() {
        // The statusline scripts stay: Claude's and Cursor's statusLine may still run them
        // (statusline_setting.rs).
        for shared_path in [&hook_paths.notify_hook_path] {
            match fs::remove_file(shared_path) {
                Ok(()) => push_unique_path(&mut removed_paths, path_string(shared_path)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error(error)),
            }
        }
    }
    let mut status_params = params.clone();
    status_params.remove("agentIds");
    status_params.insert("autoUpgradeInstalled".to_string(), json!(false));
    let mut status = read_agent_hook_status(paths, &status_params)?
        .as_object()
        .cloned()
        .unwrap_or_default();
    status.insert("removedPaths".to_string(), json!(removed_paths));
    note_refused_agents(&mut status, refused_agents);
    Ok(Value::Object(status))
}

fn read_hook_status(
    definition: &HookDefinition,
    hook_paths: &HookPaths,
    hook_free: bool,
) -> Result<Value, DomainStateError> {
    let presence = agent_cli_presence(
        definition.agent_id,
        definition.cli_command,
        &hook_paths.home_dir,
        false,
    );
    let cli_installed = presence == CliPresence::Installed;
    let installs_on_demand = presence == CliPresence::InstallsOnDemand;
    /*
    CDXC:AgentHooks 2026-06-19-18:43:
    Hook status must report every candidate provider config path and inspect all candidates for Ghostex-owned hooks so profile-only Codex and Claude installs are not misreported as missing.
    Keep first-time install conservative, but status reads should treat any current provider candidate as installed once the shared notify hook is current.
    */
    let provider_paths = provider_hook_paths(definition.agent_id, hook_paths);
    let paths = provider_paths
        .iter()
        .map(|path| path_string(path))
        .collect::<Vec<_>>();
    if cli_installed && hooks_belong_to_another_ghostex(definition, &provider_paths) {
        return Ok(json!({
            "agentId": definition.agent_id,
            "cliCommand": definition.cli_command,
            "cliInstalled": true,
            "detail": format!(
                "{FOREIGN_OWNER_DETAIL_PREFIX} on this computer in {}; its hooks serve this copy's sessions too.",
                display_path(paths.first().map(String::as_str).unwrap_or_default(), &hook_paths.home_dir)
            ),
            "hookInstalled": true,
            "paths": paths,
            "status": "installed",
        }));
    }
    let notify_hook_contents = read_file_text(&hook_paths.notify_hook_path);
    let notify_current = is_notify_hook_current(hook_paths, &notify_hook_contents)
        // CDXC:AgentHooks 2026-09-03 WHY: Claude also depends on
        // its statusline script being current; every other provider ignores it.
        && match definition.agent_id {
            "claude" => is_statusline_hook_current(
                hook_paths,
                &read_file_text(&hook_paths.statusline_hook_path),
            ),
            _ => true,
        };
    let inspection = inspect_agent_hook_installation(definition, hook_paths, &provider_paths);
    let provider_current = inspection.current_hook_installed;
    let ghostex_hook_present = inspection.ghostex_hook_present;
    /*
    CDXC:AgentHooks 2026-09-02 / CDXC:AgentHooks 2026-09-03:
    A hook is only "installed" once its CLI will actually RUN it. Codex needs
    its trust record next to the file, Antigravity and Claude carry an off
    switch outside the hook entries. Any closed gate reads as updateRequired
    so the Update Hooks button repairs what it can, and the detail says why
    instead of the generic "repair" wording.
    */
    let run_gate = ghostex_hook_present
        .then(|| hook_run_gate(definition, hook_paths, &provider_paths))
        .flatten();
    let hook_installed = notify_current && provider_current && run_gate.is_none();
    /*
    CDXC:AgentHooks 2026-11-12 WHY:
    An agent Ghostex follows without its hook reads `notRequired` while no Ghostex hook is in its config, which every client already shows as a quiet "not needed" instead of a missing hook to install (Settings > Agents, the launch check, onboarding). A hook the safety net put back (hook_free_fallback.rs) reads as usual, so a stale one can still be repaired.
    */
    if hook_free && cli_installed && !ghostex_hook_present {
        return Ok(json!({
            "agentId": definition.agent_id,
            "cliCommand": definition.cli_command,
            "cliInstalled": true,
            "cliInstallsOnDemand": false,
            "detail": format!(
                "Not needed: Ghostex follows {} without hooks.",
                hook_free_agent_name(definition.agent_id)
            ),
            "hookFree": true,
            "hookInstalled": false,
            "paths": paths,
            "status": "notRequired",
        }));
    }
    let status = if !cli_installed {
        "cliMissing"
    } else if hook_installed {
        "installed"
    } else if ghostex_hook_present {
        "updateRequired"
    } else {
        "missing"
    };
    let detail = if installs_on_demand {
        format!(
            "Not installed yet: the {} on your PATH is a launcher that installs it the first time you start it.",
            definition.cli_command
        )
    } else {
        hook_detail(
            definition,
            hook_paths,
            status,
            notify_current,
            run_gate,
            paths.first().map(String::as_str),
        )
    };
    let mut row = json!({
        "agentId": definition.agent_id,
        "cliCommand": definition.cli_command,
        "cliInstalled": cli_installed,
        "cliInstallsOnDemand": installs_on_demand,
        "detail": detail,
        "hookInstalled": hook_installed,
        "paths": paths,
        "status": status,
    });
    if hook_free {
        row["hookFree"] = json!(true);
    }
    Ok(row)
}

/// The check of an agent that takes no hook from Ghostex (`CHECK_ONLY_AGENTS`): whether its CLI is
/// installed, and nothing to install or repair.
fn read_check_only_status(definition: &HookDefinition, hook_paths: &HookPaths) -> Value {
    let presence = agent_cli_presence(
        definition.agent_id,
        definition.cli_command,
        &hook_paths.home_dir,
        false,
    );
    let cli_installed = presence == CliPresence::Installed;
    let installs_on_demand = presence == CliPresence::InstallsOnDemand;
    let name = crate::sidebar_hud::default_agent_name(definition.agent_id)
        .unwrap_or(definition.cli_command);
    let detail = if cli_installed {
        format!("Not needed: {name} takes no hook from Ghostex.")
    } else if installs_on_demand {
        format!(
            "Not installed yet: the {} on your PATH is a launcher that installs it the first time you start it.",
            definition.cli_command
        )
    } else {
        format!("{name} isn't installed on this computer.")
    };
    json!({
        "agentId": definition.agent_id,
        "cliCommand": definition.cli_command,
        "cliInstalled": cli_installed,
        "cliInstallsOnDemand": installs_on_demand,
        "detail": detail,
        "hookInstalled": false,
        "paths": [],
        "status": if cli_installed { "notRequired" } else { "cliMissing" },
    })
}

/// The name an agent Ghostex follows without hooks goes by in its status line.
pub(crate) fn hook_free_agent_name(agent_id: &str) -> &'static str {
    match agent_id {
        "claude" => "Claude",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        _ => "this agent",
    }
}

/// A provider-side switch that stops an otherwise current Ghostex hook from
/// running. `None` means the provider will run the hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookRunGate {
    CodexUntrusted,
    CodexDisabled,
    AntigravityDisabled,
    ClaudeAllHooksDisabled,
}

fn hook_run_gate(
    definition: &HookDefinition,
    hook_paths: &HookPaths,
    provider_paths: &[std::path::PathBuf],
) -> Option<HookRunGate> {
    match definition.agent_id {
        "codex" => match codex_hook_trust_status_for_paths(
            provider_paths,
            hook_paths,
            &command_for_agent(definition, &hook_paths.notify_hook_path),
        ) {
            CodexHookTrustStatus::Trusted => None,
            CodexHookTrustStatus::Untrusted => Some(HookRunGate::CodexUntrusted),
            CodexHookTrustStatus::Disabled => Some(HookRunGate::CodexDisabled),
        },
        "antigravity" => provider_paths
            .iter()
            .any(|path| antigravity_ghostex_hook_disabled(&read_file_text(path)))
            .then_some(HookRunGate::AntigravityDisabled),
        "claude" | "openclaude" => provider_paths
            .iter()
            .any(|path| claude_all_hooks_disabled(&read_file_text(path)))
            .then_some(HookRunGate::ClaudeAllHooksDisabled),
        _ => None,
    }
}

fn hook_detail(
    definition: &HookDefinition,
    hook_paths: &HookPaths,
    status: &str,
    notify_current: bool,
    run_gate: Option<HookRunGate>,
    first_path: Option<&str>,
) -> String {
    let display = display_path(
        first_path.unwrap_or_else(|| {
            hook_paths
                .notify_hook_path
                .to_str()
                .unwrap_or("~/.ghostex/hooks/agent-shell-notify.sh")
        }),
        &hook_paths.home_dir,
    );
    match status {
        "cliMissing" => format!("{} was not found on PATH.", definition.cli_command),
        "installed" => format!("Installed in {display}"),
        "updateRequired" if run_gate == Some(HookRunGate::CodexUntrusted) => {
            "Codex has not trusted the Ghostex hooks yet, so it skips them. Run Update Hooks to approve them."
                .to_string()
        }
        "updateRequired" if run_gate == Some(HookRunGate::CodexDisabled) => {
            "The Ghostex hooks are disabled in Codex (/hooks). Run Update Hooks to enable them."
                .to_string()
        }
        "updateRequired" if run_gate == Some(HookRunGate::AntigravityDisabled) => {
            "The Ghostex hook is disabled in Antigravity (\"enabled\": false in hooks.json). Run Update Hooks to enable it."
                .to_string()
        }
        "updateRequired" if run_gate == Some(HookRunGate::ClaudeAllHooksDisabled) => format!(
            "All hooks are switched off in {display} (disableAllHooks), so {} never runs the Ghostex hooks. Remove that setting to enable them.",
            if definition.agent_id == "openclaude" { "OpenClaude" } else { "Claude" }
        ),
        "updateRequired" if notify_current => format!("Run Update Hooks to repair {display}"),
        "updateRequired" => format!(
            "Run Update Hooks to update {}",
            display_path(
                &path_string(&hook_paths.notify_hook_path),
                &hook_paths.home_dir
            )
        ),
        _ => format!("Run Install Hooks to write {display}"),
    }
}
