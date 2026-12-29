//! The newest rows of a transcript, kept while the file is unchanged, and a log line naming who
//! reads one transcript far too often.
//!
//! CDXC:SessionChat 2026-11-18 WHY:
//! GitHub #668 (gxserver 11.8.1, headless Linux): about 2.6 cores went to opening one idle 10 MB
//! coordinator transcript some 20 times a second, reading about 600 KB each time, while nothing
//! wrote to it; it stopped when the coordinator's open questions were answered. Many readers read a
//! transcript's tail with no check that the file changed (the coordinator drift check and the
//! notes under every message to a coordinator, the queue's lifecycle gate, notification bodies,
//! the question resend, the stall and delivery checks, the chat read), and which one looped there
//! was not found. Every `read_session_chat_tail_page` now answers from the last read of the same
//! rows while the file has the same identity, size and modified time, so an idle transcript costs
//! one `stat` however often it is asked; the answer is the one a new read would give, because the
//! rows decode from the file's bytes alone. And when one transcript is asked for more than
//! `HOT_READS` times in `HOT_WINDOW`, one warning names the callers and how many of the asks
//! actually read the file, so a loop like #668's names itself in gxserver.jsonl.
//! A file that only gained rows since costs the reading of those rows
//! (session_chat_tail_growth.rs).

use std::collections::HashMap;
use std::panic::Location;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::session_chat::{SessionChatTranscriptAgent, TranscriptFileVersion};
use crate::session_chat_tail::SessionChatTailPage;
use crate::session_chat_tail_growth::{grown_page, page_bytes, TailGrowth};

/// Total memory budget across all cached pages (`LIVE_PAGES_BYTES + HISTORICAL_PAGES_BYTES`).
/// Stays at 48 MiB so small servers keep bounded memory.
///
/// CDXC:SessionChat 2026-12-30 WHY:
/// A fixed 256-entry cap (`KEPT_ANSWERS`) fell over on servers with >256 open sessions: once 256
/// live tails filled the map, live tails LRU-thrashed even when only a few MiB of the 48 MiB
/// budget were used, and `trim()` immediately dropped every newly inserted historical page
/// (`before_offset: Some(_)`) because live tails already filled the cap. Live tails and older
/// history pages now hold separate byte-only budgets inside `KEPT_BYTES` (`36 MiB` live, `12 MiB`
/// historical), with per-entry overhead charged for empty/`NotFound` entries: live tails of
/// background chats never evict opened older history pages, backward history walks never evict
/// live tails, and >256 open chats stay cached while they fit in memory.
const KEPT_BYTES: u64 = 48 * 1024 * 1024;
/// Dedicated memory budget for historical (`before_offset: Some(_)`) pages inside `KEPT_BYTES`.
const HISTORICAL_PAGES_BYTES: u64 = KEPT_BYTES / 4;
/// Dedicated memory budget for live tail (`before_offset: None`) pages inside `KEPT_BYTES`.
const LIVE_PAGES_BYTES: u64 = KEPT_BYTES - HISTORICAL_PAGES_BYTES;
/// A live page taking more than this is large: large live pages are kept too (the heaviest
/// transcripts are the ones worth it, GitHub #668) within their own cap inside `LIVE_PAGES_BYTES`,
/// so they never push small live tails out.
const LARGE_PAGE_BYTES: u64 = LIVE_PAGES_BYTES / 4;
/// Room for two large live pages (an alternating pair of heavy transcripts each evicted the other
/// within half the cap, review of e31727594) while keeping at least `LIVE_PAGES_BYTES / 4` for
/// ordinary live tails; the one just kept is never evicted.
const LARGE_PAGES_BYTES: u64 = LIVE_PAGES_BYTES / 4 * 3;
/// What large live pages may hold once live tails pass `LIVE_PAGES_BYTES`, so ordinary live
/// pages in rotation are not evicted in turn with them (review of d53b95d78).
const LARGE_PAGES_WHEN_FULL: u64 = LIVE_PAGES_BYTES / 2;
/// Fixed per-entry overhead charged for every cached entry (HashMap bucket, `Key`, `Kept`, `Arc`,
/// `TailGrowth`) on top of `page_bytes` and path length, so empty or `NotFound` pages still count
/// against the byte budgets without needing a fixed entry-count cap.
const ENTRY_OVERHEAD_BYTES: u64 = 1024;
/// The rows a growing page may always hold: as many as its regular readers ask for. One read wider
/// than this (a chat being opened, a turn's first count) goes back to it unless asked for again.
const GROWING_ROWS: usize = 60;
/// Asks for one transcript within `HOT_WINDOW` past which its callers are logged.
const HOT_READS: u32 = 40;
const HOT_WINDOW: Duration = Duration::from_secs(10);
/// One warning per transcript at most this often.
const HOT_LOG_EVERY: Duration = Duration::from_secs(60);

/// Keyed without `limit` for most agents so a cached page with `limit >= requested` (or
/// `!has_more`) serves smaller-limit callers of the same transcript without duplicating entries or
/// re-reading disk. Codex applies `join_codex_thoughts` after `limit`, so slicing a wider joined
/// Codex page can drop reasoning text and shift `before_offset`; Codex entries stay keyed by exact
/// `limit`.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    agent: std::mem::Discriminant<SessionChatTranscriptAgent>,
    path: PathBuf,
    before_offset: Option<u64>,
    codex_limit: Option<usize>,
}

struct Kept {
    version: TranscriptFileVersion,
    /// `session_chat_pending_rewind_generation` when it was read: a rewind recorded or cleared
    /// since changes the page without touching the file.
    rewinds: u64,
    /// Byte size of any OMP local slash-command sidecar when the page was read (0 for non-Pi/OMP).
    omp_sidecar_len: u64,
    /// The `limit` this cached page was read with.
    limit: usize,
    /// Shared, so an exact-limit hit returns the Arc with zero cloning.
    page: std::sync::Arc<SessionChatTailPage>,
    /// The memory its rows take, for `KEPT_BYTES`.
    bytes: u64,
    /// What it needs to take in rows added to the file, when it can.
    growth: Option<TailGrowth>,
    /// The most rows asked for since the page was read or last grew.
    asked: usize,
    used: Instant,
}

impl Kept {
    /// The rows the page holds once it has grown for a reader of `limit` rows.
    fn grown_limit(&self, limit: usize) -> usize {
        let kept = if self.limit <= GROWING_ROWS {
            self.limit
        } else {
            self.asked.max(GROWING_ROWS)
        };
        kept.max(limit)
    }
}

fn can_satisfy_limit(
    agent: SessionChatTranscriptAgent,
    entry: &Kept,
    requested_limit: usize,
) -> bool {
    if agent == SessionChatTranscriptAgent::Codex {
        return entry.limit == requested_limit;
    }
    if entry.limit >= requested_limit {
        return true;
    }
    if requested_limit > 0 && entry.limit > 0 {
        return matches!(
            &*entry.page,
            SessionChatTailPage::NotFound
                | SessionChatTailPage::Page {
                    has_more: false,
                    ..
                }
        );
    }
    false
}

fn slice_cached_page(
    agent: SessionChatTranscriptAgent,
    page: &std::sync::Arc<SessionChatTailPage>,
    cached_limit: usize,
    requested_limit: usize,
    before_offset: Option<u64>,
    file_size: u64,
    strip_live_fields: bool,
) -> std::sync::Arc<SessionChatTailPage> {
    let strip =
        |page: &std::sync::Arc<SessionChatTailPage>| -> std::sync::Arc<SessionChatTailPage> {
            if !strip_live_fields {
                return page.clone();
            }
            match &**page {
                SessionChatTailPage::NotFound => page.clone(),
                SessionChatTailPage::Page {
                    codex_stats: None,
                    lifecycle: None,
                    ..
                } => page.clone(),
                SessionChatTailPage::Page {
                    messages,
                    has_more,
                    before_offset,
                    ..
                } => std::sync::Arc::new(SessionChatTailPage::Page {
                    codex_stats: None,
                    messages: messages.clone(),
                    lifecycle: None,
                    has_more: *has_more,
                    before_offset: *before_offset,
                }),
            }
        };
    if agent == SessionChatTranscriptAgent::Codex || requested_limit >= cached_limit {
        return strip(page);
    }
    match &**page {
        SessionChatTailPage::NotFound => page.clone(),
        SessionChatTailPage::Page {
            codex_stats,
            messages,
            lifecycle,
            before_offset: cached_before,
            ..
        } => {
            if requested_limit == 0 {
                return std::sync::Arc::new(SessionChatTailPage::Page {
                    codex_stats: if strip_live_fields {
                        None
                    } else {
                        codex_stats.clone()
                    },
                    messages: Vec::new(),
                    lifecycle: if strip_live_fields {
                        None
                    } else {
                        lifecycle.clone()
                    },
                    has_more: false,
                    before_offset: before_offset.unwrap_or(file_size).min(file_size),
                });
            }
            let mut skip = messages.len().saturating_sub(requested_limit);
            if matches!(
                agent,
                SessionChatTranscriptAgent::Pi | SessionChatTranscriptAgent::CommandCode
            ) {
                while skip > 0 && messages[skip - 1].byte_offset == messages[skip].byte_offset {
                    skip -= 1;
                }
            }
            if skip == 0 {
                return strip(page);
            }
            let sliced = messages[skip..].to_vec();
            let sliced_before = sliced
                .first()
                .and_then(|message| message.byte_offset)
                .unwrap_or(*cached_before);
            std::sync::Arc::new(SessionChatTailPage::Page {
                codex_stats: if strip_live_fields {
                    None
                } else {
                    codex_stats.clone()
                },
                messages: sliced,
                lifecycle: if strip_live_fields {
                    None
                } else {
                    lifecycle.clone()
                },
                has_more: true,
                before_offset: sliced_before,
            })
        }
    }
}

fn kept() -> &'static Mutex<HashMap<Key, Kept>> {
    static KEPT: OnceLock<Mutex<HashMap<Key, Kept>>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// `read`'s page of `path`, or the shared (or sliced) cached page while the file is unchanged
/// since. A file that cannot be stat'ed, and a read that fails, are never kept.
pub(crate) fn tail_page(
    agent: SessionChatTranscriptAgent,
    path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    caller: &'static Location<'static>,
    read: impl FnOnce() -> std::io::Result<(SessionChatTailPage, Option<TailGrowth>)>,
) -> std::io::Result<std::sync::Arc<SessionChatTailPage>> {
    let tail = before_offset.is_none();
    let Ok(version) = crate::session_chat::read_transcript_file_version(path) else {
        note_read(path, caller, true, tail);
        return read().map(|(page, _)| std::sync::Arc::new(page));
    };
    let rewinds = crate::session_chat_rewind_state::session_chat_pending_rewind_generation();
    let omp_sidecar_len = if agent == SessionChatTranscriptAgent::Pi {
        crate::session_chat_omp_local::sidecar_len_for_transcript(path)
    } else {
        0
    };
    let key = Key {
        agent: std::mem::discriminant(&agent),
        path: path.to_path_buf(),
        before_offset,
        codex_limit: (agent == SessionChatTranscriptAgent::Codex).then_some(limit),
    };
    if let Ok(mut kept) = kept().lock() {
        let hit_key = if kept.get(&key).is_some_and(|entry| {
            entry.version == version
                && entry.rewinds == rewinds
                && entry.omp_sidecar_len == omp_sidecar_len
                && can_satisfy_limit(agent, entry, limit)
        }) {
            Some((key.clone(), false))
        } else if before_offset == Some(version.size)
            && agent != SessionChatTranscriptAgent::Codex
            && !(agent == SessionChatTranscriptAgent::Pi && omp_sidecar_len > 0)
        {
            // A `read_history(..., before = file_len)` request (e.g. `session_links` incremental
            // tail scan) asks for the newest rows ending at EOF with live fields omitted; reuse
            // the live tail cache entry directly instead of re-reading from disk.
            let live_key = Key {
                before_offset: None,
                ..key.clone()
            };
            kept.get(&live_key)
                .is_some_and(|entry| {
                    entry.version == version
                        && entry.rewinds == rewinds
                        && entry.omp_sidecar_len == omp_sidecar_len
                        && can_satisfy_limit(agent, entry, limit)
                })
                .then_some((live_key, true))
        } else {
            None
        };
        if let Some((hit_key, strip_live_fields)) = hit_key {
            if let Some(entry) = kept.get_mut(&hit_key) {
                entry.used = Instant::now();
                entry.asked = entry.asked.max(limit);
                let cached_limit = entry.limit;
                let page = entry.page.clone();
                drop(kept);
                note_read(path, caller, false, tail);
                return Ok(slice_cached_page(
                    agent,
                    &page,
                    cached_limit,
                    limit,
                    before_offset,
                    version.size,
                    strip_live_fields,
                ));
            }
        }
    }
    note_read(path, caller, true, tail);
    if let Some(page) = grow(agent, limit, &key, &version, rewinds) {
        return Ok(page);
    }
    if before_offset == Some(version.size)
        && agent != SessionChatTranscriptAgent::Codex
        && !(agent == SessionChatTranscriptAgent::Pi && omp_sidecar_len > 0)
    {
        let live_key = Key {
            before_offset: None,
            ..key.clone()
        };
        if let Some(page) = grow(agent, limit, &live_key, &version, rewinds) {
            return Ok(slice_cached_page(
                agent,
                &page,
                limit,
                limit,
                before_offset,
                version.size,
                true,
            ));
        }
    }
    let (page, growth) = read()?;
    let shared = std::sync::Arc::new(page);
    // Still the file (and the rewinds) that was read: a change during the read keeps nothing.
    let current_sidecar_len = if agent == SessionChatTranscriptAgent::Pi {
        crate::session_chat_omp_local::sidecar_len_for_transcript(path)
    } else {
        0
    };
    if crate::session_chat::read_transcript_file_version(path)
        .ok()
        .as_ref()
        == Some(&version)
        && crate::session_chat_rewind_state::session_chat_pending_rewind_generation() == rewinds
        && current_sidecar_len == omp_sidecar_len
    {
        let bytes = entry_bytes(&key, &shared);
        // A page larger than its tier's budget is never kept.
        let max_entry_bytes = if tail {
            LIVE_PAGES_BYTES
        } else {
            HISTORICAL_PAGES_BYTES
        };
        if bytes <= max_entry_bytes {
            if let Ok(mut kept) = kept().lock() {
                // Earlier versions of a growing transcript can never hit again; drop them right
                // away so dead pages do not linger in memory until `KEPT_BYTES` fills.
                kept.retain(|existing_key, existing| {
                    existing_key.path != key.path
                        || (existing.version == version
                            && existing.omp_sidecar_len == omp_sidecar_len)
                });
                // Never downgrade an already-cached wider page for the exact same file version.
                let keep_existing = kept.get(&key).is_some_and(|existing| {
                    existing.version == version
                        && existing.rewinds == rewinds
                        && existing.omp_sidecar_len == omp_sidecar_len
                        && existing.limit >= limit
                });
                if !keep_existing {
                    kept.insert(
                        key.clone(),
                        Kept {
                            version,
                            rewinds,
                            omp_sidecar_len,
                            limit,
                            page: shared.clone(),
                            bytes,
                            growth,
                            asked: limit,
                            used: Instant::now(),
                        },
                    );
                    trim(&mut kept, &key);
                }
            }
        }
    }
    Ok(shared)
}

/// BLOCKING (a read of the added rows). The newest `limit` rows for `key` from the page kept of a
/// shorter version of the same file, with the rows added since; that page takes the older one's
/// place. `None` when the page has to be read from the file.
fn grow(
    agent: SessionChatTranscriptAgent,
    limit: usize,
    key: &Key,
    version: &TranscriptFileVersion,
    rewinds: u64,
) -> Option<std::sync::Arc<SessionChatTailPage>> {
    let (page, growth, from, kept_limit) = {
        let kept = kept().lock().ok()?;
        let entry = kept.get(key).filter(|entry| {
            entry.version.identity == version.identity
                && entry.version.size < version.size
                && entry.rewinds == rewinds
                && can_satisfy_limit(agent, entry, limit)
        })?;
        let growth = entry.growth.clone()?;
        let kept_limit = entry.grown_limit(limit);
        (entry.page.clone(), growth, entry.version.size, kept_limit)
    };
    let to = version.size;
    let path = &key.path;
    let (page, growth) = grown_page(agent, path, &page, &growth, kept_limit, from, to)?;
    // The same file still, longer or not: what lands meanwhile is the next look's.
    crate::session_chat::read_transcript_file_version(path)
        .ok()
        .filter(|now| now.identity == version.identity && now.size >= version.size)?;
    let page = std::sync::Arc::new(page);
    let answer = slice_cached_page(agent, &page, kept_limit, limit, None, version.size, false);
    let bytes = entry_bytes(key, &page);
    if bytes > LIVE_PAGES_BYTES {
        return Some(answer);
    }
    if let Ok(mut kept) = kept().lock() {
        // Another reader may have kept a newer page meanwhile.
        let newer = kept.get(key).is_some_and(|entry| {
            entry.version.identity == version.identity && entry.version.size >= version.size
        });
        if !newer {
            retain_compatible_historical_entries(&mut kept, key, from, version, rewinds);
            let entry = Kept {
                version: version.clone(),
                rewinds,
                // Only a Pi page has one, and those never grow.
                omp_sidecar_len: 0,
                limit: kept_limit,
                bytes,
                page,
                growth: Some(growth),
                asked: limit,
                used: Instant::now(),
            };
            kept.insert(key.clone(), entry);
            trim(&mut kept, key);
        }
    }
    Some(answer)
}

/// `grown_page` proved the append was strictly linear (same inode, matching seam, no branch
/// retraction, no leaf marker, no queue op, same rewind generation), so cached historical pages
/// strictly before `from` remain exact for `version` while stale live/mismatched entries drop.
fn retain_compatible_historical_entries(
    kept: &mut HashMap<Key, Kept>,
    key: &Key,
    from: u64,
    version: &TranscriptFileVersion,
    rewinds: u64,
) {
    kept.retain(|existing_key, existing| {
        if existing_key.path != key.path {
            return true;
        }
        if existing_key.agent == key.agent
            && existing_key.before_offset.is_some_and(|off| off <= from)
            && existing.version.identity == version.identity
            && existing.version.size == from
            && existing.rewinds == rewinds
        {
            existing.version = version.clone();
            return true;
        }
        false
    });
}

fn entry_bytes(key: &Key, page: &SessionChatTailPage) -> u64 {
    page_bytes(page)
        .saturating_add(ENTRY_OVERHEAD_BYTES)
        .saturating_add(key.path.as_os_str().len() as u64)
}

/// Drops answers past the memory budgets while keeping live tails (`before_offset: None`) and
/// historical pages (`before_offset: Some(_)`) strictly isolated inside `KEPT_BYTES` (48 MiB):
/// - Historical pages live in their own `HISTORICAL_PAGES_BYTES` (12 MiB) budget: live-tail
///   inserts never evict opened older history pages, and historical inserts only evict older
///   historical pages (never live tails).
/// - Live tails live in their own `LIVE_PAGES_BYTES` (36 MiB) budget with no fixed count cap:
///   large live pages (`> LARGE_PAGE_BYTES`) trim first past `LARGE_PAGES_BYTES` /
///   `LARGE_PAGES_WHEN_FULL`, then LRU live tails, never evicting `inserted`.
fn trim(kept: &mut HashMap<Key, Kept>, inserted: &Key) {
    if inserted.before_offset.is_some() {
        loop {
            let historical_bytes = kept
                .iter()
                .filter(|(key, _)| key.before_offset.is_some())
                .fold(0u64, |sum, (_, entry)| sum.saturating_add(entry.bytes));
            if historical_bytes <= HISTORICAL_PAGES_BYTES {
                return;
            }
            let Some(oldest) = kept
                .iter()
                .filter(|(key, _)| *key != inserted && key.before_offset.is_some())
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            kept.remove(&oldest);
        }
    }
    loop {
        let mut live_bytes = 0u64;
        let mut large_live_bytes = 0u64;
        for (key, entry) in kept.iter() {
            if key.before_offset.is_none() {
                live_bytes = live_bytes.saturating_add(entry.bytes);
                if entry.bytes > LARGE_PAGE_BYTES {
                    large_live_bytes = large_live_bytes.saturating_add(entry.bytes);
                }
            }
        }
        let over_live = live_bytes > LIVE_PAGES_BYTES;
        let only_large_live = large_live_bytes > LARGE_PAGES_BYTES
            || (over_live && large_live_bytes > LARGE_PAGES_WHEN_FULL);
        if !over_live && !only_large_live {
            return;
        }
        let oldest = if only_large_live {
            kept.iter()
                .filter(|(key, entry)| {
                    *key != inserted
                        && key.before_offset.is_none()
                        && entry.bytes > LARGE_PAGE_BYTES
                })
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
                .or_else(|| {
                    over_live
                        .then(|| {
                            kept.iter()
                                .filter(|(key, _)| *key != inserted && key.before_offset.is_none())
                                .min_by_key(|(_, entry)| entry.used)
                                .map(|(key, _)| key.clone())
                        })
                        .flatten()
                })
        } else {
            kept.iter()
                .filter(|(key, _)| *key != inserted && key.before_offset.is_none())
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
        };
        let Some(oldest) = oldest else {
            return;
        };
        kept.remove(&oldest);
    }
}

#[derive(Default)]
struct Asks {
    window_start: Option<Instant>,
    asks: u32,
    reads: u32,
    callers: HashMap<&'static Location<'static>, u32>,
    logged: Option<Instant>,
}

#[derive(Default)]
struct AsksState {
    by_path: HashMap<PathBuf, Asks>,
    last_pruned: Option<Instant>,
}

fn asks() -> &'static Mutex<AsksState> {
    static ASKS: OnceLock<Mutex<AsksState>> = OnceLock::new();
    ASKS.get_or_init(Default::default)
}

/// Counts one ask for `path` by `caller` (`read` when the file was actually read), and logs the
/// callers once the transcript is asked for more than `HOT_READS` times in `HOT_WINDOW`. Only
/// asks for the newest rows (`tail`) count: walking back through older pages (a turn's work, a
/// delivery check, history) asks many times in a row by design.
pub(crate) fn note_read(path: &Path, caller: &'static Location<'static>, read: bool, tail: bool) {
    if !tail {
        return;
    }
    let now = Instant::now();
    let Ok(mut state) = asks().lock() else {
        return;
    };
    // Transcripts nobody read for a while are forgotten at most once per `HOT_LOG_EVERY`, so
    // servers with >256 active chats do not scan the whole map on every `note_read` call.
    if state.by_path.len() > 256
        && state
            .last_pruned
            .is_none_or(|pruned| now.duration_since(pruned) >= HOT_LOG_EVERY)
    {
        state.last_pruned = Some(now);
        state.by_path.retain(|_, entry| {
            entry
                .window_start
                .is_some_and(|start| now.duration_since(start) < HOT_LOG_EVERY)
        });
    }
    let entry = state.by_path.entry(path.to_path_buf()).or_default();
    if entry
        .window_start
        .is_none_or(|start| now.duration_since(start) >= HOT_WINDOW)
    {
        entry.window_start = Some(now);
        entry.asks = 0;
        entry.reads = 0;
        entry.callers.clear();
    }
    entry.asks += 1;
    if read {
        entry.reads += 1;
    }
    *entry.callers.entry(caller).or_default() += 1;
    if entry.asks <= HOT_READS
        || entry
            .logged
            .is_some_and(|logged| now.duration_since(logged) < HOT_LOG_EVERY)
    {
        return;
    }
    entry.logged = Some(now);
    let mut callers: Vec<(String, u32)> = entry
        .callers
        .iter()
        .map(|(location, count)| (format!("{}:{}", location.file(), location.line()), *count))
        .collect();
    callers.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let details = json!({
        "transcript": path.file_name().map(|name| name.to_string_lossy().to_string()),
        "asks": entry.asks,
        "reads": entry.reads,
        "windowSeconds": HOT_WINDOW.as_secs(),
        "callers": callers
            .into_iter()
            .map(|(location, count)| json!({ "at": location, "asks": count }))
            .collect::<Vec<_>>(),
    });
    drop(state);
    let _ = logger().log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "sessionChatTranscriptReadOften".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    });
}

/// Under test the log lives in a temporary home instead of the user's own.
fn logger() -> &'static GxserverLogger {
    static LOGGER: OnceLock<GxserverLogger> = OnceLock::new();
    LOGGER.get_or_init(|| {
        #[cfg(test)]
        let home = Some(
            std::env::temp_dir().join(format!("gxserver-tail-cache-tests-{}", std::process::id())),
        );
        #[cfg(not(test))]
        let home = None;
        GxserverLogger::new(crate::paths::get_gxserver_paths(home))
    })
}

#[cfg(test)]
#[path = "session_chat_tail_cache_budget_tests.rs"]
mod budget_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_tail::read_session_chat_tail_page;
    use serde_json::json;

    #[test]
    fn before_offset_at_eof_reuses_live_tail_cache_with_live_fields_stripped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("eof-reuse.jsonl");
        let u1 = json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "timestamp": "2026-12-28T10:00:00.000Z",
            "message": {"role": "user", "content": "hello"}
        });
        let a1 = json!({
            "type": "assistant",
            "uuid": "a1",
            "parentUuid": "u1",
            "timestamp": "2026-12-28T10:00:01.000Z",
            "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "world"}]}
        });
        let content = format!("{u1}\n{a1}\n");
        std::fs::write(&path, &content).unwrap();
        let len = content.len() as u64;

        let live = read_session_chat_tail_page(SessionChatTranscriptAgent::Claude, &path, 10, None)
            .unwrap();
        let at_eof =
            read_session_chat_tail_page(SessionChatTranscriptAgent::Claude, &path, 10, Some(len))
                .unwrap();
        let (
            SessionChatTailPage::Page {
                messages: live_msgs,
                ..
            },
            SessionChatTailPage::Page {
                messages: eof_msgs,
                lifecycle,
                codex_stats,
                ..
            },
        ) = (&*live, &*at_eof)
        else {
            panic!("expected Page");
        };
        assert_eq!(live_msgs.len(), eof_msgs.len());
        assert!(lifecycle.is_none());
        assert!(codex_stats.is_none());
    }

    #[test]
    fn retain_compatible_historical_entries_keeps_exact_historical_pages_and_drops_mismatched() {
        let path = PathBuf::from("/tmp/linear-growth.jsonl");
        let agent = std::mem::discriminant(&SessionChatTranscriptAgent::Claude);
        let v1 = TranscriptFileVersion {
            identity: "1:42".to_string(),
            size: 1000,
            mtime_ms: 10,
            ctime_ms: 10,
        };
        let v2 = TranscriptFileVersion {
            identity: "1:42".to_string(),
            size: 1200,
            mtime_ms: 20,
            ctime_ms: 20,
        };
        let make_kept = |version: TranscriptFileVersion, rewinds: u64| Kept {
            version,
            rewinds,
            omp_sidecar_len: 0,
            limit: 20,
            page: std::sync::Arc::new(SessionChatTailPage::NotFound),
            bytes: 0,
            growth: None,
            asked: 20,
            used: Instant::now(),
        };
        let live_key = Key {
            agent,
            path: path.clone(),
            before_offset: None,
            codex_limit: None,
        };
        let hist_ok = Key {
            agent,
            path: path.clone(),
            before_offset: Some(500),
            codex_limit: None,
        };
        let hist_stale_rewinds = Key {
            agent,
            path: path.clone(),
            before_offset: Some(600),
            codex_limit: None,
        };
        let hist_wrong_inode = Key {
            agent,
            path: path.clone(),
            before_offset: Some(700),
            codex_limit: None,
        };
        let mut map = HashMap::new();
        map.insert(live_key.clone(), make_kept(v1.clone(), 3));
        map.insert(hist_ok.clone(), make_kept(v1.clone(), 3));
        map.insert(hist_stale_rewinds.clone(), make_kept(v1.clone(), 2));
        map.insert(
            hist_wrong_inode.clone(),
            make_kept(
                TranscriptFileVersion {
                    identity: "1:99".to_string(),
                    ..v1
                },
                3,
            ),
        );

        retain_compatible_historical_entries(&mut map, &live_key, 1000, &v2, 3);
        assert!(!map.contains_key(&live_key));
        assert_eq!(map.get(&hist_ok).map(|e| &e.version), Some(&v2));
        assert!(!map.contains_key(&hist_stale_rewinds));
        assert!(!map.contains_key(&hist_wrong_inode));
    }
}
