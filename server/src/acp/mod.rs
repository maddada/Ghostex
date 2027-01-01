//! Provider-agnostic ACP session support (`ghostex acp-host` running inside `zmx`).
//!
//! CDXC:AgentProviders 2026-11-22 DECISION:
//! User: keep CLI + `zmx` as the default for every agent, trial Antigravity on ACP behind an
//! opt-in per-agent toggle (with Codex expected next), preserve reload survival across `gxserver`
//! reloads and app rebuilds, and show a confirmation clarifying that switching an ACP session to
//! Terminal takes a moment and interrupts any running turn.
//!
//! Running `ghostex acp-host` inside an ordinary `zmx` session keeps every existing session
//! lifecycle contract (sleep, wake, close, Windows/Linux/macOS, remote hosts, older phones)
//! intact while giving `gxserver` structured send, cancel, approval, model/mode, and in-place
//! CLI handoff doors over the existing `/api/agentChatChannel` long-poll channel.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::session_chat_files::SESSION_CHAT_IMAGE_MAX_BYTES;

pub(crate) mod acp_mirror;
mod activity_report;
pub(crate) mod agent_updating;
mod agy_share;
pub(crate) mod antigravity_profile;
pub(crate) mod antigravity_review;
pub(crate) mod antigravity_rules;
pub mod approval;
pub(crate) mod approval_migration;
pub(crate) mod card_check;
pub(crate) mod channel;
mod child_lifetime;
pub(crate) mod claude_add_dirs;
mod claude_ask_rules;
pub mod claude_chrome;
pub(crate) mod claude_config_dir;
mod claude_flagged;
pub(crate) mod claude_in_place_compaction;
pub(crate) mod claude_last_size;
pub(crate) mod claude_prepared_compaction;
pub(crate) mod claude_prepared_compaction_stream;
pub(crate) mod claude_quick_compact_lease;
mod claude_removal;
pub mod claude_session_start_hook;
mod cli_default;
mod codex_share;
pub(crate) mod command_check;
pub(crate) mod cursor_history;
pub(crate) mod custom_command;
pub(crate) mod delete_check;
mod driver_claude;
mod driver_codex;
pub(crate) mod driver_grok;
pub(crate) mod driver_muse;
pub(crate) mod driver_opencode;
mod driver_pi;
mod elicitation;
pub(crate) mod family_options;
pub(crate) mod hermes;
pub mod host;
pub(crate) mod host_lock;
pub(crate) mod host_mode_switching;
pub(crate) mod ignored_flags;
pub(crate) mod leave_terminal;
mod live_rate_limits;
pub mod local_command;
pub mod local_command_api;
mod omp_elicitation;
mod options_changed;
mod out_of_memory;
pub(crate) mod pending_switch;
mod screen_input;
pub(crate) mod spec;

/// The reason the Codex Native driver puts on a managed-network approval card ("Network access
/// to <host> (<protocol>)"): Codex enforcing the user's, or their admin's, network allowlist.
/// The card's own text for the user, and how Autopilot knows the card (`is_codex_network_ask`).
pub(crate) const CODEX_NETWORK_ASK_REASON: &str =
    "Codex's network policy asks before this connection.";

/// How the note of a request one of the user's own Claude rules asks for ends, which is how its
/// card knows to offer their rules file (stop_asking/why.rs).
pub(crate) const CLAUDE_OWN_RULE_NOTE_END: &str = " Skip permissions doesn't change that.";

/// A host whose raise to Skip permissions can leave the other waiting requests alone (`keepWaiting`
/// in "mode"). One from before that lets them all through.
pub(crate) const KEEPS_WAITING: &str = "keep_waiting";
/// A host whose chat is in Plan now, which a raise would end. Said anew with every poll.
pub(crate) const IN_PLAN: &str = "in_plan";
/// Grok's refusal of a new level in the middle of a reply.
pub(crate) const GROK_WAIT_FOR_TURN: &str =
    "Wait for the current turn to finish before changing Grok's permission mode.";

/// `capabilities` as this poll sends them: with [`IN_PLAN`] while the agent's own mode is Plan.
pub(crate) fn capabilities_now(
    capabilities: &serde_json::Value,
    native_mode: Option<&str>,
) -> serde_json::Value {
    let mut now = capabilities.clone();
    if is_plan(native_mode) {
        if let Some(list) = now.as_array_mut() {
            list.push(IN_PLAN.into());
        }
    }
    now
}

pub(crate) fn is_plan(native_mode: Option<&str>) -> bool {
    native_mode.is_some_and(|mode| mode.trim().eq_ignore_ascii_case("plan"))
}

/// The reason on a card a Pi extension's own confirmation shows: it asks at every level.
pub(crate) const PI_EXTENSION_ASK_REASON: &str = "A Pi extension asks this itself.";

/// How the note starts on every Native Claude card for a removal that Claude's safety check, or
/// Ghostex's own reading of the command, called dangerous (acp/claude_flagged.rs `note`). The
/// card's own words for the user, and how Autopilot knows the card (`is_claude_flagged_removal`).
pub(crate) const CLAUDE_FLAGGED_REMOVAL_NOTE: &str = "This removal was flagged as dangerous.";

/// How the note starts on a Native Claude card that Claude asked about because the request
/// reaches outside the project folder, and how it starts when Claude's own safety check flagged
/// it (a write to a sensitive file among them); `CLAUDE_FULL_PERMISSIONS_NOTE` and the two
/// reasons after it are the same notes at Full permissions (acp/claude_flagged.rs `note`). The
/// cards' own words for the user, and how Autopilot knows them (`is_claude_flagged_place`).
pub(crate) const CLAUDE_OUTSIDE_FOLDER_NOTE: &str =
    "Claude asked because this is outside the project folder.";
pub(crate) const CLAUDE_SAFETY_CHECK_NOTE: &str = "Claude's own safety check flagged this";
pub(crate) const CLAUDE_FULL_PERMISSIONS_NOTE: &str =
    "Full permissions didn't approve this automatically because ";
pub(crate) const CLAUDE_FULL_OUTSIDE_FOLDER: &str = "it is outside the project folder.";
pub(crate) const CLAUDE_FULL_SAFETY_CHECK: &str = "Claude's own safety check flagged it";

/// True for an approval card whose note says Claude itself flagged where the request reaches:
/// outside the project folder, or a place its safety check names.
pub(crate) fn is_claude_flagged_place(reason: Option<&str>) -> bool {
    reason.map(str::trim_start).is_some_and(|reason| {
        reason.starts_with(CLAUDE_OUTSIDE_FOLDER_NOTE)
            || reason.starts_with(CLAUDE_SAFETY_CHECK_NOTE)
            || reason
                .strip_prefix(CLAUDE_FULL_PERMISSIONS_NOTE)
                .is_some_and(|why| {
                    why.starts_with(CLAUDE_FULL_OUTSIDE_FOLDER)
                        || why.starts_with(CLAUDE_FULL_SAFETY_CHECK)
                })
    })
}

/// True for an approval card whose note is a flagged removal's.
pub(crate) fn is_claude_flagged_removal(reason: Option<&str>) -> bool {
    reason.is_some_and(|reason| reason.trim_start().starts_with(CLAUDE_FLAGGED_REMOVAL_NOTE))
}

/// The reason on every card a Native fx chat in Auto shows: in Auto fx runs what its own check
/// allows and forwards only what that check held back. The card's own words for the user, and how
/// Autopilot knows the card (`is_fx_held_back_ask`).
pub(crate) const FX_HELD_BACK_ASK_REASON: &str = "fx's own check held this back in Auto.";

/// True when an Antigravity card's reason is only agy's own warning about always allowing, with
/// none of the notes Ghostex or agy's reviewer puts first when something other than the level asked.
pub(crate) fn is_agent_warning_alone(reason: &str) -> bool {
    let reason = reason.trim_start();
    ![
        antigravity_review::PERSON_ONLY_START,
        approval::NO_ALLOW_ONCE_START,
        "Full permissions didn't",
        delete_check::DELETE_CHECK_NOTE,
        FX_HELD_BACK_ASK_REASON,
    ]
    .iter()
    .any(|start| reason.starts_with(start))
}

/// True for an approval card fx forwarded in Auto after its own check held it back.
pub(crate) fn is_fx_held_back_ask(reason: Option<&str>) -> bool {
    // fx's own words follow on the next line when it gives some (host/).
    reason.is_some_and(|reason| reason.trim_start().starts_with(FX_HELD_BACK_ASK_REASON))
}

/// True for an approval card whose reason is the Codex driver's managed-network one.
pub(crate) fn is_codex_network_ask(reason: Option<&str>) -> bool {
    reason.is_some_and(|reason| reason.trim() == CODEX_NETWORK_ASK_REASON)
}

/// What every Native host says it is in its handshake (`clientInfo`): Ghostex, by its own name
/// and the app's real version.
///
/// CDXC:AgentProviders 2026-11-26 DECISION:
/// User, on the Antigravity compliance page (Q5150): Ghostex always identifies as itself, never as
/// another editor or client, and with the app's version (it sent the server crate's `0.1.0`).
pub(crate) fn client_info() -> Value {
    serde_json::json!({
        "name": "ghostex",
        "title": "Ghostex",
        "version": crate::constants::GXSERVER_VERSION,
    })
}
pub(crate) mod codex_update_to_start;
pub(crate) mod startup_error;
mod turn_quiet;
pub(crate) mod waiting_request;

pub use agy_share::run_command as run_shared_antigravity_command;
pub(crate) use agy_share::{
    message_to_another_chat as antigravity_message_to_another_chat,
    note_sign_in as note_antigravity_sign_in, TOOLS_NAME_ENV as SHARED_ANTIGRAVITY_TOOLS_NAME_ENV,
};
pub use approval::{AcpApprovalLevel, SESSION_ACP_APPROVAL_LEVEL_KEY};
pub(crate) use child_lifetime::ensure_dead_host_child_stopped;
pub use child_lifetime::run_watcher_command;
pub(crate) use codex_share::processes as shared_codex_processes;
pub(crate) use codex_share::{is_share_arguments, shared_agent};
pub use codex_share::{run_share_command, SHARE_COMMAND};

/// Settings key (comma-separated canonical agent families, e.g. `"claude,codex"`) recording
/// per-agent dismissals of the chat strip's "Switch to Native" offer (`Q4770`).
pub const NATIVE_SWITCH_OFFER_DISMISSED_KEY: &str = "nativeSwitchOfferDismissedAgents";

/// Has a Native Codex host open its resumed conversation at once instead of at the first message.
///
/// CDXC:AgentProviders 2026-12-24 WHY:
/// Since 2026-12-13 a resumed Codex host starts Codex only when something is asked of the conversation (`driver_codex/run.rs` `run`), so after an account switch there was no Codex whose login `restart_verification.rs` could check. It waited out its 30 seconds and every switch of a Native Codex chat ended in "The selected account did not start", which also turned the chat's automatic recovery off (four times on the user's computer, 20 and 21 December). The host an account switch starts opens the conversation right away; every other start still waits.
pub(crate) const OPEN_NOW_FLAG: &str = "--open-now";

/// Tells the host that it runs a GBot API chat, or a fork of one: held to the closed folders.
pub(crate) const GBOT_API_CHAT_FLAG: &str = "--gbot-api-chat";

/// Whether `command` invokes `ghostex acp-host` (or `gxserver acp-host`).
pub(crate) fn is_acp_host_command(command: &str) -> bool {
    let mut parts = command.split_whitespace();
    if let Some(exe) = parts.next() {
        let stem = exe.rsplit(['/', '\\']).next().unwrap_or(exe);
        if matches!(
            stem,
            "ghostex" | "ghostex.exe" | "gxserver" | "gxserver.exe"
        ) && parts.next() == Some("acp-host")
        {
            return true;
        }
    }
    command.split_whitespace().any(|token| token == "acp-host")
        && (command.contains("ghostex") || command.contains("gxserver"))
}

/// Look up a live `acp-host` for `(project_id, session_id)` via its per-session kernel lock (keyed
/// by `zmx_name`), the session's `zmx`/`wmx` process tree, and (on Unix) the system process list.
/// Returns `Ok(Some(pid))` (`0` when a lock is held without a readable PID) if a host is alive,
/// `Ok(None)` when none is found, and `Err(())` when the process table could not be read.
pub(crate) fn find_running_host_pid(
    paths: &GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
) -> Result<Option<u32>, ()> {
    if let Some(pid) = host_lock::is_host_lock_held(paths, zmx_name) {
        return Ok(Some(pid));
    }
    match crate::zmx::read_zmx_session_tree(zmx_name) {
        Ok(Some(tree)) => {
            if let Some(process) = tree
                .processes
                .iter()
                .find(|process| process.pid != tree.root && is_acp_host_command(&process.command))
            {
                return Ok(Some(u32::try_from(process.pid).unwrap_or(0)));
            }
        }
        Ok(None) => {}
        Err(()) => return Err(()),
    }
    let session_ref = format!("{server_id}:{project_id}:{session_id}");
    #[cfg(target_os = "macos")]
    {
        Ok(crate::zmx::process_table_macos::acp_host_pid_for_session(
            &session_ref,
            zmx_name,
        ))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        crate::zmx::linux_acp_host_pid(&session_ref, zmx_name)
    }
    #[cfg(not(unix))]
    {
        let _ = session_ref;
        Ok(None)
    }
}

/// Whether a live `ghostex acp-host` is running for `zmx_name` (via the session's lock file,
/// `zmx`/`wmx` tree, or process list). Unreadable process tables count as running so transient
/// read errors never trigger a restart.
pub(crate) fn host_process_running(zmx_name: &str) -> bool {
    let mut parts = zmx_name.split('-');
    if let (Some(server_id), Some(project_id), Some(session_id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    {
        if crate::ids::is_gxserver_server_id(server_id)
            && crate::ids::is_gxserver_project_id(project_id)
            && crate::ids::is_gxserver_session_id(session_id)
        {
            let paths = crate::paths::get_gxserver_paths(None);
            return match find_running_host_pid(&paths, server_id, project_id, session_id, zmx_name)
            {
                Ok(Some(_)) | Err(()) => true,
                Ok(None) => false,
            };
        }
    }
    match crate::zmx::read_zmx_session_tree(zmx_name) {
        Ok(Some(tree)) => tree
            .processes
            .iter()
            .any(|process| process.pid != tree.root && is_acp_host_command(&process.command)),
        Ok(None) => false,
        Err(()) => true,
    }
}

/// Canonical Native-capable agent family.
pub fn canonical_native_family(agent_family: &str) -> Option<&'static str> {
    spec::spec_for_family(agent_family).map(|spec| spec.family)
}

/// Canonical families whose "Switch to Native" strip offer the user dismissed in Settings.
pub fn dismissed_native_switch_families(
    settings: &serde_json::Map<String, Value>,
) -> Vec<&'static str> {
    let mut out = Vec::new();
    match settings.get(NATIVE_SWITCH_OFFER_DISMISSED_KEY) {
        Some(Value::String(raw)) => {
            for part in raw.split(',') {
                if let Some(family) = canonical_native_family(part) {
                    if !out.contains(&family) {
                        out.push(family);
                    }
                }
            }
        }
        Some(Value::Array(items)) => {
            for item in items {
                if let Some(family) = item.as_str().and_then(canonical_native_family) {
                    if !out.contains(&family) {
                        out.push(family);
                    }
                }
            }
        }
        Some(Value::Object(map)) => {
            for (key, value) in map {
                if value.as_bool() == Some(true) {
                    if let Some(family) = canonical_native_family(key) {
                        if !out.contains(&family) {
                            out.push(family);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Settings key (object map of `<agentFamily>: "non-cli" | "agent-cli"`) storing per-agent
/// session mode (`Agent CLI` default vs `Non-CLI`).
pub const SESSION_MODE_SETTING_KEY: &str = "agentSessionMode";

/// Legacy settings key (`{ "<agentFamily>": true }`) still read as `"non-cli"` when
/// `agentSessionMode` has no entry for that family.
pub const ACP_MODE_SETTING_KEY: &str = "agentAcpMode";

/// Session `runtimeSettings` key marking a session currently running in Non-CLI mode.
pub const SESSION_NON_CLI_ACTIVE_KEY: &str = "nonCliMode";

/// Legacy session `runtimeSettings` key kept in sync with `nonCliMode` for ACP-hosted sessions.
pub const SESSION_ACP_ACTIVE_KEY: &str = "acpMode";

/// Session `runtimeSettings` key naming the Non-CLI agent family (`antigravity`, future `codex`, ...).
pub const SESSION_ACP_FAMILY_KEY: &str = "acpFamily";

/// Session `runtimeSettings` key holding extra owner-configured command flags/env vars that
/// Non-CLI mode ignored, so the chat UI can display a visible one-line info notice.
pub const SESSION_NON_CLI_IGNORED_COMMAND_KEY: &str = "nonCliIgnoredCommand";

/// Whether Ghostex currently offers a Non-CLI host for `agent_family`.
pub fn supports_acp(agent_family: &str) -> bool {
    spec::spec_for_family(agent_family).is_some()
}

/// Explicit per-agent Non-CLI session mode setting from `settings`, or `None` when not set there.
/// Native for every agent that has it while agents in the terminal are hidden (CDXC:Experience
/// 2026-12-27 in packages/settings-catalog/src/agents_in_terminal.rs).
pub fn agent_acp_setting(
    settings: &serde_json::Map<String, Value>,
    agent_family: &str,
) -> Option<bool> {
    let canonical = canonical_native_family(agent_family)?;
    if !ghostex_settings_catalog::agents_in_terminal::shown(settings) {
        return Some(true);
    }
    if let Some(mode) = settings
        .get(SESSION_MODE_SETTING_KEY)
        .and_then(Value::as_object)
        .and_then(|map| map.get(canonical).or_else(|| map.get(agent_family)))
        .and_then(Value::as_str)
    {
        return Some(mode.eq_ignore_ascii_case("non-cli"));
    }
    settings
        .get(ACP_MODE_SETTING_KEY)
        .and_then(Value::as_object)
        .and_then(|map| map.get(canonical).or_else(|| map.get(agent_family)))
        .and_then(Value::as_bool)
}

/// Whether the user has opted `agent_family` into Non-CLI mode in Settings.
pub fn agent_acp_enabled(settings: &serde_json::Map<String, Value>, agent_family: &str) -> bool {
    agent_acp_setting(settings, agent_family) == Some(true)
}

/// Reads `agentSessionMode.<agent_family>` (falling back to legacy `agentAcpMode`) from Ghostex's
/// shared settings file (`native-sidebar-settings.json`).
pub fn agent_acp_enabled_in_shared_settings(agent_family: &str) -> bool {
    if !supports_acp(agent_family) {
        return false;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    crate::shared_settings_file::read_shared_settings(&paths)
        .and_then(|value| value.as_object().cloned())
        .is_some_and(|map| agent_acp_enabled(&map, agent_family))
}

/// Canonicalized Ghostex-owned attachment directories (`app_data_dir/i` and `app_data_dir/f`) that
/// Non-CLI image sends may read from. Excludes daemon state, cache, runtime, and arbitrary paths.
pub(crate) fn allowed_acp_image_dirs(paths: &GxserverPaths) -> Vec<PathBuf> {
    [paths.app_data_dir.join("i"), paths.app_data_dir.join("f")]
        .into_iter()
        .filter_map(|dir| fs::canonicalize(dir).ok())
        .collect()
}

/// Identify a supported raster image MIME type strictly from its leading magic bytes (never from
/// the file extension alone).
pub(crate) fn image_mime_from_magic(header: &[u8]) -> Option<&'static str> {
    if header.len() >= 8 && header.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if header.len() >= 3 && header.starts_with(b"\xff\xd8\xff") {
        return Some("image/jpeg");
    }
    if header.len() >= 6 && (header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a")) {
        return Some("image/gif");
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if header.len() >= 2 && header.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if header.len() >= 12 && (&header[4..12] == b"ftypavif" || &header[4..12] == b"ftypavis") {
        return Some("image/avif");
    }
    None
}

/// Validate one ACP image path: canonicalize, require containment in Ghostex's attachment/temp
/// directories, require a regular file within the 32 MiB attachment cap, and verify image magic
/// bytes before reading the body.
pub(crate) fn validate_acp_image_path(
    paths: &GxserverPaths,
    raw_path: &str,
) -> Result<(PathBuf, &'static str), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Image path cannot be empty.".to_string());
    }
    let canonical = fs::canonicalize(Path::new(trimmed))
        .map_err(|_| "Image attachment does not exist on this machine.".to_string())?;
    let allowed_dirs = allowed_acp_image_dirs(paths);
    if !allowed_dirs.iter().any(|dir| canonical.starts_with(dir)) {
        return Err(
            "Image attachments for Native sessions must live inside Ghostex's attachment directory."
                .to_string(),
        );
    }
    let metadata =
        fs::metadata(&canonical).map_err(|_| "Could not inspect image attachment.".to_string())?;
    if !metadata.is_file() {
        return Err("Image attachment must be a regular file.".to_string());
    }
    let max_bytes = SESSION_CHAT_IMAGE_MAX_BYTES as u64;
    if metadata.len() == 0 || metadata.len() > max_bytes {
        return Err(format!(
            "Image attachment must be between 1 byte and {} MiB.",
            SESSION_CHAT_IMAGE_MAX_BYTES / (1024 * 1024)
        ));
    }
    let mut file =
        File::open(&canonical).map_err(|_| "Could not open image attachment.".to_string())?;
    let mut header = [0u8; 16];
    let read_len = file
        .read(&mut header)
        .map_err(|_| "Could not read image attachment header.".to_string())?;
    let mime = image_mime_from_magic(&header[..read_len])
        .ok_or_else(|| "Image attachment is not a recognized image file.".to_string())?;
    Ok((canonical, mime))
}

/// Validate all `image_paths` for an ACP send and return their canonical paths.
pub(crate) fn validate_acp_image_paths(
    paths: &GxserverPaths,
    image_paths: &[String],
) -> Result<Vec<String>, DomainStateError> {
    let mut validated = Vec::with_capacity(image_paths.len());
    for raw in image_paths {
        let (canonical, _) =
            validate_acp_image_path(paths, raw).map_err(|message| DomainStateError {
                code: "invalidParams",
                message,
            })?;
        validated.push(canonical.to_string_lossy().into_owned());
    }
    Ok(validated)
}

/// Defensively validate and read a bounded image file inside `acp-host` before base64-encoding it.
pub(crate) fn read_validated_acp_image(
    paths: &GxserverPaths,
    raw_path: &str,
) -> Result<(Vec<u8>, &'static str), String> {
    let (canonical, _) = validate_acp_image_path(paths, raw_path)?;
    let max_bytes = SESSION_CHAT_IMAGE_MAX_BYTES as u64;
    let file =
        File::open(&canonical).map_err(|_| "Could not open image attachment.".to_string())?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read image attachment.".to_string())?;
    if bytes.is_empty() || bytes.len() as u64 > max_bytes {
        return Err("Image attachment exceeds the 32 MiB limit.".to_string());
    }
    let mime = image_mime_from_magic(&bytes)
        .ok_or_else(|| "Image attachment is not a recognized image file.".to_string())?;
    Ok((bytes, mime))
}

/// True while this session is running in Non-CLI mode (cleared once switched to Agent CLI).
pub fn session_is_non_cli(session: &Value) -> bool {
    session
        .pointer("/runtimeSettings/nonCliMode")
        .and_then(Value::as_bool)
        .or_else(|| {
            session
                .pointer("/runtimeSettings/acpMode")
                .and_then(Value::as_bool)
        })
        == Some(true)
}

/// True while this session is running through Ghostex's ACP Non-CLI host.
pub fn session_is_acp(session: &Value) -> bool {
    session_is_non_cli(session)
}

/// Resolve the canonical Native family for a session row, distinguishing OMP from Pi even though
/// both share the `"pi"` transcript decoder.
pub(crate) fn resolve_native_family_for_session(session: &Value) -> Option<String> {
    session
        .pointer("/runtimeSettings/acpFamily")
        .and_then(Value::as_str)
        .and_then(canonical_native_family)
        .or_else(|| {
            crate::session_chat_composer::session_chat_composer_agent_id(session)
                .as_deref()
                .and_then(canonical_native_family)
        })
        .or_else(|| {
            crate::session_chat_follower::session_chat_agent_for_session(session)
                .as_deref()
                .and_then(canonical_native_family)
        })
        .map(str::to_string)
}

/// The ACP family for a session currently running in ACP mode.
pub fn session_acp_family(session: &Value) -> Option<String> {
    if !session_is_acp(session) {
        return None;
    }
    resolve_native_family_for_session(session)
        .or_else(|| crate::session_chat_follower::session_chat_agent_for_session(session))
}

/// Extract the canonical Native family from an `/api/agentChatChannel` agent name (`"acp:claude"`).
pub fn acp_family_from_channel_agent(channel_agent: &str) -> Option<String> {
    channel_agent
        .trim()
        .strip_prefix("acp:")
        .and_then(canonical_native_family)
        .map(str::to_string)
}

fn extract_acp_flag_value<'a>(command: &'a str, flag: &str) -> Option<&'a str> {
    let acp_pos = command.find("acp-host")?;
    // Ensure `acp-host` is a standalone token, not part of another identifier.
    if acp_pos > 0 {
        let prev = command.as_bytes()[acp_pos - 1];
        if !prev.is_ascii_whitespace() && prev != b'"' && prev != b'\'' && prev != b';' {
            return None;
        }
    }
    let after_host = &command[acp_pos + "acp-host".len()..];
    let mut tokens = after_host.split_whitespace();
    while let Some(tok) = tokens.next() {
        let cleaned = tok.trim_matches(|c| c == '\'' || c == '"' || c == ';');
        if cleaned == flag {
            let val = tokens.next()?;
            let trimmed = val.trim_matches(|c| c == '\'' || c == '"' || c == ';');
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
            return None;
        }
        if let Some(rest) = cleaned.strip_prefix(&format!("{flag}=")) {
            let trimmed = rest.trim_matches(|c| c == '\'' || c == '"' || c == ';');
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
            return None;
        }
    }
    None
}

/// Extract the canonical Native agent family from a launch/resume startup command that invokes
/// `ghostex acp-host --agent <family>` (including wrapped restore scripts and PowerShell forms).
pub fn acp_family_from_launch_command(command: &str) -> Option<String> {
    extract_acp_flag_value(command, "--agent")
        .and_then(canonical_native_family)
        .map(str::to_string)
}

/// Extract the `--approval-level <level>` value from an `acp-host` launch/resume command.
pub fn acp_approval_level_from_launch_command(command: &str) -> Option<AcpApprovalLevel> {
    acp_family_from_launch_command(command)?;
    extract_acp_flag_value(command, "--approval-level").and_then(AcpApprovalLevel::parse)
}

/// Persist `nonCliMode: true`, `acpMode: true`, and `acpFamily` into `runtime_settings` so the
/// stored session row matches a running `acp-host` process. Preserves any stored `acpApprovalLevel`,
/// seeding it from `approval_level` only when absent. Returns `true` when any key changed.
pub fn apply_acp_runtime_settings(
    runtime_settings: &mut serde_json::Map<String, Value>,
    family: &str,
    approval_level: Option<AcpApprovalLevel>,
) -> bool {
    let mut changed = false;
    if runtime_settings
        .get(SESSION_NON_CLI_ACTIVE_KEY)
        .and_then(Value::as_bool)
        != Some(true)
    {
        runtime_settings.insert(SESSION_NON_CLI_ACTIVE_KEY.to_string(), Value::Bool(true));
        changed = true;
    }
    if runtime_settings
        .get(SESSION_ACP_ACTIVE_KEY)
        .and_then(Value::as_bool)
        != Some(true)
    {
        runtime_settings.insert(SESSION_ACP_ACTIVE_KEY.to_string(), Value::Bool(true));
        changed = true;
    }
    if runtime_settings
        .get(SESSION_ACP_FAMILY_KEY)
        .and_then(Value::as_str)
        != Some(family)
    {
        runtime_settings.insert(
            SESSION_ACP_FAMILY_KEY.to_string(),
            Value::String(family.to_string()),
        );
        changed = true;
    }
    if let Some(level) = approval_level {
        let has_level = runtime_settings
            .get(SESSION_ACP_APPROVAL_LEVEL_KEY)
            .and_then(Value::as_str)
            .and_then(AcpApprovalLevel::parse)
            .is_some();
        if !has_level {
            runtime_settings.insert(
                SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                Value::String(level.as_str().to_string()),
            );
            changed = true;
        }
    }
    changed
}
