//! Keeps the index equal to the page files: one thread that reads what changed since its last look.
//! It looks when gxserver starts and when somebody searches, and sleeps otherwise.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};

use super::store;
use crate::paths::GxserverPaths;
use crate::server::AppState;
use crate::visual_pages::{page_files, page_record, page_words, PageWords};

/// Pages written between two commits.
const BATCH: usize = 25;

#[derive(Default)]
struct Work {
    /// Looks asked for, and the newest one done.
    asked: u64,
    done: u64,
    /// Every page was read once.
    ready: bool,
    checked: usize,
    total: usize,
    /// A search found the index file broken.
    damaged: bool,
}

pub(super) type LookResult = Result<(), Box<dyn std::error::Error>>;

fn work() -> &'static (Mutex<Work>, Condvar) {
    static WORK: OnceLock<(Mutex<Work>, Condvar)> = OnceLock::new();
    WORK.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, Work> {
    work().0.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn ensure_started(state: &Arc<AppState>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    lock().asked = 1;
    let paths = state.paths.clone();
    let _ = std::thread::Builder::new()
        .name("page-search-index".to_string())
        .spawn(move || run(&paths));
}

/// Asks for a look at the page files and waits for it, at most `limit`. The first reading of every
/// page is not waited for: what it read so far is searched meanwhile.
pub(super) fn read_new_pages(limit: Duration) {
    let (_, changed) = work();
    let mut work = lock();
    work.asked += 1;
    let mine = work.asked;
    changed.notify_all();
    let until = Instant::now() + limit;
    while work.ready && work.done < mine {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        work = changed
            .wait_timeout(work, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// Has a broken index made again from the page files.
pub(super) fn make_again() {
    let (_, changed) = work();
    let mut work = lock();
    work.damaged = true;
    work.asked += 1;
    changed.notify_all();
}

pub(super) fn status() -> Value {
    let work = lock();
    // A backlog that comes later (pages of another computer copied here) is a first reading too.
    let ready = work.ready && work.total - work.checked <= BATCH;
    json!({ "ready": ready, "checked": work.checked, "total": work.total })
}

fn run(paths: &GxserverPaths) {
    crate::chat_search::lower_thread_priority();
    let (_, changed) = work();
    let mut db: Option<Connection> = None;
    loop {
        let (asked, damaged) = {
            let mut work = lock();
            while work.asked == work.done {
                work = changed.wait(work).unwrap_or_else(PoisonError::into_inner);
            }
            (work.asked, std::mem::take(&mut work.damaged))
        };
        let file = store::database_file(paths);
        if damaged {
            db = None;
            super::without_reader(|| store::delete(&file));
        }
        let looked = look(&mut db, &file, &paths.root_dir);
        if let Err(error) = &looked {
            eprintln!("[page-search] index not updated: {error}");
            db = None;
        }
        let mut work = lock();
        work.done = asked;
        work.ready |= looked.is_ok();
        changed.notify_all();
    }
}

fn is_damaged(error: &(dyn std::error::Error + 'static)) -> bool {
    (error.downcast_ref::<rusqlite::Error>()).is_some_and(store::is_damaged)
}

/// One look at the page files. A broken index is made again from them.
pub(super) fn look(db: &mut Option<Connection>, file: &Path, root: &Path) -> LookResult {
    let looked = open_and_look(db, file, root);
    if !looked.as_ref().is_err_and(|error| is_damaged(&**error)) {
        return looked;
    }
    eprintln!("[page-search] index broken, made again");
    *db = None;
    super::without_reader(|| store::delete(file));
    open_and_look(db, file, root)
}

fn open_and_look(db: &mut Option<Connection>, file: &Path, root: &Path) -> LookResult {
    let db = match db {
        Some(db) => db,
        None => db.insert(store::open(file)?),
    };
    look_at(db, root)
}

/// Reads the pages that are new or changed, and forgets the deleted ones.
fn look_at(db: &mut Connection, root: &Path) -> LookResult {
    let mut known: HashMap<String, (String, String)> = {
        let mut statement = db.prepare_cached("SELECT id, recordStamp, pageStamp FROM pages")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
        rows.collect::<Result<_, _>>()?
    };
    let files = page_files(root)?;
    let total = files.len();
    let mut changed: Vec<_> = files
        .into_iter()
        .filter_map(|file| {
            let before = known.remove(&file.id);
            let same = (before.as_ref()).is_some_and(|(record, page)| {
                *record == file.record_stamp && *page == file.page_stamp
            });
            (!same).then(|| (file, before))
        })
        .collect();
    // The newest first: the pages somebody looks for while the first reading still runs.
    changed.sort_by(|(a, _), (b, _)| b.record_stamp.cmp(&a.record_stamp));
    {
        let mut work = lock();
        work.total = total;
        work.checked = total - changed.len();
    }
    for batch in changed.chunks(BATCH) {
        let started = Instant::now();
        let transaction = db.transaction()?;
        for (file, before) in batch {
            let Some(record) = page_record(root, &file.id) else {
                continue;
            };
            // Answering a page rewrites its record, not the page.
            let kept = match before {
                Some((_, page)) if *page == file.page_stamp => {
                    store::words_of(&transaction, &file.id)?
                }
                _ => None,
            };
            let mut page_stamp = file.page_stamp.clone();
            let words = match kept {
                Some(words) => words,
                // Never found, so its page need not be read.
                None if !record.shown => PageWords::default(),
                None => match page_words(root, &file.id) {
                    Some(words) => words,
                    None => {
                        // It could not be read now: the next look tries again.
                        page_stamp.clear();
                        store::words_of(&transaction, &file.id)?.unwrap_or_default()
                    }
                },
            };
            let stamps = (file.record_stamp.clone(), page_stamp);
            store::write(&transaction, &file.id, &stamps, &record, &words)?;
        }
        transaction.commit()?;
        lock().checked += batch.len();
        if changed.len() > BATCH {
            // Half of one core at most, so nobody notices a long reading.
            std::thread::sleep(started.elapsed().min(Duration::from_secs(2)));
        }
    }
    if !known.is_empty() {
        let transaction = db.transaction()?;
        for id in known.keys() {
            store::remove(&transaction, id)?;
        }
        transaction.commit()?;
    }
    Ok(())
}
