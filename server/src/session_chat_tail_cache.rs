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

/// The bytes the rows of the kept answers may take together; the oldest go first past it.
const KEPT_BYTES: u64 = 48 * 1024 * 1024;
/// A page taking more than this is large: large pages are kept too (the heaviest transcripts
/// are the ones worth it, GitHub #668) but within their own budget, `LARGE_PAGES_BYTES`, so they
/// never push small ones out.
const LARGE_PAGE_BYTES: u64 = KEPT_BYTES / 4;
/// Room for two large pages (an alternating pair of heavy transcripts each evicted the other
/// within half the cap, review of e31727594); the one just kept is never evicted.
const LARGE_PAGES_BYTES: u64 = KEPT_BYTES / 4 * 3;
/// What large live pages may hold once the whole cache is over `KEPT_BYTES`, so ordinary live
/// pages in rotation are not evicted in turn with them (review of d53b95d78).
const LARGE_PAGES_WHEN_FULL: u64 = KEPT_BYTES / 2;
/// Sub-budget for historical (`before_offset: Some(_)`) pages inside `KEPT_BYTES`, so backward
/// history walks and delivery scans never evict live tails out of the cache.
const HISTORICAL_PAGES_BYTES: u64 = KEPT_BYTES / 4;
const HISTORICAL_PAGES_MAX: usize = 64;
/// The answers kept at most, whatever their size (`KEPT_BYTES` bounds the memory).
const KEPT_ANSWERS: usize = 256;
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
) -> std::sync::Arc<SessionChatTailPage> {
    if agent == SessionChatTranscriptAgent::Codex || requested_limit >= cached_limit {
        return page.clone();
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
                    codex_stats: codex_stats.clone(),
                    messages: Vec::new(),
                    lifecycle: lifecycle.clone(),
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
                return page.clone();
            }
            let sliced = messages[skip..].to_vec();
            let sliced_before = sliced
                .first()
                .and_then(|message| message.byte_offset)
                .unwrap_or(*cached_before);
            std::sync::Arc::new(SessionChatTailPage::Page {
                codex_stats: codex_stats.clone(),
                messages: sliced,
                lifecycle: lifecycle.clone(),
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
        if let Some(entry) = kept.get_mut(&key).filter(|entry| {
            entry.version == version
                && entry.rewinds == rewinds
                && entry.omp_sidecar_len == omp_sidecar_len
                && can_satisfy_limit(agent, entry, limit)
        }) {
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
            ));
        }
    }
    note_read(path, caller, true, tail);
    if let Some(page) = grow(agent, limit, &key, &version, rewinds) {
        return Ok(page);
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
        let bytes = page_bytes(&shared);
        // A page larger than its tier's budget is never kept.
        let max_entry_bytes = if tail {
            KEPT_BYTES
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
    let answer = slice_cached_page(agent, &page, kept_limit, limit, None, version.size);
    let bytes = page_bytes(&page);
    if bytes > KEPT_BYTES {
        return Some(answer);
    }
    if let Ok(mut kept) = kept().lock() {
        // Another reader may have kept a newer page meanwhile.
        let newer = kept.get(key).is_some_and(|entry| {
            entry.version.identity == version.identity && entry.version.size >= version.size
        });
        if !newer {
            kept.retain(|existing, _| existing.path != key.path);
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

/// Drops answers past the budgets while ensuring historical (`before_offset: Some(_)`) backward
/// walks NEVER evict live tails (`before_offset: None`):
/// - Historical pages are capped at `HISTORICAL_PAGES_BYTES` and `HISTORICAL_PAGES_MAX`.
/// - When a historical insert would push the whole cache over `KEPT_BYTES` or `KEPT_ANSWERS`, only
///   other historical pages are evicted; if none remain, the historical insert itself is dropped.
/// - When a live tail insert pushes the cache over budget, historical pages are evicted first,
///   then large live pages past `LARGE_PAGES_BYTES` / `LARGE_PAGES_WHEN_FULL`, then LRU live tails
///   (never `inserted`).
fn trim(kept: &mut HashMap<Key, Kept>, inserted: &Key) {
    let inserted_historical = inserted.before_offset.is_some();
    loop {
        let mut total_bytes = 0u64;
        let mut large_live_bytes = 0u64;
        let mut historical_bytes = 0u64;
        let mut historical_count = 0usize;
        for (key, entry) in kept.iter() {
            total_bytes = total_bytes.saturating_add(entry.bytes);
            if key.before_offset.is_some() {
                historical_bytes = historical_bytes.saturating_add(entry.bytes);
                historical_count += 1;
            } else if entry.bytes > LARGE_PAGE_BYTES {
                large_live_bytes = large_live_bytes.saturating_add(entry.bytes);
            }
        }
        let over_historical =
            historical_bytes > HISTORICAL_PAGES_BYTES || historical_count > HISTORICAL_PAGES_MAX;
        let over_total = kept.len() > KEPT_ANSWERS || total_bytes > KEPT_BYTES;
        let only_large_live = !inserted_historical
            && (large_live_bytes > LARGE_PAGES_BYTES
                || (total_bytes > KEPT_BYTES && large_live_bytes > LARGE_PAGES_WHEN_FULL));
        if !over_historical && !over_total && !only_large_live {
            return;
        }
        let evict_historical_first =
            over_historical || inserted_historical || (over_total && historical_count > 0);
        if evict_historical_first {
            if let Some(oldest) = kept
                .iter()
                .filter(|(key, _)| *key != inserted && key.before_offset.is_some())
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            {
                kept.remove(&oldest);
                continue;
            }
            if inserted_historical {
                kept.remove(inserted);
                return;
            }
        }
        let Some(oldest) = kept
            .iter()
            .filter(|(key, entry)| {
                *key != inserted
                    && key.before_offset.is_none()
                    && (!only_large_live || entry.bytes > LARGE_PAGE_BYTES)
            })
            .min_by_key(|(_, entry)| entry.used)
            .map(|(key, _)| key.clone())
        else {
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

fn asks() -> &'static Mutex<HashMap<PathBuf, Asks>> {
    static ASKS: OnceLock<Mutex<HashMap<PathBuf, Asks>>> = OnceLock::new();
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
    let Ok(mut asks) = asks().lock() else {
        return;
    };
    // Transcripts nobody read for a while are forgotten.
    if asks.len() > 256 {
        asks.retain(|_, entry| {
            entry
                .window_start
                .is_some_and(|start| now.duration_since(start) < HOT_LOG_EVERY)
        });
    }
    let entry = asks.entry(path.to_path_buf()).or_default();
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
    callers.sort_by(|a, b| b.1.cmp(&a.1));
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
    drop(asks);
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
