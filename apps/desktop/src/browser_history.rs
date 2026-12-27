use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use futures::channel::oneshot;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

mod sign_in_address;

const RETENTION_DAYS: i64 = 90;
const MAX_VISITS_KEPT: i64 = 10_000;
const VACUUM_MIN_FREE_PAGES: i64 = 256;

#[derive(Clone)]
pub(crate) struct HistoryPage {
    pub(crate) project_id: String,
    pub(crate) project_name: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) favicon_url: Option<String>,
    pub(crate) remote_machine_id: Option<String>,
}

impl HistoryPage {
    /// The page as History stores it (sign_in_address.rs).
    fn without_sign_in_secrets(mut self) -> Self {
        let clean = sign_in_address::without_sign_in_secrets(&self.url);
        if clean.repeats_secret(&self.title) {
            self.title.clear();
        }
        self.url = clean.url;
        self
    }
}

/// One visit as the history modal lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryEntry {
    pub(crate) id: i64,
    pub(crate) project_name: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) favicon_url: Option<String>,
    /// Milliseconds since the Unix epoch; 0 for pages imported from tab history.
    pub(crate) visited_at: i64,
}

/// One page of visits, newest first, and whether older ones remain.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HistoryQueryResult {
    pub(crate) entries: Vec<HistoryEntry>,
    pub(crate) has_more: bool,
}

enum Command {
    Record {
        key: (u64, u64),
        page: HistoryPage,
        navigation: bool,
    },
    Import(Vec<HistoryPage>),
    Query {
        project_id: Option<String>,
        query: String,
        before: Option<(i64, i64)>,
        reply: oneshot::Sender<Result<HistoryQueryResult, String>>,
    },
    Get {
        id: i64,
        reply: oneshot::Sender<Result<Option<HistoryPage>, String>>,
    },
}

/// CDXC:Browser 2026-09-09 DECISION:
/// User: save Browser history across projects and restarts, including page titles and favicons for the history popup.
/// A separate visit store survives tab closure and back/forward-list truncation; the single database worker preserves navigation/metadata order without disk I/O on the UI thread.
///
/// The worker is started on first use; when its thread cannot start, nothing is kept, so the next
/// call tries again, and the failure is logged once.
fn sender() -> Option<mpsc::Sender<Command>> {
    static SENDER: Mutex<Option<mpsc::Sender<Command>>> = Mutex::new(None);
    static LOGGED_START_FAILURE: AtomicBool = AtomicBool::new(false);
    let mut slot = SENDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(sender) = slot.as_ref() {
        return Some(sender.clone());
    }
    let (sender, receiver) = mpsc::channel();
    match std::thread::Builder::new()
        .name("browser-history".into())
        .spawn(move || run_worker(receiver))
    {
        Ok(_) => {
            *slot = Some(sender.clone());
            Some(sender)
        }
        Err(error) => {
            if !LOGGED_START_FAILURE.swap(true, Ordering::Relaxed) {
                eprintln!("Could not start browser history worker: {error}");
            }
            None
        }
    }
}

fn run_worker(receiver: mpsc::Receiver<Command>) {
    let database = open_database().map_err(|error| error.to_string());
    let mut current_visits = HashMap::<(u64, u64), (i64, String)>::new();
    for command in receiver {
        match command {
            Command::Record {
                key,
                page,
                navigation,
            } => {
                let address = page.url.clone();
                let page = page.without_sign_in_secrets();
                let result = database.as_ref().map_err(Clone::clone).and_then(|db| {
                    record_visit(db, &mut current_visits, key, page, address, navigation)
                        .map_err(|error| error.to_string())
                });
                if let Err(error) = result {
                    eprintln!("Could not save browser history: {error}");
                }
            }
            Command::Import(pages) => {
                let pages = pages
                    .into_iter()
                    .map(HistoryPage::without_sign_in_secrets)
                    .collect();
                let result = database
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|db| import_pages(db, pages).map_err(|error| error.to_string()));
                if let Err(error) = result {
                    eprintln!("Could not import browser history: {error}");
                }
            }
            Command::Query {
                project_id,
                query,
                before,
                reply,
            } => {
                let result = database.as_ref().map_err(Clone::clone).and_then(|db| {
                    query_visits(db, project_id, query, before).map_err(|error| error.to_string())
                });
                let _ = reply.send(result);
            }
            Command::Get { id, reply } => {
                let result = database
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|db| get_visit(db, id).map_err(|error| error.to_string()));
                let _ = reply.send(result);
            }
        }
    }
}

fn favicon_hash(data: &str) -> String {
    let digest = Sha256::digest(data.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn store_favicon(db: &Connection, favicon: Option<&str>) -> rusqlite::Result<Option<String>> {
    let Some(data) = favicon.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let hash = favicon_hash(data);
    db.prepare_cached("INSERT OR IGNORE INTO favicons (hash, data) VALUES (?1, ?2)")?
        .execute(params![hash, data])?;
    Ok(Some(hash))
}

fn record_visit(
    db: &Connection,
    current_visits: &mut HashMap<(u64, u64), (i64, String)>,
    key: (u64, u64),
    page: HistoryPage,
    // Where the tab really is, codes and all: two sign-ins in a row are two visits.
    address: String,
    navigation: bool,
) -> rusqlite::Result<()> {
    let current = current_visits.get(&key).filter(|(_, url)| *url == address);
    if let Some((id, _)) = current {
        let fav_hash = store_favicon(db, page.favicon_url.as_deref())?;
        db.execute(
            "UPDATE visits SET title = CASE WHEN ?1 = '' THEN title ELSE ?1 END,
                favicon_hash = COALESCE(?2, favicon_hash),
                favicon_url = CASE WHEN ?2 IS NOT NULL THEN NULL ELSE favicon_url END,
                project_name = CASE WHEN ?3 = '' THEN project_name ELSE ?3 END WHERE id = ?4",
            params![page.title, fav_hash, page.project_name, id],
        )?;
    } else if navigation {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        insert_visit(db, &page, timestamp)?;
        current_visits.insert(key, (db.last_insert_rowid(), address));
    }
    Ok(())
}

fn get_visit(db: &Connection, id: i64) -> rusqlite::Result<Option<HistoryPage>> {
    db.query_row(
        "SELECT v.project_id, v.project_name, v.url, v.title, COALESCE(f.data, v.favicon_url), v.remote_machine_id
         FROM visits v
         LEFT JOIN favicons f ON f.hash = v.favicon_hash
         WHERE v.id = ?1",
        [id],
        |row| Ok(HistoryPage {
            project_id: row.get(0)?, project_name: row.get(1)?, url: row.get(2)?,
            title: row.get(3)?, favicon_url: row.get(4)?, remote_machine_id: row.get(5)?,
        }),
    ).optional()
}

fn init_database(db: &Connection) -> anyhow::Result<()> {
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA journal_size_limit=524288; PRAGMA temp_store=MEMORY;
        CREATE TABLE IF NOT EXISTS visits (
            id INTEGER PRIMARY KEY, project_id TEXT NOT NULL, project_name TEXT NOT NULL,
            url TEXT NOT NULL, title TEXT NOT NULL, favicon_url TEXT, remote_machine_id TEXT, visited_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS favicons (
            hash TEXT PRIMARY KEY,
            data TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS visits_recent ON visits(visited_at DESC, id DESC);
        CREATE INDEX IF NOT EXISTS visits_project ON visits(project_id, visited_at DESC, id DESC);
        CREATE TABLE IF NOT EXISTS migrations (name TEXT PRIMARY KEY);")?;
    let has_favicon_hash: bool = db
        .prepare("PRAGMA table_info(visits)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .flatten()
        .any(|col| col == "favicon_hash");
    if !has_favicon_hash {
        db.execute("ALTER TABLE visits ADD COLUMN favicon_hash TEXT", [])?;
    }
    db.execute(
        "CREATE INDEX IF NOT EXISTS visits_favicon_hash ON visits(favicon_hash) WHERE favicon_hash IS NOT NULL",
        [],
    )?;
    migrate_inline_favicons(db)?;
    prune_and_maintain(db)?;
    Ok(())
}

/// Moves existing inline `favicon_url` payloads (often multi-KB base64 `data:` URIs duplicated
/// across hundreds of visits) into the content-addressed `favicons` table.
fn migrate_inline_favicons(db: &Connection) -> rusqlite::Result<usize> {
    let has_inline: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM visits WHERE favicon_url IS NOT NULL AND favicon_url <> '')",
        [],
        |row| row.get(0),
    )?;
    if !has_inline {
        return Ok(0);
    }
    let tx = db.unchecked_transaction()?;
    let rows: Vec<(i64, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, favicon_url FROM visits WHERE favicon_url IS NOT NULL AND favicon_url <> ''",
        )?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut migrated = 0usize;
    {
        let mut insert_fav =
            tx.prepare_cached("INSERT OR IGNORE INTO favicons (hash, data) VALUES (?1, ?2)")?;
        let mut update_visit = tx.prepare_cached(
            "UPDATE visits SET favicon_hash = ?1, favicon_url = NULL WHERE id = ?2",
        )?;
        for (id, raw) in rows {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                tx.execute("UPDATE visits SET favicon_url = NULL WHERE id = ?1", [id])?;
                continue;
            }
            let hash = favicon_hash(trimmed);
            insert_fav.execute(params![hash, trimmed])?;
            update_visit.execute(params![hash, id])?;
            migrated += 1;
        }
    }
    tx.commit()?;
    Ok(migrated)
}

/// Bounds history age/row count, removes unreferenced favicons, reclaims space when heavily
/// fragmented, and updates SQLite planner statistics.
fn prune_and_maintain(db: &Connection) -> rusqlite::Result<()> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let cutoff_ms = now_ms.saturating_sub(RETENTION_DAYS * 24 * 60 * 60 * 1000);
    let mut deleted = 0usize;
    if cutoff_ms > 0 {
        deleted += db.execute(
            "DELETE FROM visits WHERE visited_at > 0 AND visited_at < ?1",
            [cutoff_ms],
        )?;
    }
    let total: i64 = db.query_row("SELECT COUNT(*) FROM visits", [], |row| row.get(0))?;
    if total > MAX_VISITS_KEPT {
        deleted += db.execute(
            "DELETE FROM visits WHERE id NOT IN (
               SELECT id FROM visits ORDER BY visited_at DESC, id DESC LIMIT ?1
             )",
            [MAX_VISITS_KEPT],
        )?;
    }
    if deleted > 0 {
        db.execute(
            "DELETE FROM favicons WHERE NOT EXISTS (
               SELECT 1 FROM visits v WHERE v.favicon_hash = favicons.hash
             )",
            [],
        )?;
    }
    let free_pages: i64 = db
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .unwrap_or(0);
    let total_pages: i64 = db
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .unwrap_or(0);
    if free_pages >= VACUUM_MIN_FREE_PAGES && free_pages * 4 >= total_pages {
        let _ = db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
    }
    let _ = db.execute_batch("PRAGMA optimize;");
    Ok(())
}

fn open_database() -> anyhow::Result<Connection> {
    let directory = &crate::shared_settings::ghostex_storage_paths().state_dir;
    std::fs::create_dir_all(directory)?;
    let db = Connection::open(directory.join("browser-history.sqlite3"))?;
    init_database(&db)?;
    Ok(db)
}

fn insert_visit(db: &Connection, page: &HistoryPage, timestamp: i64) -> rusqlite::Result<usize> {
    let fav_hash = store_favicon(db, page.favicon_url.as_deref())?;
    db.execute(
        "INSERT INTO visits(project_id, project_name, url, title, favicon_url, favicon_hash, remote_machine_id, visited_at) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7)",
        params![
            page.project_id,
            page.project_name,
            page.url,
            page.title,
            fav_hash,
            page.remote_machine_id,
            timestamp
        ],
    )
}

fn import_pages(db: &Connection, pages: Vec<HistoryPage>) -> rusqlite::Result<()> {
    let transaction = db.unchecked_transaction()?;
    let imported: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM migrations WHERE name = 'tab-history')",
        [],
        |row| row.get(0),
    )?;
    if !imported {
        for page in pages {
            let exists: bool = transaction.query_row("SELECT EXISTS(SELECT 1 FROM visits WHERE project_id = ?1 AND url = ?2 AND remote_machine_id IS ?3)", params![page.project_id, page.url, page.remote_machine_id], |row| row.get(0))?;
            if !exists {
                insert_visit(&transaction, &page, 0)?;
            }
        }
        transaction.execute("INSERT INTO migrations(name) VALUES ('tab-history')", [])?;
    }
    transaction.commit()
}

fn query_visits(
    db: &Connection,
    project_id: Option<String>,
    query: String,
    before: Option<(i64, i64)>,
) -> rusqlite::Result<HistoryQueryResult> {
    let mut statement = db.prepare(
        "SELECT v.id, v.project_name, v.url, v.title, COALESCE(f.data, v.favicon_url), v.visited_at
        FROM visits v
        LEFT JOIN favicons f ON f.hash = v.favicon_hash
        WHERE (?1 IS NULL OR v.project_id = ?1) AND (?2 = '' OR instr(lower(v.title || ' ' || v.url || ' ' || v.project_name), lower(?2)) > 0)
        AND (?3 IS NULL OR v.visited_at < ?3 OR (v.visited_at = ?3 AND v.id < ?4))
        ORDER BY v.visited_at DESC, v.id DESC LIMIT 101",
    )?;
    let mut entries = statement
        .query_map(
            params![
                project_id,
                query,
                before.map(|(time, _)| time),
                before.map(|(_, id)| id)
            ],
            |row| {
                Ok(HistoryEntry {
                    id: row.get(0)?,
                    project_name: row.get(1)?,
                    url: row.get(2)?,
                    title: row.get(3)?,
                    favicon_url: row.get(4)?,
                    visited_at: row.get(5)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = entries.len() > 100;
    entries.truncate(100);
    Ok(HistoryQueryResult { entries, has_more })
}

pub(crate) fn record(key: (u64, u64), page: HistoryPage, navigation: bool) {
    let Some(sender) = sender() else {
        return;
    };
    if sender
        .send(Command::Record {
            key,
            page,
            navigation,
        })
        .is_err()
    {
        eprintln!("Browser history worker stopped");
    }
}

pub(crate) fn import(pages: Vec<HistoryPage>) {
    let Some(sender) = sender() else {
        return;
    };
    if sender.send(Command::Import(pages)).is_err() {
        eprintln!("Browser history worker stopped");
    }
}

pub(crate) async fn query(
    project_id: Option<String>,
    query: String,
    before: Option<(i64, i64)>,
) -> Result<HistoryQueryResult, String> {
    let (reply, response) = oneshot::channel();
    sender()
        .ok_or_else(|| "The browser history worker could not start.".to_string())?
        .send(Command::Query {
            project_id,
            query,
            before,
            reply,
        })
        .map_err(|e| e.to_string())?;
    response.await.map_err(|e| e.to_string())?
}

pub(crate) async fn get(id: i64) -> Result<Option<HistoryPage>, String> {
    let (reply, response) = oneshot::channel();
    sender()
        .ok_or_else(|| "The browser history worker could not start.".to_string())?
        .send(Command::Get { id, reply })
        .map_err(|e| e.to_string())?;
    response.await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_and_deduplicates_inline_favicons_and_prunes_old_visits() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("browser-history.sqlite3");
        let favicon = format!("data:image/png;base64,{}", "A".repeat(4096));
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let old_ms = now_ms - (RETENTION_DAYS + 10) * 24 * 60 * 60 * 1000;

        // Seed pre-migration schema (no favicons table, no favicon_hash column).
        {
            let db = Connection::open(&db_path).unwrap();
            db.execute_batch(
                "CREATE TABLE visits (
                    id INTEGER PRIMARY KEY, project_id TEXT NOT NULL, project_name TEXT NOT NULL,
                    url TEXT NOT NULL, title TEXT NOT NULL, favicon_url TEXT, remote_machine_id TEXT, visited_at INTEGER NOT NULL
                );
                CREATE TABLE migrations (name TEXT PRIMARY KEY);",
            )
            .unwrap();
            for i in 0..10 {
                db.execute(
                    "INSERT INTO visits (project_id, project_name, url, title, favicon_url, visited_at)
                     VALUES ('P1', 'Ghostex', ?1, ?2, ?3, ?4)",
                    params![format!("https://example.com/{i}"), format!("Page {i}"), favicon, now_ms - i],
                )
                .unwrap();
            }
            // Expired row > 90 days old with a distinct favicon.
            db.execute(
                "INSERT INTO visits (project_id, project_name, url, title, favicon_url, visited_at)
                 VALUES ('P1', 'Ghostex', 'https://old.example.com', 'Old', 'data:image/png;base64,OLD', ?1)",
                [old_ms],
            )
            .unwrap();
        }

        let db = Connection::open(&db_path).unwrap();
        init_database(&db).unwrap();

        let fav_count: i64 = db
            .query_row("SELECT COUNT(*) FROM favicons", [], |row| row.get(0))
            .unwrap();
        let inline_left: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM visits WHERE favicon_url IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let visit_count: i64 = db
            .query_row("SELECT COUNT(*) FROM visits", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            fav_count, 1,
            "all 10 active visits must share 1 favicon row and expired favicon pruned"
        );
        assert_eq!(
            inline_left, 0,
            "inline favicon_url must be cleared after migration"
        );
        assert_eq!(visit_count, 10, "expired >90d visit must be pruned");

        // New inserts reuse the deduplicated favicon row.
        insert_visit(
            &db,
            &HistoryPage {
                project_id: "P1".to_string(),
                project_name: "Ghostex".to_string(),
                url: "https://example.com/new".to_string(),
                title: "New".to_string(),
                favicon_url: Some(favicon.clone()),
                remote_machine_id: None,
            },
            now_ms + 10,
        )
        .unwrap();
        let new_id = db.last_insert_rowid();
        let fav_count_after: i64 = db
            .query_row("SELECT COUNT(*) FROM favicons", [], |row| row.get(0))
            .unwrap();
        assert_eq!(fav_count_after, 1);
        assert_eq!(
            get_visit(&db, new_id)
                .unwrap()
                .unwrap()
                .favicon_url
                .as_deref(),
            Some(favicon.as_str())
        );

        let queried = query_visits(&db, Some("P1".to_string()), String::new(), None).unwrap();
        assert_eq!(queried.entries.len(), 11);
        assert_eq!(
            queried.entries[0].favicon_url.as_deref(),
            Some(favicon.as_str())
        );
    }
}
