//! One watch per folder tree, shared by every `folder_watch` cache that asks about the tree.
//!
//! CDXC:Git 2026-12-05 WHY:
//! Four caches (the session Git status, the session changes, the project header's numbers and the project Git state, the last two once per counting mode) each started their own watch, so one project with a session in it held up to five FSEvents streams over the same tree, and a session in a subfolder held more over a part of it. On a MacBook whose fseventsd had grown to 54 GB and a full core for 19 days, gxserver held most of the computer's streams (5 Dec read-only check). Every cache now asks this registry for the watch over the tree's top folder (the repository's top, or the folder itself in no repository) with the repository's shared Git folder too, and the watch stops when the last cache lets go of it. A change bumps one count; each cache compares it with the count it saw last, so one cache taking a change never hides it from another. A watch is started and waited for only by the thread that claimed it for its cache (`WatchClaim::start`), never under a cache's lock, and two caches starting the same tree start it once.
//! SEE-ALSO: server/src/platform/folder_watch.rs, server/src/platform/folder_watch_macos.rs.

#[cfg(windows)]
use super::folder_watch::FolderWatch;
#[cfg(target_os = "macos")]
use super::folder_watch_macos::{FolderWatch, SkipProbe};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
    time::Instant,
};

/// What a shared watch is over.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tree {
    /// A repository's top folder and its Git folders: on macOS the changes git never sees are
    /// skipped (`folder_watch_macos::Signal`).
    Repository,
    /// A folder in no repository (macOS), which sees a `git init` in it.
    Folder,
}

/// A watch over one tree, held by every cache entry that asks about it.
pub(super) struct SharedWatch {
    watch: FolderWatch,
    /// Changes seen so far.
    changes: AtomicU64,
    /// One reader of the platform's signal at a time: Windows re-arms a handle as it reads it.
    reading: Mutex<()>,
    /// The tree's top folder, then the Git folders outside it, as real paths (macOS's skip probe).
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) folders: Vec<PathBuf>,
    /// When the watch started (`folder_watch::WATCH_SETTLE`).
    pub(super) started_at: Instant,
}

impl SharedWatch {
    /// The change count, taking what the platform reported since the last look into it.
    fn changes(&self) -> u64 {
        let _reading = self.reading.lock();
        if self.watch.take_changed() {
            self.changes.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            self.changes.load(Ordering::Acquire)
        }
    }

    /// The right to ask git which folders the watch may skip, when it is due (macOS).
    #[cfg(target_os = "macos")]
    pub(super) fn skip_probe(&self) -> Option<SkipProbe> {
        self.watch.skip_probe()
    }
}

/// One cache entry's hold on a shared watch; the watch stops when the last one is dropped.
pub(super) struct Subscription {
    shared: Arc<SharedWatch>,
    /// The change count this holder saw last.
    seen: u64,
    /// Whether the watch was already running when this holder subscribed.
    joined: bool,
}

impl Subscription {
    /// Whether anything changed since this holder subscribed or last asked.
    pub(super) fn take_changed(&mut self) -> bool {
        let now = self.shared.changes();
        let changed = now != self.seen;
        self.seen = now;
        changed
    }

    /// Whether this holder joined a watch that was already running, so subscribing started nothing.
    pub(super) fn joined(&self) -> bool {
        self.joined
    }

    pub(super) fn shared(&self) -> &SharedWatch {
        &self.shared
    }
}

/// The running watch per tree. A slot's own lock is held while its watch starts, so a second
/// start of the same tree waits for the first instead of opening another stream; the map's lock is
/// only held to find the slot.
type Slot = Arc<Mutex<Weak<SharedWatch>>>;

fn slots() -> &'static Mutex<HashMap<(Vec<PathBuf>, Tree), Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<(Vec<PathBuf>, Tree), Slot>>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

/// Holds the watch over `folders` (the tree's top folder first), starting it when none runs.
/// BLOCKING: a start waits on the system's file-event service, and on another thread's start of
/// the same tree; never call it under a cache's lock. `None` when the watch cannot start.
pub(super) fn subscribe(folders: &[PathBuf], tree: Tree) -> Option<Subscription> {
    if folders.is_empty() {
        return None;
    }
    // FSEvents reports real paths, and two spellings of one folder share one watch.
    let folders: Vec<PathBuf> = folders
        .iter()
        .map(|folder| std::fs::canonicalize(folder).unwrap_or_else(|_| folder.clone()))
        .collect();
    let slot = {
        let mut slots = slots().lock().ok()?;
        // A slot nobody holds, whose watch stopped, goes; one whose start is running stays.
        slots.retain(|_, slot| {
            Arc::strong_count(slot) > 1
                || slot
                    .try_lock()
                    .map_or(true, |watch| watch.strong_count() > 0)
        });
        slots.entry((folders.clone(), tree)).or_default().clone()
    };
    let mut running = slot.lock().ok()?;
    let joined = running.upgrade();
    let shared = match joined.clone() {
        Some(shared) => shared,
        None => {
            let shared = Arc::new(SharedWatch {
                watch: start(&folders, tree)?,
                changes: AtomicU64::new(0),
                reading: Mutex::new(()),
                folders,
                started_at: Instant::now(),
            });
            *running = Arc::downgrade(&shared);
            shared
        }
    };
    drop(running);
    let seen = shared.changes();
    Some(Subscription {
        shared,
        seen,
        joined: joined.is_some(),
    })
}

fn start(folders: &[PathBuf], tree: Tree) -> Option<FolderWatch> {
    #[cfg(target_os = "macos")]
    return match tree {
        Tree::Repository => FolderWatch::skipping(folders),
        Tree::Folder => FolderWatch::new(folders),
    };
    #[cfg(windows)]
    {
        let _ = tree;
        FolderWatch::new(folders)
    }
}
