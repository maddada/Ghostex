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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

/// How long a worktree known to overflow the bounded BFS walk uses the cheap top-level +
/// known-dirty-paths overflow fingerprint before re-checking whether it shrank under the cap.
const OVERFLOW_WORKTREE_RECHECK_TTL: Duration = Duration::from_secs(5 * 60);

/// Minimum age before `PreReadStamp::started_at` required for a newly-discovered dirty path on a
/// partial-walk (`!walked_all`) worktree to be considered quiescent (not edited concurrently with
/// the Git read). Covers 1-second filesystem timestamp granularity with margin.
const NEW_PATH_QUIESCENCE_MARGIN: Duration = Duration::from_secs(2);

/// Maximum lifetime of a shared partial-walk (`!walked_all`) worktree fact, enforced both on
/// lookup and when outer stat-stamp caches store a reused partial answer.
pub(crate) const PARTIAL_WORKTREE_FACT_MAX_AGE: Duration = Duration::from_secs(10);

/// Standard build/dependency/cache directory names skipped during the bounded worktree walk so
/// compiler/package-manager writes do not churn stamps on untouched source trees.
const SKIPPED_WALK_DIRS: &[&str] = &[
    ".git",
    ".dependencies",
    "target",
    "node_modules",
    "vendor",
    "Pods",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".astro",
    ".output",
    ".expo",
    ".turbo",
    ".cache",
    ".parcel-cache",
    ".build",
    ".angular",
    ".dart_tool",
    ".pnpm-store",
    ".yarn",
    "coverage",
    "DerivedData",
    ".gradle",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".nox",
    ".terraform",
    "CMakeFiles",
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
    /// Monotonic pre-read sequence number preventing a delayed older read from replacing a newer
    /// recorded fact.
    pub read_seq: u64,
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
    /// Monotonic sequence assigned when the pre-read stamp is captured so delayed older reads
    /// cannot overwrite newer tracked facts.
    pub read_seq: u64,
    pub watched_paths: Vec<String>,
    /// Wall-clock time captured immediately before the Git read, used to verify newly-discovered
    /// paths on partial-walk worktrees were quiescent before the read started.
    pub started_at: SystemTime,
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

fn overflowed_worktrees() -> &'static Mutex<HashMap<PathBuf, Instant>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn is_recently_overflowed(worktree_root: &Path) -> bool {
    overflowed_worktrees().lock().is_ok_and(|map| {
        map.get(worktree_root)
            .is_some_and(|at| at.elapsed() < OVERFLOW_WORKTREE_RECHECK_TTL)
    })
}

fn mark_worktree_overflowed(worktree_root: &Path) {
    let Ok(mut map) = overflowed_worktrees().lock() else {
        return;
    };
    let now = Instant::now();
    if map.len() >= MAX_FACT_CACHE_ENTRIES && !map.contains_key(worktree_root) {
        map.retain(|_, at| now.duration_since(*at) < OVERFLOW_WORKTREE_RECHECK_TTL);
        if map.len() >= MAX_FACT_CACHE_ENTRIES {
            map.clear();
        }
    }
    map.insert(worktree_root.to_path_buf(), now);
}

fn clear_worktree_overflowed(worktree_root: &Path) {
    if let Ok(mut map) = overflowed_worktrees().lock() {
        map.remove(worktree_root);
    }
}

fn dedup_preserve_order(paths: Vec<String>, limit: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(paths.len().min(limit));
    let mut seen: HashSet<String> = HashSet::new();
    for path in paths {
        if out.len() >= limit {
            break;
        }
        if !path.is_empty() && seen.insert(path.clone()) {
            out.push(path);
        }
    }
    out
}

fn hash_extra_watch_paths(
    hasher: &mut std::collections::hash_map::DefaultHasher,
    layout: &RepoLayout,
    extra_watch_paths: &[String],
) {
    // Stat known dirty paths (and their immediate parent directories) so edits to already-dirty
    // files at any depth invalidate immediately even on large monorepos. Truncate in caller/MRU
    // order first, then sort a temporary copy so the stamp hash stays canonical regardless of MRU
    // permutation.
    let mut canonical: Vec<&str> =
        Vec::with_capacity(extra_watch_paths.len().min(MAX_TRACKED_DIRTY_PATHS));
    let mut seen_paths: HashSet<&str> = HashSet::new();
    for rel in extra_watch_paths {
        if canonical.len() >= MAX_TRACKED_DIRTY_PATHS {
            break;
        }
        if !rel.is_empty() && seen_paths.insert(rel.as_str()) {
            canonical.push(rel.as_str());
        }
    }
    canonical.sort_unstable();
    let mut seen_parents: HashSet<PathBuf> = HashSet::new();
    for rel in canonical {
        let full_path = layout.worktree_root.join(rel);
        rel.hash(hasher);
        hash_path_meta(hasher, &full_path);
        if let Some(parent) = full_path.parent() {
            if parent != layout.worktree_root && seen_parents.insert(parent.to_path_buf()) {
                hash_path_meta(hasher, parent);
            }
        }
    }
}

/// Computes both the `.git` metadata stamp and a bounded worktree stamp (plus known dirty paths).
///
/// Small repositories (<= `MAX_WORKTREE_STAT_ENTRIES` entries) are walked in full. Large
/// repositories that exceed the walk cap fall back to a canonical shallow fingerprint (`git_meta`
/// + root dir + `.gitignore` + sorted top-level entries + `extra_watch_paths`) and remember their
/// overflow status for `OVERFLOW_WORKTREE_RECHECK_TTL` so repeated polls avoid burning hundreds
/// of syscalls walking subdirectories that always overflow — while still producing the exact same
/// deterministic fingerprint on the overflowing pass and every subsequent fast-path pass.
pub(crate) fn compute_repo_stamp(layout: &RepoLayout, extra_watch_paths: &[String]) -> RepoStamp {
    const STAMP_MODE_COMPLETE: u8 = 1;
    const STAMP_MODE_OVERFLOW: u8 = 2;

    let git_meta = compute_git_meta_stamp(layout);
    let mut base_hasher = std::collections::hash_map::DefaultHasher::new();
    git_meta.hash(&mut base_hasher);

    hash_path_meta(&mut base_hasher, &layout.worktree_root);
    hash_path_meta(&mut base_hasher, &layout.worktree_root.join(".gitignore"));

    let mut visited = 0usize;
    let mut raw_seen = 0usize;
    let mut walked_all = true;
    let mut queue = VecDeque::new();

    // Level 0 (the worktree root itself) is always hashed into `base_hasher` when it fits within
    // the enumeration cap so both small and overflowing repos detect top-level additions/removals
    // immediately.
    let mut root_overflowed = false;
    match std::fs::read_dir(&layout.worktree_root) {
        Ok(read_dir) => {
            let mut root_entries = Vec::new();
            for entry_res in read_dir {
                raw_seen += 1;
                if raw_seen > MAX_WORKTREE_ENUM_ENTRIES {
                    walked_all = false;
                    root_overflowed = true;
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
                if root_entries.len() >= MAX_WORKTREE_STAT_ENTRIES {
                    walked_all = false;
                    root_overflowed = true;
                    break;
                }
                root_entries.push(entry);
            }
            if !root_overflowed {
                root_entries.sort_by_key(|entry| entry.file_name());
                root_entries.len().hash(&mut base_hasher);
                for entry in root_entries {
                    visited += 1;
                    let file_name = entry.file_name();
                    let path = entry.path();
                    file_name.hash(&mut base_hasher);
                    match std::fs::symlink_metadata(&path) {
                        Ok(meta) => {
                            hash_metadata(&mut base_hasher, &meta);
                            if meta.is_dir() {
                                queue.push_back(path);
                            }
                        }
                        Err(_) => false.hash(&mut base_hasher),
                    }
                }
            }
        }
        Err(_) => {
            walked_all = false;
        }
    }

    if root_overflowed {
        mark_worktree_overflowed(&layout.worktree_root);
        STAMP_MODE_OVERFLOW.hash(&mut base_hasher);
        hash_extra_watch_paths(&mut base_hasher, layout, extra_watch_paths);
        return RepoStamp {
            git_meta,
            full: base_hasher.finish(),
            walked_all: false,
        };
    }

    // Fast path for worktrees already known to exceed the BFS cap: skip subdirectory traversal
    // completely and emit the exact same canonical overflow fingerprint.
    if !queue.is_empty() && is_recently_overflowed(&layout.worktree_root) {
        STAMP_MODE_OVERFLOW.hash(&mut base_hasher);
        hash_extra_watch_paths(&mut base_hasher, layout, extra_watch_paths);
        return RepoStamp {
            git_meta,
            full: base_hasher.finish(),
            walked_all: false,
        };
    }

    // Bounded breadth-first walk of subdirectories into a cloned hasher so an overflow cleanly
    // falls back to `base_hasher` (matching the fast path bit-for-bit).
    let mut full_hasher = base_hasher.clone();
    let mut overflowed = false;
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
            overflowed = true;
            break;
        }
        entries.sort_by_key(|entry| entry.file_name());
        entries.len().hash(&mut full_hasher);
        for entry in entries {
            visited += 1;
            let file_name = entry.file_name();
            let path = entry.path();
            file_name.hash(&mut full_hasher);
            match std::fs::symlink_metadata(&path) {
                Ok(meta) => {
                    hash_metadata(&mut full_hasher, &meta);
                    if meta.is_dir() {
                        queue.push_back(path);
                    }
                }
                Err(_) => false.hash(&mut full_hasher),
            }
        }
    }

    if overflowed {
        mark_worktree_overflowed(&layout.worktree_root);
        STAMP_MODE_OVERFLOW.hash(&mut base_hasher);
        hash_extra_watch_paths(&mut base_hasher, layout, extra_watch_paths);
        return RepoStamp {
            git_meta,
            full: base_hasher.finish(),
            walked_all: false,
        };
    }

    clear_worktree_overflowed(&layout.worktree_root);
    STAMP_MODE_COMPLETE.hash(&mut full_hasher);
    hash_extra_watch_paths(&mut full_hasher, layout, extra_watch_paths);
    RepoStamp {
        git_meta,
        full: full_hasher.finish(),
        walked_all,
    }
}

/// Captures a pre-read stamp and invalidation generation using the currently known dirty paths
/// for `layout.worktree_root`.
pub(crate) fn capture_pre_read_stamp(layout: &RepoLayout) -> PreReadStamp {
    let watched_paths = known_dirty_paths(&layout.worktree_root);
    capture_pre_read_stamp_with_paths(layout, watched_paths)
}

fn next_read_seq() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Captures a pre-read stamp and invalidation generation using an explicit set of watched paths.
pub(crate) fn capture_pre_read_stamp_with_paths(
    layout: &RepoLayout,
    watched_paths: Vec<String>,
) -> PreReadStamp {
    // Preserve caller/MRU priority before truncating to `MAX_TRACKED_DIRTY_PATHS` so live dirty
    // paths ahead of older hints are never evicted by lexicographical sorting.
    let watched_paths = dedup_preserve_order(watched_paths, MAX_TRACKED_DIRTY_PATHS);
    let read_seq = next_read_seq();
    let started_at = SystemTime::now();
    let invalidation_gen = invalidation_generation(layout);
    let stamp = compute_repo_stamp(layout, &watched_paths);
    PreReadStamp {
        stamp,
        invalidation_gen,
        read_seq,
        watched_paths,
        started_at,
    }
}

fn path_is_directory(layout: &RepoLayout, rel: &str) -> bool {
    std::fs::symlink_metadata(layout.worktree_root.join(rel)).is_ok_and(|meta| meta.is_dir())
}

fn metadata_quiescent_before(meta: &std::fs::Metadata, cutoff: SystemTime) -> bool {
    let Ok(mtime) = meta.modified() else {
        return false;
    };
    if mtime >= cutoff {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(secs) = u64::try_from(meta.ctime()) else {
            return false;
        };
        let Ok(nanos) = u32::try_from(meta.ctime_nsec()) else {
            return false;
        };
        let Some(ctime) = UNIX_EPOCH.checked_add(Duration::new(secs, nanos)) else {
            return false;
        };
        if ctime >= cutoff {
            return false;
        }
    }
    true
}

/// Whether `rel` (or its nearest existing ancestor directory for a deleted path) was last modified
/// strictly before `started_at - NEW_PATH_QUIESCENCE_MARGIN`, proving it did not change while the
/// Git read was in flight.
fn path_quiescent_before(layout: &RepoLayout, rel: &str, started_at: SystemTime) -> bool {
    let Some(cutoff) = started_at.checked_sub(NEW_PATH_QUIESCENCE_MARGIN) else {
        return false;
    };
    let full_path = layout.worktree_root.join(rel);
    match std::fs::symlink_metadata(&full_path) {
        Ok(meta) => !meta.is_dir() && metadata_quiescent_before(&meta, cutoff),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let mut ancestor = full_path.parent();
            while let Some(dir) = ancestor {
                if !dir.starts_with(&layout.worktree_root) {
                    return false;
                }
                match std::fs::symlink_metadata(dir) {
                    Ok(meta) => return metadata_quiescent_before(&meta, cutoff),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        ancestor = dir.parent();
                    }
                    Err(_) => return false,
                }
            }
            false
        }
        Err(_) => false,
    }
}

/// Validates that neither the invalidation generation nor any filesystem state observed in `pre`
/// changed while a Git read ran. Returns `Some((validated_stamp, watched_paths))` safe to pair
/// with the read's answer, or `None` if an edit or invalidation overlapped the read (or an
/// unmonitored deep path was modified concurrently, in which case its path hint is remembered for
/// next time).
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
    let Some(next_paths) = new_dirty_paths else {
        if !pre.stamp.walked_all
            && pre
                .watched_paths
                .iter()
                .any(|path| path_is_directory(layout, path))
        {
            return None;
        }
        return Some((pre.stamp, pre.watched_paths.clone()));
    };
    let next_paths = dedup_preserve_order(next_paths, MAX_TRACKED_DIRTY_PATHS);
    // On partial-walk worktrees, statting a directory entry (such as a submodule gitlink) cannot
    // detect submodule HEAD or nested file changes, so reject directory paths even when already
    // present in `pre.watched_paths` or remembered hints.
    if !pre.stamp.walked_all
        && next_paths
            .iter()
            .any(|path| path_is_directory(layout, path))
    {
        let non_dir_paths: Vec<String> = next_paths
            .into_iter()
            .filter(|path| !path_is_directory(layout, path))
            .collect();
        remember_dirty_path_hints(&layout.worktree_root, non_dir_paths);
        return None;
    }
    let pre_set: HashSet<&str> = pre.watched_paths.iter().map(String::as_str).collect();
    if next_paths.len() == pre.watched_paths.len()
        && next_paths
            .iter()
            .all(|path| pre_set.contains(path.as_str()))
    {
        return Some((pre.stamp, next_paths));
    }
    // Capture `final_stamp` before checking quiescence so any edit that lands between the Git read
    // and `final_stamp` is still rejected by `path_quiescent_before`.
    let final_stamp = compute_repo_stamp(layout, &next_paths);
    let all_covered = pre.stamp.walked_all
        || next_paths.iter().all(|path| {
            pre_set.contains(path.as_str()) || path_quiescent_before(layout, path, pre.started_at)
        });
    if !all_covered {
        remember_dirty_path_hints(&layout.worktree_root, next_paths);
        return None;
    }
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
    if let Ok(mut hints) = dirty_path_hints().lock() {
        hints.remove(&layout.worktree_root);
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

/// Whether an agent works in `worktree_root` right now.
pub(crate) fn repo_has_working_agent(worktree_root: &Path) -> bool {
    working_worktrees()
        .read()
        .is_ok_and(|set| set.contains(worktree_root))
}

/// Whether `worktree_root` currently has an actively working agent or just finished a turn.
pub(crate) fn repo_has_working_session(worktree_root: &Path) -> bool {
    if repo_has_working_agent(worktree_root) {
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
///
/// Merges new paths ahead of previously remembered hints rather than clearing on empty lists:
/// `project_git_state` (`diff HEAD`) reports an empty dirty list on a clean feature branch while
/// `session_git_status` (`diff <merge-base>`) watches the branch's committed files, so clearing on
/// empty would thrash both caches on every poll.
pub(crate) fn remember_dirty_path_hints(worktree_root: &Path, paths: Vec<String>) {
    // Never remember directory entries (submodule gitlinks) as watched dirty-path hints: statting
    // a submodule directory inode does not observe submodule HEAD or nested file changes.
    let fresh: Vec<String> = dedup_preserve_order(paths, MAX_TRACKED_DIRTY_PATHS)
        .into_iter()
        .filter(|rel| {
            !std::fs::symlink_metadata(worktree_root.join(rel)).is_ok_and(|meta| meta.is_dir())
        })
        .collect();
    if fresh.is_empty() {
        return;
    }
    let Ok(mut hints) = dirty_path_hints().lock() else {
        return;
    };
    if hints.len() >= MAX_FACT_CACHE_ENTRIES && !hints.contains_key(worktree_root) {
        hints.clear();
    }
    let mut merged = Vec::with_capacity(MAX_TRACKED_DIRTY_PATHS);
    let mut seen: HashSet<String> = HashSet::new();
    for path in fresh {
        if merged.len() >= MAX_TRACKED_DIRTY_PATHS {
            break;
        }
        if seen.insert(path.clone()) {
            merged.push(path);
        }
    }
    if let Some(existing) = hints.get(worktree_root) {
        for path in existing {
            if merged.len() >= MAX_TRACKED_DIRTY_PATHS {
                break;
            }
            if seen.insert(path.clone()) {
                merged.push(path.clone());
            }
        }
    }
    // Keep MRU order (newest paths first) so old clean hints never evict live dirty paths.
    hints.insert(worktree_root.to_path_buf(), merged);
}

/// Records the latest observed tracked-clean / `diff --numstat HEAD` / dirty-paths facts for a
/// canonical worktree so `project_git_state` and `session_git_status` can reuse them without
/// spawning duplicate `git diff` subprocesses. On macOS/Windows (where OS folder watchers trigger
/// re-reads on deep edits), only complete-walk facts (`walked_all && paths_complete`) are shared;
/// on Linux (stat-stamp gated with adaptive backoff), verified `paths_complete` facts are also
/// shared briefly across caches so large monorepos do not double-spawn `git diff`.
pub(crate) fn record_worktree_tracked_fact(
    layout: &RepoLayout,
    pre: &PreReadStamp,
    head_oid: Option<String>,
    tracked_clean: bool,
    paths_complete: bool,
    head_diff_numstat: Option<(i64, i64, i64)>,
    dirty_paths: Vec<String>,
) {
    let evict_if_not_newer = || {
        if let Ok(mut cache) = worktree_facts().lock() {
            if cache
                .get(&layout.worktree_root)
                .is_some_and(|existing| existing.read_seq <= pre.read_seq)
            {
                cache.remove(&layout.worktree_root);
            }
        }
    };
    let Some((validated_stamp, validated_paths)) =
        validate_post_read_stamp(layout, pre, Some(dirty_paths))
    else {
        evict_if_not_newer();
        return;
    };
    // Reject submodule gitlink / directory paths for all watched paths (including remembered hints)
    // before sharing a fact because statting the gitlink directory misses submodule HEAD moves.
    let has_dir_path = validated_paths
        .iter()
        .any(|path| path_is_directory(layout, path));
    #[cfg(any(windows, target_os = "macos"))]
    let can_share = validated_stamp.walked_all && paths_complete && !has_dir_path;
    #[cfg(not(any(windows, target_os = "macos")))]
    let can_share = paths_complete && !has_dir_path;
    if !can_share {
        evict_if_not_newer();
        return;
    }
    let Ok(mut cache) = worktree_facts().lock() else {
        return;
    };
    // Enforce monotonic read ordering under the lock so a delayed older read can never replace a
    // newer tracked fact.
    if cache
        .get(&layout.worktree_root)
        .is_some_and(|existing| existing.read_seq >= pre.read_seq)
    {
        return;
    }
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
            walked_all: validated_stamp.walked_all,
            paths_complete: true,
            invalidation_gen: pre.invalidation_gen,
            read_seq: pre.read_seq,
            head_oid,
            tracked_clean,
            head_diff_numstat,
            dirty_paths: validated_paths,
            observed_at: Instant::now(),
        },
    );
}

/// Looks up a previously recorded tracked fact for `layout`, verifying `invalidation_gen`,
/// freshness (`max_age`), and that the current worktree stamp matches. On macOS/Windows requires
/// `walked_all`; on Linux allows verified partial-walk facts capped tightly at
/// `PARTIAL_WORKTREE_FACT_MAX_AGE` (10s, even on idle worktrees) so concurrent polls share
/// `diff --numstat` results without waking from long backoff onto a stale clean fact.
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
    #[cfg(any(windows, target_os = "macos"))]
    let require_walked_all = true;
    #[cfg(not(any(windows, target_os = "macos")))]
    let require_walked_all = false;
    if (require_walked_all && !fact.walked_all)
        || !fact.paths_complete
        || fact.invalidation_gen != invalidation_gen
    {
        return None;
    }
    let effective_max_age = if !fact.walked_all {
        max_age.min(PARTIAL_WORKTREE_FACT_MAX_AGE)
    } else {
        max_age
    };
    if fact.observed_at.elapsed() >= effective_max_age {
        return None;
    }
    let current = compute_repo_stamp(layout, &fact.dirty_paths);
    let coverage_ok = !require_walked_all || current.walked_all;
    (coverage_ok && current.full == fact.stamp).then_some(fact)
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
