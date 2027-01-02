use super::*;
use crate::session_chat_one_read::OneRead;

pub(crate) struct FollowerFileState {
    pub(super) incremental: SessionChatIncrementalState,
    watched_version: Option<TranscriptFileVersion>,
    watched_boundary: String,
    watched_omp_sidecar_len: u64,
    /// Last leaf entry id of a Pi / Command Code append-only tree, so linear appends read only
    /// newly appended bytes instead of re-parsing the whole file from byte 0.
    pi_leaf_id: Option<String>,
    /// The system says when the file grows (`grew`).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    watch: FollowedWatch,
}

/// How often at most a growing file is read before its full round is due.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const GREW_EVERY: Duration = Duration::from_millis(100);

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Default)]
struct FollowedWatch {
    /// The file it was started for; one put in its place gets a watch of its own.
    identity: Option<String>,
    watch: Option<crate::platform::file_watch::FileWatch>,
    rests_until: Option<tokio::time::Instant>,
}

impl FollowerFileState {
    pub(crate) fn new() -> Self {
        Self {
            incremental: SessionChatIncrementalState::new(),
            watched_version: None,
            watched_boundary: String::new(),
            watched_omp_sidecar_len: 0,
            pi_leaf_id: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            watch: FollowedWatch::default(),
        }
    }

    /// Has the system tell when the file just read is written to.
    ///
    /// CDXC:SessionChat 2026-12-31 WHY:
    /// The follower looks at the file once a second, so every line an agent wrote reached an open
    /// chat half a second late on average and up to a second late, on the computer as on the phone.
    /// The look stays, for wherever nothing is told: Windows, network shares, and the agents whose
    /// file Ghostex writes itself while it looks at theirs.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn watch(&mut self, file_path: &Path, agent: SessionChatTranscriptAgent) {
        let writes_it_itself = matches!(
            agent,
            SessionChatTranscriptAgent::Acp
                | SessionChatTranscriptAgent::Claude
                | SessionChatTranscriptAgent::Codex
                | SessionChatTranscriptAgent::CommandCode
                | SessionChatTranscriptAgent::Copilot
                | SessionChatTranscriptAgent::Grok
                | SessionChatTranscriptAgent::Muse
                | SessionChatTranscriptAgent::Pi
        );
        let identity = self.watched_version.as_ref().map(|file| &file.identity);
        if !writes_it_itself || identity.is_none() || self.watch.identity.as_ref() == identity {
            return;
        }
        self.watch.identity = identity.cloned();
        self.watch.watch = crate::platform::file_watch::FileWatch::start(file_path);
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn watch(&mut self, _file_path: &Path, _agent: SessionChatTranscriptAgent) {}

    /// Resolves when the file was written to since the last time, at most every `GREW_EVERY`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) async fn grew(&mut self) {
        let Some(watch) = &self.watch.watch else {
            return std::future::pending().await;
        };
        // First the rest, then the word: a word that comes meanwhile waits in the watch.
        if let Some(until) = self.watch.rests_until {
            tokio::time::sleep_until(until).await;
        }
        watch.changed().await;
        self.watch.rests_until = Some(tokio::time::Instant::now() + GREW_EVERY);
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) async fn grew(&mut self) {
        std::future::pending().await
    }
}

pub(crate) enum FollowerDrainOutcome {
    /// stat/read failed — the path is gone; return to resolve-poll.
    Missing,
    Idle,
    Snapshot {
        tail: SessionChatTailFileResult,
        appended: Vec<SessionChatMessage>,
        appended_lifecycle: Option<SessionChatTurnLifecycle>,
        content_replaced: bool,
    },
    Appended {
        batches: Vec<Vec<SessionChatMessage>>,
        lifecycle: Option<SessionChatTurnLifecycle>,
        /// Prompts published by an earlier drain that this one proved
        /// abandoned (see `superseded_prompt_id`).
        superseded: Vec<String>,
        /// The recorded text of an API refusal row inside this drain's
        /// appended window (CDXC:AgentScreenDetection), for the notice card.
        api_refusal: Option<String>,
    },
}

type DrainedWindow = (FollowerFileState, FollowerDrainOutcome);
/// Project, chat, transcript and how many rows.
type WindowKey = (String, String, PathBuf, usize);
type WindowReads = OneRead<WindowKey, std::sync::Mutex<Option<DrainedWindow>>>;

/// The window reads that run now.
fn window_reads() -> &'static WindowReads {
    static READS: std::sync::OnceLock<WindowReads> = std::sync::OnceLock::new();
    READS.get_or_init(OneRead::new)
}

/// `drain` for a chat's whole window, or the answer of the one that an earlier follower of this
/// chat left running (CDXC:SessionChat 2026-12-29 in session_chat_one_read.rs). The state it leaves
/// goes on from the end of the rows it read, so an older start only means more rows to append.
/// `None` when the read panicked, `Some(None)` when the earlier follower, on its way out, took the
/// answer first: there is nothing left to join then, and the caller reads again.
pub(crate) async fn drain_window_once(
    config: &SessionChatFollowerConfig,
    path: PathBuf,
    heartbeat: &SessionChatFollowerHeartbeat,
    drain: impl FnOnce() -> DrainedWindow + Send + 'static,
) -> Option<Option<DrainedWindow>> {
    let key = (
        config.project_id.clone(),
        config.session_id.clone(),
        path,
        config.limit,
    );
    let read = window_reads().join_or_start(key, move || std::sync::Mutex::new(Some(drain())));
    heartbeat.reading(read.progress());
    let drained = read.answer().await?;
    let mut drained = drained
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(drained.take())
}

/// Authoritative window read: the tail, plus whatever landed while it was being
/// taken. `None` means the file could not be read at all.
fn follower_snapshot_drain(
    file_path: &Path,
    limit: usize,
    decode: SessionChatLineDecoder,
    decode_lifecycle: Option<SessionChatLifecycleDecoder>,
    lineage: Option<SessionChatLineageExtractor>,
    state: &mut FollowerFileState,
    content_replaced: bool,
) -> Option<FollowerDrainOutcome> {
    let mut retried = false;
    loop {
        // Counted with the tail page reads, so a snapshot loop names itself too (GitHub #668).
        crate::session_chat_tail_cache::note_read(
            file_path,
            std::panic::Location::caller(),
            true,
            true,
        );
        let mut tail = read_session_chat_transcript_tail_file(
            file_path,
            limit,
            decode,
            false,
            None,
            decode_lifecycle,
            lineage,
        )
        .ok()?;
        state.incremental.rebase(tail.consumed_to);
        state.incremental.codex_stats = tail.codex_stats.clone();
        state
            .incremental
            .seed_queued_prompts(tail.outstanding_queued_prompts.clone());
        state
            .incremental
            .seed_leaf_row_id(tail.newest_tree_row_id.clone());
        state
            .incremental
            .seed_codex_thoughts(tail.codex_thoughts.clone());
        state.incremental.seed_timestamp_floor(tail.timestamp_floor);
        // Pick up anything written after consumed_to before we settle.
        let mut appended_lifecycle: Option<SessionChatTurnLifecycle> = None;
        let mut capture_lifecycle =
            |next: SessionChatTurnLifecycle| appended_lifecycle = Some(next);
        let capture_lifecycle: &mut dyn FnMut(SessionChatTurnLifecycle) = &mut capture_lifecycle;
        let mut appended = read_incremental_transcript_messages(
            file_path,
            &mut state.incremental,
            decode,
            None,
            decode_lifecycle,
            Some(capture_lifecycle),
            lineage,
        )
        .unwrap_or_default();
        // A delivery can land after the tail captured its queued copy.
        // Apply those retractions to both halves of the snapshot.
        let superseded = state.incremental.take_superseded_prompt_ids();
        if !superseded.is_empty() {
            tail.messages
                .retain(|message| !superseded.contains(&message.id));
            appended.retain(|message| !superseded.contains(&message.id));
        }
        /*
        CDXC:SessionChat 2026-09-02:
        The rewind can be exactly what landed between the tail read and this
        trailing read, and those rows are published raw. One retry re-takes the
        window with them inside it, where the branch rules apply; the second
        pass consumes them, so it cannot ask for a third.
        */
        if state.incremental.take_active_branch_change() && !retried {
            retried = true;
            state.incremental.reset();
            continue;
        }
        return Some(FollowerDrainOutcome::Snapshot {
            tail,
            appended,
            appended_lifecycle,
            content_replaced,
        });
    }
}

pub(crate) fn follower_drain_once(
    file_path: &Path,
    limit: usize,
    agent: SessionChatTranscriptAgent,
    decode: SessionChatLineDecoder,
    decode_lifecycle: Option<SessionChatLifecycleDecoder>,
    state: &mut FollowerFileState,
    want_snapshot: bool,
) -> FollowerDrainOutcome {
    let lineage = session_chat_lineage_extractor(agent);
    if agent == SessionChatTranscriptAgent::OpenCode {
        crate::session_chat_opencode::refresh_for_path(file_path);
    }
    // Hermes's transcript is a mirror of its SQLite rows; freshen it before the
    // generic file logic reads it so each tick sees the latest turn state. An
    // in-place rewind rewrite swaps the inode, which the identity check below
    // reports as `content_replaced`.
    if agent == SessionChatTranscriptAgent::Zcode {
        crate::session_chat_zcode::sync_zcode_transcript_mirror_for_path(file_path);
    }
    if agent == SessionChatTranscriptAgent::Freebuff {
        crate::session_chat_freebuff::sync_freebuff_transcript_mirror_for_path(file_path);
    }
    if agent == SessionChatTranscriptAgent::Dsh {
        crate::session_chat_dsh::sync_dsh_transcript_mirror_for_path(file_path);
    }
    if agent == SessionChatTranscriptAgent::Hermes {
        crate::session_chat_hermes::sync_hermes_transcript_mirror_for_path(file_path);
    }
    // Cursor's mirror splices the store's thinking into the raw jsonl; same
    // freshen-before-read contract, same rename-on-rewrite signalling.
    if agent == SessionChatTranscriptAgent::Cursor {
        crate::session_chat_cursor_mirror::sync_cursor_transcript_mirror_for_path(file_path);
    }
    // Empryo's mirror splits each turn record into rows; same contract.
    if agent == SessionChatTranscriptAgent::Empryo {
        crate::session_chat_empryo_mirror::sync_empryo_transcript_mirror_for_path(file_path);
    }
    // Antigravity's mirror splits the CLI's step log into chat rows; same
    // freshen-before-read contract, same rename-on-rewrite signalling.
    if agent == SessionChatTranscriptAgent::Antigravity {
        crate::session_chat_antigravity_mirror::sync_antigravity_transcript_mirror_for_path(
            file_path,
        );
    }
    // Codex restored the plain rollout of a compressed one this tails: resolve it again.
    if crate::codex_rollout_archive::is_superseded_mirror(file_path) {
        return FollowerDrainOutcome::Missing;
    }
    let Ok(current) = read_transcript_file_version(file_path) else {
        return FollowerDrainOutcome::Missing;
    };
    let current_boundary =
        boundary_fingerprint(file_path, state.incremental.offset).unwrap_or_default();
    let identity_changed = state
        .watched_version
        .as_ref()
        .is_some_and(|watched| watched.identity != current.identity);
    let same_size_version_changed = state.watched_version.as_ref().is_some_and(|watched| {
        watched.identity == current.identity && watched.size == current.size && *watched != current
    });
    let content_replaced = identity_changed
        || same_size_version_changed
        || current.size < state.incremental.offset
        || (state.incremental.offset > 0 && state.watched_boundary != current_boundary);
    if matches!(
        agent,
        SessionChatTranscriptAgent::Pi | SessionChatTranscriptAgent::CommandCode
    ) {
        let sidecar_len = if agent == SessionChatTranscriptAgent::Pi {
            crate::session_chat_omp_local::sidecar_len_for_transcript(file_path)
        } else {
            Default::default()
        };
        let sidecar_changed = sidecar_len != state.watched_omp_sidecar_len;
        if !want_snapshot
            && !content_replaced
            && !sidecar_changed
            && current.size == state.incremental.offset
        {
            state.watched_version = Some(current);
            return FollowerDrainOutcome::Idle;
        }
        // Fast path: when the file only grew and every newly appended tree entry chains onto the
        // previous leaf id, decode only the appended delta instead of re-reading from byte 0.
        // Any branch switch (parentId != leaf), rewind, sidecar change or malformed line falls
        // back seamlessly to the full tree snapshot below.
        if !want_snapshot
            && !content_replaced
            && !sidecar_changed
            && current.size > state.incremental.offset
        {
            if let Some(leaf_id) = state.pi_leaf_id.as_deref() {
                if let Some((new_offset, new_leaf, messages, lifecycle)) =
                    try_read_pi_incremental_entries(
                        agent,
                        file_path,
                        state.incremental.offset,
                        leaf_id,
                    )
                {
                    state.incremental.rebase(new_offset);
                    state.pi_leaf_id = Some(new_leaf);
                    state.watched_boundary =
                        boundary_fingerprint(file_path, state.incremental.offset)
                            .unwrap_or_default();
                    state.watched_version = read_transcript_file_version(file_path)
                        .ok()
                        .or(Some(current));
                    if messages.is_empty() && lifecycle.is_none() {
                        return FollowerDrainOutcome::Idle;
                    }
                    let batches = if messages.is_empty() {
                        Vec::new()
                    } else {
                        vec![messages]
                    };
                    return FollowerDrainOutcome::Appended {
                        batches,
                        lifecycle,
                        superseded: Vec::new(),
                        api_refusal: None,
                    };
                }
            }
        }
        let Ok(tail) = read_pi_session_chat_transcript_tail_file_with_pictures(
            agent,
            file_path,
            limit,
            false,
            None,
            DecodePictures::Save,
        ) else {
            return FollowerDrainOutcome::Missing;
        };
        state.pi_leaf_id = tail.newest_tree_row_id.clone();
        state.incremental.rebase(tail.consumed_to);
        state.watched_boundary =
            boundary_fingerprint(file_path, state.incremental.offset).unwrap_or_default();
        state.watched_version = read_transcript_file_version(file_path)
            .ok()
            .or(Some(current));
        state.watched_omp_sidecar_len = sidecar_len;
        return FollowerDrainOutcome::Snapshot {
            tail,
            appended: Vec::new(),
            appended_lifecycle: None,
            content_replaced: content_replaced || sidecar_changed,
        };
    }
    if content_replaced {
        state.incremental.reset();
        state.pi_leaf_id = None;
    }

    let mut outcome = if want_snapshot || content_replaced {
        match follower_snapshot_drain(
            file_path,
            limit,
            decode,
            decode_lifecycle,
            lineage,
            state,
            content_replaced,
        ) {
            None => return FollowerDrainOutcome::Missing,
            Some(outcome) => outcome,
        }
    } else if current.size != state.incremental.offset {
        let mut batches: Vec<Vec<SessionChatMessage>> = Vec::new();
        let mut lifecycle: Option<SessionChatTurnLifecycle> = None;
        let mut push_batch = |batch: Vec<SessionChatMessage>| batches.push(batch);
        let push_batch: &mut dyn FnMut(Vec<SessionChatMessage>) = &mut push_batch;
        let mut capture_lifecycle = |next: SessionChatTurnLifecycle| lifecycle = Some(next);
        let capture_lifecycle: &mut dyn FnMut(SessionChatTurnLifecycle) = &mut capture_lifecycle;
        match read_incremental_transcript_messages(
            file_path,
            &mut state.incremental,
            decode,
            Some(push_batch),
            decode_lifecycle,
            Some(capture_lifecycle),
            lineage,
        ) {
            Err(_) => return FollowerDrainOutcome::Missing,
            Ok(remaining) => {
                if !remaining.is_empty() {
                    batches.push(remaining);
                }
                // A prompt abandoned inside this same drain never reaches a
                // client, so it is dropped from the batch instead of being
                // published and retracted in the same breath.
                let mut superseded = state.incremental.take_superseded_prompt_ids();
                if !superseded.is_empty() {
                    let abandoned: HashSet<String> = superseded.iter().cloned().collect();
                    let mut removed_before_publishing: HashSet<String> = HashSet::new();
                    for batch in batches.iter_mut() {
                        batch.retain(|message| {
                            if abandoned.contains(&message.id) {
                                removed_before_publishing.insert(message.id.clone());
                                return false;
                            }
                            true
                        });
                    }
                    batches.retain(|batch| !batch.is_empty());
                    // Only ids an EARLIER drain already published have to be
                    // retracted; the rest never reached a client.
                    superseded.retain(|id| !removed_before_publishing.contains(id));
                }
                // Captured during the single-parse incremental pass above (`session_chat.rs`),
                // avoiding a second file open/read/parse pass over the appended window.
                let api_refusal = (agent == SessionChatTranscriptAgent::Claude)
                    .then(|| state.incremental.take_api_refusal())
                    .flatten();
                /*
                CDXC:SessionChat 2026-09-02:
                A prompt that re-attached above the leaf (or an explicit leaf
                marker) makes the client's whole window wrong, not just the
                rows in this drain: the dead branch it has to lose can reach
                back past the top of that window. The append is therefore
                dropped in favour of a fresh generation, which is the same
                path a resubscribe takes and leaves the page memo consistent
                with what the client is now holding.
                */
                if state.incremental.take_active_branch_change() {
                    state.incremental.reset();
                    match follower_snapshot_drain(
                        file_path,
                        limit,
                        decode,
                        decode_lifecycle,
                        lineage,
                        state,
                        true,
                    ) {
                        None => return FollowerDrainOutcome::Missing,
                        Some(outcome) => outcome,
                    }
                } else if batches.is_empty()
                    && lifecycle.is_none()
                    && superseded.is_empty()
                    && api_refusal.is_none()
                {
                    FollowerDrainOutcome::Idle
                } else {
                    FollowerDrainOutcome::Appended {
                        batches,
                        lifecycle,
                        superseded,
                        api_refusal,
                    }
                }
            }
        }
    } else {
        FollowerDrainOutcome::Idle
    };

    if let FollowerDrainOutcome::Snapshot { tail, .. } = &mut outcome {
        if crate::session_chat_fork_stitch::stitch_session_chat_snapshot(
            agent, file_path, limit, tail,
        )
        .is_err()
        {
            return FollowerDrainOutcome::Missing;
        }
    }
    state.watched_boundary =
        boundary_fingerprint(file_path, state.incremental.offset).unwrap_or_default();
    match read_transcript_file_version(file_path) {
        // A write raced the drain: keep the start version so the next 1s
        // reconcile observes the difference and drains again.
        Ok(completed) if completed == current => state.watched_version = Some(completed),
        _ => state.watched_version = Some(current),
    }
    outcome
}

/// Reads only complete JSONL lines appended after `start_offset` for a Pi or Command Code
/// transcript, returning `Some((consumed_to, new_leaf_id, messages, lifecycle))` when every new
/// tree entry linearly extends `expected_leaf_id`. Returns `None` on any branch switch, rewind,
/// oversized line, or malformed JSON so the caller falls back to a full tree snapshot.
fn try_read_pi_incremental_entries(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    start_offset: u64,
    expected_leaf_id: &str,
) -> Option<(
    u64,
    String,
    Vec<SessionChatMessage>,
    Option<SessionChatTurnLifecycle>,
)> {
    use std::io::{BufRead as _, BufReader, Seek as _, SeekFrom};
    let mut file = std::fs::File::open(file_path).ok()?;
    file.seek(SeekFrom::Start(start_offset)).ok()?;
    let mut reader = BufReader::new(file);
    let (decode_entry, decode_lifecycle): (
        fn(&Map<String, Value>, &str, DecodePictures) -> Vec<SessionChatMessage>,
        fn(&Map<String, Value>, &str) -> Option<SessionChatTurnLifecycle>,
    ) = if agent == SessionChatTranscriptAgent::CommandCode {
        (
            crate::session_chat_decode_commandcode::decode_commandcode_transcript_entry_record_with_pictures,
            crate::session_chat_decode_commandcode::decode_commandcode_turn_lifecycle_record,
        )
    } else {
        (
            crate::session_chat_decode_pi::decode_pi_transcript_entry_record_with_pictures,
            crate::session_chat_decode_pi::decode_pi_turn_lifecycle_record,
        )
    };
    let mut offset = start_offset;
    let mut consumed_to = start_offset;
    let mut current_leaf = expected_leaf_id.to_string();
    let mut messages = Vec::new();
    let mut lifecycle = None;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let line_offset = offset;
        let read = reader.read_until(b'\n', &mut bytes).ok()?;
        if read == 0 {
            break;
        }
        offset += read as u64;
        if bytes.last() != Some(&b'\n') {
            break;
        }
        consumed_to = offset;
        if bytes.len() > MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES {
            return None;
        }
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        if bytes.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(&bytes);
        let Value::Object(record) = serde_json::from_str::<Value>(&line).ok()? else {
            return None;
        };
        let Some(id) = extract_string(record.get("id")) else {
            continue;
        };
        if extract_string(record.get("parentId")).as_deref() != Some(current_leaf.as_str()) {
            return None;
        }
        current_leaf = id;
        let fallback_id = transcript_fallback_id(file_path, line_offset);
        if let Some(next) = decode_lifecycle(&record, &fallback_id) {
            lifecycle = Some(next);
        }
        for mut message in decode_entry(&record, &fallback_id, DecodePictures::Save) {
            message.byte_offset = Some(line_offset);
            messages.push(message);
        }
    }
    Some((consumed_to, current_leaf, messages, lifecycle))
}
