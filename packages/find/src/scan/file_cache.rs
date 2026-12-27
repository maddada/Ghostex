//! Rebuildable per-file scan cache (`scan_cache.sqlite3`) shared by `gx f` and `gxserver`.
//!
//! Avoids re-reading gigabytes of unchanged JSONL transcripts (Cursor, Grok, Pi, OMP,
//! Claude history, Antigravity first-prompts) on every scan while staying 100% derived
//! and safe to delete.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{params, Connection, ErrorCode, TransactionBehavior};

use crate::agent::Agent;

use super::Record;

const SCAN_CACHE_FILE_NAME: &str = "scan_cache.sqlite3";
const SCAN_CACHE_SCHEMA_VERSION: i64 = 1;
const SCAN_CACHE_VACUUM_MIN_FREE_PAGES: i64 = 64;
const SCAN_CACHE_VACUUM_PAGES: i64 = 256;

const SCAN_CACHE_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS file_records (
    agent TEXT NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (agent, path)
);
"#;

enum CacheInitError {
    Recreate,
    Transient,
}

fn is_corruption_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(e.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

impl From<rusqlite::Error> for CacheInitError {
    fn from(err: rusqlite::Error) -> Self {
        if is_corruption_error(&err) {
            Self::Recreate
        } else {
            Self::Transient
        }
    }
}

fn remove_db_files(path: &Path) {
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(PathBuf::from(format!("{}-wal", path.display())));
    let _ = fs::remove_file(PathBuf::from(format!("{}-shm", path.display())));
}

#[derive(Clone, Debug)]
pub(super) struct CachedEntry {
    pub(super) size: u64,
    pub(super) mtime_ns: i64,
    pub(super) payload: String,
}

#[derive(Default)]
pub(super) struct AgentFileCache {
    pub(super) existing: HashMap<String, CachedEntry>,
    pub(super) updates: Vec<(String, u64, i64, String)>,
    pub(super) live_paths: Vec<String>,
    pub(super) prune_missing: bool,
}

impl AgentFileCache {
    pub(super) fn get_records(&self, path: &Path, size: u64, mtime_ns: i64) -> Option<Vec<Record>> {
        let key = path.to_string_lossy();
        let entry = self.existing.get(key.as_ref())?;
        if entry.size != size || entry.mtime_ns != mtime_ns {
            return None;
        }
        serde_json::from_str::<Vec<Record>>(&entry.payload).ok()
    }

    pub(super) fn get_raw(&self, key: &str, size: u64, mtime_ns: i64) -> Option<&str> {
        let entry = self.existing.get(key)?;
        if entry.size != size || entry.mtime_ns != mtime_ns {
            return None;
        }
        Some(&entry.payload)
    }

    pub(super) fn put_records(
        &mut self,
        path: &Path,
        size: u64,
        mtime_ns: i64,
        records: &[Record],
    ) {
        if let Ok(payload) = serde_json::to_string(records) {
            self.updates
                .push((path.to_string_lossy().into_owned(), size, mtime_ns, payload));
        }
    }

    pub(super) fn put_raw(&mut self, key: String, size: u64, mtime_ns: i64, payload: String) {
        self.updates.push((key, size, mtime_ns, payload));
    }

    pub(super) fn mark_live(&mut self, path: &Path) {
        self.live_paths.push(path.to_string_lossy().into_owned());
    }
}

pub(super) fn stat_stamp(meta: &fs::Metadata) -> Option<(u64, i64)> {
    let mtime_ns = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos()
        .min(i64::MAX as u128) as i64;
    Some((meta.len(), mtime_ns))
}

pub(super) struct ScanCacheDb {
    conn: Connection,
}

impl ScanCacheDb {
    pub(super) fn open(cache_root: &Path) -> Option<Self> {
        if cache_root.as_os_str().is_empty() || !cache_root.is_absolute() {
            return None;
        }
        let _ = fs::create_dir_all(cache_root);
        let db_path = cache_root.join(SCAN_CACHE_FILE_NAME);
        let conn = Self::open_or_recreate(&db_path)?;
        Some(Self { conn })
    }

    /// Opens the scan cache, recreating it only on database corruption or schema mismatch.
    /// Never unlinks the cache on transient lock (`SQLITE_BUSY`) or full-disk (`SQLITE_FULL`) errors.
    fn open_or_recreate(db_path: &Path) -> Option<Connection> {
        let should_recreate = match Connection::open(db_path) {
            Ok(mut conn) => match Self::init(&mut conn) {
                Ok(()) => return Some(conn),
                Err(CacheInitError::Recreate) => true,
                Err(CacheInitError::Transient) => return None,
            },
            Err(err) if is_corruption_error(&err) => true,
            Err(_) => return None,
        };
        if !should_recreate {
            return None;
        }
        remove_db_files(db_path);
        let mut conn = Connection::open(db_path).ok()?;
        Self::init(&mut conn).ok()?;
        Some(conn)
    }

    fn init(conn: &mut Connection) -> Result<(), CacheInitError> {
        conn.busy_timeout(Duration::from_secs(5))?;
        let ver: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if ver != 0 && ver != SCAN_CACHE_SCHEMA_VERSION {
            return Err(CacheInitError::Recreate);
        }
        // `PRAGMA auto_vacuum = INCREMENTAL` must precede `journal_mode = WAL` on a fresh file.
        if ver == 0 {
            let _ = conn.pragma_update(None, "auto_vacuum", "INCREMENTAL");
        }
        let journal_mode: String =
            conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "journal_size_limit", 524_288)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        if ver == SCAN_CACHE_SCHEMA_VERSION {
            return Ok(());
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let tx_ver: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if tx_ver == 0 {
            tx.execute_batch(SCAN_CACHE_SCHEMA_SQL)?;
            tx.pragma_update(None, "user_version", SCAN_CACHE_SCHEMA_VERSION)?;
        } else if tx_ver != SCAN_CACHE_SCHEMA_VERSION {
            return Err(CacheInitError::Recreate);
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn load_all(&self) -> HashMap<String, HashMap<String, CachedEntry>> {
        let mut by_agent: HashMap<String, HashMap<String, CachedEntry>> = HashMap::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT agent, path, size, mtime_ns, payload FROM file_records")
        else {
            return by_agent;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
            ))
        }) else {
            return by_agent;
        };
        for (agent, path, size, mtime_ns, payload) in rows.flatten() {
            by_agent.entry(agent).or_default().insert(
                path,
                CachedEntry {
                    size: size.max(0) as u64,
                    mtime_ns,
                    payload,
                },
            );
        }
        by_agent
    }

    pub(super) fn apply_updates(&mut self, batches: &[(Agent, AgentFileCache)]) {
        let has_work = batches.iter().any(|(_, cache)| {
            !cache.updates.is_empty()
                || (cache.prune_missing && cache.existing.len() > cache.live_paths.len())
        });
        if !has_work {
            return;
        }
        let Ok(tx) = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        else {
            return;
        };
        {
            let Ok(mut upsert) = tx.prepare_cached(
                "INSERT INTO file_records (agent, path, size, mtime_ns, payload) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(agent, path) DO UPDATE SET \
                     size = excluded.size, \
                     mtime_ns = excluded.mtime_ns, \
                     payload = excluded.payload",
            ) else {
                return;
            };
            let Ok(mut delete) =
                tx.prepare_cached("DELETE FROM file_records WHERE agent = ?1 AND path = ?2")
            else {
                return;
            };
            for (agent, cache) in batches {
                let label = agent.label();
                for (path, size, mtime_ns, payload) in &cache.updates {
                    let _ = upsert.execute(params![label, path, *size as i64, *mtime_ns, payload]);
                }
                if cache.prune_missing && !cache.existing.is_empty() {
                    let live: std::collections::HashSet<&str> =
                        cache.live_paths.iter().map(String::as_str).collect();
                    for old_path in cache.existing.keys() {
                        if !live.contains(old_path.as_str()) {
                            let _ = delete.execute(params![label, old_path]);
                        }
                    }
                }
            }
        }
        if tx.commit().is_ok() {
            let auto_vacuum: i64 = self
                .conn
                .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
                .unwrap_or(0);
            if auto_vacuum == 2 {
                let free_pages: i64 = self
                    .conn
                    .pragma_query_value(None, "freelist_count", |row| row.get(0))
                    .unwrap_or(0);
                if free_pages >= SCAN_CACHE_VACUUM_MIN_FREE_PAGES {
                    if let Ok(mut stmt) = self.conn.prepare(&format!(
                        "PRAGMA incremental_vacuum({SCAN_CACHE_VACUUM_PAGES})"
                    )) {
                        if let Ok(mut rows) = stmt.query([]) {
                            while let Ok(Some(_)) = rows.next() {}
                        }
                    }
                }
            }
            let _ = self.conn.execute_batch("PRAGMA optimize;");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_scan_cache_uses_incremental_vacuum_and_reclaims_deleted_pages() {
        let dir = tempfile::tempdir().unwrap();

        let mut cache = ScanCacheDb::open(dir.path()).expect("open fresh v1 scan cache");
        let av: i64 = cache
            .conn
            .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
            .unwrap();
        let ver: i64 = cache
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(av, 2, "auto_vacuum must be INCREMENTAL");
        assert_eq!(ver, SCAN_CACHE_SCHEMA_VERSION);

        // Insert enough payload (>64 pages) and then prune all of it so incremental_vacuum shrinks the file.
        let big_payload = "x".repeat(12_000);
        let mut insert_batch = AgentFileCache::default();
        for i in 0..40 {
            insert_batch.updates.push((
                format!("/tmp/f-{i}.jsonl"),
                12_000,
                i as i64,
                big_payload.clone(),
            ));
        }
        cache.apply_updates(&[(Agent::Claude, insert_batch)]);
        let pages_before: i64 = cache
            .conn
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();

        let existing = cache
            .load_all()
            .remove(Agent::Claude.label())
            .unwrap_or_default();
        assert_eq!(existing.len(), 40);

        let prune_batch = AgentFileCache {
            existing,
            updates: Vec::new(),
            live_paths: Vec::new(),
            prune_missing: true,
        };
        cache.apply_updates(&[(Agent::Claude, prune_batch)]);
        let pages_after: i64 = cache
            .conn
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();
        let free_after: i64 = cache
            .conn
            .pragma_query_value(None, "freelist_count", |row| row.get(0))
            .unwrap();
        assert!(
            pages_after * 2 < pages_before && free_after == 0,
            "expected incremental_vacuum to reclaim all deleted pages: before={pages_before}, after={pages_after}, free_after={free_after}"
        );
    }

    #[test]
    fn existing_v1_scan_cache_is_reused_without_unlinking() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join(SCAN_CACHE_FILE_NAME);
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE file_records (
                     agent TEXT NOT NULL,
                     path TEXT NOT NULL,
                     size INTEGER NOT NULL,
                     mtime_ns INTEGER NOT NULL,
                     payload TEXT NOT NULL,
                     PRIMARY KEY (agent, path)
                 );
                 INSERT INTO file_records VALUES ('claude', '/tmp/a.jsonl', 42, 99, '[]');
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        let cache = ScanCacheDb::open(dir.path()).expect("reuse existing v1 scan cache");
        let loaded = cache.load_all();
        assert_eq!(loaded.get("claude").map(|m| m.len()), Some(1));
    }
}
