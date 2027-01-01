//! Whether a message a coordinator handed to one of its threads reached it: the text helpers the
//! CLI and the supervisor share, and the supervisor's transcript check.

use std::fs::File;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::session_chat::{
    read_exact_at, read_incremental_transcript_messages, read_transcript_file_version,
    session_chat_line_decoder, SessionChatBlock, SessionChatIncrementalState, SessionChatMessage,
    SessionChatRole, SessionChatSource, SessionChatTranscriptAgent, TranscriptFileVersion,
};
use crate::session_chat_tail::{find_last_complete_line_end, SessionChatTailPage};

/// The start of a pending message kept on the thread: enough for the needle and for the excerpt
/// an "undelivered" report quotes.
pub const COORDINATOR_PENDING_MESSAGE_MAX_CHARS: usize = 300;
/// A thread's transcript is written on gxserver's own machine, so only the gap between taking
/// the send time and the agent writing its row needs covering.
const DELIVERY_CLOCK_SLACK_MS: i64 = 5_000;
/// Transcript rows read per page, and the most pages one initial check reads back to the send.
const DELIVERY_PAGE_ROWS: usize = 100;
const DELIVERY_MAX_PAGES: usize = 20;
/// Bytes compared before `checked_offset` to detect an in-place rewrite.
const CURSOR_FINGERPRINT_BYTES: u64 = 64;

pub use ghostex_gx_protocol::agent_message_delivery::{delivery_needles, normalize_delivery_text};

/// The pending message a thread keeps for a message with no text (images only): what an
/// "undelivered" report quotes. It is never matched as text (`pending_message_needles`).
///
/// CDXC:Coordinators 2026-11-13 DECISION:
/// GitHub #554 ("An image-only message to a done thread gets no delivery watch"): the watch found
/// a message by its text, so a message of only images got none, and a reply to it too fast for a
/// supervisor tick was not reported. The user picked "Build the 2 left now". Agents record such a
/// message differently (Claude writes a user row with an image, Codex writes no user row at all),
/// so it is found by time instead (`transcript_records_images_only_message`): a user row with an
/// image from the send on, or any row the agent itself wrote after the send. The thread was done
/// (idle) when the message reopened it, so a row after the send is that message's turn.
pub const IMAGES_ONLY_PENDING_MESSAGE: &str = "(images only)";

/// The needles of a thread's pending message: none for an images-only one.
pub fn pending_message_needles(excerpt: &str) -> Vec<String> {
    if excerpt == IMAGES_ONLY_PENDING_MESSAGE {
        return Vec::new();
    }
    delivery_needles(excerpt)
}

/// Whether normalized transcript text carries every needle of a message.
pub fn holds_message(normalized_text: &str, needles: &[String]) -> bool {
    !needles.is_empty()
        && needles
            .iter()
            .all(|needle| normalized_text.contains(needle.as_str()))
}

/// The start of a message as the thread record keeps it: one line, bounded.
pub fn pending_message_excerpt(body: &str) -> String {
    body.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(COORDINATOR_PENDING_MESSAGE_MAX_CHARS)
        .collect()
}

/// Monotonic forward scan progress for one watched delivery against a recipient transcript file.
///
/// After the initial bounded backward check, subsequent ticks either short-circuit on an unchanged
/// `(identity, size, mtime_ms, ctime_ms)` with zero reads, or scan only newly appended bytes from
/// `checked_offset` forward instead of re-reading up to 20 pages backward every 4 seconds.
#[derive(Debug, Clone, Default)]
pub struct DeliveryScanCursor {
    initialized: bool,
    path: PathBuf,
    identity: String,
    /// Byte offset up to which complete `\n`-terminated lines have been inspected.
    checked_offset: u64,
    /// Last verified file version when `checked_offset` was confirmed; matching it skips opening
    /// the transcript altogether.
    last_size: u64,
    last_mtime_ms: i128,
    last_ctime_ms: i128,
    /// Up to `CURSOR_FINGERPRINT_BYTES` bytes ending at `checked_offset`, to detect in-place
    /// rewrites without shrinking the file.
    tail_fingerprint: Vec<u8>,
}

impl DeliveryScanCursor {
    fn is_unchanged(&self, path: &Path, version: &TranscriptFileVersion) -> bool {
        self.initialized
            && self.path == path
            && self.identity == version.identity
            && self.checked_offset <= version.size
            && self.last_size == version.size
            && self.last_mtime_ms == version.mtime_ms
            && self.last_ctime_ms == version.ctime_ms
    }

    fn can_continue_forward(
        &self,
        path: &Path,
        version: &TranscriptFileVersion,
        file: &File,
    ) -> bool {
        if !self.initialized
            || self.path != path
            || self.identity != version.identity
            || self.checked_offset > version.size
        {
            return false;
        }
        if self.checked_offset == 0 {
            return self.tail_fingerprint.is_empty();
        }
        read_tail_fingerprint(file, self.checked_offset)
            .is_ok_and(|bytes| bytes == self.tail_fingerprint)
    }

    fn record(
        &mut self,
        path: &Path,
        identity: &str,
        checked_offset: u64,
        last_version: Option<&TranscriptFileVersion>,
        tail_fingerprint: Vec<u8>,
    ) {
        self.initialized = true;
        self.path = path.to_path_buf();
        self.identity = identity.to_string();
        self.checked_offset = checked_offset;
        match last_version {
            Some(version) => {
                self.last_size = version.size;
                self.last_mtime_ms = version.mtime_ms;
                self.last_ctime_ms = version.ctime_ms;
            }
            None => {
                self.last_size = checked_offset;
                self.last_mtime_ms = 0;
                self.last_ctime_ms = 0;
            }
        }
        self.tail_fingerprint = tail_fingerprint;
    }
}

fn read_tail_fingerprint(file: &File, offset: u64) -> std::io::Result<Vec<u8>> {
    if offset == 0 {
        return Ok(Vec::new());
    }
    let start = offset.saturating_sub(CURSOR_FINGERPRINT_BYTES);
    let len = (offset - start) as usize;
    let mut bytes = vec![0u8; len];
    read_exact_at(file, &mut bytes, start)?;
    Ok(bytes)
}

/// One pending send checked in a grouped recipient batch (`transcript_records_messages_batch`).
pub struct PendingDeliveryCheck<'a> {
    pub needles: &'a [String],
    pub since_ms: i64,
    pub cursor: &'a mut DeliveryScanCursor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SingleQueryKey {
    Text { since_ms: i64, needles: Vec<String> },
    ImagesOnly { since_ms: i64 },
}

/// A thread's transcript file as `resolve_thread_transcript` found it, kept between calls with the
/// conversation (`agentSessionId`, `agentSessionPath`) it was found for, plus the forward scan
/// cursor for the last single-message delivery query on this path.
///
/// CDXC:LeadLinks 2026-11-26 FIX:
/// GitHub #755 and #713: after a clear, a linked worker never reported to its lead again. The
/// cached file was looked up again only once it was gone, and a cleared conversation's file stays
/// on disk, so the lead's watcher kept reading the old conversation and never found its message
/// in it (`reportOwed` stayed on). The file is now looked up again whenever the session names
/// another conversation, so a link made before the new conversation shows up, or one kept across
/// a clear, follows the session into it.
#[derive(Debug, Clone, Default)]
pub struct ThreadTranscriptPath {
    file: Option<PathBuf>,
    conversation: Option<(Option<String>, Option<String>)>,
    last_query: Option<(SingleQueryKey, DeliveryScanCursor)>,
    /// The last look for one message ended at its page limit, before it was back at the send.
    ended_early: bool,
}

impl ThreadTranscriptPath {
    /// Whether the last `Some(false)` for one message only means "not in the newest rows".
    pub(crate) fn ended_early(&self) -> bool {
        self.ended_early
    }

    /// The transcript file found by the last `resolve_thread_transcript`, when there is one.
    pub fn file(&self) -> Option<&std::path::Path> {
        self.file.as_deref()
    }
}

/// BLOCKING (transcript path resolution). The thread's transcript agent, with `cache` holding its
/// transcript file when one is on disk; the file is looked up again when it is gone or the session
/// names another conversation.
pub fn resolve_thread_transcript(
    session: &Value,
    cache: &mut ThreadTranscriptPath,
) -> Option<SessionChatTranscriptAgent> {
    resolve_thread_transcript_with(session, cache, true)
}

/// [`resolve_thread_transcript`] without asking OpenCode's service over HTTP: reads only mirror
/// files already written on disk.
pub fn resolve_thread_transcript_local(
    session: &Value,
    cache: &mut ThreadTranscriptPath,
) -> Option<SessionChatTranscriptAgent> {
    resolve_thread_transcript_with(session, cache, false)
}

fn resolve_thread_transcript_with(
    session: &Value,
    cache: &mut ThreadTranscriptPath,
    refresh_opencode: bool,
) -> Option<SessionChatTranscriptAgent> {
    let agent = crate::session_chat_follower::session_chat_agent_for_session(session)?;
    let transcript_agent =
        crate::session_chat::resolve_session_chat_transcript_agent(Some(agent.as_str()))?;
    let runtime = |key: &str| {
        session
            .pointer(&format!("/runtimeSettings/{key}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let conversation = (runtime("agentSessionId"), runtime("agentSessionPath"));
    let current = cache.conversation.as_ref() == Some(&conversation)
        && cache.file.as_ref().is_some_and(|path| path.is_file());
    if !current {
        cache.file = if refresh_opencode {
            crate::session_chat_paths::resolve_session_chat_transcript_path(
                transcript_agent,
                conversation.0.as_deref(),
                conversation.1.as_deref(),
            )
        } else {
            crate::session_chat_paths::resolve_session_chat_transcript_path_local(
                transcript_agent,
                conversation.0.as_deref(),
                conversation.1.as_deref(),
            )
        };
        cache.conversation = Some(conversation);
        cache.last_query = None;
    }
    Some(transcript_agent)
}

/// BLOCKING (transcript path resolution and an incremental or initial bounded tail read).
/// `Some(true)` when the thread's transcript records a user turn sent at or after `since_ms` that
/// carries `needles`, `Some(false)` when it was read and does not, `None` when there is no
/// transcript to read yet. `path` caches the resolved file and forward progress cursor between
/// checks.
#[track_caller]
pub fn transcript_records_message(
    session: &Value,
    needles: &[String],
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
) -> Option<bool> {
    transcript_records_message_with(session, needles, since_ms, path, true)
}

/// [`transcript_records_message`] without asking OpenCode's service over HTTP.
#[track_caller]
pub fn transcript_records_message_local(
    session: &Value,
    needles: &[String],
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
) -> Option<bool> {
    transcript_records_message_with(session, needles, since_ms, path, false)
}

#[track_caller]
fn transcript_records_message_with(
    session: &Value,
    needles: &[String],
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
    refresh_opencode: bool,
) -> Option<bool> {
    if needles.is_empty() {
        return None;
    }
    let query = SingleQueryKey::Text {
        since_ms,
        needles: needles.to_vec(),
    };
    let mut cursor = match path.last_query.take() {
        Some((prev_query, cursor)) if prev_query == query => cursor,
        _ => DeliveryScanCursor::default(),
    };
    let earliest = since_ms - DELIVERY_CLOCK_SLACK_MS;
    let found = transcript_has_row_incremental(
        session,
        since_ms,
        path,
        &mut cursor,
        refresh_opencode,
        |message| records_message(message, needles, earliest),
    );
    if found == Some(false) {
        path.last_query = Some((query, cursor));
    }
    found
}

/// BLOCKING, as `transcript_records_message`, for a message of only images sent at `since_ms`:
/// `Some(true)` once the transcript has a user row with an image from the send on, or a row the
/// agent wrote after it (see `IMAGES_ONLY_PENDING_MESSAGE`).
#[track_caller]
pub fn transcript_records_images_only_message(
    session: &Value,
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
) -> Option<bool> {
    transcript_records_images_only_message_with(session, since_ms, path, true)
}

/// [`transcript_records_images_only_message`] without asking OpenCode's service over HTTP.
#[track_caller]
pub fn transcript_records_images_only_message_local(
    session: &Value,
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
) -> Option<bool> {
    transcript_records_images_only_message_with(session, since_ms, path, false)
}

#[track_caller]
fn transcript_records_images_only_message_with(
    session: &Value,
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
    refresh_opencode: bool,
) -> Option<bool> {
    let query = SingleQueryKey::ImagesOnly { since_ms };
    let mut cursor = match path.last_query.take() {
        Some((prev_query, cursor)) if prev_query == query => cursor,
        _ => DeliveryScanCursor::default(),
    };
    let earliest = since_ms - DELIVERY_CLOCK_SLACK_MS;
    let found = transcript_has_row_incremental(
        session,
        since_ms,
        path,
        &mut cursor,
        refresh_opencode,
        |message| records_images_only_message(message, since_ms, earliest),
    );
    if found == Some(false) {
        path.last_query = Some((query, cursor));
    }
    found
}

/// Agents whose transcripts form a branching tree (rewound/superseded prompts stay in the JSONL
/// file and are filtered out only by the branch-aware tail reader). Positive forward incremental
/// matches for these agents must be confirmed by one bounded backward `read_session_chat_tail_page`
/// check so a prompt appended and superseded between ticks cannot settle as delivered.
fn is_tree_transcript_agent(agent: SessionChatTranscriptAgent) -> bool {
    crate::session_chat::session_chat_lineage_extractor(agent).is_some()
        || matches!(
            agent,
            SessionChatTranscriptAgent::Pi | SessionChatTranscriptAgent::CommandCode
        )
}

/// BLOCKING. Checks all pending text deliveries targeting one recipient `session` in a single
/// transcript pass (at most one forward read for initialized cursors plus one bounded backward
/// walk for newly tracked/reset cursors).
///
/// Returns `None` when the recipient has no transcript file on disk yet; otherwise returns a
/// `Vec<bool>` aligned with `checks`, advancing each unmatched check's forward cursor.
#[track_caller]
pub fn transcript_records_messages_batch(
    session: &Value,
    path: &mut ThreadTranscriptPath,
    checks: &mut [PendingDeliveryCheck<'_>],
) -> Option<Vec<bool>> {
    transcript_records_messages_batch_with(session, path, checks, true)
}

#[track_caller]
fn transcript_records_messages_batch_with(
    session: &Value,
    path: &mut ThreadTranscriptPath,
    checks: &mut [PendingDeliveryCheck<'_>],
    refresh_opencode: bool,
) -> Option<Vec<bool>> {
    if checks.is_empty() {
        return Some(Vec::new());
    }
    let transcript_agent = resolve_thread_transcript_with(session, path, refresh_opencode)?;
    let file_path = path.file()?.to_path_buf();
    if refresh_opencode && transcript_agent == SessionChatTranscriptAgent::OpenCode {
        crate::session_chat_opencode::refresh_for_path(&file_path);
    }
    let version = read_transcript_file_version(&file_path).ok()?;

    let mut results = vec![false; checks.len()];
    let mut forward_indices: Vec<usize> = Vec::new();
    let mut backward_indices: Vec<usize> = Vec::new();
    let mut open_file: Option<File> = None;

    for (idx, check) in checks.iter_mut().enumerate() {
        if check.needles.is_empty() {
            continue;
        }
        if check.cursor.is_unchanged(&file_path, &version) {
            continue;
        }
        if check.cursor.initialized
            && check.cursor.path == file_path
            && check.cursor.identity == version.identity
            && check.cursor.checked_offset <= version.size
        {
            if open_file.is_none() {
                open_file = Some(File::open(&file_path).ok()?);
            }
            if let Some(file) = open_file.as_ref() {
                if check
                    .cursor
                    .can_continue_forward(&file_path, &version, file)
                {
                    if check.cursor.checked_offset == version.size {
                        // Metadata changed without new bytes and tail bytes match; refresh stamp.
                        check.cursor.last_size = version.size;
                        check.cursor.last_mtime_ms = version.mtime_ms;
                        check.cursor.last_ctime_ms = version.ctime_ms;
                    } else {
                        forward_indices.push(idx);
                    }
                    continue;
                }
            }
        }
        backward_indices.push(idx);
    }

    let tree_agent = is_tree_transcript_agent(transcript_agent);
    let mut ran_forward = false;

    // One forward incremental scan serves every initialized send whose file grew.
    if !forward_indices.is_empty() {
        ran_forward = true;
        let min_offset = forward_indices
            .iter()
            .map(|&idx| checks[idx].cursor.checked_offset)
            .min()
            .unwrap_or(0);
        let mut state = SessionChatIncrementalState::starting_at(min_offset);
        let decode = session_chat_line_decoder(transcript_agent);
        let mut forward_confirm: Vec<usize> = Vec::new();
        let mut observe = |batch: Vec<SessionChatMessage>| {
            for message in &batch {
                let offset = message.byte_offset.unwrap_or(u64::MAX);
                for &idx in &forward_indices {
                    if results[idx] || offset < checks[idx].cursor.checked_offset {
                        continue;
                    }
                    let earliest = checks[idx].since_ms - DELIVERY_CLOCK_SLACK_MS;
                    if records_message(message, checks[idx].needles, earliest) {
                        results[idx] = true;
                        if tree_agent {
                            forward_confirm.push(idx);
                        }
                    }
                }
            }
        };
        let tail_batch = read_incremental_transcript_messages(
            &file_path,
            &mut state,
            decode,
            Some(&mut observe),
            None,
            None,
            None,
        )
        .ok()?;
        observe(tail_batch);

        let new_checked_offset = state.resume_offset();
        let file = match open_file.as_ref() {
            Some(file) => file,
            None => open_file.insert(File::open(&file_path).ok()?),
        };
        if let Ok(fingerprint) = read_tail_fingerprint(file, new_checked_offset) {
            let post_version = read_transcript_file_version(&file_path)
                .ok()
                .filter(|post| post.identity == version.identity && post.size == state.offset);
            for &idx in &forward_indices {
                if !results[idx] {
                    checks[idx].cursor.record(
                        &file_path,
                        &version.identity,
                        new_checked_offset,
                        post_version.as_ref(),
                        fingerprint.clone(),
                    );
                }
            }
        }
        // On tree transcripts, confirm tentative forward matches via the branch-aware backward
        // walk below so superseded/rewound prompts are never reported as delivered.
        for idx in forward_confirm {
            results[idx] = false;
            backward_indices.push(idx);
        }
    }

    // One bounded backward walk serves every uninitialized/reset send and any tentative tree-agent
    // forward match for this recipient.
    if !backward_indices.is_empty() {
        let backward_version = if ran_forward {
            read_transcript_file_version(&file_path).ok()?
        } else {
            version.clone()
        };
        if ran_forward && backward_version.identity != version.identity {
            open_file = Some(File::open(&file_path).ok()?);
        }
        let file = match open_file.as_ref() {
            Some(file) => file,
            None => open_file.insert(File::open(&file_path).ok()?),
        };
        let consumed_before = find_last_complete_line_end(file, backward_version.size).ok()?;
        let fp_before = read_tail_fingerprint(file, consumed_before).ok()?;
        let mut before_offset = None;
        // CDXC:Coordinators 2026-10-04 WHY: a thread that took a follow-up and then worked a long
        // turn has dozens of rows after it; reading only the newest rows reported a delivered
        // message as lost, so the initial check pages back until it reaches rows older than the
        // send, then hands off to the forward cursor above.
        for _ in 0..DELIVERY_MAX_PAGES {
            let page = crate::session_chat_tail::read_session_chat_tail_page_local(
                transcript_agent,
                &file_path,
                DELIVERY_PAGE_ROWS,
                before_offset,
            )
            .ok()?;
            let SessionChatTailPage::Page {
                messages,
                has_more,
                before_offset: older,
                ..
            } = &*page
            else {
                return None;
            };
            for &idx in &backward_indices {
                if results[idx] {
                    continue;
                }
                let earliest = checks[idx].since_ms - DELIVERY_CLOCK_SLACK_MS;
                if messages
                    .iter()
                    .any(|message| records_message(message, checks[idx].needles, earliest))
                {
                    results[idx] = true;
                }
            }
            let oldest_ts = messages.first().and_then(|message| message.timestamp);
            let all_done = backward_indices.iter().all(|&idx| {
                results[idx]
                    || oldest_ts
                        .is_some_and(|ts| ts < checks[idx].since_ms - DELIVERY_CLOCK_SLACK_MS)
            });
            if all_done || !*has_more || before_offset == Some(*older) {
                break;
            }
            before_offset = Some(*older);
        }
        let unchanged = read_transcript_file_version(&file_path)
            .ok()
            .filter(|after| after == &backward_version);
        for &idx in &backward_indices {
            if !results[idx] {
                checks[idx].cursor.record(
                    &file_path,
                    &backward_version.identity,
                    consumed_before,
                    unchanged.as_ref(),
                    fp_before.clone(),
                );
            }
        }
    }

    Some(results)
}

/// BLOCKING. Single-query incremental + initial-backward check used by
/// `transcript_records_message` and `transcript_records_images_only_message`.
#[track_caller]
fn transcript_has_row_incremental(
    session: &Value,
    since_ms: i64,
    path: &mut ThreadTranscriptPath,
    cursor: &mut DeliveryScanCursor,
    refresh_opencode: bool,
    matches: impl Fn(&SessionChatMessage) -> bool,
) -> Option<bool> {
    let transcript_agent = resolve_thread_transcript_with(session, path, refresh_opencode)?;
    let file_path = path.file()?.to_path_buf();
    if refresh_opencode && transcript_agent == SessionChatTranscriptAgent::OpenCode {
        crate::session_chat_opencode::refresh_for_path(&file_path);
    }
    let version = read_transcript_file_version(&file_path).ok()?;
    if cursor.is_unchanged(&file_path, &version) {
        return Some(false);
    }

    let file = File::open(&file_path).ok()?;
    let mut ran_forward = false;
    if cursor.can_continue_forward(&file_path, &version, &file) {
        if cursor.checked_offset == version.size {
            cursor.last_size = version.size;
            cursor.last_mtime_ms = version.mtime_ms;
            cursor.last_ctime_ms = version.ctime_ms;
            return Some(false);
        }
        ran_forward = true;
        let mut state = SessionChatIncrementalState::starting_at(cursor.checked_offset);
        let decode = session_chat_line_decoder(transcript_agent);
        let mut matched = false;
        let mut observe = |batch: Vec<SessionChatMessage>| {
            if !matched && batch.iter().any(&matches) {
                matched = true;
            }
        };
        let tail_batch = read_incremental_transcript_messages(
            &file_path,
            &mut state,
            decode,
            Some(&mut observe),
            None,
            None,
            None,
        )
        .ok()?;
        observe(tail_batch);
        if matched {
            if !is_tree_transcript_agent(transcript_agent) {
                return Some(true);
            }
            // Fall through to the branch-aware backward check below so a prompt appended and
            // rewound/superseded between ticks cannot settle as delivered.
        } else {
            let new_checked_offset = state.resume_offset();
            if let Ok(fingerprint) = read_tail_fingerprint(&file, new_checked_offset) {
                let post_version = read_transcript_file_version(&file_path)
                    .ok()
                    .filter(|post| post.identity == version.identity && post.size == state.offset);
                cursor.record(
                    &file_path,
                    &version.identity,
                    new_checked_offset,
                    post_version.as_ref(),
                    fingerprint,
                );
            }
            return Some(false);
        }
    }

    let (backward_version, backward_file) = if ran_forward {
        let current = read_transcript_file_version(&file_path).ok()?;
        let handle = if current.identity == version.identity {
            file
        } else {
            File::open(&file_path).ok()?
        };
        (current, handle)
    } else {
        (version, file)
    };
    let consumed_before =
        find_last_complete_line_end(&backward_file, backward_version.size).ok()?;
    let fp_before = read_tail_fingerprint(&backward_file, consumed_before).ok()?;
    let earliest = since_ms - DELIVERY_CLOCK_SLACK_MS;
    let mut before_offset = None;
    path.ended_early = true;
    // CDXC:Coordinators 2026-10-04 WHY: a thread that took a follow-up and then worked a long turn has dozens of rows after it; reading only the newest rows reported a delivered message as lost, so the check pages back until it reaches rows older than the send.
    for _ in 0..DELIVERY_MAX_PAGES {
        let page = crate::session_chat_tail::read_session_chat_tail_page_local(
            transcript_agent,
            &file_path,
            DELIVERY_PAGE_ROWS,
            before_offset,
        )
        .ok()?;
        let SessionChatTailPage::Page {
            messages,
            has_more,
            before_offset: older,
            ..
        } = &*page
        else {
            return None;
        };
        if messages.iter().any(&matches) {
            return Some(true);
        }
        let reached_send = messages
            .first()
            .and_then(|message| message.timestamp)
            .is_some_and(|timestamp| timestamp < earliest);
        if reached_send || !*has_more || before_offset == Some(*older) {
            path.ended_early = false;
            break;
        }
        before_offset = Some(*older);
    }
    let unchanged = read_transcript_file_version(&file_path)
        .ok()
        .filter(|after| after == &backward_version);
    cursor.record(
        &file_path,
        &backward_version.identity,
        consumed_before,
        unchanged.as_ref(),
        fp_before,
    );
    Some(false)
}

fn records_images_only_message(message: &SessionChatMessage, since_ms: i64, earliest: i64) -> bool {
    message.source == SessionChatSource::Transcript
        && match message.role {
            SessionChatRole::User => {
                message
                    .timestamp
                    .is_some_and(|timestamp| timestamp >= earliest)
                    && message
                        .blocks
                        .iter()
                        .any(|block| matches!(block, SessionChatBlock::ImageRef { .. }))
            }
            SessionChatRole::Assistant | SessionChatRole::Reasoning | SessionChatRole::Tool => {
                message
                    .timestamp
                    .is_some_and(|timestamp| timestamp >= since_ms)
            }
            SessionChatRole::System => false,
        }
}

fn records_message(message: &SessionChatMessage, needles: &[String], earliest: i64) -> bool {
    message.role == SessionChatRole::User
        && message.source == SessionChatSource::Transcript
        && message
            .timestamp
            .is_none_or(|timestamp| timestamp >= earliest)
        && holds_message(
            &message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(normalize_delivery_text(text)),
                    _ => None,
                })
                .collect::<String>(),
            needles,
        )
}
