use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::lru_map::LruMap;
use crate::session_chat::{
    parse_json_object, timestamp_ms, DecodePictures, SessionChatBlock, SessionChatMessage,
    SessionChatRole, SessionChatSource, SessionChatTranscriptAgent,
};
use crate::session_chat_paths::read_transcript_head_complete_lines;
use crate::session_chat_successor::{
    codex_rollout_id, codex_rollout_session_id, collect_all_codex_day_directories,
    read_codex_session_meta, SUCCESSOR_CHAIN_LIMIT,
};
use crate::session_chat_tail::{
    read_session_chat_tail_page_with_pictures, SessionChatTailFileResult, SessionChatTailPage,
};

#[cfg(test)]
#[path = "session_chat_fork_stitch_tests.rs"]
mod tests;

/*
CDXC:SessionFork 2026-08-28:
`codex fork` (codex-cli >= 0.149) does NOT replay history into the file it
opens: the new rollout starts with a `session_meta` naming its predecessor in
`payload.forked_from_id` and then continues appending. The follower already
adopts the successor for LIVE streaming (CDXC:SessionIdentity 2026-08-24),
but chat pagination pages by byte offset inside ONE file, so scroll-back used to
dead-end at the fork point while the terminal scrollback still showed the whole
thread. This module stitches the lineage back together on the read path.

Cursor encoding — the wire contract is a single `beforeOffset: u64` that clients
echo back verbatim and never do arithmetic on, so the hop has to ride inside it:

    hop 0 (current file) : cursor = raw byte offset          (< ANCESTOR_CURSOR_BASE)
    hop 1..=8 (ancestors): cursor = ANCESTOR_CURSOR_BASE
                                  + (hop << ANCESTOR_CURSOR_HOP_SHIFT)
                                  + within-file byte offset

`ANCESTOR_CURSOR_BASE` is 2^50 (1 PiB), far above any real transcript offset, so
a hop-0 cursor can never be mistaken for an ancestor cursor. The hop field is
capped at `SUCCESSOR_CHAIN_LIMIT` (8) — the same bound the successor walk uses —
and the offset field is 42 bits (4 TiB), so the largest cursor is
2^50 + (8 << 42) + 2^42 - 1 < 2^53 and survives the JSON-safe-integer range the
mobile RN bridge validates against.

Because a stitched cursor is not a monotonically decreasing raw offset, the read
path MUST report `hasMoreExact: true` (it already does, unconditionally) so the
client's `sessionChatPageHasMore` trusts `hasMore` instead of comparing cursors.

Codex-only: forked_from_id describes genealogy, while history_base can also
carry retained history for a replacement rollout in the same thread.
Every other agent takes the untouched single-file path.
*/

/// The hop of a joined chat's saved history (server/src/joined_chat/): it continues whatever the
/// current agent's own files hold, so it comes after every hop a lineage can have.
pub(crate) const JOINED_HISTORY_HOP: usize = 100;

/// First cursor value that names an ancestor hop instead of a raw byte offset.
pub const ANCESTOR_CURSOR_BASE: u64 = 1 << 50;
const ANCESTOR_CURSOR_HOP_SHIFT: u32 = 42;
const ANCESTOR_CURSOR_OFFSET_MASK: u64 = (1u64 << ANCESTOR_CURSOR_HOP_SHIFT) - 1;

pub const FORK_BOUNDARY_MESSAGE_ID_PREFIX: &str = "fork-boundary:";
/// Shown when the pre-fork rows are loaded (or still loadable) above the marker.
const FORK_BOUNDARY_TEXT_SHARED: &str = "Session forked from an earlier thread. Messages above this point are shared with sibling branches.";
/// Shown when the predecessor rollout is not on disk any more, so nothing older
/// can ever be paged in. This is defined behavior, not a fallback: the boundary
/// is real and the user is told the history behind it is gone.
const FORK_BOUNDARY_TEXT_UNAVAILABLE: &str =
    "Session forked from an earlier thread. The earlier history is no longer available.";

pub(crate) fn encode_stitched_cursor(hop: usize, offset: u64) -> u64 {
    if hop == 0 {
        return offset;
    }
    ANCESTOR_CURSOR_BASE
        + ((hop as u64) << ANCESTOR_CURSOR_HOP_SHIFT)
        + offset.min(ANCESTOR_CURSOR_OFFSET_MASK)
}

/// Each row's own cursor, for rows that end at a cursor in `end_hop` (0 at the chat's end). A saved
/// history's rows carry theirs already; the others count the fork dividers after them, as each one
/// separates an older file from the next newer one.
pub(crate) fn row_cursors(messages: &[SessionChatMessage], end_hop: usize) -> Vec<u64> {
    let mut hop = end_hop;
    let mut cursors: Vec<u64> = messages
        .iter()
        .rev()
        .map(|message| {
            let offset = message.byte_offset.unwrap_or(0);
            if offset >= ANCESTOR_CURSOR_BASE {
                return offset;
            }
            let cursor = encode_stitched_cursor(hop, offset);
            // The line of a chat that left the terminal stands inside one file, not between two.
            if message.id.starts_with(FORK_BOUNDARY_MESSAGE_ID_PREFIX)
                && !crate::joined_chat::dividers::is_moved_to_chat(&message.id)
            {
                hop += 1;
            }
            cursor
        })
        .collect();
    cursors.reverse();
    cursors
}

pub(crate) fn decode_stitched_cursor(cursor: u64) -> (usize, u64) {
    if cursor < ANCESTOR_CURSOR_BASE {
        return (0, cursor);
    }
    let raw = cursor - ANCESTOR_CURSOR_BASE;
    (
        (raw >> ANCESTOR_CURSOR_HOP_SHIFT) as usize,
        raw & ANCESTOR_CURSOR_OFFSET_MASK,
    )
}

// ---------------------------------------------------------------------------
// Lineage resolution
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct SessionChatForkAncestor {
    /// The rollout uuid named by the child's `forked_from_id`.
    pub session_id: String,
    /// `None` when the rollout is not on disk any more, or when its own
    /// `session_meta` does not declare this id. The chain stops there.
    pub path: Option<PathBuf>,
    /// This ancestor's OWN `forked_from_id`, i.e. the next hop.
    pub forked_from_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionChatForkLineage {
    /// Session id declared by the current rollout's own `session_meta`.
    pub session_id: String,
    pub forked_from_id: Option<String>,
    /// hop 1 = immediate predecessor, hop 2 = its predecessor, and so on.
    pub ancestors: Vec<SessionChatForkAncestor>,
    history: Vec<SessionChatForkHistory>,
    /// Set for a continued import (chat_import/continued.rs): the quiet line its divider shows
    /// instead of the fork wording. Such a chat is not a fork, so it reports no `forkInfo`.
    imported_line: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct SessionChatForkHistory {
    ancestor: SessionChatForkAncestor,
    end_offset: u64,
    /// Optional fallback timestamp for the seam divider when the child file has no timestamped
    /// message yet (for example immediately after a Fresh-Chat Rollover before its first message).
    boundary_timestamp_ms: Option<i64>,
}

impl SessionChatForkLineage {
    /// One file and nothing before it.
    fn single_file() -> Self {
        Self {
            session_id: String::new(),
            forked_from_id: None,
            ancestors: Vec::new(),
            history: Vec::new(),
            imported_line: None,
        }
    }

    fn session_id_at(&self, hop: usize) -> Option<&str> {
        if hop == 0 {
            return Some(self.session_id.as_str());
        }
        Some(self.history.get(hop - 1)?.ancestor.session_id.as_str())
    }

    fn forked_from_at(&self, hop: usize) -> Option<&str> {
        if hop == 0 {
            return self.forked_from_id.as_deref();
        }
        self.history
            .get(hop - 1)?
            .ancestor
            .forked_from_id
            .as_deref()
    }

    /// Readable file for `hop`; hop 0 is the caller's own transcript path.
    fn ancestor_path(&self, hop: usize) -> Option<&Path> {
        if hop == 0 {
            return None;
        }
        self.history.get(hop - 1)?.ancestor.path.as_deref()
    }

    fn ancestor_end_offset(&self, hop: usize) -> Option<u64> {
        self.history
            .get(hop.checked_sub(1)?)
            .map(|entry| entry.end_offset)
    }

    fn boundary_fallback_timestamp(&self, hop: usize) -> Option<i64> {
        self.history.get(hop)?.boundary_timestamp_ms
    }

    pub fn fork_info(&self) -> Option<SessionChatForkInfo> {
        if self.imported_line.is_some() {
            return None;
        }
        Some(SessionChatForkInfo {
            forked_from_id: self.forked_from_id.clone()?,
            ancestor_ids: self
                .ancestors
                .iter()
                .map(|ancestor| ancestor.session_id.clone())
                .collect(),
        })
    }
}

/// Shape mirrored by `GxserverReadSessionChatResult["forkInfo"]`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionChatForkInfo {
    pub forked_from_id: String,
    pub ancestor_ids: Vec<String>,
}

impl SessionChatForkInfo {
    pub fn to_value(&self) -> Value {
        json!({
            "forkedFromId": self.forked_from_id,
            "ancestorIds": self.ancestor_ids,
        })
    }
}

fn is_codex_rollout_path(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| stem.starts_with("rollout-"))
        .and_then(codex_rollout_session_id)
        .is_some()
}

/*
Every rollout uuid on disk, mapped to its file. An ancestor's day directory is
`<=` the child's, so the forward-only date filter the successor scan uses cannot
be reused here: the walk covers every day directory under the sessions root.
Built at most once per lineage resolution, and only for a rollout that actually
declares a `forked_from_id`.
*/
fn codex_rollout_index(rollout_path: &Path) -> Option<HashMap<String, PathBuf>> {
    let sessions_root = crate::codex_rollout_archive::source_rollout_path(rollout_path)
        .parent()?
        .parent()?
        .parent()?
        .parent()?
        .to_path_buf();
    let mut index: HashMap<String, PathBuf> = HashMap::new();
    for day_directory in collect_all_codex_day_directories(&sessions_root) {
        let Ok(entries) = fs::read_dir(&day_directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // A compressed rollout is indexed by its plain name; readers resolve it lazily.
            let path = if crate::codex_rollout_archive::is_compressed_rollout(&path) {
                path.with_extension("")
            } else {
                path
            };
            if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(session_id) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| stem.starts_with("rollout-"))
                .and_then(codex_rollout_id)
            else {
                continue;
            };
            index.entry(session_id).or_insert(path);
        }
    }
    Some(index)
}

/// Ancestor rollout files of `rollout_path`, oldest first (excluding `rollout_path` itself).
pub(crate) fn codex_fork_ancestor_paths(rollout_path: &Path) -> Vec<PathBuf> {
    let Some(lineage) = resolve_codex_fork_lineage(rollout_path) else {
        return Vec::new();
    };
    lineage
        .ancestors
        .into_iter()
        .filter_map(|ancestor| ancestor.path)
        .rev()
        .collect()
}

fn resolve_codex_fork_lineage(rollout_path: &Path) -> Option<SessionChatForkLineage> {
    let meta = read_codex_session_meta(rollout_path)?;
    let mut lineage = SessionChatForkLineage {
        session_id: meta.session_id,
        forked_from_id: meta.forked_from_id.clone(),
        ancestors: Vec::new(),
        history: Vec::new(),
        imported_line: None,
    };
    if meta.forked_from_id.is_none() && meta.history_base.is_none() {
        return Some(lineage);
    }
    let Some(index) = codex_rollout_index(rollout_path) else {
        if let Some(session_id) = meta.forked_from_id {
            lineage.ancestors.push(SessionChatForkAncestor {
                session_id,
                path: None,
                forked_from_id: None,
            });
        }
        return Some(lineage);
    };
    lineage.history = resolve_codex_fork_history(rollout_path, &index);
    let Some(mut next_session_id) = meta.forked_from_id else {
        return Some(lineage);
    };
    let mut visited: HashSet<String> = HashSet::new();
    visited.insert(lineage.session_id.clone());
    for _ in 1..=SUCCESSOR_CHAIN_LIMIT {
        // Cycle guard: a hand-edited `forked_from_id` must not loop forever.
        if !visited.insert(next_session_id.clone()) {
            break;
        }
        let candidate = index
            .get(&next_session_id)
            .and_then(|path| crate::codex_rollout_archive::readable_rollout(path));
        // The ancestor must declare its OWN filename uuid, exactly like the
        // successor proof does, before its rows are stitched into this chat.
        let ancestor_meta = candidate
            .as_deref()
            .and_then(read_codex_session_meta)
            .filter(|meta| meta.session_id == next_session_id);
        let forked_from_id = ancestor_meta
            .as_ref()
            .and_then(|meta| meta.forked_from_id.clone());
        let path = ancestor_meta.is_some().then_some(candidate).flatten();
        let resolved = path.is_some();
        lineage.ancestors.push(SessionChatForkAncestor {
            session_id: next_session_id,
            path,
            forked_from_id: forked_from_id.clone(),
        });
        match forked_from_id {
            Some(parent) if resolved => next_session_id = parent,
            _ => break,
        }
    }
    Some(lineage)
}

/// CDXC:SessionFork 2026-09-25 WHY:
/// A parent can keep running after a fork, so reading its live tail leaks later parent replies into the child and makes both chats end with the same content.
/// Codex's history_base names the actual inherited file and exclusive byte boundary; a rewind can skip an intermediate fork entirely, while forked_from_id still records the family relationship.
/// Keep genealogy for branch navigation and resolve bounded history separately for pagination.
/// Same-thread rewinds retain a history_base without forked_from_id; track immutable rollout UUIDs so their own earlier files are not mistaken for a thread cycle.
fn resolve_codex_fork_history(
    rollout_path: &Path,
    index: &HashMap<String, PathBuf>,
) -> Vec<SessionChatForkHistory> {
    let mut history = Vec::new();
    let mut current_path = rollout_path.to_path_buf();
    let mut visited = HashSet::new();
    let mut inherited_ordinal: Option<u64> = None;
    for _ in 0..SUCCESSOR_CHAIN_LIMIT {
        let Some(meta) = read_codex_session_meta(&current_path) else {
            break;
        };
        visited.insert(meta.rollout_id);
        let (source_id, ordinal, byte_offset) = match meta.history_base {
            Some(base) => (
                base.thread_id,
                Some(base.end_ordinal_exclusive),
                Some(base.end_byte_offset),
            ),
            None => match meta.forked_from_id {
                Some(parent_id) => (parent_id, meta.forked_from_ordinal_exclusive, None),
                None => break,
            },
        };
        if visited.contains(&source_id) {
            break;
        }
        let cutoff_ordinal = match (inherited_ordinal, ordinal) {
            (Some(outer), Some(inner)) => Some(outer.min(inner)),
            (outer, inner) => outer.or(inner),
        };
        let candidate = index
            .get(&source_id)
            .and_then(|path| crate::codex_rollout_archive::readable_rollout(path));
        let source_meta = candidate
            .as_deref()
            .and_then(read_codex_session_meta)
            .filter(|meta| meta.rollout_id == source_id);
        let source_path = candidate.filter(|_| source_meta.is_some());
        let end_offset = source_path.as_deref().and_then(|path| {
            if byte_offset.is_some() && cutoff_ordinal == ordinal {
                byte_offset
            } else {
                codex_history_end_offset(path, cutoff_ordinal?)
            }
        });
        let path = source_path.filter(|_| end_offset.is_some());
        let next_path = path.clone();
        history.push(SessionChatForkHistory {
            ancestor: SessionChatForkAncestor {
                session_id: source_meta
                    .as_ref()
                    .map_or(source_id, |meta| meta.session_id.clone()),
                path,
                forked_from_id: source_meta.and_then(|meta| meta.forked_from_id),
            },
            end_offset: end_offset.unwrap_or(0),
            boundary_timestamp_ms: None,
        });
        let Some(next_path) = next_path else {
            break;
        };
        current_path = next_path;
        inherited_ordinal = cutoff_ordinal;
    }
    history
}

/// Older rollouts record the exclusive ordinal without a byte index.
fn codex_history_end_offset(path: &Path, ordinal: u64) -> Option<u64> {
    let mut reader = BufReader::new(fs::File::open(path).ok()?);
    let mut line = String::new();
    let mut offset = 0;
    loop {
        line.clear();
        let length = reader.read_line(&mut line).ok()?;
        if length == 0 {
            return Some(offset);
        }
        let record = parse_json_object(&line)?;
        if record.get("ordinal").and_then(Value::as_u64)? >= ordinal {
            return Some(offset);
        }
        offset += length as u64;
    }
}

/// Fork metadata and inherited history boundaries never change,
/// so one resolution per rollout path is enough for the lifetime of the daemon.
/// Past the cap the rollout resolved longest ago goes (`LruMap`): emptying the whole map made
/// every open chat resolve again (a head read plus a directory walk each) on its next frame.
const FORK_LINEAGE_CACHE_LIMIT: usize = 256;

type LineageCache = Mutex<LruMap<PathBuf, Option<SessionChatForkLineage>>>;

fn fork_lineage_cache() -> &'static LineageCache {
    static CACHE: OnceLock<LineageCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruMap::new(FORK_LINEAGE_CACHE_LIMIT)))
}

/// Fork lineage of a Codex rollout. `None` for any other agent, for a path that
/// is not a rollout, and for a rollout with no readable `session_meta`.
pub fn codex_fork_lineage(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
) -> Option<SessionChatForkLineage> {
    if agent != SessionChatTranscriptAgent::Codex || !is_codex_rollout_path(file_path) {
        return None;
    }
    if let Ok(mut cache) = fork_lineage_cache().lock() {
        if let Some(cached) = cache.get(file_path) {
            return cached.clone();
        }
    }
    let lineage = resolve_codex_fork_lineage(file_path);
    if let Ok(mut cache) = fork_lineage_cache().lock() {
        cache.insert(file_path.to_path_buf(), lineage.clone());
    }
    lineage
}

/// Cheap "does scroll-back continue past the top of this file" probe for the
/// follower's frames, including same-thread replacements. Cached with the lineage, so the follower pays for it once
/// per adopted transcript path and never per frame.
pub fn codex_transcript_has_fork_ancestor(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
) -> bool {
    codex_fork_lineage(agent, file_path)
        .is_some_and(|lineage| !lineage.history.is_empty() || lineage.forked_from_id.is_some())
}

/*
CDXC:ChatImport 2026-12-05: a continued import (chat_import/continued.rs) reads as one chat: the
imported history sits above the new conversation, as one more hop of the same stitched read a
Codex fork uses, with its own divider line. The new transcript names the history itself (its first
message links the handover), so this needs no session row and works for every reader. The answer
is cached once the transcript's first message is known; until then (a chat with no message yet) it
is looked up again on the next read.
*/
/// Head budget for finding a transcript's first message.
const IMPORTED_LINEAGE_HEAD_BYTES: u64 = 64 * 1024;

fn imported_lineage_cache() -> &'static LineageCache {
    static CACHE: OnceLock<LineageCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruMap::new(FORK_LINEAGE_CACHE_LIMIT)))
}

/// The imported history a Claude Code or Codex transcript continues, as a one-hop lineage.
fn imported_lineage(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
) -> Option<SessionChatForkLineage> {
    let decode: fn(&str, &str) -> Option<SessionChatMessage> = match agent {
        SessionChatTranscriptAgent::Claude => {
            crate::session_chat_decode_claude::decode_claude_transcript_line_raw
        }
        SessionChatTranscriptAgent::Codex => {
            crate::session_chat_decode_codex::decode_codex_transcript_line_raw
        }
        _ => return None,
    };
    if let Ok(mut cache) = imported_lineage_cache().lock() {
        if let Some(cached) = cache.get(file_path) {
            return cached.clone();
        }
    }
    let head = read_transcript_head_complete_lines(file_path, IMPORTED_LINEAGE_HEAD_BYTES)?;
    let first_user = head
        .lines()
        .filter_map(|line| decode(line, ""))
        .find(|message| message.role == SessionChatRole::User)?;
    let lineage = crate::chat_import::continued::first_text(&first_user)
        .and_then(crate::chat_import::continued::continued_history)
        .and_then(|(history, line)| {
            let end_offset = fs::metadata(&history).ok()?.len();
            let stem = file_path.file_stem()?.to_string_lossy().into_owned();
            let ancestor = SessionChatForkAncestor {
                session_id: format!("imported-{stem}-history"),
                path: Some(history),
                forked_from_id: None,
            };
            Some(SessionChatForkLineage {
                session_id: format!("imported-{stem}"),
                forked_from_id: Some(ancestor.session_id.clone()),
                ancestors: vec![ancestor.clone()],
                history: vec![SessionChatForkHistory {
                    ancestor,
                    end_offset,
                    boundary_timestamp_ms: None,
                }],
                imported_line: Some(line),
            })
        });
    if let Ok(mut cache) = imported_lineage_cache().lock() {
        cache.insert(file_path.to_path_buf(), lineage.clone());
    }
    lineage
}

/// Multi-hop Fresh-Chat Rollover lineage for a Coordinator v2 transcript (`coordinators/rollover.rs`).
/// Works for Claude Code and Codex transcripts across restarts without needing a database handle;
/// `lookup_rollover_chain` keeps an mtime-checked in-memory map, so new hops appear immediately.
fn rollover_lineage(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
) -> Option<SessionChatForkLineage> {
    if !matches!(
        agent,
        SessionChatTranscriptAgent::Claude | SessionChatTranscriptAgent::Codex
    ) {
        return None;
    }
    let chain = crate::coordinators::lookup_rollover_chain(file_path);
    if chain.is_empty() {
        return None;
    }
    let stem = file_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "current".to_string());
    let current_id = format!("rollover-{stem}");
    let hop_ids: Vec<String> = chain
        .iter()
        .enumerate()
        .map(|(idx, hop)| {
            let suffix = if !hop.prev_session_id.trim().is_empty() {
                hop.prev_session_id.trim().to_string()
            } else {
                Path::new(&hop.prev_path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("hop{idx}"))
            };
            format!("rollover-{suffix}")
        })
        .collect();
    let mut ancestors = Vec::with_capacity(chain.len());
    let mut history = Vec::with_capacity(chain.len());
    for (idx, hop) in chain.iter().enumerate() {
        let prev = PathBuf::from(&hop.prev_path);
        let readable = if agent == SessionChatTranscriptAgent::Codex {
            crate::codex_rollout_archive::readable_rollout(&prev)
                .or_else(|| prev.is_file().then_some(prev.clone()))
        } else {
            prev.is_file().then_some(prev.clone())
        };
        let next_parent = hop_ids.get(idx + 1).cloned();
        let ancestor = SessionChatForkAncestor {
            session_id: hop_ids[idx].clone(),
            path: readable,
            forked_from_id: next_parent,
        };
        let end_offset = if hop.prev_end_offset > 0 {
            hop.prev_end_offset
        } else {
            ancestor
                .path
                .as_deref()
                .and_then(|p| fs::metadata(p).ok().map(|m| m.len()))
                .unwrap_or(0)
        };
        ancestors.push(ancestor.clone());
        history.push(SessionChatForkHistory {
            ancestor,
            end_offset,
            boundary_timestamp_ms: (hop.created_at_ms > 0).then_some(hop.created_at_ms),
        });
    }
    Some(SessionChatForkLineage {
        session_id: current_id,
        forked_from_id: hop_ids.first().cloned(),
        ancestors,
        history,
        imported_line: Some(crate::coordinators::ROLLOVER_DIVIDER_TEXT.to_string()),
    })
}

/// The history a transcript's read continues into above its own first record: a Fresh-Chat
/// Rollover chain, a Codex fork's ancestors, or a continued import's history.
fn stitched_lineage(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
) -> Option<SessionChatForkLineage> {
    rollover_lineage(agent, file_path)
        .or_else(|| {
            codex_fork_lineage(agent, file_path)
                .filter(|lineage| !lineage.history.is_empty() || lineage.forked_from_id.is_some())
        })
        .or_else(|| imported_lineage(agent, file_path))
}

/// CDXC:SessionFork 2026-09-11 WHY:
/// An authoritative stream snapshot replaces the client's seed read, so publishing only an empty child rollout erased the inherited chat until the next prompt triggered a read.
/// Use the same bounded history and pagination cursor as reads, while leaving the live follower's child-file offset and lifecycle untouched.
pub(crate) fn stitch_session_chat_snapshot(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    tail: &mut SessionChatTailFileResult,
) -> std::io::Result<()> {
    stitch_session_chat_snapshot_with_pictures(agent, file_path, limit, tail, DecodePictures::Save)
}

pub(crate) fn stitch_session_chat_snapshot_with_pictures(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    tail: &mut SessionChatTailFileResult,
    pictures: DecodePictures,
) -> std::io::Result<()> {
    let joined = crate::joined_chat::registry::for_file(file_path).is_some();
    if !joined && (tail.has_more || stitched_lineage(agent, file_path).is_none()) {
        return Ok(());
    }
    let window_end =
        (!crate::joined_chat::history::is_history_file(file_path)).then_some(tail.consumed_to);
    let stitched = read_session_chat_tail_page_stitched_with_pictures(
        agent, file_path, limit, window_end, pictures,
    )?;
    match stitched.page {
        SessionChatTailPage::Page {
            messages,
            has_more,
            before_offset,
            ..
        } => {
            tail.messages = messages;
            tail.has_more = has_more;
            tail.before_offset = before_offset;
            Ok(())
        }
        SessionChatTailPage::NotFound => Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Fork transcript disappeared while reading its snapshot.",
        )),
    }
}

// ---------------------------------------------------------------------------
// Stitched page read
// ---------------------------------------------------------------------------

/// Head budget for the forked file's opening `session_meta` when only its
/// timestamp is needed; same size the successor proof uses for the full record.
const FORK_BOUNDARY_SESSION_META_HEAD_BYTES: u64 = 128 * 1024;

/// Timestamp of a rollout's opening `session_meta` record, in ms. Used only as
/// the divider's fallback ordering key when the forked file carries no
/// timestamped message yet.
fn session_meta_timestamp_ms(path: &Path) -> Option<i64> {
    let head = read_transcript_head_complete_lines(path, FORK_BOUNDARY_SESSION_META_HEAD_BYTES)?;
    let record = parse_json_object(head.lines().next()?)?;
    if record.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    timestamp_ms(record.get("timestamp"))
}

/*
CDXC:SessionFork 2026-08-28 (divider ordering):
The client assembler sorts by timestamp and maps a null timestamp to -Infinity,
which threw a timestamp-less divider to the very top of the whole thread instead
of the fork seam. The divider therefore carries a synthesized timestamp: the
forked file's first timestamped message minus 1ms, else that file's own
`session_meta` timestamp. Both inputs are frozen (an ancestor rollout is dead,
and even the live rollout's opening rows never change), so the value is
deterministic across reads — the merger replaces same-id rows in place, and a
drifting timestamp would make the one divider jump around between pages.
A "newest ancestor row + 1ms" fallback was deliberately NOT used: which ancestor
rows are in view depends on the request window, so it could not be deterministic.
*/
fn fork_boundary_timestamp_ms(
    forked_file_rows: &[SessionChatMessage],
    forked_file_path: &Path,
) -> Option<i64> {
    forked_file_rows
        .iter()
        .find_map(|message| message.timestamp)
        .map(|first_message_ms| first_message_ms - 1)
        .or_else(|| session_meta_timestamp_ms(forked_file_path))
}

fn fork_boundary_message(
    session_id: &str,
    ancestor_available: bool,
    imported_line: Option<&str>,
    timestamp: Option<i64>,
) -> SessionChatMessage {
    SessionChatMessage {
        // Deterministic across reads: the merger dedups by id, so paging over
        // the same boundary twice must not produce two dividers.
        id: format!("{FORK_BOUNDARY_MESSAGE_ID_PREFIX}{session_id}"),
        role: SessionChatRole::System,
        blocks: vec![SessionChatBlock::Text {
            text: if let Some(line) = imported_line {
                line.to_string()
            } else if ancestor_available {
                FORK_BOUNDARY_TEXT_SHARED.to_string()
            } else {
                FORK_BOUNDARY_TEXT_UNAVAILABLE.to_string()
            },
        }],
        timestamp,
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: Some(0),
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    }
}

#[derive(Clone, Debug)]
pub struct SessionChatStitchedPage {
    pub page: SessionChatTailPage,
    /// Present only when the current rollout declares a `forked_from_id`.
    pub fork_info: Option<SessionChatForkInfo>,
}

#[track_caller]
fn unstitched(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    pictures: DecodePictures,
) -> std::io::Result<SessionChatStitchedPage> {
    Ok(SessionChatStitchedPage {
        page: (*read_session_chat_tail_page_with_pictures(
            agent,
            file_path,
            limit,
            before_offset,
            pictures,
        )?)
        .clone(),
        fork_info: None,
    })
}

/*
Pagination across the fork lineage. Reads the hop named by the cursor, and keeps
walking to older ancestors while the page is short and the chain continues, so
one request answers with `limit` real rows no matter how many files they span.

`hasMore` is true when the current hop's file still holds older rows OR a
loadable ancestor remains; it is false at the root of the lineage and at a
boundary whose ancestor is gone, which is exactly where the divider says so.
*/
#[track_caller]
pub fn read_session_chat_tail_page_stitched(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
) -> std::io::Result<SessionChatStitchedPage> {
    read_session_chat_tail_page_stitched_with_pictures(
        agent,
        file_path,
        limit,
        before_offset,
        DecodePictures::Skip,
    )
}

#[track_caller]
pub fn read_session_chat_tail_page_stitched_with_pictures(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    pictures: DecodePictures,
) -> std::io::Result<SessionChatStitchedPage> {
    if limit == 0 {
        return unstitched(agent, file_path, limit, before_offset, DecodePictures::Skip);
    }
    let joined = crate::joined_chat::registry::for_file(file_path);
    let lineage = match stitched_lineage(agent, file_path) {
        Some(lineage) => lineage,
        None if joined.is_some() => SessionChatForkLineage::single_file(),
        None => return unstitched(agent, file_path, limit, before_offset, pictures),
    };
    let fork_info = lineage.fork_info();
    // A joined chat whose current agent has written nothing yet is its saved history alone.
    let mut in_history = crate::joined_chat::history::is_history_file(file_path);

    let (mut hop, mut window_end) = match before_offset {
        Some(cursor) => {
            let (hop, offset) = decode_stitched_cursor(cursor);
            (
                hop,
                Some(
                    lineage
                        .ancestor_end_offset(hop)
                        .map_or(offset, |end| offset.min(end)),
                ),
            )
        }
        None => (0usize, None),
    };
    if hop == JOINED_HISTORY_HOP {
        in_history = true;
    }
    let mut messages: Vec<SessionChatMessage> = Vec::new();
    let mut row_count = 0usize;
    let mut lifecycle = None;
    let mut codex_stats = None;
    let mut result_cursor = before_offset.unwrap_or(0);
    let mut has_more = false;
    let mut first_read = true;

    while !in_history {
        let hop_path = if hop == 0 {
            Some(file_path)
        } else {
            lineage.ancestor_path(hop)
        };
        let Some(hop_path) = hop_path else {
            break;
        };
        let page = read_session_chat_tail_page_with_pictures(
            agent,
            hop_path,
            limit.saturating_sub(row_count),
            window_end,
            pictures,
        )?;
        let (mut chunk, page_lifecycle, mut file_has_more, mut page_before_offset) = match &*page {
            SessionChatTailPage::NotFound => {
                if first_read {
                    return Ok(SessionChatStitchedPage {
                        page: SessionChatTailPage::NotFound,
                        fork_info,
                    });
                }
                // An ancestor that vanished between the lineage walk and this
                // read: the chain simply ends where it is readable.
                break;
            }
            SessionChatTailPage::Page {
                codex_stats: page_stats,
                messages,
                lifecycle,
                has_more,
                before_offset,
            } => {
                if first_read && hop == 0 && window_end.is_none() {
                    codex_stats = page_stats.clone();
                }
                (
                    messages.clone(),
                    lifecycle.clone(),
                    *has_more,
                    *before_offset,
                )
            }
        };
        // An agent that got the chat back wrote its earlier part of this file before the others
        // had the chat: those rows are in the saved history, in their own place.
        let part_start = joined
            .as_ref()
            .map_or(0, |joined| joined.start_in(hop_path));
        let mut part_starts_here = part_start > 0 && page_before_offset <= part_start;
        if part_starts_here {
            chunk.retain(|message| message.byte_offset.is_none_or(|at| at >= part_start));
            file_has_more = false;
            page_before_offset = part_start;
        }
        // A fork's copy of that file has the same earlier rows, at other places.
        if let Some(joined) = joined.as_ref().filter(|joined| {
            hop == 0 && lineage.ancestor_path(1).is_none() && joined.copies_older_rows(hop_path)
        }) {
            let rows = chunk.len();
            chunk.retain(|message| message.timestamp.is_none_or(|at| at >= joined.since));
            if chunk.len() < rows {
                part_starts_here = true;
                file_has_more = false;
            }
        }
        let nothing_said_yet = (part_start > 0 || part_starts_here) && chunk.is_empty();
        if first_read {
            // Only a live tail read of the current file may carry lifecycle;
            // `read_session_chat_tail_page` already suppresses it for a
            // pagination window, and ancestor reads are history by definition.
            lifecycle = page_lifecycle.filter(|_| !nothing_said_yet);
            first_read = false;
        }
        row_count += chunk.len();
        result_cursor = encode_stitched_cursor(hop, page_before_offset);

        let mut add = |mut chunk: Vec<SessionChatMessage>| {
            chunk.append(&mut messages);
            messages = chunk;
        };
        if file_has_more {
            has_more = true;
            add(chunk);
            break;
        }
        if part_starts_here {
            add(chunk);
            in_history = true;
            break;
        }
        // The window reached this file's first record, so its boundary (if any)
        // is visible and gets its divider.
        let boundary_session_id = lineage
            .forked_from_at(hop)
            .and(lineage.session_id_at(hop))
            .map(str::to_string);
        let ancestor_path_exists = lineage.ancestor_path(hop + 1).is_some();
        if let Some(boundary_session_id) = boundary_session_id {
            let boundary_timestamp = fork_boundary_timestamp_ms(&chunk, hop_path)
                .or_else(|| lineage.boundary_fallback_timestamp(hop));
            chunk.insert(
                0,
                fork_boundary_message(
                    &boundary_session_id,
                    ancestor_path_exists,
                    lineage.imported_line.as_deref(),
                    boundary_timestamp,
                ),
            );
        } else if !ancestor_path_exists {
            // Root of the lineage: nothing older exists at all, but a joined chat's history.
            add(chunk);
            in_history = joined.is_some();
            break;
        }
        add(chunk);
        if !ancestor_path_exists {
            in_history = joined.is_some();
            break;
        }
        if row_count >= limit {
            has_more = true;
            break;
        }
        hop += 1;
        window_end = lineage.ancestor_end_offset(hop);
    }

    if let Some(joined) = joined.as_ref() {
        settle_after(&mut messages, joined.since);
    }
    if let (true, Some(joined)) = (in_history, joined.as_ref()) {
        let end = before_offset
            .map(decode_stitched_cursor)
            .filter(|(hop, _)| *hop == JOINED_HISTORY_HOP)
            .map_or(joined.history_bytes, |(_, offset)| {
                offset.min(joined.history_bytes)
            });
        let wanted = limit.saturating_sub(row_count);
        let (mut rows, start) = if wanted == 0 {
            (Vec::new(), end)
        } else {
            crate::joined_chat::history::read_page(&joined.history, end, wanted)?
        };
        crate::joined_chat::past_questions::write_out(joined, &mut rows, end);
        for row in &mut rows {
            row.byte_offset = row
                .byte_offset
                .map(|at| encode_stitched_cursor(JOINED_HISTORY_HOP, at));
        }
        result_cursor = encode_stitched_cursor(JOINED_HISTORY_HOP, start);
        has_more = start > 0;
        rows.append(&mut messages);
        messages = rows;
    }

    Ok(SessionChatStitchedPage {
        page: SessionChatTailPage::Page {
            codex_stats,
            messages,
            lifecycle,
            has_more,
            before_offset: result_cursor,
        },
        fork_info,
    })
}

/// A row of the current agent's without a time, or with one from before the change (a clock that
/// was set back, another computer's), would sort above the saved history: it belongs after the
/// divider, in the order the agent wrote it.
pub(crate) fn settle_after(messages: &mut [SessionChatMessage], since: i64) {
    for message in messages {
        message.timestamp = Some(message.timestamp.map_or(since + 1, |at| at.max(since + 1)));
    }
}
