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
use crate::session_chat::{
    DecodePictures, SessionChatBlock, SessionChatRole, SessionChatTranscriptAgent,
    TranscriptFileVersion,
};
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
    /// Separates picture-skipping (`false`) from picture-resolving (`true`: `ExistingOnly`/`Save`)
    /// entries so a small `ExistingOnly`/`Save` reader and a wider `Skip` reader coexist on an
    /// idle transcript without evicting each other (GitHub #668).
    pictures_resolved: bool,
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
    /// Whether this cached page materialized inline transcript pictures (`Save`), resolved only
    /// already-saved ones (`ExistingOnly`), or skipped them (`Skip`).
    pictures: DecodePictures,
    /// `session_chat_files::saved_picture_generation()` when this page was decoded; invalidates
    /// cached `ExistingOnly` entries when any picture is written to `<data>/i/`.
    picture_gen: u64,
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

#[cfg(test)]
type KeptCache = std::sync::Arc<Mutex<HashMap<Key, Kept>>>;

#[cfg(test)]
std::thread_local! {
    static TEST_KEPT: std::cell::RefCell<Option<KeptCache>> =
        const { std::cell::RefCell::new(None) };
}

fn with_kept<R>(f: impl FnOnce(&Mutex<HashMap<Key, Kept>>) -> R) -> R {
    #[cfg(test)]
    if let Some(cache) = TEST_KEPT.with(|slot| slot.borrow().clone()) {
        return f(&cache);
    }
    f(kept())
}

/// Whether a cached page satisfies a request asking for `wanted` at `picture_gen`.
/// - `Skip` can reuse any cached page (even `Save`, avoiding a second disk read).
/// - `ExistingOnly` can reuse a live `Save` entry (whose `<data>/i/` files still exist) or an
///   `ExistingOnly` entry captured at the same `saved_picture_generation()` whose files still exist.
/// - `Save` only hits a `Save` entry whose `<data>/i/` extracted files still exist on disk, so an
///   unopened chat (`Skip`/`ExistingOnly`) opened later re-decodes and saves its pictures, and a
///   file removed from `<data>/i/` is restored when the chat is read again.
fn entry_satisfies_pictures(entry: &Kept, wanted: DecodePictures, picture_gen: u64) -> bool {
    match wanted {
        DecodePictures::Skip => true,
        DecodePictures::ExistingOnly => match entry.pictures {
            DecodePictures::Save => all_extracted_pictures_exist(&entry.page),
            DecodePictures::ExistingOnly => {
                entry.picture_gen == picture_gen && all_extracted_pictures_exist(&entry.page)
            }
            DecodePictures::Skip => false,
        },
        DecodePictures::Save => {
            entry.pictures == DecodePictures::Save && all_extracted_pictures_exist(&entry.page)
        }
    }
}

/// Verifies every transcript-extracted picture (`tool-…`, `ghostex-paste-…`) referenced in `page`
/// still exists on disk.
fn all_extracted_pictures_exist(page: &SessionChatTailPage) -> bool {
    let SessionChatTailPage::Page { messages, .. } = page else {
        return true;
    };
    for message in messages {
        for block in &message.blocks {
            match block {
                SessionChatBlock::ImageRef {
                    path: Some(path), ..
                } if crate::session_chat_files::is_extracted_picture_path(path)
                    && !Path::new(path).is_file() =>
                {
                    return false;
                }
                SessionChatBlock::Text { text }
                    if message.role == SessionChatRole::User
                        && text.contains("ghostex-paste-")
                        && !all_pasted_picture_markers_exist(text) =>
                {
                    return false;
                }
                _ => {}
            }
        }
    }
    true
}

fn all_pasted_picture_markers_exist(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find("[Image #") {
        let after = &rest[at + "[Image #".len()..];
        let Some(bracket) = after.find("](") else {
            break;
        };
        let path_start = &after[bracket + 2..];
        let Some(close) = path_start.find(')') else {
            break;
        };
        let candidate = &path_start[..close];
        if crate::session_chat_files::is_extracted_picture_path(candidate)
            && !Path::new(candidate).is_file()
        {
            return false;
        }
        rest = &path_start[close + 1..];
    }
    true
}

/// `read`'s page of `path`, or the shared (or sliced) cached page while the file is unchanged
/// since. A file that cannot be stat'ed, and a read that fails, are never kept.
pub(crate) fn tail_page(
    agent: SessionChatTranscriptAgent,
    path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    pictures: DecodePictures,
    caller: &'static Location<'static>,
    read: impl FnOnce() -> std::io::Result<(SessionChatTailPage, Option<TailGrowth>)>,
) -> std::io::Result<std::sync::Arc<SessionChatTailPage>> {
    let tail = before_offset.is_none();
    let Ok(version) = crate::session_chat::read_transcript_file_version(path) else {
        note_read(path, caller, true, tail);
        return read().map(|(page, _)| std::sync::Arc::new(page));
    };
    let rewinds = crate::session_chat_rewind_state::session_chat_pending_rewind_generation();
    let picture_gen = crate::session_chat_files::saved_picture_generation();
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
        pictures_resolved: pictures != DecodePictures::Skip,
    };
    let find_hit = |kept: &HashMap<Key, Kept>, base: &Key| -> Option<Key> {
        let matches = |entry: &Kept| {
            entry.version == version
                && entry.rewinds == rewinds
                && entry.omp_sidecar_len == omp_sidecar_len
                && can_satisfy_limit(agent, entry, limit)
                && entry_satisfies_pictures(entry, pictures, picture_gen)
        };
        if kept.get(base).is_some_and(matches) {
            return Some(base.clone());
        }
        if pictures == DecodePictures::Skip {
            let resolved = Key {
                pictures_resolved: true,
                ..base.clone()
            };
            if kept.get(&resolved).is_some_and(matches) {
                return Some(resolved);
            }
        }
        None
    };
    let hit = with_kept(|cache| {
        let Ok(mut kept) = cache.lock() else {
            return None;
        };
        let hit_key = if let Some(hit) = find_hit(&kept, &key) {
            Some((hit, false))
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
            find_hit(&kept, &live_key).map(|hit| (hit, true))
        } else {
            None
        };
        let (hit_key, strip_live_fields) = hit_key?;
        let entry = kept.get_mut(&hit_key)?;
        entry.used = Instant::now();
        entry.asked = entry.asked.max(limit);
        Some((entry.limit, entry.page.clone(), strip_live_fields))
    });
    if let Some((cached_limit, page, strip_live_fields)) = hit {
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
    note_read(path, caller, true, tail);
    if let Some(page) = grow(agent, limit, &key, &version, rewinds, pictures, picture_gen) {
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
        if let Some(page) = grow(
            agent,
            limit,
            &live_key,
            &version,
            rewinds,
            pictures,
            picture_gen,
        ) {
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
    let stored_picture_gen = if pictures == DecodePictures::Save {
        crate::session_chat_files::saved_picture_generation()
    } else {
        picture_gen
    };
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
            with_kept(|cache| {
                if let Ok(mut kept) = cache.lock() {
                    // Earlier versions of a growing transcript can never hit again; drop them right
                    // away so dead pages do not linger in memory until `KEPT_BYTES` fills, sparing
                    // only the sibling `pictures_resolved` slot when it can still grow incrementally
                    // to `version`.
                    kept.retain(|existing_key, existing| {
                        existing_key.path != key.path
                            || (existing.version == version
                                && existing.omp_sidecar_len == omp_sidecar_len)
                            || is_compatible_sibling_slot(
                                existing_key,
                                existing,
                                &key,
                                &version,
                                rewinds,
                                omp_sidecar_len,
                            )
                    });
                    let now_picture_gen = crate::session_chat_files::saved_picture_generation();
                    // Never downgrade an already-cached wider page for the exact same file version,
                    // except when upgrading picture mode or refreshing stale/missing pictures. A wider
                    // non-`Save` read still replaces a narrower `Save` page so repeated wide reads on
                    // an idle chat stay cached (GitHub #668).
                    let keep_existing = kept.get(&key).is_some_and(|existing| {
                        existing.version == version
                            && existing.rewinds == rewinds
                            && existing.omp_sidecar_len == omp_sidecar_len
                            && existing.limit >= limit
                            && entry_satisfies_pictures(existing, pictures, now_picture_gen)
                    });
                    if !keep_existing {
                        kept.insert(
                            key.clone(),
                            Kept {
                                version,
                                rewinds,
                                omp_sidecar_len,
                                limit,
                                pictures,
                                picture_gen: stored_picture_gen,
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
            });
        }
    }
    Ok(shared)
}

/// BLOCKING (a read of the added rows). The newest `limit` rows for `key` from the page kept of a
/// shorter version of the same file, with the rows added since; that page takes the older one's
/// place so subsequent reads on an idle file stay cached (GitHub #668). A later `Save` read will
/// upgrade a `Skip`/`ExistingOnly` entry once when the chat is opened. `None` when the page has to
/// be read from the file.
fn grow(
    agent: SessionChatTranscriptAgent,
    limit: usize,
    key: &Key,
    version: &TranscriptFileVersion,
    rewinds: u64,
    pictures: DecodePictures,
    picture_gen: u64,
) -> Option<std::sync::Arc<SessionChatTailPage>> {
    let (page, growth, from, kept_limit) = with_kept(|cache| {
        let kept = cache.lock().ok()?;
        let can_grow = |entry: &&Kept| {
            entry.version.identity == version.identity
                && entry.version.size < version.size
                && entry.rewinds == rewinds
                && entry.growth.is_some()
                && can_satisfy_limit(agent, entry, limit)
                && entry_satisfies_pictures(entry, pictures, picture_gen)
        };
        let entry = kept.get(key).filter(can_grow).or_else(|| {
            (pictures == DecodePictures::Skip)
                .then(|| {
                    let resolved = Key {
                        pictures_resolved: true,
                        ..key.clone()
                    };
                    kept.get(&resolved).filter(can_grow)
                })
                .flatten()
        })?;
        let growth = entry.growth.clone()?;
        let kept_limit = entry.grown_limit(limit);
        Some((entry.page.clone(), growth, entry.version.size, kept_limit))
    })?;
    let to = version.size;
    let path = &key.path;
    let (page, growth) = grown_page(agent, path, &page, &growth, kept_limit, from, to, pictures)?;
    // The same file still, longer or not: what lands meanwhile is the next look's.
    crate::session_chat::read_transcript_file_version(path)
        .ok()
        .filter(|now| now.identity == version.identity && now.size >= version.size)?;
    let page = std::sync::Arc::new(page);
    let answer = slice_cached_page(agent, &page, kept_limit, limit, None, version.size, false);
    let stored_picture_gen = if pictures == DecodePictures::Save {
        crate::session_chat_files::saved_picture_generation()
    } else {
        picture_gen
    };
    let bytes = entry_bytes(key, &page);
    if bytes > LIVE_PAGES_BYTES {
        return Some(answer);
    }
    with_kept(|cache| {
        if let Ok(mut kept) = cache.lock() {
            let now_picture_gen = crate::session_chat_files::saved_picture_generation();
            // Another reader may have kept a newer or higher-rank page for this version meanwhile.
            let keep_existing = kept.get(key).is_some_and(|entry| {
                entry.version.identity == version.identity
                    && entry.version.size >= version.size
                    && entry_satisfies_pictures(entry, pictures, now_picture_gen)
            });
            if !keep_existing {
                retain_compatible_historical_entries(&mut kept, key, from, version, rewinds);
                let entry = Kept {
                    version: version.clone(),
                    rewinds,
                    // Only a Pi page has one, and those never grow.
                    omp_sidecar_len: 0,
                    limit: kept_limit,
                    pictures,
                    picture_gen: stored_picture_gen,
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
    });
    Some(answer)
}

/// Whether `existing` is the sibling `pictures_resolved` slot for `key` that either already
/// matches `version` or can still grow incrementally up to `version` (same inode, `size <=
/// version.size`, same rewinds/sidecar, and `growth.is_some()`). It can never be served as an
/// exact cache hit for `version` while older because `find_hit` requires `existing.version ==
/// version`, and `trim` still bounds total cache memory.
fn is_compatible_sibling_slot(
    existing_key: &Key,
    existing: &Kept,
    key: &Key,
    version: &TranscriptFileVersion,
    rewinds: u64,
    omp_sidecar_len: u64,
) -> bool {
    existing_key.agent == key.agent
        && existing_key.path == key.path
        && existing_key.before_offset == key.before_offset
        && existing_key.pictures_resolved != key.pictures_resolved
        && existing.rewinds == rewinds
        && existing.omp_sidecar_len == omp_sidecar_len
        && (existing.version == *version
            || (existing.version.identity == version.identity
                && existing.version.size <= version.size
                && existing.growth.is_some()))
}

/// `grown_page` proved the append was strictly linear (same inode, matching seam, no branch
/// retraction, no leaf marker, no queue op, same rewind generation), so cached historical pages
/// strictly before `from` remain exact for `version`, historical pages already at `version` stay
/// intact when the sibling picture slot catches up, and the sibling `pictures_resolved` slot is
/// kept while it already matches `version` or can still grow to it.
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
        if existing_key.agent == key.agent && existing.rewinds == rewinds {
            if existing_key.before_offset.is_some() && existing.version == *version {
                return true;
            }
            if existing_key.before_offset.is_some_and(|off| off <= from)
                && existing.version.identity == version.identity
                && existing.version.size == from
            {
                existing.version = version.clone();
                return true;
            }
        }
        is_compatible_sibling_slot(existing_key, existing, key, version, rewinds, 0)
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

/// Runs `f` with a fresh thread-local tail cache so earlier or parallel tests in the same
/// `cargo test --lib` process cannot fill `LIVE_PAGES_BYTES` / `HISTORICAL_PAGES_BYTES` or
/// evict this test's entries mid-run.
#[cfg(test)]
fn with_isolated_cache<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(Option<KeptCache>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_KEPT.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let fresh: KeptCache = std::sync::Arc::new(Mutex::new(HashMap::new()));
    let previous = TEST_KEPT.with(|slot| slot.borrow_mut().replace(fresh));
    let _guard = Reset(previous);
    f()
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
        with_isolated_cache(|| {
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

            let live =
                read_session_chat_tail_page(SessionChatTranscriptAgent::Claude, &path, 10, None)
                    .unwrap();
            let at_eof = read_session_chat_tail_page(
                SessionChatTranscriptAgent::Claude,
                &path,
                10,
                Some(len),
            )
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
        });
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
            pictures: DecodePictures::Skip,
            picture_gen: 0,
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
            pictures_resolved: false,
        };
        let hist_ok = Key {
            agent,
            path: path.clone(),
            before_offset: Some(500),
            codex_limit: None,
            pictures_resolved: false,
        };
        let hist_stale_rewinds = Key {
            agent,
            path: path.clone(),
            before_offset: Some(600),
            codex_limit: None,
            pictures_resolved: false,
        };
        let hist_wrong_inode = Key {
            agent,
            path: path.clone(),
            before_offset: Some(700),
            codex_limit: None,
            pictures_resolved: false,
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

    fn shared_cache_counters() -> (u64, u64) {
        (
            crate::session_chat_files::saved_picture_generation(),
            crate::session_chat_rewind_state::session_chat_pending_rewind_generation(),
        )
    }

    fn empty_page(has_more: bool, before_offset: u64) -> SessionChatTailPage {
        SessionChatTailPage::Page {
            codex_stats: None,
            messages: Vec::new(),
            lifecycle: None,
            has_more,
            before_offset,
        }
    }

    #[test]
    fn idle_skip_reads_after_save_growth_and_wider_limit_hit_cache_without_rereading() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};

        for attempt in 0..8 {
            let done = with_isolated_cache(|| {
                let start_counters = shared_cache_counters();
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("idle-after-save.jsonl");
                let u1 = json!({
                    "type": "user",
                    "uuid": "u1",
                    "parentUuid": null,
                    "timestamp": "2026-12-29T10:00:00.000Z",
                    "message": {"role": "user", "content": "one"}
                });
                let a1 = json!({
                    "type": "assistant",
                    "uuid": "a1",
                    "parentUuid": "u1",
                    "timestamp": "2026-12-29T10:00:01.000Z",
                    "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "two"}]}
                });
                let u2 = json!({
                    "type": "user",
                    "uuid": "u2",
                    "parentUuid": "a1",
                    "timestamp": "2026-12-29T10:00:02.000Z",
                    "message": {"role": "user", "content": "three"}
                });
                let a2 = json!({
                    "type": "assistant",
                    "uuid": "a2",
                    "parentUuid": "u2",
                    "timestamp": "2026-12-29T10:00:03.000Z",
                    "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "four"}]}
                });
                std::fs::write(&path, format!("{u1}\n{a1}\n{u2}\n{a2}\n")).unwrap();

                // Part 1: Save read with a narrow limit (2), then two Skip reads with a wider limit (10)
                // on the unchanged file. First wide Skip reads once and caches; second hits cache directly.
                let _narrow_save =
                    crate::session_chat_tail::read_session_chat_tail_page_with_pictures(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        2,
                        None,
                        DecodePictures::Save,
                    )
                    .unwrap();
                let wide_reads = AtomicUsize::new(0);
                let wide_first = tail_page(
                    SessionChatTranscriptAgent::Claude,
                    &path,
                    10,
                    None,
                    DecodePictures::Skip,
                    Location::caller(),
                    || {
                        wide_reads.fetch_add(1, Ordering::SeqCst);
                        Ok((empty_page(false, 0), None))
                    },
                )
                .unwrap();
                let wide_second = tail_page(
                    SessionChatTranscriptAgent::Claude,
                    &path,
                    10,
                    None,
                    DecodePictures::Skip,
                    Location::caller(),
                    || {
                        wide_reads.fetch_add(1, Ordering::SeqCst);
                        Ok((empty_page(false, 0), None))
                    },
                )
                .unwrap();

                // Part 2: Save read (limit 10), append a new row, then two Skip reads on the grown file.
                // First Skip grows from the cached Save entry (0 full reads) and stores the grown entry;
                // second Skip hits cache directly (0 reads, 0 grows — identical Arc pointer).
                let _saved_before_append =
                    crate::session_chat_tail::read_session_chat_tail_page_with_pictures(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        10,
                        None,
                        DecodePictures::Save,
                    )
                    .unwrap();
                let u3 = json!({
                    "type": "user",
                    "uuid": "u3",
                    "parentUuid": "a2",
                    "timestamp": "2026-12-29T10:00:04.000Z",
                    "message": {"role": "user", "content": "five"}
                });
                {
                    let mut file = std::fs::OpenOptions::new()
                        .append(true)
                        .open(&path)
                        .unwrap();
                    writeln!(file, "{u3}").unwrap();
                }
                let grow_reads = AtomicUsize::new(0);
                let skip_after_append_1 = tail_page(
                    SessionChatTranscriptAgent::Claude,
                    &path,
                    10,
                    None,
                    DecodePictures::Skip,
                    Location::caller(),
                    || {
                        grow_reads.fetch_add(1, Ordering::SeqCst);
                        Ok((empty_page(false, 0), None))
                    },
                )
                .unwrap();
                let skip_after_append_2 = tail_page(
                    SessionChatTranscriptAgent::Claude,
                    &path,
                    10,
                    None,
                    DecodePictures::Skip,
                    Location::caller(),
                    || {
                        grow_reads.fetch_add(1, Ordering::SeqCst);
                        Ok((empty_page(false, 0), None))
                    },
                )
                .unwrap();

                // Retry with a fresh file if a parallel test moved the process-wide rewind or picture
                // generation counter mid-run.
                if shared_cache_counters() != start_counters && attempt < 7 {
                    return false;
                }
                assert_eq!(wide_reads.load(Ordering::SeqCst), 1);
                assert!(std::sync::Arc::ptr_eq(&wide_first, &wide_second));
                assert_eq!(grow_reads.load(Ordering::SeqCst), 0);
                assert!(
                    std::sync::Arc::ptr_eq(&skip_after_append_1, &skip_after_append_2),
                    "second Skip read must return cached Arc directly without re-growing"
                );
                true
            });
            if done {
                return;
            }
        }
    }

    #[test]
    fn alternating_small_existing_only_and_wider_skip_stay_cached_without_rereading() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        for attempt in 0..8 {
            let done = with_isolated_cache(|| {
                let start_counters = shared_cache_counters();
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("alternating-45.jsonl");
                let mut lines = Vec::new();
                for idx in 1..=45 {
                    let parent = if idx == 1 {
                        serde_json::Value::Null
                    } else {
                        json!(format!("u-{}", idx - 1))
                    };
                    lines.push(
                        json!({
                            "type": "user",
                            "uuid": format!("u-{idx}"),
                            "parentUuid": parent,
                            "timestamp": format!("2026-12-29T10:00:{:02}.000Z", idx % 60),
                            "message": {"role": "user", "content": format!("msg {idx}")}
                        })
                        .to_string(),
                    );
                }
                std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();

                let reads = AtomicUsize::new(0);
                for _ in 0..20 {
                    let _ = tail_page(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        20,
                        None,
                        DecodePictures::ExistingOnly,
                        Location::caller(),
                        || {
                            reads.fetch_add(1, Ordering::SeqCst);
                            Ok((empty_page(true, 100), None))
                        },
                    )
                    .unwrap();
                    let _ = tail_page(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        400,
                        None,
                        DecodePictures::Skip,
                        Location::caller(),
                        || {
                            reads.fetch_add(1, Ordering::SeqCst);
                            Ok((empty_page(false, 0), None))
                        },
                    )
                    .unwrap();
                }
                if shared_cache_counters() != start_counters && attempt < 7 {
                    return false;
                }
                assert_eq!(
                    reads.load(Ordering::SeqCst),
                    2,
                    "20 rounds of alternating small ExistingOnly (limit=20) and wider Skip (limit=400) must read disk only twice"
                );
                true
            });
            if done {
                return;
            }
        }
    }

    #[test]
    fn growing_chat_alternating_existing_only_and_skip_grows_without_full_rereads_in_both_orders() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};

        for skip_first in [true, false] {
            for attempt in 0..8 {
                let done = with_isolated_cache(|| {
                    let start_counters = shared_cache_counters();
                    let dir = tempfile::tempdir().expect("tempdir");
                    let path = dir.path().join(if skip_first {
                        "growing-skip-first.jsonl"
                    } else {
                        "growing-existing-first.jsonl"
                    });
                    let mut lines = Vec::new();
                    for idx in 1..=45 {
                        let parent = if idx == 1 {
                            serde_json::Value::Null
                        } else {
                            json!(format!("u-{}", idx - 1))
                        };
                        lines.push(
                            json!({
                                "type": "user",
                                "uuid": format!("u-{idx}"),
                                "parentUuid": parent,
                                "timestamp": format!("2026-12-29T10:00:{:02}.000Z", idx % 60),
                                "message": {"role": "user", "content": format!("msg {idx}")}
                            })
                            .to_string(),
                        );
                    }
                    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();

                    // Prime both picture slots (with real TailGrowth) plus one historical page.
                    let _ = crate::session_chat_tail::read_session_chat_tail_page_with_pictures(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        20,
                        None,
                        DecodePictures::ExistingOnly,
                    )
                    .unwrap();
                    let _ = crate::session_chat_tail::read_session_chat_tail_page_with_pictures(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        400,
                        None,
                        DecodePictures::Skip,
                    )
                    .unwrap();
                    let hist_offset = std::fs::metadata(&path).unwrap().len() / 2;
                    let _ = crate::session_chat_tail::read_session_chat_tail_page_with_pictures(
                        SessionChatTranscriptAgent::Claude,
                        &path,
                        10,
                        Some(hist_offset),
                        DecodePictures::Skip,
                    )
                    .unwrap();

                    let live_full_reads = AtomicUsize::new(0);
                    let hist_full_reads = AtomicUsize::new(0);
                    let mut last_ids_ok = true;
                    for round in 1..=6 {
                        let idx = 45 + round;
                        let row = json!({
                            "type": "user",
                            "uuid": format!("u-{idx}"),
                            "parentUuid": format!("u-{}", idx - 1),
                            "timestamp": format!("2026-12-29T10:01:{:02}.000Z", round),
                            "message": {"role": "user", "content": format!("grown {idx}")}
                        });
                        {
                            let mut file = std::fs::OpenOptions::new()
                                .append(true)
                                .open(&path)
                                .unwrap();
                            writeln!(file, "{row}").unwrap();
                        }

                        let order = if skip_first {
                            [
                                (400usize, DecodePictures::Skip),
                                (20, DecodePictures::ExistingOnly),
                            ]
                        } else {
                            [
                                (20usize, DecodePictures::ExistingOnly),
                                (400, DecodePictures::Skip),
                            ]
                        };
                        for (limit, mode) in order {
                            let page = tail_page(
                                SessionChatTranscriptAgent::Claude,
                                &path,
                                limit,
                                None,
                                mode,
                                Location::caller(),
                                || {
                                    live_full_reads.fetch_add(1, Ordering::SeqCst);
                                    Ok((empty_page(false, 0), None))
                                },
                            )
                            .unwrap();
                            let SessionChatTailPage::Page { messages, .. } = &*page else {
                                last_ids_ok = false;
                                continue;
                            };
                            if messages.last().map(|m| m.id.as_str())
                                != Some(format!("u-{idx}").as_str())
                            {
                                last_ids_ok = false;
                            }
                        }

                        // Historical page must still hit cache after BOTH slots caught up to this version.
                        let _ = tail_page(
                            SessionChatTranscriptAgent::Claude,
                            &path,
                            10,
                            Some(hist_offset),
                            DecodePictures::Skip,
                            Location::caller(),
                            || {
                                hist_full_reads.fetch_add(1, Ordering::SeqCst);
                                Ok((empty_page(true, hist_offset), None))
                            },
                        )
                        .unwrap();
                    }

                    if shared_cache_counters() != start_counters && attempt < 7 {
                        return false;
                    }
                    assert_eq!(
                        live_full_reads.load(Ordering::SeqCst),
                        0,
                        "growing alternating chat (skip_first={skip_first}) must grow both live slots incrementally without full reads"
                    );
                    assert_eq!(
                        hist_full_reads.load(Ordering::SeqCst),
                        0,
                        "growing alternating chat (skip_first={skip_first}) must keep cached historical page across both slots catching up"
                    );
                    assert!(
                        last_ids_ok,
                        "each grown page must include the newly appended row (skip_first={skip_first})"
                    );
                    true
                });
                if done {
                    break;
                }
            }
        }
    }
}
