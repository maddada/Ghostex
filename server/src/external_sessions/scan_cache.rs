use super::error;
use crate::domain::DomainStateError;
use rusqlite::{Connection, TransactionBehavior};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const CACHE_FILE_NAME: &str = "external-session-scan-cache.sqlite3";
const CACHE_SCHEMA_VERSION: i64 = 1;
const VACUUM_MIN_FREE_PAGES: i64 = 64;
const VACUUM_PAGES: i64 = 256;

const CACHE_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS external_session_scan_cache (
    path TEXT PRIMARY KEY,
    modified TEXT NOT NULL,
    size INTEGER NOT NULL,
    payload TEXT NOT NULL
);
";

#[derive(PartialEq)]
struct FileStamp {
    modified: String,
    size: u64,
}

impl FileStamp {
    fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        let modified: chrono::DateTime<chrono::Utc> = metadata.modified()?.into();
        Ok(Self {
            modified: modified.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
            size: metadata.len(),
        })
    }
}

struct CachedFile {
    stamp: FileStamp,
    payload: Value,
}

/// Skip caching archived backup copies (e.g. `~/.claude-swap-backup`) that can hold tens of
/// thousands of historical transcripts and never belong in active session discovery.
fn is_backup_path(path: &str) -> bool {
    path.contains("/.claude-swap-backup/") || path.contains("\\.claude-swap-backup\\")
}

fn remove_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

fn init_cache_conn(conn: &mut Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    let ver: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if ver != 0 && ver != CACHE_SCHEMA_VERSION {
        return Err(rusqlite::Error::InvalidQuery);
    }
    // `PRAGMA auto_vacuum = INCREMENTAL` must precede `journal_mode = WAL` on a fresh database.
    if ver == 0 {
        let _ = conn.pragma_update(None, "auto_vacuum", "INCREMENTAL");
    }
    let journal_mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "journal_size_limit", 524_288)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    if ver == CACHE_SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let tx_ver: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if tx_ver == 0 {
        tx.execute_batch(CACHE_SCHEMA_SQL)?;
        tx.pragma_update(None, "user_version", CACHE_SCHEMA_VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

fn open_cache_db(path: &Path) -> Option<Connection> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut conn) = Connection::open(path) {
        if init_cache_conn(&mut conn).is_ok() {
            return Some(conn);
        }
    }
    remove_db_files(path);
    let mut conn = Connection::open(path).ok()?;
    init_cache_conn(&mut conn).ok()?;
    Some(conn)
}

fn resolve_cache_path(cache_dir: Option<&Path>, state_db: &Connection) -> Option<PathBuf> {
    if let Some(dir) = cache_dir.filter(|p| !p.as_os_str().is_empty()) {
        return Some(dir.join(CACHE_FILE_NAME));
    }
    state_db
        .path()
        .filter(|path| !path.is_empty())
        .and_then(|path| {
            Path::new(path)
                .parent()
                .map(|parent| parent.join(CACHE_FILE_NAME))
        })
}

fn legacy_table_has_rows(db: &Connection) -> bool {
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'external_session_scan_cache')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if !exists {
        return false;
    }
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM external_session_scan_cache LIMIT 1)",
        [],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Seeds live non-backup entries from `state.db`'s legacy `external_session_scan_cache` table into
/// a brand-new dedicated cache DB so upgrading from an older release avoids a cold transcript
/// rescan while immediately dropping missing-on-disk and backup-directory bloat.
fn seed_live_entries_from_legacy_state_db(state_db: &Connection) -> HashMap<String, CachedFile> {
    let mut seeded = HashMap::new();
    if !legacy_table_has_rows(state_db) {
        return seeded;
    }
    let Ok(mut statement) =
        state_db.prepare("SELECT path, modified, size, payload FROM external_session_scan_cache")
    else {
        return seeded;
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, u64>(2)?,
            row.get::<_, String>(3)?,
        ))
    }) else {
        return seeded;
    };
    for row in rows.flatten() {
        let (path, modified, size, payload) = row;
        if is_backup_path(&path) || !Path::new(&path).exists() {
            continue;
        }
        if let Ok(parsed) = serde_json::from_str(&payload) {
            seeded.insert(
                path,
                CachedFile {
                    stamp: FileStamp { modified, size },
                    payload: parsed,
                },
            );
        }
    }
    seeded
}

/// Clears rows left in `state.db`'s legacy `external_session_scan_cache` table without dropping
/// the table (go-back safe under `ai/database-rules.md`). Older releases treat an empty cache as
/// a cache miss and rebuild on demand.
pub(crate) fn clear_legacy_state_db_scan_cache(db: &Connection) -> usize {
    if !legacy_table_has_rows(db) {
        return 0;
    }
    db.execute("DELETE FROM external_session_scan_cache", [])
        .unwrap_or(0)
}

/// CDXC:Sessions 2026-09-09 WHY:
/// A scan-wide timestamp misses older transcripts copied in with preserved mtimes.
/// Remember each path's nanosecond mtime and size, including rejected transcripts and Codex's title index, across server restarts.
/// Failed reads and files modified during a read must be retried.
///
/// CDXC:Sessions 2026-12-27 WHY:
/// The scan cache previously lived inside transactional `state.db` with no deletion path,
/// growing to 12–24 MiB (21–29% of `state.db`, with 26–39% dead missing-on-disk rows) and
/// inflating `state.db` backups and WAL traffic. It now lives in its own rebuildable cache
/// SQLite file (`external-session-scan-cache.sqlite3`) with `auto_vacuum=INCREMENTAL` and prunes
/// deleted/backup entries on scan.
pub(super) struct ScanCache {
    conn: Option<Connection>,
    files: HashMap<String, CachedFile>,
    changed: HashMap<String, CachedFile>,
    seen: HashSet<String>,
}

impl ScanCache {
    pub(super) fn load(
        cache_dir: Option<&Path>,
        state_db: &Connection,
    ) -> Result<Self, DomainStateError> {
        let Some(cache_path) = resolve_cache_path(cache_dir, state_db) else {
            return Ok(Self {
                conn: None,
                files: HashMap::new(),
                changed: HashMap::new(),
                seen: HashSet::new(),
            });
        };
        let Some(conn) = open_cache_db(&cache_path) else {
            return Ok(Self {
                conn: None,
                files: HashMap::new(),
                changed: HashMap::new(),
                seen: HashSet::new(),
            });
        };
        let mut files = HashMap::new();
        {
            let mut statement = conn
                .prepare("SELECT path, modified, size, payload FROM external_session_scan_cache")
                .map_err(error)?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, u64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(error)?;
            for row in rows {
                let (path, modified, size, payload) = row.map_err(error)?;
                if let Ok(parsed) = serde_json::from_str(&payload) {
                    files.insert(
                        path,
                        CachedFile {
                            stamp: FileStamp { modified, size },
                            payload: parsed,
                        },
                    );
                }
            }
        }
        let changed = if files.is_empty() {
            seed_live_entries_from_legacy_state_db(state_db)
        } else {
            HashMap::new()
        };
        Ok(Self {
            conn: Some(conn),
            files,
            changed,
            seen: HashSet::new(),
        })
    }

    pub(super) fn read<T: Serialize + DeserializeOwned>(
        &mut self,
        path: &Path,
        read: impl FnOnce() -> io::Result<Option<T>>,
    ) -> Result<Option<T>, DomainStateError> {
        let Ok(stamp) = FileStamp::read(path) else {
            return Ok(None);
        };
        let key = path.to_string_lossy().into_owned();
        self.seen.insert(key.clone());
        if let Some(cached) = self.changed.get(&key).or_else(|| self.files.get(&key)) {
            if cached.stamp == stamp {
                return serde_json::from_value(cached.payload.clone()).map_err(error);
            }
        }
        let Ok(value) = read() else {
            return Ok(None);
        };
        if !is_backup_path(&key) && FileStamp::read(path).is_ok_and(|after| after == stamp) {
            self.changed.insert(
                key,
                CachedFile {
                    stamp,
                    payload: serde_json::to_value(&value).map_err(error)?,
                },
            );
        }
        Ok(value)
    }

    /// Saves updated entries to the cache DB and prunes entries whose files no longer exist on
    /// disk (plus any backup-directory pollution).
    pub(super) fn save(&mut self, prune_missing: bool) -> Result<(), DomainStateError> {
        let stale: Vec<String> = if prune_missing {
            self.files
                .keys()
                .filter(|path| {
                    !self.seen.contains(*path)
                        && (is_backup_path(path) || !Path::new(path.as_str()).exists())
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if self.changed.is_empty() && stale.is_empty() {
            return Ok(());
        }
        let Some(conn) = self.conn.as_mut() else {
            return Ok(());
        };
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        {
            if !self.changed.is_empty() {
                let mut upsert = tx
                    .prepare_cached(
                        "INSERT INTO external_session_scan_cache (path, modified, size, payload)
                         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(path) DO UPDATE SET
                         modified = excluded.modified, size = excluded.size, payload = excluded.payload",
                    )
                    .map_err(error)?;
                for (path, file) in &self.changed {
                    upsert
                        .execute((
                            path,
                            &file.stamp.modified,
                            file.stamp.size,
                            file.payload.to_string(),
                        ))
                        .map_err(error)?;
                }
            }
            if !stale.is_empty() {
                let mut delete = tx
                    .prepare_cached("DELETE FROM external_session_scan_cache WHERE path = ?1")
                    .map_err(error)?;
                for path in &stale {
                    delete.execute([path]).map_err(error)?;
                }
            }
        }
        tx.commit().map_err(error)?;
        if !stale.is_empty() {
            let free_pages: i64 = conn
                .pragma_query_value(None, "freelist_count", |row| row.get(0))
                .unwrap_or(0);
            if free_pages >= VACUUM_MIN_FREE_PAGES {
                if let Ok(mut stmt) =
                    conn.prepare(&format!("PRAGMA incremental_vacuum({VACUUM_PAGES})"))
                {
                    if let Ok(mut rows) = stmt.query([]) {
                        while let Ok(Some(_)) = rows.next() {}
                    }
                }
            }
        }
        let _ = conn.execute_batch("PRAGMA optimize;");
        Ok(())
    }
}
