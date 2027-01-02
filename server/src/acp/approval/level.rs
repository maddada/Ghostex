//! The approval levels, where a session keeps its own, and reading `acceptAllMode`.

use super::*;

/// Session `runtimeSettings` key storing the remembered ACP approval level for this session.
pub const SESSION_ACP_APPROVAL_LEVEL_KEY: &str = "acpApprovalLevel";

/// Session `runtimeSettings` key, `true` when the saved `acpApprovalLevel` was picked by the user
/// (the chat's Mode menu, phone or `ghostex` CLI, all through `channel.rs` `set_approval_level`)
/// rather than saved by Ghostex itself; the one-time 12.0 cleanup keeps a picked `ask`
/// (CDXC:NativeApprovals 2026-11-25 in `acp/approval_migration.rs`).
pub const SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY: &str = "acpApprovalLevelPicked";

/// Session `runtimeSettings` key, `true` when Ghostex saved `acpApprovalLevel` from something the
/// level settings do not name and must keep: the level a Terminal-based chat was running in when it
/// switched to Native, or the Ask a switch made by an agent starts in (`channel.rs`).
pub const SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY: &str = "acpApprovalLevelKept";

/// Whether a chat's saved `acpApprovalLevel` decides where it starts, instead of the permission
/// level its project or computer names now.
///
/// CDXC:NativeApprovals 2026-12-18 DECISION:
/// GitHub #1835, user answer Q1926 "Follow the level": a Native Antigravity chat kept asking about every command after its project was set to Skip permissions, because the chat had first started on Ask for risky things and its saved level won at every later start (agy without its sandbox, as on Ubuntu 24.04, asks about every command in its own Auto mode). A saved level now counts only when the person picked it (the chat's Mode menu, phone or CLI), when a GBot names it, or when it was carried over from a Terminal-based chat or set to Ask by an agent's switch; every other chat starts on its project's or computer's current level, and its saved level is brought in line before its host starts (`follow_settings_level`). Read-only threads, side chats and GBot API chats still always start in Ask (`resume_plan.rs` `force_ask`).
pub(crate) fn saved_level_counts(runtime_settings: &Map<String, Value>) -> bool {
    let flag = |key: &str| runtime_settings.get(key).and_then(Value::as_bool) == Some(true);
    if flag(SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY) || flag(SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY) {
        return true;
    }
    // A GBot that follows the computer names no level (gbots/level.rs).
    !crate::gbots::chat_follows(runtime_settings)
        && (runtime_settings
            .get("gbot")
            .and_then(|gbot| gbot.get("botId"))
            .and_then(Value::as_str)
            .is_some_and(|id| !id.trim().is_empty())
            || runtime_settings
                .get("gbotHome")
                .and_then(|home| home.get("approval"))
                .and_then(Value::as_str)
                .is_some())
}

/// Whether the chat itself names Ask, so that a mode in its agent's own command doesn't count.
pub(crate) fn chat_names_ask(session: &Value) -> bool {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .is_some_and(saved_level_counts)
        && stored_session_approval_level(session) == Some(AcpApprovalLevel::Ask)
}

/// Whether a chat's level is not its own to keep: a GBot's chat goes by its GBot, a side chat by
/// the chat it was opened from. Only an Ask picked in one of them counts.
fn level_comes_from_elsewhere(runtime_settings: &Map<String, Value>) -> bool {
    runtime_settings.contains_key(crate::gbots::CHAT_KEY)
        || runtime_settings.contains_key(crate::side_chats::PARENT_KEY)
}

/// The level a chat itself names for its starts in Terminal. `None` for a chat that follows its
/// agent, project and computer: without a pick of the user's own only an Ask counts
/// ([`chat_names_ask`]), so a level Ghostex carried over from a terminal is not one.
pub(crate) fn chat_names_level(session: &Value) -> Option<AcpApprovalLevel> {
    if chat_names_ask(session) {
        return Some(AcpApprovalLevel::Ask);
    }
    let runtime_settings = session.get("runtimeSettings").and_then(Value::as_object)?;
    let picked = runtime_settings
        .get(SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY)
        .and_then(Value::as_bool)
        == Some(true);
    stored_session_approval_level(session)
        .filter(|_| picked && !level_comes_from_elsewhere(runtime_settings))
}

/// Whether a level the user picks in this Terminal chat is saved as the chat's own. An Ask always is.
pub(crate) fn keeps_picked_level(session: &Value, level: AcpApprovalLevel) -> bool {
    level == AcpApprovalLevel::Ask
        || !session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .is_some_and(level_comes_from_elsewhere)
}

/// The level of a mode picked in a Terminal chat (its Mode menu, Codex's permissions). `None`
/// for a pick that is no level: Plan, and OpenCode's modes, which are its agents' names.
pub(crate) fn terminal_pick_level(
    provider: &str,
    mode: Option<&str>,
    permissions: Option<&str>,
) -> Option<AcpApprovalLevel> {
    let picked = match provider {
        // Codex's `mode` is Plan on or off.
        "codex" => permissions,
        "claude" | "antigravity" | "command-code" => mode,
        _ => None,
    };
    match picked?.trim() {
        "manual" | "default" | "ask-for-approval" | "read-only" => Some(AcpApprovalLevel::Ask),
        "accept-edits" => Some(AcpApprovalLevel::AutoEdits),
        "auto" | "approve-for-me" => Some(AcpApprovalLevel::Auto),
        "bypass" | "full-access" => Some(AcpApprovalLevel::FullAccess),
        _ => None,
    }
}

/// Takes a chat's own level away, because the user restarted it in Bypass since, or picked another
/// level than Ask in a chat whose level comes from elsewhere ([`level_comes_from_elsewhere`]; there
/// only an Ask goes). A GBot's chat below Full keeps the Ask, as its GBot names it, and loses only
/// the marks. Returns whether `runtime_settings` changed.
pub(crate) fn follow_again(
    runtime_settings: &mut Map<String, Value>,
    launch_settings: Option<&Map<String, Value>>,
) -> bool {
    let asks = read_trimmed_str(runtime_settings, SESSION_ACP_APPROVAL_LEVEL_KEY)
        .and_then(AcpApprovalLevel::parse)
        == Some(AcpApprovalLevel::Ask);
    let picked = runtime_settings
        .get(SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY)
        .and_then(Value::as_bool)
        == Some(true)
        && !level_comes_from_elsewhere(runtime_settings);
    if !(asks || picked) || !saved_level_counts(runtime_settings) {
        return false;
    }
    let marks = [
        SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY,
        SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY,
    ]
    .map(|key| runtime_settings.remove(key).is_some());
    let full = launch_settings.and_then(|launch| read_trimmed_str(launch, "acceptAllMode"))
        == Some("enabled");
    if saved_level_counts(runtime_settings) && !full {
        return marks.contains(&true);
    }
    runtime_settings.remove(SESSION_ACP_APPROVAL_LEVEL_KEY);
    true
}

/// Saves `launched` (the `--approval-level` of the `acp-host` command about to start, `None` for
/// the agent's own default) as the chat's level when its saved level does not count
/// ([`saved_level_counts`]), so the live channel hands the host the level it started on. Returns
/// whether `runtime_settings` changed.
pub(crate) fn follow_settings_level(
    runtime_settings: &mut Map<String, Value>,
    launched: Option<AcpApprovalLevel>,
) -> bool {
    if saved_level_counts(runtime_settings) {
        return false;
    }
    let saved = runtime_settings
        .get(SESSION_ACP_APPROVAL_LEVEL_KEY)
        .and_then(Value::as_str)
        .and_then(AcpApprovalLevel::parse);
    if saved == launched {
        return false;
    }
    match launched {
        Some(level) => {
            runtime_settings.insert(
                SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                Value::String(level.as_str().to_string()),
            );
        }
        None => {
            runtime_settings.remove(SESSION_ACP_APPROVAL_LEVEL_KEY);
        }
    }
    true
}

/// The four approval levels offered on the model list's Mode row for ACP sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AcpApprovalLevel {
    #[default]
    #[serde(rename = "ask")]
    Ask,
    #[serde(rename = "auto-edits")]
    AutoEdits,
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "full-access")]
    FullAccess,
}

impl AcpApprovalLevel {
    pub const ALL: [Self; 4] = [Self::Ask, Self::AutoEdits, Self::Auto, Self::FullAccess];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AutoEdits => "auto-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask for everything",
            Self::AutoEdits => "Auto-edits",
            Self::Auto => "Ask for risky things",
            Self::FullAccess => "Skip permissions",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ask" | "default" | "manual" | "supervised" | "approval-required"
            | "ask-for-approval" => Some(Self::Ask),
            "auto-edits" | "accept-edits" | "auto-accept-edits" | "auto_edits" | "auto_edit"
            | "accept_edits" => Some(Self::AutoEdits),
            "auto" => Some(Self::Auto),
            "full-access" | "full_access" | "full-permissions" | "full_permissions" | "bypass"
            | "yolo" | "accept-all" | "accept_all" => Some(Self::FullAccess),
            _ => None,
        }
    }

    pub const fn from_accept_all_default(enabled: bool) -> Self {
        if enabled {
            Self::FullAccess
        } else {
            Self::Ask
        }
    }

    /// Whether switching this ACP session in-place to the interactive CLI terminal should pass the
    /// CLI's accept-all flag.
    pub const fn implies_cli_accept_all(self) -> bool {
        matches!(self, Self::FullAccess)
    }

    /// Shift+Tab's next level: the three permission levels (CDXC:Permissions 2026-12-06 in
    /// gx-chat-core `acp_approval_mode`); a chat still on Auto-edits steps to Ask for risky things.
    pub const fn next_in_cycle(self) -> Self {
        match self {
            Self::Ask => Self::Auto,
            Self::AutoEdits => Self::Auto,
            Self::Auto => Self::FullAccess,
            Self::FullAccess => Self::Ask,
        }
    }

    /// Whether a non-owner caller (e.g. an agent session token or peer computer) may transition an
    /// ACP session from `current` to `target`. Raising permissions always requires an owner device;
    /// keeping the same level, lowering to `Ask`, or stepping down from `FullAccess` is allowed.
    pub const fn may_transition_without_owner(current: Self, target: Self) -> bool {
        matches!(
            (current, target),
            (Self::Ask, Self::Ask)
                | (Self::AutoEdits, Self::Ask | Self::AutoEdits)
                | (Self::Auto, Self::Ask | Self::Auto)
                | (Self::FullAccess, _)
        )
    }
}

pub(super) fn read_trimmed_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// True when an `acceptAllMode` string explicitly turns Full permissions on.
pub fn is_accept_all_enabled_value(raw: Option<&str>) -> bool {
    raw.map(str::trim)
        .is_some_and(|v| matches!(v, "enabled" | "acceptAll"))
}

/// True when an `acceptAllMode` string explicitly selects per-agent Auto mode.
pub fn is_accept_all_auto_value(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|v| v == "auto")
}

/// True when an `acceptAllMode` string explicitly turns accept-all off.
pub fn is_accept_all_disabled_value(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|v| v == "disabled")
}

fn accept_all_mode_rank(raw: Option<&str>, global_accept_all_enabled: bool) -> u8 {
    if is_accept_all_enabled_value(raw) {
        2
    } else if is_accept_all_auto_value(raw) {
        1
    } else if is_accept_all_disabled_value(raw) {
        0
    } else if global_accept_all_enabled {
        2
    } else {
        0
    }
}

/// True if changing `acceptAllMode` from `stored` to `incoming` raises the effective permission
/// level (e.g. Keep default -> Auto, Keep default/Auto -> Full permissions, or clearing
/// `"disabled"` while global `agentAcceptAllEnabled` is `true`).
pub fn accept_all_mode_change_raises(
    stored: Option<&str>,
    incoming: Option<&str>,
    global_accept_all_enabled: bool,
) -> bool {
    accept_all_mode_rank(incoming, global_accept_all_enabled)
        > accept_all_mode_rank(stored, global_accept_all_enabled)
}

/// Read the effective global `agentAcceptAllEnabled` boolean across shared settings
/// (`native-sidebar-settings.json`) and SQLite `agents.settings.v1` using the same shared reader
/// that launch and resume use (`agents::resolve_global_accept_all_enabled`).
pub fn global_accept_all_enabled_in_shared_settings(paths: &crate::paths::GxserverPaths) -> bool {
    crate::agents::read_global_accept_all_enabled_for_paths(paths)
}
