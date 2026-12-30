/*
CDXC:SessionChat 2026-09-02:
`/api/rewindSessionChat` drives Claude Code's OWN rewind flow, in the session's
terminal, exactly the way a human drives it: type `/rewind`, walk the prompt
list up to the chosen prompt, press Enter, pick the option whose label is
exactly `Restore conversation`, press Enter again. There is no file to edit and
no API to call: the rewind lives in the CLI's in-memory conversation, and the
transcript only records it later, when the next prompt is appended with the
rewound leaf as its `parentUuid`. So the terminal IS the interface.

Driving a TUI blind is how keystrokes end up in the wrong dialog, so nothing
here is written on faith. Every step is followed by a screen capture that must
prove the expected dialog is up and the expected row is highlighted before the
next byte goes out, and any capture that disagrees aborts the drive with Escape
instead of continuing. The prompt the caller named is matched against the text
the TUI itself is showing on the highlighted row, so a list that is one row off
(a transcript row Claude counts differently, a rewind somebody did by hand in
the terminal) is refused rather than silently rewinding to the wrong turn.

The whole sequence runs as ONE job on the per-session send worker
(`SessionChatSendStep::DriveSessionChatRewind`), for the reason
CDXC:SessionChat states: a queued prompt landing between the
Up presses would type into the rewind dialog. It also means an interrupt that
bumps the session's send generation aborts the drive at its next step.

On success the target's `parentUuid` is recorded as the session's pending
rewind (session_chat_rewind_state.rs) so the chat readers hide the rewound rows
immediately, before the transcript can confirm anything.
*/

#[path = "session_chat_rewind_codex.rs"]
mod codex;

#[path = "session_chat_rewind_latest.rs"]
mod latest;

#[path = "session_chat_rewind_native.rs"]
pub(crate) mod native;

#[path = "session_chat_rewind_step.rs"]
mod step;

pub(crate) use latest::rewind_last_message_for_input_rejected;
pub(crate) use native::{go_back_to, rewind_in_flight};

/// A chat that is going back, until the answer is dropped.
#[cfg(test)]
pub(crate) fn going_back(
    project_id: &str,
    session_id: &str,
) -> Result<impl Sized, DomainStateError> {
    RewindInFlightGuard::claim(project_id, session_id)
}

pub(crate) use step::{stopped_at, went_on_since, StoppedPart};

#[cfg(test)]
#[path = "session_chat_rewind_tests.rs"]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::protocol::rpc_success;
use crate::server::{
    domain_error_response, read_runtime_text, routed_json, AppState, RoutedResponse,
};
use crate::session_chat::{SessionChatRole, SessionChatTranscriptAgent, TranscriptLineage};
use crate::session_chat_decode_claude::{
    claude_transcript_lineage, decode_claude_transcript_line_as_typed, is_noise_message,
    message_text,
};
use crate::session_chat_rewind_state::{
    session_chat_pending_rewind, set_session_chat_pending_rewind, SessionChatPendingRewind,
};
use crate::session_chat_send::{
    capture_session_terminal_text, execute_session_chat_send, resolve_session_chat_send_target,
    write_session_chat_payload, SessionChatSendStep, SESSION_CHAT_INTERRUPT,
};

/// What the driver writes to open the flow. Typed as literal keystrokes, not a
/// bracketed paste: this is a slash command the composer must autocomplete and
/// run, which is exactly what a paste frame would suppress.
const CLAUDE_REWIND_COMMAND: &str = "/rewind";

/// Up arrow, the only key that moves the prompt list. The rewind list is walked
/// in ONE direction on purpose: an overshoot cannot be corrected without
/// re-reading the whole list, so it is a refusal instead.
const CLAUDE_REWIND_LIST_UP: &str = "\u{1b}[1;1A";

/// Down arrow, used only inside the confirmation menu, where the option this
/// driver wants is always at or below the initially highlighted row.
const CLAUDE_REWIND_MENU_DOWN: &str = "\u{1b}[1;1B";

const CLAUDE_REWIND_SUBMIT: &str = "\r";

/// The dialog's own title line, and the two subtitles that tell its two stages
/// apart. Matched on the space-collapsed line so a repaint that pads
/// differently still reads the same.
const CLAUDE_REWIND_TITLE: &str = "Rewind";
const CLAUDE_REWIND_LIST_SUBTITLE: &str = "Restore the code and/or conversation";
/// CDXC:SessionChat 2026-11-18 WHY:
/// Claude Code 2.1.322 titled the confirmation stage "Confirm you want to restore [the conversation ]to the point before you sent this message:"; 2.1.326 shortened it to "Restore [the conversation ]to the point before you sent this message:". Matching only the old opening timed out every Claude rewind at the confirmation step ("did not answer the rewind confirmation step in time"). The stage is told apart by its tail, which both wordings share and the list stage's "…to the point before…" subtitle never carries, behind either opening.
const CLAUDE_REWIND_CONFIRM_SUBTITLE_TAIL: &str = "to the point before you sent this message";
const CLAUDE_REWIND_CONFIRM_SUBTITLE_OPENINGS: [&str; 2] =
    ["Restore ", "Confirm you want to restore "];

/// Whether `line` is the prompt list stage's subtitle.
fn is_list_subtitle(line: &str) -> bool {
    line.starts_with(CLAUDE_REWIND_LIST_SUBTITLE)
}

/// Whether `line` is the confirmation stage's subtitle, in either wording.
fn is_confirm_subtitle(line: &str) -> bool {
    CLAUDE_REWIND_CONFIRM_SUBTITLE_OPENINGS
        .iter()
        .any(|opening| line.starts_with(opening))
        && line.contains(CLAUDE_REWIND_CONFIRM_SUBTITLE_TAIL)
}

/// The option this driver is allowed to choose, matched EXACTLY. Claude offers
/// `Restore code and conversation` right above it whenever the turn touched
/// files, and that option reverts the user's working tree. Nothing here may
/// ever accept a fuzzy match against this label.
const CLAUDE_REWIND_RESTORE_CONVERSATION: &str = "Restore conversation";

/// Highlight marker for both the prompt list and the confirmation menu.
const CLAUDE_REWIND_CURSOR: char = '\u{276f}';
/// Quote marker on the confirmation dialog's echo of the target prompt.
const CLAUDE_REWIND_QUOTE: char = '\u{2502}';
/// Claude's truncation ellipsis on a long prompt row.
const CLAUDE_REWIND_ELLIPSIS: char = '\u{2026}';

/// Poll cadence for verified screen progress during rewind.
const REWIND_POLL_MS: u64 = 40;
/// Ceiling on ONE step: opening the dialog, one highlight move, one menu move,
/// or the teardown after the final Enter.
const REWIND_STEP_TIMEOUT_MS: u64 = 6_000;
/// Settle between typing the command and submitting it, so the two writes reach
/// the TUI in separate stdin chunks (the same chunk-separation rule the clear
/// burst follows in session_chat_send/input_bytes.rs).
const REWIND_COMMAND_SETTLE_MS: u64 = 300;
/// Ceiling on Down presses inside the confirmation menu. The longest measured
/// menu has five options and starts on the first.
const REWIND_MENU_MAX_PRESSES: usize = 8;
/*
How long a move key is given to repaint the highlight before the drive treats
the highlight as having STAYED PUT. This is not a timeout: a list already
sitting on its oldest prompt, and a menu already on its last option, answer a
move key by doing nothing at all, and there is no marker on screen that says so
in every case (a conversation short enough to fit the window never paints
`↑ N more above`). So a move that does not land inside this window is reported
as "did not move", which the callers turn into a match check and then a refusal,
instead of into a six-second stall per press.
*/
const REWIND_MOVE_SETTLE_MS: u64 = 1_200;
/// Escapes written to close whatever is on screen after a failed drive. Two,
/// because the confirmation stage backs out to the prompt list first.
const REWIND_CANCEL_ESCAPES: usize = 2;
static SESSION_CHAT_REWIND_LOGGER: OnceLock<GxserverLogger> = OnceLock::new();

fn log_session_chat_rewind(level: LogLevel, event: &str, details: Value, error: Option<String>) {
    let logger = SESSION_CHAT_REWIND_LOGGER
        .get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
    let _ = logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details: Some(details),
    });
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

fn unsupported_agent() -> DomainStateError {
    DomainStateError {
        code: "unsupportedAgent",
        message: "Rewind is only available for Claude Code and Codex sessions.".to_string(),
    }
}

fn session_not_running(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "sessionNotRunning",
        message: message.into(),
    }
}

fn agent_busy(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "agentBusy",
        message: message.into(),
    }
}

/// A prompt above a compaction Claude Code loaded on its last start (see `active_conversation`).
/// Its own code, not `messageNotFound`, so the chat keeps the dialog up and shows the sentence
/// instead of closing it as if the agent had never taken the message.
fn before_compaction() -> DomainStateError {
    DomainStateError {
        code: "beforeCompaction",
        message: "Claude Code can't go back this far, because this message was compacted before Claude Code last started. Pick a later message, or use Fork from here.".to_string(),
    }
}

fn message_not_found(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "messageNotFound",
        message: message.into(),
    }
}

fn dialog_mismatch(step: &str, detail: &str) -> DomainStateError {
    DomainStateError {
        code: "dialogMismatch",
        // CDXC:Notices 2026-11-06: the toast says what happened and what to do (Q1410); the step and screen detail go to the log.
        message: {
            eprintln!("[gxserver] agent dialog mismatch at the {step} step: {detail}");
            "The agent showed something unexpected, so nothing was changed. Try again, or do it in Terminal view.".to_string()
        },
    }
}

fn rewind_timeout(step: &str) -> DomainStateError {
    DomainStateError {
        code: "timeout",
        message: format!(
            "The agent did not answer the rewind {step} step in time. Nothing was rewound."
        ),
    }
}

// ---------------------------------------------------------------------------
// Screen text helpers
// ---------------------------------------------------------------------------

/// One screen line with its runs of whitespace (including the non-breaking
/// spaces zmx captures inside statuslines) collapsed to single spaces, trimmed.
fn collapse_spaces(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn screen_lines(screen: &str) -> Vec<String> {
    screen.split('\n').map(collapse_spaces).collect()
}

/// The dialog's own region of the screen: everything from the LAST line that is
/// just the `Rewind` title. Taking the last one is what keeps the conversation
/// scrollback out of the parsers, which matters because the scrollback carries
/// `❯ <prompt>` echoes that look exactly like a highlighted list row.
fn rewind_dialog_region(lines: &[String]) -> Option<&[String]> {
    let title = lines.iter().rposition(|line| line == CLAUDE_REWIND_TITLE)?;
    Some(&lines[title..])
}

/// The dialog region, but only when it is the stage whose subtitle `stage` recognises.
fn rewind_stage_region<'a>(lines: &'a [String], stage: fn(&str) -> bool) -> Option<&'a [String]> {
    let region = rewind_dialog_region(lines)?;
    region.iter().any(|line| stage(line)).then_some(region)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClaudePromptSelection {
    row: usize,
    hidden_above: usize,
    text: String,
}

/// CDXC:SessionChat 2026-09-14 WHY:
/// Identical prompts and prompts with the same truncated preview still occupy different positions.
/// Claude keeps the cursor on one screen row while scrolling, so include its hidden-row count as well as the cursor row to prove each Up press landed.
fn highlighted_row(region: &[String]) -> Option<ClaudePromptSelection> {
    let hidden_above = region
        .iter()
        .find_map(|line| {
            line.strip_prefix("↑ ")?
                .strip_suffix(" more above")?
                .parse()
                .ok()
        })
        .unwrap_or(0);
    region.iter().enumerate().find_map(|(row, line)| {
        let rest = line.strip_prefix(CLAUDE_REWIND_CURSOR)?;
        Some(ClaudePromptSelection {
            row,
            hidden_above,
            text: rest.trim().to_string(),
        })
    })
}

/// Whether `row`, as the TUI painted it, is showing `target_first_line`.
///
/// A row Claude had to shorten ends in `…`, and only such a row is matched as a
/// prefix; every other row must be the whole first line. Accepting a prefix
/// unconditionally would make `test 3` match the prompt `test 33` sitting one
/// row away from it, and the price of that mistake is rewinding away turns the
/// user meant to keep. Refusing an unmarked truncation is the safe direction:
/// the caller gets `dialogMismatch` and nothing is rewound.
fn row_matches_prompt(row: &str, target_first_line: &str) -> bool {
    match row.strip_suffix(CLAUDE_REWIND_ELLIPSIS) {
        Some(head) => {
            let head = head.trim_end();
            !head.is_empty() && target_first_line.starts_with(head)
        }
        None => !row.is_empty() && row == target_first_line,
    }
}

/// The first line of a prompt, space-collapsed. The list paints one line per
/// prompt, so this is the only part of a multi-line prompt a row can show.
fn prompt_first_line(text: &str) -> String {
    collapse_spaces(text.split(['\r', '\n']).next().unwrap_or_default())
}

/// The prompt the confirmation dialog is quoting back, as its `│` lines show
/// it, one entry per screen line. The trailing `│ (12m ago)` row is the
/// relative time Claude appends, not part of the prompt.
fn confirm_quoted_lines(region: &[String]) -> Option<Vec<String>> {
    let mut quoted: Vec<String> = region
        .iter()
        .filter_map(|line| {
            let rest = line.strip_prefix(CLAUDE_REWIND_QUOTE)?;
            Some(rest.trim().to_string())
        })
        .collect();
    if quoted
        .last()
        .is_some_and(|last| last.starts_with('(') && last.ends_with(')'))
    {
        quoted.pop();
    }
    (!quoted.is_empty()).then_some(quoted)
}

/// CDXC:SessionChat 2026-09-19 WHY:
/// The confirmation dialog word-wraps a prompt wider than the terminal across several `│` lines with no ellipsis, so its first screen line alone is an unmarked prefix that `row_matches_prompt` rightly refuses, and every long prompt failed to rewind.
/// Rejoin the wrapped lines one at a time and compare without whitespace (a wrap can fall on a space or inside a long word); the quote still has to be the WHOLE first line, or an ellipsis-marked prefix of it.
fn confirm_quote_matches_prompt(
    quoted: &[String],
    target_first_line: &str,
    target_confirm_cap: Option<&str>,
) -> bool {
    let strip = |text: &str| text.split_whitespace().collect::<String>();
    let target = strip(target_first_line);
    let cap = target_confirm_cap.map(strip);
    let mut joined = String::new();
    quoted.iter().any(|line| {
        joined.push_str(&strip(line));
        row_matches_prompt(&joined, &target) || cap.as_deref() == Some(joined.as_str())
    })
}

/// UTF-16 units of a prompt the confirmation dialog quotes before it cuts the text off.
const CLAUDE_REWIND_CONFIRM_QUOTE_UNITS: usize = 500;

/// CDXC:SessionChat 2026-09-21 WHY:
/// The confirmation dialog quotes `prompt.trim().slice(0, 500)` with NO ellipsis (measured in Claude Code 2.1.278), so a prompt whose first line runs past 500 UTF-16 units is quoted as an unmarked prefix and could never be rewound to.
/// Accepting any prefix would reintroduce the `test 3` / `test 33` mistake, so compute the exact cut Claude makes and accept only that; `None` when the cut does not shorten the first line.
fn claude_confirm_quote_cap(text: &str) -> Option<String> {
    let text = text.trim();
    let mut units = 0;
    let end = text.char_indices().find_map(|(index, ch)| {
        units += ch.len_utf16();
        (units > CLAUDE_REWIND_CONFIRM_QUOTE_UNITS).then_some(index)
    })?;
    let capped = prompt_first_line(&text[..end]);
    (capped != prompt_first_line(text)).then_some(capped)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RewindMenuOption {
    number: u32,
    label: String,
    selected: bool,
}

/// The numbered options of the confirmation menu, in screen order. A scrolled
/// menu prefixes its edge rows with `↑`/`↓`, so those markers are accepted in
/// the same position the `❯` cursor uses.
fn parse_menu_options(region: &[String]) -> Vec<RewindMenuOption> {
    let mut options = Vec::new();
    for line in region {
        let mut rest = line.as_str();
        let mut selected = false;
        if let Some(stripped) = rest.strip_prefix(CLAUDE_REWIND_CURSOR) {
            selected = true;
            rest = stripped.trim_start();
        } else if let Some(stripped) = rest
            .strip_prefix('\u{2193}')
            .or_else(|| rest.strip_prefix('\u{2191}'))
        {
            rest = stripped.trim_start();
        }
        let Some(dot) = rest.find('.') else {
            continue;
        };
        let Ok(number) = rest[..dot].parse::<u32>() else {
            continue;
        };
        let label = rest[dot + 1..].trim();
        if label.is_empty() {
            continue;
        }
        options.push(RewindMenuOption {
            number,
            label: label.to_string(),
            selected,
        });
    }
    options
}

fn composer_draft(screen: &str) -> Option<String> {
    crate::session_chat_composer::claude_composer_draft(screen)
}

// ---------------------------------------------------------------------------
// Transcript: the active conversation and the target prompt
// ---------------------------------------------------------------------------

struct ClaudeTranscriptRow {
    lineage: TranscriptLineage,
    /// User prompt or local slash command as shown in Claude's rewind list.
    /// Tool results, meta turns, and command output are not selectable rows.
    prompt_text: Option<String>,
    /// Set on Claude's `compact_boundary` row, where a compaction starts.
    compaction: Option<ClaudeCompaction>,
}

struct ClaudeCompaction {
    /// When the compaction was written, in ms.
    at_ms: Option<i64>,
}

/// Claude's `compact_boundary` row, read only for a line that names one, so the whole-file walk
/// pays one substring test per line.
fn claude_compaction(line: &str) -> Option<ClaudeCompaction> {
    if !line.contains("\"compact_boundary\"") {
        return None;
    }
    let record = serde_json::from_str::<Value>(line).ok()?;
    if record.get("type").and_then(Value::as_str) != Some("system")
        || record.get("subtype").and_then(Value::as_str) != Some("compact_boundary")
    {
        return None;
    }
    Some(ClaudeCompaction {
        at_ms: record
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis()),
    })
}

/// The row the conversation sits on once `prompt` is rewound. The first prompt after a rewind hangs off the note Claude writes when it starts again, which stands after the rewound messages: that note is passed, or they would show again.
fn row_before(rows: &[ClaudeTranscriptRow], prompt: &ClaudeTranscriptRow) -> Option<String> {
    let mut before = prompt.lineage.parent_id.clone()?;
    for row in rows.iter().rev() {
        if row.lineage.id == before && row.lineage.start_hook {
            let Some(above) = row.lineage.parent_id.clone() else {
                break;
            };
            before = above;
        }
    }
    Some(before)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClaudeRewindTarget {
    /// `uuid` of the row the caller named.
    message_id: String,
    /// `parentUuid` of that row: the leaf the conversation sits on afterwards.
    leaf_id: Option<String>,
    /// First line of the prompt, space-collapsed, for screen verification.
    first_line: String,
    /// What the confirmation dialog quotes instead when it cuts that line short.
    confirm_cap: Option<String>,
    /// Selectable prompts and local commands that come AFTER the target.
    /// The list starts on `(current)`, so reaching the target costs one more
    /// press than that.
    prompts_after: usize,
    /// When the running Claude process started (`sessionChatClaudeStartedAt`), in ms: which
    /// compactions its rewind list reaches across (`active_conversation`).
    claude_started_ms: Option<i64>,
}

/// CDXC:SessionChat 2026-09-16 WHY:
/// Claude's rewind picker includes local slash commands even though the chat noise classifier excludes their envelopes from ordinary prompts.
/// Omitting two /rate-limit-options rows made a three-move rewind land on a later "." prompt instead of the requested message five moves back.
fn claude_rewind_prompt_text(message: &crate::session_chat::SessionChatMessage) -> Option<String> {
    if message.role != SessionChatRole::User || message.queued {
        return None;
    }
    let text = message_text(message);
    if !is_noise_message(message) {
        return Some(text);
    }
    let command = text.trim().strip_prefix("<command-name>")?;
    let (name, rest) = command.split_once("</command-name>")?;
    let args = rest
        .split_once("<command-args>")
        .and_then(|(_, args)| args.split_once("</command-args>"))
        .map(|(args, _)| args.trim())
        .unwrap_or_default();
    Some(if args.is_empty() {
        name.trim().to_string()
    } else {
        format!("{} {args}", name.trim())
    })
}

/// Every non-sidechain, non-queue row of a Claude transcript, in file order,
/// with the lineage and the decoded prompt text this driver needs.
///
/// This walks the file with the SAME two functions the chat tail reader
/// composes (`claude_transcript_lineage` for the tree, the Claude line decoder
/// plus the picker-specific prompt classifier). It cannot use
/// the tail page itself, because a page carries decoded messages without their
/// parents, and the parent is precisely what a rewind is addressed by.
fn read_claude_transcript_rows(path: &Path) -> std::io::Result<Vec<ClaudeTranscriptRow>> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut line = String::new();
    let mut rows = Vec::new();
    let mut offset: u64 = 0;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let line_offset = offset;
        offset += line.len() as u64;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() {
            continue;
        }
        let fallback_id = format!("{}:{line_offset:012}", path.to_string_lossy());
        let Some(lineage) = claude_transcript_lineage(trimmed, &fallback_id) else {
            continue;
        };
        if lineage.queue.is_some() {
            continue;
        }
        // As typed, the way Claude's rewind picker lists it: no picture paths or hidden handover
        // lead-in that the chat's own rows show (CDXC:ChatImport 2026-12-05).
        let prompt_text = decode_claude_transcript_line_as_typed(trimmed, &fallback_id)
            .and_then(|message| claude_rewind_prompt_text(&message));
        rows.push(ClaudeTranscriptRow {
            lineage,
            prompt_text,
            compaction: claude_compaction(trimmed),
        });
    }
    Ok(rows)
}

/// `uuid` of the row the conversation is currently sitting on.
///
/// Normally that is simply the last row in the file. When THIS daemon drove a
/// rewind whose branch the agent has not written a prompt for yet, the last row
/// still belongs to the abandoned branch, so the recorded leaf is the truth
/// until something is appended past its cutoff.
fn active_leaf_id(path: &Path, rows: &[ClaudeTranscriptRow], file_len: u64) -> Option<String> {
    if let Some(pending) = session_chat_pending_rewind(path) {
        if file_len <= pending.cutoff_offset {
            return pending.leaf_id;
        }
    }
    rows.last().map(|row| row.lineage.id.clone())
}

/// The active conversation, oldest first: the chain of rows from the root down
/// to the active leaf. This is exactly the set Claude's rewind list is built
/// from, which is why rows on abandoned branches never enter the count.
///
/// CDXC:SessionChat 2026-11-12 WHY:
/// Claude Code's /rewind list reaches back across a compaction that happened while its process ran (it keeps those prompts in memory), but a process that started after a compaction loads only what follows it (tried 2026-11-12 on Claude Code 2.1.322: A and B listed after a live /compact, gone after a reload). So the chain crosses a `compact_boundary` written at or after the process start (`claude_started_ms`) and stops at an older one, or at every one when the start is unknown.
fn active_conversation<'a>(
    rows: &'a [ClaudeTranscriptRow],
    leaf_id: Option<&str>,
    claude_started_ms: Option<i64>,
) -> Vec<&'a ClaudeTranscriptRow> {
    let by_id: HashMap<&str, &ClaudeTranscriptRow> = rows
        .iter()
        .map(|row| (row.lineage.id.as_str(), row))
        .collect();
    let mut chain: Vec<&ClaudeTranscriptRow> = Vec::new();
    let mut cursor = leaf_id;
    while let Some(id) = cursor {
        let Some(row) = by_id.get(id) else {
            break;
        };
        chain.push(row);
        let loaded_on_start = row.compaction.as_ref().is_some_and(|compaction| {
            match (compaction.at_ms, claude_started_ms) {
                (Some(at), Some(started)) => at < started,
                _ => true,
            }
        });
        if loaded_on_start {
            break;
        }
        cursor = row.lineage.parent_id.as_deref();
        // A cycle cannot happen in a well-formed transcript, and a malformed
        // one must not spin the request forever.
        if chain.len() > rows.len() {
            break;
        }
    }
    chain.reverse();
    chain
}

/// CDXC:SessionChat 2026-09-24 WHY:
/// A prompt Claude handed back to its input box after an Escape stays in the transcript as the leaf until the next prompt skips it, but Claude has already dropped it from the conversation its /rewind list shows. Counting it put the cursor one prompt too far up (the confirmation step then refused a fork's rewind), so `returned_row` excludes the same row the chat readers hide.
/// SEE-ALSO: session_chat_returned_prompt.rs (`session_chat_returned_prompt_row`).
fn resolve_rewind_target(
    path: &Path,
    message_id: &str,
    returned_row: Option<&str>,
    claude_started_ms: Option<i64>,
) -> std::result::Result<ClaudeRewindTarget, DomainStateError> {
    let file_len = std::fs::metadata(path)
        .map_err(|error| {
            session_not_running(format!(
                "The session's Claude transcript could not be read: {error}"
            ))
        })?
        .len();
    let rows = read_claude_transcript_rows(path).map_err(|error| {
        session_not_running(format!(
            "The session's Claude transcript could not be read: {error}"
        ))
    })?;
    let leaf = active_leaf_id(path, &rows, file_len);
    let chain = active_conversation(&rows, leaf.as_deref(), claude_started_ms);
    // Where the active conversation starts when a compaction Claude loaded on its start cut it
    // off: the boundary row's place in the file, so a prompt written above it is told apart from
    // one Claude never took.
    let compaction_root = chain
        .first()
        .filter(|root| root.compaction.is_some())
        .and_then(|root| rows.iter().position(|row| std::ptr::eq(row, *root)));
    let prompts: Vec<&ClaudeTranscriptRow> = chain
        .into_iter()
        .filter(|row| row.prompt_text.is_some() && returned_row != Some(row.lineage.id.as_str()))
        .collect();
    let position = prompts
        .iter()
        .position(|row| row.lineage.id == message_id)
        .ok_or_else(|| {
            let compacted_away = compaction_root.is_some_and(|root| {
                rows[..root]
                    .iter()
                    .any(|row| row.lineage.id == message_id && row.prompt_text.is_some())
            });
            if compacted_away {
                return before_compaction();
            }
            message_not_found(
                "That message is not a user prompt of this conversation, so there is nothing to rewind to."
                    .to_string(),
            )
        })?;
    let target = prompts[position];
    let text = target.prompt_text.clone().unwrap_or_default();
    let first_line = prompt_first_line(&text);
    if first_line.is_empty() {
        return Err(message_not_found(
            "That prompt has no text Claude Code can show in its rewind list, so it cannot be selected."
                .to_string(),
        ));
    }
    Ok(ClaudeRewindTarget {
        message_id: target.lineage.id.clone(),
        leaf_id: row_before(&rows, target),
        first_line,
        confirm_cap: claude_confirm_quote_cap(&text),
        prompts_after: prompts.len() - position - 1,
        claude_started_ms,
    })
}

// ---------------------------------------------------------------------------
// The job registry the send worker's step reads
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RewindPlan {
    codex: Option<codex::CodexRewindPlan>,
    claude_target: Option<(PathBuf, ClaudeRewindTarget)>,
    /// First line of the target prompt, space-collapsed.
    target_first_line: String,
    /// Claude: Up presses from `(current)`, including one to leave it.
    /// Codex: Left presses from the already-selected latest prompt.
    presses: usize,
}

struct RewindJob {
    plan: RewindPlan,
    outcome: Option<std::result::Result<(), DomainStateError>>,
}

static REWIND_JOBS: OnceLock<Mutex<HashMap<u64, RewindJob>>> = OnceLock::new();
static REWIND_JOB_SEQUENCE: AtomicU64 = AtomicU64::new(1);

fn rewind_jobs() -> &'static Mutex<HashMap<u64, RewindJob>> {
    REWIND_JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_rewind_job(plan: RewindPlan) -> u64 {
    let job_id = REWIND_JOB_SEQUENCE.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut jobs) = rewind_jobs().lock() {
        jobs.insert(
            job_id,
            RewindJob {
                plan,
                outcome: None,
            },
        );
    }
    job_id
}

fn take_rewind_job_outcome(job_id: u64) -> Option<std::result::Result<(), DomainStateError>> {
    rewind_jobs()
        .lock()
        .ok()
        .and_then(|mut jobs| jobs.remove(&job_id))
        .and_then(|job| job.outcome)
}

/*
CDXC:SessionChat 2026-09-08 WHY:
Claude pre-fills its composer with the rewound prompt. Normal completion now clears it before returning the draft to Chat.
If that cleanup fails, remember exactly the leftover text so a later rewind can clear it without discarding a draft the user edited in Terminal.
*/
static RESTORED_DRAFTS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn restored_drafts() -> &'static Mutex<HashMap<String, String>> {
    RESTORED_DRAFTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_restored_draft(project_id: &str, session_id: &str, draft: &str) {
    let key = format!("{project_id}|{session_id}");
    if let Ok(mut drafts) = restored_drafts().lock() {
        if draft.is_empty() {
            drafts.remove(&key);
        } else {
            drafts.insert(key, draft.to_string());
        }
    }
}

fn is_restored_draft(project_id: &str, session_id: &str, draft: &str) -> bool {
    let key = format!("{project_id}|{session_id}");
    restored_drafts()
        .lock()
        .ok()
        .and_then(|drafts| drafts.get(&key).cloned())
        .is_some_and(|remembered| remembered == draft)
}

/// One rewind at a time per session. A second call while a drive is in flight
/// would queue its keystrokes behind the first one's and type them into
/// whatever the first one left on screen.
static REWINDS_IN_FLIGHT: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

struct RewindInFlightGuard {
    key: String,
}

impl RewindInFlightGuard {
    fn claim(project_id: &str, session_id: &str) -> Result<Self, DomainStateError> {
        let runs = || agent_busy("A rewind is already running for this session.");
        let key = format!("{project_id}|{session_id}");
        let mut in_flight = REWINDS_IN_FLIGHT
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map_err(|_| runs())?;
        if in_flight.contains(&key) {
            return Err(runs());
        }
        in_flight.push(key.clone());
        drop(in_flight);
        let claimed = Self { key };
        // Asked after the claim, and a move marks the chat before it looks for one
        // (joined_chat/computer.rs `stand_still`): of two at once, one always sees the other.
        if crate::joined_chat::computer::is_moving(project_id, session_id) {
            return Err(agent_busy(
                "This chat is moving to another computer. Go back there once it has arrived.",
            ));
        }
        Ok(claimed)
    }
}

impl Drop for RewindInFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut in_flight) = REWINDS_IN_FLIGHT
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
        {
            in_flight.retain(|entry| *entry != self.key);
        }
    }
}

// ---------------------------------------------------------------------------
// The driver, run by the per-session send worker
// ---------------------------------------------------------------------------

struct RewindDriver<'a> {
    project_id: &'a str,
    session_id: &'a str,
    zmx_name: &'a str,
    source: &'a str,
    cancelled: &'a (dyn Fn() -> bool + Send + Sync),
}

impl RewindDriver<'_> {
    async fn write(&self, payload: &str) -> std::result::Result<(), DomainStateError> {
        write_session_chat_payload(
            self.project_id,
            self.session_id,
            self.zmx_name,
            self.source,
            payload,
        )
        .await
        .map_err(|error| session_not_running(format!("{error} The rewind was not started.")))
    }

    async fn capture(&self) -> Option<String> {
        capture_session_terminal_text(self.zmx_name).await
    }

    /// CDXC:SessionChat 2026-09-25 WHY:
    /// After a turn Claude Code paints a suggested next prompt in its input box in faint text. The plain capture cannot tell it from typed text, so every rewind after a finished turn was refused as "the terminal composer holds unsent text". The styled capture can: the styled read calls faint text empty, and typing (or the rewind command) replaces it.
    async fn styled_composer_is_empty(&self) -> bool {
        crate::session_chat_send::capture_session_terminal_text_vt(self.zmx_name)
            .await
            .and_then(|screen| {
                crate::session_chat_composer::session_chat_composer_input("claude", &screen)
            })
            .is_some_and(|input| input.is_empty())
    }

    /// Polls the screen until `accept` answers `Some`, the step deadline
    /// passes, or the session's send generation is superseded.
    async fn wait_for<T>(
        &self,
        step: &str,
        mut accept: impl FnMut(&str) -> Option<T>,
    ) -> std::result::Result<T, DomainStateError> {
        let deadline = std::time::Instant::now() + Duration::from_millis(REWIND_STEP_TIMEOUT_MS);
        loop {
            if (self.cancelled)() {
                return Err(agent_busy(
                    "The rewind was cancelled by another action on this session.".to_string(),
                ));
            }
            if let Some(screen) = self.capture().await {
                if let Some(value) = accept(&screen) {
                    return Ok(value);
                }
            }
            if std::time::Instant::now() >= deadline {
                return Err(rewind_timeout(step));
            }
            tokio::time::sleep(Duration::from_millis(REWIND_POLL_MS)).await;
        }
    }

    /// Polls a stage of the dialog after a move key until `read` reports a
    /// value different from `previous`, and answers `(value, false)` when the
    /// highlight is still where it was after `REWIND_MOVE_SETTLE_MS`. Only a
    /// stage that never appears at all is an error: the dialog is gone or is
    /// showing something this driver does not recognise.
    async fn wait_for_move<T: PartialEq>(
        &self,
        step: &str,
        stage: fn(&str) -> bool,
        previous: &T,
        read: impl Fn(&[String]) -> Option<T>,
    ) -> std::result::Result<(T, bool), DomainStateError> {
        let started = std::time::Instant::now();
        let settle = Duration::from_millis(REWIND_MOVE_SETTLE_MS);
        let deadline = Duration::from_millis(REWIND_STEP_TIMEOUT_MS);
        let mut stayed: Option<T> = None;
        /*
        CDXC:SessionChat 2026-09-24 WHY:
        A capture can land while Claude is still writing a frame, so the first read that differs from `previous` may show the dialog shifted with the highlight not yet repainted. Trusting it verified the wrong row after two Up presses 14 ms apart. A move counts only once two consecutive captures agree on it.
        */
        let mut moved: Option<T> = None;
        loop {
            if (self.cancelled)() {
                return Err(agent_busy(
                    "The rewind was cancelled by another action on this session.".to_string(),
                ));
            }
            if let Some(screen) = self.capture().await {
                let lines = screen_lines(&screen);
                if let Some(value) = rewind_stage_region(&lines, stage).and_then(&read) {
                    if value != *previous {
                        if moved.as_ref() == Some(&value) {
                            return Ok((value, true));
                        }
                        moved = Some(value);
                    } else {
                        moved = None;
                        stayed = Some(value);
                    }
                }
            }
            if moved.is_none() && stayed.is_some() && started.elapsed() >= settle {
                return Ok((
                    stayed.expect("the settle branch only runs with a value"),
                    false,
                ));
            }
            if started.elapsed() >= deadline {
                return Err(rewind_timeout(step));
            }
            tokio::time::sleep(Duration::from_millis(REWIND_POLL_MS)).await;
        }
    }

    /// Close whatever the drive left on screen. Escape backs the confirmation
    /// stage out to the list and the list out to the composer, so two are
    /// enough, and each one is only written while a dialog is still up.
    async fn cancel_dialog(&self) {
        for _ in 0..REWIND_CANCEL_ESCAPES {
            let still_open = self
                .capture()
                .await
                .is_some_and(|screen| rewind_dialog_region(&screen_lines(&screen)).is_some());
            if !still_open {
                return;
            }
            if self.write(SESSION_CHAT_INTERRUPT).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(REWIND_COMMAND_SETTLE_MS)).await;
        }
    }

    async fn run(&self, plan: &RewindPlan) -> std::result::Result<(), DomainStateError> {
        crate::session_chat_returned_prompt::cancel_returned_prompt_detection(
            self.project_id,
            self.session_id,
        );
        if let Some(codex) = &plan.codex {
            codex::drive(self, plan, codex).await?;
            if codex.synchronizing_since.is_some() {
                return Ok(());
            }
        } else if let Err(error) = self.drive(plan).await {
            self.cancel_dialog().await;
            return Err(error);
        }
        if let Some((path, target)) = &plan.claude_target {
            // CDXC:SessionChat 2026-09-14 WHY:
            // Publish the new branch before releasing the send worker, or the next queued prompt can be included in the cutoff and disappear from Chat.
            let cutoff_offset = std::fs::metadata(path).map_err(|error| DomainStateError {
                code: "rewindCleanupFailed",
                message: {
                    eprintln!("[gxserver] rewind cleanup could not read {}: {error}", path.display());
                    "Claude Code went back, but this chat couldn't catch up. Reopen the chat to see where it is now.".to_string()
                },
            })?.len();
            set_session_chat_pending_rewind(
                path,
                SessionChatPendingRewind {
                    leaf_id: target.leaf_id.clone(),
                    cutoff_offset,
                    set_at_ms: chrono::Utc::now().timestamp_millis(),
                },
            );
        }
        crate::session_chat_send::clear_session_chat_composer(
            self.project_id,
            self.session_id,
            self.zmx_name,
            self.source,
            if plan.codex.is_some() {
                "codex"
            } else {
                "claude"
            },
            self.cancelled,
        )
        .await
        .map_err(|error| DomainStateError {
            code: "rewindCleanupFailed",
            message: format!(
                "The conversation was rewound, but its terminal draft could not be cleared. {}",
                error.message
            ),
        })?;
        remember_restored_draft(self.project_id, self.session_id, "");
        Ok(())
    }

    async fn drive(&self, plan: &RewindPlan) -> std::result::Result<(), DomainStateError> {
        if let Some((path, target)) = &plan.claude_target {
            let returned_row =
                crate::session_chat_returned_prompt::session_chat_returned_prompt_row(
                    self.project_id,
                    self.session_id,
                );
            if resolve_rewind_target(
                path,
                &target.message_id,
                returned_row.as_deref(),
                target.claude_started_ms,
            )? != *target
            {
                return Err(agent_busy(
                    "The conversation changed while the rewind was queued. Try again.",
                ));
            }
        }
        /*
        The composer check is repeated HERE, not just in the handler, because
        the handler ran before this job reached the front of the session's send
        queue. What matters is the state of the screen one instant before the
        first keystroke.

        CDXC:SessionChat 2026-09-21 WHY:
        The composer is waited for, like every send, instead of being judged from one capture. A rewind asked for right after stopping a turn, or queued behind a /model write, reads a frame Claude is still repainting; that frame has no input box and the single capture refused a rewind that would have worked 100 ms later.
        */
        if self.capture().await.is_none() {
            return Err(session_not_running(
                "The session's screen could not be read, so the rewind was not started."
                    .to_string(),
            ));
        }
        let draft = self
            .wait_for("composer", composer_draft)
            .await
            .map_err(|error| match error.code {
                "timeout" => agent_busy(
                    "Claude Code is not showing its input box, so the rewind was not started."
                        .to_string(),
                ),
                _ => error,
            })?;
        if !draft.is_empty() && !self.styled_composer_is_empty().await {
            if !is_restored_draft(self.project_id, self.session_id, &draft) {
                return Err(agent_busy(
                    "The terminal composer holds unsent text, so the rewind was not started. Send it or clear it in the terminal first."
                        .to_string(),
                ));
            }
            self.clear_restored_draft(&draft).await?;
        }

        self.write(CLAUDE_REWIND_COMMAND).await?;
        tokio::time::sleep(Duration::from_millis(REWIND_COMMAND_SETTLE_MS)).await;
        self.write(CLAUDE_REWIND_SUBMIT).await?;
        self.wait_for("open", |screen| {
            rewind_stage_region(&screen_lines(screen), is_list_subtitle).map(|_| ())
        })
        .await?;

        self.select_prompt(plan).await?;
        self.write(CLAUDE_REWIND_SUBMIT).await?;
        self.confirm(plan).await?;
        self.write(CLAUDE_REWIND_SUBMIT).await?;

        /*
        The drive is only done once the dialog is gone AND the composer is back:
        a dialog that is still up means the final Enter did something other than
        accept the option, and the caller must not be told the conversation
        moved. Remember its restored draft until the shared cleanup in `run`
        succeeds, so a failed cleanup remains distinguishable from user edits.
        */
        let restored = self
            .wait_for("close", |screen| {
                let closed = rewind_dialog_region(&screen_lines(screen)).is_none();
                closed.then(|| composer_draft(screen)).flatten()
            })
            .await?;
        remember_restored_draft(self.project_id, self.session_id, &restored);
        Ok(())
    }

    /// Clear the prompt Claude restored into the composer after this driver's
    /// own previous rewind, with the measured burst every server-side writer of
    /// this input line uses, and prove the composer is empty before returning.
    async fn clear_restored_draft(&self, draft: &str) -> std::result::Result<(), DomainStateError> {
        self.write(&crate::session_chat_send::build_agent_tui_clear_input_for_text(draft))
            .await?;
        tokio::time::sleep(Duration::from_millis(
            crate::session_chat_send::SESSION_CHAT_CLEAR_INPUT_SETTLE_MS,
        ))
        .await;
        self.wait_for("composer", |screen| {
            composer_draft(screen)
                .filter(String::is_empty)
                .map(|_| ())
        })
        .await
        .map_err(|_| {
            agent_busy(
                "The prompt Claude Code restored into the terminal composer did not clear, so the rewind was not started."
                    .to_string(),
            )
        })?;
        remember_restored_draft(self.project_id, self.session_id, "");
        Ok(())
    }

    /// Verify every move to the counted position, then verify its prompt text.
    /// Searching past that position could select another occurrence of a repeated prompt.
    async fn select_prompt(&self, plan: &RewindPlan) -> std::result::Result<(), DomainStateError> {
        let mut last_row = self
            .wait_for("list", |screen| {
                rewind_stage_region(&screen_lines(screen), is_list_subtitle)
                    .and_then(highlighted_row)
            })
            .await?;
        if last_row.text != "(current)" {
            return Err(dialog_mismatch(
                "prompt list",
                "the picker did not start at the current conversation.",
            ));
        }
        for _ in 0..plan.presses {
            self.write(CLAUDE_REWIND_LIST_UP).await?;
            let (row, moved) = self
                .wait_for_move("list", is_list_subtitle, &last_row, highlighted_row)
                .await?;
            last_row = row;
            if !moved {
                return Err(dialog_mismatch(
                    "prompt list",
                    &format!(
                        "the list stopped on \"{}\" before reaching the message that was asked for.", last_row.text
                    ),
                ));
            }
        }
        if row_matches_prompt(&last_row.text, &plan.target_first_line) {
            return Ok(());
        }
        Err(dialog_mismatch(
            "prompt list",
            &format!(
                "the highlighted prompt was \"{}\" after {} moves, not the message that was asked for.", last_row.text, plan.presses
            ),
        ))
    }

    /// Verify the confirmation dialog is quoting the target prompt, then move
    /// the menu cursor onto the option labelled exactly `Restore conversation`.
    async fn confirm(&self, plan: &RewindPlan) -> std::result::Result<(), DomainStateError> {
        /*
        CDXC:SessionChat 2026-11-18 WHY:
        A capture can land while Claude is still painting the confirmation stage, so its quote line can be cut mid-word ("…its own Bash call: sle") with no ellipsis. Judging that frame refused a rewind to the right prompt as a dialog mismatch (seen on a rewind right after an interrupt). Like a list move, the quote and the option menu count only once two consecutive captures agree on them.
        */
        let mut previous_quote: Option<Vec<String>> = None;
        let quoted = self
            .wait_for("confirmation", |screen| {
                let lines = screen_lines(screen);
                let region = rewind_stage_region(&lines, is_confirm_subtitle)?;
                let quoted = confirm_quoted_lines(region)?;
                if previous_quote.as_ref() == Some(&quoted) {
                    return Some(quoted);
                }
                previous_quote = Some(quoted);
                None
            })
            .await?;
        let confirm_cap = plan
            .claude_target
            .as_ref()
            .and_then(|(_, target)| target.confirm_cap.as_deref());
        if !confirm_quote_matches_prompt(&quoted, &plan.target_first_line, confirm_cap) {
            return Err(dialog_mismatch(
                "confirmation",
                &format!(
                    "it is quoting \"{}\", not the message that was asked for.",
                    quoted.join(" ")
                ),
            ));
        }
        for _ in 0..REWIND_MENU_MAX_PRESSES {
            let mut previous_options: Option<Vec<RewindMenuOption>> = None;
            let options = self
                .wait_for("confirmation", |screen| {
                    let lines = screen_lines(screen);
                    let region = rewind_stage_region(&lines, is_confirm_subtitle)?;
                    let options = parse_menu_options(region);
                    if !options.iter().any(|option| option.selected) {
                        return None;
                    }
                    if previous_options.as_ref() == Some(&options) {
                        return Some(options);
                    }
                    previous_options = Some(options);
                    None
                })
                .await?;
            let selected = options
                .iter()
                .find(|option| option.selected)
                .expect("the wait only returns a menu that has a selected option");
            if selected.label == CLAUDE_REWIND_RESTORE_CONVERSATION {
                return Ok(());
            }
            /*
            `Restore conversation` sits at or below the option the menu opens
            on, in both measured shapes (option 1 when the turn changed no
            files, option 2 under `Restore code and conversation` when it did).
            A cursor already past it means this is a menu shape nobody
            measured, and guessing there is how `Restore code and conversation`
            gets picked and a user's working tree gets reverted.
            */
            if let Some(target) = options
                .iter()
                .find(|option| option.label == CLAUDE_REWIND_RESTORE_CONVERSATION)
            {
                if target.number < selected.number {
                    return Err(dialog_mismatch(
                        "confirmation",
                        &format!(
                            "the cursor is on option {} and \"{CLAUDE_REWIND_RESTORE_CONVERSATION}\" is option {} above it."
                            , selected.number, target.number
                        ),
                    ));
                }
            }
            let selected_number = selected.number;
            self.write(CLAUDE_REWIND_MENU_DOWN).await?;
            let (_, moved) = self
                .wait_for_move(
                    "confirmation",
                    is_confirm_subtitle,
                    &selected_number,
                    |region| {
                        parse_menu_options(region)
                            .into_iter()
                            .find(|option| option.selected)
                            .map(|option| option.number)
                    },
                )
                .await?;
            if !moved {
                return Err(dialog_mismatch(
                    "confirmation",
                    &format!(
                        "the cursor stayed on option {selected_number} instead of reaching \"{CLAUDE_REWIND_RESTORE_CONVERSATION}\"."
                    ),
                ));
            }
        }
        Err(dialog_mismatch(
            "confirmation",
            &format!(
                "\"{CLAUDE_REWIND_RESTORE_CONVERSATION}\" was not reachable in the option menu."
            ),
        ))
    }
}

/// The `SessionChatSendStep::DriveSessionChatRewind` body. Runs on the session's own
/// send worker, so nothing else can write to that pty while the dialog is open.
#[crate::one_copy]
pub(crate) async fn run_session_chat_rewind_job(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    source: &str,
    job_id: u64,
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) {
    let plan = rewind_jobs()
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(&job_id).map(|job| job.plan.clone()));
    let Some(plan) = plan else {
        return;
    };
    let driver = RewindDriver {
        project_id,
        session_id,
        zmx_name,
        source,
        cancelled,
    };
    let outcome = driver.run(&plan).await;
    if let Err(error) = outcome.as_ref() {
        log_session_chat_rewind(
            LogLevel::Error,
            "sessionChatRewindFailed",
            json!({
                "projectId": project_id,
                "providerSessionId": zmx_name,
                "sessionId": session_id,
                "code": error.code,
                "presses": plan.presses,
            }),
            Some(error.message.clone()),
        );
    }
    if let Ok(mut jobs) = rewind_jobs().lock() {
        if let Some(job) = jobs.get_mut(&job_id) {
            job.outcome = Some(outcome);
        }
    }
}

// ---------------------------------------------------------------------------
// /api/rewindSessionChat
// ---------------------------------------------------------------------------

pub(crate) async fn handle_rewind_session_chat_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match rewind_session_chat(state, &params).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

async fn rewind_session_chat(
    state: &AppState,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    let message_id = params
        .get("messageId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if message_id.is_empty() {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "rewindSessionChat requires messageId.".to_string(),
        });
    }
    let target = resolve_session_chat_send_target(state, params, "rewindSessionChat")?;
    let check_session = target.session.clone();
    let check_message_id = message_id.clone();
    if crate::server::blocking_section(move || {
        crate::joined_chat::from_before_the_change(&check_session, &check_message_id)
    })
    .await
    {
        return Err(DomainStateError {
            code: "beforeChange",
            message: "This message is from before the chat changed agent or place, so it can't be edited. You can fork from it.".to_string(),
        });
    }
    let agent = crate::session_chat_follower::session_chat_agent_for_session(&target.session);
    if agent.as_deref() == Some("opencode") && !crate::acp::session_is_acp(&target.session) {
        let id = crate::session_chat_opencode::session_id(&target.session)?;
        let result = tokio::task::spawn_blocking(move || {
            crate::session_chat_opencode::rewind(&id, &message_id)
        })
        .await
        .map_err(|_| agent_busy("OpenCode rewind failed."))??;
        crate::session_chat_follower::request_session_chat_resnapshot(
            state,
            &target.project_id,
            &target.session_id,
        );
        return Ok(result);
    }
    // CDXC:SessionChat 2026-11-24 WHY: Claude Code and Codex rewinds type into the agent's own terminal dialog, and a Native chat's pane runs `ghostex acp-host` instead (driving it timed out with "Codex is not showing its input box"), so a Native chat asks its host instead (session_chat_rewind_native.rs). Pi Native rewinds through Pi RPC's `fork { entryId }`.
    if crate::acp::session_is_acp(&target.session) {
        let native_family = crate::acp::resolve_native_family_for_session(&target.session);
        if let Some(native_agent @ ("codex" | "claude" | "openclaude" | "opencode" | "pi")) =
            native_family.as_deref().or(agent.as_deref())
        {
            return native::rewind(state, target, &message_id, native_agent).await;
        }
    }
    if agent.as_deref() == Some("codex") {
        return codex::rewind(state, target, &message_id).await;
    }
    if !matches!(agent.as_deref(), Some("claude" | "openclaude")) {
        return Err(unsupported_agent());
    }
    if crate::presentation::effective_lifecycle_state(&target.session) != "running" {
        return Err(session_not_running(
            "The session is not running, so its agent has no rewind dialog to drive.".to_string(),
        ));
    }
    let generated_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if crate::presentation::presentation_activity(&target.session, &generated_at) == "working" {
        return Err(agent_busy(
            "Claude Code is still working on a turn. Wait for it to finish, or stop it, and then rewind."
                .to_string(),
        ));
    }
    let transcript_path = claude_transcript_path(&target.session)?;
    let returned_row = crate::session_chat_returned_prompt::session_chat_returned_prompt_row(
        &target.project_id,
        &target.session_id,
    );
    let claude_started_ms = target
        .session
        .pointer("/runtimeSettings/sessionChatClaudeStartedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    let resolve_transcript_path = transcript_path.clone();
    let resolve_message_id = message_id.clone();
    let rewind_target = crate::server::blocking_section(move || {
        resolve_rewind_target(
            &resolve_transcript_path,
            &resolve_message_id,
            returned_row.as_deref(),
            claude_started_ms,
        )
    })
    .await?;

    let _guard = RewindInFlightGuard::claim(&target.project_id, &target.session_id)?;
    let prior_input_rejected = crate::session_chat_notice_progress::current_input_rejected_identity(
        state,
        &target.project_id,
        &target.session_id,
    );
    let job_id = register_rewind_job(RewindPlan {
        codex: None,
        claude_target: Some((transcript_path, rewind_target.clone())),
        target_first_line: rewind_target.first_line.clone(),
        presses: rewind_target.prompts_after.saturating_add(1),
    });
    let send = execute_session_chat_send(
        &target.project_id,
        &target.session_id,
        &target.zmx_name,
        "session-chat-rewind",
        vec![SessionChatSendStep::DriveSessionChatRewind { job_id }],
    )
    .await;
    let outcome = take_rewind_job_outcome(job_id);
    let mut warning = None;
    match (send, outcome) {
        (_, Some(Err(error))) if error.code == "rewindCleanupFailed" => {
            warning = Some(error.message)
        }
        (_, Some(Err(error))) => return Err(error),
        (Err(error), _) => {
            return Err(agent_busy(format!(
                "{} The rewind did not run.",
                error.message
            )))
        }
        (Ok(()), None) => {
            return Err(agent_busy(
                "The session's terminal queue dropped the rewind before it ran.".to_string(),
            ))
        }
        (Ok(()), Some(Ok(()))) => {}
    }

    if let Some(identity) = prior_input_rejected {
        crate::session_chat_notice_progress::mark_input_rejected_rewound(
            &target.project_id,
            &target.session_id,
            identity,
        );
    }
    crate::session_chat_follower::request_session_chat_resnapshot(
        state,
        &target.project_id,
        &target.session_id,
    );
    crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        &target.project_id,
        &target.session_id,
        agent.as_deref(),
    );
    log_session_chat_rewind(
        LogLevel::Info,
        "sessionChatRewound",
        json!({
            "projectId": target.project_id,
            "sessionId": target.session_id,
            "targetMessageId": rewind_target.message_id,
            "leafId": rewind_target.leaf_id,
        }),
        None,
    );
    Ok(json!({
        "ok": true,
        "warning": warning,
        "targetMessageId": rewind_target.message_id,
        "leafId": rewind_target.leaf_id,
    }))
}

fn claude_transcript_path(session: &Value) -> std::result::Result<PathBuf, DomainStateError> {
    crate::session_chat::resolve_session_chat_transcript_path(
        SessionChatTranscriptAgent::Claude,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )
    .ok_or_else(|| {
        message_not_found(
            "This session has no Claude transcript yet, so there is nothing to rewind to."
                .to_string(),
        )
    })
}
