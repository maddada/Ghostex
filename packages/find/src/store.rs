//! Rebuildable SQLite + FTS5 trigram search store for Find.
//!
//! CDXC:PromptSearch 2026-11-22 WHY:
//! Keeping search rows in a separate, rebuildable SQLite file under Ghostex's
//! cache directory eliminates the 90-second full history rescan and lets Find
//! index both user prompts and turn-ending agent answers across every agent
//! session (including sessions started outside Ghostex). Because the database
//! is purely derived state, deleting it or going back to an older Ghostex
//! release is always safe and simply triggers an incremental catch-up pass.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{
    params, params_from_iter, Connection, ErrorCode, OptionalExtension, TransactionBehavior,
};

use crate::agent::{Agent, ALL_AGENTS};
use crate::favorites;
use crate::scan::added_answers::{self, Answers, ReadSoFar, Stamp};
use crate::scan::answers::{
    discover_transcript_sources, extract_answers_from_file, TranscriptSource,
};
use crate::scan::{Meta, Record, RecordKind, SessionScope};
use crate::wyhash::Wyhash;

const LEGACY_V1_DB_FILE_NAME: &str = "search_index.sqlite3";
const SEARCH_DB_FILE_NAME: &str = "search_index_v2.sqlite3";
const LEGACY_V1_SCHEMA_VERSION: i64 = 1;
const SCHEMA_VERSION: i64 = 2;
const BUSY_TIMEOUT_SECS: u64 = 10;
const USER_SYNC_BATCH_SIZE: usize = 500;
const MIGRATE_COPY_BATCH_SIZE: usize = 2_000;
const MIGRATE_MIN_FREE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;
const INCREMENTAL_VACUUM_MIN_FREE_PAGES: i64 = 128;
const INCREMENTAL_VACUUM_PAGES: i64 = 256;
const TRIGRAMS_PER_TOKEN: usize = 8;
const MAX_TOTAL_TRIGRAMS: usize = 48;
const MAX_SUBSEQUENCE_LIKE_CHARS: usize = 8;
const MAX_ACRONYM_SUPPLEMENT_CHARS: usize = 5;
const MAX_SUBSEQUENCE_FALLBACK_ROWS: usize = 1_000;

struct CachedUserStamps {
    data_version: i64,
    stamps: HashMap<u64, UserRowStamp>,
}

static USER_STAMPS_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedUserStamps>>> = OnceLock::new();

fn user_stamps_cache() -> &'static Mutex<HashMap<PathBuf, CachedUserStamps>> {
    USER_STAMPS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn default_meta_json() -> &'static str {
    static DEFAULT: OnceLock<String> = OnceLock::new();
    DEFAULT.get_or_init(|| {
        serde_json::to_string(&Meta::default()).unwrap_or_else(|_| "{}".to_string())
    })
}

fn str_hash(s: &str) -> u64 {
    if s.is_empty() {
        return 0;
    }
    let mut h = Wyhash::new(0);
    h.update(s.as_bytes());
    h.finish()
}

#[derive(Clone, Copy)]
struct UserRowStamp {
    ts: i64,
    title_hash: u64,
    project_hash: u64,
    session_hash: u64,
}

/// Serializes in-process SQLite writers (foreground user sync batches,
/// foreground/background answer sync, debounced nudges, and schema init/recreate)
/// so concurrent daemon threads never fight over SQLite's single writer lock.
static WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn write_lock() -> MutexGuard<'static, ()> {
    WRITE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const BASE_TABLES_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS indexed_files (
    path TEXT PRIMARY KEY,
    agent TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS search_items (
    doc_id INTEGER PRIMARY KEY,
    item_key TEXT NOT NULL UNIQUE,
    agent TEXT NOT NULL,
    kind TEXT NOT NULL,
    session_id TEXT NOT NULL,
    project TEXT NOT NULL,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    ts INTEGER NOT NULL,
    interrupted INTEGER NOT NULL DEFAULT 0,
    meta_json TEXT NOT NULL,
    source_path TEXT NOT NULL DEFAULT ''
);
"#;

const INDEXES_AND_FTS_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_search_items_kind_ts
    ON search_items(kind, ts DESC);
CREATE INDEX IF NOT EXISTS idx_search_items_agent_kind_ts
    ON search_items(agent, kind, ts DESC);
CREATE INDEX IF NOT EXISTS idx_search_items_source_path
    ON search_items(source_path) WHERE source_path <> '';
CREATE INDEX IF NOT EXISTS idx_search_items_kind_project_ts
    ON search_items(kind, project, ts DESC, agent);
CREATE INDEX IF NOT EXISTS idx_search_items_ts_doc
    ON search_items(ts DESC, doc_id ASC, kind, agent, project);

CREATE VIRTUAL TABLE IF NOT EXISTS search_items_fts USING fts5(
    text,
    title,
    content='search_items',
    content_rowid='doc_id',
    detail=none,
    tokenize='trigram'
);
"#;

const TRIGGERS_SQL: &str = r#"
CREATE TRIGGER IF NOT EXISTS search_items_ai AFTER INSERT ON search_items BEGIN
    INSERT INTO search_items_fts(rowid, text, title)
    VALUES (new.doc_id, new.text, new.title);
END;

CREATE TRIGGER IF NOT EXISTS search_items_ad AFTER DELETE ON search_items BEGIN
    INSERT INTO search_items_fts(search_items_fts, rowid, text, title)
    VALUES ('delete', old.doc_id, old.text, old.title);
END;

CREATE TRIGGER IF NOT EXISTS search_items_au AFTER UPDATE OF text, title ON search_items
WHEN old.text <> new.text OR old.title <> new.title
BEGIN
    INSERT INTO search_items_fts(search_items_fts, rowid, text, title)
    VALUES ('delete', old.doc_id, old.text, old.title);
    INSERT INTO search_items_fts(rowid, text, title)
    VALUES (new.doc_id, new.text, new.title);
END;
"#;

const EXTRA_INDEXES_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_search_items_kind_project_ts
    ON search_items(kind, project, ts DESC, agent);
CREATE INDEX IF NOT EXISTS idx_search_items_ts_doc
    ON search_items(ts DESC, doc_id ASC, kind, agent, project);
"#;

/// CDXC:PromptSearch 2026-12-30 WHY:
/// `source_path <> ''` lets SQLite use the index of one file's rows, which leaves out empty paths. Without it every finished turn read the rows of all chats' answers (44 MB in 10,800 reads instead of 1.6 MB in 400 on the user's computer, 433 GB in 5 hours).
const ANSWER_KEYS_OF_FILE: &str = "SELECT item_key FROM search_items WHERE source_path = ?1 AND source_path <> '' AND kind = 'agent_answer'";
const DELETE_ANSWERS_OF_FILE: &str = "DELETE FROM search_items WHERE source_path = ?1 AND source_path <> '' AND kind = 'agent_answer'";

#[derive(Clone, Copy, Debug, Default)]
pub struct AnswerSyncStats {
    pub files_indexed: usize,
    pub answers_written: usize,
    pub remaining_files: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserSyncStats {
    pub written: usize,
    pub complete: bool,
}

#[derive(Clone, Debug, Default)]
pub struct EmptyPageResult {
    pub matched: usize,
    pub records: Vec<Record>,
}

pub struct SearchStore {
    conn: Connection,
    db_path: PathBuf,
    /// True while serving from a legacy v1 `search_index.sqlite3` prior to background v2 migration.
    is_legacy_v1: bool,
    /// The conversations whose transcripts this store indexes answers from (scan/scope.rs).
    scope: SessionScope,
    /// Incremented whenever this connection commits a write so in-process caches invalidate.
    write_gen: u64,
}

enum InitError {
    SchemaVersionMismatch,
    Corrupt,
    Other,
}

fn is_corruption_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(e.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn is_storage_fatal_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(e.code, ErrorCode::DiskFull | ErrorCode::SystemIoFailure)
    )
}

#[cfg(unix)]
fn has_enough_disk_space(dir: &Path, required_bytes: u64) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(cpath) = CString::new(dir.as_os_str().as_bytes()) else {
        return true;
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) } != 0 {
        return true;
    }
    let avail = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
    avail >= required_bytes
}

#[cfg(not(unix))]
fn has_enough_disk_space(_dir: &Path, _required_bytes: u64) -> bool {
    true
}

impl From<rusqlite::Error> for InitError {
    fn from(err: rusqlite::Error) -> Self {
        if is_corruption_error(&err) {
            Self::Corrupt
        } else {
            Self::Other
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn remove_db_files(path: &Path) {
    let _ = fs::remove_file(path);
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let shm = PathBuf::from(format!("{}-shm", path.display()));
    let _ = fs::remove_file(wal);
    let _ = fs::remove_file(shm);
}

fn configure_and_init(conn: &mut Connection) -> Result<(), InitError> {
    conn.busy_timeout(Duration::from_secs(BUSY_TIMEOUT_SECS))?;
    let user_version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if user_version != 0 && user_version != SCHEMA_VERSION {
        return Err(InitError::SchemaVersionMismatch);
    }
    // `PRAGMA auto_vacuum = INCREMENTAL` only takes effect before page 1 is written;
    // switching `journal_mode = WAL` writes page 1, so `auto_vacuum` must come first on a fresh DB.
    if user_version == 0 {
        let _ = conn.pragma_update(None, "auto_vacuum", "INCREMENTAL");
    }
    let journal_mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "journal_size_limit", 524_288)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    let _ = conn.pragma_update(None, "cache_size", -16000);
    if user_version == SCHEMA_VERSION {
        ensure_extra_indexes(conn)?;
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let tx_version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if tx_version == 0 {
        tx.execute_batch(BASE_TABLES_SQL)?;
        tx.execute_batch(INDEXES_AND_FTS_SQL)?;
        tx.execute_batch(TRIGGERS_SQL)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    } else if tx_version != SCHEMA_VERSION {
        return Err(InitError::SchemaVersionMismatch);
    }
    tx.commit()?;
    Ok(())
}

/// Opens an existing legacy v1 `search_index.sqlite3` in place without touching its schema, so
/// searches stay live (~1ms) while `migrate_v1_to_v2` builds `search_index_v2.sqlite3` beside it.
fn configure_legacy_v1(conn: &mut Connection) -> Result<(), InitError> {
    conn.busy_timeout(Duration::from_secs(BUSY_TIMEOUT_SECS))?;
    let user_version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if user_version != LEGACY_V1_SCHEMA_VERSION {
        return Err(InitError::SchemaVersionMismatch);
    }
    let journal_mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "journal_size_limit", 524_288)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    let _ = conn.pragma_update(None, "cache_size", -16000);
    ensure_extra_indexes(conn)?;
    Ok(())
}

fn ensure_extra_indexes(conn: &mut Connection) -> Result<(), InitError> {
    let have_all: bool = conn
        .query_row(
            "SELECT COUNT(*) = 2 FROM sqlite_master WHERE type = 'index' AND name IN ('idx_search_items_kind_project_ts', 'idx_search_items_ts_doc')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if have_all {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(EXTRA_INDEXES_SQL)?;
    tx.commit()?;
    Ok(())
}

/// The key of an answer in the store: the same words from the same agent are one answer.
fn answer_key(answer: &Record) -> u64 {
    favorites::key_for_kind(answer.agent.label(), RecordKind::AgentAnswer, &answer.text)
}

fn item_key(key: u64) -> String {
    format!("{key:016x}")
}

/// Whether the store holds the answers of the transcript as it was with this size and time.
fn file_is_marked(conn: &Connection, path_str: &str, size: u64, mtime_ns: i64) -> bool {
    conn.query_row(
        "SELECT size, mtime_ns FROM indexed_files WHERE path = ?1",
        [path_str],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
    .is_some_and(|(s, m)| s == size as i64 && m == mtime_ns)
}

impl SearchStore {
    pub fn db_path_for(cache_root: &Path) -> PathBuf {
        cache_root.join(SEARCH_DB_FILE_NAME)
    }

    pub fn legacy_v1_path_for(cache_root: &Path) -> PathBuf {
        cache_root.join(LEGACY_V1_DB_FILE_NAME)
    }

    pub fn has_v2(cache_root: &Path) -> bool {
        Self::db_path_for(cache_root).is_file()
    }

    pub fn exists(cache_root: &Path) -> bool {
        Self::db_path_for(cache_root).is_file() || Self::legacy_v1_path_for(cache_root).is_file()
    }

    /// Open the v2 search store (`search_index_v2.sqlite3`), or open an existing legacy v1 store
    /// (`search_index.sqlite3`) immediately without blocking while `migrate_v1_to_v2` builds v2
    /// in the background. Never unlinks a database on transient lock or full-disk errors.
    pub fn open(cache_root: &Path) -> Option<Self> {
        let _ = fs::create_dir_all(cache_root);
        let v2_path = Self::db_path_for(cache_root);
        let v1_path = Self::legacy_v1_path_for(cache_root);
        let _guard = write_lock();

        if !v2_path.is_file() && v1_path.is_file() {
            if let Ok(mut conn) = Connection::open(&v1_path) {
                match configure_legacy_v1(&mut conn) {
                    Ok(()) => {
                        return Some(Self {
                            conn,
                            db_path: v1_path,
                            is_legacy_v1: true,
                            scope: SessionScope::all(),
                            write_gen: 0,
                        });
                    }
                    Err(InitError::Other) => return None,
                    Err(InitError::Corrupt | InitError::SchemaVersionMismatch) => {}
                }
            }
        }

        let should_recreate = match Connection::open(&v2_path) {
            Ok(mut conn) => match configure_and_init(&mut conn) {
                Ok(()) => {
                    return Some(Self {
                        conn,
                        db_path: v2_path,
                        is_legacy_v1: false,
                        scope: SessionScope::all(),
                        write_gen: 0,
                    })
                }
                Err(InitError::Corrupt | InitError::SchemaVersionMismatch) => true,
                Err(InitError::Other) => return None,
            },
            Err(err) if is_corruption_error(&err) => true,
            Err(_) => return None,
        };
        if !should_recreate {
            return None;
        }
        remove_db_files(&v2_path);
        let mut conn = Connection::open(&v2_path).ok()?;
        configure_and_init(&mut conn).ok()?;
        Some(Self {
            conn,
            db_path: v2_path,
            is_legacy_v1: false,
            scope: SessionScope::all(),
            write_gen: 0,
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// True while this handle is serving from legacy v1 `search_index.sqlite3` and a background
    /// non-destructive migration to `search_index_v2.sqlite3` should run.
    pub fn needs_v2_migration(&self) -> bool {
        self.is_legacy_v1
    }

    /// Removes legacy v1 `search_index.sqlite3` files once `search_index_v2.sqlite3` is active
    /// and in-process readers have switched over. Fails silently if locked by an older process.
    pub fn remove_legacy_v1_files(cache_root: &Path) {
        if Self::has_v2(cache_root) {
            remove_db_files(&Self::legacy_v1_path_for(cache_root));
        }
    }

    /// Non-destructively migrates an existing v1 `search_index.sqlite3` into a fresh
    /// `search_index_v2.sqlite3` (copying all rows including items whose source transcript files
    /// were already deleted on disk, compacting default `meta_json`, building `detail=none` FTS5
    /// in one pass, catching up concurrent writes, fsyncing, and atomically renaming).
    ///
    /// Returns `true` when `search_index_v2.sqlite3` is ready on disk, or `false` if skipped
    /// (low disk space, already missing v1) or aborted (full disk / I/O error). On any failure
    /// or crash, `search_index.sqlite3` stays untouched.
    pub fn migrate_v1_to_v2(cache_root: &Path) -> bool {
        let v1_path = Self::legacy_v1_path_for(cache_root);
        let v2_path = Self::db_path_for(cache_root);
        if v2_path.is_file() || !v1_path.is_file() {
            return v2_path.is_file();
        }
        let v1_bytes = fs::metadata(&v1_path).map(|m| m.len()).unwrap_or(0);
        if !has_enough_disk_space(
            cache_root,
            v1_bytes.saturating_add(MIGRATE_MIN_FREE_HEADROOM_BYTES),
        ) {
            return false;
        }
        let tmp_path = cache_root.join(format!("{SEARCH_DB_FILE_NAME}.{}.tmp", std::process::id()));
        remove_db_files(&tmp_path);

        let result = Self::build_v2_from_v1(&v1_path, &tmp_path, &v2_path);
        match result {
            Ok(true) => true,
            _ => {
                remove_db_files(&tmp_path);
                v2_path.is_file()
            }
        }
    }

    fn build_v2_from_v1(v1_path: &Path, tmp_path: &Path, v2_path: &Path) -> rusqlite::Result<bool> {
        let started_unix = now_unix();
        let v1 = Connection::open_with_flags(
            v1_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        v1.busy_timeout(Duration::from_secs(BUSY_TIMEOUT_SECS))?;
        let v1_ver: i64 = v1.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if v1_ver != LEGACY_V1_SCHEMA_VERSION {
            return Ok(false);
        }

        let tmp = Connection::open(tmp_path)?;
        tmp.busy_timeout(Duration::from_secs(BUSY_TIMEOUT_SECS))?;
        let _ = tmp.pragma_update(None, "auto_vacuum", "INCREMENTAL");
        tmp.pragma_update(None, "journal_mode", "WAL")?;
        tmp.pragma_update(None, "synchronous", "OFF")?;
        tmp.pragma_update(None, "journal_size_limit", 524_288)?;
        tmp.pragma_update(None, "temp_store", "MEMORY")?;
        let _ = tmp.pragma_update(None, "cache_size", -16000);
        tmp.execute_batch(BASE_TABLES_SQL)?;

        // Phase 1: Copy all indexed_files and search_items in bounded transactions without holding
        // `WRITE_LOCK`, so foreground v1 searches and nudges keep running at ~1ms.
        {
            tmp.execute_batch("BEGIN IMMEDIATE")?;
            let mut src_files =
                v1.prepare("SELECT path, agent, size, mtime_ns, updated_at FROM indexed_files")?;
            let mut dst_files = tmp.prepare(
                "INSERT OR IGNORE INTO indexed_files (path, agent, size, mtime_ns, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut rows = src_files.query([])?;
            let mut count = 0usize;
            while let Some(row) = rows.next()? {
                dst_files.execute(params![
                    row.get_ref(0)?.as_str().unwrap_or_default(),
                    row.get_ref(1)?.as_str().unwrap_or_default(),
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ])?;
                count += 1;
                if count % MIGRATE_COPY_BATCH_SIZE == 0 {
                    tmp.execute_batch("COMMIT; BEGIN IMMEDIATE")?;
                }
            }
            tmp.execute_batch("COMMIT")?;
        }

        let default_json = default_meta_json();
        let mut max_doc_id: i64 = 0;
        let mut max_ts: i64 = 0;
        {
            tmp.execute_batch("BEGIN IMMEDIATE")?;
            let mut src_items = v1.prepare(
                "SELECT doc_id, item_key, agent, kind, session_id, project, title, text, ts, interrupted, meta_json, source_path
                 FROM search_items ORDER BY doc_id ASC",
            )?;
            let mut dst_items = tmp.prepare(
                "INSERT OR IGNORE INTO search_items (
                    doc_id, item_key, agent, kind, session_id, project, title, text, ts, interrupted, meta_json, source_path
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            let mut rows = src_items.query([])?;
            let mut count = 0usize;
            while let Some(row) = rows.next()? {
                let doc_id: i64 = row.get(0)?;
                let ts: i64 = row.get(8)?;
                let raw_meta = row.get_ref(10)?.as_str().unwrap_or_default();
                let compact_meta = if raw_meta == default_json || raw_meta == "{}" {
                    ""
                } else {
                    raw_meta
                };
                dst_items.execute(params![
                    doc_id,
                    row.get_ref(1)?.as_str().unwrap_or_default(),
                    row.get_ref(2)?.as_str().unwrap_or_default(),
                    row.get_ref(3)?.as_str().unwrap_or_default(),
                    row.get_ref(4)?.as_str().unwrap_or_default(),
                    row.get_ref(5)?.as_str().unwrap_or_default(),
                    row.get_ref(6)?.as_str().unwrap_or_default(),
                    row.get_ref(7)?.as_str().unwrap_or_default(),
                    ts,
                    row.get::<_, i32>(9)?,
                    compact_meta,
                    row.get_ref(11)?.as_str().unwrap_or_default(),
                ])?;
                max_doc_id = max_doc_id.max(doc_id);
                max_ts = max_ts.max(ts);
                count += 1;
                if count % MIGRATE_COPY_BATCH_SIZE == 0 {
                    tmp.execute_batch("COMMIT; BEGIN IMMEDIATE")?;
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            tmp.execute_batch("COMMIT")?;
        }

        // Phase 2: Build secondary indexes, detail=none FTS5, and triggers in one bulk pass.
        tmp.execute_batch("BEGIN IMMEDIATE")?;
        tmp.execute_batch(INDEXES_AND_FTS_SQL)?;
        tmp.execute_batch("INSERT INTO search_items_fts(search_items_fts) VALUES ('rebuild');")?;
        tmp.execute_batch(TRIGGERS_SQL)?;
        tmp.execute_batch("COMMIT")?;

        // Phase 3: Briefly serialize against in-process v1 writers to fold any rows added/updated
        // during Phases 1-2, then finalize, fsync, and atomically rename into place.
        let _guard = write_lock();
        if v2_path.is_file() {
            return Ok(true);
        }
        {
            tmp.execute_batch("BEGIN IMMEDIATE")?;
            let mut delta_files = v1.prepare(
                "SELECT path, agent, size, mtime_ns, updated_at FROM indexed_files WHERE updated_at >= ?1",
            )?;
            let mut upsert_file = tmp.prepare(
                "INSERT INTO indexed_files (path, agent, size, mtime_ns, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET
                    agent = excluded.agent,
                    size = excluded.size,
                    mtime_ns = excluded.mtime_ns,
                    updated_at = excluded.updated_at",
            )?;
            let mut frows = delta_files.query([started_unix.saturating_sub(2)])?;
            while let Some(row) = frows.next()? {
                upsert_file.execute(params![
                    row.get_ref(0)?.as_str().unwrap_or_default(),
                    row.get_ref(1)?.as_str().unwrap_or_default(),
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ])?;
            }

            let mut delta_items = v1.prepare(
                "SELECT item_key, agent, kind, session_id, project, title, text, ts, interrupted, meta_json, source_path
                 FROM search_items WHERE doc_id > ?1 OR ts > ?2",
            )?;
            let mut upsert_item = tmp.prepare(
                "INSERT INTO search_items (
                    item_key, agent, kind, session_id, project, title, text, ts, interrupted, meta_json, source_path
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(item_key) DO UPDATE SET
                    session_id = CASE WHEN excluded.session_id <> '' THEN excluded.session_id ELSE search_items.session_id END,
                    project = CASE WHEN excluded.project <> '' THEN excluded.project ELSE search_items.project END,
                    title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE search_items.title END,
                    ts = MAX(search_items.ts, excluded.ts),
                    interrupted = excluded.interrupted,
                    meta_json = excluded.meta_json,
                    source_path = CASE WHEN excluded.source_path <> '' THEN excluded.source_path ELSE search_items.source_path END",
            )?;
            let mut irows = delta_items.query(params![max_doc_id, max_ts])?;
            while let Some(row) = irows.next()? {
                let raw_meta = row.get_ref(9)?.as_str().unwrap_or_default();
                let compact_meta = if raw_meta == default_json || raw_meta == "{}" {
                    ""
                } else {
                    raw_meta
                };
                upsert_item.execute(params![
                    row.get_ref(0)?.as_str().unwrap_or_default(),
                    row.get_ref(1)?.as_str().unwrap_or_default(),
                    row.get_ref(2)?.as_str().unwrap_or_default(),
                    row.get_ref(3)?.as_str().unwrap_or_default(),
                    row.get_ref(4)?.as_str().unwrap_or_default(),
                    row.get_ref(5)?.as_str().unwrap_or_default(),
                    row.get_ref(6)?.as_str().unwrap_or_default(),
                    row.get::<_, i64>(7)?,
                    row.get::<_, i32>(8)?,
                    compact_meta,
                    row.get_ref(10)?.as_str().unwrap_or_default(),
                ])?;
            }
            tmp.execute_batch("COMMIT")?;
        }

        tmp.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        let _ = tmp.execute_batch("PRAGMA optimize;");
        let _ = tmp.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        drop(v1);
        if let Err((_, err)) = tmp.close() {
            return Err(err);
        }
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{suffix}", tmp_path.display()));
        }
        if let Ok(file) = fs::File::options().read(true).write(true).open(tmp_path) {
            let _ = file.sync_all();
        }
        if fs::rename(tmp_path, v2_path).is_err() && !v2_path.is_file() {
            return Ok(false);
        }
        Ok(true)
    }

    /// Index answers only from these conversations' transcripts from now on.
    pub fn set_scope(&mut self, scope: SessionScope) {
        self.scope = scope;
    }

    /// Monotonic change token covering both external connections (`PRAGMA data_version`)
    /// and writes committed by this connection (`write_gen`).
    pub fn change_token(&self) -> (i64, u64) {
        let dv: i64 = self
            .conn
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .unwrap_or(0);
        (dv, self.write_gen)
    }

    /// Fast O(1) check whether the store already contains at least one indexed row.
    pub fn has_any_items(&self) -> bool {
        self.conn
            .query_row("SELECT 1 FROM search_items LIMIT 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    fn load_user_row_stamps(&self) -> Option<HashMap<u64, UserRowStamp>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_key, ts, title, project, session_id FROM search_items WHERE kind = 'user'")
            .ok()?;
        let rows = stmt
            .query_map([], |row| {
                let key_hex: String = row.get(0)?;
                let ts: i64 = row.get(1)?;
                let title: String = row.get(2)?;
                let project: String = row.get(3)?;
                let session: String = row.get(4)?;
                Ok((key_hex, ts, title, project, session))
            })
            .ok()?;
        let mut out = HashMap::new();
        for item in rows.flatten() {
            let (key_hex, ts, title, project, session) = item;
            if let Ok(key) = u64::from_str_radix(&key_hex, 16) {
                out.insert(
                    key,
                    UserRowStamp {
                        ts,
                        title_hash: str_hash(&title),
                        project_hash: str_hash(&project),
                        session_hash: str_hash(&session),
                    },
                );
            }
        }
        Some(out)
    }

    /// Upsert user prompt records in bounded transactions so writers and readers
    /// never block for seconds, skipping rows whose key and metadata are unchanged.
    pub fn sync_user_records(&mut self, records: &[Record]) -> UserSyncStats {
        if records.is_empty() {
            return UserSyncStats {
                written: 0,
                complete: true,
            };
        }

        let current_dv: i64 = self
            .conn
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .unwrap_or(0);
        let mut stamps = {
            let cache = user_stamps_cache()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            cache
                .get(&self.db_path)
                .filter(|entry| entry.data_version == current_dv)
                .map(|entry| entry.stamps.clone())
        };
        if stamps.is_none() {
            stamps = self.load_user_row_stamps();
        }
        let default_meta = Meta::default();

        let dirty: Vec<(u64, &Record)> = records
            .iter()
            .filter_map(|rec| {
                let key_u64 = favorites::key_for_kind(rec.agent.label(), rec.kind, &rec.text);
                if let Some(ref map) = stamps {
                    if rec.kind == RecordKind::User {
                        if let Some(old) = map.get(&key_u64) {
                            let changed = rec.ts > old.ts
                                || (!rec.title.is_empty()
                                    && str_hash(&rec.title) != old.title_hash)
                                || (!rec.project.is_empty()
                                    && str_hash(&rec.project) != old.project_hash)
                                || (!rec.session.is_empty()
                                    && str_hash(&rec.session) != old.session_hash);
                            if !changed {
                                return None;
                            }
                        }
                    }
                }
                Some((key_u64, rec))
            })
            .collect();

        if dirty.is_empty() {
            if let Some(map) = stamps {
                let mut cache = user_stamps_cache()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                cache.insert(
                    self.db_path.clone(),
                    CachedUserStamps {
                        data_version: current_dv,
                        stamps: map,
                    },
                );
            }
            return UserSyncStats {
                written: 0,
                complete: true,
            };
        }

        let mut written = 0usize;
        let mut complete = true;
        let mut storage_failed = false;
        for chunk in dirty.chunks(USER_SYNC_BATCH_SIZE) {
            let _guard = write_lock();
            let Ok(tx) = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
            else {
                complete = false;
                break;
            };
            let mut batch_written = 0usize;
            {
                let Ok(mut stmt) = tx.prepare_cached(
                    r#"
                    INSERT INTO search_items (
                        item_key, agent, kind, session_id, project, title, text, ts, interrupted, meta_json, source_path
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                    ON CONFLICT(item_key) DO UPDATE SET
                        session_id = CASE WHEN excluded.session_id <> '' THEN excluded.session_id ELSE search_items.session_id END,
                        project = CASE WHEN excluded.project <> '' THEN excluded.project ELSE search_items.project END,
                        title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE search_items.title END,
                        ts = MAX(search_items.ts, excluded.ts),
                        meta_json = excluded.meta_json
                    WHERE
                        excluded.ts > search_items.ts
                        OR (excluded.title <> '' AND excluded.title <> search_items.title)
                        OR (excluded.project <> '' AND excluded.project <> search_items.project)
                        OR (excluded.session_id <> '' AND excluded.session_id <> search_items.session_id)
                    "#,
                ) else {
                    complete = false;
                    break;
                };
                for (key_u64, rec) in chunk {
                    let item_key = format!("{key_u64:016x}");
                    let owned_meta_json: Option<String> = if rec.meta == default_meta {
                        None
                    } else {
                        Some(serde_json::to_string(&rec.meta).unwrap_or_else(|_| "{}".to_string()))
                    };
                    let meta_json = owned_meta_json.as_deref().unwrap_or("");
                    match stmt.execute(params![
                        item_key,
                        rec.agent.label(),
                        rec.kind.as_str(),
                        rec.session,
                        rec.project,
                        rec.title,
                        rec.text,
                        rec.ts,
                        i32::from(rec.interrupted),
                        meta_json,
                        "",
                    ]) {
                        Ok(changed) => batch_written += changed,
                        Err(err) => {
                            complete = false;
                            if is_storage_fatal_error(&err) {
                                storage_failed = true;
                                break;
                            }
                        }
                    }
                }
            }
            if storage_failed {
                break;
            }
            match tx.commit() {
                Ok(()) => {
                    written += batch_written;
                    if batch_written > 0 {
                        self.write_gen = self.write_gen.wrapping_add(1);
                    }
                    if let Some(ref mut map) = stamps {
                        for (key_u64, rec) in chunk {
                            if rec.kind != RecordKind::User {
                                continue;
                            }
                            let entry = map.entry(*key_u64).or_insert(UserRowStamp {
                                ts: rec.ts,
                                title_hash: 0,
                                project_hash: 0,
                                session_hash: 0,
                            });
                            entry.ts = entry.ts.max(rec.ts);
                            if !rec.title.is_empty() {
                                entry.title_hash = str_hash(&rec.title);
                            }
                            if !rec.project.is_empty() {
                                entry.project_hash = str_hash(&rec.project);
                            }
                            if !rec.session.is_empty() {
                                entry.session_hash = str_hash(&rec.session);
                            }
                        }
                    }
                }
                Err(err) => {
                    complete = false;
                    if is_storage_fatal_error(&err) {
                        break;
                    }
                }
            }
        }
        if complete {
            if let Some(map) = stamps {
                let next_dv: i64 = self
                    .conn
                    .pragma_query_value(None, "data_version", |row| row.get(0))
                    .unwrap_or(current_dv);
                let mut cache = user_stamps_cache()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                cache.insert(
                    self.db_path.clone(),
                    CachedUserStamps {
                        data_version: next_dv,
                        stamps: map,
                    },
                );
            }
            if written > 0 {
                self.maintain();
            }
        }
        UserSyncStats { written, complete }
    }

    fn file_is_current(&self, path_str: &str, size: u64, mtime_ns: i64) -> bool {
        file_is_marked(&self.conn, path_str, size, mtime_ns)
    }

    fn write_source_answers(&mut self, source: &TranscriptSource, answers: &[Record]) -> usize {
        self.write_answers(source, answers, &HashSet::new(), None)
            .unwrap_or(0)
    }

    /// Stores the answers of a transcript: `answers`, and the ones with a key in `stored`, which an
    /// earlier call wrote and marked with `stored_under`. `None`, with nothing written, when the
    /// store has another mark now, or one of those is no longer this transcript's (another one with
    /// the same answer took it, or the store was emptied), and when the store cannot be written.
    fn write_answers(
        &mut self,
        source: &TranscriptSource,
        answers: &[Record],
        stored: &HashSet<u64>,
        stored_under: Option<Stamp>,
    ) -> Option<usize> {
        let path_str = source.path.to_string_lossy().to_string();
        let now = now_unix();
        let prepared_answers: Vec<(String, &Record)> = answers
            .iter()
            .map(|rec| (item_key(answer_key(rec)), rec))
            .collect();
        let stored: HashSet<String> = stored.iter().map(|key| item_key(*key)).collect();
        let new_keys: HashSet<&str> = prepared_answers
            .iter()
            .map(|(key, _)| key)
            .chain(&stored)
            .map(String::as_str)
            .collect();

        let _guard = write_lock();
        let Ok(tx) = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        else {
            return None;
        };
        if stored_under.is_some_and(|(size, time)| !file_is_marked(&tx, &path_str, size, time)) {
            return None;
        }
        if new_keys.is_empty() {
            let _ = tx.execute(DELETE_ANSWERS_OF_FILE, [&path_str]);
        } else {
            let mut stale_keys = Vec::new();
            let mut found = 0;
            if let Ok(mut select_stmt) = tx.prepare_cached(ANSWER_KEYS_OF_FILE) {
                if let Ok(rows) = select_stmt.query_map([&path_str], |row| row.get::<_, String>(0))
                {
                    for key in rows.flatten() {
                        found += usize::from(stored.contains(&key));
                        if !new_keys.contains(key.as_str()) {
                            stale_keys.push(key);
                        }
                    }
                }
            }
            if found != stored.len() {
                return None;
            }
            if !stale_keys.is_empty() {
                if let Ok(mut delete_stmt) = tx.prepare_cached(
                    "DELETE FROM search_items WHERE source_path = ?1 AND kind = 'agent_answer' AND item_key = ?2",
                ) {
                    for key in &stale_keys {
                        let _ = delete_stmt.execute(params![&path_str, key]);
                    }
                }
            }
        }
        let mut written = 0usize;
        if !prepared_answers.is_empty() {
            let Ok(mut stmt) = tx.prepare_cached(
                r#"
                INSERT INTO search_items (
                    item_key, agent, kind, session_id, project, title, text, ts, interrupted, meta_json, source_path
                ) VALUES (?1, ?2, 'agent_answer', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(item_key) DO UPDATE SET
                    session_id = CASE WHEN excluded.session_id <> '' THEN excluded.session_id ELSE search_items.session_id END,
                    project = CASE WHEN excluded.project <> '' THEN excluded.project ELSE search_items.project END,
                    title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE search_items.title END,
                    ts = MAX(search_items.ts, excluded.ts),
                    interrupted = excluded.interrupted,
                    source_path = excluded.source_path
                WHERE
                    excluded.ts > search_items.ts
                    OR excluded.interrupted <> search_items.interrupted
                    OR excluded.source_path <> search_items.source_path
                    OR (excluded.title <> '' AND excluded.title <> search_items.title)
                    OR (excluded.project <> '' AND excluded.project <> search_items.project)
                    OR (excluded.session_id <> '' AND excluded.session_id <> search_items.session_id)
                "#,
            ) else {
                return None;
            };
            let default_meta = Meta::default();
            for (item_key, rec) in &prepared_answers {
                let owned_meta_json = if rec.meta == default_meta {
                    None
                } else {
                    Some(serde_json::to_string(&rec.meta).unwrap_or_else(|_| "{}".to_string()))
                };
                let meta_json = owned_meta_json.as_deref().unwrap_or("");
                if let Ok(changed) = stmt.execute(params![
                    item_key,
                    rec.agent.label(),
                    rec.session,
                    rec.project,
                    rec.title,
                    rec.text,
                    rec.ts,
                    i32::from(rec.interrupted),
                    meta_json,
                    path_str,
                ]) {
                    written += changed;
                }
            }
        }
        let _ = tx.execute(
            r#"
            INSERT INTO indexed_files (path, agent, size, mtime_ns, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(path) DO UPDATE SET
                agent = excluded.agent,
                size = excluded.size,
                mtime_ns = excluded.mtime_ns,
                updated_at = excluded.updated_at
            "#,
            params![
                path_str,
                source.agent.label(),
                source.size as i64,
                source.mtime_ns,
                now,
            ],
        );
        tx.commit().ok()?;
        if written > 0 {
            self.write_gen = self.write_gen.wrapping_add(1);
        }
        Some(written)
    }

    fn load_indexed_file_stamps(&self) -> HashMap<String, (u64, i64)> {
        let mut out = HashMap::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT path, size, mtime_ns FROM indexed_files")
        else {
            return out;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        }) else {
            return out;
        };
        for (path, size, mtime_ns) in rows.flatten() {
            out.insert(path, (size.max(0) as u64, mtime_ns));
        }
        out
    }

    /// Reclaims excess freelist pages incrementally (when `auto_vacuum = INCREMENTAL`) and updates
    /// SQLite query planner statistics.
    pub fn maintain(&mut self) {
        let _guard = write_lock();
        let auto_vacuum: i64 = self
            .conn
            .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
            .unwrap_or(0);
        if auto_vacuum == 2 {
            let free_pages: i64 = self
                .conn
                .pragma_query_value(None, "freelist_count", |row| row.get(0))
                .unwrap_or(0);
            if free_pages >= INCREMENTAL_VACUUM_MIN_FREE_PAGES {
                if let Ok(mut stmt) = self.conn.prepare(&format!(
                    "PRAGMA incremental_vacuum({INCREMENTAL_VACUUM_PAGES})"
                )) {
                    if let Ok(mut rows) = stmt.query([]) {
                        while let Ok(Some(_)) = rows.next() {}
                    }
                }
            }
        }
        let _ = self.conn.execute_batch("PRAGMA optimize;");
    }

    /// Incrementally index newest changed transcript files within `max_files` and `max_duration`.
    pub fn sync_answer_sources_budgeted(
        &mut self,
        home: &Path,
        max_files: usize,
        max_duration: Duration,
    ) -> AnswerSyncStats {
        let sources = discover_transcript_sources(home);
        let indexed = self.load_indexed_file_stamps();
        let started = Instant::now();
        let mut stats = AnswerSyncStats::default();
        let mut pending_seen = 0usize;
        let mut write_failed = false;
        for source in sources {
            if !self.scope.allows(&source.session_id) {
                continue;
            }
            let path_str = source.path.to_string_lossy();
            if indexed.get(path_str.as_ref()) == Some(&(source.size, source.mtime_ns)) {
                continue;
            }
            if write_failed || stats.files_indexed >= max_files || started.elapsed() >= max_duration
            {
                pending_seen += 1;
                continue;
            }
            let answers = extract_answers_from_file(&source);
            match self.write_answers(&source, &answers, &HashSet::new(), None) {
                Some(written) => {
                    stats.answers_written += written;
                    stats.files_indexed += 1;
                }
                None => {
                    // Stop writing on disk-full / lock failure so callers (`spawn_answer_backfill`)
                    // never spin in a 500ms loop re-parsing the same files.
                    write_failed = true;
                    pending_seen += 1;
                }
            }
        }
        if stats.files_indexed > 0 {
            self.maintain();
        }
        stats.remaining_files = pending_seen;
        stats
    }

    /// Immediate single-file catch-up when a session turn ends (hook or ACP).
    pub fn index_single_transcript(
        &mut self,
        agent: Agent,
        path: &Path,
        session_id: Option<&str>,
        project: Option<&str>,
        title: Option<&str>,
    ) -> usize {
        let in_scope = match session_id {
            Some(id) => self.scope.allows(id),
            None => self.scope.allows_file(path),
        };
        if !in_scope {
            return 0;
        }
        let Ok(meta) = fs::metadata(path) else {
            return 0;
        };
        if !meta.is_file() || meta.len() == 0 {
            return 0;
        }
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
            .unwrap_or(mtime_sec.saturating_mul(1_000_000_000));
        let path_str = path.to_string_lossy();
        if self.file_is_current(&path_str, meta.len(), mtime_ns) {
            return 0;
        }
        let source = TranscriptSource {
            agent,
            path: path.to_path_buf(),
            session_id: session_id.unwrap_or_default().to_string(),
            project: project.unwrap_or_default().to_string(),
            title: title.unwrap_or_default().to_string(),
            size: meta.len(),
            mtime_ns,
            mtime_sec,
        };
        let added = added_answers::take(&self.db_path, path)
            .and_then(|so_far| so_far.added(&source))
            .and_then(|added| self.store_and_remember(&source, added));
        if let Some(written) = added {
            return written;
        }
        match ReadSoFar::whole(&source) {
            Some(whole) => self.store_and_remember(&source, whole).unwrap_or(0),
            None => self.write_source_answers(&source, &extract_answers_from_file(&source)),
        }
    }

    fn store_and_remember(&mut self, source: &TranscriptSource, answers: Answers) -> Option<usize> {
        let written = self.write_answers(
            source,
            &answers.records,
            &answers.so_far.stored,
            answers.stored_under,
        )?;
        added_answers::remember(&self.db_path, &source.path, answers.stored(answer_key));
        Some(written)
    }

    /// Spread trigrams across `token` (first and last always included, up to `TRIGRAMS_PER_TOKEN`)
    /// so `detail=none` trigram FTS5 can match without positional phrase queries.
    fn token_trigrams(token: &str) -> Vec<String> {
        let chars: Vec<char> = token.chars().collect();
        if chars.len() < 3 {
            return Vec::new();
        }
        let total = chars.len() - 2;
        let indices: Vec<usize> = if total <= TRIGRAMS_PER_TOKEN {
            (0..total).collect()
        } else {
            (0..TRIGRAMS_PER_TOKEN)
                .map(|i| i * (total - 1) / (TRIGRAMS_PER_TOKEN - 1))
                .collect()
        };
        let mut out = Vec::with_capacity(indices.len());
        let mut seen = HashSet::with_capacity(indices.len());
        for start in indices {
            let tri: String = chars[start..start + 3].iter().collect();
            if seen.insert(tri.clone()) {
                out.push(tri);
            }
        }
        out
    }

    /// Build a safe FTS5 trigram query expression for queries that contain at least one >= 3-char token.
    fn fts5_trigram_query(raw: &str) -> Option<String> {
        if raw.contains('\0') {
            return None;
        }
        let mut seen = HashSet::new();
        let mut trigrams = Vec::new();
        for token in raw.split_whitespace().filter(|t| t.chars().count() >= 3) {
            for tri in Self::token_trigrams(token) {
                if seen.insert(tri.clone()) {
                    trigrams.push(format!("\"{}\"", tri.replace('"', "\"\"")));
                    if trigrams.len() >= MAX_TOTAL_TRIGRAMS {
                        return Some(trigrams.join(" "));
                    }
                }
            }
        }
        if trigrams.is_empty() {
            None
        } else {
            Some(trigrams.join(" "))
        }
    }

    /// Exact ASCII substring LIKE patterns for >= 4-char tokens so `detail=none` trigram FTS5
    /// rejects scattered trigram false positives before `ORDER BY ts DESC LIMIT ?` (keeping exact
    /// recall parity with `detail=full`). Non-ASCII tokens are skipped here because SQLite `LIKE`
    /// only folds ASCII case; `rank_records` still verifies them in Rust.
    fn ascii_long_token_like_patterns(raw: &str) -> Vec<String> {
        raw.split_whitespace()
            .filter(|t| t.is_ascii() && t.len() >= 4 && !t.contains('\0'))
            .take(6)
            .map(|tok| format!("%{}%", Self::escape_like_literal(tok)))
            .collect()
    }

    fn escape_like_literal(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match ch {
                '\\' | '%' | '_' => {
                    out.push('\\');
                    out.push(ch);
                }
                other => out.push(other),
            }
        }
        out
    }

    /// Ordered literal token LIKE pattern, e.g. `"go db"` -> `"%go%db%"`.
    fn like_tokens_pattern(raw: &str) -> Option<String> {
        if raw.is_empty() || raw.contains('\0') {
            return None;
        }
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if tokens.is_empty() {
            return Some(format!("%{}%", Self::escape_like_literal(raw)));
        }
        let mut pat = String::from("%");
        for tok in tokens {
            pat.push_str(&Self::escape_like_literal(tok));
            pat.push('%');
        }
        Some(pat)
    }

    /// Character-level subsequence LIKE pattern (e.g. `"rfp"` -> `"%r%f%p%"`)
    /// matching every possible fuzzy subsequence in `fuzzy::Matcher`.
    fn like_subsequence_pattern(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return None;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        if chars.len() < 2 || chars.len() > MAX_SUBSEQUENCE_LIKE_CHARS {
            return None;
        }
        let mut pat = String::with_capacity(chars.len() * 2 + 1);
        pat.push('%');
        for ch in chars {
            match ch {
                '\\' | '%' | '_' => {
                    pat.push('\\');
                    pat.push(ch);
                }
                other => pat.push(other),
            }
            pat.push('%');
        }
        Some(pat)
    }

    /// Subsequence LIKE patterns for short (< 3 char) tokens alongside >= 3-char FTS5 tokens.
    fn short_token_like_patterns(raw: &str) -> Vec<String> {
        raw.split_whitespace()
            .filter(|t| {
                let len = t.chars().count();
                (1..3).contains(&len) && !t.contains('\0')
            })
            .take(3)
            .map(|tok| {
                let mut pat = String::with_capacity(tok.len() * 2 + 1);
                pat.push('%');
                for ch in tok.chars() {
                    match ch {
                        '\\' | '%' | '_' => {
                            pat.push('\\');
                            pat.push(ch);
                        }
                        other => pat.push(other),
                    }
                    pat.push('%');
                }
                pat
            })
            .collect()
    }

    fn build_filter_clause(
        kinds: &[RecordKind],
        agents: &[Agent],
        project: Option<&str>,
        params: &mut Vec<rusqlite::types::Value>,
        prefix: &str,
        always_include_kind: bool,
    ) -> String {
        let has_user = kinds.is_empty() || kinds.contains(&RecordKind::User);
        let has_answer = kinds.is_empty() || kinds.contains(&RecordKind::AgentAnswer);
        let all_kinds = has_user && has_answer;

        let mut clauses = Vec::new();
        if always_include_kind || !all_kinds {
            let effective_kinds: Vec<&str> = if all_kinds {
                vec![RecordKind::User.as_str(), RecordKind::AgentAnswer.as_str()]
            } else {
                kinds.iter().map(|k| k.as_str()).collect()
            };
            let placeholders = effective_kinds
                .iter()
                .map(|k| {
                    params.push(rusqlite::types::Value::Text((*k).to_string()));
                    "?".to_string()
                })
                .collect::<Vec<_>>()
                .join(", ");
            clauses.push(format!("{prefix}kind IN ({placeholders})"));
        }
        if !agents.is_empty() {
            let agent_ph = agents
                .iter()
                .map(|a| {
                    params.push(rusqlite::types::Value::Text(a.label().to_string()));
                    "?".to_string()
                })
                .collect::<Vec<_>>()
                .join(", ");
            clauses.push(format!("{prefix}agent IN ({agent_ph})"));
        }
        if let Some(proj) = project.filter(|p| !p.is_empty()) {
            params.push(rusqlite::types::Value::Text(proj.to_string()));
            clauses.push(format!("{prefix}project = ?"));
        }
        if clauses.is_empty() {
            "1=1".to_string()
        } else {
            clauses.join(" AND ")
        }
    }

    fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Record>> {
        let agent_str: String = row.get(0)?;
        let kind_str: String = row.get(1)?;
        let session: String = row.get(2)?;
        let project: String = row.get(3)?;
        let title: String = row.get(4)?;
        let text: String = row.get(5)?;
        let ts: i64 = row.get(6)?;
        let interrupted: i32 = row.get(7)?;
        let meta_json: String = row.get(8)?;
        let Some(agent) = Agent::parse(&agent_str) else {
            return Ok(None);
        };
        let kind = RecordKind::parse(&kind_str).unwrap_or(RecordKind::User);
        let meta: Meta =
            if meta_json.is_empty() || meta_json == "{}" || meta_json == default_meta_json() {
                Meta::default()
            } else {
                serde_json::from_str(&meta_json).unwrap_or_default()
            };
        Ok(Some(Record {
            agent,
            kind,
            interrupted: interrupted != 0,
            title,
            text,
            project,
            session,
            ts,
            meta,
        }))
    }

    /// Direct SQL pagination for empty queries: exact filtered `COUNT(*)` and
    /// reverse-chronological `LIMIT`/`OFFSET` with no candidate cap.
    pub fn query_empty_page(
        &self,
        kinds: &[RecordKind],
        agents: &[Agent],
        project: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> EmptyPageResult {
        let mut count_params = Vec::new();
        let count_where =
            Self::build_filter_clause(kinds, agents, project, &mut count_params, "", false);
        let count_sql = format!("SELECT COUNT(*) FROM search_items WHERE {count_where}");
        let matched = self
            .conn
            .query_row(&count_sql, params_from_iter(count_params.iter()), |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0)
            .max(0) as usize;

        if matched == 0 || offset >= matched {
            return EmptyPageResult {
                matched,
                records: Vec::new(),
            };
        }

        let mut page_params = Vec::new();
        let page_where =
            Self::build_filter_clause(kinds, agents, project, &mut page_params, "", false);
        let sql = if limit == 0 {
            page_params.push(rusqlite::types::Value::Integer(offset as i64));
            format!(
                "SELECT agent, kind, session_id, project, title, text, ts, interrupted, meta_json \
                 FROM search_items \
                 WHERE {page_where} \
                 ORDER BY ts DESC, doc_id ASC \
                 LIMIT -1 OFFSET ?"
            )
        } else {
            page_params.push(rusqlite::types::Value::Integer(limit as i64));
            page_params.push(rusqlite::types::Value::Integer(offset as i64));
            format!(
                "SELECT agent, kind, session_id, project, title, text, ts, interrupted, meta_json \
                 FROM search_items \
                 WHERE {page_where} \
                 ORDER BY ts DESC, doc_id ASC \
                 LIMIT ? OFFSET ?"
            )
        };

        let mut records = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(&sql) {
            if let Ok(rows) =
                stmt.query_map(params_from_iter(page_params.iter()), Self::row_to_record)
            {
                for rec in rows.flatten().flatten() {
                    records.push(rec);
                }
            }
        }
        EmptyPageResult { matched, records }
    }

    /// Pull candidate records using FTS5 trigram search (for >= 3-char tokens),
    /// full-table `LIKE` search (for 1-2 char tokens), and a bounded subsequence
    /// `LIKE` fallback for sparse acronym / fuzzy queries.
    pub fn query_candidates(
        &self,
        query: &str,
        kinds: &[RecordKind],
        agents: &[Agent],
        project: Option<&str>,
        max_candidates: usize,
    ) -> Vec<Record> {
        if query.is_empty() {
            return self
                .query_empty_page(kinds, agents, project, 0, max_candidates)
                .records;
        }

        let mut results = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();

        let trimmed = query.trim();
        let fts_expr = Self::fts5_trigram_query(trimmed);

        if let Some(ref expr) = fts_expr {
            let mut params = vec![rusqlite::types::Value::Text(expr.clone())];
            let where_clause =
                Self::build_filter_clause(kinds, agents, project, &mut params, "s2.", false);
            let short_patterns = Self::short_token_like_patterns(trimmed);
            let mut extra_likes = String::new();
            for pat in short_patterns {
                params.push(rusqlite::types::Value::Text(pat));
                extra_likes.push_str(r" AND s2.text LIKE ? ESCAPE '\'");
            }
            for pat in Self::ascii_long_token_like_patterns(trimmed) {
                params.push(rusqlite::types::Value::Text(pat.clone()));
                params.push(rusqlite::types::Value::Text(pat));
                extra_likes
                    .push_str(r" AND (s2.text LIKE ? ESCAPE '\' OR s2.title LIKE ? ESCAPE '\')");
            }
            params.push(rusqlite::types::Value::Integer(max_candidates as i64));
            // Two-stage subquery: sort only (doc_id, ts) in the temp B-tree instead of copying
            // multi-KB `text` columns for every FTS5 hit before applying LIMIT. The final small
            // set of <= max_candidates rows is sorted by ts DESC in Rust to avoid a second SQLite
            // temp B-tree over the full text payloads.
            let sql = format!(
                "SELECT s.agent, s.kind, s.session_id, s.project, s.title, s.text, s.ts, s.interrupted, s.meta_json, s.item_key \
                 FROM search_items s \
                 WHERE s.doc_id IN ( \
                     SELECT s2.doc_id \
                     FROM search_items_fts f \
                     JOIN search_items s2 ON s2.doc_id = f.rowid \
                     WHERE search_items_fts MATCH ? AND {where_clause}{extra_likes} \
                     ORDER BY s2.ts DESC \
                     LIMIT ? \
                 )"
            );
            if let Ok(mut stmt) = self.conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map(params_from_iter(params.iter()), |row| {
                    let key: String = row.get(9)?;
                    Ok((Self::row_to_record(row)?, key))
                }) {
                    for item in rows.flatten() {
                        if let (Some(rec), key) = item {
                            if seen_keys.insert(key) {
                                results.push(rec);
                            }
                        }
                    }
                }
            }
            results.sort_by(|a, b| b.ts.cmp(&a.ts));
        } else if let Some(like_pat) = Self::like_tokens_pattern(query) {
            // Short queries (< 3-char tokens, e.g. "ci", "go", "db", "a", or whitespace):
            // scan in reverse-chronological index order and stop as soon as LIMIT is filled.
            let mut params = Vec::new();
            let where_clause =
                Self::build_filter_clause(kinds, agents, project, &mut params, "", false);
            params.push(rusqlite::types::Value::Text(like_pat));
            params.push(rusqlite::types::Value::Integer(max_candidates as i64));
            let sql = format!(
                "SELECT agent, kind, session_id, project, title, text, ts, interrupted, meta_json, item_key \
                 FROM search_items \
                 WHERE {where_clause} AND text LIKE ? ESCAPE '\\' \
                 ORDER BY ts DESC, doc_id ASC \
                 LIMIT ?"
            );
            if let Ok(mut stmt) = self.conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map(params_from_iter(params.iter()), |row| {
                    let key: String = row.get(9)?;
                    Ok((Self::row_to_record(row)?, key))
                }) {
                    for item in rows.flatten() {
                        if let (Some(rec), key) = item {
                            if seen_keys.insert(key) {
                                results.push(rec);
                            }
                        }
                    }
                }
            }
        }

        // Sparse acronym / fuzzy subsequence fallback:
        // - Single-character queries have no non-literal fuzzy matches beyond Stage 2.
        // - Queries > 16 chars never do an unfiltered full-table scan.
        // - Once FTS5 already found exact hits for a multi-word or >5-char query, skip the
        //   expensive full-table LIKE scan (short <=5-char single-word acronyms like "rfp"
        //   still supplement sparse FTS hits).
        let trimmed_chars = trimmed.chars().count();
        let is_short_acronym =
            trimmed_chars <= MAX_ACRONYM_SUPPLEMENT_CHARS && !trimmed.contains(char::is_whitespace);
        let should_run_stage3 = trimmed_chars >= 2
            && trimmed_chars <= MAX_SUBSEQUENCE_LIKE_CHARS
            && results.len() < 250
            && (results.is_empty() || fts_expr.is_none() || is_short_acronym);

        if should_run_stage3 {
            let remaining = max_candidates
                .saturating_sub(results.len())
                .min(MAX_SUBSEQUENCE_FALLBACK_ROWS);
            if remaining > 0 {
                if let Some(subseq_pat) = Self::like_subsequence_pattern(trimmed) {
                    let mut params = Vec::new();
                    let where_clause =
                        Self::build_filter_clause(kinds, agents, project, &mut params, "", false);
                    params.push(rusqlite::types::Value::Text(subseq_pat));
                    params.push(rusqlite::types::Value::Integer(remaining as i64));
                    let sql = format!(
                        "SELECT agent, kind, session_id, project, title, text, ts, interrupted, meta_json, item_key \
                         FROM search_items \
                         WHERE {where_clause} AND text LIKE ? ESCAPE '\\' \
                         ORDER BY ts DESC, doc_id ASC \
                         LIMIT ?"
                    );
                    if let Ok(mut stmt) = self.conn.prepare(&sql) {
                        if let Ok(rows) = stmt.query_map(params_from_iter(params.iter()), |row| {
                            let key: String = row.get(9)?;
                            Ok((Self::row_to_record(row)?, key))
                        }) {
                            for item in rows.flatten() {
                                if let (Some(rec), key) = item {
                                    if seen_keys.insert(key) {
                                        results.push(rec);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        results
    }

    pub fn find_by_key(&self, key_hex: &str) -> Option<Record> {
        self.conn
            .query_row(
                "SELECT agent, kind, session_id, project, title, text, ts, interrupted, meta_json \
                 FROM search_items WHERE item_key = ?1",
                [key_hex],
                Self::row_to_record,
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
    }

    /// Every item of `kinds`, of `agents` only when that list is not empty.
    pub fn total_count(&self, kinds: &[RecordKind], agents: &[Agent]) -> usize {
        let mut params = Vec::new();
        let where_clause = Self::build_filter_clause(kinds, agents, None, &mut params, "", false);
        let sql = format!("SELECT COUNT(*) FROM search_items WHERE {where_clause}");
        self.conn
            .query_row(&sql, params_from_iter(params.iter()), |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0)
            .max(0) as usize
    }

    /// The projects and agents of the items of `kinds`, of `agents` only when that list is not empty.
    pub fn facets(&self, kinds: &[RecordKind], agents: &[Agent]) -> (Vec<String>, Vec<Agent>) {
        let mut params = Vec::new();
        // Always include `kind IN (...)` so SQLite uses the covering index
        // `idx_search_items_kind_project_ts(kind, project, ts DESC, agent)`.
        let where_clause = Self::build_filter_clause(kinds, agents, None, &mut params, "", true);

        let mut projects = Vec::new();
        let proj_sql = format!(
            "SELECT project FROM search_items WHERE {where_clause} AND project <> '' \
             GROUP BY project ORDER BY MAX(ts) DESC LIMIT 400"
        );
        if let Ok(mut stmt) = self.conn.prepare(&proj_sql) {
            if let Ok(rows) = stmt.query_map(params_from_iter(params.iter()), |row| {
                row.get::<_, String>(0)
            }) {
                projects.extend(rows.flatten());
            }
        }

        let mut present_set = HashSet::new();
        let agent_sql = format!("SELECT DISTINCT agent FROM search_items WHERE {where_clause}");
        if let Ok(mut stmt) = self.conn.prepare(&agent_sql) {
            if let Ok(rows) = stmt.query_map(params_from_iter(params.iter()), |row| {
                row.get::<_, String>(0)
            }) {
                for label in rows.flatten() {
                    if let Some(agent) = Agent::parse(&label) {
                        present_set.insert(agent);
                    }
                }
            }
        }
        let present_agents = ALL_AGENTS
            .into_iter()
            .filter(|a| present_set.contains(a))
            .collect();

        (projects, present_agents)
    }

    pub fn load_recent_records(&self, kinds: &[RecordKind], limit: usize) -> Vec<Record> {
        self.query_empty_page(kinds, &[], None, 0, limit).records
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(agent: Agent, kind: RecordKind, text: &str, ts: i64) -> Record {
        Record {
            agent,
            kind,
            interrupted: false,
            title: "Sample title".to_string(),
            text: text.to_string(),
            project: "/tmp/project".to_string(),
            session: "sess-1".to_string(),
            ts,
            meta: Meta::default(),
        }
    }

    #[test]
    fn one_chats_answers_are_found_by_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = SearchStore::open(dir.path()).expect("open search store");
        for query in [ANSWER_KEYS_OF_FILE, DELETE_ANSWERS_OF_FILE] {
            let plan: String = store
                .conn
                .query_row(
                    &format!("EXPLAIN QUERY PLAN {query}"),
                    ["/a.jsonl"],
                    |row| row.get(3),
                )
                .unwrap();
            assert!(plan.contains("idx_search_items_source_path"), "{plan}");
        }
    }

    #[test]
    fn fresh_store_sets_incremental_auto_vacuum_detail_none_and_empty_default_meta() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = SearchStore::open(dir.path()).expect("open search store");

        let auto_vacuum: i64 = store
            .conn
            .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
            .unwrap();
        let user_version: i64 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let journal_mode: String = store
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(auto_vacuum, 2, "auto_vacuum must be INCREMENTAL (2)");
        assert_eq!(user_version, SCHEMA_VERSION);
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

        let fts_sql: String = store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'search_items_fts'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            fts_sql.contains("detail=none"),
            "expected detail=none: {fts_sql}"
        );

        let trigger_sql: String = store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'search_items_au'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            trigger_sql.contains("WHEN old.text <> new.text OR old.title <> new.title"),
            "expected guarded update trigger: {trigger_sql}"
        );

        let idx_sql: String = store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'idx_search_items_source_path'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            idx_sql.contains("WHERE source_path <> ''"),
            "expected partial source_path index: {idx_sql}"
        );

        let rec = sample_record(
            Agent::Claude,
            RecordKind::User,
            "refactor sqlite migration pipeline cleanly with \"quoted\" paths",
            1_700_000_000,
        );
        let stats = store.sync_user_records(&[rec.clone()]);
        assert_eq!(stats.written, 1);
        assert!(stats.complete);

        let stored_meta: String = store
            .conn
            .query_row("SELECT meta_json FROM search_items LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            stored_meta, "",
            "default meta should not repeat 184-byte JSON"
        );

        // Multi-word, long-token, and quoted queries must work under detail=none trigram FTS5.
        let hits = store.query_candidates("refactor migration", &[], &[], None, 50);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, rec.text);
        assert_eq!(hits[0].meta, Meta::default());

        let quoted_hits = store.query_candidates("\"quoted\" pipeline", &[], &[], None, 50);
        assert_eq!(quoted_hits.len(), 1);

        let short_hits = store.query_candidates("sq", &[], &[], None, 50);
        assert_eq!(short_hits.len(), 1);

        // Scattered trigrams without the actual word must not false-positive under detail=none
        // (6-char token exercises Stage 1 FTS5 + ASCII LIKE without Stage 3 <=5-char acronym fallback).
        let scattered = sample_record(
            Agent::Claude,
            RecordKind::User,
            "planetarium explanation without the other words",
            1_700_000_005,
        );
        let non_match = sample_record(
            Agent::Claude,
            RecordKind::User,
            "plate and net lane scattered trigrams only",
            1_700_000_006,
        );
        assert_eq!(store.sync_user_records(&[scattered, non_match]).written, 2);
        let planet_hits = store.query_candidates("planet", &[], &[], None, 50);
        assert_eq!(planet_hits.len(), 1);
        assert!(planet_hits[0].text.contains("planetarium"));

        // Verify metadata-only update does NOT fire the FTS update trigger.
        store
            .conn
            .execute_batch(
                "CREATE TEMP TABLE fts_fire_log (n INTEGER);
                 CREATE TEMP TRIGGER spy_fts AFTER INSERT ON search_items_fts_data BEGIN
                     INSERT INTO fts_fire_log VALUES (1);
                 END;",
            )
            .unwrap();
        let mut updated = rec.clone();
        updated.ts += 100;
        updated.project = "/tmp/other".to_string();
        assert_eq!(store.sync_user_records(&[updated]).written, 1);
        let fts_writes: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM fts_fire_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            fts_writes, 0,
            "metadata-only update must not rewrite FTS5 entries"
        );
        let hits_after = store.query_candidates("pipeline", &[], &[], None, 50);
        assert_eq!(hits_after.len(), 1);
        assert_eq!(hits_after[0].project, "/tmp/other");
    }

    #[test]
    fn v1_store_serves_immediately_and_migrates_preserving_deleted_transcript_rows() {
        let dir = tempfile::tempdir().unwrap();
        let v1_path = SearchStore::legacy_v1_path_for(dir.path());
        {
            // Seed a legacy v1 search_index.sqlite3 containing an answer whose file is already gone.
            let conn = Connection::open(&v1_path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE indexed_files (
                     path TEXT PRIMARY KEY,
                     agent TEXT NOT NULL,
                     size INTEGER NOT NULL,
                     mtime_ns INTEGER NOT NULL,
                     updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE search_items (
                     doc_id INTEGER PRIMARY KEY,
                     item_key TEXT NOT NULL UNIQUE,
                     agent TEXT NOT NULL,
                     kind TEXT NOT NULL,
                     session_id TEXT NOT NULL,
                     project TEXT NOT NULL,
                     title TEXT NOT NULL,
                     text TEXT NOT NULL,
                     ts INTEGER NOT NULL,
                     interrupted INTEGER NOT NULL DEFAULT 0,
                     meta_json TEXT NOT NULL,
                     source_path TEXT NOT NULL DEFAULT ''
                 );
                 CREATE VIRTUAL TABLE search_items_fts USING fts5(
                     text, title, content='search_items', content_rowid='doc_id', tokenize='trigram'
                 );
                 INSERT INTO indexed_files VALUES ('/nonexistent/deleted-30d-ago.jsonl', 'claude', 123, 1, 100);
                 INSERT INTO search_items VALUES (
                     1, '0000000000000001', 'claude', 'agent_answer', 's-old', '/p', 'Old chat',
                     'preserved answer from transcript deleted 30 days ago', 1700000000, 0, '{}',
                     '/nonexistent/deleted-30d-ago.jsonl'
                 );
                 INSERT INTO search_items_fts(rowid, text, title)
                 VALUES (1, 'preserved answer from transcript deleted 30 days ago', 'Old chat');
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }

        // Opening before migration serves v1 immediately (~1ms) with zero data loss.
        let store_v1 = SearchStore::open(dir.path()).expect("open legacy v1 immediately");
        assert!(store_v1.needs_v2_migration());
        assert_eq!(store_v1.db_path(), v1_path);
        assert_eq!(
            store_v1
                .query_candidates("deleted 30 days", &[], &[], None, 10)
                .len(),
            1
        );

        // Non-destructive v1 -> v2 migration copies all rows (including deleted-file answers).
        assert!(SearchStore::migrate_v1_to_v2(dir.path()));
        assert!(SearchStore::has_v2(dir.path()));
        drop(store_v1);
        SearchStore::remove_legacy_v1_files(dir.path());
        assert!(!v1_path.exists());

        let store_v2 = SearchStore::open(dir.path()).expect("open migrated v2");
        assert!(!store_v2.needs_v2_migration());
        let version: i64 = store_v2
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let auto_vacuum: i64 = store_v2
            .conn
            .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(auto_vacuum, 2);
        let hits = store_v2.query_candidates("deleted 30 days", &[], &[], None, 10);
        assert_eq!(
            hits.len(),
            1,
            "missing-file historical answer must survive v1 -> v2 migration"
        );
        let stored_meta: String = store_v2
            .conn
            .query_row(
                "SELECT meta_json FROM search_items WHERE doc_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored_meta, "");
    }
}
