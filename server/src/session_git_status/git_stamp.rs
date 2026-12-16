//! Pure-Rust Git layout, ref resolution, cheap filesystem stat-stamps, and cross-cache
//! worktree facts shared by `session_git_status`, `project_git_state`, and `typed_operations::git`.
//!
//! Avoids spawning `git` subprocesses to discover worktree layout, read `HEAD` / default branch
//! refs, memoize immutable commit-graph queries (`merge-base`, clean committed diffs), or detect
//! whether an idle repository changed since its last poll.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::DefaultBranch;

/// Maximum number of non-build entries inspected during a bounded worktree stat walk.
/// Small repositories (<= this count) receive full file-level coverage in ~0.2 ms; large
/// monorepos hit the cap quickly and rely on git metadata + top-level dirs + known dirty paths
/// plus adaptive backoff.
const MAX_WORKTREE_STAT_ENTRIES: usize = 256;

/// Upper bound on total raw `read_dir` entries scanned across a worktree walk so flat
/// directories with tens of thousands of entries abort before allocating or sorting.
const MAX_WORKTREE_ENUM_ENTRIES: usize = 512;

/// Maximum previously-observed dirty relative paths tracked per worktree for instant edit
/// detection at arbitrary nesting depths.
pub(crate) const MAX_TRACKED_DIRTY_PATHS: usize = 64;

/// How long after an agent turn finishes a worktree stays in the fast re-check tier so finished
/// edits show up immediately in both header stats and Sidebar V2.
const RECENT_TURN_END_WINDOW: Duration = Duration::from_secs(90);

const MAX_FACT_CACHE_ENTRIES: usize = 512;
const MAX_COMMIT_GRAPH_CACHE_ENTRIES: usize = 1024;
const MAX_INVALIDATION_ENTRIES: usize = 2048;

/// Standard build/dependency/cache directory names skipped during the bounded worktree walk so
/// compiler/package-manager writes do not churn stamps on untouched source trees.
const SKIPPED_WALK_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".build",
    "coverage",
    "DerivedData",
    ".gradle",
    ".venv",
    "__pycache__",
    ".zig-cache",
    "zig-out",
    ".vite",
    "storybook-static",
    "tmp",
    "artifacts",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoLayout {
    /// Canonicalized worktree root directory (holding `.git`).
    pub worktree_root: PathBuf,
    /// Canonicalized per-worktree git directory (`.git` or `<common>/worktrees/<name>`).
    pub git_dir: PathBuf,
    /// Canonicalized shared git directory (`commondir`, or `git_dir` for primary checkouts).
    pub common_dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RepoLayoutProbe {
    /// Confirmed standard Git worktree layout supported by the pure-Rust stamp/fast path.
    Found(RepoLayout),
    /// Confirmed non-repository path (either does not exist, or has no `.git` component and no
    /// `.git` entry in any ancestor).
    NotARepo,
    /// Path or repository layout cannot be classified safely without running Git (e.g. `.git`
    /// path component, unreadable/non-standard `.git` entry, or explicit `GIT_DIR` /
    /// `GIT_WORK_TREE` override). Callers should fall back to Git without stamp caching.
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeadInfo {
    /// Checked-out branch name (`None` on detached HEAD).
    pub branch: Option<String>,
    /// Symbolic ref name when on a branch (e.g. `refs/heads/main`).
    pub ref_name: Option<String>,
    /// Resolved commit OID (`None` for an unborn branch with no commits yet).
    pub oid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FastDefaultBranch {
    Resolved(Option<(DefaultBranch, Option<String>)>),
    FallbackToGit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RepoStamp {
    /// Pure-Rust fingerprint of `.git` metadata (`HEAD`, `index`, active ref, `packed-refs`,
    /// `FETCH_HEAD`, `config`, key ref dirs, and upstream ref).
    pub git_meta: u64,
    /// Combined fingerprint of `git_meta`, bounded worktree stat walk, and known dirty paths.
    pub full: u64,
    /// Whether the worktree walk visited every directory entry (no cap hit, no skipped build
    /// directories), giving complete in-place edit coverage without spawning `git`.
    pub walked_all: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct WorktreeTrackedFact {
    pub stamp: u64,
    pub walked_all: bool,
    pub paths_complete: bool,
    pub invalidation_gen: u64,
    pub head_oid: Option<String>,
    pub tracked_clean: bool,
    /// Exact `(additions, deletions, file_count)` from
    /// `git diff --numstat --ignore-submodules=dirty HEAD` run at the worktree root.
    pub head_diff_numstat: Option<(i64, i64, i64)>,
    pub dirty_paths: Vec<String>,
    pub observed_at: Instant,
}

/// Filesystem and invalidation snapshot captured immediately BEFORE a Git read so post-read
/// validation can reject answers overlapped by an external edit or invalidation.
#[derive(Clone, Debug)]
pub(crate) struct PreReadStamp {
    pub stamp: RepoStamp,
    pub invalidation_gen: u64,
    pub watched_paths: Vec<String>,
}

fn path_contains_dot_git_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::Normal(name) if name == ".git"))
}

fn canonical_or_owned(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn read_git_pointer_dir(file: &Path, base: &Path, prefix: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let first_line = text.lines().next()?;
    let raw = if prefix.is_empty() {
        first_line.trim()
    } else {
        first_line.trim().strip_prefix(prefix)?.trim()
    };
    if raw.is_empty() {
        return None;
    }
    let candidate = Path::new(raw);
    let resolved = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base.join(candidate)
    };
    resolved.is_dir().then(|| canonical_or_owned(&resolved))
}

/// Classifies `path` into a standard Git worktree layout (`Found`), a confirmed non-repository
/// (`NotARepo`), or a path/layout that must be left to Git (`Unsupported`).
pub(crate) fn probe_repo_layout(path: &Path) -> RepoLayoutProbe {
    if path.as_os_str().is_empty()
        || std::env::var_os("GIT_DIR").is_some()
        || std::env::var_os("GIT_WORK_TREE").is_some()
    {
        return RepoLayoutProbe::Unsupported;
    }
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return RepoLayoutProbe::NotARepo;
        }
        Err(_) => return RepoLayoutProbe::Unsupported,
    }
    if path_contains_dot_git_component(path) {
        return RepoLayoutProbe::Unsupported;
    }
    let Ok(canonical) = std::fs::canonicalize(path) else {
        return RepoLayoutProbe::Unsupported;
    };
    if path_contains_dot_git_component(&canonical) {
        return RepoLayoutProbe::Unsupported;
    }
    let start = if canonical.is_file() {
        let Some(parent) = canonical.parent() else {
            return RepoLayoutProbe::Unsupported;
        };
        parent
    } else {
        canonical.as_path()
    };
    for dir in start.ancestors() {
        let dot_git = dir.join(".git");
        match std::fs::symlink_metadata(&dot_git) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return RepoLayoutProbe::Unsupported,
            Ok(_) => {}
        }
        if dot_git.is_dir() {
            if !dot_git.join("HEAD").is_file() {
                return RepoLayoutProbe::Unsupported;
            }
            let git_dir = canonical_or_owned(&dot_git);
            return RepoLayoutProbe::Found(RepoLayout {
                worktree_root: dir.to_path_buf(),
                git_dir: git_dir.clone(),
                common_dir: git_dir,
            });
        }
        if dot_git.is_file() {
            let Some(git_dir) = read_git_pointer_dir(&dot_git, dir, "gitdir:") else {
                return RepoLayoutProbe::Unsupported;
            };
            if !git_dir.join("HEAD").is_file() {
                return RepoLayoutProbe::Unsupported;
            }
            let commondir_file = git_dir.join("commondir");
            let common_dir = if commondir_file.is_file() {
                let Some(common) = read_git_pointer_dir(&commondir_file, &git_dir, "") else {
                    return RepoLayoutProbe::Unsupported;
                };
                common
            } else {
                git_dir.clone()
            };
            return RepoLayoutProbe::Found(RepoLayout {
                worktree_root: dir.to_path_buf(),
                git_dir,
                common_dir,
            });
        }
        return RepoLayoutProbe::Unsupported;
    }
    RepoLayoutProbe::NotARepo
}

/// Resolves `(worktree_root, git_dir, common_dir)` by walking ancestors without spawning `git`.
/// Returns `None` if `path` is not a repository or uses a layout left to Git.
pub(crate) fn resolve_repo_layout(path: &Path) -> Option<RepoLayout> {
    match probe_repo_layout(path) {
        RepoLayoutProbe::Found(layout) => Some(layout),
        RepoLayoutProbe::NotARepo | RepoLayoutProbe::Unsupported => None,
    }
}

/// Canonicalized `PathBuf` preserving subdirectory distinction.
pub(crate) fn canonical_path_buf(path: &Path) -> PathBuf {
    canonical_or_owned(path)
}

/// Canonical deduplication key for a repository/worktree path (its canonical `worktree_root` when
/// inside a Git repository, else canonicalized `path`).
pub(crate) fn canonical_worktree_key(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(layout) = resolve_repo_layout(Path::new(trimmed)) {
        return layout.worktree_root.to_string_lossy().into_owned();
    }
    canonical_or_owned(Path::new(trimmed))
        .to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string()
}

/// Canonical path key preserving subdirectory distinction (used for subdir-scoped operations such
/// as `ls-files --others` under `countUntrackedWhenClean`).
pub(crate) fn canonical_path_key(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    canonical_or_owned(Path::new(trimmed))
        .to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string()
}

fn uses_reftable(layout: &RepoLayout) -> bool {
    layout.common_dir.join("reftable").exists() || layout.git_dir.join("reftable").exists()
}

fn is_hex_oid(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_packed_refs(common_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(text) = std::fs::read_to_string(common_dir.join("packed-refs")) else {
        return map;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        if let Some((oid, ref_name)) = line.split_once(' ') {
            let oid = oid.trim();
            let ref_name = ref_name.trim();
            if is_hex_oid(oid) && !ref_name.is_empty() {
                map.insert(ref_name.to_string(), oid.to_string());
            }
        }
    }
    map
}

fn resolve_ref_oid_with_packed(
    layout: &RepoLayout,
    ref_name: &str,
    packed: &mut Option<HashMap<String, String>>,
) -> Option<String> {
    let mut current = ref_name.to_string();
    for _ in 0..4 {
        let loose_text = std::fs::read_to_string(layout.git_dir.join(&current))
            .ok()
            .or_else(|| {
                (layout.common_dir != layout.git_dir)
                    .then(|| std::fs::read_to_string(layout.common_dir.join(&current)).ok())
                    .flatten()
            });
        if let Some(text) = loose_text {
            let line = text.lines().next()?.trim();
            if let Some(target) = line.strip_prefix("ref:") {
                let target = target.trim();
                if target.is_empty() {
                    return None;
                }
                current = target.to_string();
                continue;
            }
            return is_hex_oid(line).then(|| line.to_string());
        }
        let map = packed.get_or_insert_with(|| read_packed_refs(&layout.common_dir));
        return map.get(&current).cloned();
    }
    None
}

/// Reads `HEAD` branch and resolved commit OID directly from `.git` without spawning `git`.
/// Returns `None` when reftable storage is detected or `HEAD` is unreadable.
pub(crate) fn read_head_info(layout: &RepoLayout) -> Option<HeadInfo> {
    if uses_reftable(layout) {
        return None;
    }
    let text = std::fs::read_to_string(layout.git_dir.join("HEAD")).ok()?;
    let line = text.lines().next()?.trim();
    if let Some(target) = line.strip_prefix("ref:") {
        let ref_name = target.trim();
        if ref_name.is_empty() {
            return None;
        }
        let branch = ref_name.strip_prefix("refs/heads/").map(str::to_string);
        let mut packed = None;
        let oid = resolve_ref_oid_with_packed(layout, ref_name, &mut packed);
        return Some(HeadInfo {
            branch,
            ref_name: Some(ref_name.to_string()),
            oid,
        });
    }
    if is_hex_oid(line) {
        return Some(HeadInfo {
            branch: None,
            ref_name: None,
            oid: Some(line.to_string()),
        });
    }
    None
}

/// Resolves the repository's default branch and its OID directly from `.git` loose refs and
/// `packed-refs`, matching `resolve_default_branch` precedence (`origin/HEAD` -> `origin/main` ->
/// `origin/master` -> `main` -> `master`).
pub(crate) fn read_default_branch_fast(layout: &RepoLayout) -> FastDefaultBranch {
    if uses_reftable(layout) {
        return FastDefaultBranch::FallbackToGit;
    }
    let mut packed: Option<HashMap<String, String>> = None;
    let origin_head_text =
        std::fs::read_to_string(layout.common_dir.join("refs/remotes/origin/HEAD"))
            .ok()
            .or_else(|| {
                (layout.common_dir != layout.git_dir)
                    .then(|| {
                        std::fs::read_to_string(layout.git_dir.join("refs/remotes/origin/HEAD"))
                            .ok()
                    })
                    .flatten()
            });
    if let Some(text) = origin_head_text {
        if let Some(target) = text
            .lines()
            .next()
            .and_then(|line| line.trim().strip_prefix("ref:"))
            .map(str::trim)
        {
            if let Some(name) = target
                .strip_prefix("refs/remotes/origin/")
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                let git_ref = format!("refs/remotes/origin/{name}");
                let oid = resolve_ref_oid_with_packed(layout, &git_ref, &mut packed);
                return FastDefaultBranch::Resolved(Some((
                    DefaultBranch {
                        name: name.to_string(),
                        git_ref,
                    },
                    oid,
                )));
            }
        }
    }
    for (name, git_ref) in [
        ("main", "refs/remotes/origin/main"),
        ("master", "refs/remotes/origin/master"),
        ("main", "refs/heads/main"),
        ("master", "refs/heads/master"),
    ] {
        if let Some(oid) = resolve_ref_oid_with_packed(layout, git_ref, &mut packed) {
            return FastDefaultBranch::Resolved(Some((
                DefaultBranch {
                    name: name.to_string(),
                    git_ref: git_ref.to_string(),
                },
                Some(oid),
            )));
        }
    }
    FastDefaultBranch::Resolved(None)
}

fn hash_metadata(hasher: &mut std::collections::hash_map::DefaultHasher, meta: &std::fs::Metadata) {
    true.hash(hasher);
    meta.len().hash(hasher);
    meta.is_dir().hash(hasher);
    meta.is_file().hash(hasher);
    if let Ok(mtime) = meta.modified() {
        if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
            dur.as_secs().hash(hasher);
            dur.subsec_nanos().hash(hasher);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ctime().hash(hasher);
        meta.ctime_nsec().hash(hasher);
        meta.ino().hash(hasher);
    }
}

fn hash_path_meta(hasher: &mut std::collections::hash_map::DefaultHasher, path: &Path) {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => hash_metadata(hasher, &meta),
        Err(_) => false.hash(hasher),
    }
}

/// Computes the cheap `.git` metadata stamp alone (no worktree directory traversal).
pub(crate) fn compute_git_meta_stamp(layout: &RepoLayout) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    layout.worktree_root.hash(&mut hasher);
    layout.git_dir.hash(&mut hasher);

    let head_path = layout.git_dir.join("HEAD");
    hash_path_meta(&mut hasher, &head_path);
    let head_text = std::fs::read_to_string(&head_path).unwrap_or_default();
    head_text.hash(&mut hasher);
    let active_ref = head_text
        .lines()
        .next()
        .and_then(|line| line.trim().strip_prefix("ref:"))
        .map(str::trim);
    let active_branch = active_ref.and_then(|r| r.strip_prefix("refs/heads/"));

    let origin_head_text =
        std::fs::read_to_string(layout.common_dir.join("refs/remotes/origin/HEAD"))
            .ok()
            .or_else(|| {
                (layout.common_dir != layout.git_dir)
                    .then(|| {
                        std::fs::read_to_string(layout.git_dir.join("refs/remotes/origin/HEAD"))
                            .ok()
                    })
                    .flatten()
            });
    origin_head_text.hash(&mut hasher);
    let origin_head_target = origin_head_text.as_deref().and_then(|text| {
        text.lines()
            .next()
            .and_then(|line| line.trim().strip_prefix("ref:"))
            .map(str::trim)
            .filter(|target| !target.is_empty())
    });

    let dirs: Vec<&Path> = if layout.common_dir == layout.git_dir {
        vec![layout.git_dir.as_path()]
    } else {
        vec![layout.git_dir.as_path(), layout.common_dir.as_path()]
    };
    for dir in dirs {
        hash_path_meta(&mut hasher, &dir.join("index"));
        hash_path_meta(&mut hasher, &dir.join("packed-refs"));
        hash_path_meta(&mut hasher, &dir.join("shallow"));
        let reftable_dir = dir.join("reftable");
        if let Ok(meta) = std::fs::symlink_metadata(&reftable_dir) {
            hash_metadata(&mut hasher, &meta);
            let tables_list = reftable_dir.join("tables.list");
            hash_path_meta(&mut hasher, &tables_list);
            if let Ok(tables_text) = std::fs::read_to_string(&tables_list) {
                tables_text.hash(&mut hasher);
            }
        } else {
            false.hash(&mut hasher);
        }
        hash_path_meta(&mut hasher, &dir.join("FETCH_HEAD"));
        hash_path_meta(&mut hasher, &dir.join("MERGE_HEAD"));
        hash_path_meta(&mut hasher, &dir.join("REBASE_HEAD"));
        hash_path_meta(&mut hasher, &dir.join("CHERRY_PICK_HEAD"));
        hash_path_meta(&mut hasher, &dir.join("ORIG_HEAD"));
        hash_path_meta(&mut hasher, &dir.join("config"));
        hash_path_meta(&mut hasher, &dir.join("logs/HEAD"));
        hash_path_meta(&mut hasher, &dir.join("info/exclude"));
        hash_path_meta(&mut hasher, &dir.join("refs/heads"));
        hash_path_meta(&mut hasher, &dir.join("refs/remotes"));
        hash_path_meta(&mut hasher, &dir.join("refs/remotes/origin"));
        hash_path_meta(&mut hasher, &dir.join("refs/remotes/origin/HEAD"));
        hash_path_meta(&mut hasher, &dir.join("refs/remotes/origin/main"));
        hash_path_meta(&mut hasher, &dir.join("refs/remotes/origin/master"));
        hash_path_meta(&mut hasher, &dir.join("refs/heads/main"));
        hash_path_meta(&mut hasher, &dir.join("refs/heads/master"));
        if let Some(target_ref) = origin_head_target {
            hash_path_meta(&mut hasher, &dir.join(target_ref));
        }
        if let Some(ref_name) = active_ref {
            hash_path_meta(&mut hasher, &dir.join(ref_name));
        }
        if let Some(branch) = active_branch {
            hash_path_meta(
                &mut hasher,
                &dir.join(format!("refs/remotes/origin/{branch}")),
            );
        }
    }
    hasher.finish()
}

/// Computes both the `.git` metadata stamp and a bounded worktree stamp (plus known dirty paths).
pub(crate) fn compute_repo_stamp(layout: &RepoLayout, extra_watch_paths: &[String]) -> RepoStamp {
    let git_meta = compute_git_meta_stamp(layout);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    git_meta.hash(&mut hasher);

    hash_path_meta(&mut hasher, &layout.worktree_root);
    hash_path_meta(&mut hasher, &layout.worktree_root.join(".gitignore"));

    // Bounded breadth-first walk of the worktree skipping `.git` and common build directories.
    // Directory enumeration is bounded before collecting or sorting so flat directories with
    // tens of thousands of entries abort immediately without hashing an order-dependent sample.
    let mut queue = VecDeque::new();
    queue.push_back(layout.worktree_root.clone());
    let mut visited = 0usize;
    let mut raw_seen = 0usize;
    let mut walked_all = true;
    while let Some(dir) = queue.pop_front() {
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            walked_all = false;
            continue;
        };
        let remaining = MAX_WORKTREE_STAT_ENTRIES.saturating_sub(visited);
        let mut entries = Vec::new();
        let mut dir_overflowed = false;
        for entry_res in read_dir {
            raw_seen += 1;
            if raw_seen > MAX_WORKTREE_ENUM_ENTRIES {
                walked_all = false;
                dir_overflowed = true;
                break;
            }
            let Ok(entry) = entry_res else {
                walked_all = false;
                continue;
            };
            let file_name = entry.file_name();
            if let Some(name) = file_name.to_str() {
                if name == ".git" {
                    continue;
                }
                if SKIPPED_WALK_DIRS.contains(&name)
                    && entry.file_type().is_ok_and(|kind| kind.is_dir())
                {
                    walked_all = false;
                    continue;
                }
            }
            if entries.len() >= remaining {
                walked_all = false;
                dir_overflowed = true;
                break;
            }
            entries.push(entry);
        }
        if dir_overflowed {
            false.hash(&mut hasher);
            break;
        }
        entries.sort_by_key(|entry| entry.file_name());
        entries.len().hash(&mut hasher);
        for entry in entries {
            visited += 1;
            let file_name = entry.file_name();
            let path = entry.path();
            file_name.hash(&mut hasher);
            match std::fs::symlink_metadata(&path) {
                Ok(meta) => {
                    hash_metadata(&mut hasher, &meta);
                    if meta.is_dir() {
                        queue.push_back(path);
                    }
                }
                Err(_) => false.hash(&mut hasher),
            }
        }
    }

    // Stat known dirty paths (and their immediate parent directories) so edits to already-dirty
    // files at any depth invalidate immediately even on large monorepos.
    let mut seen_parents: HashSet<PathBuf> = HashSet::new();
    for rel in extra_watch_paths.iter().take(MAX_TRACKED_DIRTY_PATHS) {
        let full_path = layout.worktree_root.join(rel);
        rel.hash(&mut hasher);
        hash_path_meta(&mut hasher, &full_path);
        if let Some(parent) = full_path.parent() {
            if parent != layout.worktree_root && seen_parents.insert(parent.to_path_buf()) {
                hash_path_meta(&mut hasher, parent);
            }
        }
    }

    RepoStamp {
        git_meta,
        full: hasher.finish(),
        walked_all,
    }
}

/// Captures a pre-read stamp and invalidation generation using the currently known dirty paths
/// for `layout.worktree_root`.
pub(crate) fn capture_pre_read_stamp(layout: &RepoLayout) -> PreReadStamp {
    let watched_paths = known_dirty_paths(&layout.worktree_root);
    capture_pre_read_stamp_with_paths(layout, watched_paths)
}

/// Captures a pre-read stamp and invalidation generation using an explicit set of watched paths.
pub(crate) fn capture_pre_read_stamp_with_paths(
    layout: &RepoLayout,
    mut watched_paths: Vec<String>,
) -> PreReadStamp {
    watched_paths.sort();
    watched_paths.dedup();
    watched_paths.truncate(MAX_TRACKED_DIRTY_PATHS);
    let invalidation_gen = invalidation_generation(layout);
    let stamp = compute_repo_stamp(layout, &watched_paths);
    PreReadStamp {
        stamp,
        invalidation_gen,
        watched_paths,
    }
}

/// Validates that neither the invalidation generation nor any filesystem state observed in `pre`
/// changed while a Git read ran. Returns `Some((validated_stamp, watched_paths))` safe to pair
/// with the read's answer, or `None` if an edit or invalidation overlapped the read (or an
/// unmonitored deep path became dirty, in which case its path hint is remembered for next time).
pub(crate) fn validate_post_read_stamp(
    layout: &RepoLayout,
    pre: &PreReadStamp,
    new_dirty_paths: Option<Vec<String>>,
) -> Option<(RepoStamp, Vec<String>)> {
    if invalidation_generation(layout) != pre.invalidation_gen {
        return None;
    }
    let post_check = compute_repo_stamp(layout, &pre.watched_paths);
    if post_check != pre.stamp {
        return None;
    }
    let Some(mut next_paths) = new_dirty_paths else {
        return Some((pre.stamp, pre.watched_paths.clone()));
    };
    next_paths.sort();
    next_paths.dedup();
    next_paths.truncate(MAX_TRACKED_DIRTY_PATHS);
    if next_paths == pre.watched_paths {
        return Some((pre.stamp, next_paths));
    }
    let all_covered = pre.stamp.walked_all
        || next_paths
            .iter()
            .all(|path| pre.watched_paths.contains(path));
    if !all_covered {
        remember_dirty_path_hints(&layout.worktree_root, next_paths);
        return None;
    }
    let final_stamp = compute_repo_stamp(layout, &next_paths);
    if invalidation_generation(layout) != pre.invalidation_gen
        || compute_repo_stamp(layout, &pre.watched_paths) != pre.stamp
    {
        return None;
    }
    remember_dirty_path_hints(&layout.worktree_root, next_paths.clone());
    Some((final_stamp, next_paths))
}

// ---------------------------------------------------------------------------
// Cross-cache invalidation, working-session activity, and shared facts
// ---------------------------------------------------------------------------

#[derive(Default)]
struct InvalidationState {
    worktree_gens: HashMap<PathBuf, u64>,
    common_dir_gens: HashMap<PathBuf, u64>,
    recent_turn_ends: HashMap<PathBuf, Instant>,
}

fn invalidation_state() -> &'static Mutex<InvalidationState> {
    static STATE: OnceLock<Mutex<InvalidationState>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

fn next_invalidation_gen() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Current monotonic invalidation generation for `layout` (combines worktree and shared repo).
pub(crate) fn invalidation_generation(layout: &RepoLayout) -> u64 {
    let Ok(state) = invalidation_state().lock() else {
        return 0;
    };
    let wt = state
        .worktree_gens
        .get(&layout.worktree_root)
        .copied()
        .unwrap_or(0);
    let common = state
        .common_dir_gens
        .get(&layout.common_dir)
        .copied()
        .unwrap_or(0);
    wt.max(common)
}

/// Invalidates cached git polling state for an already-resolved repository layout (safe to call
/// even after a worktree move or removal deletes the original directory).
pub(crate) fn invalidate_git_caches_for_layout(layout: &RepoLayout, include_common_dir: bool) {
    let gen = next_invalidation_gen();
    if let Ok(mut state) = invalidation_state().lock() {
        if state.worktree_gens.len() > MAX_INVALIDATION_ENTRIES {
            state.worktree_gens.clear();
        }
        state
            .worktree_gens
            .insert(layout.worktree_root.clone(), gen);
        if include_common_dir {
            if state.common_dir_gens.len() > MAX_INVALIDATION_ENTRIES {
                state.common_dir_gens.clear();
            }
            state.common_dir_gens.insert(layout.common_dir.clone(), gen);
        }
    }
    if let Ok(mut facts) = worktree_facts().lock() {
        facts.remove(&layout.worktree_root);
    }
}

/// Invalidates cached git polling state for `path`'s worktree (and, when `include_common_dir` is
/// true, sibling worktrees sharing the same repository refs).
pub(crate) fn invalidate_git_caches_for_path(path: &str, include_common_dir: bool) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let Some(layout) = resolve_repo_layout(Path::new(trimmed)) else {
        return;
    };
    invalidate_git_caches_for_layout(&layout, include_common_dir);
}

/// Records that an agent turn just finished in `path`, immediately invalidating cached git state
/// and keeping the worktree in the fast re-check window briefly so Sidebar V2 and project headers
/// reflect the turn's edits promptly.
pub(crate) fn note_turn_ended_for_path(path: &str) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let Some(layout) = resolve_repo_layout(Path::new(trimmed)) else {
        return;
    };
    let gen = next_invalidation_gen();
    let now = Instant::now();
    if let Ok(mut state) = invalidation_state().lock() {
        if state.worktree_gens.len() > MAX_INVALIDATION_ENTRIES {
            state.worktree_gens.clear();
        }
        state
            .worktree_gens
            .insert(layout.worktree_root.clone(), gen);
        state
            .recent_turn_ends
            .retain(|_, at| now.duration_since(*at) < RECENT_TURN_END_WINDOW);
        state
            .recent_turn_ends
            .insert(layout.worktree_root.clone(), now);
    }
    if let Ok(mut facts) = worktree_facts().lock() {
        facts.remove(&layout.worktree_root);
    }
}

fn working_worktrees() -> &'static RwLock<HashSet<PathBuf>> {
    static SET: OnceLock<RwLock<HashSet<PathBuf>>> = OnceLock::new();
    SET.get_or_init(Default::default)
}

/// Replaces the set of canonical worktree roots that currently have an actively working session.
pub(crate) fn set_working_worktrees(roots: HashSet<PathBuf>) {
    if let Ok(mut set) = working_worktrees().write() {
        *set = roots;
    }
}

/// Whether `worktree_root` currently has an actively working agent or just finished a turn.
pub(crate) fn repo_has_working_session(worktree_root: &Path) -> bool {
    if working_worktrees()
        .read()
        .is_ok_and(|set| set.contains(worktree_root))
    {
        return true;
    }
    invalidation_state().lock().is_ok_and(|state| {
        state
            .recent_turn_ends
            .get(worktree_root)
            .is_some_and(|at| at.elapsed() < RECENT_TURN_END_WINDOW)
    })
}

fn worktree_facts() -> &'static Mutex<HashMap<PathBuf, WorktreeTrackedFact>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, WorktreeTrackedFact>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn dirty_path_hints() -> &'static Mutex<HashMap<PathBuf, Vec<String>>> {
    static HINTS: OnceLock<Mutex<HashMap<PathBuf, Vec<String>>>> = OnceLock::new();
    HINTS.get_or_init(Default::default)
}

/// Remembers observed dirty relative paths for `worktree_root` so future pre-read stamps monitor
/// already-dirty files at any directory depth even on large repositories.
pub(crate) fn remember_dirty_path_hints(worktree_root: &Path, mut paths: Vec<String>) {
    paths.sort();
    paths.dedup();
    paths.truncate(MAX_TRACKED_DIRTY_PATHS);
    let Ok(mut hints) = dirty_path_hints().lock() else {
        return;
    };
    if paths.is_empty() {
        hints.remove(worktree_root);
        return;
    }
    if hints.len() >= MAX_FACT_CACHE_ENTRIES && !hints.contains_key(worktree_root) {
        hints.clear();
    }
    hints.insert(worktree_root.to_path_buf(), paths);
}

/// Records the latest observed tracked-clean / `diff --numstat HEAD` / dirty-paths facts for a
/// canonical worktree so `project_git_state` and `session_git_status` can reuse them without
/// spawning duplicate `git diff` subprocesses. Only publishes a reusable fact when the pre/post
/// stamp check proves nothing changed during the read AND the stamp covered the entire worktree
/// (`walked_all && paths_complete`).
pub(crate) fn record_worktree_tracked_fact(
    layout: &RepoLayout,
    pre: &PreReadStamp,
    head_oid: Option<String>,
    tracked_clean: bool,
    paths_complete: bool,
    head_diff_numstat: Option<(i64, i64, i64)>,
    dirty_paths: Vec<String>,
) {
    let Some((validated_stamp, validated_paths)) =
        validate_post_read_stamp(layout, pre, Some(dirty_paths))
    else {
        return;
    };
    if !validated_stamp.walked_all || !paths_complete {
        return;
    }
    let Ok(mut cache) = worktree_facts().lock() else {
        return;
    };
    if cache.len() >= MAX_FACT_CACHE_ENTRIES && !cache.contains_key(&layout.worktree_root) {
        let cutoff = Duration::from_secs(10 * 60);
        cache.retain(|_, fact| fact.observed_at.elapsed() < cutoff);
        if cache.len() >= MAX_FACT_CACHE_ENTRIES {
            cache.clear();
        }
    }
    cache.insert(
        layout.worktree_root.clone(),
        WorktreeTrackedFact {
            stamp: validated_stamp.full,
            walked_all: true,
            paths_complete: true,
            invalidation_gen: pre.invalidation_gen,
            head_oid,
            tracked_clean,
            head_diff_numstat,
            dirty_paths: validated_paths,
            observed_at: Instant::now(),
        },
    );
}

/// Looks up a previously recorded tracked fact for `layout`, verifying complete worktree coverage,
/// `invalidation_gen`, freshness (`max_age`), and that the current complete worktree stamp matches.
pub(crate) fn lookup_worktree_tracked_fact(
    layout: &RepoLayout,
    invalidation_gen: u64,
    max_age: Duration,
) -> Option<WorktreeTrackedFact> {
    let fact = worktree_facts()
        .lock()
        .ok()?
        .get(&layout.worktree_root)?
        .clone();
    if !fact.walked_all
        || !fact.paths_complete
        || fact.invalidation_gen != invalidation_gen
        || fact.observed_at.elapsed() >= max_age
    {
        return None;
    }
    let current = compute_repo_stamp(layout, &fact.dirty_paths);
    (current.walked_all && current.full == fact.stamp).then_some(fact)
}

/// Returns previously observed dirty relative paths for `worktree_root` so stamp checks watch
/// already-modified files at any directory depth.
pub(crate) fn known_dirty_paths(worktree_root: &Path) -> Vec<String> {
    dirty_path_hints()
        .lock()
        .ok()
        .and_then(|hints| hints.get(worktree_root).cloned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Immutable commit-graph memoization (`merge-base` and clean `base..HEAD` diff)
// ---------------------------------------------------------------------------

type CommitPairKey = (PathBuf, String, String);

fn is_shallow_repo(common_dir: &Path) -> bool {
    common_dir.join("shallow").exists()
}

fn merge_base_cache() -> &'static Mutex<HashMap<CommitPairKey, String>> {
    static CACHE: OnceLock<Mutex<HashMap<CommitPairKey, String>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(crate) fn cached_merge_base(
    common_dir: &Path,
    default_oid: &str,
    head_oid: &str,
) -> Option<String> {
    if is_shallow_repo(common_dir) {
        return None;
    }
    let key = (
        common_dir.to_path_buf(),
        default_oid.to_string(),
        head_oid.to_string(),
    );
    merge_base_cache().lock().ok()?.get(&key).cloned()
}

pub(crate) fn remember_merge_base(
    common_dir: &Path,
    default_oid: &str,
    head_oid: &str,
    merge_base: String,
) {
    if is_shallow_repo(common_dir) || merge_base.is_empty() {
        return;
    }
    let Ok(mut cache) = merge_base_cache().lock() else {
        return;
    };
    if cache.len() >= MAX_COMMIT_GRAPH_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(
        (
            common_dir.to_path_buf(),
            default_oid.to_string(),
            head_oid.to_string(),
        ),
        merge_base,
    );
}

fn committed_diff_cache() -> &'static Mutex<HashMap<CommitPairKey, (i64, i64)>> {
    static CACHE: OnceLock<Mutex<HashMap<CommitPairKey, (i64, i64)>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(crate) fn cached_committed_diff(
    common_dir: &Path,
    base_oid: &str,
    head_oid: &str,
) -> Option<(i64, i64)> {
    let key = (
        common_dir.to_path_buf(),
        base_oid.to_string(),
        head_oid.to_string(),
    );
    committed_diff_cache().lock().ok()?.get(&key).copied()
}

pub(crate) fn remember_committed_diff(
    common_dir: &Path,
    base_oid: &str,
    head_oid: &str,
    counts: (i64, i64),
) {
    let Ok(mut cache) = committed_diff_cache().lock() else {
        return;
    };
    if cache.len() >= MAX_COMMIT_GRAPH_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(
        (
            common_dir.to_path_buf(),
            base_oid.to_string(),
            head_oid.to_string(),
        ),
        counts,
    );
}
