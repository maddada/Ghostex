//! A project's extra folders (domain/project_folders.rs) in its repo set: the main folder's repos
//! and each extra folder's, as one set Changes and Commit read like a workspace file's.
//!
//! A set with extra folders is cached under a key of its own ([`repo_key`]): the main folder and
//! each extra folder joined by a separator no path holds, so the cache, its background pass and
//! presentation treat it like any folder.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::discover::discover;
use super::{relative_path, RepoEntry, RepoKind, RepoSet};

/// Joins a main folder and its extra folders into one cache key.
const SEPARATOR: char = '\u{1f}';

/// The most repos one set lists.
const MAX_REPOS: usize = 64;

/// The key a project's repos are cached and read under: its folder, then its extra folders. A
/// worktree uses its own folder only (worktree chats work in the main folder alone).
pub fn repo_key(project: &Value) -> Option<String> {
    let path = project
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())?;
    let is_worktree = project
        .get("worktree")
        .is_some_and(|worktree| !worktree.is_null());
    let extras = if is_worktree {
        Vec::new()
    } else {
        crate::domain::project_folders::extra_folders(project)
    };
    Some(key_for(path, &extras))
}

/// The key for `path` with `extras`; `path` alone when there are none.
pub fn key_for(path: &str, extras: &[String]) -> String {
    let mut key = path.trim().trim_end_matches('/').to_string();
    for extra in extras {
        key.push(SEPARATOR);
        key.push_str(extra.trim().trim_end_matches('/'));
    }
    key
}

/// The main folder and extra folders a key names; `None` for a plain folder.
pub(crate) fn split_key(key: &str) -> Option<(&str, Vec<&str>)> {
    if !key.contains(SEPARATOR) {
        return None;
    }
    let mut parts = key.split(SEPARATOR);
    let main = parts.next()?;
    Some((main, parts.filter(|part| !part.is_empty()).collect()))
}

/// The key of the project whose folder is `cwd` among `projects` (a typed operation's context),
/// or `cwd` itself.
pub fn key_for_cwd(projects: &[Value], cwd: &str) -> String {
    let cwd_trimmed = cwd.trim().trim_end_matches('/');
    projects
        .iter()
        .find(|project| {
            project
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(|path| path.trim().trim_end_matches('/') == cwd_trimmed)
                && project.get("worktree").is_none_or(Value::is_null)
                && project
                    .get("extraFolders")
                    .and_then(Value::as_array)
                    .is_some_and(|extras| !extras.is_empty())
        })
        .and_then(repo_key)
        .unwrap_or_else(|| cwd.to_string())
}

/// The repos one folder brings: what it covers, or the folder itself when it sits inside a repo
/// (a subfolder of a monorepo is read where it is, as a plain project there is).
fn folder_repos(folder: &Path) -> (bool, Vec<RepoEntry>) {
    match discover(folder) {
        Some(set) => (set.root_is_repo, set.repos),
        None if folder.is_dir() => (
            true,
            vec![RepoEntry {
                name: String::new(),
                rel: String::new(),
                path: folder.to_string_lossy().to_string(),
                kind: RepoKind::Root,
            }],
        ),
        None => (false, Vec::new()),
    }
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| folder.to_string_lossy().to_string())
}

/// The main folder's repos and every extra folder's, placed relative to the main folder. `None`
/// when the main folder is gone.
pub(crate) fn combine(main: &str, extras: &[&str]) -> Option<RepoSet> {
    let main_path = Path::new(main);
    if !main_path.is_dir() {
        return None;
    }
    let (root_is_repo, main_repos) = folder_repos(main_path);
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut repos: Vec<RepoEntry> = Vec::new();
    let mut push = |repos: &mut Vec<RepoEntry>, mut entry: RepoEntry| {
        if repos.len() >= MAX_REPOS {
            return;
        }
        let path = PathBuf::from(&entry.path);
        if !seen.insert(fs::canonicalize(&path).unwrap_or_else(|_| path.clone())) {
            return;
        }
        let Some(rel) = relative_path(main_path, &path) else {
            return;
        };
        entry.rel = if rel == "." { String::new() } else { rel };
        repos.push(entry);
    };
    for mut entry in main_repos {
        if entry.name.is_empty() {
            entry.name = folder_name(main_path);
        }
        push(&mut repos, entry);
    }
    for extra in extras {
        let extra_path = Path::new(extra);
        let extra_name = folder_name(extra_path);
        for entry in folder_repos(extra_path).1 {
            let inner = Path::new(&entry.path)
                .strip_prefix(extra_path)
                .ok()
                .map(|inner| inner.to_string_lossy().to_string())
                .filter(|inner| !inner.is_empty());
            let name = match inner {
                Some(inner) => format!("{extra_name}/{inner}"),
                None if entry.name.is_empty() || entry.kind == RepoKind::Root => extra_name.clone(),
                None => entry.name.clone(),
            };
            push(
                &mut repos,
                RepoEntry {
                    name,
                    rel: String::new(),
                    path: entry.path,
                    kind: RepoKind::Extra,
                },
            );
        }
    }
    Some(RepoSet {
        root: main.to_string(),
        root_is_repo,
        repos,
        session: None,
    })
}
