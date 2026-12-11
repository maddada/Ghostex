//! The Files view's whole-project scope: the folders it never lists or searches, and the search
//! over the project's files. Desktop (local projects) and gxserver (remote projects) share it so
//! both list and find the same files.

use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

/// CDXC:Docs 2026-09-27 DECISION:
/// User: the Files view lists the whole project but ignores "folders like node_modules and other cache and build files to keep the file list more performant". `.gitignore` is deliberately not applied: this repo's own `docs/` folder is gitignored and is exactly what Files must keep showing.
pub const SKIPPED_DIRECTORY_NAMES: &[&str] = &[
    ".cache",
    ".git",
    ".ghostex",
    ".gradle",
    ".next",
    ".nuxt",
    ".pytest_cache",
    ".ruff_cache",
    ".svelte-kit",
    ".turbo",
    ".tox",
    ".venv",
    ".vite",
    "DerivedData",
    "build",
    "coverage",
    "dist",
    "node_modules",
    "out",
    "storybook-static",
    "target",
    "tmp",
    "venv",
    "zig-out",
];

/// Files the list never shows.
pub const SKIPPED_FILE_NAMES: &[&str] = &[".DS_Store"];

pub fn is_skipped_directory(name: &str) -> bool {
    SKIPPED_DIRECTORY_NAMES.contains(&name)
}

pub fn is_skipped_file(name: &str) -> bool {
    SKIPPED_FILE_NAMES.contains(&name)
}

/// The project's own Ghostex folder and the Canvas drawings inside it.
pub const GHOSTEX_FOLDER_NAME: &str = ".ghostex";
pub const DRAWINGS_FOLDER_NAME: &str = "drawings";

/// Whether the Files list and its search leave out `name`, a child of the folder at `parent`
/// (relative to the listed `root`, `/`-separated, "" for the root itself).
///
/// CDXC:Canvas 2026-11-27 DECISION:
/// User (Q5293): "Show drawings". Files on the desktop, the browser build and the phone shows the `.ghostex/drawings` folder, and only that, so drawings can be opened, dragged or attached from Files and the phone; the rest of `.ghostex` stays hidden and the drawings stay out of git (`.ghostex/.gitignore` holds `*`). The root `.ghostex` is listed only while it holds a `drawings` folder, so a project without drawings shows nothing new. A `.ghostex` folder deeper in the project stays hidden.
pub fn is_hidden_entry(root: &Path, parent: &str, name: &str, is_directory: bool) -> bool {
    let parent = parent.trim_matches('/');
    if parent == GHOSTEX_FOLDER_NAME {
        return !(is_directory && name == DRAWINGS_FOLDER_NAME);
    }
    if is_directory && name == GHOSTEX_FOLDER_NAME && parent.is_empty() {
        return !root
            .join(GHOSTEX_FOLDER_NAME)
            .join(DRAWINGS_FOLDER_NAME)
            .is_dir();
    }
    (is_directory && is_skipped_directory(name)) || is_skipped_file(name)
}

/// Where Canvas keeps a project's drawings, from the project's root.
pub const DRAWINGS_RELATIVE_PATH: &str = ".ghostex/drawings";
/// No project's own folder in Ghostex's state folder (`no_project_folder` in
/// server/src/no_project/project.rs).
pub const NO_PROJECT_FOLDER_NAME: &str = "no-project";

/// The part of a project-relative Files path inside `.ghostex/drawings`: "" for the folder
/// itself, `None` for a path outside it.
pub fn drawings_inner_path(relative: &str) -> Option<&str> {
    let relative = relative.trim_matches('/');
    if relative == DRAWINGS_RELATIVE_PATH {
        return Some("");
    }
    relative
        .strip_prefix(DRAWINGS_RELATIVE_PATH)?
        .strip_prefix('/')
}

/// No project's drawings folder, `<home>/.ghostex/drawings`, when `project_root` is No project's
/// own folder (`<state_dir>/no-project`); `None` for every other project.
///
/// CDXC:Canvas 2026-11-28 DECISION:
/// User (Q5318, "Show them"): No project's Files, on the computer, the browser build and the phone,
/// shows `~/.ghostex/drawings` (where Canvas keeps No project's drawings, Q5292) as its
/// `.ghostex/drawings` folder, the same look as in a project, and nothing else of `~/.ghostex`.
/// No project's own folder stays an empty folder in Ghostex's state, so Files answers every path
/// under `.ghostex/drawings` from this folder instead, confined to it; the folder itself can't be
/// renamed or deleted from Files (an empty inner path is refused like a project's root).
pub fn no_project_drawings_folder(
    project_root: &Path,
    state_dir: &Path,
    home: &Path,
) -> Option<PathBuf> {
    if project_root.file_name() != Some(std::ffi::OsStr::new(NO_PROJECT_FOLDER_NAME)) {
        return None;
    }
    let no_project = state_dir.join(NO_PROJECT_FOLDER_NAME);
    let same = project_root == no_project
        || fs::canonicalize(project_root)
            .ok()
            .zip(fs::canonicalize(&no_project).ok())
            .is_some_and(|(left, right)| left == right);
    same.then(|| home.join(DRAWINGS_RELATIVE_PATH))
}

pub struct SearchMatch {
    /// Relative to the searched root, `/`-separated.
    pub relative_path: String,
    pub is_directory: bool,
}

pub struct SearchOutcome {
    pub matches: Vec<SearchMatch>,
    /// More than `max_matches` paths matched; only the best are returned.
    pub truncated: bool,
    /// The project has more than `max_scanned` files and folders; the rest were not searched.
    pub incomplete: bool,
}

/// One indexed file or folder under a project root, with precomputed lowercase path and depth
/// so keystroke searches filter in memory without allocating per entry.
struct IndexEntry {
    relative_path: String,
    lower_path: String,
    lower_name_start: usize,
    depth: usize,
    is_directory: bool,
}

/// Every file and folder under one root, as last walked.
struct Index {
    built: Instant,
    entries: Vec<IndexEntry>,
    incomplete: bool,
    max_scanned: usize,
    refreshing: AtomicBool,
}

static INDEXES: OnceLock<Mutex<HashMap<PathBuf, Arc<Index>>>> = OnceLock::new();
static BUILD_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
static INDEX_GENERATION: AtomicU64 = AtomicU64::new(0);
/// How long a walk stays fresh before the next search refreshes it in the background.
const INDEX_AGE: Duration = Duration::from_secs(20);
const MAX_INDEXES: usize = 8;

/// Drops every cached walk, so the next search sees a file just created, renamed or deleted.
pub fn invalidate_indexes() {
    INDEX_GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(indexes) = INDEXES.get() {
        indexes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

fn cached_index(root: &Path, max_scanned: usize) -> Option<Arc<Index>> {
    INDEXES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(root)
        .filter(|index| !index.incomplete || index.max_scanned >= max_scanned)
        .cloned()
}

fn store_index(root: &Path, index: Arc<Index>, generation: u64) {
    if INDEX_GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    let mut indexes = INDEXES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if INDEX_GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    if indexes.len() >= MAX_INDEXES && !indexes.contains_key(root) {
        indexes.retain(|_, existing| existing.built.elapsed() < INDEX_AGE);
        if indexes.len() >= MAX_INDEXES {
            indexes.clear();
        }
    }
    indexes.insert(root.to_path_buf(), index);
}

fn build_lock(root: &Path) -> Arc<Mutex<()>> {
    let mut locks = BUILD_LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if locks.len() >= MAX_INDEXES * 2 && !locks.contains_key(root) {
        locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    }
    locks.entry(root.to_path_buf()).or_default().clone()
}

/// CDXC:Docs 2026-09-27 WHY:
/// One walk per root is kept in memory so every keystroke filters it without hitting disk;
/// mutations drop it (`invalidate_indexes`). A walk older than [`INDEX_AGE`] still answers
/// immediately while a background thread replaces it, and concurrent cold searches share one walk
/// per root so typing never stalls for a synchronous rescan.
fn index(root: &Path, max_scanned: usize) -> Arc<Index> {
    if let Some(cached) = cached_index(root, max_scanned) {
        if cached.built.elapsed() >= INDEX_AGE && !cached.refreshing.swap(true, Ordering::SeqCst) {
            let root = root.to_path_buf();
            let generation = INDEX_GENERATION.load(Ordering::SeqCst);
            let cached_for_err = cached.clone();
            let spawned = std::thread::Builder::new()
                .name("ghostex-project-index".into())
                .spawn(move || {
                    let rebuilt = Arc::new(walk(&root, max_scanned));
                    store_index(&root, rebuilt, generation);
                });
            if spawned.is_err() {
                cached_for_err.refreshing.store(false, Ordering::SeqCst);
            }
        }
        return cached;
    }
    let lock = build_lock(root);
    let _building = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = cached_index(root, max_scanned) {
        return cached;
    }
    let generation = INDEX_GENERATION.load(Ordering::SeqCst);
    let built = Arc::new(walk(root, max_scanned));
    store_index(root, built.clone(), generation);
    built
}

/// Walks `root` breadth-first, nearest folders first, leaving out what `is_hidden_entry`,
/// vendored dependency folders (`.dependencies`, `vendor`, `third_party`, ...) and extra
/// cache/build folders hide, and never following a symlinked folder.
fn walk(root: &Path, max_scanned: usize) -> Index {
    let mut entries = Vec::new();
    let mut queue: VecDeque<(PathBuf, String, usize)> =
        VecDeque::from([(root.to_path_buf(), String::new(), 0)]);
    let mut incomplete = false;
    'walk: while let Some((directory, relative_directory, depth)) = queue.pop_front() {
        let Ok(children) = fs::read_dir(&directory) else {
            continue;
        };
        let mut kept: Vec<(String, PathBuf, bool)> = Vec::new();
        for child in children.flatten() {
            let Ok(file_type) = child.file_type() else {
                continue;
            };
            let is_directory = file_type.is_dir();
            let name = child.file_name().to_string_lossy().into_owned();
            if is_hidden_entry(root, &relative_directory, &name, is_directory) {
                continue;
            }
            if is_directory
                && crate::content_search::VENDORED_DIRECTORY_NAMES.contains(&name.as_str())
            {
                continue;
            }
            kept.push((name, child.path(), is_directory));
        }
        kept.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, child_path, is_directory) in kept {
            if entries.len() >= max_scanned {
                incomplete = true;
                break 'walk;
            }
            let relative_path = if relative_directory.is_empty() {
                name
            } else {
                format!("{relative_directory}/{name}")
            };
            if is_directory {
                let child_name = relative_path.rsplit('/').next().unwrap_or(&relative_path);
                if crate::content_search::is_skipped_search_directory(child_name, &relative_path) {
                    continue;
                }
                queue.push_back((child_path, relative_path.clone(), depth + 1));
            }
            let lower_path = relative_path.to_lowercase();
            let lower_name_start = lower_path.rfind('/').map_or(0, |index| index + 1);
            entries.push(IndexEntry {
                relative_path,
                lower_path,
                lower_name_start,
                depth,
                is_directory,
            });
        }
    }
    Index {
        built: Instant::now(),
        entries,
        incomplete,
        max_scanned,
        refreshing: AtomicBool::new(false),
    }
}

/// Every file and folder under `root` whose path contains all of the query's words (case
/// insensitive). Matches on the name sort before matches only on the folder path, then nearer and
/// shorter paths first.
pub fn search(root: &Path, query: &str, max_matches: usize, max_scanned: usize) -> SearchOutcome {
    search_with_extensions(root, query, &[], max_matches, max_scanned)
}

/// [`search`] narrowed to files with one of `extensions` (lowercase, without the dot); an empty
/// list keeps every file and folder. With extensions and no query it lists every such file,
/// sorted by path, which the Files list's type filter draws as a tree.
///
/// CDXC:Docs 2026-10-25 DECISION:
/// User: "make this filter instead of search icon and make that icon a button so i can pick html/markdown/excalidraw/image/video so i can find those files faster". With types picked, the files list shows only those files (folders only where they hold one), and typing still narrows by name within them.
pub fn search_with_extensions(
    root: &Path,
    query: &str,
    extensions: &[String],
    max_matches: usize,
    max_scanned: usize,
) -> SearchOutcome {
    let words: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() && extensions.is_empty() {
        return SearchOutcome {
            matches: Vec::new(),
            truncated: false,
            incomplete: false,
        };
    }
    let lower_extensions: Vec<String> = extensions
        .iter()
        .map(|extension| extension.to_ascii_lowercase())
        .collect();
    let index = index(root, max_scanned);
    let last_word = words.last().map(String::as_str).unwrap_or("");
    let has_extension = |lower_name: &str| {
        lower_name
            .rsplit_once('.')
            .is_some_and(|(stem, extension)| {
                !stem.is_empty() && lower_extensions.iter().any(|wanted| wanted == extension)
            })
    };
    let mut found: Vec<(bool, usize, usize, &IndexEntry)> = index
        .entries
        .iter()
        .filter_map(|entry| {
            let lower_name = &entry.lower_path[entry.lower_name_start..];
            if !lower_extensions.is_empty() && (entry.is_directory || !has_extension(lower_name)) {
                return None;
            }
            if !words
                .iter()
                .all(|word| entry.lower_path.contains(word.as_str()))
            {
                return None;
            }
            Some((
                !lower_name.contains(last_word),
                entry.depth,
                entry.relative_path.len(),
                entry,
            ))
        })
        .collect();
    if words.is_empty() {
        found.sort_by(|a, b| a.3.relative_path.cmp(&b.3.relative_path));
    } else {
        found.sort_by_key(|(misses_name, depth, length, _)| (*misses_name, *depth, *length));
    }
    let truncated = found.len() > max_matches;
    SearchOutcome {
        matches: found
            .into_iter()
            .take(max_matches)
            .map(|(_, _, _, entry)| SearchMatch {
                relative_path: entry.relative_path.clone(),
                is_directory: entry.is_directory,
            })
            .collect(),
        truncated,
        incomplete: index.incomplete,
    }
}
