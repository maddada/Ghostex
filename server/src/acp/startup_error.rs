//! Startup-failure tracking for Native (`acp-host`) sessions.
//!
//! When `ghostex acp-host` fails before opening `/api/agentChatChannel` (for example, Cursor or
//! Grok not signed in, missing binary, or initialize/session-open failure), the host posts its
//! error via `/api/agentChatChannel` (`action: "startupError"`) before exiting. Option detection
//! surfaces it as the chat's existing notice instead of leaving the chat stuck at `"starting"`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::session_chat_notice::{
    stopped_detail, stopped_title, waiting_words, SessionChatTerminalNotice,
    SessionChatTerminalNoticeAction, SessionChatTerminalNoticeActionKind,
    SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
    SESSION_CHAT_NOTICE_AGENT_EXITED, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
};

#[derive(Clone, Debug)]
pub(crate) struct AcpStartupError {
    pub family: String,
    pub message: String,
    pub is_auth: bool,
    /// Where the card's Update Codex stands, for a Codex too old to start this chat
    /// (codex_update_to_start.rs). `None` until the button is pressed.
    pub codex_update: Option<CodexUpdate>,
}

/// What became of Update Codex on the "Codex needs an update" card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CodexUpdate {
    /// The update is running.
    Running,
    /// Ghostex cannot update this copy: why, for Details (empty when there is nothing to add).
    CannotUpdate(String),
    /// The update ran and failed: the updater's own words, for Details.
    Failed(String),
}

static STARTUP_ERRORS: LazyLock<Mutex<HashMap<(String, String), AcpStartupError>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn record(
    project_id: &str,
    session_id: &str,
    family: &str,
    message: &str,
    is_auth: bool,
) {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return;
    }
    // A failed start ends any wait for an update (agent_updating.rs).
    super::agent_updating::clear(project_id, session_id);
    if let Ok(mut map) = STARTUP_ERRORS.lock() {
        if map.len() >= 512 {
            map.clear();
        }
        map.insert(
            (project_id.to_string(), session_id.to_string()),
            AcpStartupError {
                family: family.trim().to_string(),
                message: trimmed.to_string(),
                is_auth,
                codex_update: None,
            },
        );
    }
}

pub(crate) fn get(project_id: &str, session_id: &str) -> Option<AcpStartupError> {
    STARTUP_ERRORS.lock().ok().and_then(|map| {
        map.get(&(project_id.to_string(), session_id.to_string()))
            .cloned()
    })
}

/// Whether `err` is the failed start of a Codex too old for Ghostex's sandbox check.
pub(crate) fn codex_too_old(err: &AcpStartupError) -> bool {
    err.family == "codex" && err.message.ends_with(CODEX_TOO_OLD_TAIL)
}

/// Records where the card's Update Codex stands. Nothing happens when the failed start is gone.
pub(crate) fn set_codex_update(project_id: &str, session_id: &str, update: CodexUpdate) {
    if let Ok(mut map) = STARTUP_ERRORS.lock() {
        if let Some(err) = map.get_mut(&(project_id.to_string(), session_id.to_string())) {
            err.codex_update = Some(update);
        }
    }
}

/// Forgets the failed start and the launch being watched (`note_host_launch`): the host came up,
/// the session slept or closed, or a new start is on its way.
pub(crate) fn clear(project_id: &str, session_id: &str) {
    clear_failed_start(project_id, session_id);
    super::agent_updating::clear(project_id, session_id);
}

/// Forgets the failed start and the launch being watched, but not a wait for an update: the host
/// that reported one is up and waiting (agent_updating.rs).
pub(crate) fn clear_failed_start(project_id: &str, session_id: &str) {
    let key = (project_id.to_string(), session_id.to_string());
    if let Ok(mut map) = STARTUP_ERRORS.lock() {
        map.remove(&key);
    }
    if let Ok(mut map) = HOST_LAUNCHES.lock() {
        map.remove(&key);
    }
}

/// How long a Native session's terminal may go without any `acp-host` in it before the chat says
/// the agent never started. Long enough for a slow shell profile; the card goes away by itself if
/// the host still comes up (`clear` when its channel opens).
const NEVER_STARTED_AFTER: Duration = Duration::from_secs(60);

/// What the card for a host that never ran ends with (`startup_error_notice` keys its title on it).
const NEVER_STARTED_TAIL: &str =
    "Something in your shell's startup files may have stopped it. Check them, then try again.";

/// Native starts waiting for their host: when the terminal was told to run it, and the agent family.
static HOST_LAUNCHES: LazyLock<Mutex<HashMap<(String, String), (Instant, String)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// How many launches `HOST_LAUNCHES` keeps.
const HOST_LAUNCHES_MAX: usize = 512;

/// Launches older than this are dropped first when `HOST_LAUNCHES` is full.
const HOST_LAUNCH_STALE: Duration = Duration::from_secs(30 * 60);

/// Notes that a Native session's terminal was just started with its `acp-host` command.
///
/// CDXC:AgentProviders 2026-12-04 WHY:
/// GitHub #1145: a shell that restarts itself while its startup files load (Atuin's pty-proxy did, zmx/zsh_startup.rs) drops the step that runs `acp-host`, so the host neither opens its channel nor posts a startup error, and the chat said "starting" for good with messages queued behind it. The screen reading of a failed start (session_chat_start_failure.rs) needs a prompt it recognizes (fish's `>` is not one), and self-heal only acts on a host it saw once. So the start is timed here: no host process and no channel `NEVER_STARTED_AFTER` after the launch is recorded as a failed start, and the chat shows its card with Try again. It is checked after the screen reading (session_chat_options/detection.rs), so a start that card already explains keeps that card.
pub(crate) fn note_host_launch(project_id: &str, session_id: &str, family: &str) {
    if let Ok(mut map) = HOST_LAUNCHES.lock() {
        if map.len() >= HOST_LAUNCHES_MAX {
            // Starts still within their wait are kept: the oldest launches go first.
            map.retain(|_, (at, _)| at.elapsed() < HOST_LAUNCH_STALE);
            while map.len() >= HOST_LAUNCHES_MAX {
                let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, (at, _))| *at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                map.remove(&oldest);
            }
        }
        map.insert(
            (project_id.to_string(), session_id.to_string()),
            (Instant::now(), family.trim().to_string()),
        );
    }
}

/// How long ago a Native session's host was last told to run, while its start is still watched.
pub(crate) fn launched_ago(project_id: &str, session_id: &str) -> Option<Duration> {
    launch(project_id, session_id).map(|(ago, _)| ago)
}

/// [`launched_ago`] with the agent family being started.
pub(crate) fn launch(project_id: &str, session_id: &str) -> Option<(Duration, String)> {
    let launches = HOST_LAUNCHES.lock().ok()?;
    let (at, family) = launches.get(&(project_id.to_string(), session_id.to_string()))?;
    Some((at.elapsed(), family.clone()))
}

/// Counts the start being watched from now: Retry is about to start the agent again
/// (session_chat_slow_start.rs).
pub(crate) fn restart_launch_clock(project_id: &str, session_id: &str) {
    if let Ok(mut map) = HOST_LAUNCHES.lock() {
        if let Some((at, _)) = map.get_mut(&(project_id.to_string(), session_id.to_string())) {
            *at = Instant::now();
        }
    }
}

/// Whether a Native session that has no channel has no host coming either: its start failed, or its
/// host is gone and was not launched within `NEVER_STARTED_AFTER` (a slow shell profile may still
/// run it until then).
pub(crate) fn host_is_gone(
    host_running: bool,
    start_failed: bool,
    launched_ago: Option<Duration>,
) -> bool {
    !host_running && (start_failed || launched_ago.is_none_or(|ago| ago >= NEVER_STARTED_AFTER))
}

/// The failed start of a Native session whose host never ran, recorded once its launch is
/// `NEVER_STARTED_AFTER` old. The caller has checked that no `acp-host` runs in its terminal.
pub(crate) fn never_started(project_id: &str, session_id: &str) -> Option<AcpStartupError> {
    let key = (project_id.to_string(), session_id.to_string());
    let family = {
        let mut launches = HOST_LAUNCHES.lock().ok()?;
        let (at, _) = launches.get(&key)?;
        if at.elapsed() < NEVER_STARTED_AFTER {
            return None;
        }
        launches.remove(&key)?.1
    };
    let label = agent_label(&family);
    record(
        project_id,
        session_id,
        &family,
        &format!("{label} never started. {NEVER_STARTED_TAIL}"),
        false,
    );
    get(project_id, session_id)
}

/// The first non-empty line of a startup error as the `piChatChannel.startupError` log line
/// carries it: the home folder shown as `~`, words that look like a credential hidden, and cut to
/// a sentence or two (`displayable_reason`).
///
/// CDXC:AgentProviders 2026-11-27 WHY:
/// GitHub #782: a Codex Native chat on Linux stayed at "Waiting to send" and the log said only
/// `piChatChannel.startupError family=codex isAuth=false`, so nobody could tell from a report why
/// Codex would not start. The log now carries what the agent said first, without its secrets or
/// the user's home folder.
pub(crate) fn first_line_for_log(message: &str) -> String {
    let line = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let home = crate::resume_lookup::home_dir();
    let home = home.to_string_lossy();
    let line = if home.len() > 1 {
        line.replace(home.as_ref(), "~")
    } else {
        line.to_string()
    };
    crate::session_chat_send_failure::displayable_reason(&line)
}

/// The failed message's reason for a Native agent that could not start: its name and the first
/// line of its error.
pub(crate) fn failed_start_reason(err: &AcpStartupError) -> String {
    let label = agent_label(&err.family);
    if crate::accounts::apart::private_launch_refused(&err.message) {
        return format!(
            "{label} couldn't start because {}.",
            crate::accounts::apart::MAIN_LOGIN
        );
    }
    if super::agent_updating::timed_out(&err.message) {
        return super::agent_updating::timed_out_detail(label);
    }
    if never_answered(&err.message) {
        return format!(
            "{} didn't answer, so the message was not sent.",
            agent_short_name(&err.family)
        );
    }
    let first = first_line_for_log(&err.message);
    let first = first.trim_end_matches('.');
    if first.is_empty() {
        format!("{label} couldn't start, so the message was not sent.")
    } else {
        format!("{label} couldn't start, so the message was not sent: {first}.")
    }
}

/// How many of an agent's first stderr lines a failed start quotes.
pub(crate) const STARTUP_STDERR_LINES: usize = 20;

/// Keeps one of the first lines an agent printed on stderr, for a start that fails.
///
/// CDXC:Security 2026-11-28 WHY (Fable's review of the #789 fix):
/// These lines leave the agent's own spool: the failed-start card shows them, and `ghostex coordinator start-thread --computer` prints them on the computer that asked. So each is kept the way a failed send's reason is shown (session_chat_send_failure.rs `displayable_reason`): terminal codes gone, a word shaped like a key or following a secret's name hidden, cut to a sentence or two. The spool keeps the raw text.
pub(crate) fn record_stderr_head_line(head: &Mutex<Vec<String>>, line: &str) {
    let mut head = head.lock().unwrap_or_else(|p| p.into_inner());
    if head.len() < STARTUP_STDERR_LINES {
        head.push(crate::session_chat_send_failure::displayable_reason(line));
    }
}

pub(crate) fn stderr_head_text(stderr_head: &Mutex<Vec<String>>) -> String {
    stderr_head
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .join("\n")
        .trim()
        .to_string()
}

/// What follows the agent's name in the message of a failed start: it exited, or its `initialize`
/// failed while it was still running.
pub(crate) const STOPPED: &str = " stopped before it started ";
pub(crate) const INITIALIZE_FAILED: &str = " initialize failed: ";

/// How the agent of a failed start ended, `None` while it still runs.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// An agent's output closes a moment before its process is gone, most of all on Windows, where `claude.cmd` runs under `cmd`. One look right then said "still running", and the card read "Claude couldn't start" for a Claude that had closed with an error. An agent that timed out is still there, so it gets no wait.
pub(crate) fn exit_of_failed_start(
    child: &mut std::process::Child,
    init_error: &str,
) -> Option<std::process::ExitStatus> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let exited = child.try_wait().ok().flatten();
        if exited.is_some() || init_error.ends_with("timed out.") || Instant::now() >= until {
            return exited;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Why a Native agent did not start, for the failed-start card and log: what the agent printed
/// on stderr first (so the first line is its own words), then whether it exited or why
/// `initialize` failed.
///
/// CDXC:AgentProviders 2026-11-28 WHY:
/// GitHub #789: a thread whose worktree folder was gone failed with "Claude Code couldn't start"
/// while the real error (`bwrap: Can't find source path`) sat only in the host's spool. GitHub
/// #782 had done this for Codex (driver_codex/); every Native driver now reports it.
pub(crate) fn startup_failure_message(
    agent_name: &str,
    init_error: &str,
    exited: Option<std::process::ExitStatus>,
    stderr_head: &Mutex<Vec<String>>,
) -> String {
    let lead = match exited {
        Some(status) => format!("{agent_name}{STOPPED}({status})"),
        None => format!("{agent_name}{INITIALIZE_FAILED}{init_error}"),
    };
    let said = stderr_head_text(stderr_head);
    if said.is_empty() {
        lead
    } else {
        format!("{said}\n{lead}")
    }
}

/// Whether a failed start's message ([`startup_failure_message`]) is about an agent that kept
/// running and never answered `initialize`, not one that stopped.
pub(crate) fn never_answered(message: &str) -> bool {
    message
        .lines()
        .last()
        .is_some_and(|lead| lead.contains(INITIALIZE_FAILED) && lead.ends_with("timed out."))
}

/// Whether a failed start's message is about an agent that exited.
fn stopped(message: &str) -> bool {
    message
        .lines()
        .last()
        .is_some_and(|lead| lead.contains(STOPPED))
}

/// Whether the user's message stays held for the agent of this failed start, so the start's own
/// card speaks for it and Try again (or another agent) sends it.
///
/// CDXC:SessionChat 2026-12-28 DECISION:
/// User, on the pages "New chats that never open" and "When a chat can't start": "Your message stays in the chat, and goes out once when Claude starts." An agent that never answered or stopped right away therefore does not turn its message into "Not sent" (what GitHub #782 did for every failed start). A missing login, an update and the like keep their own cards and that way.
pub(crate) fn keeps_message(err: &AcpStartupError) -> bool {
    startup_error_notice(err, true).offers_other_agent
}

pub(crate) fn looks_like_auth_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("authentication required")
        || lower.contains("not authenticated")
        || lower.contains("authentication_failed")
        || lower.contains("unauthorized")
        || lower.contains("http 401")
        || lower.contains("sign in")
        || lower.contains("not logged in")
        || lower.contains("login expired")
        // Claude Code's "Failed to authenticate: OAuth session expired and could not be refreshed".
        || lower.contains("failed to authenticate")
        || lower.contains("oauth session expired")
        || lower.contains("access token could not be refreshed")
        || lower.contains("token could not be refreshed")
        || lower.contains("refresh_token_reused")
        || lower.contains("run 'agent login'")
        || lower.contains("run 'cursor-agent login'")
        || lower.contains("invalid api key")
        || lower.contains("missing api key")
        || lower.contains("no api key")
        || lower.contains("has no stored credentials")
        // Claude Swap's words for a saved login that is signed out, rejected on refresh (1.8.0+),
        // foreign-lineage (1.9.0+ #405), or missing a saved API key (1.9.0+ #713).
        || lower.contains("failed validation. log in with that account")
        || lower.contains("refused the stored login")
        || lower.contains("the stored login is another account's")
        || lower.contains("has no stored api key")
        // Pi and OMP with no provider signed in ("No API key found for the selected model. Use
        // /login to log into a provider", "No model selected. Use /login, set an API key…").
        || lower.contains("use /login")
}

/// The first agy release that offers every model to every ACP client (`agy acp`).
const ANTIGRAVITY_OPEN_MODELS: [u64; 3] = [1, 5, 1];
/// What the refusal of an older agy in a Native chat ends with ([`antigravity_update_needed`]);
/// `startup_error_notice` shows it as the card's text, with Try again.
const ANTIGRAVITY_TOO_OLD_TAIL: &str = "(Settings > Updates), then try again.";

/// Why a Native Antigravity chat won't run on the agy that answered `initialize`, or `None`.
///
/// CDXC:AgentProviders 2026-11-26 DECISION:
/// User, on the Antigravity compliance page (Q5149, "Refuse Native"): agy 1.5.0 and older offer
/// Claude and GPT over ACP only to allowlisted editors, and Ghostex never poses as one, so a
/// Native chat refuses those versions before `session/new` and asks for 1.5.1 or newer; Terminal
/// chats run agy's own screen and still work.
/// CDXC:AgentProviders 2026-11-27 DECISION:
/// User (Q5211, "Refuse"), reversing Q5149's let-through: an unknown or unreadable agy version
/// gets the "update Antigravity to 1.5.1 or newer" message and does not start, in Native chats
/// and at sign-in. No `agentInfo`, a version that isn't a string, and one with no
/// `major.minor` in it are all refused.
/// CDXC:AgentProviders 2026-11-27: the card says to update Antigravity to 1.5.1 or newer and try
/// again, in the same words as setup's sign-in check (`antigravity_update_needed`).
pub(crate) fn antigravity_too_old(initialize: &serde_json::Value) -> Option<String> {
    let version = initialize
        .pointer("/agentInfo/version")
        .and_then(serde_json::Value::as_str);
    antigravity_update_needed(version)
}

/// The update instruction for an agy older than 1.5.1 or whose version can't be read, or `None`
/// for 1.5.1 and newer. `text` is anything that names the version: ACP's `agentInfo.version`
/// (`1.5.0`, `v1.5.0`, `agy_acp_server_1.5.0`) or what `agy --version` prints (`agy 1.5.0`,
/// `Antigravity 1.5.0`); `None` when there was nothing to read.
pub(crate) fn antigravity_update_needed(text: Option<&str>) -> Option<String> {
    let Some(version) = text.and_then(AgyVersion::read) else {
        return Some(
            "Ghostex couldn't read which Antigravity CLI version this computer has, and it needs 1.5.1 or newer. Update Antigravity to 1.5.1 or newer (Settings > Updates), then try again.".to_string(),
        );
    };
    version.too_old().then(|| {
        format!(
            "This computer has Antigravity CLI {}, and Ghostex needs 1.5.1 or newer. Update Antigravity to 1.5.1 or newer (Settings > Updates), then try again.",
            version.shown
        )
    })
}

/// The update instruction when the agy `text` names is older than `oldest` or can't be read, for
/// a feature that needs a newer agy than Native chats do (the Antigravity usage read needs 1.5.8).
pub(crate) fn antigravity_older_than(text: Option<&str>, oldest: [u64; 3]) -> Option<String> {
    let wanted = format!("{}.{}.{}", oldest[0], oldest[1], oldest[2]);
    let Some(version) = text.and_then(AgyVersion::read) else {
        return Some(format!(
            "Ghostex couldn't read which Antigravity CLI version this computer has, and it needs {wanted} or newer. Update Antigravity to {wanted} or newer (Settings > Updates), then try again."
        ));
    };
    (version.numbers < oldest || (version.numbers == oldest && version.prerelease)).then(|| {
        format!(
            "This computer has Antigravity CLI {}, and Ghostex needs {wanted} or newer. Update Antigravity to {wanted} or newer (Settings > Updates), then try again.",
            version.shown
        )
    })
}

/// An agy version as read from a text.
#[derive(Debug, PartialEq, Eq)]
struct AgyVersion {
    /// `major.minor.patch`, the patch 0 when the text names only `major.minor`.
    numbers: [u64; 3],
    /// A pre-release (`1.5.1-rc1`), which comes before the release of the same numbers.
    prerelease: bool,
    /// The version as the text wrote it, for the card.
    shown: String,
}

impl AgyVersion {
    /// The oldest `digits.digits[.digits]` anywhere in `text`, wherever it stands: `1.5.0`,
    /// `v1.5.0`, `V1.5.0`, `agy 1.5.0`, `agy-1.5.0`, `agy_acp_server_v1.5.0` and `1.5` all read.
    ///
    /// CDXC:AgentProviders 2026-11-27: the Fable review found the gate let `agy 1.5.0`, `V1.5.0`,
    /// `agy-1.5.0` and `1.5` through, because the parser only knew three prefixes and three
    /// parts. Reading the first version anywhere closes that, and the sign-in check uses the same
    /// reader on `agy --version`. The re-review found the first number pair let
    /// `macos-15.1 agy 1.5.0` and `2026.11 agy 1.5.0` through, and only a `-` marked a
    /// pre-release, so `1.5.1rc1`, `1.5.1_beta` and `1.5.1~rc1` read as the release: every
    /// version in the text is read and the oldest one counts, and a letter, `_` or `~` right after
    /// the numbers marks a pre-release too.
    fn read(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let digits_from = |at: usize| -> usize {
            bytes[at..]
                .iter()
                .position(|b| !b.is_ascii_digit())
                .map_or(bytes.len(), |n| at + n)
        };
        let mut oldest: Option<Self> = None;
        let mut at = 0;
        while at < bytes.len() {
            if !bytes[at].is_ascii_digit() || (at > 0 && bytes[at - 1].is_ascii_digit()) {
                at += 1;
                continue;
            }
            let major_end = digits_from(at);
            let minor_end = (bytes.get(major_end) == Some(&b'.')
                && bytes.get(major_end + 1).is_some_and(u8::is_ascii_digit))
            .then(|| digits_from(major_end + 1));
            let Some(minor_end) = minor_end else {
                at = major_end;
                continue;
            };
            let patch_end = (bytes.get(minor_end) == Some(&b'.')
                && bytes.get(minor_end + 1).is_some_and(u8::is_ascii_digit))
            .then(|| digits_from(minor_end + 1));
            let end = patch_end.unwrap_or(minor_end);
            let number = |from: usize, to: usize| text[from..to].parse::<u64>().ok();
            let numbers = [
                number(at, major_end),
                number(major_end + 1, minor_end),
                match patch_end {
                    Some(patch_end) => number(minor_end + 1, patch_end),
                    None => Some(0),
                },
            ];
            // A number too long to hold is no version Ghostex can compare: unreadable.
            let [Some(major), Some(minor), Some(patch)] = numbers else {
                return None;
            };
            // `-rc1`, `_beta` and `~rc1` name a pre-release, as does a letter right after the
            // numbers (`1.5.1rc1`).
            let suffix_from = match bytes.get(end) {
                Some(b'-' | b'_' | b'~')
                    if bytes.get(end + 1).is_some_and(u8::is_ascii_alphanumeric) =>
                {
                    Some(end + 1)
                }
                Some(b) if b.is_ascii_alphabetic() => Some(end),
                _ => None,
            };
            let shown_end = match suffix_from {
                Some(from) => text[from..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                    .map_or(text.len(), |n| from + n),
                None => end,
            };
            let version = Self {
                numbers: [major, minor, patch],
                prerelease: suffix_from.is_some(),
                shown: text[at..shown_end].to_string(),
            };
            if oldest
                .as_ref()
                .is_none_or(|oldest| version.order() < oldest.order())
            {
                oldest = Some(version);
            }
            at = shown_end.max(end);
        }
        oldest
    }

    /// A pre-release comes before the release of the same numbers.
    fn order(&self) -> ([u64; 3], bool) {
        (self.numbers, !self.prerelease)
    }

    fn too_old(&self) -> bool {
        self.numbers < ANTIGRAVITY_OPEN_MODELS
            || (self.numbers == ANTIGRAVITY_OPEN_MODELS && self.prerelease)
    }
}

pub(crate) fn agent_label(family: &str) -> &'static str {
    match family {
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "grok" => "Grok Build",
        "cursor" => "Cursor CLI",
        "pi" => "Pi Agent",
        "omp" => "OMP",
        "hermes" => "Hermes Agent",
        "kiro" => "Kiro CLI",
        "fx" => "fx",
        "muse" => "Muse Code",
        _ => "Agent",
    }
}

/// The agent's name in the sentences of a chat's cards ("Claude is slow to start").
pub(crate) fn agent_short_name(family: &str) -> &'static str {
    match family {
        "claude" => "Claude",
        "cursor" => "Cursor",
        _ => agent_label(family),
    }
}

/// How the failed-start message of a Codex too old for Ghostex's sandbox check ends
/// (`spawn_and_init_codex` in driver_codex/process.rs writes it): the card for it has a title of its own.
pub(crate) const CODEX_TOO_OLD_TAIL: &str = "Update Codex to start it.";

/// The title of a Native chat's card for an agent that isn't signed in, when the chat can't sign it
/// in itself (a saved account, a hub, or an older path).
///
/// CDXC:AgentProviders 2026-11-30 WHY: the card said "{label}'s login expired" for an agent that
/// had never been signed in on the computer (Antigravity's first Native chat), and its button said
/// "Switch to Terminal" where every other card says "Terminal view".
pub(crate) fn signed_out_title(label: &str) -> String {
    format!("{label} is signed out")
}

/// The words under [`signed_out_title`].
pub(crate) fn signed_out_detail(label: &str) -> String {
    format!("Sign in to {label} again, or switch this chat to another account.")
}

/// The card of a Native agent that did not start.
///
/// CDXC:AgentProviders 2026-12-27 WHY: none of these offer Terminal view. On a Native chat it
/// reopened the agent Terminal-based, which most people have hidden and which fails the same way
/// (signed out, a broken install), so Try again is the way on and Details has the agent's words.
/// The card of a failed start. `message_waits`: a message the user sent is held for this agent.
pub(crate) fn startup_error_notice(
    err: &AcpStartupError,
    message_waits: bool,
) -> SessionChatTerminalNotice {
    let label = agent_label(&err.family);
    let retry_action = SessionChatTerminalNoticeAction::try_again();
    if err.message.ends_with(NEVER_STARTED_TAIL) {
        return SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            format!("{label} didn't start"),
        )
        .with_detail(err.message.clone())
        .with_actions(vec![retry_action])
        .with_input_blocking(true);
    }
    if never_answered(&err.message) && !err.is_auth {
        let name = agent_short_name(&err.family);
        let said = err
            .message
            .rsplit_once('\n')
            .map(|(said, _)| said.trim().to_string())
            .filter(|said| !said.is_empty());
        return SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            format!("{name} didn't answer"),
        )
        .with_detail(if message_waits {
            format!("Ghostex stopped waiting for it. Your message is still here and goes out when {name} starts.")
        } else {
            format!("Ghostex stopped waiting for it. Messages you send wait until {name} starts.")
        })
        .with_details(said)
        .with_actions(vec![
            retry_action,
            SessionChatTerminalNoticeAction::switch_to_terminal("Terminal view"),
        ])
        .with_input_blocking(true)
        .with_other_agent();
    }
    if super::agent_updating::timed_out(&err.message) {
        return SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            format!("{label} is still updating"),
        )
        .with_detail(super::agent_updating::timed_out_detail(label))
        .with_details(Some(err.message.clone()))
        .with_actions(vec![retry_action])
        .with_input_blocking(true);
    }
    if err.family == "antigravity" && err.message.ends_with(ANTIGRAVITY_TOO_OLD_TAIL) {
        return SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            "Antigravity needs an update".to_string(),
        )
        .with_detail(err.message.clone())
        .with_actions(vec![retry_action])
        .with_input_blocking(true);
    }
    // A chat in Antigravity's private profile while Antigravity is signed out on this computer:
    // the profile's row in Settings signs it in.
    if err.family == "antigravity"
        && err
            .message
            .starts_with(super::antigravity_profile::SIGN_IN_DETAIL)
    {
        return SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            "Sign in to Antigravity".to_string(),
        )
        .with_detail(super::antigravity_profile::SIGN_IN_DETAIL)
        .with_actions(vec![retry_action])
        .with_input_blocking(true);
    }
    if codex_too_old(err) {
        // The card of a Native chat: its buttons act here, so it has no Terminal view
        // (codex_update_to_start.rs).
        let update_action = SessionChatTerminalNoticeAction {
            id: super::codex_update_to_start::ACTION_UPDATE_CODEX_TO_START.to_string(),
            label: "Update Codex".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        };
        let card = |title: &str, text: String| {
            SessionChatTerminalNotice::new(
                SESSION_CHAT_NOTICE_AGENT_EXITED,
                SessionChatTerminalNoticeSeverity::Error,
                SessionChatTerminalNoticeSource::Watchdog,
                title.to_string(),
            )
            .with_detail(text)
            .with_input_blocking(true)
        };
        let details = |said: &str| Some(said.trim().to_string()).filter(|said| !said.is_empty());
        return match &err.codex_update {
            None => card("Codex needs an update", err.message.clone())
                .with_actions(vec![update_action, retry_action]),
            Some(CodexUpdate::Running) => card(
                "Updating Codex",
                "Ghostex is updating Codex. This chat starts when the update is done.".to_string(),
            ),
            Some(CodexUpdate::CannotUpdate(why)) => card(
                "Codex was not updated",
                "Ghostex can't update this copy of Codex. Update it with the tool that installed it, then try again.".to_string(),
            )
            .with_details(details(why))
            .with_actions(vec![retry_action]),
            Some(CodexUpdate::Failed(said)) => card(
                "Codex was not updated",
                "The update did not finish, so this chat was not started. Update Codex again, or update it yourself and try again.".to_string(),
            )
            .with_details(details(said))
            .with_actions(vec![update_action, retry_action]),
        };
    }
    if err.is_auth {
        // A chat on the computer's own login gets the sign-in card instead
        // (session_chat_agent_sign_in.rs, through `enrich_notice`); this one stays for a chat on a
        // saved account or a hub, whose sign-in lives in Settings > Accounts.
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            signed_out_title(label),
        )
        .with_detail(signed_out_detail(label))
        .with_details(Some(err.message.clone()))
        .with_actions(vec![retry_action])
        .with_input_blocking(true)
    } else {
        let name = agent_short_name(&err.family);
        let (title, detail) = if stopped(&err.message) {
            (stopped_title(name), stopped_detail(true, message_waits))
        } else {
            // It never ran, or it answered with a refusal.
            (
                format!("{name} couldn't start"),
                format!("Details shows why.{}", waiting_words(message_waits)),
            )
        };
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            title,
        )
        .with_detail(detail)
        .with_details(Some(err.message.clone()))
        .with_actions(vec![retry_action])
        .with_input_blocking(true)
        .with_other_agent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_host_is_gone_only_when_none_is_running_or_on_its_way() {
        let gone = super::host_is_gone;
        let just_launched = Some(std::time::Duration::from_secs(5));
        let long_ago = Some(std::time::Duration::from_secs(120));
        assert!(gone(false, true, just_launched));
        assert!(gone(false, false, long_ago));
        assert!(gone(false, false, None));
        assert!(!gone(false, false, just_launched));
        assert!(!gone(true, true, long_ago));
    }

    fn refused(text: &str) -> bool {
        antigravity_update_needed(Some(text)).is_some()
    }

    #[test]
    fn agy_older_than_1_5_1_is_refused_however_the_version_is_written() {
        for text in [
            "1.5.0",
            "v1.5.0",
            "V1.5.0",
            "agy 1.5.0",
            "Antigravity 1.5.0",
            "agy-1.5.0",
            "agy_acp_server_1.5.0",
            "agy_acp_server_v1.5.0",
            "1.5",
            "1.4",
            "1.5.beta",
            "1.5.0-rc1",
            "1.5.1-rc1",
            "0.9.9",
            "agy version 1.4.12 (darwin-arm64)",
            "macos-15.1 agy 1.5.0",
            "2026.11 agy 1.5.0",
            "agy 1.5.0 (macos 15.1)",
            "agy 2.0.0, acp server 1.5.0",
            "1.5.1rc1",
            "1.5.1_beta",
            "1.5.1~rc1",
            "agy 1.5.1beta2",
        ] {
            assert!(refused(text), "{text} should be refused");
        }
    }

    #[test]
    fn agy_1_5_1_and_newer_is_allowed() {
        for text in [
            "1.5.1",
            "v1.5.1",
            "agy 1.5.1",
            "agy_acp_server_1.5.2",
            "1.5.10",
            "1.6",
            "2.0.0",
            "1.5.2-rc1",
            "1.5.1+build.7",
            "agy 1.5.13\n",
            "macos-15.1 agy 1.5.1",
            "2026.11 agy 1.5.2",
            "agy 1.5.1 (go1.22.3, darwin-arm64)",
            "1.5.2rc1",
            "1.5.2_beta",
        ] {
            assert!(!refused(text), "{text} should be allowed");
        }
    }

    #[test]
    fn the_card_names_the_version_as_written() {
        let message = antigravity_update_needed(Some("agy 1.5.0-rc1 (darwin)")).unwrap();
        assert!(message.contains("Antigravity CLI 1.5.0-rc1,"), "{message}");
        let message = antigravity_update_needed(Some("1.4")).unwrap();
        assert!(message.contains("Antigravity CLI 1.4,"), "{message}");
        let message = antigravity_update_needed(Some("macos-15.1 agy 1.5.0")).unwrap();
        assert!(message.contains("Antigravity CLI 1.5.0,"), "{message}");
        let message = antigravity_update_needed(Some("agy 1.5.1~rc1")).unwrap();
        assert!(message.contains("Antigravity CLI 1.5.1~rc1,"), "{message}");
    }

    #[test]
    fn an_unreadable_version_is_refused() {
        for text in ["", "agy", "dev", "1", "v2", "build 7"] {
            assert_eq!(AgyVersion::read(text), None, "{text}");
            assert!(refused(text), "{text} should be refused");
        }
        assert!(antigravity_update_needed(None).is_some());
    }

    #[test]
    fn the_native_gate_refuses_an_initialize_without_a_readable_version() {
        use serde_json::json;
        for initialize in [
            json!({}),
            json!({ "agentInfo": { "name": "agy" } }),
            json!({ "agentInfo": { "version": 151 } }),
            json!({ "agentInfo": { "version": "dev" } }),
            json!({ "agentInfo": { "version": "agy 1.5.0" } }),
        ] {
            let refusal = antigravity_too_old(&initialize);
            assert!(
                refusal
                    .as_deref()
                    .is_some_and(|text| text.ends_with(ANTIGRAVITY_TOO_OLD_TAIL)),
                "{initialize}"
            );
        }
        assert_eq!(
            antigravity_too_old(&json!({ "agentInfo": { "version": "1.5.1" } })),
            None
        );
    }

    #[test]
    fn claude_swap_invalid_login_messages_are_auth_errors() {
        for message in [
            "Error: Account-3 (alice@example.com): the token endpoint refused the stored login (invalid_grant), so no session can start from it.",
            "Error: Account-4 (alice@example.com): the stored login is another account's, so no session can start from it. Log in as alice@example.com and run: cswap add --slot 4",
            "Error: Account-6 has no stored API key. Re-add with: cswap add-token --slot 6",
        ] {
            assert!(looks_like_auth_error(message), "{message}");
        }
    }
}
