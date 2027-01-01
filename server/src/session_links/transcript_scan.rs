//! What a session's transcript says about its links: the PRs and issues the agent opened, the
//! GitHub PR and issue URLs the chat only mentioned, and the Linear tickets it mentioned.
//!
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User picked which links join a session by themselves: the branch's, earlier branches', "PRs and issues the agent opened", what the agent reports with `ghostex link add`, and the issues a linked PR closes. A PR or issue URL the chat only mentioned is offered under Suggested instead ("suggest").
//!
//! CDXC:SessionLinks 2026-10-27 DECISION:
//! User: "pls check why are we linking those SPX linear tickets even tho they're fully unrelated? pls fix". Their 2026-10-24 rule stays ("if the user added linear api key and the linear issue id or link is mentioned in the thread"), and "mentioned in the thread" now means the user's own words: a Linear ID or URL links by itself only from the text of a user row the user wrote. The orchestrator "Mr Big Chungus" (G14iv) had SPX tickets from a thread report and from its own replies ("your SPX-123 session", a dozen times). Then, on agent-written IDs (Q666): "just show them as suggested, dont auto link those". An ID only the session's own agent wrote in its reply is offered under Suggested like a GitHub mention and never linked. Then, after another agent's IDs crowded an orchestrator's Suggested list (Q668, "Only the session's own agent's replies"): another agent's message, a Ghostex thread report and a forwarded brief (all reach the agent as user rows) give no suggestion at all, Linear or GitHub; Suggested comes from the agent's own replies (Linear and GitHub) and the user's own words (GitHub URLs; the user's Linear IDs link). Then, as the orchestrator still collected every ticket its threads' reports named by repeating them to the user (Q683, "No, not an orchestrator's replies"): an orchestrator's own replies suggest nothing, Linear or GitHub, and only the GitHub URLs the user wrote are suggested there; an ordinary session's agent replies keep suggesting. Machine text counts for nothing, neither link nor suggestion: harness text (system reminders, hooks, command output, a compaction summary, injected instructions and memory), tool calls and results, a fenced block and a `>` quoted line. A paste still counts as the user's words, since Chat sends every multi-line message as a paste. GitHub URLs stay suggestions from the project's own repos only. The pass keeps only IDs of the Linear teams the project's key sees; Ghostex knows no narrower team for a project. Supersedes linking every ID the user or the agent wrote.
//!
//! CDXC:SessionLinks 2026-10-24 WHY:
//! A transcript is read once in full and then only from where the last read stopped (rows at or past the length it had), so a long session costs a full read once and a page or two per pass after that. What was found and how far it was read outlive a gxserver run (stored_scans.rs), so nothing repairs a place that is wrong: it only moves past rows that were read, only of agents that never write a row again (`only_adds`), and a rewind, a rewritten file or another version of Ghostex reads the transcript in full again.

use std::collections::{hash_map::DefaultHasher, HashMap, HashSet};
use std::fs::File;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{parse_github_url, parse_linear_url, SessionLinkRef};
use crate::lru_map::LruMap;
use crate::session_chat::{
    read_exact_at, session_chat_line_decoder, session_chat_lineage_extractor,
    SessionChatTranscriptAgent,
};
use crate::session_chat_branch::transcript_message_is_branch_prompt;
use crate::session_chat_rewind_state::{session_chat_pending_rewind, SessionChatPendingRewind};

/// Transcript rows per page, the detail pager's own cap.
const PAGE_ROWS: usize = 200;
/// Pages read at most per transcript on its first read (20,000 rows).
const MAX_PAGES: usize = 100;
/// The most rows of the first page of a read that only adds what is new; [`page_for`] says how many.
///
/// CDXC:SessionLinks 2026-12-27 WHY:
/// Every minute the links pass reads what each transcript gained. A whole 200-row page for it was most of the pass's CPU on a Mac with a dozen working sessions (measured 2026-11-05, issues-1027/macos-perf), and 16 rows, then 64, then 200 still read twenty times what 40 working agents had written (issue #2587): a second page of 64 rows for the four that were missing. The bytes not seen yet say how many rows to ask for. A guess that is too low only takes another page, so the rows found are the same.
const FIRST_NEW_ROWS_PAGE: usize = 16;
/// The least rows of a page.
const LEAST_PAGE: usize = 2;
/// Transcripts whose findings are kept.
const CACHE_ENTRIES: usize = 4_096;
/// Bytes before the place a transcript was read to that must still be the same to read on from it.
const SEAM_BYTES: u64 = 256;
/// The end of a transcript looked at first for its last row.
const TAIL_BYTES: u64 = 64 * 1024;
/// Mentions kept per transcript for Suggested (GitHub URLs, agent-named Linear IDs), newest last.
const MAX_MENTIONS: usize = 40;

/// What one transcript said, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TranscriptLinks {
    /// PRs and issues a tool call created.
    pub(crate) opened: Vec<SessionLinkRef>,
    /// What the chat only mentioned, newest last: GitHub PR and issue URLs the user or the
    /// session's own agent wrote, and Linear IDs its agent wrote (`own_words`). `suggestions` picks what to offer.
    pub(crate) mentions: Vec<SessionLinkRef>,
    /// Linear IDs (from URLs and bare `GHX-142` words) the user wrote (`own_words`).
    pub(crate) linear_mentions: Vec<String>,
    /// The GitHub URLs among `mentions` the user wrote: all an orchestrator suggests.
    pub(crate) user_github_mentions: Vec<SessionLinkRef>,
}

/// Whether a Linear ID (`SPX-123`) belongs to one of `team_keys`.
pub(crate) fn of_linear_team(identifier: &str, team_keys: &[String]) -> bool {
    let team = identifier.split('-').next().unwrap_or_default();
    team_keys.iter().any(|key| key.eq_ignore_ascii_case(team))
}

/// Who wrote a piece of the chat.
#[derive(Clone, Copy, PartialEq)]
enum Writer {
    User,
    Agent,
}

impl TranscriptLinks {
    fn push_unique<T: PartialEq>(list: &mut Vec<T>, value: T) {
        if !list.contains(&value) {
            list.push(value);
        }
    }

    /// What to offer under Suggested, newest last: PRs and issues of the project's own repos, and
    /// Linear tickets of the teams its Linear key sees that only an agent named (one the user
    /// wrote links instead). An orchestrator's own replies suggest nothing (`orchestrator`): only
    /// the GitHub URLs the user wrote are left.
    pub(crate) fn suggestions(
        &self,
        own_repos: &[String],
        team_keys: &[String],
        orchestrator: bool,
    ) -> Vec<SessionLinkRef> {
        self.mentions
            .iter()
            .filter(|link| match link {
                SessionLinkRef::Linear { identifier } => {
                    !orchestrator
                        && of_linear_team(identifier, team_keys)
                        && !self.linear_mentions.contains(identifier)
                }
                SessionLinkRef::Github { .. } => {
                    link.in_repos(own_repos)
                        && (!orchestrator || self.user_github_mentions.contains(link))
                }
                // A chat's words never suggest a Jira issue or a GitLab merge request: only its
                // branch or Link to adds one.
                SessionLinkRef::Jira { .. } | SessionLinkRef::Gitlab { .. } => false,
            })
            .cloned()
            .collect()
    }

    fn mention_github(&mut self, link: SessionLinkRef, writer: Writer) {
        if writer == Writer::User {
            Self::push_unique(&mut self.user_github_mentions, link.clone());
        }
        Self::push_newest(&mut self.mentions, link);
    }

    fn mention_linear(&mut self, identifier: String, writer: Writer) {
        match writer {
            Writer::User => Self::push_unique(&mut self.linear_mentions, identifier),
            Writer::Agent => {
                Self::push_newest(&mut self.mentions, SessionLinkRef::Linear { identifier })
            }
        }
    }

    /// Moves `value` to the end of a list kept to its newest `MAX_MENTIONS`.
    fn push_newest<T: PartialEq>(list: &mut Vec<T>, value: T) {
        list.retain(|known| known != &value);
        list.push(value);
        if list.len() > MAX_MENTIONS {
            list.remove(0);
        }
    }
}

/// The scan's state for one transcript, so the next pass continues where this one stopped.
#[derive(Default)]
pub(super) struct Scanner {
    pub(super) links: TranscriptLinks,
    /// Tool calls that create a PR or issue, waiting for their result.
    pub(super) creating_calls: HashSet<String>,
    /// The last tool call created something and recorded no call id (agents that pair a result
    /// with the call right before it).
    pub(super) creating_without_id: bool,
    /// The newest Linear issue URL seen of each Linear team, which says the team's workspace
    /// (linear_workspaces.rs).
    pub(super) linear_urls: HashMap<String, String>,
}

/// The tool input of a call that creates a PR or an issue: `gh pr create`, `gh issue create`, or a
/// GitHub tool server's `create_pull_request` / `create_issue`.
fn creates_github_item(name: &str, input: &Value) -> bool {
    let input = match input {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let name = name.to_ascii_lowercase();
    input.contains("gh pr create")
        || input.contains("gh issue create")
        || name.contains("create_pull_request")
        || name.contains("create_issue")
}

impl Scanner {
    fn scan_message(&mut self, message: &Value) {
        let role = crate::ghostex_cli::session_chat_transcript::effective_role(message);
        // A whole row another agent or Ghostex sent (its sender block may sit in its own block)
        // gives nothing (Q668).
        let agent_row = role == "user"
            && is_agent_message(&crate::ghostex_cli::session_chat_transcript::message_text(
                message,
                usize::MAX,
            ));
        let blocks = message
            .get("blocks")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool-call") => {
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let creates =
                        creates_github_item(name, block.get("input").unwrap_or(&Value::Null));
                    match block.get("callId").and_then(Value::as_str) {
                        Some(call_id) if creates => {
                            self.creating_calls.insert(call_id.to_string());
                        }
                        Some(_) => {}
                        None => self.creating_without_id = creates,
                    }
                }
                Some("tool-result") => {
                    let created = match block.get("callId").and_then(Value::as_str) {
                        Some(call_id) => self.creating_calls.remove(call_id),
                        None => std::mem::take(&mut self.creating_without_id),
                    };
                    let failed = block.get("isError").and_then(Value::as_bool) == Some(true);
                    if created && !failed {
                        let output = block.get("output").and_then(Value::as_str).unwrap_or("");
                        for link in urls_in(output, "https://github.com/")
                            .filter_map(|url| parse_github_url(&url))
                        {
                            TranscriptLinks::push_unique(&mut self.links.opened, link);
                        }
                    }
                }
                Some("text") if role == "user" && !agent_row => {
                    let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                    if !is_agent_message(text) && !is_harness_text(text) {
                        self.scan_text(&own_words(text), Writer::User);
                    }
                }
                Some("text") if role == "assistant" => {
                    let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                    self.scan_text(&own_words(text), Writer::Agent);
                }
                _ => {}
            }
        }
    }

    /// Reads the URLs and IDs in `text`, which `writer` wrote.
    fn scan_text(&mut self, text: &str, writer: Writer) {
        for link in urls_in(text, "https://github.com/").filter_map(|url| parse_github_url(&url)) {
            self.links.mention_github(link, writer);
        }
        for url in urls_in(text, "https://linear.app/") {
            super::remember_linear_workspace(&url);
            if let Some((_, identifier)) = super::linear_url_parts(&url) {
                let team = identifier.split('-').next().unwrap_or_default();
                self.linear_urls.insert(team.to_string(), url.clone());
            }
            if let Some(SessionLinkRef::Linear { identifier }) = parse_linear_url(&url) {
                self.links.mention_linear(identifier, writer);
            }
        }
        for identifier in bare_linear_identifiers(text) {
            self.links.mention_linear(identifier, writer);
        }
    }
}

/// Another agent's message on a user row (its sender block above or below the body, or a
/// `<cross-session-message>` envelope: a forwarded brief too) or a Ghostex thread report.
fn is_agent_message(text: &str) -> bool {
    // Without Ghostex's notes, whose held notes carry sender blocks of their own (the #677 review).
    let text = ghostex_gx_chat_core::session::appended_notes::without_notes(text);
    let text = text.trim();
    text.starts_with("Ghostex thread report:")
        || ghostex_gx_chat_core::transcript::agent_message::parse_inter_agent_message(text)
            .is_some()
}

/// What the agent CLI or Ghostex injects on a user row (system reminders, hook output, a
/// compaction summary, AGENTS.md and environment context): nobody's words.
fn is_harness_text(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && (crate::session_chat_decode_claude::is_known_harness_injected_user_turn_text(text)
            || crate::agents::activity::is_first_prompt_claim_meta_prompt(text))
}

/// `text` without what it quotes: harness tag spans (`<system-reminder>…</system-reminder>`),
/// fenced blocks (logs, code, command output) and `>` quoted lines.
fn own_words(text: &str) -> String {
    let mut text = text.to_string();
    for tag in crate::session_chat_decode_claude::KNOWN_HARNESS_TAG_NAMES {
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        while let Some(start) = text.find(&open) {
            let end = text[start..]
                .find(&close)
                .map_or(text.len(), |at| start + at + close.len());
            text.replace_range(start..end, " ");
        }
    }
    let mut kept = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|marker| trimmed.starts_with(marker));
        match (fence, marker) {
            (None, Some(marker)) => fence = Some(marker),
            (Some(open), Some(marker)) if open == marker => fence = None,
            (None, None) if !trimmed.starts_with('>') => {
                kept.push_str(line);
                kept.push('\n');
            }
            _ => {}
        }
    }
    kept
}

/// Every address in `text` that starts with `prefix`, cut where the address ends.
fn urls_in<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = String> + 'a {
    text.match_indices(prefix).map(move |(start, _)| {
        text[start..]
            .chars()
            .take_while(|c| {
                !c.is_whitespace() && !matches!(c, ')' | ']' | '>' | '<' | '"' | '\'' | '`' | ',')
            })
            .collect::<String>()
            .trim_end_matches(['.', ':', ';'])
            .to_string()
    })
}

/// `GHX-142`-shaped words: an uppercase key that starts with a letter, a dash, digits. Lowercase
/// spellings are left out (`utf-8`, a branch's `spx-12`); the pass keeps only real team keys.
fn bare_linear_identifiers(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter_map(|word| {
            let (key, number) = word.split_once('-')?;
            let valid = (1..=10).contains(&key.len())
                && key.starts_with(|c: char| c.is_ascii_uppercase())
                && key
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                && (1..=7).contains(&number.len())
                && number.chars().all(|c| c.is_ascii_digit());
            valid.then(|| format!("{key}-{number}"))
        })
}

/// What is known of one transcript, and up to where.
#[derive(Default)]
pub(super) struct TranscriptScan {
    pub(super) scanner: Scanner,
    /// Where the rows read so far end.
    pub(super) read_to: u64,
    /// The file as it was then.
    pub(super) len: u64,
    pub(super) modified: Option<SystemTime>,
    /// What a later look needs to go on from here, for an agent that `only_adds`.
    pub(super) place: Place,
    /// A read failed. What it missed is not looked for again in this run, and nothing is written
    /// down any more, so the next start reads on from the last good place.
    pub(super) missed_rows: bool,
    /// The place and links last written to the database (stored_scans.rs).
    pub(super) written: Option<(u64, TranscriptLinks)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Place {
    /// A number for the bytes before it, which are others once the rows there were rewritten.
    pub(super) seam: Option<u64>,
    /// The rows the next prompt hangs on unless the chat was rewound: the last one, or that and the
    /// hook rows a resumed Claude wrote after it.
    last_rows: Vec<String>,
    /// The rewind waiting for its next prompt; its rows were left out.
    rewind: Option<SessionChatPendingRewind>,
}

/// Whether the agent only ever adds rows to its transcript. The others write their last rows again,
/// or all of them, so where one of theirs was read to means nothing to a later run.
pub(crate) fn only_adds(agent: SessionChatTranscriptAgent) -> bool {
    matches!(
        agent,
        SessionChatTranscriptAgent::Claude | SessionChatTranscriptAgent::Codex
    )
}

pub(super) fn cache() -> &'static Mutex<LruMap<PathBuf, TranscriptScan>> {
    static CACHE: OnceLock<Mutex<LruMap<PathBuf, TranscriptScan>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruMap::new(CACHE_ENTRIES)))
}

fn read_bytes(file: &File, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0; to.saturating_sub(from) as usize];
    read_exact_at(file, &mut bytes, from)?;
    Ok(bytes)
}

pub(crate) fn seam(file: &File, at: u64) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    hasher.write(&read_bytes(file, at.saturating_sub(SEAM_BYTES), at).ok()?);
    Some(hasher.finish())
}

/// Where the whole rows between `from` and `len` end: a row the agent is still writing is left for
/// the next look.
pub(crate) fn rows_end(file: &File, from: u64, len: u64) -> std::io::Result<u64> {
    let mut look = TAIL_BYTES;
    loop {
        let start = len.saturating_sub(look).max(from);
        let bytes = read_bytes(file, start, len)?;
        let line_end = bytes.iter().rposition(|byte| *byte == b'\n');
        if line_end.is_some() || start == from {
            let end = line_end.map_or(0, |at| at + 1);
            let is_whole = serde_json::from_slice::<serde::de::IgnoredAny>(&bytes[end..]).is_ok();
            return Ok(if is_whole { len } else { start + end as u64 });
        }
        look *= 4;
    }
}

/// The `last_rows` after the rows between `from` and `to`. With those `before` them, `None` when one
/// of the rows took others back.
///
/// CDXC:SessionLinks 2026-12-27 WHY:
/// A rewind leaves no trace of its own: the next prompt hangs off an older row (session_chat_branch.rs). The rows it took back are left out of a full read only, and their links would stay suggested for good now that a start no longer reads everything again.
///
/// CDXC:SessionLinks 2026-12-28 WHY:
/// Non-decoded trailing metadata rows (`system`/`turn_duration`, `progress`, non-hook `attachment`)
/// carry their own `uuid` hanging off the preceding assistant row, while the next turn's `user`
/// prompt hangs off that assistant row. Clearing `last_rows` on `turn_duration` made every normal
/// Claude turn look like a rewind and triggered a 20,000-row full re-scan (W130, Refs #2587). Keep
/// the decoded anchor alongside trailing non-decoded rows that hang off `last_rows` (up to 16);
/// any decoded message (prompt, answer, or compaction) clears `last_rows` so true rewinds are
/// always caught.
fn follow_rows(
    file: &File,
    agent: SessionChatTranscriptAgent,
    from: u64,
    to: u64,
    before: Option<Vec<String>>,
) -> Option<Vec<String>> {
    const MAX_LAST_ROWS: usize = 16;
    let looks_for_rewinds = before.is_some();
    let mut last_rows = before.unwrap_or_default();
    let Some(lineage_of) = session_chat_lineage_extractor(agent) else {
        return Some(last_rows);
    };
    let decode = session_chat_line_decoder(agent);
    for line in read_bytes(file, from, to)
        .ok()?
        .split(|byte| *byte == b'\n')
    {
        let line = String::from_utf8_lossy(line);
        let Some(row) = lineage_of(&line, "") else {
            continue;
        };
        if row.queue.is_some() {
            continue;
        }
        let hangs_on_last = row
            .parent_id
            .as_ref()
            .is_some_and(|parent| last_rows.contains(parent));
        let decoded = decode(&line, "");
        let takes_back = row.leaf_marker.is_some()
            || (!hangs_on_last && transcript_message_is_branch_prompt(decoded.as_ref()));
        if takes_back && looks_for_rewinds {
            return None;
        }
        let preserves_tip = (row.start_hook || (!row.answer && decoded.is_none())) && hangs_on_last;
        if !preserves_tip {
            last_rows.clear();
        }
        // The prompt under a hook row that hangs elsewhere hangs elsewhere too.
        if row.leaf_marker.is_none()
            && (!row.start_hook || hangs_on_last)
            && !last_rows.contains(&row.id)
        {
            if last_rows.len() >= MAX_LAST_ROWS {
                // Keep index 0 (the decoded anchor) and drop the oldest trailing metadata id.
                last_rows.remove(1);
            }
            last_rows.push(row.id);
        }
    }
    Some(last_rows)
}

/// One lock per transcript path so two concurrent passes on the same transcript deduplicate
/// without letting a slow cold scan of one huge transcript stall every other session's link scan.
fn transcript_path_lock(path: &Path) -> std::sync::Arc<Mutex<()>> {
    use std::sync::{Arc, OnceLock, Weak};
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();
    let table = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = table
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.retain(|_, weak| weak.strong_count() > 0);
    if let Some(existing) = guard.get(path).and_then(Weak::upgrade) {
        return existing;
    }
    let lock = Arc::new(Mutex::new(()));
    guard.insert(path.to_path_buf(), Arc::downgrade(&lock));
    lock
}

/// BLOCKING. What the transcript said so far, reading only what was added since the last call, also
/// one of an earlier gxserver run. `None` when it could not be read, or has to be read from its
/// beginning and the pass has used up its `full_reads`.
pub(crate) fn scan_transcript(
    db: &rusqlite::Connection,
    agent: SessionChatTranscriptAgent,
    path: &Path,
    project_id: &str,
    session_id: &str,
    full_reads: &mut usize,
) -> Option<TranscriptLinks> {
    // Two passes can run at once (the minute's and one a client asked for). The second waits on
    // this transcript's lock and finds what the first one read, while other transcripts proceed.
    let path_lock = transcript_path_lock(path);
    let _reading = path_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let metadata = std::fs::metadata(path).ok()?;
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    let lasting = only_adds(agent);
    // A rewind takes rows back, and refuting one brings them back: both read it all again.
    let rewind = session_chat_pending_rewind(path).filter(|_| lasting);
    let mut known = cache().lock().ok()?.remove(path);
    if known.is_none() && lasting {
        known = super::stored_link_scan(db, path);
    }
    let mut known = known.filter(|scan| scan.place.rewind == rewind);
    let unchanged = known
        .as_ref()
        .is_some_and(|scan| scan.len == len && scan.modified == modified);
    if !unchanged {
        let file = File::open(path).ok()?;
        known = known.filter(|scan| {
            scan.read_to <= len && (!lasting || seam(&file, scan.read_to) == scan.place.seam)
        });
        let from = known.as_ref().map_or(0, |scan| scan.read_to);
        let end = rows_end(&file, from, len);
        let read_to = *end.as_ref().unwrap_or(&len);
        let mut taken_back = None;
        if let Some(scan) = known.as_mut().filter(|_| lasting) {
            let last_rows = std::mem::take(&mut scan.place.last_rows);
            match follow_rows(&file, agent, from, read_to, Some(last_rows)) {
                Some(last_rows) => scan.place.last_rows = last_rows,
                None => taken_back = known.take(),
            }
        }
        let mut found_before = None;
        let mut scan = match known {
            Some(scan) => scan,
            None => {
                *full_reads = full_reads.checked_sub(1)?;
                found_before = taken_back;
                let tail = read_to.saturating_sub(TAIL_BYTES);
                TranscriptScan {
                    place: Place {
                        last_rows: follow_rows(&file, agent, tail, read_to, None)
                            .unwrap_or_default(),
                        ..Place::default()
                    },
                    ..TranscriptScan::default()
                }
            }
        };
        let (rows, all_read, rows_begin) =
            read_rows_since(agent, path, read_to, scan.read_to, project_id, session_id);
        // Better the links from before a rewind than none, when the transcript can't be read again.
        if let Some(found) = found_before.filter(|_| !all_read) {
            scan.scanner = found.scanner;
        }
        for message in &rows {
            scan.scanner.scan_message(message);
        }
        scan.missed_rows |= !all_read || end.is_err();
        scan.place.seam = seam(&file, read_to).filter(|_| lasting);
        scan.place.rewind = rewind;
        // The Library takes in what the new rows show, so nobody reads the transcript for it again.
        crate::library::note_new_rows(crate::library::NewRows {
            transcript: path.to_path_buf(),
            from: rows_begin,
            to: read_to,
            all_read: all_read && end.is_ok(),
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            rows,
        });
        (scan.read_to, scan.len, scan.modified) = (read_to, len, modified);
        known = Some(scan);
    }
    let scan = known?;
    let links = scan.scanner.links.clone();
    cache().lock().ok()?.insert(path.to_path_buf(), scan);
    Some(links)
}

/// The rows at or past byte `from`, oldest first, whether every read worked, and where the rows
/// begin: at `from`, or later when there are more than [`MAX_PAGES`] of them.
fn read_rows_since(
    agent: SessionChatTranscriptAgent,
    path: &Path,
    len: u64,
    from: u64,
    project_id: &str,
    session_id: &str,
) -> (Vec<Value>, bool, u64) {
    let mut before = len;
    let mut rows: Vec<Value> = Vec::new();
    if len <= from {
        return (rows, true, from);
    }
    let mut page_rows = if from > 0 {
        // Few rows are shorter than this.
        page_for(len - from, 1_024, LEAST_PAGE).min(FIRST_NEW_ROWS_PAGE)
    } else {
        PAGE_ROWS
    };
    for page_number in 0..MAX_PAGES {
        let Ok(page) = crate::session_chat_history::read_history(
            agent, path, before, page_rows, true, false, project_id, session_id,
        ) else {
            return (rows, false, before);
        };
        let mut older: Vec<Value> = page
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let read = older.len();
        let next = page
            .get("beforeOffset")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        // A file that is gone gives an empty last page, not an error.
        if read == 0 && next >= before && !path.is_file() {
            return (rows, false, before);
        }
        let reached_old_rows = next <= from;
        if from > 0 {
            older.retain(|row| {
                row.get("byteOffset")
                    .and_then(Value::as_u64)
                    .is_none_or(|offset| offset >= from)
            });
        }
        older.extend(rows);
        rows = older;
        if reached_old_rows
            || page.get("hasMore").and_then(Value::as_bool) != Some(true)
            || next >= before
        {
            return (rows, true, from);
        }
        page_rows = if from > 0 {
            // At least twice as many each time: rows far shorter than the newest take few pages too.
            let row_bytes = (before - next) / read.max(1) as u64;
            page_for(next - from, row_bytes, LEAST_PAGE << page_number.min(7))
        } else {
            PAGE_ROWS
        };
        before = next;
    }
    (rows, true, before)
}

/// How many rows of about `row_bytes` are in `bytes`, at least `least` and at most a full page.
fn page_for(bytes: u64, row_bytes: u64, least: usize) -> usize {
    (bytes / row_bytes.max(1) + 1).clamp(least.min(PAGE_ROWS) as u64, PAGE_ROWS as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pass's look at one transcript, with a database that knows nothing.
    fn scan_transcript(
        agent: crate::session_chat::SessionChatTranscriptAgent,
        path: &Path,
        project_id: &str,
        session_id: &str,
    ) -> Option<TranscriptLinks> {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        super::scan_transcript(&db, agent, path, project_id, session_id, &mut 1)
    }

    /// What the links pass offers from a transcript (session_links_sync.rs): only mentions in the
    /// project's own repos.
    fn suggested(text: &str, own_repos: &[String]) -> Vec<String> {
        let mut scanner = Scanner::default();
        scanner.scan_text(text, Writer::Agent);
        scanner
            .links
            .suggestions(own_repos, &[], false)
            .into_iter()
            .map(|link| link.key())
            .collect()
    }

    #[test]
    fn a_foreign_repo_url_in_the_transcript_is_not_suggested() {
        let text = "Read https://github.com/joeblau/voice/pull/118 for the turn orchestrator, \
                    then fix https://github.com/maddada/Ghostex/issues/283 here.";
        let own = vec!["maddada/ghostex".to_string()];
        assert_eq!(suggested(text, &own), vec!["issue:maddada/ghostex#283"]);
        // The fork's upstream counts as the project's own repo.
        let fork = vec!["me/ghostex".to_string(), "maddada/ghostex".to_string()];
        assert_eq!(suggested(text, &fork), vec!["issue:maddada/ghostex#283"]);
        // A project with no GitHub remote is offered nothing from GitHub.
        assert!(suggested(text, &[]).is_empty());
        // Linear tickets keep working as before.
        assert!(SessionLinkRef::Linear {
            identifier: "GHX-7".to_string()
        }
        .in_repos(&[]));
    }

    fn claude_row(kind: &str, content: Value, extra: Value) -> String {
        let mut row = serde_json::json!({
            "type": kind,
            "uuid": format!("{kind}-{}", content.to_string().len()),
            "timestamp": "2026-10-27T10:00:00.000Z",
            "message": { "role": kind, "content": content },
        });
        if let (Some(row), Some(extra)) = (row.as_object_mut(), extra.as_object()) {
            row.extend(extra.clone());
        }
        row.to_string()
    }

    /// The Library reads on where the pass stopped, so what it left out has to be known.
    #[test]
    fn a_very_long_chat_says_how_far_back_it_was_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("transcript.jsonl");
        let read = |rows: usize| {
            let text: String = (0..rows)
                .map(|at| {
                    let extra = serde_json::json!({ "uuid": format!("u{at}") });
                    claude_row("assistant", serde_json::json!("ok"), extra) + "\n"
                })
                .collect();
            std::fs::write(&path, &text).expect("write transcript");
            let agent = crate::session_chat::SessionChatTranscriptAgent::Claude;
            read_rows_since(agent, &path, text.len() as u64, 0, "P1", "S1")
        };
        let (_, all_read, begin) = read(10);
        assert_eq!((all_read, begin), (true, 0));
        let (_, all_read, begin) = read(MAX_PAGES * PAGE_ROWS + 50);
        assert!(all_read && begin > 0);
    }

    /// What a Claude transcript links and suggests (Linear), read the way the links pass reads it.
    fn linear_mentions_of(rows: &[String]) -> (Vec<String>, Vec<String>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("transcript.jsonl");
        std::fs::write(&path, rows.join("\n") + "\n").expect("write transcript");
        let links = scan_transcript(
            crate::session_chat::SessionChatTranscriptAgent::Claude,
            &path,
            "P1",
            "S1",
        )
        .expect("scan");
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        let suggested = links
            .suggestions(&[], &["SPX".to_string()], false)
            .iter()
            .filter_map(|link| match link {
                SessionLinkRef::Linear { identifier } => Some(identifier.clone()),
                SessionLinkRef::Github { .. }
                | SessionLinkRef::Jira { .. }
                | SessionLinkRef::Gitlab { .. } => None,
            })
            .collect();
        (sorted(links.linear_mentions), sorted(suggested))
    }

    /// CDXC:SessionLinks 2026-10-27: only the user's own words link a Linear ticket; an agent's
    /// words suggest it; machine text does neither.
    #[test]
    fn only_the_users_own_words_link_a_linear_ticket() {
        let none = Value::Null;
        let rows = vec![
            // Another agent's report, pasted in by Ghostex with its sender block below it.
            claude_row(
                "user",
                Value::String(
                    "<pasted_content id=\"ab12\">\nGhostex thread report: finished its turn. Its final message:\n\n\
                     - **Linear chips:** the user's sleeping ShortPoint sessions show them (SPX-13211, SPX-12965, SPX-12599).\n\n\
                     Message from another agent\nAgent: claude\nSession: Linear chips\nSession ID: G6o7z\n\
                     Agent ID: claude\nAgent Session ID: abc\nReply to: S90:P3lv0:G6o7z\n</pasted_content id=\"ab12\">"
                        .to_string(),
                ),
                none.clone(),
            ),
            // A tool call and its result that name a ticket (a session list, a file).
            claude_row(
                "assistant",
                serde_json::json!([{ "type": "tool_use", "id": "t1", "name": "Bash",
                    "input": { "command": "ghostex list-sessions | grep SPX-901" } }]),
                none.clone(),
            ),
            claude_row(
                "user",
                serde_json::json!([{ "type": "tool_result", "tool_use_id": "t1",
                    "content": "S90:P3lv0:G6o7z\tClaude (cloud)\tidle\tGhostex\tSPX-902" }]),
                none.clone(),
            ),
            // The agent's own reply repeating what it read.
            claude_row(
                "assistant",
                serde_json::json!([{ "type": "text", "text": "Your SPX-903 session started fine." }]),
                none.clone(),
            ),
            // The user's own words, with a reminder, a log and a quote around them.
            claude_row(
                "user",
                serde_json::json!([
                    { "type": "text", "text": "work on SPX-123 and https://linear.app/acme/issue/SPX-124/title\n\
                        > the report said SPX-904\n```\nERROR in SPX-905 build\n```" },
                    { "type": "text", "text": "<system-reminder>The task list mentions SPX-906.</system-reminder>" },
                ]),
                none.clone(),
            ),
            // Claude's summary of the conversation after a compaction.
            claude_row(
                "user",
                Value::String(
                    "This session is being continued from a previous conversation. Your SPX-907 session...".to_string(),
                ),
                serde_json::json!({ "isCompactSummary": true }),
            ),
        ];
        let (linked, suggested) = linear_mentions_of(&rows);
        assert_eq!(linked, vec!["SPX-123", "SPX-124"]);
        // Only the agent's own reply; not the report, the tool call, the tool's output, the
        // quoted line, the log, the reminder or the compaction summary.
        assert_eq!(suggested, vec!["SPX-903"]);
    }

    #[test]
    fn a_ticket_only_an_agent_named_is_suggested_not_linked() {
        let mut scanner = Scanner::default();
        scanner.scan_text(
            "Your SPX-123 session and GHX-9 are ready; also OTHER-4.",
            Writer::Agent,
        );
        scanner.scan_text("ok, work on GHX-9", Writer::User);
        let teams = vec!["SPX".to_string(), "GHX".to_string()];
        let keys = |links: Vec<SessionLinkRef>| -> Vec<String> {
            links.iter().map(SessionLinkRef::key).collect()
        };
        // GHX-9 the user wrote too, so it links instead; OTHER is not a team of the key.
        assert_eq!(scanner.links.linear_mentions, vec!["GHX-9"]);
        assert_eq!(
            keys(scanner.links.suggestions(&[], &teams, false)),
            vec!["linear:SPX-123"]
        );
    }

    /// CDXC:SessionLinks 2026-10-27 (Q668): another agent's message, a thread report or a
    /// forwarded brief suggests nothing; the agent's own reply and the user's GitHub URL do.
    #[test]
    fn only_the_sessions_own_agent_and_the_user_suggest() {
        let footer = "\n\nMessage from another agent\nAgent: claude\nSession: Thread\n\
                      Session ID: G1\nAgent ID: claude\nAgent Session ID: a\nReply to: S9:P1:G1";
        let rows = [
            // A thread's report and a brief from the orchestrator, both with sender blocks.
            claude_row(
                "user",
                Value::String(format!(
                    "Ghostex thread report: finished its turn. Its final message:\n\n\
                     Fixed SPX-701, see https://github.com/maddada/ghostex/pull/701{footer}"
                )),
                Value::Null,
            ),
            claude_row(
                "user",
                Value::String(format!(
                    "Task: fix SPX-702 (https://github.com/maddada/ghostex/issues/702){footer}"
                )),
                Value::Null,
            ),
            // Another Claude session's message.
            claude_row(
                "user",
                Value::String(
                    "<cross-session-message from=\"S9:P1:G2\">SPX-703 and \
                     https://github.com/maddada/ghostex/pull/703</cross-session-message>"
                        .to_string(),
                ),
                serde_json::json!({ "isMeta": true }),
            ),
            claude_row(
                "assistant",
                serde_json::json!([{ "type": "text", "text":
                    "I opened https://github.com/maddada/ghostex/pull/704 for SPX-704." }]),
                Value::Null,
            ),
            claude_row(
                "user",
                Value::String(
                    "please also look at https://github.com/maddada/ghostex/issues/705".to_string(),
                ),
                Value::Null,
            ),
        ];
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("transcript.jsonl");
        std::fs::write(&path, rows.join("\n") + "\n").expect("write transcript");
        let links = scan_transcript(
            crate::session_chat::SessionChatTranscriptAgent::Claude,
            &path,
            "P1",
            "S1",
        )
        .expect("scan");
        let own = vec!["maddada/ghostex".to_string()];
        let suggested: Vec<String> = links
            .suggestions(&own, &["SPX".to_string()], false)
            .iter()
            .map(SessionLinkRef::key)
            .collect();
        assert_eq!(
            suggested,
            vec![
                "pr:maddada/ghostex#704",
                "linear:SPX-704",
                "issue:maddada/ghostex#705"
            ]
        );
        assert!(links.linear_mentions.is_empty());
        // An orchestrator's own reply suggests nothing; the URL the user wrote still does (Q683).
        let orchestrator: Vec<String> = links
            .suggestions(&own, &["SPX".to_string()], true)
            .iter()
            .map(SessionLinkRef::key)
            .collect();
        assert_eq!(orchestrator, vec!["issue:maddada/ghostex#705"]);
    }

    #[test]
    fn own_words_drops_quotes_fences_and_harness_spans() {
        let text = "keep GHX-1\n> quoted GHX-2\n~~~\nGHX-3\n~~~\nkeep GHX-4 <system-reminder>GHX-5</system-reminder> after";
        let words = own_words(text);
        assert!(words.contains("GHX-1") && words.contains("GHX-4") && words.contains("after"));
        for dropped in ["GHX-2", "GHX-3", "GHX-5"] {
            assert!(!words.contains(dropped), "{dropped} in {words:?}");
        }
        // An agent's message with its sender block first (transcripts before 2026-10-05).
        assert!(is_agent_message(
            "Message from another agent\nAgent: codex\nReply to: S1:P1:S2\n\nSee SPX-1."
        ));
        assert!(!is_agent_message("Please look at SPX-1 for me"));
        assert!(is_harness_text("<system-reminder>SPX-1</system-reminder>"));
    }

    /// A transcript that grew is read from where the last read stopped, a small page at a time,
    /// and finds what a fresh read of the whole file finds.
    #[test]
    fn a_grown_transcript_read_from_its_last_offset_finds_what_a_full_read_finds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("transcript.jsonl");
        let user = |n: usize, text: &str| {
            claude_row(
                "user",
                Value::String(format!("{text} ({n})")),
                serde_json::json!({ "uuid": format!("u-{n}") }),
            )
        };
        let mut rows: Vec<String> = (0..30).map(|n| user(n, "nothing to see")).collect();
        rows.push(user(
            30,
            "please fix https://github.com/maddada/ghostex/issues/101",
        ));
        std::fs::write(&path, rows.join("\n") + "\n").expect("write");
        let agent = crate::session_chat::SessionChatTranscriptAgent::Claude;
        let keys = |links: &TranscriptLinks| {
            let mut keys: Vec<String> = links
                .suggestions(&["maddada/ghostex".to_string()], &[], false)
                .iter()
                .map(SessionLinkRef::key)
                .collect();
            keys.sort();
            keys
        };
        let first = scan_transcript(agent, &path, "P1", "S1").expect("first scan");
        // A few new rows, then a gap longer than one small page.
        for (count, start) in [(3, 31), (70, 34)] {
            for n in start..start + count {
                let text = if n % 23 == 0 {
                    format!("and https://github.com/maddada/ghostex/pull/{n}")
                } else {
                    "more of the same".to_string()
                };
                rows.push(user(n, &text));
            }
            std::fs::write(&path, rows.join("\n") + "\n").expect("append");
            let grown = scan_transcript(agent, &path, "P1", "S1").expect("incremental scan");
            cache().lock().unwrap().remove(&path);
            let whole = scan_transcript(agent, &path, "P1", "S1").expect("full scan");
            assert_eq!(keys(&grown), keys(&whole));
        }
        assert!(
            keys(&first).len() < keys(&scan_transcript(agent, &path, "P1", "S1").unwrap()).len()
        );
    }

    #[test]
    fn turn_duration_keeps_incremental_scan_while_real_rewind_still_rescans() {
        use std::io::Write;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("turn-duration.jsonl");
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let agent = crate::session_chat::SessionChatTranscriptAgent::Claude;
        let own = vec!["maddada/ghostex".to_string()];
        let keys = |links: &TranscriptLinks| {
            let mut out: Vec<String> = links
                .suggestions(&own, &[], false)
                .iter()
                .map(SessionLinkRef::key)
                .collect();
            out.sort();
            out
        };

        // Turn 1 ends with a `system` `turn_duration` row hanging off `a1`.
        let turn1 = format!(
            "{}\n{}\n{}\n",
            claude_row(
                "user",
                Value::String("check https://github.com/maddada/ghostex/issues/10".to_string()),
                serde_json::json!({ "uuid": "u1", "parentUuid": null }),
            ),
            claude_row(
                "assistant",
                serde_json::json!([{ "type": "text", "text": "Done." }]),
                serde_json::json!({ "uuid": "a1", "parentUuid": "u1" }),
            ),
            serde_json::json!({
                "type": "system",
                "subtype": "turn_duration",
                "uuid": "td1",
                "parentUuid": "a1",
                "timestamp": "2026-10-27T10:00:05.000Z",
                "durationMs": 500
            }),
        );
        std::fs::write(&path, &turn1).unwrap();
        let mut full_reads = 1usize;
        let links1 = super::scan_transcript(&db, agent, &path, "P1", "S1", &mut full_reads)
            .expect("initial scan");
        assert_eq!(full_reads, 0);
        assert_eq!(keys(&links1), vec!["issue:maddada/ghostex#10"]);

        // Turn 2's user prompt hangs off `a1` (past `td1`): must NOT trigger a full re-scan,
        // proven by passing `full_reads = 0`!
        let turn2 = format!(
            "{}\n{}\n{}\n",
            claude_row(
                "user",
                Value::String("also https://github.com/maddada/ghostex/issues/20".to_string()),
                serde_json::json!({ "uuid": "u2", "parentUuid": "a1" }),
            ),
            claude_row(
                "assistant",
                serde_json::json!([{ "type": "text", "text": "On it." }]),
                serde_json::json!({ "uuid": "a2", "parentUuid": "u2" }),
            ),
            serde_json::json!({
                "type": "system",
                "subtype": "turn_duration",
                "uuid": "td2",
                "parentUuid": "a2",
                "timestamp": "2026-10-27T10:01:05.000Z",
                "durationMs": 600
            }),
        );
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(turn2.as_bytes()).unwrap();
        }
        let mut zero_budget = 0usize;
        let links2 = super::scan_transcript(&db, agent, &path, "P1", "S1", &mut zero_budget)
            .expect("turn_duration must not force a full rescan");
        assert_eq!(
            keys(&links2),
            vec!["issue:maddada/ghostex#10", "issue:maddada/ghostex#20"]
        );

        // Real rewind: a new prompt hangs off `a1` AFTER decoded `u2`/`a2` were written.
        // With `full_reads = 0` it must decline (`None`), and with `full_reads = 1` it rescans
        // and drops retracted #20 while keeping #10 and adding #30.
        let rewound = format!(
            "{}\n",
            claude_row(
                "user",
                Value::String("rewind to https://github.com/maddada/ghostex/issues/30".to_string()),
                serde_json::json!({ "uuid": "u2-rewound", "parentUuid": "a1" }),
            ),
        );
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(rewound.as_bytes()).unwrap();
        }
        let mut zero_budget = 0usize;
        assert!(
            super::scan_transcript(&db, agent, &path, "P1", "S1", &mut zero_budget).is_none(),
            "real rewind must trigger a full rescan"
        );
        let mut one_budget = 1usize;
        let links3 = super::scan_transcript(&db, agent, &path, "P1", "S1", &mut one_budget)
            .expect("full rescan after rewind");
        assert_eq!(one_budget, 0);
        assert_eq!(
            keys(&links3),
            vec!["issue:maddada/ghostex#10", "issue:maddada/ghostex#30"]
        );
    }
}
