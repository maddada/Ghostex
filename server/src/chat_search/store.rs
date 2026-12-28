//! The chat search database: its own SQLite file in gxserver's state folder, so the index can be
//! dropped and rebuilt at any time and its writes never contend with `state.db`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};

use super::fold;
use crate::paths::GxserverPaths;

/// Bumped when what the index stores changes. A file of [`REBUILT_FROM`] is rebuilt from its own
/// words (rebuild.rs); one of any other version is deleted and read again from the transcripts.
pub(super) const SCHEMA_VERSION: i64 = 3;
/// The version before, whose `messages` table holds the same words.
pub(super) const REBUILT_FROM: i64 = 2;
const FILE_NAME: &str = "chat-search.sqlite3";

pub(super) fn database_file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join(FILE_NAME)
}

/// Opens the index at `file` for queries; the indexer creates its tables.
pub(super) fn open_reader(file: &Path) -> rusqlite::Result<Connection> {
    open_raw(file)
}

/// Opens (creating it when needed) the index at `file`, for the indexer. One that
/// [`needs_rebuild`] is opened as it is.
pub(super) fn open(file: &Path) -> rusqlite::Result<Connection> {
    let db = open_raw(file)?;
    let version = version(&db)?;
    if version == SCHEMA_VERSION || version == REBUILT_FROM {
        return Ok(db);
    }
    if version != 0 {
        drop(db);
        remove(file);
        let db = open_raw(file)?;
        create(&db)?;
        return Ok(db);
    }
    create(&db)?;
    Ok(db)
}

pub(super) fn version(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("PRAGMA user_version", [], |row| row.get(0))
}

/// Deletes an index file with its write-ahead log.
pub(super) fn remove(file: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
}

pub(super) fn open_raw(file: &Path) -> rusqlite::Result<Connection> {
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let db = Connection::open(file)?;
    db.busy_timeout(Duration::from_secs(5))?;
    // `PRAGMA auto_vacuum = INCREMENTAL` only takes effect before page 1 is written (which
    // switching `journal_mode = WAL` does), so set it first on a brand-new database.
    let ver: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if ver == 0 {
        let _ = db.pragma_update(None, "auto_vacuum", "INCREMENTAL");
    }
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA journal_size_limit = 524288;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(db)
}

/// CDXC:Sessions 2026-11-27 WHY:
/// A trigram FTS5 index matches any 3+ character piece of a word (`sear` finds "research")
/// without scanning messages, which is what makes search as you type fast on every chat. It keeps
/// no positions (`detail = none`): with them it was about 4.7 times the indexed words, about a
/// gigabyte for a heavy user. Without them it cannot match a phrase, so a query asks for a word's
/// trigrams and checks the candidates' words itself (query.rs). It is contentless
/// (`content = ''`): the words live once, in `messages`, which builds the snippet;
/// `contentless_delete` lets a rewritten transcript drop its rows. Keyed by transcript file, not
/// session, because a restored or reopened session reads the same file as the one it came from,
/// and each file is indexed once.
///
/// CDXC:Sessions 2026-12-25 WHY:
/// Rows are numbered by the time of their message, so the newest matches are read first and a
/// search can stop early however long the history is. The numbers are ranks (1, 2, 3...), not the
/// times themselves: FTS5 stores the gaps between them, and times made both indexes twice as
/// large. New messages come last by nature; when many old ones were added after newer ones (a
/// first read of every chat, an import), `lateMessages` counts them and the rows are numbered
/// again (rebuild.rs). `short_fts` finds one and two letter words, which trigrams cannot.
pub(super) fn create(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(&format!("BEGIN IMMEDIATE; {TABLES} {INDEXES} COMMIT;"))?;
    set_ready(db)
}

/// Marks the file as a finished index of this version.
pub(super) fn set_ready(db: &Connection) -> rusqlite::Result<()> {
    db.pragma_update(None, "user_version", SCHEMA_VERSION)
}

pub(super) const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS transcripts (
      id INTEGER PRIMARY KEY,
      path TEXT NOT NULL UNIQUE,
      agent TEXT NOT NULL,
      identity TEXT NOT NULL DEFAULT '',
      readTo INTEGER NOT NULL DEFAULT 0,
      boundary TEXT NOT NULL DEFAULT '',
      size INTEGER NOT NULL DEFAULT 0,
      mtimeMs INTEGER NOT NULL DEFAULT 0,
      lastMessageAtMs INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS sessions (
      projectId TEXT NOT NULL,
      sessionId TEXT NOT NULL,
      updatedAt TEXT NOT NULL,
      transcriptId INTEGER,
      PRIMARY KEY (projectId, sessionId)
    );
    CREATE TABLE IF NOT EXISTS messages (
      rowid INTEGER PRIMARY KEY,
      transcriptId INTEGER NOT NULL,
      messageId TEXT NOT NULL,
      role INTEGER NOT NULL,
      atMs INTEGER NOT NULL DEFAULT 0,
      text TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS ordering (lateMessages INTEGER NOT NULL);
    INSERT INTO ordering SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM ordering);
    CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
      text,
      content = '',
      contentless_delete = 1,
      detail = none,
      tokenize = 'trigram case_sensitive 1'
    );
    CREATE VIRTUAL TABLE IF NOT EXISTS short_fts USING fts5(
      text,
      content = '',
      contentless_delete = 1,
      detail = none,
      prefix = '1 2',
      tokenize = 'unicode61 remove_diacritics 0'
    );";

pub(super) const INDEXES: &str = "
    CREATE INDEX IF NOT EXISTS sessions_transcript ON sessions(transcriptId);
    CREATE INDEX IF NOT EXISTS messages_transcript ON messages(transcriptId, messageId);";

/// Free-page floor for triggering an atomic compaction rebuild of legacy `auto_vacuum = NONE`
/// files (2,048 × 4 KiB = 8 MiB and at least 20% of total pages). Files already using
/// `auto_vacuum = INCREMENTAL` reclaim freed pages in place via [`reclaim_and_optimize`].
const REBUILD_MIN_FREE_PAGES: i64 = 2_048;
const INCREMENTAL_VACUUM_MIN_FREE_PAGES: i64 = 128;
const INCREMENTAL_VACUUM_PAGES: i64 = 1_024;

/// Whether the index holds the rows of an older version, too many out of the order of their
/// time, or substantial unreclaimed freelist space on a legacy non-incremental-vacuum file.
pub(super) fn needs_rebuild(db: &Connection) -> bool {
    let of_older_version = version(db).is_ok_and(|version| version == REBUILT_FROM);
    let too_late = db
        .query_row(
            "SELECT lateMessages > ?1 AND lateMessages > (SELECT max(rowid) FROM messages) / ?2
             FROM ordering",
            [LATE_MESSAGES_KEPT, LATE_SHARE_KEPT],
            |row| row.get::<_, Option<bool>>(0),
        )
        .is_ok_and(|late| late == Some(true));
    let fragmented = (|| -> rusqlite::Result<bool> {
        let auto_vacuum: i64 = db.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
        if auto_vacuum == 2 {
            return Ok(false);
        }
        let free_pages: i64 = db.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
        let total_pages: i64 = db.query_row("PRAGMA page_count", [], |row| row.get(0))?;
        Ok(free_pages >= REBUILD_MIN_FREE_PAGES && free_pages * 5 >= total_pages)
    })()
    .unwrap_or(false);
    of_older_version || too_late || fragmented
}

/// Incrementally reclaims freed pages (when `auto_vacuum = INCREMENTAL` is active) and refreshes
/// SQLite planner statistics.
pub(super) fn reclaim_and_optimize(db: &Connection) {
    let auto_vacuum: i64 = db
        .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
        .unwrap_or(0);
    if auto_vacuum == 2 {
        let free_pages: i64 = db
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))
            .unwrap_or(0);
        if free_pages >= INCREMENTAL_VACUUM_MIN_FREE_PAGES {
            if let Ok(mut stmt) = db.prepare(&format!(
                "PRAGMA incremental_vacuum({INCREMENTAL_VACUUM_PAGES})"
            )) {
                if let Ok(mut rows) = stmt.query([]) {
                    while let Ok(Some(_)) = rows.next() {}
                }
            }
        }
    }
    let _ = db.execute_batch("PRAGMA optimize;");
}

/// Up to this many late messages, or up to one in [`LATE_SHARE_KEPT`], stay where they are: a
/// search still reads thousands of matches, so a few out of place change nothing.
const LATE_MESSAGES_KEPT: i64 = 5_000;
const LATE_SHARE_KEPT: i64 = 10;

/// Counts messages that were added after ones more than a day newer.
pub(super) fn add_late_messages(db: &Connection, count: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE ordering SET lateMessages = lateMessages + ?1",
        [count],
    )?;
    Ok(())
}

/// The time of the newest message in the index.
pub(super) fn newest_message_at(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT coalesce(max(lastMessageAtMs), 0) FROM transcripts",
        [],
        |row| row.get(0),
    )
}

/// One transcript file and how far the index has read it.
#[derive(Clone, Debug, Default)]
pub(super) struct TranscriptRow {
    pub identity: String,
    pub read_to: u64,
    pub boundary: String,
    pub size: u64,
    pub mtime_ms: i64,
}

/// Preloads every transcript's stored progress once at indexer startup so idle sweeps check file
/// metadata in memory without querying SQLite per transcript.
pub(super) fn load_all_transcripts(
    db: &Connection,
) -> rusqlite::Result<HashMap<i64, TranscriptRow>> {
    let mut statement =
        db.prepare("SELECT id, identity, readTo, boundary, size, mtimeMs FROM transcripts")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            TranscriptRow {
                identity: row.get(1)?,
                read_to: row.get::<_, i64>(2)?.max(0) as u64,
                boundary: row.get(3)?,
                size: row.get::<_, i64>(4)?.max(0) as u64,
                mtime_ms: row.get(5)?,
            },
        ))
    })?;
    let mut transcripts = HashMap::new();
    for row in rows.flatten() {
        transcripts.insert(row.0, row.1);
    }
    Ok(transcripts)
}

pub(super) fn transcript_by_id(
    db: &Connection,
    transcript_id: i64,
) -> rusqlite::Result<Option<TranscriptRow>> {
    db.prepare_cached(
        "SELECT identity, readTo, boundary, size, mtimeMs FROM transcripts WHERE id = ?1",
    )?
    .query_row([transcript_id], |row| {
        Ok(TranscriptRow {
            identity: row.get(0)?,
            read_to: row.get::<_, i64>(1)?.max(0) as u64,
            boundary: row.get(2)?,
            size: row.get::<_, i64>(3)?.max(0) as u64,
            mtime_ms: row.get(4)?,
        })
    })
    .optional()
}

pub(super) fn insert_transcript(db: &Connection, path: &str, agent: &str) -> rusqlite::Result<i64> {
    db.prepare_cached(
        "INSERT INTO transcripts (path, agent) VALUES (?1, ?2)
         ON CONFLICT(path) DO UPDATE SET agent = excluded.agent",
    )?
    .execute(params![path, agent])?;
    db.prepare_cached("SELECT id FROM transcripts WHERE path = ?1")?
        .query_row([path], |row| row.get(0))
}

/// Drops every message of a transcript (it was rewritten, or no session reads it any more).
pub(super) fn clear_messages(db: &Connection, transcript_id: i64) -> rusqlite::Result<()> {
    for table in ["messages_fts", "short_fts"] {
        db.execute(
            &format!(
                "DELETE FROM {table} WHERE rowid IN (SELECT rowid FROM messages WHERE transcriptId = ?1)"
            ),
            [transcript_id],
        )?;
    }
    db.execute(
        "DELETE FROM messages WHERE transcriptId = ?1",
        [transcript_id],
    )?;
    Ok(())
}

/// Buffers the writer reuses for every message.
#[derive(Default)]
pub(super) struct IndexedWords {
    folded: String,
    short: String,
}

impl IndexedWords {
    /// Adds the words of `text` to both indexes under `rowid`.
    pub(super) fn insert(
        &mut self,
        db: &Connection,
        rowid: i64,
        text: &str,
    ) -> rusqlite::Result<()> {
        ghostex_gx_core::text_search::fold_into(text, &mut self.folded);
        fold::short_words(&self.folded, &mut self.short);
        db.prepare_cached("INSERT INTO messages_fts (rowid, text) VALUES (?1, ?2)")?
            .execute(params![rowid, self.folded])?;
        db.prepare_cached("INSERT INTO short_fts (rowid, text) VALUES (?1, ?2)")?
            .execute(params![rowid, self.short])?;
        Ok(())
    }
}

pub(super) struct NewMessage<'a> {
    pub transcript_id: i64,
    pub message_id: &'a str,
    pub role: i64,
    pub at_ms: i64,
    pub text: &'a str,
}

/// Returns whether the message is new (not one rewritten under its id).
pub(super) fn insert_message(
    db: &Connection,
    words: &mut IndexedWords,
    message: &NewMessage<'_>,
) -> rusqlite::Result<bool> {
    // A row the agent rewrote under its id (Codex's growing thoughts) keeps only its last words,
    // in the place it had.
    let earlier: Option<i64> = db
        .prepare_cached("SELECT rowid FROM messages WHERE transcriptId = ?1 AND messageId = ?2")?
        .query_row(params![message.transcript_id, message.message_id], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(rowid) = earlier {
        db.prepare_cached("DELETE FROM messages_fts WHERE rowid = ?1")?
            .execute([rowid])?;
        db.prepare_cached("DELETE FROM short_fts WHERE rowid = ?1")?
            .execute([rowid])?;
        db.prepare_cached("DELETE FROM messages WHERE rowid = ?1")?
            .execute([rowid])?;
    }
    db.prepare_cached(
        "INSERT INTO messages (rowid, transcriptId, messageId, role, atMs, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        earlier,
        message.transcript_id,
        message.message_id,
        message.role,
        message.at_ms,
        message.text
    ])?;
    words.insert(db, db.last_insert_rowid(), message.text)?;
    Ok(earlier.is_none())
}

pub(super) fn save_progress(
    db: &Connection,
    transcript_id: i64,
    row: &TranscriptRow,
    last_message_at_ms: i64,
) -> rusqlite::Result<()> {
    db.prepare_cached(
        "UPDATE transcripts SET identity = ?2, readTo = ?3, boundary = ?4, size = ?5, mtimeMs = ?6,
           lastMessageAtMs = max(lastMessageAtMs, ?7)
         WHERE id = ?1",
    )?
    .execute(params![
        transcript_id,
        row.identity,
        row.read_to as i64,
        row.boundary,
        row.size as i64,
        row.mtime_ms,
        last_message_at_ms,
    ])?;
    Ok(())
}

/// Transcripts no session reads any more (the sessions were deleted), with their messages.
pub(super) fn drop_orphans(db: &Connection) -> rusqlite::Result<usize> {
    let orphans: Vec<i64> = db
        .prepare(
            "SELECT id FROM transcripts
             WHERE id NOT IN (SELECT transcriptId FROM sessions WHERE transcriptId IS NOT NULL)",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &orphans {
        clear_messages(db, *id)?;
        db.execute("DELETE FROM transcripts WHERE id = ?1", [id])?;
    }
    Ok(orphans.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_search::rebuild;

    #[test]
    fn fresh_chat_search_db_uses_incremental_auto_vacuum_and_reclaims_orphan_pages() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE_NAME);
        let db = open(&file).unwrap();

        let av: i64 = db
            .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            av, 2,
            "fresh chat-search DB must use INCREMENTAL auto_vacuum"
        );

        let keep_id = insert_transcript(&db, "/tmp/keep.jsonl", "claude").unwrap();
        let drop_id = insert_transcript(&db, "/tmp/drop.jsonl", "claude").unwrap();
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, updatedAt, transcriptId) VALUES ('P1', 'S1', '2026-12-27T00:00:00Z', ?1)",
            [keep_id],
        )
        .unwrap();

        let mut words = IndexedWords::default();
        let big = "alpha beta gamma delta epsilon ".repeat(400);
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        for i in 0..80 {
            let msg_id = format!("m-{i}");
            let text = format!("{big} token{i}");
            insert_message(
                &db,
                &mut words,
                &NewMessage {
                    transcript_id: drop_id,
                    message_id: &msg_id,
                    role: 1,
                    at_ms: 1_700_000_000_000 + i,
                    text: &text,
                },
            )
            .unwrap();
        }
        insert_message(
            &db,
            &mut words,
            &NewMessage {
                transcript_id: keep_id,
                message_id: "m-keep",
                role: 0,
                at_ms: 1_700_000_001_000,
                text: "kept message stays searchable",
            },
        )
        .unwrap();
        db.execute_batch("COMMIT").unwrap();

        let pages_before: i64 = db
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap();
        assert_eq!(drop_orphans(&db).unwrap(), 1);
        let free_before: i64 = db
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))
            .unwrap();
        assert!(
            free_before >= INCREMENTAL_VACUUM_MIN_FREE_PAGES,
            "expected >= {INCREMENTAL_VACUUM_MIN_FREE_PAGES} free pages, got {free_before}"
        );

        reclaim_and_optimize(&db);
        let pages_after: i64 = db
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap();
        let free_after: i64 = db
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))
            .unwrap();
        assert!(
            pages_after * 2 < pages_before && free_after == 0,
            "incremental_vacuum should reclaim all freed pages: before={pages_before}, after={pages_after}, free_after={free_after}"
        );
        assert!(
            !needs_rebuild(&db),
            "incremental-vacuum DB should not trigger full fragmentation rebuild"
        );
    }

    #[test]
    fn fragmented_legacy_none_auto_vacuum_db_triggers_atomic_rebuild_to_incremental() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE_NAME);
        {
            // Simulate a legacy DB created before auto_vacuum=INCREMENTAL (WAL first -> auto_vacuum=0).
            let db = Connection::open(&file).unwrap();
            db.execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;",
            )
            .unwrap();
            create(&db).unwrap();
            let av: i64 = db
                .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
                .unwrap();
            assert_eq!(av, 0);

            let keep_id = insert_transcript(&db, "/tmp/keep.jsonl", "claude").unwrap();
            let drop_id = insert_transcript(&db, "/tmp/drop.jsonl", "claude").unwrap();
            db.execute(
                "INSERT INTO sessions (projectId, sessionId, updatedAt, transcriptId) VALUES ('P1', 'S1', '2026-12-27T00:00:00Z', ?1)",
                [keep_id],
            )
            .unwrap();

            // Write > 8 MiB into drop_id so deleting it yields >= 2,048 free pages (>= 20% of DB).
            let mut words = IndexedWords::default();
            let chunk = "legacy fragmentation payload text ".repeat(300);
            db.execute_batch("BEGIN IMMEDIATE").unwrap();
            for i in 0..950 {
                let msg_id = format!("d-{i}");
                let text = format!("{chunk} item{i}");
                insert_message(
                    &db,
                    &mut words,
                    &NewMessage {
                        transcript_id: drop_id,
                        message_id: &msg_id,
                        role: 1,
                        at_ms: 1_700_000_000_000 + i,
                        text: &text,
                    },
                )
                .unwrap();
            }
            insert_message(
                &db,
                &mut words,
                &NewMessage {
                    transcript_id: keep_id,
                    message_id: "k-1",
                    role: 0,
                    at_ms: 1_700_000_010_000,
                    text: "surviving user prompt after compaction",
                },
            )
            .unwrap();
            db.execute_batch("COMMIT").unwrap();

            assert_eq!(drop_orphans(&db).unwrap(), 1);
            assert!(
                needs_rebuild(&db),
                "legacy auto_vacuum=0 DB with >=8 MiB and >=20% free pages must request rebuild"
            );

            assert!(rebuild::build(&file, &db, &mut || false).unwrap());
        }

        rebuild::swap(&file).unwrap();
        let rebuilt = open(&file).unwrap();
        let av: i64 = rebuilt
            .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
            .unwrap();
        let ver: i64 = rebuilt
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        let free: i64 = rebuilt
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))
            .unwrap();
        let kept: String = rebuilt
            .query_row("SELECT text FROM messages LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(av, 2, "rebuilt DB must switch to INCREMENTAL auto_vacuum");
        assert_eq!(ver, SCHEMA_VERSION);
        assert_eq!(free, 0);
        assert_eq!(kept, "surviving user prompt after compaction");
        assert!(!needs_rebuild(&rebuilt));
    }
}
