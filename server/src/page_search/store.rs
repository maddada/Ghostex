//! The Live page index: its own SQLite file in gxserver's state folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};

use crate::chat_search::short_words;
use crate::paths::GxserverPaths;
use crate::visual_pages::{PageRecord, PageWords};
use ghostex_gx_core::text_search::Folded;

/// Bumped when what the index stores changes; a file of another version is made again.
const SCHEMA_VERSION: i64 = 1;
const FILE_NAME: &str = "page-search.sqlite3";

/// The word in the index's `marks` of every page that holds a video.
pub(super) const VIDEO_MARK: &str = "gxholdsvideo";

pub(super) fn database_file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join(FILE_NAME)
}

pub(super) fn open_reader(file: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(file)?;
    db.busy_timeout(Duration::from_secs(2))?;
    Ok(db)
}

pub(super) fn open(file: &Path) -> rusqlite::Result<Connection> {
    let db = open_reader(file)?;
    db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version != SCHEMA_VERSION {
        // Made again in place: a search may hold the file open.
        db.execute_batch(&format!(
            "BEGIN IMMEDIATE;
             DROP TABLE IF EXISTS pages;
             DROP TABLE IF EXISTS pages_words;
             DROP TABLE IF EXISTS pages_fts;
             CREATE TABLE pages (
               rowid INTEGER PRIMARY KEY,
               id TEXT NOT NULL UNIQUE,
               recordStamp TEXT NOT NULL,
               pageStamp TEXT NOT NULL,
               title TEXT NOT NULL,
               heads TEXT NOT NULL,
               answers TEXT NOT NULL,
               body TEXT NOT NULL,
               createdAt TEXT NOT NULL,
               sessionRef TEXT NOT NULL,
               shown INTEGER NOT NULL,
               asks INTEGER NOT NULL,
               answered INTEGER NOT NULL,
               video INTEGER NOT NULL
             );
             CREATE VIRTUAL TABLE pages_fts USING fts5(
               title, heads, answers, body, marks,
               content = '', contentless_delete = 1, prefix = '2 3',
               tokenize = 'unicode61 remove_diacritics 0'
             );
             CREATE VIRTUAL TABLE pages_words USING fts5vocab(pages_fts, 'row');
             PRAGMA user_version = {SCHEMA_VERSION};
             COMMIT;"
        ))?;
    }
    Ok(db)
}

pub(super) fn write(
    db: &Connection,
    id: &str,
    stamps: &(String, String),
    record: &PageRecord,
    words: &PageWords,
) -> rusqlite::Result<()> {
    remove(db, id)?;
    db.prepare_cached(
        "INSERT INTO pages (id, recordStamp, pageStamp, title, heads, answers, body, createdAt,
           sessionRef, shown, asks, answered, video)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        id,
        stamps.0,
        stamps.1,
        record.title,
        words.heads,
        record.answers,
        words.body,
        record.created_at,
        record.session_ref,
        record.shown,
        words.asks,
        record.answered,
        words.video,
    ])?;
    let rowid = db.last_insert_rowid();
    let folded = |text: &str| {
        let mut out = String::new();
        short_words(&Folded::new(text).text, &mut out);
        out
    };
    db.prepare_cached(
        "INSERT INTO pages_fts (rowid, title, heads, answers, body, marks)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        rowid,
        folded(&record.title),
        folded(&words.heads),
        folded(&record.answers),
        folded(&words.body),
        if words.video { VIDEO_MARK } else { "" },
    ])?;
    Ok(())
}

pub(super) fn remove(db: &Connection, id: &str) -> rusqlite::Result<()> {
    db.prepare_cached(
        "DELETE FROM pages_fts WHERE rowid IN (SELECT rowid FROM pages WHERE id = ?1)",
    )?
    .execute([id])?;
    db.prepare_cached("DELETE FROM pages WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}

/// The words already read from page `id`; `None` when it has none here (a page that was not shown
/// is kept without them).
pub(super) fn words_of(db: &Connection, id: &str) -> rusqlite::Result<Option<PageWords>> {
    db.prepare_cached("SELECT heads, body, asks, video FROM pages WHERE id = ?1 AND shown")?
        .query_row([id], |row| {
            Ok(PageWords {
                heads: row.get(0)?,
                body: row.get(1)?,
                asks: row.get(2)?,
                video: row.get(3)?,
            })
        })
        .optional()
}
