//! Which files come into the agents' folder, and how one gets there.
//!
//! CDXC:Library 2026-12-30 WHY:
//! A chat's words name the file, and a chat can be written by someone else (a page it read, a guest, an app behind the GBot API), so a name alone never brings a file in. Left out are the places no link reads (`file_links/protected.rs`), hidden folders, `~/Library` and `~/AppData`, names and texts that look like keys, code and settings (`worth_of`), and files that lay there before the chat began (the user's own). A chat a guest or an app writes in brings in only what lies in its own project, and the owner's pasted pictures. The checks are made on the opened file, and that handle is what gets copied, so nothing can be swapped in between.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghostex_paths::agents_folder::{
    numbered_name, safe_name, worth_of, AgentsFolderKind, AgentsFolderWorth,
};

use super::copying::{self, Opened, Trouble};
use super::index::{Index, Item, Place};
use super::place;
use crate::paths::GxserverPaths;

/// Room the disk keeps when a new file needs space of its own.
const ROOM_KEPT: u64 = 2 * 1024 * 1024 * 1024;
/// The same for files from before the folder: nobody waits for them.
const ROOM_KEPT_FROM_OLD_FILES: u64 = 10 * 1024 * 1024 * 1024;
/// A larger file is listed where it lies unless its copy costs no space.
const LARGEST_REAL_COPY: u64 = 2 * 1024 * 1024 * 1024;
/// A file older than its chat by more than this was there before it.
const MADE_BEFORE_CHAT: Duration = Duration::from_secs(24 * 60 * 60);

/// The chat a file comes from.
#[derive(Clone, Debug)]
pub(super) struct Chat {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) title: String,
    /// The project's name, or its worktree's parent's; `None` for a chat without a project.
    pub(super) project: Option<String>,
    pub(super) cwd: Option<PathBuf>,
    /// The real folders of the project and of the chat's own checkout.
    pub(super) folders: Vec<PathBuf>,
    /// Someone else writes in it too: a guest, or an app through the GBot API.
    pub(super) has_outsiders: bool,
    pub(super) created: SystemTime,
}

/// Why a file came up in a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    /// The agent's answer names or shows it.
    Answer,
    /// The agent wrote this document in its project.
    Written,
    /// The user pasted or attached it.
    Attached,
    /// The agent looked at this picture: test screenshots above all.
    LookedAt,
}

pub(super) struct Found {
    pub(super) path: PathBuf,
    pub(super) shown: Shown,
    pub(super) at_ms: Option<i64>,
    pub(super) message_id: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) struct Keeper<'a> {
    pub(super) paths: &'a GxserverPaths,
    pub(super) index: &'a Index,
    pub(super) root: &'a Path,
    /// The real folders of every project of this computer.
    pub(super) projects: &'a [PathBuf],
    /// Working on files from before the folder.
    pub(super) old: bool,
}

pub(super) fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or_default()
}

impl Keeper<'_> {
    /// Takes in a file a chat brought up. `Some` is its row.
    pub(super) fn keep(&self, chat: &Chat, found: &Found) -> Option<i64> {
        if is_network_path(&found.path) {
            return None;
        }
        let name = found.path.file_name()?.to_str()?;
        let mut worth = worth_of(name);
        if worth == AgentsFolderWorth::Never {
            return None;
        }
        let mut file = Opened::of(&found.path)?;
        // A link's own name says nothing about what it leads to.
        let real_name = file.path.file_name()?.to_str()?.to_string();
        if real_name != name {
            worth = worth_of(&real_name);
        }
        let kind = AgentsFolderKind::of_file(&real_name);
        let media = matches!(
            kind,
            AgentsFolderKind::Pictures | AgentsFolderKind::Films | AgentsFolderKind::Sounds
        );
        if worth == AgentsFolderWorth::Never
            || !self.may_read(chat, found, &file, media)
            || (!media && holds_a_key(&mut file))
        {
            return None;
        }
        let root = place::real_place(self.root);
        let below = Some(&file.path)
            .filter(|path| place::is_the_librarys(path, &root, self.projects))
            .and_then(|path| path.strip_prefix(&root).ok());
        if let Some(below) = below {
            // The agent wrote straight into the folder: it is there already.
            if found.shown == Shown::LookedAt {
                return None;
            }
            let kind = below
                .iter()
                .nth(1)
                .and_then(|folder| folder.to_str())
                .and_then(AgentsFolderKind::from_folder_name)
                .unwrap_or(kind);
            let mut item = self.item(chat, found, &file, kind);
            item.path = self.root.join(below);
            item.place = Place::Folder;
            return self.index.add(&item).ok();
        }
        // Any project's: what lies in one stays there, whichever chat shows it.
        let in_project = self
            .projects
            .iter()
            .chain(&chat.folders)
            .any(|folder| file.path.starts_with(folder));
        match found.shown {
            Shown::Written if in_project && !media => {
                let mut item = self.item(chat, found, &file, kind);
                item.place = Place::Project;
                let key = file_key(&file);
                if self.index.taken(&key).is_some() || self.index.item_at(&item.path).is_some() {
                    return self.index.item_at(&item.path).map(|item| item.id);
                }
                let id = self.index.add(&item).ok()?;
                self.index.take(&key, Some(id)).ok()?;
                return Some(id);
            }
            Shown::Written => return None,
            Shown::LookedAt if !media => return None,
            _ => {}
        }
        if in_project && (worth != AgentsFolderWorth::Result || git_keeps(&file.path)) {
            return None;
        }
        let kind = match found.shown {
            Shown::Answer => kind,
            _ => AgentsFolderKind::WorkingFiles,
        };
        let key = file_key(&file);
        if let Some(row) = self.index.taken(&key) {
            return self.show_again(chat, found, row?, kind);
        }
        let mut item = self.item(chat, found, &file, kind);
        item.name = safe_name(name, "file");
        self.copy_in(&mut file, item, &key)
    }

    /// Takes in a file one of the apps saved for the user (Ghostex Capture's pictures and films).
    pub(super) fn keep_saved(&self, path: &Path, source: &str) -> Option<i64> {
        if is_network_path(path) {
            return None;
        }
        let mut file = Opened::of(path)?;
        let name = file.path.file_name()?.to_str()?.to_string();
        let kind = AgentsFolderKind::of_file(&name);
        let made_now = file
            .made_at()
            .elapsed()
            .is_ok_and(|age| age < Duration::from_secs(60 * 60));
        if !matches!(kind, AgentsFolderKind::Pictures | AgentsFolderKind::Films)
            || worth_of(&name) != AgentsFolderWorth::Result
            || crate::file_links::is_protected_place(&file.path)
            || !made_now
            || file.path.starts_with(place::real_place(self.root))
        {
            return None;
        }
        let key = file_key(&file);
        if let Some(row) = self.index.taken(&key) {
            return row;
        }
        let modified_ms = millis(file.modified);
        let item = Item {
            id: 0,
            path: file.path.clone(),
            place: Place::Folder,
            kind: kind.id().to_string(),
            name,
            project: place::project_folder_name(None),
            project_id: None,
            bytes: file.bytes,
            created_ms: modified_ms,
            modified_ms,
            source: source.to_string(),
            origin: None,
            session_id: None,
            message_id: None,
            chat_title: None,
            page_id: None,
            media_id: None,
            prompt: None,
            width: None,
            height: None,
            gone: false,
            removed: false,
        };
        self.copy_in(&mut file, item, &key)
    }

    /// Copies `file` in as `item` and remembers both. Without room it is listed where it lies and
    /// waits.
    pub(super) fn copy_in(&self, file: &mut Opened, mut item: Item, key: &str) -> Option<i64> {
        let from = file.path.to_string_lossy().into_owned();
        item.origin.get_or_insert(from);
        if let AgentsFolderKind::Pictures | AgentsFolderKind::WorkingFiles =
            AgentsFolderKind::from_id(&item.kind)?
        {
            (item.width, item.height) = file.picture_size().unzip();
        }
        let waits = match self.place(file, &item) {
            Ok(path) => {
                item.name = path.file_name()?.to_string_lossy().into_owned();
                item.path = path;
                item.place = Place::Folder;
                None
            }
            Err(Trouble::NoRoom { bytes }) => {
                item.path = file.path.clone();
                item.place = Place::Elsewhere;
                (bytes <= LARGEST_REAL_COPY).then_some(bytes)
            }
            Err(Trouble::Gone) => return None,
            Err(Trouble::Folder(error)) => {
                // The folder can't be written now (a disk that isn't there): the file waits.
                let _ = self.index.set_state("folderTrouble", &error.to_string());
                item.path = file.path.clone();
                item.place = Place::Elsewhere;
                Some(file.bytes)
            }
        };
        let id = self.index.add(&item).ok()?;
        self.index.take(key, Some(id)).ok()?;
        if let Some(bytes) = waits {
            let _ = self.index.wait_for_room(id, bytes);
        }
        Some(id)
    }

    /// Tries a waiting file again. `false`: still no room, so the others needn't try.
    pub(super) fn try_again(&self, item: &Item) -> bool {
        let origin = item.origin.as_ref().map_or(item.path.as_path(), Path::new);
        let Some(mut file) = Opened::of(origin) else {
            let _ = self.index.forget(item.id);
            return true;
        };
        match self.place(&mut file, item) {
            Ok(path) => {
                let _ = self.index.moved(item.id, &path, Place::Folder, &item.kind);
                true
            }
            Err(Trouble::Gone) => {
                let _ = self.index.forget(item.id);
                true
            }
            Err(Trouble::NoRoom { bytes }) => {
                if bytes <= LARGEST_REAL_COPY {
                    let _ = self.index.wait_for_room(item.id, bytes);
                }
                false
            }
            Err(Trouble::Folder(error)) => {
                let _ = self.index.set_state("folderTrouble", &error.to_string());
                let _ = self.index.wait_for_room(item.id, item.bytes);
                false
            }
        }
    }

    /// The copy of `file` that `item` names, made now unless an earlier start made it and stopped
    /// before it was written down.
    fn place(&self, file: &mut Opened, item: &Item) -> Result<PathBuf, Trouble> {
        let folder = self.folder_for(item);
        let name = safe_name(&item.name, "file");
        if let Some(path) = self.made_before(&folder, &name, file.bytes, file.modified) {
            return Ok(path);
        }
        let path = copying::place(file, &folder, &name, |bytes| {
            bytes <= LARGEST_REAL_COPY && self.has_room(bytes)
        })?;
        let _ = self.index.set_state("folderTrouble", "");
        Ok(path)
    }

    /// Writes `bytes` (a Live page's file) in as `item`.
    pub(super) fn write_in(&self, bytes: &[u8], mut item: Item, key: &str) -> Option<i64> {
        let folder = self.folder_for(&item);
        let path = copying::write(bytes, &folder, &item.name, |bytes| self.has_room(bytes)).ok()?;
        item.name = path.file_name()?.to_string_lossy().into_owned();
        item.bytes = bytes.len() as u64;
        item.modified_ms = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .map_or(item.modified_ms, millis);
        item.path = path;
        item.place = Place::Folder;
        let id = self.index.add(&item).ok()?;
        self.index.take(key, Some(id)).ok()?;
        Some(id)
    }

    fn folder_for(&self, item: &Item) -> PathBuf {
        let kind = AgentsFolderKind::from_id(&item.kind).unwrap_or(AgentsFolderKind::OtherFiles);
        let project = self.folder_of_project(&item.project);
        let _ = self
            .index
            .note_folder(&project, &item.project, item.project_id.as_deref());
        project.join(kind.folder_name())
    }

    /// The folder of `project` in the agents' folder. Where the user has a real project of that
    /// name, the name is taken: nothing is put into a project.
    fn folder_of_project(&self, project: &str) -> PathBuf {
        let name = place::project_folder_name(Some(project));
        let root = place::real_place(self.root);
        if place::projects_in(&root, self.projects).next().is_none() {
            return self.root.join(&name);
        }
        let is_free = |folder: &Path| {
            AgentsFolderKind::ALL.iter().all(|kind| {
                let folder = place::real_place(&folder.join(kind.folder_name()));
                !place::projects_in(&root, self.projects).any(|own| folder.starts_with(own))
            })
        };
        (0..1_000)
            .map(|number| self.root.join(numbered_name(&name, number)))
            .find(|folder| is_free(folder))
            .unwrap_or_else(|| self.root.join(&name))
    }

    pub(super) fn has_room(&self, bytes: u64) -> bool {
        let kept = if self.old {
            ROOM_KEPT_FROM_OLD_FILES
        } else {
            ROOM_KEPT
        };
        copying::free_bytes(self.root).is_none_or(|free| free.saturating_sub(bytes) >= kept)
    }

    fn made_before(
        &self,
        folder: &Path,
        name: &str,
        bytes: u64,
        modified: SystemTime,
    ) -> Option<PathBuf> {
        for number in 0..1_000 {
            let path = folder.join(numbered_name(name, number));
            let metadata = std::fs::symlink_metadata(&path).ok()?;
            let same_time = metadata.modified().is_ok_and(|other| {
                let apart = other
                    .duration_since(modified)
                    .unwrap_or_else(|error| error.duration());
                // Some file systems keep a time to two seconds only.
                apart <= Duration::from_secs(2)
            });
            let free = self
                .index
                .item_at(&path)
                .is_none_or(|item| item.source == "found");
            if metadata.is_file() && metadata.len() == bytes && same_time && free {
                return Some(path);
            }
        }
        None
    }

    /// A file that came in before came up again. One kept as a working file and now shown to the
    /// user moves out of Working files; everything else stays as it is.
    fn show_again(
        &self,
        chat: &Chat,
        found: &Found,
        row: i64,
        kind: AgentsFolderKind,
    ) -> Option<i64> {
        let item = self.index.item(row)?;
        let working = AgentsFolderKind::WorkingFiles;
        if item.kind != working.id() || kind == working {
            return Some(row);
        }
        if item.place != Place::Folder {
            let _ = self.index.moved(row, &item.path, item.place, kind.id());
            if item.place == Place::Elsewhere {
                let _ = self.index.wait_for_room(row, item.bytes);
            }
            return Some(row);
        }
        let own = self.folder_of_project(&item.project);
        // Only a copy that still lies where it was put: the user may have moved it since.
        if item.path.parent() != Some(own.join(working.folder_name()).as_path())
            || !item.path.is_file()
        {
            return Some(row);
        }
        let folder = own.join(kind.folder_name());
        place::make_folder(&folder).ok()?;
        let path = copying::give_name(&item.path, &folder, &item.name).ok()?;
        let _ = self.index.moved(row, &path, Place::Folder, kind.id());
        let _ = self.index.db.execute(
            "UPDATE items SET source = 'chat', sessionId = ?2, projectId = ?3, messageId = ?4,
                chatTitle = ?5, createdMs = COALESCE(?6, createdMs) WHERE id = ?1",
            rusqlite::params![
                row,
                chat.session_id,
                chat.project_id,
                found.message_id,
                chat.title,
                found.at_ms
            ],
        );
        Some(row)
    }

    fn item(&self, chat: &Chat, found: &Found, file: &Opened, kind: AgentsFolderKind) -> Item {
        let modified_ms = millis(file.modified);
        Item {
            id: 0,
            path: file.path.clone(),
            place: Place::Folder,
            kind: kind.id().to_string(),
            name: file
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            project: place::project_folder_name(chat.project.as_deref()),
            project_id: Some(chat.project_id.clone()),
            bytes: file.bytes,
            created_ms: found.at_ms.unwrap_or(modified_ms),
            modified_ms,
            source: match found.shown {
                Shown::Answer | Shown::Written => "chat",
                Shown::Attached => "attached",
                Shown::LookedAt => "lookedAt",
            }
            .to_string(),
            origin: None,
            session_id: Some(chat.session_id.clone()),
            message_id: found.message_id.clone(),
            chat_title: Some(chat.title.clone()).filter(|title| !title.is_empty()),
            page_id: None,
            media_id: None,
            prompt: None,
            width: None,
            height: None,
            gone: false,
            removed: false,
        }
    }

    /// Whether a file may be read for this chat, by its real place and its age.
    fn may_read(&self, chat: &Chat, found: &Found, file: &Opened, media: bool) -> bool {
        if crate::file_links::is_protected_place(&file.path) {
            return false;
        }
        let pasted = self.is_pasted(&file.path);
        if found.shown == Shown::Attached {
            // What the user attached from a folder of their own is theirs already.
            return pasted;
        }
        let own = chat
            .folders
            .iter()
            .find_map(|folder| file.path.strip_prefix(folder).ok());
        // A shortcut brings in only files of the chat's own folders. Any other comes in when the
        // chat names it by its own path.
        if own.is_none() && (chat.has_outsiders || file.is_only_linked(&found.path)) {
            return false;
        }
        if file.made_at() + MADE_BEFORE_CHAT < chat.created {
            return false;
        }
        match own {
            // `.playwright-mcp/page.png` and the like; `.git` and `.env` hold no pictures.
            Some(below) => media || !names_hidden(below),
            None if pasted => true,
            None => !names_hidden(&file.path) && !self.is_apps_own_place(&file.path),
        }
    }

    /// Whether it lies in the folders of Ghostex's own that hold a chat's pictures and files.
    fn is_pasted(&self, file: &Path) -> bool {
        let data = &self.paths.app_data_dir;
        ["i", "f"].iter().any(|folder| {
            let folder = data.join(folder);
            file.strip_prefix(&folder)
                .or_else(|_| file.strip_prefix(place::real_place(&folder)))
                .is_ok_and(|below| !names_hidden(below))
        })
    }

    /// `~/Library` and `~/AppData`, where apps keep their own data.
    fn is_apps_own_place(&self, file: &Path) -> bool {
        let home = place::real_place(&self.paths.home_dir);
        let below = file
            .strip_prefix(&home)
            .or_else(|_| file.strip_prefix(&self.paths.home_dir));
        below.is_ok_and(|below| {
            below.iter().next().is_some_and(|first| {
                first.eq_ignore_ascii_case("Library") || first.eq_ignore_ascii_case("AppData")
            })
        })
    }
}

/// `\\server\share` and `//server/share`: looking at one could send the user's sign-in there.
fn is_network_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.starts_with(r"\\") || text.starts_with("//") || text.starts_with(r"\/")
}

fn names_hidden(path: &Path) -> bool {
    path.components().any(|component| match component {
        Component::Normal(name) => name.to_string_lossy().starts_with('.'),
        _ => false,
    })
}

/// Whether a text begins with a private key, whatever it is called.
fn holds_a_key(file: &mut Opened) -> bool {
    file.head(64 * 1024).is_ok_and(|head| {
        let head = String::from_utf8_lossy(&head);
        head.contains("PRIVATE KEY-----") || head.contains("PuTTY-User-Key-File")
    })
}

/// One state of one file: written over, it is another one.
fn file_key(file: &Opened) -> String {
    let modified = file
        .modified
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    format!("file:{}|{}|{modified}", file.path.display(), file.bytes)
}

/// Whether git keeps the file, so it is safe where it is.
fn git_keeps(path: &Path) -> bool {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy();
    crate::platform::git_program::own_git_command(
        folder,
        &["ls-files", "--error-unmatch", "--", &name],
    )
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .status()
    .is_ok_and(|status| status.success())
}
