//! Where a file path an agent wrote in its chat points: a relative path (`src/x.rs`,
//! `../other/page.html`), a shortened one (`.../docs/page.html`, `…/docs/page.html`), and the plain
//! spelling of a Windows path once it was made real (`C:\x`, never `\\?\C:\x`).
//!
//! CDXC:SessionChat 2026-12-11 WHY:
//! GitHub #1562: a chat link written relative to the project (`../sibling/page.html`) was refused
//! when it climbed out of the project, a path relative to the folder the agent's shell was in was
//! tried only when that folder sat inside the project, and a path some agent UIs shorten with an
//! ellipsis (`.../x/page.html`) was no path at all, so all three said the file could not be found
//! while the same file opened as an absolute path. A relative path now resolves against the
//! project, then against the session's working folder, wherever either leads (the app already
//! opens any absolute path the chat names); a shortened one is the only file under those folders
//! that ends with what follows the ellipsis. On Windows a real path is `\\?\X:\…`, which gxserver
//! refuses as a device path, so the other-drive link `X:\…` failed as soon as it was made real;
//! [`plain_windows_path`] spells it the way the agent did.
//! SEE-ALSO: apps/desktop/src/app/session_chat_context_menu.rs (`resolve_session_chat_file`),
//! server/src/project_docs/browser_link.rs (`browser_link_target`, the web build and the phone).

use std::fs;
use std::path::{Component, Path, PathBuf};

/// Entries a shortened path's search looks at, at most, before it gives up.
const ELIDED_SEARCH_MAX_ENTRIES: usize = 50_000;
/// Folder levels below a search root the shortened path's search goes down.
const ELIDED_SEARCH_MAX_DEPTH: usize = 16;
/// Folders the search never enters: dependencies and build output, never what an agent links.
const ELIDED_SEARCH_SKIPPED_FOLDERS: &[&str] = &["node_modules", "target", "zig-cache"];

/// `path` without Windows' `\\?\` prefix: `\\?\C:\x` as `C:\x`, `\\?\UNC\host\share\x` as
/// `\\host\share\x`. Any other path is returned as it is.
pub fn plain_windows_path(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && rest.as_bytes().get(1) == Some(&b':') =>
        {
            PathBuf::from(rest)
        }
        _ => path,
    }
}

/// The real path of an existing file or folder, spelled plainly ([`plain_windows_path`]). When
/// the file exists but its real path can't be read, it is `path` made absolute as written.
///
/// CDXC:SessionChat 2026-12-11 WHY: GitHub #1562 follow-up. On Windows the real path is asked of
/// the drive itself, and some drives cannot answer (RAM disks, some virtual or encrypted drives),
/// so a link to `X:\…` on such a drive said the file could not be found while `ghostex open`, which
/// only opens the path, worked.
pub fn real_path(path: &Path) -> Option<PathBuf> {
    match fs::canonicalize(path) {
        Ok(real) => Some(plain_windows_path(real)),
        Err(_) if fs::metadata(path).is_ok() => std::path::absolute(path).ok(),
        Err(_) => None,
    }
}

/// What follows the ellipsis of a shortened path (`.../a/b.html`, `…/a/b.html`, `...\a\b.html`),
/// with `/` between its names; `None` for any other path.
pub fn elided_path_tail(path: &str) -> Option<String> {
    let rest = path
        .strip_prefix("...")
        .or_else(|| path.strip_prefix('\u{2026}'))?;
    let rest = rest.strip_prefix(['/', '\\'])?;
    let names: Vec<&str> = rest
        .split(['/', '\\'])
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() || names.iter().any(|name| matches!(*name, "." | ".." | "...")) {
        return None;
    }
    Some(names.join("/"))
}

/// What a chat link names: `at`, the path it was found under, before the last name is followed when
/// that is itself a link, and `real`, the file or folder there ([`real_path`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundChatLink {
    pub at: PathBuf,
    pub real: PathBuf,
}

impl FoundChatLink {
    /// What is at `at`, or `None` when nothing is there.
    pub fn at(at: PathBuf) -> Option<Self> {
        let real = real_path(&at)?;
        Some(Self { at, real })
    }

    /// Whether `at` itself leads to another path. A place that can't be looked at counts as one.
    pub fn leads_elsewhere(&self) -> bool {
        !fs::symlink_metadata(&self.at).is_ok_and(|found| !found.file_type().is_symlink())
    }
}

/// The real file or folder a relative chat link names: `link` joined to each of `bases` in turn
/// (the project's folder, then the session's working folder), and for a shortened link
/// ([`elided_path_tail`]) the one file under those folders whose path ends with its tail. `None`
/// when nothing there exists, or when a shortened link matches more than one file.
pub fn resolve_relative_chat_link(link: &str, bases: &[PathBuf]) -> Option<PathBuf> {
    find_relative_chat_link(link, bases).map(|found| found.real)
}

/// [`resolve_relative_chat_link`], with the path the file was found under.
pub fn find_relative_chat_link(link: &str, bases: &[PathBuf]) -> Option<FoundChatLink> {
    find_relative_chat_link_near(link, bases, &[])
}

/// How many folders up from a file the chat touched a relative link is tried against.
const NEAR_FOLDER_MAX_LEVELS: usize = 4;

/// [`resolve_relative_chat_link`], then for a plain relative link that is not under `bases`: the
/// link joined to each folder in `near` (the folders of files the session read or wrote, most
/// recent first) and to up to [`NEAR_FOLDER_MAX_LEVELS`] of their parents, and last the one file
/// under `bases` whose path ends with the link's names.
///
/// CDXC:SessionChat 2026-12-12 WHY:
/// GitHub #1583: agents working in a subfolder of the project (`tasks/1210-outline/`) write links
/// relative to it (`d/review.md`) while the session's folder is the project, so the link failed as
/// a missing file. The user picked this order: the folders of files the session read or wrote
/// first, then a unique match in the project. A link that climbs (`..`) or matches more than one
/// file still fails, so a click never opens a guessed file among several.
pub fn resolve_relative_chat_link_near(
    link: &str,
    bases: &[PathBuf],
    near: &[PathBuf],
) -> Option<PathBuf> {
    find_relative_chat_link_near(link, bases, near).map(|found| found.real)
}

fn find_relative_chat_link_near(
    link: &str,
    bases: &[PathBuf],
    near: &[PathBuf],
) -> Option<FoundChatLink> {
    let under_bases = |name: &str| {
        bases
            .iter()
            .find_map(|base| FoundChatLink::at(base.join(name)))
    };
    if let Some(tail) = elided_path_tail(link) {
        return under_bases(&tail).or_else(|| find_unique_path_ending_with(&tail, bases));
    }
    if let Some(found) = under_bases(link) {
        return Some(found);
    }
    let tail = plain_relative_tail(link)?;
    for folder in near.iter().filter(|folder| folder.is_absolute()) {
        for candidate in folder.ancestors().take(NEAR_FOLDER_MAX_LEVELS + 1) {
            if let Some(found) =
                FoundChatLink::at(candidate.join(&tail)).filter(|found| found.real.is_file())
            {
                return Some(found);
            }
        }
    }
    find_unique_path_ending_with(&tail, bases)
}

/// A plain relative link's names joined with `/` (`./d/review.md` as `d/review.md`), or `None` for
/// one that climbs (`..`), is absolute or names nothing: only a link that names a path below some
/// folder can be looked for under another one.
fn plain_relative_tail(link: &str) -> Option<String> {
    if link.starts_with(['/', '\\', '~']) || Path::new(link).is_absolute() {
        return None;
    }
    let names: Vec<&str> = link
        .split(['/', '\\'])
        .filter(|name| !name.is_empty() && *name != ".")
        .collect();
    if names.is_empty() || names.iter().any(|name| *name == "..") {
        return None;
    }
    Some(names.join("/"))
}

/// The one file below `roots` whose path ends with the names of `tail`, skipping hidden folders,
/// dependencies and build output. `None` when none or several do, or the search ran past its
/// limits without an answer. When several names lead to that one file, a name that is itself a
/// link is the one answered.
fn find_unique_path_ending_with(tail: &str, roots: &[PathBuf]) -> Option<FoundChatLink> {
    let wanted: Vec<&str> = tail.split('/').collect();
    let file_name = *wanted.last()?;
    let mut found: Option<FoundChatLink> = None;
    let mut seen_roots: Vec<PathBuf> = Vec::new();
    let mut visited = 0usize;
    for root in roots {
        let Some(root) = real_path(root) else {
            continue;
        };
        // The working folder is often inside the project: its files are already searched.
        if seen_roots.iter().any(|seen| root.starts_with(seen)) {
            continue;
        }
        seen_roots.push(root.clone());
        let mut folders = vec![(root, 0usize)];
        while let Some((folder, depth)) = folders.pop() {
            let Ok(entries) = fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                visited += 1;
                if visited > ELIDED_SEARCH_MAX_ENTRIES {
                    return None;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if depth < ELIDED_SEARCH_MAX_DEPTH
                        && !name.starts_with('.')
                        && !ELIDED_SEARCH_SKIPPED_FOLDERS.contains(&name.as_ref())
                    {
                        folders.push((entry.path(), depth + 1));
                    }
                    continue;
                }
                if !same_name(&name, file_name) {
                    continue;
                }
                let path = entry.path();
                if !ends_with_names(&path, &wanted) {
                    continue;
                }
                let next = FoundChatLink::at(path)?;
                match &found {
                    Some(earlier) if earlier.real != next.real => return None,
                    Some(earlier) if earlier.leads_elsewhere() => {}
                    _ => found = Some(next),
                }
            }
        }
    }
    found
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn ends_with_names(path: &Path, wanted: &[&str]) -> bool {
    let names: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    names.len() >= wanted.len()
        && names[names.len() - wanted.len()..]
            .iter()
            .zip(wanted)
            .all(|(name, wanted)| same_name(name, wanted))
}

/// An absolute path with a shortened middle (`/home/me/proj/.../docs/page.html`, as the phone
/// writes a `.../docs/page.html` link of a project at `/home/me/proj`): the one file under the
/// part before the ellipsis whose path ends with the part after it. `None` for a path without one.
pub fn resolve_elided_absolute_path(path: &str) -> Option<PathBuf> {
    find_elided_absolute_path(path).map(|found| found.real)
}

/// [`resolve_elided_absolute_path`], with the path the file was found under.
pub fn find_elided_absolute_path(path: &str) -> Option<FoundChatLink> {
    let (start, length) = ["/.../", "\\...\\", "/\u{2026}/", "\\\u{2026}\\"]
        .iter()
        .filter_map(|marker| path.find(marker).map(|start| (start, marker.len())))
        .min_by_key(|(start, _)| *start)?;
    let root = &path[..start];
    if root.is_empty() {
        return None;
    }
    let tail = &path[start + length..];
    find_relative_chat_link(&format!(".../{tail}"), &[PathBuf::from(root)])
}

/// What a log may keep about a chat link that did not open, with no folder names in it (Ghostex's
/// logs never keep paths): the link's shape, its file name, and for each path tried whether it
/// exists, whether its real path could be read (and the error if not), and how many of its folders
/// exist, from the top of the disk down.
///
/// CDXC:SessionChat 2026-12-11 WHY: GitHub #1562 follow-up: a link to an existing `X:\…` file said
/// it could not be found and nothing was logged, so there was no telling whether the drive, a
/// folder, the file or reading its real path failed. This names which, without the path itself.
pub fn link_check_details(link: &str, tried: &[PathBuf]) -> serde_json::Value {
    let bytes = link.as_bytes();
    let drive = (bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
    .then(|| (bytes[0] as char).to_ascii_uppercase().to_string());
    let shape = if elided_path_tail(link).is_some() {
        "shortened"
    } else if drive.is_some() {
        "drive"
    } else if link.starts_with("\\\\") || link.starts_with("//") {
        "network"
    } else if link.starts_with('/') {
        "absolute"
    } else if link.starts_with('~') {
        "home"
    } else if link.starts_with("..") {
        "relativeUp"
    } else {
        "relative"
    };
    let checks: Vec<serde_json::Value> = tried
        .iter()
        .map(|path| {
            let ancestors: Vec<&Path> = path.ancestors().collect();
            let existing_folders = ancestors
                .iter()
                .skip(1)
                .filter(|folder| !folder.as_os_str().is_empty() && folder.is_dir())
                .count();
            let canonical_error = fs::canonicalize(path)
                .err()
                .map(|error| error.to_string().replace(['/', '\\'], " "));
            serde_json::json!({
                "exists": fs::metadata(path).is_ok(),
                "realPathError": canonical_error,
                "folders": ancestors.len().saturating_sub(1),
                "existingFolders": existing_folders,
            })
        })
        .collect();
    serde_json::json!({
        "shape": shape,
        "drive": drive,
        "backslashes": link.contains('\\'),
        "fileName": Path::new(&link.replace('\\', "/"))
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        "tried": checks,
    })
}
