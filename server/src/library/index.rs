//! What the Library knows about each file, in a small database of its own beside Media Gen's.
//! Losing it loses no file: the folder is read in again, without the chats the files came from.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension as _, Row, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use crate::paths::GxserverPaths;

/// Raised with every new table or column. It has nothing to do with Ghostex's version: an update
/// reads no chat again.
const FORMAT: i64 = 2;

/// How far a chat's file was looked through for messages of someone else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Looked {
    pub(super) found: bool,
    pub(super) to: u64,
    /// A number for the text before `to`.
    pub(super) seam: Option<i64>,
}

/// Where a file of the list lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// In the agents' folder: may be renamed and deleted.
    Folder,
    /// In its project, where it stays.
    Project,
    /// Where it was made, until the disk has room for a copy, or because it is too large for one.
    Elsewhere,
}

impl Place {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Project => "project",
            Self::Elsewhere => "elsewhere",
        }
    }

    fn from_id(id: &str) -> Self {
        match id {
            "project" => Self::Project,
            "elsewhere" => Self::Elsewhere,
            _ => Self::Folder,
        }
    }
}

/// One file of the list.
#[derive(Clone, Debug)]
pub(super) struct Item {
    pub(super) id: i64,
    pub(super) path: PathBuf,
    pub(super) place: Place,
    /// `AgentsFolderKind::id`.
    pub(super) kind: String,
    pub(super) name: String,
    pub(super) project: String,
    pub(super) project_id: Option<String>,
    pub(super) bytes: u64,
    pub(super) created_ms: i64,
    pub(super) modified_ms: i64,
    /// `chat`, `attached`, `lookedAt`, `page`, `media`, `capture` or `found`.
    pub(super) source: String,
    /// The file it is a copy of.
    pub(super) origin: Option<String>,
    pub(super) session_id: Option<String>,
    pub(super) message_id: Option<String>,
    pub(super) chat_title: Option<String>,
    pub(super) page_id: Option<String>,
    pub(super) media_id: Option<String>,
    /// What Media Gen was asked for.
    pub(super) prompt: Option<String>,
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    /// Its file isn't there any more. Only set by the list (`listing.rs`).
    pub(super) gone: bool,
    /// The user took it out of the list. The file stays, and the row, for putting it back.
    pub(super) removed: bool,
}

impl Item {
    pub(super) fn json(&self) -> Value {
        let mut item = json!({
            "id": self.id,
            "path": self.path.to_string_lossy(),
            "place": self.place.id(),
            "kind": self.kind,
            "name": self.name,
            "project": self.project,
            "bytes": self.bytes,
            "createdMs": self.created_ms,
            "modifiedMs": self.modified_ms,
            "source": self.source,
        });
        for (key, value) in [
            ("projectId", &self.project_id),
            ("origin", &self.origin),
            ("sessionId", &self.session_id),
            ("messageId", &self.message_id),
            ("chatTitle", &self.chat_title),
            ("pageId", &self.page_id),
            ("mediaId", &self.media_id),
            ("prompt", &self.prompt),
        ] {
            if let Some(value) = value {
                item[key] = json!(value);
            }
        }
        if let (Some(width), Some(height)) = (self.width, self.height) {
            item["width"] = json!(width);
            item["height"] = json!(height);
        }
        if self.gone {
            item["gone"] = json!(true);
        }
        if self.removed {
            item["removed"] = json!(true);
        }
        item
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            path: PathBuf::from(row.get::<_, String>("path")?),
            place: Place::from_id(&row.get::<_, String>("place")?),
            kind: row.get("kind")?,
            name: row.get("name")?,
            project: row.get("project")?,
            project_id: row.get("projectId")?,
            bytes: row.get::<_, i64>("bytes")?.max(0) as u64,
            created_ms: row.get("createdMs")?,
            modified_ms: row.get("modifiedMs")?,
            source: row.get("source")?,
            origin: row.get("origin")?,
            session_id: row.get("sessionId")?,
            message_id: row.get("messageId")?,
            chat_title: row.get("chatTitle")?,
            page_id: row.get("pageId")?,
            media_id: row.get("mediaId")?,
            prompt: row.get("prompt")?,
            width: row.get("width")?,
            height: row.get("height")?,
            gone: false,
            removed: row.get("removed")?,
        })
    }
}

/// Counts every change, so a reader knows whether what it has is still so.
static CHANGES: AtomicU64 = AtomicU64::new(0);

pub(super) fn changes() -> u64 {
    CHANGES.load(Ordering::Acquire)
}

pub(super) struct Index {
    pub(super) db: Connection,
}

pub(super) type Answer<T> = rusqlite::Result<T>;

pub(super) fn index_folder(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("library")
}

impl Index {
    /// Opens the index. `None` when nothing was kept yet and `make` is false.
    pub(super) fn open(paths: &GxserverPaths, make: bool) -> Option<Self> {
        let folder = index_folder(paths);
        let file = folder.join("index.sqlite3");
        if !make && !file.exists() {
            return None;
        }
        super::place::make_folder(&folder).ok()?;
        let db = Connection::open(&file).ok()?;
        let index = Self { db };
        index.prepare().ok()?;
        Some(index)
    }

    #[cfg(test)]
    pub(super) fn in_memory() -> Self {
        let index = Self {
            db: Connection::open_in_memory().unwrap(),
        };
        index.prepare().unwrap();
        index
    }

    pub(super) fn prepare(&self) -> Answer<()> {
        self.db.busy_timeout(Duration::from_secs(5))?;
        self.db.pragma_update(None, "synchronous", "NORMAL")?;
        let format = || {
            self.db
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
        };
        if format()? >= FORMAT {
            return Ok(());
        }
        self.db.execute_batch("PRAGMA journal_mode = WAL;")?;
        let change = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        // Another call was quicker.
        if format()? >= FORMAT {
            return Ok(());
        }
        change.execute_batch(
            "CREATE TABLE IF NOT EXISTS items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                place TEXT NOT NULL,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                project TEXT NOT NULL,
                projectId TEXT,
                bytes INTEGER NOT NULL,
                createdMs INTEGER NOT NULL,
                modifiedMs INTEGER NOT NULL,
                source TEXT NOT NULL,
                origin TEXT,
                sessionId TEXT,
                messageId TEXT,
                chatTitle TEXT,
                pageId TEXT,
                mediaId TEXT,
                prompt TEXT,
                width INTEGER,
                height INTEGER,
                removed INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS items_created ON items(createdMs DESC);
             CREATE INDEX IF NOT EXISTS items_project ON items(projectId);
             CREATE INDEX IF NOT EXISTS items_media ON items(mediaId) WHERE mediaId IS NOT NULL;
             -- What came in once never comes in again, also after the user deleted it.
             CREATE TABLE IF NOT EXISTS taken (key TEXT PRIMARY KEY, itemId INTEGER) WITHOUT ROWID;
             -- What still wants a copy of its own: the disk had no room.
             CREATE TABLE IF NOT EXISTS waiting (itemId INTEGER PRIMARY KEY, bytes INTEGER NOT NULL);
             -- Whose folder it is, and when it was last read.
             CREATE TABLE IF NOT EXISTS folders (
                path TEXT PRIMARY KEY, project TEXT, projectId TEXT, modifiedNs INTEGER NOT NULL DEFAULT 0
             ) WITHOUT ROWID;
             -- How far each chat's file was read.
             CREATE TABLE IF NOT EXISTS chats (path TEXT PRIMARY KEY, readTo INTEGER NOT NULL) WITHOUT ROWID;
             -- The chats someone else wrote in, a guest or an app, also long after a share ended.
             -- Of a chat's file also how far it was looked through, and a number for the text before that.
             CREATE TABLE IF NOT EXISTS outsiders (
                chat TEXT PRIMARY KEY, found INTEGER NOT NULL, lookedTo INTEGER NOT NULL DEFAULT 0, seam INTEGER
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
        )?;
        for (table, column, is) in [
            ("items", "removed", "INTEGER NOT NULL DEFAULT 0"),
            ("outsiders", "lookedTo", "INTEGER NOT NULL DEFAULT 0"),
            ("outsiders", "seam", "INTEGER"),
        ] {
            let is_there: bool = change.query_row(
                "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
                [table, column],
                |row| row.get(0),
            )?;
            if !is_there {
                change.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {is}"))?;
            }
        }
        change.pragma_update(None, "user_version", FORMAT)?;
        change.commit()
    }

    fn changed(&self) {
        CHANGES.fetch_add(1, Ordering::Release);
    }

    /// Adds `item` (its `id` is not read) and answers its number. A file listed already keeps its
    /// row.
    pub(super) fn add(&self, item: &Item) -> Answer<i64> {
        self.changed();
        self.db.execute(
            "INSERT INTO items (path, place, kind, name, project, projectId, bytes, createdMs, modifiedMs,
                source, origin, sessionId, messageId, chatTitle, pageId, mediaId, prompt, width, height)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)
             ON CONFLICT(path) DO UPDATE SET
                bytes = excluded.bytes, modifiedMs = excluded.modifiedMs,
                projectId = COALESCE(projectId, excluded.projectId),
                source = CASE WHEN source = 'found' THEN excluded.source ELSE source END,
                origin = COALESCE(origin, excluded.origin),
                sessionId = COALESCE(sessionId, excluded.sessionId),
                messageId = COALESCE(messageId, excluded.messageId),
                chatTitle = COALESCE(chatTitle, excluded.chatTitle),
                pageId = COALESCE(pageId, excluded.pageId),
                mediaId = COALESCE(mediaId, excluded.mediaId),
                prompt = COALESCE(prompt, excluded.prompt)",
            params![
                item.path.to_string_lossy(),
                item.place.id(),
                item.kind,
                item.name,
                item.project,
                item.project_id,
                item.bytes as i64,
                item.created_ms,
                item.modified_ms,
                item.source,
                item.origin,
                item.session_id,
                item.message_id,
                item.chat_title,
                item.page_id,
                item.media_id,
                item.prompt,
                item.width,
                item.height,
            ],
        )?;
        self.db.query_row(
            "SELECT id FROM items WHERE path = ?1",
            [item.path.to_string_lossy()],
            |row| row.get(0),
        )
    }

    pub(super) fn item(&self, id: i64) -> Option<Item> {
        self.one("id = ?1", id)
    }

    pub(super) fn item_at(&self, path: &Path) -> Option<Item> {
        self.one("path = ?1", path.to_string_lossy())
    }

    pub(super) fn item_of_media(&self, media_id: &str) -> Option<Item> {
        self.one("mediaId = ?1", media_id)
    }

    fn one(&self, condition: &str, value: impl rusqlite::ToSql) -> Option<Item> {
        self.db
            .prepare_cached(&format!("SELECT * FROM items WHERE {condition}"))
            .ok()?
            .query_row([value], Item::from_row)
            .optional()
            .ok()
            .flatten()
    }

    /// The rows of a whole `SELECT * FROM items …`.
    pub(super) fn rows(&self, select: &str, values: &[&dyn rusqlite::ToSql]) -> Answer<Vec<Item>> {
        self.db
            .prepare_cached(select)?
            .query_map(values, Item::from_row)?
            .collect()
    }

    /// The file of row `id` is at `path` now.
    pub(super) fn moved(&self, id: i64, path: &Path, place: Place, kind: &str) -> Answer<()> {
        self.changed();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // The folder was read in between and found the same file.
        self.db.execute(
            "DELETE FROM items WHERE path = ?1 AND id <> ?2",
            params![path.to_string_lossy(), id],
        )?;
        self.db.execute(
            "UPDATE items SET path = ?1, place = ?2, kind = ?3, name = ?4,
                removed = CASE WHEN ?2 = 'folder' THEN 0 ELSE removed END
             WHERE id = ?5",
            params![path.to_string_lossy(), place.id(), kind, name, id],
        )?;
        self.db
            .execute("DELETE FROM waiting WHERE itemId = ?1", [id])?;
        Ok(())
    }

    /// Takes the row out of the list. The file is somebody else's business.
    pub(super) fn forget(&self, id: i64) -> Answer<()> {
        self.changed();
        self.db
            .execute("DELETE FROM waiting WHERE itemId = ?1", [id])?;
        self.db.execute("DELETE FROM items WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Takes the row out of the list, or puts it back as it was.
    pub(super) fn set_removed(&self, id: i64, removed: bool) -> Answer<()> {
        self.changed();
        self.db.execute(
            "UPDATE items SET removed = ?2 WHERE id = ?1",
            params![id, removed],
        )?;
        Ok(())
    }

    /// The files listed in `project`, a folder inside the agents' folder, are the project's: only
    /// listed from now on. Its folders are read again when it is no project any more.
    pub(super) fn is_a_projects(&self, project: &Path) -> Answer<()> {
        let folder = project.to_string_lossy();
        let (from, to) = super::folders::inside(&folder);
        let changed = self.db.execute(
            "UPDATE items SET place = 'project' WHERE place = 'folder' AND path > ?1 AND path < ?2",
            [&from, &to],
        )?;
        self.db.execute(
            "UPDATE folders SET modifiedNs = 0
             WHERE modifiedNs <> 0 AND (path = ?3 OR (path > ?1 AND path < ?2))",
            [from.as_str(), to.as_str(), &folder],
        )?;
        if changed > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Whether someone else than the user is known to have written in the chat `chat`.
    pub(super) fn had_outsiders(&self, chat: &str) -> bool {
        self.looked_through(chat).found
    }

    /// Remembers it for good.
    pub(super) fn note_outsiders(&self, chat: &str) -> Answer<()> {
        self.db
            .prepare_cached(
                "INSERT INTO outsiders (chat, found) VALUES (?1, 1)
                 ON CONFLICT(chat) DO UPDATE SET found = 1",
            )?
            .execute([chat])?;
        Ok(())
    }

    pub(super) fn looked_through(&self, file: &str) -> Looked {
        self.db
            .prepare_cached("SELECT found, lookedTo, seam FROM outsiders WHERE chat = ?1")
            .and_then(|mut select| {
                select.query_row([file], |row| {
                    Ok(Looked {
                        found: row.get(0)?,
                        to: row.get::<_, i64>(1)?.max(0) as u64,
                        seam: row.get(2)?,
                    })
                })
            })
            .unwrap_or_default()
    }

    pub(super) fn note_looked_through(&self, file: &str, looked: Looked) -> Answer<()> {
        self.db
            .prepare_cached(
                "INSERT INTO outsiders (chat, found, lookedTo, seam) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(chat) DO UPDATE SET found = MAX(found, excluded.found),
                    lookedTo = excluded.lookedTo, seam = excluded.seam",
            )?
            .execute(params![file, looked.found, looked.to as i64, looked.seam])?;
        Ok(())
    }

    /// `Some(row)` when `key` came in before; the row is `None` or gone when it left again.
    pub(super) fn taken(&self, key: &str) -> Option<Option<i64>> {
        self.db
            .prepare_cached("SELECT itemId FROM taken WHERE key = ?1")
            .ok()?
            .query_row([key], |row| row.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub(super) fn take(&self, key: &str, item: Option<i64>) -> Answer<()> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO taken (key, itemId) VALUES (?1, ?2)")?
            .execute(params![key, item])?;
        Ok(())
    }

    pub(super) fn wait_for_room(&self, id: i64, bytes: u64) -> Answer<()> {
        self.changed();
        self.db.execute(
            "INSERT OR REPLACE INTO waiting (itemId, bytes) VALUES (?1, ?2)",
            params![id, bytes as i64],
        )?;
        Ok(())
    }

    /// The newest files waiting for room. One the user took out of the list gets no copy.
    pub(super) fn waiting(&self, most: usize) -> Answer<Vec<Item>> {
        self.rows(
            "SELECT items.* FROM items JOIN waiting ON waiting.itemId = items.id
             WHERE items.removed = 0 ORDER BY items.createdMs DESC LIMIT ?1",
            &[&(most as i64)],
        )
    }

    /// How many files wait for room, and how much they need.
    pub(super) fn waiting_size(&self) -> (u64, u64) {
        self.db
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(waiting.bytes), 0) FROM waiting
                 JOIN items ON items.id = waiting.itemId WHERE items.removed = 0",
                [],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
            )
            .unwrap_or_default()
    }

    pub(super) fn read_to(&self, transcript: &Path) -> Option<u64> {
        self.db
            .prepare_cached("SELECT readTo FROM chats WHERE path = ?1")
            .ok()?
            .query_row([transcript.to_string_lossy()], |row| row.get::<_, i64>(0))
            .optional()
            .ok()
            .flatten()
            .map(|read_to| read_to.max(0) as u64)
    }

    pub(super) fn set_read_to(&self, transcript: &Path, read_to: u64) -> Answer<()> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO chats (path, readTo) VALUES (?1, ?2)")?
            .execute(params![transcript.to_string_lossy(), read_to as i64])?;
        Ok(())
    }

    pub(super) fn state(&self, key: &str) -> Option<String> {
        self.db
            .prepare_cached("SELECT value FROM state WHERE key = ?1")
            .ok()?
            .query_row([key], |row| row.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub(super) fn set_state(&self, key: &str, value: &str) -> Answer<()> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO state (key, value) VALUES (?1, ?2)")?
            .execute([key, value])?;
        Ok(())
    }

    /// Remembers whose folder `path` is, for the files somebody else puts there.
    pub(super) fn note_folder(
        &self,
        path: &Path,
        project: &str,
        project_id: Option<&str>,
    ) -> Answer<()> {
        self.db
            .prepare_cached(
                "INSERT INTO folders (path, project, projectId) VALUES (?1, ?2, ?3)
                 ON CONFLICT(path) DO UPDATE SET project = excluded.project,
                    projectId = COALESCE(excluded.projectId, projectId)",
            )?
            .execute(params![path.to_string_lossy(), project, project_id])?;
        Ok(())
    }

    /// A project was renamed: its files carry the new name in the list. Their folder keeps its own.
    pub(super) fn name_project(&self, project_id: &str, project: &str) -> Answer<()> {
        let renamed = self
            .db
            .prepare_cached("UPDATE items SET project = ?2 WHERE projectId = ?1 AND project <> ?2")?
            .execute([project_id, project])?;
        if renamed > 0 {
            self.changed();
        }
        Ok(())
    }

    pub(super) fn set_size(&self, id: i64, width: u32, height: u32) -> Answer<()> {
        self.db
            .prepare_cached("UPDATE items SET width = ?2, height = ?3 WHERE id = ?1")?
            .execute(params![id, width, height])?;
        Ok(())
    }
}
