//! Answers kept until something in a project folder or its Git folders changes (Windows and macOS).
//!
//! CDXC:Git 2026-11-04 WHY:
//! gxserver read the same Git facts again and again whether or not anything had changed: the sidebar's diff stats about once a second and every session's branch and line counts every minute, each read one or more git starts (and, on Windows, Defender scans). Windows signals a change-notification handle on any write, create, rename or delete under a folder, so a reader keeps its last answer per folder until a handle fires. A watch is reset before the reader runs git: what changes during the run, git's own index refresh included, is read again next time. A folder that cannot be watched (a network share, a path in no repository) is read every time. Linux keeps reading every time: a recursive watch there would cost one inotify watch per folder. macOS watches with FSEvents (`folder_watch_macos.rs`, CDXC:Git 2026-11-05).
//! SEE-ALSO: server/src/project_git_state/diff_stats_cache.rs, server/src/session_git_status/commands.rs.

#[cfg(all(target_os = "macos", test))]
use super::folder_watch_macos::FolderWatch;
use super::folder_watch_shared::{subscribe, Subscription, Tree};
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE,
    },
    System::Threading::WaitForSingleObject,
};

/// Folders nobody asked about for this long stop being watched.
const UNUSED_FOR: Duration = Duration::from_secs(10 * 60);

/// Which Git folders, beside the project folder, an answer depends on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitFolders {
    /// HEAD and the index: what a diff against HEAD reads.
    WorkTree,
    /// Those and the repository's shared folder too, whose refs (the default branch, `origin/…`) a comparison with another branch reads.
    WithSharedRefs,
}

/// Last answers per key, each kept while its folders have not changed.
pub(crate) struct ChangeGatedCache<V> {
    entries: Mutex<HashMap<String, Entry<V>>>,
    /// Keys whose watch one thread is starting now (`WatchClaim`).
    starting: Mutex<HashSet<String>>,
    /// Which reads the cache serves, for the watch start log line (`log_watch_start`).
    kind: &'static str,
}

/// The longest a read waits for its folder's watch to start before it reads without keeping its
/// answer (`WatchClaim::start_within`, and `start_watch` in project_git_state/diff_stats_cache.rs).
pub(crate) const MAX_WATCH_START_WAIT: Duration = Duration::from_secs(2);

struct Entry<V> {
    watch: Option<Subscription>,
    /// No watch, and the answer is kept `UNWATCHED_FOR` instead (`too_big_to_watch`).
    timed: bool,
    answer: Option<V>,
    used: Instant,
    /// Which watch this is, so only a read told to read under it keeps its answer (`ReadTicket`).
    serial: u64,
    /// When the watch started (`WATCH_SETTLE`).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    watched_at: Instant,
    /// When the answer was read, for a folder in no repository (`OUTSIDE_REPOSITORY_FOR`) and a
    /// folder too big to watch (`UNWATCHED_FOR`).
    read_at: Option<Instant>,
    outside_repository: bool,
}

/// What a look at the cache found (`ChangeGatedCache::look`).
pub(crate) enum Look<'a, V> {
    /// Nothing changed since this answer was read.
    Kept(V),
    /// Read now; `remember` keeps the answer under this ticket.
    Read(ReadTicket),
    /// No watch yet and this caller starts it (`WatchClaim::start`, which blocks).
    Start(WatchClaim<'a, V>),
    /// Another thread is starting the watch: read now and keep nothing.
    Starting,
}

/// What a blocking caller does next (`ChangeGatedCache::lookup`).
pub(crate) enum Lookup<V> {
    Kept(V),
    /// Read now; with a ticket, `remember` keeps the answer.
    Read(Option<ReadTicket>),
}

/// Given with a `Look::Read`: `remember` keeps an answer only under the watch it was told to read
/// under, never one read while that watch was starting or before it replaced another.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReadTicket(u64);

/// The right to start `key`'s watch, held by one thread at a time; dropping it gives it back.
pub(crate) struct WatchClaim<'a, V> {
    cache: &'a ChangeGatedCache<V>,
    key: String,
    project: PathBuf,
    /// The project the watch is for, when the reader knows it (the log line only).
    project_id: Option<String>,
}

/// How long the answer for a folder in no repository is kept (macOS).
///
/// CDXC:Git 2026-11-05 WHY:
/// A project in no repository answered "not a repository" with two git starts (`diff`, then `rev-parse`) on every header poll, because a folder outside a repository has no Git folders to watch (measured 2026-11-05 on macOS, issues-1027/macos-perf). macOS watches the folder itself, which sees a `git init` in it; a repository created in a folder above it is not seen there, so the answer is also read again after this long.
#[cfg(target_os = "macos")]
const OUTSIDE_REPOSITORY_FOR: Duration = Duration::from_secs(5 * 60);

/// How long a new FSEvents stream may still miss a change (macOS).
///
/// CDXC:Git 2026-11-05 WHY:
/// FSEvents starts a stream asynchronously, so a write in its first moments can go unreported, and the answer read then was kept until something else changed: a checkout's numbers stayed at what they were when Ghostex first looked (seen as `the_default_branch_diffs_its_working_tree_against_head` failing whenever the first read and the write ran a few milliseconds apart). An answer read while the stream is this young is not kept, so the next ask reads again.
#[cfg(target_os = "macos")]
const WATCH_SETTLE: Duration = Duration::from_millis(500);

/// How long the answer for a folder too big to watch is kept before it is read again.
///
/// CDXC:Git 2026-12-05 WHY:
/// A project at the home folder got a watch over everything under it, so every write anywhere in the home folder (caches, browsers, mail) went through fseventsd to gxserver and threw the answer away (5 Dec check of a MacBook whose fseventsd ran at 54 GB). A tree is too big to watch when its top folder is the home folder or a folder above it, repository or not, or (macOS, which watches a folder in no repository) when that folder holds more than `LARGE_FOLDER_ENTRIES` files and folders. Such a tree gets no watch: its answer is kept this long and then read again, so a `git init` or an edit there shows within this long.
const UNWATCHED_FOR: Duration = Duration::from_secs(30);

/// Files and folders (counted at every depth) above which a folder in no repository is not
/// watched (`UNWATCHED_FOR`, macOS).
#[cfg(target_os = "macos")]
const LARGE_FOLDER_ENTRIES: usize = 5_000;

impl<V: Clone + Send + 'static> ChangeGatedCache<V> {
    pub(crate) fn new() -> Self {
        Self::named("unnamed")
    }

    /// A cache whose watch starts are logged as `kind`'s (`log_watch_start`).
    pub(crate) fn named(kind: &'static str) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            starting: Mutex::new(HashSet::new()),
            kind,
        }
    }

    /// `look` for a caller on a blocking thread: a watch this caller is to start is started on a
    /// thread of its own and waited for at most `MAX_WATCH_START_WAIT`.
    ///
    /// CDXC:Git 2026-12-05 WHY:
    /// The session reads (`/api/readSessionWhere`, the session details' changes and the background session Git status) started a missing watch right here and waited for the whole start: on a MacBook short on memory a read sat 11.7 s, and 90 s when the system's file-event service was slow (Mac check of 892d11221). They now wait as long as the project Git reads do; past that the read runs git without keeping its answer, and the start goes on to serve later reads.
    pub(crate) fn lookup(&'static self, key: &str, project: &Path, git: GitFolders) -> Lookup<V> {
        match self.look(key, project, git) {
            Look::Kept(answer) => Lookup::Kept(answer),
            Look::Read(ticket) => Lookup::Read(Some(ticket)),
            Look::Start(claim) => Lookup::Read(claim.start_within(MAX_WATCH_START_WAIT)),
            Look::Starting => Lookup::Read(None),
        }
    }

    /// `look`, except a folder too big to watch (`entry.timed`) is never served from a timed
    /// fallback: callers that must not serve stale diffs (Changes) use this so only a real watch
    /// caches answers.
    pub(crate) fn look_watched(&self, key: &str, project: &Path, git: GitFolders) -> Look<'_, V> {
        let looked = self.look(key, project, git);
        if matches!(looked, Look::Kept(_)) {
            if let Ok(entries) = self.entries.lock() {
                if entries.get(key).is_some_and(|entry| entry.timed) {
                    return Look::Starting;
                }
            }
        }
        looked
    }

    /// Drops cached answers whose key starts with `prefix` (keeping watches running so the next
    /// read can repopulate immediately without waiting for `WATCH_SETTLE`).
    pub(crate) fn invalidate_prefix(&self, prefix: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            for (key, entry) in entries.iter_mut() {
                if key.starts_with(prefix) {
                    entry.answer = None;
                }
            }
        }
    }

    /// The last answer for `key` when nothing under `project` (and `git`'s folders) changed since it was read; otherwise the watch is reset and the caller reads. Without a watch yet, the first caller gets the claim to start it and the others read without keeping anything until it has started.
    ///
    /// CDXC:Git 2026-12-05 WHY:
    /// A look only takes the cache's lock and never waits on the disk or the system's file-event service: starting a watch (folder checks, `canonicalize`, `FSEventStreamStart`, a change handle on Windows) is the claim holder's job (`WatchClaim::start`) and stopping one (`FSEventStreamStop`, a wait on the FSEvents queue) happens on a thread of its own. Both used to run under the lock every project's and session's lookup shares, on gxserver's async threads for the project Git reads: on a MacBook short on memory those reads sat over 70 s right after a start and the async threads waiting on the lock stopped the whole server (its stall watch, 2026-12-05). One thread per key starts a watch, so a slow start is never repeated by every poll, and the starter only fills an empty slot: it never takes a change meant for another caller's read.
    ///
    /// `git` no longer narrows the watch: one watch per tree, shared by every cache, covers the
    /// repository's shared Git folder too (`folder_watch_shared`).
    pub(crate) fn look(&self, key: &str, project: &Path, _git: GitFolders) -> Look<'_, V> {
        let Ok(mut entries) = self.entries.lock() else {
            return Look::Starting;
        };
        let now = Instant::now();
        let expired: Vec<Entry<V>> = entries
            .extract_if(|_, entry| now.duration_since(entry.used) >= UNUSED_FOR)
            .map(|(_, entry)| entry)
            .collect();
        if !expired.is_empty() {
            stop_watches(expired);
        }
        let Some(entry) = entries.get_mut(key) else {
            drop(entries);
            return self.claim(key, project);
        };
        entry.used = entry.used.max(now);
        let Some(watch) = entry.watch.as_mut() else {
            if entry.timed
                && entry
                    .read_at
                    .is_some_and(|read| now.duration_since(read) < UNWATCHED_FOR)
            {
                if let Some(answer) = entry.answer.clone() {
                    return Look::Kept(answer);
                }
            }
            return Look::Read(ReadTicket(entry.serial));
        };
        if watch.take_changed() {
            entry.answer = None;
        }
        // The first probe waits until the stream has settled, like a kept answer (`WATCH_SETTLE`).
        #[cfg(target_os = "macos")]
        if now.duration_since(entry.watched_at) >= WATCH_SETTLE {
            if let Some(probe) = watch.shared().skip_probe() {
                start_skip_probe(probe, &watch.shared().folders);
            }
        }
        #[cfg(target_os = "macos")]
        if entry.outside_repository
            && entry
                .read_at
                .is_none_or(|read| now.duration_since(read) >= OUTSIDE_REPOSITORY_FOR)
        {
            entry.answer = None;
        }
        match entry.answer.clone() {
            Some(answer) => Look::Kept(answer),
            None => Look::Read(ReadTicket(entry.serial)),
        }
    }

    /// The claim to start `key`'s watch, or `Starting` while another thread holds it.
    fn claim(&self, key: &str, project: &Path) -> Look<'_, V> {
        let claimed = self
            .starting
            .lock()
            .is_ok_and(|mut starting| starting.insert(key.to_string()));
        if !claimed {
            return Look::Starting;
        }
        // An entry another starter put in between the two locks makes this claim needless.
        if self
            .entries
            .lock()
            .is_ok_and(|entries| entries.contains_key(key))
        {
            if let Ok(mut starting) = self.starting.lock() {
                starting.remove(key);
            }
            return Look::Starting;
        }
        Look::Start(WatchClaim {
            cache: self,
            key: key.to_string(),
            project: project.to_path_buf(),
            project_id: None,
        })
    }

    /// Whether `key`'s folders were found unwatchable (a network share, a folder in no repository
    /// on Windows), so nothing is kept for it. `false` before the first look.
    pub(crate) fn unwatched(&self, key: &str) -> bool {
        self.entries.lock().is_ok_and(|entries| {
            entries
                .get(key)
                .is_some_and(|entry| entry.watch.is_none() && !entry.timed)
        })
    }

    /// Keeps `answer` for `key`, when its folders are watched by the watch `ticket` was given under.
    pub(crate) fn remember(&self, key: &str, ticket: ReadTicket, answer: V) {
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(key) {
                if entry.serial != ticket.0 {
                    return;
                }
                // `used` is when the caller was told to read (`look`).
                #[cfg(target_os = "macos")]
                if entry.watch.is_some()
                    && entry.used.duration_since(entry.watched_at) < WATCH_SETTLE
                {
                    return;
                }
                if entry.watch.is_some() || entry.timed {
                    entry.answer = Some(answer);
                    if entry.outside_repository || entry.timed {
                        entry.read_at = Some(Instant::now());
                    }
                }
            }
        }
    }
}

impl<V> WatchClaim<'_, V> {
    /// Starts the watch (this blocks) and puts it in the cache, when the slot is still empty. The
    /// ticket is for a read that starts after this returns.
    pub(crate) fn start(self) -> Option<ReadTicket> {
        let began = Instant::now();
        let started = new_entry(&self.project, began);
        // A cache joining a watch another cache already runs started nothing (`folder_watch_shared`).
        if !started.watch.as_ref().is_some_and(Subscription::joined) {
            log_watch_start(
                self.cache.kind,
                self.project_id.as_deref(),
                &self.key,
                started.watch.is_some(),
                began.elapsed(),
            );
        }
        let ticket = ReadTicket(started.serial);
        let unused = {
            let mut entries = self.cache.entries.lock().ok()?;
            match entries.entry(self.key.clone()) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(started);
                    None
                }
                std::collections::hash_map::Entry::Occupied(_) => Some(started),
            }
        };
        match unused {
            Some(unused) => {
                drop(unused);
                None
            }
            None => Some(ticket),
        }
    }
}

impl<V> WatchClaim<'_, V> {
    /// Names the project the watch is for, in its start's log line.
    pub(crate) fn for_project(mut self, project_id: Option<&str>) -> Self {
        self.project_id = project_id.map(str::to_string);
        self
    }
}

impl<V: Send + 'static> WatchClaim<'static, V> {
    /// `start` on a thread of its own, waited for at most `wait`: the ticket, or `None` when it
    /// did not finish in time (it goes on there, holding the claim) or no thread could start.
    pub(crate) fn start_within(self, wait: Duration) -> Option<ReadTicket> {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("folder-watch-start".to_string())
            .spawn(move || {
                let _ = sender.send(self.start());
            })
            .ok()?;
        receiver.recv_timeout(wait).ok().flatten()
    }
}

/// One line per watch start: which reads, the project when known (else a short hash of the
/// folder, as logs carry no paths), how long it took and whether it outran `MAX_WATCH_START_WAIT`,
/// so the read that waited for it gave up. A start that outran it is a warning, kept whatever the
/// diagnostics switches say; the others are written while Server requests logging is on.
fn log_watch_start(kind: &str, project_id: Option<&str>, key: &str, watched: bool, took: Duration) {
    use crate::logging::{DiagnosticLogScenario, GxserverLogInput, GxserverLogger, LogLevel};
    use std::hash::{Hash, Hasher};
    static LOGGER: std::sync::OnceLock<GxserverLogger> = std::sync::OnceLock::new();
    let logger = LOGGER.get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.split('\n').next().unwrap_or(key).hash(&mut hasher);
    let timed_out = took >= MAX_WATCH_START_WAIT;
    let input = GxserverLogInput {
        level: if timed_out {
            LogLevel::Warn
        } else {
            LogLevel::Info
        },
        event: "folderWatch.start".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: Some(took.as_millis()),
        error: None,
        details: Some(serde_json::json!({
            "cache": kind,
            "projectId": project_id,
            "folder": format!("{:08x}", hasher.finish() as u32),
            "watched": watched,
            "timedOut": timed_out,
        })),
    };
    let _ = if timed_out {
        logger.log(input)
    } else {
        logger.log_routine(DiagnosticLogScenario::FolderWatchStarts, input)
    };
}

impl<V> Drop for WatchClaim<'_, V> {
    fn drop(&mut self) {
        if let Ok(mut starting) = self.cache.starting.lock() {
            starting.remove(&self.key);
        }
    }
}

/// Stops `expired`'s watches on a thread of their own: a stop waits on the system's file-event
/// service (`FolderWatch`'s `Drop`), which a caller of `look` must never wait on.
fn stop_watches<V: Send + 'static>(expired: Vec<Entry<V>>) {
    // Without a thread the closure, and the watches with it, drop here instead.
    let _ = std::thread::Builder::new()
        .name("folder-watch-stop".to_string())
        .spawn(move || drop(expired));
}

/// A new entry for `project`, holding the shared watch over its tree (`WatchClaim::start` calls
/// this off the cache's lock).
fn new_entry<V>(project: &Path, now: Instant) -> Entry<V> {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut entry = Entry {
        watch: None,
        timed: false,
        answer: None,
        used: now,
        serial,
        watched_at: now,
        read_at: None,
        outside_repository: false,
    };
    let top = tree_top(project);
    // The shared Git folder too, so every cache asking about this tree holds the same watch.
    let folders = watched_folders(&top, GitFolders::WithSharedRefs);
    let in_repository = !folders.is_empty();
    // macOS watches a folder in no repository too (`OUTSIDE_REPOSITORY_FOR`).
    #[cfg(target_os = "macos")]
    let outside_repository = !in_repository && top.is_dir();
    #[cfg(not(target_os = "macos"))]
    let outside_repository = false;
    if !in_repository && !outside_repository {
        return entry;
    }
    if too_big_to_watch(&top, in_repository) {
        entry.timed = true;
        return entry;
    }
    // macOS skips the changes git never sees in a repository (`folder_watch_macos::Signal`), once
    // a probe off the cache's lock names them (`start_skip_probe`).
    entry.watch = if in_repository {
        subscribe(&folders, Tree::Repository)
    } else {
        subscribe(&[top], Tree::Folder)
    };
    if let Some(watch) = &entry.watch {
        // When the shared stream started, for `WATCH_SETTLE`: a stream another cache started
        // earlier has settled already.
        entry.watched_at = watch.shared().started_at;
        entry.outside_repository = outside_repository;
    }
    entry
}

/// The top of the tree `project` is in: the folder holding its repository's `.git` (a folder, or
/// a linked worktree's or submodule's `.git` file), or `project` itself in no repository. A
/// session in a subfolder shares its repository's watch, which also sees the changes beside its
/// folder that its Git answers count.
fn tree_top(project: &Path) -> PathBuf {
    project
        .ancestors()
        .find(|directory| directory.join(".git").exists())
        .unwrap_or(project)
        .to_path_buf()
}

/// Whether the tree under `top` is too big to watch (`UNWATCHED_FOR`).
fn too_big_to_watch(top: &Path, in_repository: bool) -> bool {
    let real =
        |folder: &Path| std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let home = ghostex_paths::user_home_dir();
    if home.is_absolute() && real(&home).starts_with(real(top)) {
        return true;
    }
    #[cfg(target_os = "macos")]
    if !in_repository {
        return holds_more_than(top, LARGE_FOLDER_ENTRIES);
    }
    let _ = in_repository;
    false
}

/// Whether `folder` holds more than `limit` files and folders at every depth, counted breadth
/// first without following links and stopping at `limit + 1`.
#[cfg(target_os = "macos")]
fn holds_more_than(folder: &Path, limit: usize) -> bool {
    let mut count = 0usize;
    let mut folders = std::collections::VecDeque::from([folder.to_path_buf()]);
    while let Some(next) = folders.pop_front() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            count += 1;
            if count > limit {
                return true;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push_back(entry.path());
            }
        }
    }
    false
}

/// Change-notification handles on the folders one tree's answers depend on.
#[cfg(windows)]
pub(super) struct FolderWatch(Vec<HANDLE>);

// SAFETY: change-notification handles are kernel handles, usable from any thread; a watch is started and closed by one owner at a time (its starter, then the last holder of its shared watch), and read by one thread at a time (`folder_watch_shared::SharedWatch`'s `reading` lock).
#[cfg(windows)]
unsafe impl Send for FolderWatch {}
#[cfg(windows)]
unsafe impl Sync for FolderWatch {}

#[cfg(windows)]
impl FolderWatch {
    /// Watches every folder with its subfolders, or `None` when there are none or any one cannot be watched.
    pub(super) fn new(folders: &[PathBuf]) -> Option<Self> {
        if folders.is_empty() {
            return None;
        }
        let mut watch = FolderWatch(Vec::new());
        for folder in folders {
            let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: `wide` is NUL-terminated.
            let handle = unsafe {
                FindFirstChangeNotificationW(
                    wide.as_ptr(),
                    1,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_SIZE
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return None;
            }
            watch.0.push(handle);
        }
        Some(watch)
    }

    /// Whether anything changed since the watch started or since the last call, re-arming the handles that fired.
    pub(super) fn take_changed(&self) -> bool {
        let mut changed = false;
        for &handle in &self.0 {
            // SAFETY: `handle` is a live change-notification handle owned by this watch.
            if unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0 {
                changed = true;
                unsafe { FindNextChangeNotification(handle) };
            }
        }
        changed
    }
}

#[cfg(windows)]
impl Drop for FolderWatch {
    fn drop(&mut self) {
        for &handle in &self.0 {
            // SAFETY: each handle came from FindFirstChangeNotificationW and is closed once.
            unsafe { FindCloseChangeNotification(handle) };
        }
    }
}

/// The project folder plus the Git folders outside it that `git` asks for: a linked worktree's `.git` file names its folder under the main repository, whose `commondir` names the shared one, and a project inside a repository has the repository's `.git` above it. Empty when the project is in no repository, so nothing is kept.
fn watched_folders(project: &Path, git: GitFolders) -> Vec<PathBuf> {
    for directory in project.ancestors() {
        let dot_git = directory.join(".git");
        if dot_git.is_dir() {
            return if directory == project {
                vec![project.to_path_buf()]
            } else {
                vec![project.to_path_buf(), dot_git]
            };
        }
        if dot_git.is_file() {
            let Some(git_dir) = named_folder(&dot_git, directory, "gitdir:") else {
                return Vec::new();
            };
            let mut folders = vec![project.to_path_buf(), git_dir.clone()];
            if git == GitFolders::WithSharedRefs {
                let commondir_file = git_dir.join("commondir");
                if commondir_file.exists() {
                    match named_folder(&commondir_file, &git_dir, "") {
                        Some(common) if !folders.iter().any(|folder| folder == &common) => {
                            folders.push(common)
                        }
                        Some(_) => {}
                        None => return Vec::new(),
                    }
                }
            }
            return folders;
        }
    }
    Vec::new()
}

/// Folders builds and package managers write into, asked about even before they exist.
#[cfg(target_os = "macos")]
const BUILD_FOLDERS: &[&str] = &[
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
];

/// Asks git which folders `probe`'s watch over `folders` (its tree's top folder first) may skip,
/// on a thread of its own: the cache's lock is never held while git runs, and a project whose git
/// hangs holds up only its own probe.
#[cfg(target_os = "macos")]
fn start_skip_probe(probe: super::folder_watch_macos::SkipProbe, folders: &[PathBuf]) {
    let folders = folders.to_vec();
    let spawned = std::thread::Builder::new()
        .name("git-skip-probe".to_string())
        .spawn(move || {
            let Some(project) = folders.first() else {
                return probe.unanswered();
            };
            match git_ignored_folders(project, &folders) {
                Some(ignored) => probe.install(ignored),
                None => probe.unanswered(),
            }
        });
    // No thread: nothing is skipped, and the next look tries again.
    drop(spawned);
}

/// The real paths of `project`'s top-level folders (and `BUILD_FOLDERS`) that git ignores, that
/// hold no tracked file and that hold none of `watched` (its Git folders): nothing written in them
/// changes a Git answer. `BUILD_FOLDERS` come first, in that order, as the likeliest to be big:
/// only the first few are left out of the stream itself (`folder_watch_macos::MAX_EXCLUDED`).
/// `None` when git did not answer (the probe is retried after a pause).
#[cfg(target_os = "macos")]
fn git_ignored_folders(project: &Path, watched: &[PathBuf]) -> Option<Vec<PathBuf>> {
    use crate::session_git_status::{run_git_probe_command, run_git_probe_command_with_status};
    let cwd = project.to_str()?;
    let mut names: std::collections::BTreeSet<String> =
        BUILD_FOLDERS.iter().map(|name| name.to_string()).collect();
    if let Ok(entries) = std::fs::read_dir(project) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if let Some(name) = entry.file_name().to_str().filter(|name| *name != ".git") {
                names.insert(name.to_string());
            }
        }
    }
    // A folder that is a link is left out: git refuses a path through a link (exit 128), which
    // would cost the whole answer, and FSEvents reports writes there under the link's target,
    // outside this watch.
    names.retain(|name| {
        !std::fs::symlink_metadata(project.join(name))
            .is_ok_and(|meta| meta.file_type().is_symlink())
    });
    // One name per line (`-z` needs `--stdin`); a name git quotes simply never matches an event.
    let mut args = vec!["check-ignore".to_string(), "--".to_string()];
    args.extend(names.iter().map(|name| format!("{name}/")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // Exits 1 when nothing is ignored (an answer: skip nothing), 128 when it failed (no answer).
    let ignored = match run_git_probe_command_with_status(cwd, &args)? {
        (0, ignored) => ignored,
        (1, _) => return Some(Vec::new()),
        _ => return None,
    };
    let mut ignored: Vec<&str> = ignored
        .lines()
        .map(|name| name.trim_end_matches('/'))
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .collect();
    ignored.sort_by_key(|name| {
        BUILD_FOLDERS
            .iter()
            .position(|build| build == name)
            .unwrap_or(BUILD_FOLDERS.len())
    });
    if ignored.is_empty() {
        return Some(Vec::new());
    }
    // A folder holding a tracked file (added with `git add -f`) shows its changes in git.
    let mut args = vec!["ls-files", "-z", "--"];
    args.extend(ignored.iter().copied());
    let tracked = run_git_probe_command(cwd, &args)?;
    // macOS folders ignore case, so `Target` holding a tracked file keeps `target` too.
    let tracked: std::collections::HashSet<String> = tracked
        .split('\0')
        .filter_map(|path| path.split('/').next())
        .filter(|name| !name.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let root = std::fs::canonicalize(project).ok()?;
    let watched: Vec<PathBuf> = watched
        .iter()
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .collect();
    Some(
        ignored
            .into_iter()
            .filter(|name| !tracked.contains(&name.to_ascii_lowercase()))
            .map(|name| root.join(name))
            // A linked worktree's Git folder can sit inside an ignored folder; its writes count.
            .filter(|folder| {
                !watched
                    .iter()
                    .any(|git| git != &root && git.starts_with(folder))
            })
            .collect(),
    )
}

/// The folder a one-line Git pointer file names after `prefix`, resolved against `base` when relative.
fn named_folder(file: &Path, base: &Path, prefix: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let named = PathBuf::from(text.lines().next()?.strip_prefix(prefix)?.trim());
    let folder = if named.is_absolute() {
        named
    } else {
        base.join(named)
    };
    folder.is_dir().then_some(folder)
}

/// Resolves `(git_dir, optional_commondir)` for a repository folder without spawning `git`.
pub(crate) fn resolve_git_dirs(repo: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    for directory in repo.ancestors() {
        let dot_git = directory.join(".git");
        if dot_git.is_dir() {
            return Some((dot_git, None));
        }
        if dot_git.is_file() {
            let git_dir = named_folder(&dot_git, directory, "gitdir:")?;
            let commondir_file = git_dir.join("commondir");
            let commondir = if commondir_file.exists() {
                Some(named_folder(&commondir_file, &git_dir, "")?)
            } else {
                None
            };
            return Some((git_dir, commondir));
        }
    }
    None
}

/// Whether every repository working tree in `repos` lives inside `root` (canonicalized), so a
/// single recursive watch on `root` sees working-tree writes in all of them.
pub(crate) fn all_worktrees_under(root: &Path, repos: &[&Path]) -> bool {
    let Ok(real_root) = std::fs::canonicalize(root) else {
        return false;
    };
    repos.iter().all(|repo| {
        std::fs::canonicalize(repo).is_ok_and(|real_repo| real_repo.starts_with(&real_root))
    })
}

fn hash_file_meta(hasher: &mut std::collections::hash_map::DefaultHasher, path: &Path) {
    use std::hash::Hash;
    match std::fs::metadata(path) {
        Ok(meta) => {
            true.hash(hasher);
            meta.len().hash(hasher);
            if let Ok(mtime) = meta.modified() {
                if let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH) {
                    dur.as_secs().hash(hasher);
                    dur.subsec_nanos().hash(hasher);
                }
            }
        }
        Err(_) => {
            false.hash(hasher);
        }
    }
}

/// Walks a small `refs/` subtree (up to `budget` entries) and hashes every file's path + metadata.
/// Returns `false` if the tree exceeds `budget`, signalling the caller not to trust the stamp alone.
fn hash_refs_tree(
    hasher: &mut std::collections::hash_map::DefaultHasher,
    dir: &Path,
    budget: &mut usize,
) -> bool {
    use std::hash::Hash;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|entry| entry.file_name());
    for entry in items {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let path = entry.path();
        entry.file_name().hash(hasher);
        let Ok(file_type) = entry.file_type() else {
            return false;
        };
        if file_type.is_dir() {
            if !hash_refs_tree(hasher, &path, budget) {
                return false;
            }
        } else {
            hash_file_meta(hasher, &path);
        }
    }
    true
}

/// Fast pure-Rust fingerprint of Git metadata (`HEAD`, active ref, `index`, `packed-refs`,
/// `FETCH_HEAD`, `config`, and refs) across one or more repositories.
///
/// Catches commits, checkouts, staging, fetches, and remote edits immediately (even before a
/// folder watch's batch latency expires, and for submodule/worktree Git dirs outside `watched_root`).
/// Returns `None` if an external Git dir has too many loose refs to stat cheaply, telling the
/// caller not to assume unchanged.
pub(crate) fn git_meta_stamp(repos: &[&Path], watched_root: Option<&Path>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let real_watched_root = watched_root.and_then(|root| std::fs::canonicalize(root).ok());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut external_ref_budget: usize = 256;
    for repo in repos {
        repo.hash(&mut hasher);
        let Some((git_dir, commondir)) = resolve_git_dirs(repo) else {
            false.hash(&mut hasher);
            continue;
        };
        true.hash(&mut hasher);
        let head_path = git_dir.join("HEAD");
        hash_file_meta(&mut hasher, &head_path);
        let head_text = std::fs::read_to_string(&head_path).unwrap_or_default();
        head_text.hash(&mut hasher);
        let active_ref = head_text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("ref:"))
            .map(str::trim);

        for dir in std::iter::once(&git_dir).chain(commondir.as_ref()) {
            hash_file_meta(&mut hasher, &dir.join("index"));
            hash_file_meta(&mut hasher, &dir.join("packed-refs"));
            hash_file_meta(&mut hasher, &dir.join("FETCH_HEAD"));
            hash_file_meta(&mut hasher, &dir.join("config"));
            hash_file_meta(&mut hasher, &dir.join("refs/heads"));
            hash_file_meta(&mut hasher, &dir.join("refs/remotes"));
            hash_file_meta(&mut hasher, &dir.join("refs/remotes/origin"));
            hash_file_meta(&mut hasher, &dir.join("refs/remotes/origin/HEAD"));
            if let Some(ref_name) = active_ref {
                hash_file_meta(&mut hasher, &dir.join(ref_name));
            }
            // If this Git dir sits outside the watched root, walk its loose heads/remotes refs
            // so in-place ref overwrites (e.g. `git fetch` in an external worktree/submodule)
            // never go unseen.
            let covered_by_watch = real_watched_root.as_ref().is_some_and(|root| {
                std::fs::canonicalize(dir).is_ok_and(|real_dir| real_dir.starts_with(root))
            });
            if !covered_by_watch {
                if !hash_refs_tree(
                    &mut hasher,
                    &dir.join("refs/heads"),
                    &mut external_ref_budget,
                ) || !hash_refs_tree(
                    &mut hasher,
                    &dir.join("refs/remotes"),
                    &mut external_ref_budget,
                ) {
                    return None;
                }
            }
        }
    }
    Some(hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static TICKETS: std::cell::RefCell<HashMap<String, ReadTicket>> = Default::default();
    }

    /// The tests' view of a look: the kept answer, or `None` with the read's ticket noted for `remember`.
    trait Unchanged<V> {
        fn unchanged(&self, key: &str, project: &Path, git: GitFolders) -> Option<V>;
    }

    impl<V: Clone + Send + 'static> Unchanged<V> for ChangeGatedCache<V> {
        fn unchanged(&self, key: &str, project: &Path, git: GitFolders) -> Option<V> {
            let looked = match self.look(key, project, git) {
                Look::Kept(answer) => Lookup::Kept(answer),
                Look::Read(ticket) => Lookup::Read(Some(ticket)),
                Look::Start(claim) => Lookup::Read(claim.start()),
                Look::Starting => Lookup::Read(None),
            };
            match looked {
                Lookup::Kept(answer) => Some(answer),
                Lookup::Read(ticket) => {
                    if let Some(ticket) = ticket {
                        TICKETS
                            .with(|tickets| tickets.borrow_mut().insert(key.to_string(), ticket));
                    }
                    None
                }
            }
        }
    }

    fn remember<V: Clone + Send + 'static>(cache: &ChangeGatedCache<V>, key: &str, answer: V) {
        if let Some(ticket) = TICKETS.with(|tickets| tickets.borrow().get(key).copied()) {
            cache.remember(key, ticket, answer);
        }
    }

    /// Whether the watch reports a change within two seconds: Windows signals at once, FSEvents
    /// after its latency.
    fn fires(watch: &FolderWatch) -> bool {
        (0..100).any(|_| {
            if watch.take_changed() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
            false
        })
    }

    #[test]
    fn a_change_under_the_folder_fires_and_rearms() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join(".git")).unwrap();
        let watch = FolderWatch::new(&watched_folders(temp.path(), GitFolders::WorkTree)).unwrap();
        assert!(!watch.take_changed());
        std::fs::create_dir(temp.path().join("src")).unwrap();
        std::fs::write(temp.path().join("src").join("main.rs"), "fn main() {}").unwrap();
        assert!(fires(&watch));
        // Windows reports a burst of changes as it delivers them, FSEvents in batches a latency
        // apart; once they are all taken the watch stays quiet until the next one.
        let quiet = (0..20).any(|_| {
            std::thread::sleep(Duration::from_millis(300));
            !watch.take_changed()
        });
        assert!(quiet);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!watch.take_changed());
        std::fs::write(temp.path().join("src").join("main.rs"), "fn main() { }").unwrap();
        assert!(fires(&watch));
    }

    #[test]
    fn a_linked_worktree_watches_its_git_folder_and_on_request_the_shared_one() {
        let temp = tempfile::tempdir().unwrap();
        let common = temp.path().join("main").join(".git");
        let git_dir = common.join("worktrees").join("w");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::write(git_dir.join("commondir"), "../..\n").unwrap();
        let worktree = temp.path().join("w");
        std::fs::create_dir(&worktree).unwrap();
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        )
        .unwrap();
        assert_eq!(
            watched_folders(&worktree, GitFolders::WorkTree),
            vec![worktree.clone(), git_dir.clone()]
        );
        let shared = watched_folders(&worktree, GitFolders::WithSharedRefs);
        assert_eq!(shared.len(), 3);
        assert_eq!(
            std::fs::canonicalize(&shared[2]).unwrap(),
            std::fs::canonicalize(&common).unwrap()
        );
        let watch = FolderWatch::new(&watched_folders(&worktree, GitFolders::WorkTree)).unwrap();
        assert!(!watch.take_changed());
        std::fs::write(git_dir.join("index"), "changed").unwrap();
        assert!(fires(&watch));
    }

    /// Waits out a new macOS stream's `WATCH_SETTLE` and asks again, so the next answer is kept.
    fn settle(cache: &ChangeGatedCache<i32>, key: &str, folder: &Path) {
        #[cfg(target_os = "macos")]
        {
            std::thread::sleep(WATCH_SETTLE);
            assert_eq!(cache.unchanged(key, folder, GitFolders::WorkTree), None);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (cache, key, folder);
    }

    /// A write in a new stream's first moments can go unreported, so what was read then is read
    /// again, and the first answer read once the stream settled is kept.
    #[test]
    #[cfg(target_os = "macos")]
    fn an_answer_read_while_the_stream_starts_is_read_again() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cache = ChangeGatedCache::new();
        assert_eq!(cache.unchanged("r", &repo, GitFolders::WorkTree), None);
        remember(&cache, "r", 1);
        assert_eq!(cache.unchanged("r", &repo, GitFolders::WorkTree), None);
        std::thread::sleep(WATCH_SETTLE);
        assert_eq!(cache.unchanged("r", &repo, GitFolders::WorkTree), None);
        remember(&cache, "r", 2);
        assert_eq!(cache.unchanged("r", &repo, GitFolders::WorkTree), Some(2));
    }

    #[test]
    fn answers_are_kept_until_the_folder_changes_and_never_outside_a_repository() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let cache = ChangeGatedCache::new();
        assert_eq!(cache.unchanged("r", &repo, GitFolders::WorkTree), None);
        settle(&cache, "r", &repo);
        remember(&cache, "r", 7);
        assert_eq!(cache.unchanged("r", &repo, GitFolders::WorkTree), Some(7));
        std::fs::write(repo.join("file.txt"), "x").unwrap();
        let dropped = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            cache.unchanged("r", &repo, GitFolders::WorkTree).is_none()
        });
        assert!(dropped);

        let plain = temp.path().join("plain");
        std::fs::create_dir(&plain).unwrap();
        if watched_folders(&plain, GitFolders::WorkTree).is_empty() {
            assert_eq!(cache.unchanged("p", &plain, GitFolders::WorkTree), None);
            settle(&cache, "p", &plain);
            remember(&cache, "p", 1);
            // Windows reads a folder in no repository every time; macOS watches the folder itself.
            #[cfg(windows)]
            assert_eq!(cache.unchanged("p", &plain, GitFolders::WorkTree), None);
            #[cfg(target_os = "macos")]
            {
                assert_eq!(cache.unchanged("p", &plain, GitFolders::WorkTree), Some(1));
                // `git init` there is a change.
                std::fs::create_dir(plain.join(".git")).unwrap();
                let dropped = (0..100).any(|_| {
                    std::thread::sleep(Duration::from_millis(20));
                    cache.unchanged("p", &plain, GitFolders::WorkTree).is_none()
                });
                assert!(dropped);
            }
        }
    }

    /// The reads a poll runs must not wake the watch they are kept under, or no answer would ever be
    /// kept. `git status` refreshes the index unless optional locks are off.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_polls_own_git_reads_leave_the_watch_quiet() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "a.txt"]);
        git(&[
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=n",
            "commit",
            "-qm",
            "a",
        ]);
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        // Let the index go stale against the file's timestamp, as it does between polls.
        std::thread::sleep(Duration::from_millis(1100));
        let watch = FolderWatch::new(&watched_folders(repo, GitFolders::WithSharedRefs)).unwrap();
        while fires(&watch) {}
        for _ in 0..3 {
            git(&[
                "--no-optional-locks",
                "diff",
                "--numstat",
                "--ignore-submodules=dirty",
                "HEAD",
            ]);
            git(&["--no-optional-locks", "status", "--porcelain"]);
            git(&["ls-files", "--others", "--exclude-standard", "-z"]);
            git(&["rev-parse", "--is-inside-work-tree"]);
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(!watch.take_changed());
        // A plain `git status` does write the index, which is why the polls turn optional locks off.
        git(&["status", "--porcelain"]);
        assert!(fires(&watch));
    }
}
