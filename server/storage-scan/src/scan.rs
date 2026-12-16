//! `scan`: measure a folder with disktree's scanner and send back a cut-down, classified tree.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use disktree_core::classify::{Category, Reclaim};
use disktree_core::insights::{self, Finding as DisktreeFinding, STALE_DAYS};
use disktree_core::scan::{ScanHandle, ScanOptions, ScanUpdate};
use disktree_core::tree::{Node, Tree};
use disktree_scanner::{CachePolicy, Scanner, StorageMode};
use ghostex_gx_protocol::storage_component::{
    Finding, ScanNode, ScanProgress, ScanRequest, ScanResult, VolumeInfo,
};

use crate::output::Output;
use crate::{now_ms, seconds_to_ms};

/// Progress lines at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// How often the scan's channel is drained between progress lines.
const POLL_EVERY: Duration = Duration::from_millis(25);
/// How many "Worth a look" findings come back.
const FINDINGS: usize = 8;

/// The scanner, with its redb cache in `cache_dir` (in memory when that cannot be written).
pub fn open_scanner(cache_dir: &str) -> Result<Scanner, String> {
    let dir = PathBuf::from(cache_dir);
    let mode = if cache_dir.trim().is_empty() {
        StorageMode::InMemory
    } else {
        std::fs::create_dir_all(&dir).map_err(|error| {
            format!("could not make the cache folder {}: {error}", dir.display())
        })?;
        StorageMode::Persistent {
            path: dir.join("scan-cache.redb"),
            strict: false,
        }
    };
    Scanner::new(mode, CachePolicy::default())
        .map_err(|error| format!("could not open the scanner: {error}"))
}

pub fn run(request: &ScanRequest, out: &mut Output) -> Result<ScanResult, String> {
    let started = Instant::now();
    let scanned_at_ms = now_ms();
    let root = existing_dir(&request.root)?;
    let scanner = open_scanner(&request.cache_dir)?;
    let policy = CachePolicy {
        force_refresh: request.fresh,
        ..CachePolicy::default()
    };
    let handle = ScanHandle::spawn_session(&scanner, root.clone(), ScanOptions::default(), policy)
        .map_err(|error| format!("could not start the scan: {error}"))?;

    let tree = wait_for_tree(&handle, started, out)?;
    let walked = handle.progress.snapshot();
    drop(handle);

    let top = tree.root();
    let root_name = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut node = scan_node(top, request.depth, request.max_children as usize);
    node.name = root_name;

    let now_seconds = scanned_at_ms / 1000;
    let worth_a_look = insights::worth_a_look(top, now_seconds, FINDINGS)
        .iter()
        .map(|candidate| Finding {
            path: path_of(&root, top, &candidate.crumbs).display().to_string(),
            bytes: candidate.bytes,
            detail: finding_detail(&candidate.finding),
        })
        .collect();

    Ok(ScanResult {
        root: root.display().to_string(),
        scanned_at_ms,
        elapsed_ms: elapsed_ms(started),
        files: top.files(),
        dirs: u64::from(top.dirs()),
        unreadable: walked.errors,
        volume: volume_of(&root),
        tree: node,
        worth_a_look,
    })
}

fn existing_dir(root: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(root);
    if !path.is_absolute() {
        return Err(format!("{root} is not a full path"));
    }
    let real = path
        .canonicalize()
        .map_err(|error| format!("cannot open {root}: {error}"))?;
    if !real.is_dir() {
        return Err(format!("{root} is not a folder"));
    }
    Ok(real)
}

/// Drain the scan until it has a complete tree: a fresh cache hit, or the finished walk. A stale
/// cached tree is kept only as the answer of last resort, if the walk ends without one.
fn wait_for_tree(handle: &ScanHandle, started: Instant, out: &mut Output) -> Result<Tree, String> {
    let mut stale: Option<Tree> = None;
    let mut last_error: Option<String> = None;
    let mut last_progress = Instant::now();
    loop {
        match handle.poll_update() {
            Some(ScanUpdate::Live { tree }) => return Ok(tree),
            Some(ScanUpdate::Cached { tree, freshness }) => {
                if matches!(freshness, disktree_scanner::Freshness::Fresh { .. }) {
                    return Ok(tree);
                }
                stale = Some(tree);
            }
            Some(ScanUpdate::Error(error)) => last_error = Some(error.to_string()),
            Some(ScanUpdate::Finished) => {
                return stale.ok_or_else(|| {
                    last_error.unwrap_or_else(|| "the scan finished without a result".to_owned())
                });
            }
            Some(ScanUpdate::SubtreeUpdating { .. } | ScanUpdate::SubtreeRefreshed { .. }) => {}
            None => {
                if last_progress.elapsed() >= PROGRESS_EVERY {
                    last_progress = Instant::now();
                    let now = handle.progress.snapshot();
                    out.progress(ScanProgress {
                        files: now.files,
                        dirs: now.dirs,
                        bytes: now.bytes,
                        unreadable: now.errors,
                        path: handle.active_path().map(|path| path.display().to_string()),
                        elapsed_ms: elapsed_ms(started),
                    });
                }
                std::thread::sleep(POLL_EVERY);
            }
        }
    }
}

/// `node` with `depth` levels of children, each folder keeping its `max_children` largest
/// children and folding the rest into `more_bytes`/`more_count`.
fn scan_node(node: Node<'_>, depth: u8, max_children: usize) -> ScanNode {
    let mut out = ScanNode {
        name: node.name().to_owned(),
        bytes: node.bytes(),
        files: node.files(),
        is_dir: node.is_dir(),
        category: category_name(node.category()).map(str::to_owned),
        reclaim: node.reclaim().map(|reason| reclaim_name(reason).to_owned()),
        modified_ms: seconds_to_ms(node.modified()),
        ..ScanNode::default()
    };
    if !node.is_dir() {
        return out;
    }
    // Children come sorted largest first (disktree sorts them for the bytes metric).
    for (index, child) in node.children().enumerate() {
        if depth > 0 && index < max_children {
            out.children.push(scan_node(child, depth - 1, max_children));
        } else {
            out.more_bytes = out.more_bytes.saturating_add(child.bytes());
            out.more_count = out.more_count.saturating_add(1);
        }
    }
    out
}

fn path_of(root: &Path, top: Node<'_>, crumbs: &[usize]) -> PathBuf {
    let mut path = root.to_path_buf();
    let mut node = top;
    for &index in crumbs {
        let Some(child) = node.child(index) else {
            break;
        };
        path.push(child.name());
        node = child;
    }
    path
}

/// disktree's kind of data, as the contract spells it; `Other` is none.
const fn category_name(category: Category) -> Option<&'static str> {
    Some(match category {
        Category::Code => "code",
        Category::AgentScratch => "agentScratch",
        Category::Toolchain => "toolchain",
        Category::Synced => "synced",
        Category::Git => "git",
        Category::Media => "media",
        Category::Documents => "documents",
        Category::Cache => "cache",
        Category::Other => return None,
    })
}

const fn reclaim_name(reason: Reclaim) -> &'static str {
    match reason {
        Reclaim::Regenerable => "cache",
        Reclaim::SyncHistory => "syncHistory",
        Reclaim::PackageStore => "packageStore",
        Reclaim::BuildOutput => "buildOutput",
        Reclaim::Reinstallable => "reinstallable",
        Reclaim::SandboxLayers => "sandboxLayers",
        Reclaim::Snapshots => "snapshots",
        Reclaim::Trash => "trash",
        Reclaim::Temporary => "temporary",
    }
}

/// One short line a person can judge a finding by.
fn finding_detail(finding: &DisktreeFinding) -> String {
    match finding {
        DisktreeFinding::Reclaimable(reason) => match reason {
            Reclaim::Regenerable => "cache · makes again",
            Reclaim::BuildOutput => "build output · makes again",
            Reclaim::Reinstallable => "installed packages · installs again",
            Reclaim::PackageStore => "package store · downloads again",
            Reclaim::SyncHistory => "old versions of synced files",
            Reclaim::SandboxLayers => "container layers · downloads again",
            Reclaim::Snapshots => "sandbox snapshots",
            Reclaim::Trash => "already in the trash",
            Reclaim::Temporary => "temporary files",
        }
        .to_owned(),
        DisktreeFinding::Worktrees { count, oldest_days } => format!(
            "{count} worktree{} · oldest {oldest_days} day{}",
            plural(*count as u64),
            plural(*oldest_days as u64)
        ),
        DisktreeFinding::StaleExperiments { count } => format!(
            "{count} experiment{} untouched for {STALE_DAYS} days",
            plural(*count as u64)
        ),
    }
}

const fn plural(count: u64) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// The volume holding `root`: where it is mounted, its size and what is free now.
pub fn volume_of(root: &Path) -> VolumeInfo {
    let space = disktree_scanner::space_info(root).ok();
    let mount = disktree_core::space::volume_root_for(root)
        .map_or_else(String::new, |mount| mount.display().to_string());
    VolumeInfo {
        mount,
        total_bytes: space.map_or(0, |space| space.total),
        free_bytes: space.map_or(0, |space| space.headline().0),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
