//! What happened in the folder without Ghostex: files the user or another tool put there, moved,
//! renamed, changed or took away.
//!
//! Only when someone opens the list, and only folders whose date changed are read again: looking
//! costs one question per folder, however many files are in them. Folders of an existing `~/Agents`
//! that are not laid out like the agents' folder are left alone and not listed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghostex_paths::agents_folder::{AgentsFolderKind, NO_PROJECT_FOLDER_NAME};
use rusqlite::params;

use super::copying::PART_ENDING;
use super::index::{Item, Place};
use super::keep::{millis, Keeper};
use super::place;

/// Folders below one of the seven that are looked into, and how many in all.
const DEEPEST: usize = 3;
const MOST_FOLDERS: usize = 4_000;
/// A folder that changed this recently may change again within the same tick of its date.
const JUST_CHANGED: Duration = Duration::from_secs(3);
/// A part file this old belongs to a copy that was stopped.
const PART_IS_LEFT_OVER: Duration = Duration::from_secs(60 * 60);

/// A folder to read: whose files, and their kind when the folder says it.
struct Look {
    path: PathBuf,
    project: String,
    project_id: Option<String>,
    kind: Option<AgentsFolderKind>,
    /// How far below one of the seven; `None` above them.
    depth: Option<usize>,
}

pub(super) fn look(keeper: Keeper<'_>) {
    // A disk that isn't there took nothing away.
    if !keeper.root.is_dir() {
        return;
    }
    let mut missing: Vec<Item> = Vec::new();
    let mut new: Vec<Item> = Vec::new();
    // Named as the list names them, below the folder as it is named.
    let root = place::real_place(keeper.root);
    let projects: Vec<PathBuf> = place::projects_in(&root, keeper.projects)
        .filter_map(|project| Some(keeper.root.join(project.strip_prefix(&root).ok()?)))
        .collect();
    for project in &projects {
        let _ = keeper.index.is_a_projects(project);
    }
    let mut folders = project_folders(keeper);
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        seen += 1;
        if seen > MOST_FOLDERS {
            break;
        }
        if projects
            .iter()
            .any(|project| folder.path.starts_with(project))
        {
            continue;
        }
        for kind in AgentsFolderKind::ALL
            .iter()
            .filter(|_| folder.depth.is_none())
        {
            folders.push(Look {
                path: folder.path.join(kind.folder_name()),
                project: folder.project.clone(),
                project_id: folder.project_id.clone(),
                kind: Some(*kind),
                depth: Some(0),
            });
        }
        read(keeper, &folder, &mut folders, &mut missing, &mut new);
    }
    // A file that is gone here and new there was moved or renamed.
    let mut found: HashMap<(u64, i64), Vec<Item>> = HashMap::new();
    for item in new {
        found
            .entry((item.bytes, item.modified_ms))
            .or_default()
            .push(item);
    }
    for item in missing {
        let there = found
            .get_mut(&(item.bytes, item.modified_ms))
            .and_then(Vec::pop);
        let _ = match there {
            Some(there) => keeper
                .index
                .moved(item.id, &there.path, Place::Folder, &there.kind),
            None => keeper.index.forget(item.id),
        };
    }
    for item in found.into_values().flatten() {
        let _ = keeper.index.add(&item);
    }
}

/// The folders of projects: those Ghostex made, and those laid out the same way.
/// Of an agents' folder that is a project itself only Ghostex's own: the rest is the project's.
fn project_folders(keeper: Keeper<'_>) -> Vec<Look> {
    let root = place::real_place(keeper.root);
    let in_a_project = keeper
        .projects
        .iter()
        .any(|project| root.starts_with(project));
    let known: HashMap<PathBuf, (String, Option<String>)> = keeper
        .index
        .db
        .prepare_cached("SELECT path, project, projectId FROM folders WHERE project IS NOT NULL")
        .and_then(|mut rows| {
            rows.query_map([], |row| {
                Ok((
                    PathBuf::from(row.get::<_, String>(0)?),
                    (row.get(1)?, row.get(2)?),
                ))
            })?
            .collect()
        })
        .unwrap_or_default();
    let entries = std::fs::read_dir(keeper.root);
    entries
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_str()?.to_string();
            if name.starts_with('.') {
                return None;
            }
            let (project, project_id) = match known.get(&path) {
                Some(known) => known.clone(),
                None if in_a_project => return None,
                None if name == NO_PROJECT_FOLDER_NAME
                    || AgentsFolderKind::ALL
                        .iter()
                        .any(|kind| path.join(kind.folder_name()).is_dir()) =>
                {
                    (name, None)
                }
                None => return None,
            };
            Some(Look {
                path,
                project,
                project_id,
                kind: None,
                depth: None,
            })
        })
        .collect()
}

/// Reads one folder if its date changed: which of its rows are gone, and which files are new.
fn read(
    keeper: Keeper<'_>,
    folder: &Look,
    folders: &mut Vec<Look>,
    missing: &mut Vec<Item>,
    new: &mut Vec<Item>,
) {
    let path = folder.path.to_string_lossy().into_owned();
    let below = |depth: usize, path: PathBuf| Look {
        path,
        project: folder.project.clone(),
        project_id: folder.project_id.clone(),
        kind: folder.kind,
        depth: Some(depth + 1),
    };
    let known: i64 = keeper
        .index
        .db
        .prepare_cached("SELECT modifiedNs FROM folders WHERE path = ?1")
        .and_then(|mut row| row.query_row([&path], |row| row.get(0)))
        .unwrap_or(0);
    let now = std::fs::symlink_metadata(&folder.path)
        .ok()
        .filter(std::fs::Metadata::is_dir)
        .and_then(|metadata| metadata.modified().ok());
    let changed = match now {
        Some(modified) => {
            let ns = modified
                .duration_since(UNIX_EPOCH)
                .map(|since| since.as_nanos() as i64)
                .unwrap_or(1);
            let settled = SystemTime::now()
                .duration_since(modified)
                .is_ok_and(|age| age > JUST_CHANGED);
            if ns == known {
                // Nothing came or went here. Its folders are looked at by their own dates.
                if let Some(depth) = folder.depth.filter(|depth| *depth < DEEPEST) {
                    folders.extend(
                        known_folders_in(keeper, &path)
                            .into_iter()
                            .map(|path| below(depth, path)),
                    );
                }
                return;
            }
            if settled {
                ns
            } else {
                0
            }
        }
        None if known == 0 && rows_in(keeper, &path).is_empty() => return,
        None => 0,
    };
    let mut names: HashSet<String> = HashSet::new();
    let rows: HashMap<String, Item> = rows_in(keeper, &path)
        .into_iter()
        .map(|item| (item.path.to_string_lossy().into_owned(), item))
        .collect();
    for entry in std::fs::read_dir(&folder.path)
        .into_iter()
        .flatten()
        .flatten()
    {
        let (Ok(kind), Some(name)) = (
            entry.file_type(),
            entry.file_name().to_str().map(String::from),
        ) else {
            continue;
        };
        if name.starts_with('.') {
            if name.ends_with(PART_ENDING) && is_left_over(&entry) {
                let _ = std::fs::remove_file(entry.path());
            }
            continue;
        }
        if kind.is_dir() {
            if let Some(depth) = folder.depth.filter(|depth| *depth < DEEPEST) {
                folders.push(below(depth, entry.path()));
            }
            continue;
        }
        let Some(metadata) = entry.metadata().ok().filter(|_| kind.is_file()) else {
            continue;
        };
        let place = entry.path();
        let key = place.to_string_lossy().into_owned();
        let modified_ms = metadata.modified().map(millis).unwrap_or_default();
        match rows.get(&key) {
            // It was a project's for a while.
            Some(item) if item.place != Place::Folder => {
                let _ = keeper
                    .index
                    .moved(item.id, &item.path, Place::Folder, &item.kind);
            }
            Some(item) if (item.bytes, item.modified_ms) != (metadata.len(), modified_ms) => {
                let _ = keeper.index.db.execute(
                    "UPDATE items SET bytes = ?2, modifiedMs = ?3 WHERE id = ?1",
                    params![item.id, metadata.len() as i64, modified_ms],
                );
            }
            Some(_) => {}
            None => new.push(Item {
                id: 0,
                path: place,
                place: Place::Folder,
                kind: folder
                    .kind
                    .unwrap_or_else(|| AgentsFolderKind::of_file(&name))
                    .id()
                    .to_string(),
                name,
                project: folder.project.clone(),
                project_id: folder.project_id.clone(),
                bytes: metadata.len(),
                created_ms: modified_ms,
                modified_ms,
                source: "found".to_string(),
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
            }),
        }
        names.insert(key);
    }
    missing.extend(
        rows.into_iter()
            .filter(|(key, _)| !names.contains(key))
            .map(|(_, item)| item),
    );
    let _ = keeper.index.db.execute(
        "INSERT INTO folders (path, modifiedNs) VALUES (?1, ?2)
         ON CONFLICT(path) DO UPDATE SET modifiedNs = excluded.modifiedNs",
        params![path, changed],
    );
}

/// The files the list has straight in `folder`.
fn rows_in(keeper: Keeper<'_>, folder: &str) -> Vec<Item> {
    let (from, to) = inside(folder);
    keeper
        .index
        .rows(
            "SELECT * FROM items WHERE path > ?1 AND path < ?2",
            &[&from, &to],
        )
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.path.parent() == Some(Path::new(folder)))
        .collect()
}

fn known_folders_in(keeper: Keeper<'_>, folder: &str) -> Vec<PathBuf> {
    let (from, to) = inside(folder);
    keeper
        .index
        .db
        .prepare_cached("SELECT path FROM folders WHERE path > ?1 AND path < ?2")
        .and_then(|mut rows| {
            rows.query_map([from, to], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.parent() == Some(Path::new(folder)))
        .collect()
}

/// Every path inside `folder` sorts between these two.
pub(super) fn inside(folder: &str) -> (String, String) {
    let after = char::from(MAIN_SEPARATOR as u8 + 1);
    (
        format!("{folder}{MAIN_SEPARATOR}"),
        format!("{folder}{after}"),
    )
}

fn is_left_over(entry: &std::fs::DirEntry) -> bool {
    entry
        .metadata()
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > PART_IS_LEFT_OVER))
}
