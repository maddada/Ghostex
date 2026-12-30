//! The chat's client storage: the catalog rows it owns, and the two doors into the one database.
//!
//! The core names a store and a per-session suffix (`StorageKey { store, suffix }`) and never builds
//! a key string; this file owns the prefix, the backend and the budget. Every row below is the
//! matching entry of `packages/client-storage/catalog.ts`, which is the single source of truth, so a
//! record written by the TypeScript brain is read back unchanged, and the TypeScript pages that
//! still use the catalog read what this one writes.
//!
//! CDXC:Drafts 2026-09-22 DECISION:
//! User: a user's existing drafts, queued prompts, history and outbox must survive the switch to the
//! Rust brain. The prefixes, the backends and the bounds are the catalog's; nothing here invents a
//! key or a second storage file.
//!
//! **Two backends.** A catalog row on `local` is one raw string per key; a row on `indexeddb` is a
//! record with bounds and metadata. Where they live is `storage_backend.rs`: on the desktop the
//! `preferences` and `records` tables of the one client-storage database, in the GPUI web build
//! the page's own `packages/client-storage`, which applies the same catalog.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ghostex_gx_chat_core::StorageKey;

use super::storage_backend;

/// One point-key read passed to `storage_backend::read_batch`.
pub(super) struct BatchReadSpec {
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(super) store_id: &'static str,
    pub(super) backend: Backend,
    pub(super) name: String,
}

/// One prefix scan passed to `storage_backend::read_batch`.
pub(super) struct BatchScanSpec {
    pub(super) bounds: RecordBounds,
    pub(super) prefix: String,
}

/// Raw results from `storage_backend::read_batch`, preserving per-item errors so one unreadable
/// row or failed scan never discards readable preferences or sibling records.
pub(super) struct BatchReadResult {
    pub(super) values: Vec<Result<Option<String>, &'static str>>,
    pub(super) scans: Vec<Result<Vec<(String, String)>, &'static str>>,
}

/// Resolved output from [`read_batch`].
pub(super) struct BatchOutput {
    pub(super) values: Vec<Result<Option<String>, &'static str>>,
    pub(super) scans: Vec<Result<Vec<(String, String)>, &'static str>>,
    /// Number of uncached reads + scans actually queried from the backend.
    pub(super) backend_ops: usize,
    /// Number of uncached reads + scans that failed in the backend.
    pub(super) backend_errors: usize,
}

/// Cached value of one global singleton boot key, invalidated on every [`write`].
#[derive(Clone)]
struct CachedSingleton {
    value: Option<String>,
    /// Epoch ms when a TTL-bound cache store (`modelCatalog`) must be re-verified from storage.
    expires_at_ms: Option<i64>,
}

/// Five-minute in-memory TTL for `modelCatalog` (its on-disk catalog TTL is 30 days, and every
/// `adopt_catalog` write updates this cache synchronously).
const MODEL_CATALOG_RAM_TTL_MS: i64 = 5 * 60 * 1_000;

#[derive(Default)]
struct SingletonCacheState {
    entries: HashMap<&'static str, CachedSingleton>,
    /// Per-store monotonic generation incremented at the start and completion (or invalidation) of
    /// every singleton [`write`]. Reads capture the generation before touching storage and skip
    /// caching if a write overlapped.
    write_generations: HashMap<&'static str, u64>,
}

fn singleton_cache() -> &'static Mutex<SingletonCacheState> {
    static CACHE: OnceLock<Mutex<SingletonCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SingletonCacheState::default()))
}

/// Global singleton boot keys that are only written through [`write`] in this module and read on
/// every chat boot. Caching them in memory avoids repeated SQLite reads and JSON envelope decoding
/// when opening or switching chats.
///
/// Browser-local stores (`Backend::Local` under `ghostex_web`) are never cached in Rust because
/// `localStorage` is shared across browser tabs and another tab can update preferences at any time.
fn is_cached_singleton(store: &ChatStore) -> bool {
    if cfg!(ghostex_web) && matches!(store.backend, Backend::Local) {
        return false;
    }
    matches!(
        store.id,
        "statusLineDefault"
            | "chatClient"
            | "claudeContext"
            | "codexContext"
            | "cursorContext"
            | "hermesContext"
            | "piContext"
            | "basicContext"
            | "modelCatalog"
    )
}

fn cache_expires_at(store: &'static ChatStore, now_ms: i64) -> Option<i64> {
    match store.backend {
        Backend::Records(bounds) if bounds.max_age_ms.is_some() => {
            Some(now_ms + MODEL_CATALOG_RAM_TTL_MS)
        }
        _ => None,
    }
}

/// Looks up `store` in the singleton cache, returning `Ok(cached)` on a live hit or
/// `Err(write_generation)` on a miss/expiry so the caller can populate the cache only if no write
/// overlapped the backend read.
fn cache_get_or_generation(store: &'static ChatStore, now_ms: i64) -> Result<Option<String>, u64> {
    let cache = singleton_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = cache.entries.get(store.id)
        && !entry.expires_at_ms.is_some_and(|exp| now_ms >= exp)
    {
        return Ok(entry.value.clone());
    }
    Err(cache.write_generations.get(store.id).copied().unwrap_or(0))
}

fn cache_put_from_read(
    store: &'static ChatStore,
    value: Option<String>,
    now_ms: i64,
    read_generation: u64,
) {
    if !is_cached_singleton(store) {
        return;
    }
    let expires_at_ms = cache_expires_at(store, now_ms);
    let mut cache = singleton_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let current_generation = cache.write_generations.get(store.id).copied().unwrap_or(0);
    if current_generation != read_generation {
        return;
    }
    cache.entries.insert(
        store.id,
        CachedSingleton {
            value,
            expires_at_ms,
        },
    );
}

fn cache_begin_write(store: &'static ChatStore) -> u64 {
    if !is_cached_singleton(store) {
        return 0;
    }
    let mut cache = singleton_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let generation = cache.write_generations.entry(store.id).or_insert(0);
    *generation = generation.wrapping_add(1);
    *generation
}

fn cache_put_from_write(
    store: &'static ChatStore,
    value: Option<String>,
    now_ms: i64,
    write_generation: u64,
) {
    if !is_cached_singleton(store) {
        return;
    }
    let expires_at_ms = cache_expires_at(store, now_ms);
    let mut cache = singleton_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let generation = cache.write_generations.entry(store.id).or_insert(0);
    if *generation == write_generation {
        *generation = generation.wrapping_add(1);
        cache.entries.insert(
            store.id,
            CachedSingleton {
                value,
                expires_at_ms,
            },
        );
    } else {
        // Another write overlapped before this one finished updating the cache; evict so the next
        // read reloads the authoritative stored value.
        *generation = generation.wrapping_add(1);
        cache.entries.remove(store.id);
    }
}

fn cache_invalidate(store: &'static ChatStore) {
    if !is_cached_singleton(store) {
        return;
    }
    let mut cache = singleton_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let generation = cache.write_generations.entry(store.id).or_insert(0);
    *generation = generation.wrapping_add(1);
    cache.entries.remove(store.id);
}

const KIB: i64 = 1024;
const MIB: i64 = 1024 * 1024;
const DAY_MS: i64 = 86_400_000;

/// Where a catalogued store's rows live.
#[derive(Clone, Copy, Debug)]
pub(super) enum Backend {
    /// The `local` backend: one raw string per key.
    Local,
    /// The `indexeddb` backend: a record with bounds and metadata.
    Records(RecordBounds),
}

/// One `indexeddb` catalog row's bounds, which the desktop's record door enforces itself. The web
/// build's page storage applies its own copy of the catalog, so it reads only the id.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(super) struct RecordBounds {
    /// The catalog `id`.
    pub(super) id: &'static str,
    /// The catalog `version`.
    pub(super) version: i64,
    pub(super) max_entry_bytes: i64,
    pub(super) max_bytes: i64,
    pub(super) max_entries: i64,
    /// The catalog `maxAgeMs`, `None` for a store that keeps its rows for ever.
    pub(super) max_age_ms: Option<i64>,
}

/// One chat-owned row of `packages/client-storage/catalog.ts`.
#[derive(Clone, Copy, Debug)]
struct ChatStore {
    /// The core's `StorageKey::store`.
    id: &'static str,
    /// The catalog's `key`: a prefix for a collection, the whole key for a singleton.
    prefix: &'static str,
    /// A singleton refuses a suffix, the way `managedStore` does.
    collection: bool,
    backend: Backend,
}

/// The `disk` shorthand: an indexeddb collection, 2 MiB an entry, 16 MiB a store, 2000 entries.
const fn disk(id: &'static str, max_age_ms: Option<i64>) -> Backend {
    Backend::Records(RecordBounds {
        id,
        version: 1,
        max_entry_bytes: 2 * MIB,
        max_bytes: 16 * MIB,
        max_entries: 2_000,
        max_age_ms,
    })
}

/// The `protectedDisk` shorthand: `disk` with 50,000 entries and 32 MiB, and no eviction.
const fn protected_disk(id: &'static str) -> Backend {
    Backend::Records(RecordBounds {
        id,
        version: 1,
        max_entry_bytes: 2 * MIB,
        max_bytes: 32 * MIB,
        max_entries: 50_000,
        max_age_ms: None,
    })
}

/// Every store the chat brain or this host reads or writes, in catalog order.
///
/// The four at the end are the host's own (`host_records.rs`); the core never names them.
const STORES: &[ChatStore] = &[
    ChatStore {
        id: "verbose",
        prefix: "ghostex.sessionChat.verbose.",
        collection: true,
        backend: disk("verbose", None),
    },
    ChatStore {
        id: "summary",
        prefix: "ghostex.sessionChat.summary.",
        collection: true,
        backend: disk("summary", None),
    },
    ChatStore {
        id: "simple",
        prefix: "ghostex.sessionChat.simple.",
        collection: true,
        backend: disk("simple", None),
    },
    // Nothing here reads it since 2026-12-30 (gx-chat-core `quiet_view.rs`); a person who goes back
    // to an older version finds their choices.
    ChatStore {
        id: "quietView",
        prefix: "ghostex.sessionChat.quietView.",
        collection: true,
        backend: disk("quietView", None),
    },
    ChatStore {
        id: "viewSync",
        prefix: "ghostex.sessionChat.viewSync.",
        collection: true,
        backend: disk("viewSync", None),
    },
    ChatStore {
        id: "tasksCollapsed",
        prefix: "ghostex.chat.agentTasks.collapsed",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "threadsCollapsed",
        prefix: "ghostex.chat.coordinatorThreads.collapsed",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "sessionDetailsCollapsed",
        prefix: "ghostex.chat.sessionDetails.collapsed",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "claudeContext",
        prefix: "ghostex.chat.context-details.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "codexContext",
        prefix: "ghostex.chat.context-details.codex.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "cursorContext",
        prefix: "ghostex.chat.context-details.cursor.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "hermesContext",
        prefix: "ghostex.chat.context-details.hermes.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "piContext",
        prefix: "ghostex.chat.context-details.pi.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "basicContext",
        prefix: "ghostex.chat.context-details.basic.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "notices",
        prefix: "ghostex.sessionChat.noticeDismissed.",
        collection: true,
        backend: disk("notices", None),
    },
    ChatStore {
        id: "sessionOptions",
        prefix: "ghostex.sessionChat.options.",
        collection: true,
        backend: disk("sessionOptions", Some(30 * DAY_MS)),
    },
    ChatStore {
        id: "modelFavorites",
        prefix: "ghostex.model-favorites",
        collection: false,
        backend: Backend::Local,
    },
    // Not a chat store in the catalog's grouping, but the boot read carries it and the agent
    // launcher writes it, so the chat reads the same row rather than a copy of its own.
    ChatStore {
        id: "modelCatalog",
        prefix: "ghostex.agentModelCatalog.v1",
        collection: false,
        backend: Backend::Records(RecordBounds {
            id: "modelCatalog",
            version: 1,
            max_entry_bytes: 2 * MIB,
            max_bytes: 16 * MIB,
            max_entries: 1,
            max_age_ms: Some(30 * DAY_MS),
        }),
    },
    ChatStore {
        id: "modelOutbox",
        prefix: "ghostex.model-selection-outbox.",
        collection: true,
        backend: protected_disk("modelOutbox"),
    },
    // The one chat prefix that is not `ghostex.sessionChat.`; the colon is part of it.
    ChatStore {
        id: "retiredQuestions",
        prefix: "ghostex:async-questions:",
        collection: true,
        backend: protected_disk("retiredQuestions"),
    },
    ChatStore {
        id: "questionDrafts",
        prefix: "ghostex.sessionChat.questionDraft.",
        collection: true,
        backend: protected_disk("questionDrafts"),
    },
    ChatStore {
        id: "chatClient",
        prefix: "ghostex.sessionChat.clientId",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "statusLineDefault",
        prefix: "ghostex.chat.statusLineDefault.v1",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "returnedPrompts",
        prefix: "ghostex.sessionChat.returnedPrompts.applied",
        collection: false,
        backend: Backend::Local,
    },
    ChatStore {
        id: "drafts",
        prefix: "ghostex.sessionChat.draft.",
        collection: true,
        backend: protected_disk("drafts"),
    },
    // The messages waiting out their Unsend (gx-chat-core composer/unsend.rs).
    ChatStore {
        id: "unsend",
        prefix: "ghostex.sessionChat.unsend.",
        collection: true,
        backend: protected_disk("unsend"),
    },
    ChatStore {
        id: "recovery",
        prefix: "ghostex.sessionChat.recovery.",
        collection: true,
        backend: protected_disk("recovery"),
    },
    ChatStore {
        id: "recoveryDismissed",
        prefix: "ghostex.sessionChat.recoveryDismissed.",
        collection: true,
        backend: protected_disk("recoveryDismissed"),
    },
    ChatStore {
        id: "draftOutbox",
        prefix: "ghostex.sessionChat.outbox.",
        collection: true,
        backend: protected_disk("draftOutbox"),
    },
    // `sentHistory` is the only chat store the catalog gives a `retainedAt`: a row's eviction age is
    // its own `createdAt`, not its write time, and `maxAgeMs` is explicitly null so nothing expires.
    // The Rust record door has no `retainedAt` hook, so it stamps the write time instead; the effect
    // is that a cache eviction the service would make by prompt age this door makes by write age.
    ChatStore {
        id: "sentHistory",
        prefix: "ghostex.sessionChat.sent.",
        collection: true,
        backend: Backend::Records(RecordBounds {
            id: "sentHistory",
            version: 1,
            max_entry_bytes: 2 * MIB,
            max_bytes: 16 * MIB,
            max_entries: 50,
            max_age_ms: None,
        }),
    },
    ChatStore {
        id: "deliveryReceipts",
        prefix: "ghostex.sessionChat.delivered.",
        collection: true,
        backend: protected_disk("deliveryReceipts"),
    },
    ChatStore {
        id: "sessionSentLog",
        prefix: "ghostex.sessionChat.sentLog.",
        collection: true,
        backend: protected_disk("sessionSentLog"),
    },
    // The retained transcript cache (`persistence.ts` (deleted 2026-10-01)), keyed by the retention key rather than by
    // the storage session key. Its catalog `retainedAt` reads the record's own `savedAt`, which is
    // also when the record is written, so the write stamp this door keeps instead means the same
    // thing here; `sentHistory`'s does not, which is why that one has a note of its own.
    ChatStore {
        id: "chatSnapshots",
        prefix: "ghostex.sessionChat.snapshot.",
        collection: true,
        backend: Backend::Records(RecordBounds {
            id: "chatSnapshots",
            version: 1,
            max_entry_bytes: 2 * MIB,
            max_bytes: 32 * MIB,
            // CDXC:SessionChat 2026-12-29 WHY:
            // 24 chats was reached in one working day at a fifth of the bytes below, and a chat
            // without a copy opens on an empty pane while its computer is slow. The bytes are the
            // limit now: about 70 chats of ordinary size.
            // SEE-ALSO: packages/client-storage/catalog.ts, `SNAPSHOT_MAX_ENTRIES` in
            // apps/mobile/app/src/chat/rust/storage.ts.
            max_entries: 200,
            max_age_ms: Some(7 * DAY_MS),
        }),
    },
];

/// The catalog row for a store id, or `None` for a store this build does not own.
fn store(id: &str) -> Option<&'static ChatStore> {
    STORES.iter().find(|store| store.id == id)
}

/// The full client-storage key a [`StorageKey`] names, or `None` when the store is unknown or a
/// singleton was handed a suffix (which is what `managedStore` refuses).
pub(super) fn full_key(key: &StorageKey) -> Option<String> {
    let store = store(&key.store)?;
    if !store.collection && !key.suffix.is_empty() {
        return None;
    }
    Some(format!("{}{}", store.prefix, key.suffix))
}

/// Reads one record, `None` when nothing is stored or the catalog no longer admits it.
///
/// A refusal is returned rather than swallowed so the caller can count it; the core treats a
/// `None` value and a failed read the same way, which is what the TypeScript's `catch` did.
pub(super) fn read(key: &StorageKey, now_ms: i64) -> Result<Option<String>, &'static str> {
    let store = store(&key.store).ok_or("unregistered")?;
    let name = full_key(key).ok_or("unregistered")?;
    let read_generation = if !store.collection && is_cached_singleton(store) {
        match cache_get_or_generation(store, now_ms) {
            Ok(cached) => return Ok(cached),
            Err(generation) => Some(generation),
        }
    } else {
        None
    };
    let value = storage_backend::read(store.id, store.backend, &name, now_ms)?;
    if let Some(generation) = read_generation {
        cache_put_from_read(store, value.clone(), now_ms, generation);
    }
    Ok(value)
}

/// Reads multiple point keys and prefix scans in one batched backend pass, serving cached global
/// singletons from memory and querying only the uncached keys and scans under one DB lock.
///
/// Per-item backend errors stay isolated to their slots so a failed record or scan never discards
/// cached singletons or readable sibling values.
pub(super) fn read_batch(
    keys: &[(&str, &str)],
    scans: &[(&str, &str)],
    now_ms: i64,
) -> Result<BatchOutput, &'static str> {
    let mut values: Vec<Result<Option<String>, &'static str>> = vec![Ok(None); keys.len()];
    let mut uncached_specs: Vec<BatchReadSpec> = Vec::with_capacity(keys.len());
    let mut uncached_map: Vec<(usize, &'static ChatStore, Option<u64>)> =
        Vec::with_capacity(keys.len());

    for (index, &(store_id, suffix)) in keys.iter().enumerate() {
        let store = store(store_id).ok_or("unregistered")?;
        if !store.collection && !suffix.is_empty() {
            return Err("unregistered");
        }
        let read_generation = if !store.collection && is_cached_singleton(store) {
            match cache_get_or_generation(store, now_ms) {
                Ok(cached) => {
                    values[index] = Ok(cached);
                    continue;
                }
                Err(generation) => Some(generation),
            }
        } else {
            None
        };
        uncached_specs.push(BatchReadSpec {
            store_id: store.id,
            backend: store.backend,
            name: format!("{}{}", store.prefix, suffix),
        });
        uncached_map.push((index, store, read_generation));
    }

    let mut scan_specs: Vec<BatchScanSpec> = Vec::with_capacity(scans.len());
    let mut scan_offsets: Vec<(usize, usize)> = Vec::with_capacity(scans.len());
    let mut scan_outputs: Vec<Result<Vec<(String, String)>, &'static str>> =
        vec![Ok(Vec::new()); scans.len()];
    for (index, &(store_id, prefix)) in scans.iter().enumerate() {
        let store = store(store_id).ok_or("unregistered")?;
        if !store.collection {
            continue;
        }
        let Backend::Records(bounds) = store.backend else {
            continue;
        };
        scan_specs.push(BatchScanSpec {
            bounds,
            prefix: format!("{}{}", store.prefix, prefix),
        });
        scan_offsets.push((index, store.prefix.len()));
    }

    let backend_ops = uncached_specs.len() + scan_specs.len();
    if backend_ops == 0 {
        return Ok(BatchOutput {
            values,
            scans: scan_outputs,
            backend_ops: 0,
            backend_errors: 0,
        });
    }

    match storage_backend::read_batch(&uncached_specs, &scan_specs, now_ms) {
        Ok(batch) => {
            let mut backend_errors = 0usize;
            for ((out_index, store, read_generation), result) in
                uncached_map.into_iter().zip(batch.values.into_iter())
            {
                match result {
                    Ok(value) => {
                        if let Some(generation) = read_generation {
                            cache_put_from_read(store, value.clone(), now_ms, generation);
                        }
                        values[out_index] = Ok(value);
                    }
                    Err(reason) => {
                        backend_errors += 1;
                        values[out_index] = Err(reason);
                    }
                }
            }
            for ((out_index, offset), result) in
                scan_offsets.into_iter().zip(batch.scans.into_iter())
            {
                match result {
                    Ok(rows) => {
                        scan_outputs[out_index] = Ok(rows
                            .into_iter()
                            .filter_map(|(key, raw)| Some((key.get(offset..)?.to_string(), raw)))
                            .collect());
                    }
                    Err(reason) => {
                        backend_errors += 1;
                        scan_outputs[out_index] = Err(reason);
                    }
                }
            }

            Ok(BatchOutput {
                values,
                scans: scan_outputs,
                backend_ops,
                backend_errors,
            })
        }
        Err(reason) => {
            for (out_index, _, _) in uncached_map {
                values[out_index] = Err(reason);
            }
            for (out_index, _) in scan_offsets {
                scan_outputs[out_index] = Err(reason);
            }
            Ok(BatchOutput {
                values,
                scans: scan_outputs,
                backend_ops,
                backend_errors: backend_ops,
            })
        }
    }
}

/// Every live record of a collection store whose SUFFIX starts with `prefix`, as
/// `(suffix, raw)` pairs.
///
/// The suffix is what the TypeScript called the record's key once the store's own prefix was off
/// (`key.slice(STORAGE_PREFIX.length)` in `storedSessionChatOptionKeys`), so a caller compares and
/// stores exactly the strings the TypeScript brain wrote. A singleton store has no suffix to scan and
/// answers with nothing.
#[cfg_attr(not(ghostex_web), allow(dead_code))]
pub(super) fn scan(
    store_id: &str,
    prefix: &str,
    now_ms: i64,
) -> Result<Vec<(String, String)>, &'static str> {
    let store = store(store_id).ok_or("unregistered")?;
    if !store.collection {
        return Ok(Vec::new());
    }
    let Backend::Records(definition) = store.backend else {
        // Only the `records` table is scannable. No chat store on `local` is a collection, so this
        // is unreachable rather than a gap; it answers empty rather than inventing a second scan.
        return Ok(Vec::new());
    };
    let full = format!("{}{}", store.prefix, prefix);
    let offset = store.prefix.len();
    Ok(storage_backend::scan(definition, &full, now_ms)?
        .into_iter()
        .filter_map(|(key, raw)| Some((key.get(offset..)?.to_string(), raw)))
        .collect())
}

/// Writes one record, or removes it when `value` is `None`.
///
/// **The entry bound is checked and a value that breaks it is refused, never truncated.** That is
/// the rule the sidebar's own door wrote down: a door that quietly made room by deleting another
/// feature's data is a loss nobody can trace back to it. For the `local` rows here the store total
/// cannot be the bound that breaks, because every one of them is a singleton whose 64 KiB entry
/// limit is half its 128 KiB store limit; the shared 2 MiB backend total stays the client-storage
/// service's to manage, as it always has been.
pub(super) fn write(
    key: &StorageKey,
    value: Option<&str>,
    now_ms: i64,
) -> Result<(), &'static str> {
    let store = store(&key.store).ok_or("unregistered")?;
    let name = full_key(key).ok_or("unregistered")?;
    if let (Backend::Local, Some(raw)) = (store.backend, value)
        && storage_bytes(&name, raw) > 64 * KIB
    {
        return Err("entry");
    }
    let write_generation = if !store.collection {
        Some(cache_begin_write(store))
    } else {
        None
    };
    match storage_backend::write(store.id, store.backend, &name, value, now_ms) {
        Ok(()) => {
            if let Some(generation) = write_generation {
                cache_put_from_write(store, value.map(str::to_string), now_ms, generation);
            }
            Ok(())
        }
        Err(error) => {
            if !store.collection {
                cache_invalidate(store);
            }
            Err(error)
        }
    }
}

/// `packages/client-storage/budgets.ts`: conservative UTF-16 accounting of the key and the value
/// together. It is an app budget, not a claim about a browser's exact quota.
fn storage_bytes(key: &str, raw: &str) -> i64 {
    2 * (key.encode_utf16().count() as i64 + raw.encode_utf16().count() as i64)
}
