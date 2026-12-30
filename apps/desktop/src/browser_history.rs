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

mod sign_in_address;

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

const MAX_STORED_VISITS: i64 = 20_000;
const PRUNE_EVERY_INSERTS: usize = 500;
const MAX_TRACKED_TABS: usize = 1_024;

fn run_worker(receiver: mpsc::Receiver<Command>) {
    let database = open_database().map_err(|error| error.to_string());
    if let Ok(db) = &database {
        let _ = prune_old_visits(db);
    }
    let mut current_visits = HashMap::<(u64, u64), (i64, String)>::new();
    let mut inserts_since_prune = 0usize;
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
                    let inserted =
                        record_visit(db, &mut current_visits, key, page, address, navigation)
                            .map_err(|error| error.to_string())?;
                    if inserted {
                        inserts_since_prune += 1;
                        if inserts_since_prune >= PRUNE_EVERY_INSERTS {
                            inserts_since_prune = 0;
                            let _ = prune_old_visits(db);
                        }
                    }
                    Ok(())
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
                let result = database.as_ref().map_err(Clone::clone).and_then(|db| {
                    import_pages(db, pages).map_err(|error| error.to_string())?;
                    let _ = prune_old_visits(db);
                    Ok(())
                });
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

fn record_visit(
    db: &Connection,
    current_visits: &mut HashMap<(u64, u64), (i64, String)>,
    key: (u64, u64),
    page: HistoryPage,
    // Where the tab really is, codes and all: two sign-ins in a row are two visits.
    address: String,
    navigation: bool,
) -> rusqlite::Result<bool> {
    let current = current_visits.get(&key).filter(|(_, url)| *url == address);
    if let Some((id, _)) = current {
        db.execute(
            "UPDATE visits SET title = CASE WHEN ?1 = '' THEN title ELSE ?1 END,
                favicon_url = COALESCE(?2, favicon_url),
                project_name = CASE WHEN ?3 = '' THEN project_name ELSE ?3 END WHERE id = ?4",
            params![page.title, page.favicon_url, page.project_name, id],
        )?;
        Ok(false)
    } else if navigation {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        insert_visit(db, &page, timestamp)?;
        if current_visits.len() >= MAX_TRACKED_TABS && !current_visits.contains_key(&key) {
            current_visits.clear();
        }
        current_visits.insert(key, (db.last_insert_rowid(), address));
        Ok(true)
    } else {
        Ok(false)
    }
}

fn prune_old_visits(db: &Connection) -> rusqlite::Result<usize> {
    db.execute(
        "DELETE FROM visits WHERE id IN (
            SELECT id FROM visits ORDER BY visited_at DESC, id DESC LIMIT -1 OFFSET ?1
        )",
        [MAX_STORED_VISITS],
    )
}

fn get_visit(db: &Connection, id: i64) -> rusqlite::Result<Option<HistoryPage>> {
    db.query_row(
        "SELECT project_id, project_name, url, title, favicon_url, remote_machine_id FROM visits WHERE id = ?1",
        [id],
        |row| Ok(HistoryPage {
            project_id: row.get(0)?, project_name: row.get(1)?, url: row.get(2)?,
            title: row.get(3)?, favicon_url: row.get(4)?, remote_machine_id: row.get(5)?,
        }),
    ).optional()
}

fn open_database() -> anyhow::Result<Connection> {
    let directory = &crate::shared_settings::ghostex_storage_paths().state_dir;
    std::fs::create_dir_all(directory)?;
    let db = Connection::open(directory.join("browser-history.sqlite3"))?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA journal_size_limit=524288;
        CREATE TABLE IF NOT EXISTS visits (
            id INTEGER PRIMARY KEY, project_id TEXT NOT NULL, project_name TEXT NOT NULL,
            url TEXT NOT NULL, title TEXT NOT NULL, favicon_url TEXT, remote_machine_id TEXT, visited_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS visits_recent ON visits(visited_at DESC, id DESC);
        CREATE INDEX IF NOT EXISTS visits_project ON visits(project_id, visited_at DESC, id DESC);
        CREATE TABLE IF NOT EXISTS migrations (name TEXT PRIMARY KEY);")?;
    Ok(db)
}

fn insert_visit(db: &Connection, page: &HistoryPage, timestamp: i64) -> rusqlite::Result<usize> {
    db.execute("INSERT INTO visits(project_id, project_name, url, title, favicon_url, remote_machine_id, visited_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![page.project_id, page.project_name, page.url, page.title, page.favicon_url, page.remote_machine_id, timestamp])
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
    let mut statement = db.prepare("SELECT id, project_name, url, title, favicon_url, visited_at FROM visits
        WHERE (?1 IS NULL OR project_id = ?1) AND (?2 = '' OR instr(lower(title || ' ' || url || ' ' || project_name), lower(?2)) > 0)
        AND (?3 IS NULL OR visited_at < ?3 OR (visited_at = ?3 AND id < ?4))
        ORDER BY visited_at DESC, id DESC LIMIT 101")?;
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
