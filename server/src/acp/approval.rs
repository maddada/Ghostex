//! Approval levels and client-side permission policy for ACP (Non-CLI) sessions.
//!
//! Four levels live on the model list's Mode row:
//! - `ask`: ask before edits and commands
//! - `auto-edits`: auto-approve edit/delete/move strictly inside the session folder and writable
//!   roots (symlink-resolved) using an explicit allowlist of understood tool shapes; ask for
//!   commands and anything else
//! - `auto`: use the agent's own advertised ACP automatic mode when available, else behave like `ask`
//! - `full-access`: auto-approve everything
//!
//! Read-only tools (`read`, `search`, `think`) are auto-approved when the agent offers a one-time
//! allow option and `rawInput` does not carry a shell/command field. Auto-approvals strictly choose
//! `allow_once` (never `allow_always`) so Ghostex never writes permanent rules into the agent's own
//! allowlist.

use std::collections::VecDeque;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::domain::DomainStateError;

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

const MAX_SYMLINK_HOPS: usize = 40;
const MAX_RAW_INPUT_DEPTH: usize = 16;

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

fn read_trimmed_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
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

/// True when a shell command or startup text contains flags that bypass approvals or launch ACP
/// above `Ask` (`--dangerously-skip-permissions`, `--yolo`, `--accept-all`, `--approval-level`
/// above `ask`, `danger-full-access`, `bypassPermissions`, `--full-auto`, `--ask-for-approval never`,
/// Kiro's `--trust-all-tools`, Muse Code's `--disable-approval` and `--disable-sandbox`, Grok
/// Build's `--always-approve`, OpenCode's `--auto`, Amp's `--dangerously-allow-all`, Kimi's
/// `--auto-approve` and `-y`/`--yes`, Cursor CLI's (`cursor-agent` or `agent`) `--force`, `-f` and
/// `--auto-review`, Copilot's `--allow-all-tools`, `--allow-all-paths`, `--allow-all-urls` and
/// `COPILOT_ALLOW_ALL`, Codex's `--approve-for-me`, and Mastra Code's `MASTRACODE_YOLO=1`). The short or common forms
/// (`-f`, `-y`, `--yes`) count only when the command runs that agent's program.
///
/// CDXC:GBots 2026-11-30 WHY: GBots on every agent (PR #918 review): a GBot set to Ask is refused
/// on a row whose command already skips asking, and that check is this list. It missed switches
/// the agents' own `--help` documents (Copilot's `--allow-all-tools` started a GBot at Ask that
/// asked nothing), so each agent's list here is read from its help, not only from the switches
/// Ghostex adds itself.
/// SEE-ALSO: `accept_all_spec` in agents/accept_all.rs and `cli_accept_all_flag` in acp/spec.rs,
/// the flags Ghostex itself adds for accept-all, which this must keep seeing.
pub fn command_has_accept_all_flag(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    let tokens: Vec<String> = lower
        .split_whitespace()
        .map(|tok| {
            tok.trim_matches(|c: char| {
                matches!(c, '\'' | '"' | ';' | '&' | '|' | '(' | ')' | '\r' | '\n')
            })
            .to_string()
        })
        .filter(|tok| !tok.is_empty())
        .collect();
    // A Kiro command: Kiro is one of the words before the first flag, so a launcher in front
    // (`env kiro-cli chat -a`) does not hide it.
    let runs = |programs: &[&str]| {
        tokens
            .iter()
            .take_while(|tok| !tok.starts_with('-'))
            .any(|word| {
                word.rsplit(['/', '\\'])
                    .next()
                    .is_some_and(|name| programs.contains(&name.trim_end_matches(".exe")))
            })
    };
    let is_kiro = runs(&["kiro-cli", "kiro"]);
    // Cursor installs its CLI as both `cursor-agent` and `agent` (its own messages say `agent login`).
    let is_cursor = runs(&["cursor-agent", "agent"]);
    let is_kimi = runs(&["kimi"]);
    for (idx, tok) in tokens.iter().enumerate() {
        let next = tokens.get(idx + 1).map(String::as_str);
        if matches!(
            tok.as_str(),
            "--dangerously-skip-permissions"
                | "--dangerously-bypass-approvals-and-sandbox"
                | "--yolo"
                | "--accept-all"
                | "--full-auto"
                | "--allow-all"
                | "--bypass-permissions"
                // Kiro CLI: every tool trusted, nothing asked.
                | "--trust-all-tools"
                // Muse Code: no approval prompts, or no sandbox.
                | "--disable-approval"
                | "--disable-sandbox"
                // Grok Build: every tool call approved.
                | "--always-approve"
                // OpenCode 2: approves what is not explicitly denied.
                | "--auto"
                // Amp: every tool call allowed.
                | "--dangerously-allow-all"
                // Kimi: every action approved.
                | "--auto-approve"
                // Cursor CLI: every command allowed unless denied.
                | "--force"
                // Mastra Code: the variable Ghostex puts in front of its command (lowercased here).
                | "mastracode_yolo=1"
                // Copilot: each part of `--allow-all`.
                | "--allow-all-tools"
                | "--allow-all-paths"
                | "--allow-all-urls"
                // Codex: approvals answered by an automatic review.
                | "--approve-for-me"
                // Cursor CLI: a classifier runs the calls it deems safe without asking.
                | "--auto-review"
        ) {
            return true;
        }
        // Copilot: "true", "1", "yes", "on" or "y" in front of its command allows everything.
        if let Some(value) = tok.strip_prefix("copilot_allow_all=") {
            if matches!(value, "true" | "1" | "yes" | "on" | "y") {
                return true;
            }
        }
        // Cursor CLI's `-f` (its `--force`) and Kimi's `-y`/`--yes`: common short forms, so only
        // for those programs (`npx -y` fetches a package).
        if (is_cursor && tok == "-f") || (is_kimi && matches!(tok.as_str(), "-y" | "--yes")) {
            return true;
        }
        // Kiro's short form of the same flag, alone or bundled with others (`-ra`). `-a` is
        // Codex's `--ask-for-approval` elsewhere, so it counts only when the program is Kiro.
        if is_kiro
            && tok.len() > 1
            && tok.starts_with('-')
            && tok[1..].chars().all(|ch| ch.is_ascii_alphabetic())
            && tok.contains('a')
        {
            return true;
        }
        // Codex: `-c approval_policy=never`, with or without quotes around the value.
        if tok
            .replace(['"', '\''], "")
            .contains("approval_policy=never")
        {
            return true;
        }
        if tok.contains("danger-full-access")
            || tok.contains("bypasspermissions")
            || tok.contains("dangerously-skip-permissions")
            || tok.contains("dangerously-bypass-approvals-and-sandbox")
        {
            return true;
        }
        if let Some(val) = tok.strip_prefix("--approval-level=") {
            if AcpApprovalLevel::parse(val) != Some(AcpApprovalLevel::Ask) {
                return true;
            }
        } else if tok == "--approval-level" {
            if next.and_then(AcpApprovalLevel::parse) != Some(AcpApprovalLevel::Ask) {
                return true;
            }
        }
        if let Some(val) = tok
            .strip_prefix("--permission-mode=")
            .or_else(|| tok.strip_prefix("--approval-mode="))
            .or_else(|| tok.strip_prefix("--ask-for-approval="))
        {
            if matches!(
                val,
                "bypasspermissions" | "bypass" | "yolo" | "auto" | "never" | "full-auto"
            ) {
                return true;
            }
        } else if matches!(
            tok.as_str(),
            "--permission-mode" | "--approval-mode" | "--ask-for-approval" | "-a"
        ) {
            if matches!(
                next,
                Some("bypasspermissions" | "bypass" | "yolo" | "auto" | "never" | "full-auto")
            ) {
                return true;
            }
        }
    }
    false
}

/// True when an agent command carries anything that widens what its CLI does without asking:
/// an accept-all flag (`command_has_accept_all_flag`, Kiro's `--trust-all-tools` included), or
/// `--add-dir`, `--allowedTools`, `--settings`, `--mcp-config`, Kiro's `--trust-tools`, an
/// `--agent` other than Ghostex's own, a `--permission-mode` other than default or plan, a
/// variable set in front of the command, or anything else `agent_command_widens_reach` refuses.
///
/// CDXC:NativeApprovals 2026-11-30 WHY:
/// The security review of PR #880 found the save gates refused only accept-all flags, so an agent's own session token could save `claude --add-dir /` (which a Native chat now honors, acp/claude_add_dirs.rs, and which turns off its cards for reads outside the project), and the other flags that pre-approve tools or load other settings (`--allowedTools`, `--settings <file or JSON>`, `--permission-mode acceptEdits`, `--mcp-config`, `ANTHROPIC_BASE_URL=… claude`), which a Terminal-based chat types as written. The gates that decide who may save an agent's command or pass one to a new session ask this instead; only the user's own devices pass. `command_has_accept_all_flag` keeps its meaning, because it also says how a stored session ran.
/// SEE-ALSO: `guard_create_session_params`, `guard_update_session_params`, server/src/sidebar_hud/mutations.rs, server/src/server/security_gates.rs.
pub fn command_widens_agent_reach(cmd: &str) -> bool {
    agent_command_widens_reach(cmd, &[], AgentCommandUse::SavedRow)
}

/// True when a save by a caller other than the user's own devices would change an icon to or
/// from one that names an agent Ghostex knows. `current` is the icon of the row (or session)
/// before the save and `next` the one it would have after it. Which agent an icon means is read
/// as a start reads it (`agents::agent_icon_family`), so `kiro-cli` and `claude code` are Kiro's
/// and Claude's; and such an icon is kept as it is written, because other parts of Ghostex know
/// only the plain name: `claude` saved as `claude code` is a change.
///
/// CDXC:Security 2026-11-30 WHY:
/// A row's icon is how Ghostex reads which agent a custom row is, and one of the things that say which list its command is held to (`agent_command_widens_reach`). So the icon of an agent's row is the user's to change: with a new icon in the same request, a command of the icon's CLI would be judged as that CLI's row, and with a new icon alone Ghostex would stop adding the CLI's own words to a command that still runs it, or start adding them to another program. It holds for every agent Ghostex knows, not only Claude, Codex, Kiro and OpenClaude: with the icon and then the command changed in two requests, a row of one agent became a row of another, and some of them ask before nothing. Both save gates and the session guards ask this whether or not the command changes. A row that does not exist yet has no icon to change.
/// SEE-ALSO: server/src/sidebar_hud/mutations.rs (the sidebar save), server/src/server/security_gates.rs (a project's agent list), `guard_create_session_params`, `guard_update_session_params`.
pub fn agent_row_icon_change_refused(current: Option<&str>, next: Option<&str>) -> bool {
    fn icon(icon: Option<&str>) -> Option<&str> {
        icon.map(str::trim).filter(|icon| !icon.is_empty())
    }
    let (current, next) = (icon(current), icon(next));
    let names_agent = |icon: Option<&str>| icon.is_some_and(|icon| hint_agent(icon).is_some());
    current != next && (names_agent(current) || names_agent(next))
}

/// The agent Ghostex knows that a row's id or icon names, in any spelling a start reads as that
/// agent (`agents::agent_icon_family`): one of the built-in agents.
pub fn hint_agent(hint: &str) -> Option<String> {
    let family = crate::agents::agent_icon_family(hint)?;
    crate::sidebar_hud::default_sidebar_agent_identity(&family).map(|_| family)
}

/// The agent a command's program is the CLI of: a name in the table a start reads commands with
/// (`agents::agent_of_executable`, the account wrappers `cswap` and `xswap` included), or the
/// first word of a built-in agent's own command (`fx`).
fn program_agent(program: &str) -> Option<&'static str> {
    crate::agents::agent_of_executable(program)
        .or_else(|| crate::sidebar_hud::default_sidebar_agent_of_program(program))
}

/// True when `cmd` may not take the place of `stored`, the command a row or a session has now:
/// a changed command starts with the same program word, and only when that word is an agent's
/// CLI by bare name. A stored command with anything else in front (the user's own script, a
/// path, a variable, `env`, an account wrapper) stays as the user wrote it.
///
/// CDXC:Security 2026-11-30 WHY:
/// A row without an agent's id or icon is read by what its command runs, so its command is what says which agent it is. Held only to "a known CLI", a caller that is not the user's device could turn the user's own script row, or a row of one agent, into a row of another agent, and the agents differ in what they ask before doing. And what the user put in front of a CLI is theirs: a proxy address, the account a row runs on, a pinned binary. So a changed command keeps the stored command's program, on a saved row and on a session, and a stored row or session keeps its command when a request leaves it out (`agent_list_refusal` in server/security_gates.rs refuses, `guard_update_session_params` puts it back): left out in one request, it would count as new in the next.
pub fn agent_command_changes_agent(stored: &str, cmd: &str) -> bool {
    let stored_words: Vec<&str> = stored.trim().split(' ').collect();
    let (stored_at, stored_program) = command_program(&stored_words);
    let plain_cli = !stored_words[stored_at].contains('/')
        && !matches!(stored_program.as_str(), "cswap" | "xswap")
        && program_agent(&stored_program).is_some();
    let words: Vec<&str> = cmd.trim_matches(' ').split(' ').collect();
    // The same program word in the same place: `command claude` is not `claude` (it skips a
    // shell function or alias the user gave that name).
    !plain_cli || command_program(&words) != (stored_at, stored_program)
}

/// Where a command's program stands in its words (after an optional `command`) and its name.
/// Only Windows ignores a program's case and its `.exe` or `.cmd`: elsewhere `CLAUDE` and
/// `claude.exe` are other programs.
fn command_program(words: &[&str]) -> (usize, String) {
    let at = usize::from(words[0] == "command" && words.len() > 1);
    let program = if cfg!(windows) {
        let lower = words[at].to_ascii_lowercase();
        lower
            .trim_end_matches(".exe")
            .trim_end_matches(".cmd")
            .to_string()
    } else {
        words[at].to_string()
    };
    (at, program)
}

/// Where a command named by a caller other than the user's own devices is going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCommandUse {
    /// A saved agent row (Settings > Agents, a project's agent list): what every later chat of
    /// that agent starts with.
    SavedRow,
    /// One session's own command, on its create or update.
    Session,
}

/// True when a caller other than the user's own devices may not name this command for an agent:
/// `hints` are the agent's id and icon, which say which agent Ghostex reads the row as whatever
/// its command says.
///
/// CDXC:Security 2026-11-30 WHY:
/// A Terminal-based chat types the command into a shell (bash or zsh, PowerShell on Windows), and Ghostex adds what it needs at the end of the line (the read-only flags of a read-only thread, the deny list for secret folders, a GBot's sandbox profile, Claude's `--settings`). A list of characters a shell treats specially was tried first and kept missing some (a backslash in front of a quote, a quote inside a flag, zsh and PowerShell forms), so the rule is the other way round: from a caller that is not one of the user's own devices, a command is plain words separated by single spaces, each made only of letters, digits and `_ . / = : + % -`. No quotes, no backslash, nothing any of those shells expands, so every shell hands the program exactly the words the checks below read. A list of flags that widen what a CLI does was tried next and could not cover programs Ghostex does not know, so that is the other way round too: the program is the CLI of an agent Ghostex knows, by bare name (`program_agent`; no path, launcher or script stands in for it), it is the CLI of the agent the row's id and icon name, and the words after it are held to that CLI's short list (`claude_flags_allowed`, `codex_words_allowed`, `kiro_words_allowed`, `openclaude_flags_allowed`, `other_cli_words_allowed`): a model, an effort, and for Claude, Codex, Kiro and OpenClaude on a session's own command the conversation to resume. A saved row never names a conversation: every later chat of that agent would open inside it. Any other command is the user's to add or change in Settings > Agents; one that is already saved and sent back unchanged is not asked about (the callers compare first). The user's own devices are never asked.
/// SEE-ALSO: server/src/coordinators/read_only.rs and server/src/agents/launch_plan.rs (what is added to the command).
pub fn agent_command_widens_reach(
    cmd: &str,
    hints: &[Option<&str>],
    usage: AgentCommandUse,
) -> bool {
    let cmd = cmd.trim_matches(' ');
    if cmd.is_empty() {
        return false;
    }
    let words: Vec<&str> = cmd.split(' ').collect();
    // Plain words only. The one quoted form is the model Ghostex itself writes for a 1M-context
    // Claude model, as the value of `--model` (`is_quoted_window_model`).
    let plain = words.iter().enumerate().all(|(index, word)| {
        is_plain_word(word)
            || (index > 0 && words[index - 1] == "--model" && is_quoted_window_model(word))
    });
    if !plain {
        return true;
    }
    if command_has_accept_all_flag(cmd) {
        return true;
    }
    // The program: a bare name, after an optional `command`.
    let (at, program) = command_program(&words);
    if words[at].contains('/') {
        return true;
    }
    let program = program.as_str();
    let Some(agent) = program_agent(program) else {
        return true;
    };
    // A row whose id or icon names an agent runs that agent's CLI: Ghostex goes on reading the
    // row by its id and icon, and adds that agent's own words to whatever the command starts.
    let another_agents_row = hints
        .iter()
        .flatten()
        .filter_map(|hint| hint_agent(hint))
        .any(|named| named != agent);
    if another_agents_row {
        return true;
    }
    // The program and a short list of words, nothing else. Which conversation to open is a
    // session's own matter, never a saved row's.
    let after_program = &words[at + 1..];
    let conversation = usage == AgentCommandUse::Session;
    let allowed = match program {
        "claude" => claude_flags_allowed(after_program, conversation),
        "codex" => codex_words_allowed(after_program, conversation),
        "cswap" => after_account_wrapper(after_program)
            .is_some_and(|list| claude_flags_allowed(list, conversation)),
        "xswap" => after_account_wrapper(after_program)
            .is_some_and(|list| codex_words_allowed(list, conversation)),
        "kiro-cli" => kiro_words_allowed(after_program, conversation),
        "openclaude" => openclaude_flags_allowed(after_program, conversation),
        _ => other_cli_words_allowed(agent, program, after_program),
    };
    !allowed
}

/// The words after the program of any other agent Ghostex knows: the rest of that agent's own
/// command when `program` starts it (`run` after `rovo`), then only the flags Ghostex
/// itself writes for a model and an effort (agents/session_command.rs), each with one value.
fn other_cli_words_allowed(agent: &str, program: &str, words: &[&str]) -> bool {
    let own_words: Vec<&str> = crate::sidebar_hud::default_sidebar_agent_command(agent)
        .map(|command| command.split(' ').collect::<Vec<_>>())
        .filter(|command| command.first() == Some(&program))
        .map(|command| command[1..].to_vec())
        .unwrap_or_default();
    if words.len() < own_words.len() || words[..own_words.len()] != own_words[..] {
        return false;
    }
    let words = &words[own_words.len()..];
    let mut seen: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let (flag, glued) = match words[at].split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (words[at], None),
        };
        let allowed = match flag {
            "--model" | "-m" => flag_value(glued, words, &mut at).is_some_and(is_model_name),
            "--provider" => flag_value(glued, words, &mut at).is_some_and(|value| {
                !value.is_empty()
                    && !value.starts_with(['-', '.'])
                    && value.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
                    })
            }),
            "--effort" | "--thinking" | "--reasoning-effort" | "--reasoning" => {
                flag_value(glued, words, &mut at).is_some_and(|value| {
                    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_lowercase())
                })
            }
            _ => false,
        };
        if !allowed || seen.contains(&flag) {
            return false;
        }
        seen.push(flag);
        at += 1;
    }
    true
}

/// A word no shell changes: letters, digits and `_ . / = : + % -`. A comma is left out because
/// PowerShell reads `a,b` in an argument as a list and hands a program each item as its own word,
/// and `@` because PowerShell reads `@name` as "spread this variable".
fn is_plain_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_./=:+%-".contains(&byte))
}

/// A model name: letters, digits and `. _ : / -`, not starting with a dash. It is a name,
/// `provider/id` or `name:tag`, for every CLI: never an address or a path.
fn is_model_name(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let address = ["http:", "https:", "file:", "ftp:", "ws:", "wss:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme));
    !value.is_empty()
        && !value.starts_with(['-', '/', '.'])
        && !value.contains("//")
        && !value.contains("..")
        && !address
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/-".contains(&byte))
}

/// A 1M-context Claude model in single quotes, exactly as Ghostex writes it into a command:
/// `'opus[1m]'` (agents/session_command.rs `shell_word`). The brackets are a file name pattern to
/// a shell, so the name is only taken quoted: unquoted, zsh refuses the line when no file matches
/// and bash puts a matching file's name in its place. Between single quotes bash, zsh and
/// PowerShell all hand the program the text as written, and nothing but a model name fits here.
fn is_quoted_window_model(word: &str) -> bool {
    word.strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix("[1m]'"))
        .is_some_and(is_model_name)
}

/// The value of a flag: glued on with `=`, or the next word (which `at` then steps over).
fn flag_value<'a>(glued: Option<&'a str>, words: &[&'a str], at: &mut usize) -> Option<&'a str> {
    if glued.is_some() {
        return glued;
    }
    *at += 1;
    words.get(*at).copied()
}

fn is_conversation_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn is_effort(value: &str) -> bool {
    !value.is_empty() && value.len() <= 16 && value.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// The words after `claude` that a caller other than the user's own devices may save or pass:
/// a model, an effort, which conversation to resume, and the default or plan permission mode.
/// Anything else is refused: a first prompt, a subcommand (`mcp add`), and every other flag.
///
/// CDXC:Security 2026-11-30 WHY:
/// A list of flags to refuse can never be complete: a Claude or Codex command also takes a first prompt, subcommands that change the user's settings, and flags that load plugins, pick which settings files count, or move the folder the sandbox may write in. A saved row is what every later chat of that agent starts with, at the user's own level, so for a row Ghostex reads as Claude or Codex the rule is turned round: the program, and these flags, which are the ones Ghostex itself sets from the model and effort pickers and on a resume. The user's own devices are not checked and save any command.
fn claude_flags_allowed(words: &[&str], conversation: bool) -> bool {
    let mut at = 0;
    while at < words.len() {
        let word = words[at];
        let (flag, glued) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word, None),
        };
        let allowed = match flag {
            "--model" => flag_value(glued, words, &mut at)
                .is_some_and(|value| is_model_name(value) || is_quoted_window_model(value)),
            "--effort" => flag_value(glued, words, &mut at).is_some_and(is_effort),
            "--session-id" if conversation => {
                flag_value(glued, words, &mut at).is_some_and(is_conversation_id)
            }
            // With a conversation id, or alone (Claude then offers its list).
            "--resume" | "-r" if conversation => match glued {
                Some(value) => is_conversation_id(value),
                None => {
                    if words.get(at + 1).is_some_and(|next| !next.starts_with('-')) {
                        at += 1;
                        is_conversation_id(words[at])
                    } else {
                        true
                    }
                }
            },
            "--continue" | "-c" | "--fork-session" if conversation => glued.is_none(),
            "--permission-mode" => flag_value(glued, words, &mut at)
                .is_some_and(|value| matches!(value, "default" | "plan")),
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

/// The same for `codex`: `resume` with a conversation id or `--last`, a model, and the effort
/// (`-c model_reasoning_effort=<effort>`, the one config key allowed).
fn codex_words_allowed(words: &[&str], conversation: bool) -> bool {
    let mut at = 0;
    if conversation && words.first() == Some(&"resume") {
        at = 1;
        match words.get(1) {
            Some(&"--last") => at = 2,
            Some(next) if !next.starts_with('-') => {
                if !is_conversation_id(next) {
                    return false;
                }
                at = 2;
            }
            _ => {}
        }
    }
    while at < words.len() {
        let word = words[at];
        let (flag, glued) = match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (word, None),
        };
        let allowed = match flag {
            "--model" | "-m" => flag_value(glued, words, &mut at).is_some_and(is_model_name),
            "-c" | "--config" if glued.is_none() => {
                at += 1;
                words
                    .get(at)
                    .and_then(|value| value.strip_prefix("model_reasoning_effort="))
                    .is_some_and(is_effort)
            }
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

/// The words after `cswap` or `xswap` when they are `run <account> [--share-history] --`, from
/// the word after `--` on: the CLI's own words, with no CLI name in front, which is how Ghostex
/// writes an account's command (accounts/launch.rs `command`). `None` for any other shape.
fn after_account_wrapper<'a, 'b>(words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    let mut at = 0;
    if words.get(at) != Some(&"run") {
        return None;
    }
    at += 1;
    if !crate::acp::spec::is_valid_account_wrapper_slot(words.get(at)?) {
        return None;
    }
    at += 1;
    if words.get(at) == Some(&"--share-history") {
        at += 1;
    }
    if words.get(at) != Some(&"--") {
        return None;
    }
    Some(&words[at + 1..])
}

/// The words after `kiro-cli`: `chat`, Ghostex's own Kiro agent (`--agent ghostex`, the only
/// agent: a Kiro agent file carries its own trusted tools), a model, and for a session's own
/// command the conversation to resume.
fn kiro_words_allowed(words: &[&str], conversation: bool) -> bool {
    let mut at = usize::from(words.first() == Some(&"chat"));
    while at < words.len() {
        let word = words[at];
        let (flag, glued) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word, None),
        };
        let allowed = match flag {
            "--agent" => flag_value(glued, words, &mut at) == Some("ghostex"),
            "--model" => flag_value(glued, words, &mut at).is_some_and(is_model_name),
            "--resume" if conversation => glued.is_none(),
            "--resume-id" if conversation => {
                flag_value(glued, words, &mut at).is_some_and(is_conversation_id)
            }
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

/// The words after `openclaude`: Claude's list without the effort and the 1M-context model
/// form, which are Claude Code's own.
fn openclaude_flags_allowed(words: &[&str], conversation: bool) -> bool {
    let no_effort = words
        .iter()
        .all(|word| *word != "--effort" && !word.starts_with("--effort="));
    let no_quoted_model = words.iter().all(|word| !word.contains('\''));
    no_effort && no_quoted_model && claude_flags_allowed(words, conversation)
}

/// What a caller that is not one of the user's own devices is told when its agent command is
/// refused.
pub fn refused_agent_command_message(cmd: &str) -> &'static str {
    if command_has_accept_all_flag(cmd) {
        "An agent can't set an agent command with accept-all flags. Ask the user to add or change this command in Settings > Agents."
    } else {
        "An agent can set an agent command only to the CLI of an agent Ghostex knows (for example `claude`, `codex` or `opencode`), the one its row is for, with a model and an effort and nothing else. Ask the user to add or change this command in Settings > Agents."
    }
}

/// What a caller that is not one of the user's own devices is told when it would change which
/// agent a row or a session is, or remove a row.
pub const AGENT_ROW_USER_ONLY_MESSAGE: &str = "An agent can't change an agent's icon, turn it into another agent, or remove it from the list. Ask the user to do that in Settings > Agents.";

/// The `runtimeSettings` keys that hold the command a session wakes and forks with
/// (`agentCommand`, the account's `accountCommand` and its `accountBaseCommand`) and the marks
/// that start a Terminal-based Claude in bypass mode. gxserver writes them itself at launch, on
/// an account switch and when the user picks Restart in Full permissions; no client sends them.
///
/// CDXC:Security 2026-11-30 WHY:
/// A wake and a fork of a Terminal-based session build their command from these stored keys (agents/resume_plan.rs), not from the launch settings the other checks read, and an update replaces the stored runtime settings with what the request sent. So for a caller that is not one of the user's own devices a create drops them and an update keeps their stored values, in the same place and way the Native keys and the approval level are kept. That also holds when the request is about another chat of the same project.
/// SEE-ALSO: server/src/session_chat_mode_restart.rs (the marks), server/src/previous_session_restore.rs (a restore carries the commands over and checks them).
const LAUNCH_RUNTIME_KEYS: &[&str] = &[
    "agentCommand",
    "accountCommand",
    "accountBaseCommand",
    crate::session_chat_mode_restart::START_IN_BYPASS_KEY,
    crate::session_chat_mode_restart::RESTART_KEY,
];

/// The `runtimeSettings` keys that say which conversation a session is and where its agent
/// keeps it: the conversation's id and transcript (`agentSessionId`, `agentSessionPath`), and
/// for a conversation gxserver found on disk the mark and the agent's own folder it was found
/// in (`externalSession`, `externalAgentHome`).
///
/// CDXC:Security 2026-11-30 WHY:
/// A wake reads these. For a conversation found on disk it starts the agent's CLI with that folder as its home (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, a Hermes profile; agents/resume_plan.rs), so the folder decides which settings, permission rules, hooks and sign-in the agent runs with, and the id decides which conversation opens. gxserver writes them itself: when it finds a conversation on disk (external_sessions.rs), when it restores one (`create_session` copies the stored row), and from the agent's hooks and its own readings as a chat runs (agents/session_state_ingest.rs, which is not this route). No client sends them through a session create or update, so for a caller that is not one of the user's own devices a create drops them and an update keeps the stored values, beside `LAUNCH_RUNTIME_KEYS`.
const SESSION_CONVERSATION_KEYS: &[&str] = &[
    "externalSession",
    "externalAgentHome",
    "agentSessionId",
    "agentSessionPath",
    // The agent gxserver read the session as running (agents/identity): with one of these a
    // plain terminal counts as an agent's session, and a rename then makes it one.
    "agentName",
    "agentId",
];

/// The `runtimeSettings` keys gxserver writes for Ghostex Flow: the lane a chat was made in, the
/// Space it kept, who picked its account, and the mark of Flow's own chat. The first three decide
/// which accounts and connected apps a chat gets, the last hides a chat outside Flow and holds what that chat may do,
/// so for a caller that is not one of the user's own devices a create drops them and an update
/// keeps the stored values, beside `LAUNCH_RUNTIME_KEYS`.
const FLOW_RUNTIME_KEYS: &[&str] = &[
    crate::flow_lanes::MADE_IN_KEY,
    crate::flow_lanes::KEPT_KEY,
    crate::accounts::space_pool::PICK_KEY,
    crate::flow_agent::FLOW_CHAT_KEY,
];

/// The `runtimeSettings` keys only gxserver writes, straight into the row, whoever calls: the
/// record of a chat's earlier agents (joined_chat/record.rs) and the marks of a chat that gets a
/// project (project_chat/start.rs, no_project/after_turn.rs), and when the user last wrote to it,
/// which keeps its work from being slowed (free_computers/slow.rs). An update replaces `runtimeSettings`
/// whole, so it keeps them as stored, and a create starts without them.
const GXSERVER_RUNTIME_KEYS: &[&str] = &[
    crate::joined_chat::record::JOINED_CHAT_KEY,
    crate::project_chat::PROJECT_CHAT_KEY,
    crate::no_project::GOES_TO_KEY,
    crate::session_chat_send::sender_mark::LAST_USER_MESSAGE_AT_KEY,
];

/// The launch setting that names the Hermes profile a session starts on
/// (`acp::hermes::resolve_hermes_profile_for_launch`).
///
/// CDXC:Security 2026-11-30 WHY:
/// A caller that is not one of the user's own devices may not name a profile in a command (`hermes -p <profile>` is not on any list of `agent_command_widens_reach`), so it may not name one beside the command either: a create from such a caller drops this key and an update keeps the stored value. A Hermes chat in a bot's project still starts on that bot's profile, which comes from the project's marks (`bot_projects::bot_agent_config`).
const SESSION_BOT_PROFILE_KEY: &str = "botProfile";

fn value_has_non_empty_text(val: Option<&Value>) -> bool {
    val.and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

/// Guard and normalize session creation parameters across `/api/createSession`,
/// `/api/createAgentSession`, and `/api/createWorktreeSession`:
/// - Non-user-device callers (`Principal::Session`, guests, extensions) trying to force
///   `launchSettings.acceptAllMode` (`"enabled"` / `"acceptAll"`), raise
///   `runtimeSettings.acpApprovalLevel` above `Ask`, or pass accept-all flags in `agentCommand`
///   are explicitly refused (`403 forbidden`).
/// - On `/api/createSession` (`strip_raw_launch_plan == true`), non-user-device callers are also
///   refused when supplying raw `launchSettings.agentLaunchPlan` or `launchSettings.startupText`
///   so they cannot smuggle `--approval-level full-access` or `--dangerously-skip-permissions`.
/// - For all callers, client-supplied `runtimeSettings.acpApprovalLevel` is stripped so project,
///   agent, launch, and global `acceptAllMode` defaults always govern the starting level.
pub fn guard_create_session_params(
    params: &Map<String, Value>,
    is_user_device: bool,
    strip_raw_launch_plan: bool,
) -> Result<Map<String, Value>, DomainStateError> {
    let mut cleaned = params.clone();
    if !is_user_device {
        // Which coordinator on another computer started a session is named only by that
        // computer's own create (`start-thread --computer`, a connected computer, so a user
        // device) or one of the user's own doors here; an agent's create never names one
        // (security review of #996). Both places a create carries it: `createWorktreeSession`'s
        // own param and the new session's `runtimeSettings`.
        cleaned.remove(crate::coordinators::REMOTE_COORDINATOR_THREAD_OF_PARAM);
        // `createWorktreeSession` takes the lane beside the runtime settings.
        cleaned.remove(crate::flow_lanes::MADE_IN_KEY);
        if let Some(runtime) = cleaned
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            runtime.remove(crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY);
        }
        if let Some(raw_level) = cleaned
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .and_then(|rt| rt.get(SESSION_ACP_APPROVAL_LEVEL_KEY))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if AcpApprovalLevel::parse(raw_level) != Some(AcpApprovalLevel::Ask) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can start a session above Ask approval."
                        .to_string(),
                });
            }
        }
        // The agent the request names, by its id and icon: what Ghostex reads its command as.
        let hints = [
            cleaned.get("agentId").and_then(Value::as_str),
            cleaned
                .get("launchSettings")
                .and_then(|launch| launch.get("icon"))
                .and_then(Value::as_str),
        ];
        // A session of one agent never carries another agent's icon: for a built-in agent with
        // no saved row the request's own icon is the one the session keeps.
        if let [Some(by_id), Some(by_icon)] = hints.map(|hint| hint.and_then(hint_agent)) {
            if by_id != by_icon {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: AGENT_ROW_USER_ONLY_MESSAGE.to_string(),
                });
            }
        }
        if let Some(cmd) = cleaned.get("agentCommand").and_then(Value::as_str) {
            if agent_command_widens_reach(cmd, &hints, AgentCommandUse::Session) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: refused_agent_command_message(cmd).to_string(),
                });
            }
        }
        if let Some(launch) = cleaned.get("launchSettings").and_then(Value::as_object) {
            let incoming_accept = launch.get("acceptAllMode").and_then(Value::as_str);
            if is_accept_all_enabled_value(incoming_accept)
                || is_accept_all_auto_value(incoming_accept)
            {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can start a session with elevated permissions."
                        .to_string(),
                });
            }
            if let Some(cmd) = launch.get("agentCommand").and_then(Value::as_str) {
                if agent_command_widens_reach(cmd, &hints, AgentCommandUse::Session) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: refused_agent_command_message(cmd).to_string(),
                    });
                }
            }
            let has_raw_startup = value_has_non_empty_text(launch.get("startupText"));
            let has_raw_plan = strip_raw_launch_plan
                && launch.get("agentLaunchPlan").is_some_and(|v| !v.is_null());
            if has_raw_plan || has_raw_startup {
                return Err(DomainStateError {
                    code: "forbidden",
                    message:
                        "Only your own devices can supply a raw launch plan or startup command."
                            .to_string(),
                });
            }
        }
    }
    if let Some(runtime) = cleaned
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        runtime.remove(SESSION_ACP_APPROVAL_LEVEL_KEY);
        runtime.remove(SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY);
        runtime.remove(SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY);
        for key in GXSERVER_RUNTIME_KEYS {
            runtime.remove(*key);
        }
        if !is_user_device {
            // Non-user-device callers may never spoof GBot chat metadata (`gbot` / `gbotHome`),
            // which Non-CLI `launch_plan.rs` reads to raise starting `acpApprovalLevel`.
            runtime.remove("gbot");
            runtime.remove("gbotHome");
            // Nor Autopilot's supervisor mark, which starts the agent without asking
            // (`crate::autopilot::starts_without_asking`).
            runtime.remove(crate::autopilot::SUPERVISOR_LAUNCH_KEY);
            // Nor the commands and marks a wake or fork starts the agent with, nor which
            // conversation the session is and where its agent keeps it, nor what Ghostex Flow
            // notes about a chat: gxserver writes them itself.
            for key in LAUNCH_RUNTIME_KEYS
                .iter()
                .chain(SESSION_CONVERSATION_KEYS)
                .chain(FLOW_RUNTIME_KEYS)
            {
                runtime.remove(*key);
            }
        }
    }
    if !is_user_device {
        if let Some(launch) = cleaned
            .get_mut("launchSettings")
            .and_then(Value::as_object_mut)
        {
            if strip_raw_launch_plan {
                launch.remove("agentLaunchPlan");
            }
            launch.remove("startupText");
            // Which Hermes profile a session runs on comes from its project's bot marks or
            // from the saved agent's command, never from the request (`SESSION_BOT_PROFILE_KEY`).
            launch.remove(SESSION_BOT_PROFILE_KEY);
        }
    }
    // From any caller: launch settings name their command as `agentCommand`, the key the checks
    // above read. Nothing reads a `command` there (CDXC:Security 2026-11-30 in
    // agents/launch_plan.rs `resolve_project_agent_config`), so none is stored.
    if let Some(launch) = cleaned
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        launch.remove("command");
    }
    Ok(cleaned)
}

/// The waiting card (`agentActivity.sessionChatPrompt`) stays as stored through
/// `/api/updateSession`, whoever calls: an update that leaves `agentActivity` out keeps the stored
/// one while it holds a card, and one that names it gets the stored card put back (or taken out
/// when none is stored).
///
/// CDXC:Security 2026-11-30 WHY:
/// The card is written only by the agent's own reports (hooks, its Native host) and gxserver's own cards. `/api/updateSession` replaces `runtimeSettings` whole, so an update that named it without the card erased an open card, and one with another card in it, from any session's token, rewrote what the card said the agent asked.
fn keep_stored_session_chat_prompt(
    stored_runtime: Option<&Map<String, Value>>,
    incoming_runtime: &mut Map<String, Value>,
) {
    let stored_activity = stored_runtime
        .and_then(|m| m.get("agentActivity"))
        .and_then(Value::as_object);
    let stored_prompt = stored_activity.and_then(|m| m.get("sessionChatPrompt"));
    match incoming_runtime
        .get_mut("agentActivity")
        .and_then(Value::as_object_mut)
    {
        Some(incoming_activity) => match stored_prompt {
            Some(prompt) => {
                incoming_activity.insert("sessionChatPrompt".to_string(), prompt.clone());
            }
            None => {
                incoming_activity.remove("sessionChatPrompt");
            }
        },
        None => {
            if let Some(activity) = stored_activity.filter(|_| stored_prompt.is_some()) {
                incoming_runtime
                    .insert("agentActivity".to_string(), Value::Object(activity.clone()));
            }
        }
    }
}

/// Enforce the single-source-of-truth rule on `/api/updateSession`:
/// - Non-user-device callers trying to raise `runtimeSettings.acpApprovalLevel`, wipe stored
///   `acpApprovalLevel` via `"runtimeSettings": null`, enable `launchSettings.acceptAllMode`,
///   remove a `"disabled"` override (including via `"launchSettings": null`) while global
///   `agentAcceptAllEnabled` is `true`, or inject/modify `agentLaunchPlan`, `startupText`, or
///   accept-all `agentCommand` flags are explicitly refused (`403 forbidden`).
/// - For ALL callers, `runtimeSettings.acpApprovalLevel` is preserved from the stored session so
///   only `acp::channel::set_approval_level` can change a session's approval level.
pub fn guard_update_session_params(
    current_session: Option<&Value>,
    params: &Map<String, Value>,
    is_user_device: bool,
    global_accept_all_enabled: bool,
) -> Result<Map<String, Value>, DomainStateError> {
    let mut cleaned = params.clone();
    let stored_runtime = current_session
        .and_then(|s| s.get("runtimeSettings"))
        .and_then(Value::as_object);
    let stored_launch = current_session
        .and_then(|s| s.get("launchSettings"))
        .and_then(Value::as_object);
    let stored_level = current_session
        .and_then(stored_session_approval_level)
        .unwrap_or(AcpApprovalLevel::Ask);
    let stored_is_or_was_non_cli = stored_runtime.is_some_and(|m| {
        m.contains_key(crate::acp::SESSION_NON_CLI_ACTIVE_KEY)
            || m.contains_key(crate::acp::SESSION_ACP_ACTIVE_KEY)
            || m.contains_key(crate::acp::SESSION_ACP_FAMILY_KEY)
            || m.contains_key(SESSION_ACP_APPROVAL_LEVEL_KEY)
    });

    if cleaned.contains_key("runtimeSettings") {
        let is_object = cleaned.get("runtimeSettings").is_some_and(Value::is_object);
        let stored_is_read_only_non_cli = stored_is_or_was_non_cli
            && stored_runtime
                .and_then(|m| m.get(crate::coordinators::READ_ONLY_THREAD_KEY))
                .and_then(Value::as_bool)
                == Some(true);
        if !is_object {
            // Passing `"runtimeSettings": null` (or a non-object) would overwrite the stored
            // runtime object with `{}` in `merge_session_update`, wiping `acpApprovalLevel`.
            if !is_user_device {
                if stored_is_read_only_non_cli {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can clear read-only mode on a session."
                            .to_string(),
                    });
                }
                if stored_runtime
                    .and_then(|m| m.get(SESSION_ACP_APPROVAL_LEVEL_KEY))
                    .is_some()
                {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message:
                            "Only your own devices can clear or raise a session's approval level."
                                .to_string(),
                    });
                }
            }
            cleaned.insert("runtimeSettings".to_string(), Value::Object(Map::new()));
        }
        if let Some(incoming_runtime) = cleaned
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            if !is_user_device {
                if stored_is_read_only_non_cli
                    && incoming_runtime
                        .get(crate::coordinators::READ_ONLY_THREAD_KEY)
                        .and_then(Value::as_bool)
                        != Some(true)
                {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can clear read-only mode on a session."
                            .to_string(),
                    });
                }
                if let Some(raw_requested) = incoming_runtime
                    .get(SESSION_ACP_APPROVAL_LEVEL_KEY)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let requested = AcpApprovalLevel::parse(raw_requested);
                    let allowed = requested.is_some_and(|target| {
                        AcpApprovalLevel::may_transition_without_owner(stored_level, target)
                    });
                    if !allowed {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "Only your own devices can raise a session's approval level."
                                .to_string(),
                        });
                    }
                }
                // Preserve Non-CLI mode identity from the stored session so non-user-device
                // callers cannot toggle a Non-CLI session's mode flags in SQLite.
                for protected_key in [
                    crate::acp::SESSION_NON_CLI_ACTIVE_KEY,
                    crate::acp::SESSION_ACP_ACTIVE_KEY,
                    crate::acp::SESSION_ACP_FAMILY_KEY,
                ] {
                    match stored_runtime.and_then(|m| m.get(protected_key)) {
                        Some(val) => {
                            incoming_runtime.insert(protected_key.to_string(), val.clone());
                        }
                        None => {
                            incoming_runtime.remove(protected_key);
                        }
                    }
                }
                if stored_is_read_only_non_cli {
                    incoming_runtime.insert(
                        crate::coordinators::READ_ONLY_THREAD_KEY.to_string(),
                        Value::Bool(true),
                    );
                }
                // The commands and marks a wake or fork starts the agent with stay as stored,
                // and so does which conversation the session is and where its agent keeps it.
                // Which coordinator on another computer started this session as its thread is set
                // by that create only: an agent may not make a session (its own included) into
                // one, or take that away (security review of #996, finding 4).
                for key in LAUNCH_RUNTIME_KEYS
                    .iter()
                    .chain(SESSION_CONVERSATION_KEYS)
                    .chain(FLOW_RUNTIME_KEYS)
                    .chain(&[crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY])
                    .chain(&crate::agents::subworker_links::REMOTE_SUBWORKER_PARAMS)
                {
                    match stored_runtime.and_then(|m| m.get(*key)) {
                        Some(val) => {
                            incoming_runtime.insert((*key).to_string(), val.clone());
                        }
                        None => {
                            incoming_runtime.remove(*key);
                        }
                    }
                }
            }
            keep_stored_session_chat_prompt(stored_runtime, incoming_runtime);
            // Always keep the stored `acpApprovalLevel` (and whether the user picked it or Ghostex
            // must keep it) so `/api/updateSession` cannot diverge from
            // `acp::channel::set_approval_level`, and what only gxserver writes.
            for key in [
                SESSION_ACP_APPROVAL_LEVEL_KEY,
                SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY,
                SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY,
            ]
            .iter()
            .chain(GXSERVER_RUNTIME_KEYS)
            .copied()
            {
                match stored_runtime.and_then(|m| m.get(key)) {
                    Some(val) => {
                        incoming_runtime.insert(key.to_string(), val.clone());
                    }
                    None => {
                        incoming_runtime.remove(key);
                    }
                }
            }
        }
    }

    if !is_user_device && cleaned.contains_key("launchSettings") {
        let incoming_launch = cleaned.get("launchSettings").and_then(Value::as_object);
        let stored_accept = stored_launch
            .and_then(|m| m.get("acceptAllMode"))
            .and_then(Value::as_str);
        let incoming_accept = incoming_launch
            .and_then(|m| m.get("acceptAllMode"))
            .and_then(Value::as_str);
        if accept_all_mode_change_raises(stored_accept, incoming_accept, global_accept_all_enabled)
        {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Only your own devices can enable accept-all on a session.".to_string(),
            });
        }
        // A session keeps its icon: an update replaces the stored launch settings, so the icon
        // is compared with the stored one here and put back below when the request leaves it out.
        let stored_icon = stored_launch
            .and_then(|m| m.get("icon"))
            .and_then(Value::as_str);
        let built_in_icon = current_session
            .and_then(|s| s.get("agentId"))
            .and_then(Value::as_str)
            .map(|id| id.trim().to_ascii_lowercase())
            .and_then(|id| crate::sidebar_hud::default_sidebar_agent_identity(&id))
            .map(|(_, icon)| icon);
        let current_icon = stored_icon
            .filter(|icon| !icon.trim().is_empty())
            .or(built_in_icon);
        let incoming_icon = incoming_launch
            .and_then(|m| m.get("icon"))
            .and_then(Value::as_str)
            .filter(|icon| !icon.trim().is_empty());
        if incoming_icon.is_some() && agent_row_icon_change_refused(current_icon, incoming_icon) {
            return Err(DomainStateError {
                code: "forbidden",
                message: AGENT_ROW_USER_ONLY_MESSAGE.to_string(),
            });
        }
        if let Some(launch) = incoming_launch {
            let stored_plan = stored_launch.and_then(|m| m.get("agentLaunchPlan"));
            if let Some(incoming_plan) = launch.get("agentLaunchPlan").filter(|v| !v.is_null()) {
                if stored_plan != Some(incoming_plan) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can modify a session's launch plan."
                            .to_string(),
                    });
                }
            }
            let stored_startup = stored_launch
                .and_then(|m| m.get("startupText"))
                .and_then(Value::as_str);
            if let Some(incoming_startup) = launch
                .get("startupText")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                if stored_startup != Some(incoming_startup) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can set a session's startup command."
                            .to_string(),
                    });
                }
            }
            let stored_cmd = stored_launch
                .and_then(|m| m.get("agentCommand"))
                .and_then(Value::as_str);
            if let Some(incoming_cmd) = launch.get("agentCommand").and_then(Value::as_str) {
                let hints = [
                    current_session
                        .and_then(|s| s.get("agentId"))
                        .and_then(Value::as_str),
                    launch.get("icon").and_then(Value::as_str),
                    current_icon,
                ];
                // The session keeps the program its command runs now. One that has no command
                // of its own takes one only when its id or icon says which agent it is.
                // A built-in agent's session that stores none has that agent's own command.
                let built_in_command = current_session
                    .and_then(|s| s.get("agentId"))
                    .and_then(Value::as_str)
                    .map(|id| id.trim().to_ascii_lowercase())
                    .and_then(|id| crate::sidebar_hud::default_sidebar_agent_command(&id));
                let another_agent = match stored_cmd
                    .filter(|stored| !stored.trim().is_empty())
                    .or(built_in_command)
                {
                    Some(stored) => agent_command_changes_agent(stored, incoming_cmd),
                    None => !hints
                        .iter()
                        .flatten()
                        .any(|hint| hint_agent(hint).is_some()),
                };
                if stored_cmd != Some(incoming_cmd)
                    && (another_agent
                        || agent_command_widens_reach(
                            incoming_cmd,
                            &hints,
                            AgentCommandUse::Session,
                        ))
                {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: refused_agent_command_message(incoming_cmd).to_string(),
                    });
                }
            }
        }
    }
    // Launch settings sent as `null` would drop the stored icon and command with everything
    // else; as an empty object they get both back below.
    if !is_user_device
        && cleaned
            .get("launchSettings")
            .is_some_and(|v| !v.is_object())
    {
        cleaned.insert("launchSettings".to_string(), Value::Object(Map::new()));
    }
    // From any caller: never a command beside `agentCommand` (see `guard_create_session_params`).
    if let Some(launch) = cleaned
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        launch.remove("command");
        // An update replaces the stored launch settings, so what says which agent the session
        // is stays when the request leaves it out: its icon and its command.
        if !is_user_device {
            // The Hermes profile stays as stored, whatever the request says.
            match stored_launch.and_then(|m| m.get(SESSION_BOT_PROFILE_KEY)) {
                Some(stored) => launch.insert(SESSION_BOT_PROFILE_KEY.to_string(), stored.clone()),
                None => launch.remove(SESSION_BOT_PROFILE_KEY),
            };
            for key in ["icon", "agentCommand"] {
                if !value_has_non_empty_text(launch.get(key)) {
                    match stored_launch.and_then(|m| m.get(key)) {
                        Some(stored) => launch.insert(key.to_string(), stored.clone()),
                        None => launch.remove(key),
                    };
                }
            }
        }
    }

    Ok(cleaned)
}

/// Read the remembered per-session ACP approval level from `session.runtimeSettings`, if set.
pub fn stored_session_approval_level(session: &Value) -> Option<AcpApprovalLevel> {
    session
        .pointer(&format!(
            "/runtimeSettings/{SESSION_ACP_APPROVAL_LEVEL_KEY}"
        ))
        .and_then(Value::as_str)
        .and_then(AcpApprovalLevel::parse)
}

/// Resolve an explicit starting approval level for an ACP session when Ghostex overrides the
/// agent CLI's own default:
/// 1. Remembered per-session level (`runtimeSettings.acpApprovalLevel`), when it counts
///    ([`saved_level_counts`]).
/// 2. Per-launch / per-agent / global `acceptAllMode` when it enables skip-permissions
///    (`"enabled"` / `"acceptAll"`, or inherited `agentAcceptAllEnabled: true`) -> `Some(FullAccess)`.
/// 3. Inherited (`"inherit"` / absent) with the agent's saved command in Settings > Agents
///    starting its CLI with approvals off (Claude `--dangerously-skip-permissions`, Codex
///    `--dangerously-bypass-approvals-and-sandbox`) -> `Some(FullAccess)`, as Terminal mode runs it
///    (CDXC:NativeApprovals 2026-11-25 in `acp/spec.rs` `owner_command_requests_full_access`).
/// 4. Keep default (`acceptAllMode: "disabled"`, or `"inherit"` / absent with
///    `agentAcceptAllEnabled: false`) -> `None`, so `acp-host` keeps the agent CLI's own default
///    approval mode (e.g. Claude's `permissions.defaultMode` or Codex's `config.toml`).
pub fn resolve_explicit_starting_level(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
) -> Option<AcpApprovalLevel> {
    resolve_explicit_starting_level_in(
        family,
        runtime_settings,
        agent_config,
        launch_settings,
        global_settings,
        None,
    )
}

/// The level a Native chat of this computer's permission level starts in: Skip permissions is
/// Full permissions, Ask for risky things the agent's own automatic mode (Auto), and Ask for
/// everything keeps the agent's own default (`None`).
pub fn starting_level_of(
    level: ghostex_settings_catalog::permission_level::PermissionLevel,
) -> Option<AcpApprovalLevel> {
    use ghostex_settings_catalog::permission_level::PermissionLevel;
    match level {
        PermissionLevel::AskEverything => None,
        PermissionLevel::AskRisky => Some(AcpApprovalLevel::Auto),
        PermissionLevel::SkipPermissions => Some(AcpApprovalLevel::FullAccess),
    }
}

/// [`resolve_explicit_starting_level`] for a chat in `project` (a project row, whose own
/// permission level, or its main project's for a worktree, comes before this computer's).
///
/// CDXC:Permissions 2026-12-06 WHY: with nothing more specific (the chat's own Mode, its launch, its agent's override), a chat starts from the permission level (Q710: per computer, then per project), not from Agent approvals, which the level keeps in step for older readers only. A Full permissions saved before levels existed is Skip permissions (`migrate_permission_level`), so those chats start where they did.
pub fn resolve_explicit_starting_level_in(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
    project: Option<&Value>,
) -> Option<AcpApprovalLevel> {
    if let Some(remembered) = read_trimmed_str(runtime_settings, SESSION_ACP_APPROVAL_LEVEL_KEY)
        .and_then(AcpApprovalLevel::parse)
        .filter(|_| saved_level_counts(runtime_settings))
    {
        return Some(remembered);
    }
    let explicit_override = |val: Option<&str>| match val {
        Some("enabled" | "acceptAll") => Some(Some(AcpApprovalLevel::FullAccess)),
        Some("auto") => Some(Some(AcpApprovalLevel::Auto)),
        Some("disabled") => Some(None),
        _ => None,
    };
    // Explicit per-launch `acceptAllMode` (`"enabled"` / `"auto"` / `"disabled"`) takes precedence
    // over per-agent config, which in turn takes precedence over global `agentAcceptAllEnabled`.
    explicit_override(read_trimmed_str(launch_settings, "acceptAllMode"))
        .or_else(|| explicit_override(read_trimmed_str(agent_config, "acceptAllMode")))
        .unwrap_or_else(|| {
            if crate::acp::spec::owner_command_requests_full_access(
                family,
                read_trimmed_str(agent_config, "command"),
            ) {
                return Some(AcpApprovalLevel::FullAccess);
            }
            let project_id = project
                .and_then(|project| project.get("projectId"))
                .and_then(Value::as_str);
            let main_project = project.and_then(crate::autopilot::main_project_of);
            starting_level_of(
                ghostex_settings_catalog::permission_level::level_for_project(
                    global_settings,
                    project_id,
                    main_project.as_deref(),
                ),
            )
        })
}

/// Resolve a concrete starting approval level for an ACP session, falling back to `Ask` when
/// Ghostex keeps the CLI default.
pub fn resolve_starting_level(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
) -> AcpApprovalLevel {
    resolve_explicit_starting_level(
        family,
        runtime_settings,
        agent_config,
        launch_settings,
        global_settings,
    )
    .unwrap_or(AcpApprovalLevel::Ask)
}

/// True when an ACP native mode id represents an automatic, edit-auto-approving, or bypass/yolo
/// mode that must not be chosen as the safe fallback when leaving `Auto`.
pub fn is_auto_or_bypass_mode_id(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    matches!(lower.as_str(), "auto" | "auto_mode" | "auto-mode")
        || lower.contains("bypass")
        || lower.contains("yolo")
        || lower.contains("full")
        || lower.contains("accept-all")
        || lower.contains("accept_all")
        || lower.contains("allow-all")
        || lower.contains("allow_all")
        || lower.contains("auto-approve")
        || lower.contains("auto_approve")
        || lower.contains("unrestricted")
        || lower.contains("accept-edit")
        || lower.contains("accept_edit")
        || lower.contains("auto-edit")
        || lower.contains("auto_edit")
        || lower.contains("dont_ask")
        || lower.contains("dont-ask")
}

/// Find the agent's advertised automatic ACP mode (e.g. `id: "auto"`), excluding edit-only or
/// bypass/yolo modes. Returns `None` when the agent advertises no automatic mode.
pub fn find_advertised_auto_mode_id(available_modes: &Value) -> Option<String> {
    let modes = available_modes.as_array()?;
    let mut fallback_label_match = None;
    for item in modes {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("modeId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id_lower = id.to_ascii_lowercase();
        if matches!(id_lower.as_str(), "auto" | "auto_mode" | "auto-mode") {
            return Some(id.to_string());
        }
        let label_lower = item
            .get("name")
            .or_else(|| item.get("label"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if fallback_label_match.is_none()
            && label_lower == "auto"
            && !id_lower.contains("edit")
            && !id_lower.contains("bypass")
            && !id_lower.contains("yolo")
            && !id_lower.contains("full")
        {
            fallback_label_match = Some(id.to_string());
        }
    }
    fallback_label_match
}

/// Find the agent's default/ask ACP mode to use when leaving `Auto` (so `Ask`, `Auto-edits`, and
/// `Full access` keep the agent sending `session/request_permission` to `acp-host`).
pub fn find_advertised_default_mode_id(
    available_modes: &Value,
    initial_mode: Option<&str>,
) -> Option<String> {
    let mode_ids: Vec<String> = available_modes
        .as_array()
        .map(|modes| {
            modes
                .iter()
                .filter_map(|item| {
                    item.get("id")
                        .or_else(|| item.get("modeId"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    for wanted in [
        "default",
        "ask",
        "manual",
        "supervised",
        "ask-for-approval",
        "approval-required",
        "normal",
        "standard",
        "code",
    ] {
        if let Some(id) = mode_ids.iter().find(|id| id.eq_ignore_ascii_case(wanted)) {
            return Some(id.clone());
        }
    }

    if let Some(initial) = initial_mode
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !is_auto_or_bypass_mode_id(s))
    {
        return Some(initial.to_string());
    }

    // Fallback: any advertised mode that is not auto/bypass/edit-auto/plan.
    mode_ids.into_iter().find(|id| {
        let lower = id.to_ascii_lowercase();
        !is_auto_or_bypass_mode_id(id)
            && lower != "plan"
            && lower != "read-only"
            && lower != "readonly"
    })
}

/// High-level category of an ACP `toolCall` for approval evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCategory {
    /// `read`, `search`, `think` (without shell/command fields): never asked.
    ReadOnly,
    /// `edit`, `delete`, `move` (without shell/command fields): auto-approved in `Auto-edits` only
    /// when every resolved target path stays strictly inside `cwd` or a configured writable root.
    FileMutation,
    /// `execute`, `fetch`, `switch_mode`, `other`, omitted/unknown, or any call carrying a command
    /// field in `rawInput`: always asked in `Ask` and `Auto-edits`.
    Other,
}

fn canonical_key(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn is_command_key(norm: &str) -> bool {
    matches!(
        norm,
        "command"
            | "commandline"
            | "cmd"
            | "cmdline"
            | "script"
            | "shell"
            | "shellcommand"
            | "argv"
            | "exec"
    )
}

/// Keys that hold raw file content / replacement text / patch text and must NEVER be JSON-parsed
/// or searched for command keys (otherwise editing `mcp.json` or `tasks.json` containing
/// `"command"` would falsely downgrade to a shell command).
fn is_file_body_key(norm: &str) -> bool {
    matches!(
        norm,
        "content"
            | "contents"
            | "filecontent"
            | "newfilecontent"
            | "sourcecode"
            | "newsource"
            | "text"
            | "newtext"
            | "oldtext"
            | "newcontent"
            | "oldcontent"
            | "newstring"
            | "oldstring"
            | "newstr"
            | "oldstr"
            | "replacement"
            | "replacementcontent"
            | "targetcontent"
            | "codecontent"
            | "code"
            | "body"
            | "data"
            | "snippet"
            | "oldsnippet"
            | "newsnippet"
            | "inserttext"
            | "search"
            | "replace"
            | "before"
            | "after"
            | "patch"
            | "patchtext"
            | "diff"
            | "difftext"
            | "unifieddiff"
            | "rawpatch"
    )
}

fn raw_input_contains_command(value: &Value, depth: usize) -> bool {
    if depth > MAX_RAW_INPUT_DEPTH {
        return true;
    }
    match value {
        // Only JSON-parse a top-level stringified `rawInput` (depth == 0), NEVER nested file-body
        // strings such as `Content: "{\"command\": ...}"` when editing JSON config files.
        Value::String(text) if depth == 0 => {
            let trimmed = text.trim();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(parsed) => raw_input_contains_command(&parsed, depth + 1),
                    Err(_) => false,
                }
            } else {
                false
            }
        }
        Value::Array(items) => items
            .iter()
            .any(|item| raw_input_contains_command(item, depth + 1)),
        Value::Object(map) => {
            for (key, val) in map {
                let norm = canonical_key(key);
                if is_command_key(&norm) {
                    let non_empty = match val {
                        Value::Null => false,
                        Value::String(s) => !s.trim().is_empty(),
                        Value::Array(arr) => !arr.is_empty(),
                        _ => true,
                    };
                    if non_empty {
                        return true;
                    }
                }
                if is_file_body_key(&norm) && val.is_string() {
                    continue;
                }
                if raw_input_contains_command(val, depth + 1) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

pub fn classify_tool_call(params: &Value) -> ToolCategory {
    if let Some(raw_input) = params.pointer("/toolCall/rawInput") {
        if raw_input_contains_command(raw_input, 0) {
            return ToolCategory::Other;
        }
    }
    let kind = params
        .pointer("/toolCall/kind")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match kind.as_str() {
        "read" | "search" | "think" => ToolCategory::ReadOnly,
        "edit" | "delete" | "move" => ToolCategory::FileMutation,
        _ => ToolCategory::Other,
    }
}

/// Permission option parsed from ACP `session/request_permission`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpPermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}

/// Outcome of evaluating a single ACP `session/request_permission` against the session's live
/// approval level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    AutoApprove {
        option_id: String,
    },
    AskUser {
        /// Plain-language note shown on the approval card when an expected auto-approval could not
        /// run (for example, in Full access or when the agent only offered `allow_always`).
        reason: Option<String>,
    },
}

/// Select ONLY a one-time allow option (`kind == "allow_once"`). Never selects `allow_always`.
pub fn select_allow_once_option(options: &[AcpPermissionOption]) -> Option<String> {
    options
        .iter()
        .find(|opt| opt.kind == "allow_once" && !opt.option_id.trim().is_empty())
        .map(|opt| opt.option_id.clone())
}

fn no_allow_once_reason(options: &[AcpPermissionOption], level: AcpApprovalLevel) -> String {
    let has_allow_always = options.iter().any(|opt| opt.kind == "allow_always");
    if has_allow_always {
        if level == AcpApprovalLevel::FullAccess {
            "Full permissions didn't approve this automatically because the agent only offered a saved allow option. Ghostex asked you instead of saving it.".to_string()
        } else {
            "This agent only offered a saved allow option, so Ghostex asked you instead of saving it."
                .to_string()
        }
    } else if level == AcpApprovalLevel::FullAccess {
        "Full permissions didn't approve this automatically because the agent didn't offer a one-time allow option.".to_string()
    } else {
        "This agent didn't offer a one-time allow option, so Ghostex asked you to choose."
            .to_string()
    }
}

/// Evaluate one `session/request_permission` against `level`, `writable_roots`, and `cwd`.
pub fn evaluate_permission(
    level: AcpApprovalLevel,
    params: &Value,
    options: &[AcpPermissionOption],
    writable_roots: &[PathBuf],
    cwd: &Path,
) -> PermissionDecision {
    let category = classify_tool_call(params);
    let wants_auto_approve = match category {
        ToolCategory::ReadOnly => true,
        ToolCategory::FileMutation => match level {
            AcpApprovalLevel::FullAccess => true,
            AcpApprovalLevel::AutoEdits => {
                file_mutation_stays_inside_roots(params, writable_roots, cwd)
            }
            AcpApprovalLevel::Ask | AcpApprovalLevel::Auto => false,
        },
        ToolCategory::Other => matches!(level, AcpApprovalLevel::FullAccess),
    };

    // Skip permissions' delete check (acp/delete_check.rs): at Full permissions a delete command
    // becomes a card that gxserver hands to the supervisor model.
    if wants_auto_approve
        && level == AcpApprovalLevel::FullAccess
        && super::delete_check::request_deletes(params)
        && super::delete_check::delete_check_active()
    {
        return PermissionDecision::AskUser {
            reason: Some(super::delete_check::DELETE_CHECK_NOTE.to_string()),
        };
    }
    if wants_auto_approve {
        if let Some(option_id) = select_allow_once_option(options) {
            return PermissionDecision::AutoApprove { option_id };
        }
        return PermissionDecision::AskUser {
            reason: Some(no_allow_once_reason(options, level)),
        };
    }

    PermissionDecision::AskUser { reason: None }
}

/// Canonicalize `cwd` and any additional writable roots, dropping duplicates and empty paths.
pub fn canonicalize_writable_roots(cwd: &Path, extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for raw in std::iter::once(cwd).chain(extra_roots.iter().map(PathBuf::as_path)) {
        if raw.as_os_str().is_empty() {
            continue;
        }
        let resolved = resolve_path_with_symlinks(raw, cwd).or_else(|| fs::canonicalize(raw).ok());
        if let Some(path) = resolved {
            if !roots.iter().any(|existing| existing == &path) {
                roots.push(path);
            }
        }
    }
    roots
}

enum OwnedComponent {
    Prefix(std::ffi::OsString),
    RootDir,
    CurDir,
    ParentDir,
    Normal(std::ffi::OsString),
}

fn owned_components(path: &Path) -> VecDeque<OwnedComponent> {
    path.components()
        .map(|comp| match comp {
            Component::Prefix(prefix) => OwnedComponent::Prefix(prefix.as_os_str().to_os_string()),
            Component::RootDir => OwnedComponent::RootDir,
            Component::CurDir => OwnedComponent::CurDir,
            Component::ParentDir => OwnedComponent::ParentDir,
            Component::Normal(part) => OwnedComponent::Normal(part.to_os_string()),
        })
        .collect()
}

/// Char-safe ASCII case-insensitive prefix strip. Never panics on multi-byte UTF-8 boundaries.
fn strip_ascii_prefix_ignore_case<'a>(input: &'a str, ascii_prefix: &str) -> Option<&'a str> {
    let prefix_bytes = ascii_prefix.as_bytes();
    if input
        .as_bytes()
        .get(..prefix_bytes.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix_bytes))
    {
        input.get(prefix_bytes.len()..)
    } else {
        None
    }
}

fn percent_decode_strict(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            let byte = ((hi << 4) | lo) as u8;
            if byte == 0 {
                return None;
            }
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Parse a `file://` URI strictly into a local filesystem path. Fails closed (`None`) for remote
/// authorities, query/fragment components, malformed percent-encoding, or non-absolute paths.
fn parse_file_uri(text: &str) -> Option<PathBuf> {
    let rest = strip_ascii_prefix_ignore_case(text, "file://")?;
    if rest.contains('?') || rest.contains('#') {
        return None;
    }
    let path_part = if let Some(after_slash) = rest.strip_prefix('/') {
        format!("/{after_slash}")
    } else if let Some(after_host) = strip_ascii_prefix_ignore_case(rest, "localhost/") {
        format!("/{after_host}")
    } else {
        return None;
    };
    let decoded = percent_decode_strict(&path_part)?;
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            return Some(PathBuf::from(&decoded[1..]));
        }
    }
    Some(PathBuf::from(decoded))
}

fn is_windows_drive_relative(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && !matches!(bytes.get(2), Some(b'\\' | b'/'))
}

/// Matches any RFC 3986 URI scheme prefix of length >= 2 (e.g. `file:/etc/passwd`, `http://...`,
/// `vscode:...`), without colliding with single-letter Windows drive prefixes (`C:\...`).
fn has_uri_scheme_prefix(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once(':') else {
        return false;
    };
    if scheme.len() < 2 {
        return false;
    }
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

/// Matches Windows `%ENVVAR%` expansion syntax (e.g. `%USERPROFILE%\.ssh`).
fn has_windows_percent_env(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start && bytes.get(end) == Some(&b'%') {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Matches shell variable/command substitution (`${...}`, `$(...)`, a leading `$IDENT` path
/// segment like `$HOME/.bashrc` or `$home/.bashrc`, or a mid-path all-uppercase `$ENV_VAR`
/// segment) while allowing legitimate filenames and framework dynamic route segments containing
/// `$` (`app/routes/users.$id.tsx`, `app/routes/$id/page.tsx`, `src/routes/$types.d.ts`,
/// `store$.ts`).
fn has_shell_var_syntax(text: &str) -> bool {
    if text.contains("${") || text.contains("$(") {
        return true;
    }
    for (idx, segment) in text.split(['/', '\\']).enumerate() {
        if let Some(ident) = segment.strip_prefix('$') {
            let valid_ident = !ident.is_empty()
                && ident
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
                && ident
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
            if valid_ident {
                let all_upper_env = ident.chars().any(|ch| ch.is_ascii_uppercase())
                    && !ident.chars().any(|ch| ch.is_ascii_lowercase());
                if idx == 0 || all_upper_env {
                    return true;
                }
            }
        }
    }
    false
}

fn has_unsafe_path_syntax(text: &str) -> bool {
    text.trim().is_empty()
        || text.contains('\0')
        || text.starts_with('~')
        || text.contains("://")
        || has_uri_scheme_prefix(text)
        || is_windows_drive_relative(text)
        || has_windows_percent_env(text)
        || has_shell_var_syntax(text)
}

/// Resolve `raw_path` relative to `cwd` while following every symlink component, including
/// dangling symlinks whose final target does not exist yet. Fails closed (`None`) on tilde paths,
/// shell/env variable expansion (`$HOME`, `${VAR}`, `$(...)`, `%USERPROFILE%`), URI schemes other
/// than valid local `file://` URIs, Windows drive-relative paths (`C:foo`), symlink loops, NUL
/// bytes, or non-`NotFound` filesystem errors.
pub fn resolve_path_with_symlinks(raw_path: &Path, cwd: &Path) -> Option<PathBuf> {
    let text = raw_path.to_str()?;
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let parsed_path = if strip_ascii_prefix_ignore_case(trimmed, "file://").is_some() {
        let uri_path = parse_file_uri(trimmed)?;
        let uri_text = uri_path.to_str()?;
        if has_unsafe_path_syntax(uri_text) {
            return None;
        }
        uri_path
    } else {
        if has_unsafe_path_syntax(trimmed) {
            return None;
        }
        PathBuf::from(trimmed)
    };

    // On Windows, a Prefix component without a RootDir is drive-relative (`C:foo`): fail closed.
    let mut has_prefix = false;
    let mut has_root = false;
    for comp in parsed_path.components() {
        match comp {
            Component::Prefix(_) => has_prefix = true,
            Component::RootDir => has_root = true,
            _ => {}
        }
    }
    if has_prefix && !has_root {
        return None;
    }

    let abs = if parsed_path.is_absolute() {
        parsed_path
    } else {
        cwd.join(parsed_path)
    };
    let mut queue = owned_components(&abs);
    let mut resolved = PathBuf::new();
    let mut hops = 0usize;

    while let Some(comp) = queue.pop_front() {
        match comp {
            OwnedComponent::Prefix(prefix) => {
                resolved.push(prefix);
            }
            OwnedComponent::RootDir => {
                resolved.push(Component::RootDir.as_os_str());
            }
            OwnedComponent::CurDir => {}
            OwnedComponent::ParentDir => {
                resolved.pop();
            }
            OwnedComponent::Normal(part) => {
                let candidate = resolved.join(&part);
                match fs::symlink_metadata(&candidate) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        hops += 1;
                        if hops > MAX_SYMLINK_HOPS {
                            return None;
                        }
                        let target = fs::read_link(&candidate).ok()?;
                        if target.as_os_str().is_empty()
                            || target.to_str().is_some_and(|s| s.contains('\0'))
                        {
                            return None;
                        }
                        let target_components = owned_components(&target);
                        if target.is_absolute() {
                            resolved.clear();
                        }
                        for target_comp in target_components.into_iter().rev() {
                            queue.push_front(target_comp);
                        }
                    }
                    Ok(_) => {
                        resolved = fs::canonicalize(&candidate).unwrap_or(candidate);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        resolved = candidate;
                    }
                    Err(_) => {
                        return None;
                    }
                }
            }
        }
    }
    if resolved.as_os_str().is_empty() {
        return None;
    }
    Some(resolved)
}

fn push_unique(paths: &mut Vec<String>, path: &str) {
    if !paths.iter().any(|existing| existing == path) {
        paths.push(path.to_string());
    }
}

/// Execution-context directory keys (`cwd`, `workdir`, `root`): validated to stay inside (or equal
/// to) `writable_roots`, but NOT treated as mutation targets themselves (so `cwd: "<project_root>"`
/// does not fail strict `resolved != root`).
fn is_context_dir_key(norm: &str) -> bool {
    matches!(
        norm,
        "cwd" | "workdir" | "workingdirectory" | "root" | "rootdir"
    )
}

/// Directory keys that act as execution context on `kind == "edit"` when another target path is
/// present, but stay strict mutation targets on `delete`/`move` (or when alone).
fn is_edit_context_dir_key(norm: &str) -> bool {
    matches!(
        norm,
        "directory" | "dir" | "dirpath" | "folder" | "folderpath"
    )
}

/// Allowlisted single-target path keys for file mutation tools.
fn is_single_path_key(norm: &str) -> bool {
    matches!(
        norm,
        "path"
            | "filepath"
            | "notebookpath"
            | "targetpath"
            | "targetfile"
            | "target"
            | "absolutepath"
            | "source"
            | "sourcepath"
            | "src"
            | "srcpath"
            | "sourcefile"
            | "destination"
            | "destinationpath"
            | "destinationfile"
            | "dest"
            | "destpath"
            | "destfile"
            | "dst"
            | "dstpath"
            | "dstfile"
            | "from"
            | "frompath"
            | "fromfile"
            | "to"
            | "topath"
            | "tofile"
            | "oldpath"
            | "newpath"
            | "movepath"
            | "movefile"
            | "oldfile"
            | "newfile"
            | "oldfilepath"
            | "newfilepath"
            | "output"
            | "outputpath"
            | "outputfile"
            | "file"
            | "filename"
            | "uri"
            | "fileuri"
            | "targeturi"
            | "sourceuri"
            | "desturi"
            | "directory"
            | "dir"
            | "dirpath"
            | "folder"
            | "folderpath"
            | "location"
    )
}

/// True when `"target"` in `obj` is the old-text snippet of an edit tool (e.g. Antigravity CLI's
/// `edit_file({ Path, Target, Replacement })`) rather than a destination path.
fn target_key_is_edit_snippet(obj: &Map<String, Value>, is_edit_kind: bool) -> bool {
    if !is_edit_kind {
        return false;
    }
    let mut has_explicit_path = false;
    let mut has_replacement_body = false;
    let mut has_source_key = false;
    for key in obj.keys() {
        let norm = canonical_key(key);
        if matches!(
            norm.as_str(),
            "path"
                | "filepath"
                | "notebookpath"
                | "targetfile"
                | "targetpath"
                | "absolutepath"
                | "file"
                | "filename"
                | "uri"
                | "fileuri"
        ) {
            has_explicit_path = true;
        }
        if matches!(
            norm.as_str(),
            "replacement"
                | "replacementcontent"
                | "newstring"
                | "newtext"
                | "newcontent"
                | "newstr"
                | "replace"
                | "after"
                | "newsnippet"
        ) {
            has_replacement_body = true;
        }
        if matches!(
            norm.as_str(),
            "source"
                | "sourcepath"
                | "src"
                | "srcpath"
                | "sourcefile"
                | "from"
                | "frompath"
                | "oldpath"
                | "oldfile"
        ) {
            has_source_key = true;
        }
    }
    has_explicit_path && has_replacement_body && !has_source_key
}

/// True when `obj` (or already-collected locations) provides an explicit file target path besides
/// `directory`/`dir`/`folder`.
fn has_explicit_file_target(obj: &Map<String, Value>, has_location_paths: bool) -> bool {
    if has_location_paths {
        return true;
    }
    obj.keys().any(|key| {
        let norm = canonical_key(key);
        is_single_path_key(&norm) && !is_edit_context_dir_key(&norm) && norm != "target"
    })
}

/// Allowlisted path-list, edit-chunk, or path-keyed-map keys.
fn is_path_list_or_map_key(norm: &str) -> bool {
    matches!(
        norm,
        "paths"
            | "files"
            | "filepaths"
            | "targets"
            | "edits"
            | "changes"
            | "operations"
            | "ops"
            | "moves"
            | "renames"
            | "deletes"
            | "deletions"
            | "patches"
            | "diffs"
            | "entries"
            | "items"
            | "uris"
            | "replacementchunks"
            | "chunks"
            | "hunks"
    )
}

fn is_patch_key(norm: &str) -> bool {
    matches!(
        norm,
        "patch" | "patchtext" | "diff" | "difftext" | "unifieddiff" | "input" | "rawpatch"
    )
}

/// Allowlisted non-path keys (file bodies, replacement text, edit metadata, tool flags).
fn is_known_non_path_key(norm: &str) -> bool {
    is_file_body_key(norm)
        || matches!(
            norm,
            "encoding"
                | "overwrite"
                | "append"
                | "create"
                | "createfile"
                | "isnewfile"
                | "createmissing"
                | "createdirs"
                | "recursive"
                | "force"
                | "replaceall"
                | "allowmultiple"
                | "emptyfile"
                | "startline"
                | "endline"
                | "line"
                | "targetline"
                | "targetposition"
                | "column"
                | "offset"
                | "limit"
                | "instruction"
                | "description"
                | "summary"
                | "reason"
                | "explanation"
                | "complexity"
                | "isartifact"
                | "artifactmetadata"
                | "yieldms"
                | "timeout"
                | "mode"
                | "permissions"
                | "showdiff"
                | "type"
                | "kind"
                | "id"
                | "name"
                | "title"
                | "language"
                | "format"
                | "mimetype"
                | "waitforprevious"
                | "resource"
                | "cellid"
                | "cellnumber"
                | "celltype"
                | "editmode"
                | "expectedreplacements"
                | "occurrence"
                | "tool"
        )
}

/// Clean a single unquoted diff path token (stripping trailing `\t` timestamp and `a/` / `b/`).
/// Fails closed (`Err(())`) on quoted paths (`"`), backslash escapes (`\`), or ASCII spaces
/// (which could hide space-delimited timestamps such as `+++ b/evil_link 2026-11-22 15:00:00`).
fn parse_diff_path_token(raw: &str) -> Result<Option<String>, ()> {
    let without_tab = raw.split('\t').next().unwrap_or(raw).trim();
    if without_tab.is_empty() {
        return Err(());
    }
    if without_tab.contains('"')
        || without_tab.contains('\\')
        || without_tab.chars().any(char::is_whitespace)
    {
        return Err(());
    }
    if without_tab == "/dev/null" {
        return Ok(None);
    }
    let stripped = without_tab
        .strip_prefix("a/")
        .or_else(|| without_tab.strip_prefix("b/"))
        .unwrap_or(without_tab)
        .trim();
    if stripped.is_empty() {
        return Err(());
    }
    if stripped == "/dev/null" {
        return Ok(None);
    }
    Ok(Some(stripped.to_string()))
}

/// Parse unified diff hunk header `@@ -a[,b] +c[,d] @@` into `(old_lines, new_lines)`.
fn parse_unified_hunk_counts(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old_part, new_part) = ranges.split_once(" +")?;
    let parse_count = |part: &str| -> Option<usize> {
        match part.split_once(',') {
            Some((_, count)) => count.trim().parse::<usize>().ok(),
            None => Some(1),
        }
    };
    Some((parse_count(old_part)?, parse_count(new_part)?))
}

/// Strip `prefix` followed by at least one ASCII space or tab (`--- `, `---\t`, `+++ `, `+++\t`).
fn strip_diff_marker_ws<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(marker)?;
    let first = rest.as_bytes().first().copied()?;
    if first == b' ' || first == b'\t' {
        Some(rest.trim_start_matches([' ', '\t']))
    } else {
        None
    }
}

/// Hunk-aware extractor for `apply_patch` headers and unified diff headers.
/// - Ignores hunk body lines so code/comments inside diffs (like SQL `-- ` or strings mentioning
///   `*** Update File:`) are never mistaken for file headers.
/// - Accepts both spaces and tabs after `---`/`+++`.
/// - Fails closed (`false`) on quoted/escaped diff headers, malformed `diff --git` lines, or any
///   non-empty patch yielding zero paths.
fn collect_patch_paths(patch: &str, paths: &mut Vec<String>) -> bool {
    if patch.trim().is_empty() {
        return false;
    }
    let mut found = 0usize;
    let mut in_apply_patch = false;
    let mut in_apply_hunk = false;
    let mut hunk_old_rem: usize = 0;
    let mut hunk_new_rem: usize = 0;
    let mut prev_hunk_line_was_triple_minus = false;

    for raw_line in patch.lines() {
        // Inside a unified diff hunk: consume exact expected old/new lines without scanning body.
        // Fail closed if an inflated hunk hides a `--- ` + `+++ ` file header pair or terminates
        // early at a non-hunk header or EOF with remaining lines.
        if hunk_old_rem > 0 || hunk_new_rem > 0 {
            if prev_hunk_line_was_triple_minus && strip_diff_marker_ws(raw_line, "+++").is_some() {
                return false;
            }
            if raw_line.starts_with('-') {
                if hunk_old_rem == 0 {
                    return false;
                }
                prev_hunk_line_was_triple_minus = strip_diff_marker_ws(raw_line, "---").is_some();
                hunk_old_rem -= 1;
                continue;
            } else if raw_line.starts_with('+') {
                if hunk_new_rem == 0 {
                    return false;
                }
                prev_hunk_line_was_triple_minus = false;
                hunk_new_rem -= 1;
                continue;
            } else if raw_line.starts_with(' ') || raw_line.is_empty() {
                if hunk_old_rem == 0 || hunk_new_rem == 0 {
                    return false;
                }
                prev_hunk_line_was_triple_minus = false;
                hunk_old_rem -= 1;
                hunk_new_rem -= 1;
                continue;
            } else if raw_line.starts_with("\\ No newline") {
                prev_hunk_line_was_triple_minus = false;
                continue;
            }
            // Non-hunk line while counts are still non-zero: inflated/malformed hunk -> fail closed.
            return false;
        }
        prev_hunk_line_was_triple_minus = false;

        let trimmed = raw_line.trim_start();
        if (!in_apply_patch && trimmed == "*** Begin Patch") || raw_line == "*** Begin Patch" {
            in_apply_patch = true;
            in_apply_hunk = false;
            continue;
        }
        // Only match `*** End Patch` at column 0 when inside an `apply_patch` hunk so an indented
        // context line `" *** End Patch"` never exits hunk tracking prematurely.
        if (in_apply_hunk && raw_line == "*** End Patch")
            || (!in_apply_hunk && trimmed == "*** End Patch")
        {
            in_apply_patch = false;
            in_apply_hunk = false;
            continue;
        }

        // `apply_patch` file header lines start at column 0 (or after Begin Patch, never inside a
        // `+`/`-`/` ` hunk body line).
        if !in_apply_hunk || raw_line.starts_with("*** ") {
            let mut matched_apply = false;
            let candidate = if in_apply_patch { raw_line } else { trimmed };
            if let Some(rest) = candidate.strip_prefix("*** Move File:") {
                let Some((src, dst)) = rest.split_once("->") else {
                    return false;
                };
                let src = src.trim();
                let dst = dst.trim();
                if src.is_empty() || dst.is_empty() || src.contains('"') || dst.contains('"') {
                    return false;
                }
                push_unique(paths, src);
                push_unique(paths, dst);
                found += 2;
                in_apply_patch = true;
                in_apply_hunk = false;
                continue;
            }
            for prefix in [
                "*** Update File:",
                "*** Add File:",
                "*** Delete File:",
                "*** Move to:",
            ] {
                if let Some(rest) = candidate.strip_prefix(prefix) {
                    let target = rest.trim();
                    if target.is_empty() || target.contains('"') {
                        return false;
                    }
                    push_unique(paths, target);
                    found += 1;
                    in_apply_patch = true;
                    in_apply_hunk = false;
                    matched_apply = true;
                    break;
                }
            }
            if matched_apply {
                continue;
            }
        }

        if in_apply_patch {
            if raw_line.starts_with("@@") {
                in_apply_hunk = true;
            }
            continue;
        }

        // Unified diff hunk header.
        if let Some((old_c, new_c)) = parse_unified_hunk_counts(raw_line) {
            hunk_old_rem = old_c;
            hunk_new_rem = new_c;
            continue;
        }

        // Unified diff `diff --git a/foo b/bar` (strictly 2 unquoted tokens; fail closed otherwise).
        if let Some(rest) = raw_line.strip_prefix("diff --git ") {
            if rest.contains('"') || rest.contains('\\') {
                return false;
            }
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() != 2 {
                return false;
            }
            for token in tokens {
                match parse_diff_path_token(token) {
                    Ok(Some(p)) => {
                        push_unique(paths, &p);
                        found += 1;
                    }
                    Ok(None) => {}
                    Err(()) => return false,
                }
            }
            continue;
        }

        // Unified diff `---` / `+++` headers (space OR tab after marker).
        if let Some(rest) =
            strip_diff_marker_ws(raw_line, "---").or_else(|| strip_diff_marker_ws(raw_line, "+++"))
        {
            match parse_diff_path_token(rest) {
                Ok(Some(p)) => {
                    push_unique(paths, &p);
                    found += 1;
                }
                Ok(None) => {}
                Err(()) => return false,
            }
            continue;
        }

        // Git rename/copy headers.
        for prefix in ["rename from ", "rename to ", "copy from ", "copy to "] {
            if let Some(rest) = raw_line.strip_prefix(prefix) {
                match parse_diff_path_token(rest) {
                    Ok(Some(p)) => {
                        push_unique(paths, &p);
                        found += 1;
                    }
                    Ok(None) => {}
                    Err(()) => return false,
                }
                break;
            }
        }
    }

    if hunk_old_rem > 0 || hunk_new_rem > 0 {
        return false;
    }

    found > 0
}

/// True when `diff` contains any patch or unified-diff file-header marker (which must be parsed
/// by `collect_patch_paths` rather than treated as a single-file hunk body).
fn diff_string_has_file_header_markers(diff: &str) -> bool {
    for raw_line in diff.lines() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("diff --git ")
            || strip_diff_marker_ws(trimmed, "---").is_some()
            || strip_diff_marker_ws(trimmed, "+++").is_some()
            || trimmed.starts_with("*** Begin Patch")
            || trimmed.starts_with("*** Update File:")
            || trimmed.starts_with("*** Add File:")
            || trimmed.starts_with("*** Delete File:")
            || trimmed.starts_with("*** Move to:")
            || trimmed.starts_with("rename from ")
            || trimmed.starts_with("rename to ")
            || trimmed.starts_with("copy from ")
            || trimmed.starts_with("copy to ")
        {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct ExtractedTargets {
    context_dirs: Vec<String>,
    location_paths: Vec<String>,
    raw_input_paths: Vec<String>,
}

fn collect_allowlisted_value(
    value: &Value,
    is_edit_kind: bool,
    is_patch_tool: bool,
    in_raw_input: bool,
    out: &mut ExtractedTargets,
    depth: usize,
) -> bool {
    if depth > MAX_RAW_INPUT_DEPTH {
        return false;
    }
    match value {
        Value::Null => true,
        Value::String(text) if depth == 0 && in_raw_input => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return true;
            }
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
                    return false;
                };
                return collect_allowlisted_value(
                    &parsed,
                    is_edit_kind,
                    is_patch_tool,
                    in_raw_input,
                    out,
                    depth + 1,
                );
            }
            collect_patch_paths(trimmed, &mut out.raw_input_paths)
        }
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            return false;
                        }
                        push_unique(&mut out.raw_input_paths, trimmed);
                    }
                    Value::Object(_) | Value::Array(_) => {
                        if !collect_allowlisted_value(
                            item,
                            is_edit_kind,
                            is_patch_tool,
                            in_raw_input,
                            out,
                            depth + 1,
                        ) {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
            true
        }
        Value::Object(obj) => {
            let is_diff_block = obj
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("diff"));
            let before_count = out.raw_input_paths.len();
            let target_is_snippet = target_key_is_edit_snippet(obj, is_edit_kind);
            let dir_is_context =
                is_edit_kind && has_explicit_file_target(obj, !out.location_paths.is_empty());

            for (key, val) in obj {
                let norm = canonical_key(key);
                if is_context_dir_key(&norm) || (dir_is_context && is_edit_context_dir_key(&norm)) {
                    match val {
                        Value::Null => {}
                        Value::String(s) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                return false;
                            }
                            push_unique(&mut out.context_dirs, trimmed);
                        }
                        _ => return false,
                    }
                } else if target_is_snippet && norm == "target" {
                    // Antigravity CLI `edit_file({ Path, Target, Replacement })`: `Target` is the
                    // old code snippet to replace, not a filesystem path.
                    if !matches!(val, Value::Null | Value::String(_)) {
                        return false;
                    }
                } else if is_single_path_key(&norm) {
                    match val {
                        Value::Null => {}
                        Value::String(s) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                return false;
                            }
                            push_unique(&mut out.raw_input_paths, trimmed);
                        }
                        _ => return false,
                    }
                } else if is_path_list_or_map_key(&norm) {
                    match val {
                        Value::Null => {}
                        Value::Array(items) => {
                            for item in items {
                                match item {
                                    Value::String(s) => {
                                        let trimmed = s.trim();
                                        if trimmed.is_empty() {
                                            return false;
                                        }
                                        push_unique(&mut out.raw_input_paths, trimmed);
                                    }
                                    Value::Object(_) | Value::Array(_) => {
                                        if !collect_allowlisted_value(
                                            item,
                                            is_edit_kind,
                                            is_patch_tool,
                                            in_raw_input,
                                            out,
                                            depth + 1,
                                        ) {
                                            return false;
                                        }
                                    }
                                    _ => return false,
                                }
                            }
                        }
                        Value::Object(map) => {
                            for (entry_key, entry_val) in map {
                                let trimmed_key = entry_key.trim();
                                if trimmed_key.is_empty() {
                                    return false;
                                }
                                push_unique(&mut out.raw_input_paths, trimmed_key);
                                match entry_val {
                                    Value::Null => {}
                                    Value::String(s) => match norm.as_str() {
                                        "moves" | "renames" => {
                                            let dest = s.trim();
                                            if dest.is_empty() {
                                                return false;
                                            }
                                            push_unique(&mut out.raw_input_paths, dest);
                                        }
                                        "patches" | "diffs" => {
                                            if !collect_patch_paths(s, &mut out.raw_input_paths) {
                                                return false;
                                            }
                                        }
                                        "changes" | "edits" | "files" => {}
                                        _ => return false,
                                    },
                                    Value::Object(_) | Value::Array(_) => {
                                        if !collect_allowlisted_value(
                                            entry_val,
                                            is_edit_kind,
                                            is_patch_tool,
                                            in_raw_input,
                                            out,
                                            depth + 1,
                                        ) {
                                            return false;
                                        }
                                    }
                                    _ => return false,
                                }
                            }
                        }
                        _ => return false,
                    }
                } else if is_patch_key(&norm) {
                    match val {
                        Value::Null => {}
                        Value::String(s) => {
                            if !collect_patch_paths(s, &mut out.raw_input_paths) {
                                // Per-file change objects (such as Codex `FileUpdateChange`:
                                // `{ path, kind: { type, move_path }, diff }`) carry a unified
                                // hunk body for the single file named in `obj` without `---`/`+++`
                                // file headers. Allow a hunk-only `diff` ONLY when `obj` already
                                // has an explicit file path and `diff` contains no file-header
                                // markers that could hide another target path.
                                let hunk_only_per_file = norm == "diff"
                                    && is_edit_kind
                                    && has_explicit_file_target(obj, false)
                                    && !diff_string_has_file_header_markers(s);
                                if !hunk_only_per_file {
                                    return false;
                                }
                            }
                        }
                        Value::Object(_) | Value::Array(_) => {
                            if !collect_allowlisted_value(
                                val,
                                is_edit_kind,
                                true,
                                in_raw_input,
                                out,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                } else if in_raw_input && norm == "arguments" {
                    // Hermes ACP wraps file mutation inputs as `{ tool: "write_file"|"patch",
                    // arguments: { path, ... } }`: accept only a nested object (or null) and
                    // validate every inner key through the same allowlist.
                    let nested_is_patch = is_patch_tool
                        || obj
                            .get("tool")
                            .and_then(Value::as_str)
                            .is_some_and(|t| t.to_ascii_lowercase().contains("patch"));
                    match val {
                        Value::Null => {}
                        Value::Object(_) => {
                            if !collect_allowlisted_value(
                                val,
                                is_edit_kind,
                                nested_is_patch,
                                in_raw_input,
                                out,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                } else if is_known_non_path_key(&norm) {
                    match val {
                        Value::String(s)
                            if in_raw_input
                                && is_patch_tool
                                && matches!(
                                    norm.as_str(),
                                    "content" | "text" | "body" | "data"
                                ) =>
                        {
                            if !collect_patch_paths(s, &mut out.raw_input_paths) {
                                return false;
                            }
                        }
                        Value::Object(_) | Value::Array(_) => {
                            if !collect_allowlisted_value(
                                val,
                                is_edit_kind,
                                is_patch_tool,
                                in_raw_input,
                                out,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        _ => {}
                    }
                } else {
                    // Allowlist rule: non-string scalar metadata (bool/number/null) on unrecognized
                    // keys cannot carry a path; ANY unrecognized string, object, or array fails
                    // closed and shows the approval card.
                    match val {
                        Value::Null | Value::Bool(_) | Value::Number(_) => {}
                        Value::String(_) | Value::Array(_) | Value::Object(_) => return false,
                    }
                }
            }

            if is_diff_block && out.raw_input_paths.len() == before_count {
                return false;
            }
            true
        }
        _ => false,
    }
}

fn extract_mutation_targets(params: &Value) -> Option<ExtractedTargets> {
    let tool_call = params.get("toolCall")?.as_object()?;
    let kind_lower = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let is_edit_kind = kind_lower == "edit";
    let tool_name_lower = tool_call
        .get("name")
        .or_else(|| tool_call.get("title"))
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_patch_tool = tool_name_lower.contains("patch") || tool_name_lower.contains("diff");

    let mut out = ExtractedTargets::default();

    if let Some(locations) = tool_call.get("locations") {
        if !locations.is_null() {
            let arr = locations.as_array()?;
            for loc in arr {
                let obj = loc.as_object()?;
                let path = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                push_unique(&mut out.location_paths, path);
                if let Some(uri) = obj.get("uri") {
                    if !uri.is_null() {
                        let uri_str = uri.as_str().map(str::trim).filter(|s| !s.is_empty())?;
                        push_unique(&mut out.location_paths, uri_str);
                    }
                }
            }
        }
    }

    if let Some(content) = tool_call.get("content") {
        if !content.is_null() {
            match content {
                Value::Array(_) | Value::Object(_) => {
                    if !collect_allowlisted_value(
                        content,
                        is_edit_kind,
                        is_patch_tool,
                        false,
                        &mut out,
                        1,
                    ) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }

    if let Some(raw_input) = tool_call.get("rawInput") {
        if !raw_input.is_null()
            && !collect_allowlisted_value(raw_input, is_edit_kind, is_patch_tool, true, &mut out, 0)
        {
            return None;
        }
    }

    if out.location_paths.is_empty() && out.raw_input_paths.is_empty() {
        return None;
    }
    Some(out)
}

fn path_strictly_inside_roots(raw: &str, base: &Path, writable_roots: &[PathBuf]) -> bool {
    let Some(resolved) = resolve_path_with_symlinks(Path::new(raw), base) else {
        return false;
    };
    writable_roots
        .iter()
        .any(|root| resolved != *root && resolved.starts_with(root))
}

/// True only when path extraction accounts for every mutation target using allowlisted shapes,
/// any execution-context directory (`cwd`/`workdir`/`root`) stays inside or equal to
/// `writable_roots`, every `toolCall.locations` path resolves strictly inside `writable_roots`
/// against session `cwd` (never masked by `rawInput.cwd`), AND every `rawInput`/`content` path
/// resolves strictly inside `writable_roots` against BOTH session `cwd` and any `rawInput` context
/// directory.
pub fn file_mutation_stays_inside_roots(
    params: &Value,
    writable_roots: &[PathBuf],
    cwd: &Path,
) -> bool {
    if writable_roots.is_empty() {
        return false;
    }
    let Some(targets) = extract_mutation_targets(params) else {
        return false;
    };
    let canonical_cwd = resolve_path_with_symlinks(cwd, cwd).unwrap_or_else(|| cwd.to_path_buf());

    // Validate every execution-context directory (`cwd`, `workdir`, `root`, or edit `directory`):
    // allowed to equal a writable root; multiple differing context dirs fail closed.
    let mut resolved_ctx: Option<PathBuf> = None;
    for raw_ctx in &targets.context_dirs {
        let Some(resolved) = resolve_path_with_symlinks(Path::new(raw_ctx), &canonical_cwd) else {
            return false;
        };
        if !writable_roots
            .iter()
            .any(|root| resolved == *root || resolved.starts_with(root))
        {
            return false;
        }
        if let Some(prev) = &resolved_ctx {
            if prev != &resolved {
                return false;
            }
        } else {
            resolved_ctx = Some(resolved);
        }
    }

    // `toolCall.locations` are always resolved strictly against session `cwd`.
    if !targets
        .location_paths
        .iter()
        .all(|raw| path_strictly_inside_roots(raw, &canonical_cwd, writable_roots))
    {
        return false;
    }

    // `rawInput` / `content` paths must stay strictly inside roots against `canonical_cwd` AND
    // (when present) against `resolved_ctx`, so `rawInput.cwd` can never mask `../` escapes.
    targets.raw_input_paths.iter().all(|raw| {
        if !path_strictly_inside_roots(raw, &canonical_cwd, writable_roots) {
            return false;
        }
        if let Some(ctx_base) = &resolved_ctx {
            if !path_strictly_inside_roots(raw, ctx_base, writable_roots) {
                return false;
            }
        }
        true
    })
}
