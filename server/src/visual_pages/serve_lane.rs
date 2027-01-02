//! Where `GET /visual/<id>` does its file work: a few threads of its own, and a small cache of the
//! pages it last sent.
//!
//! CDXC:SessionChat 2026-12-08 WHY:
//! A Live page opened in 477 ms at the median on the user's computer, and in seconds while agents
//! were busy: its file work queued on tokio's blocking threads behind every git read, transcript
//! scan and SQLite wait, and each open rebuilt the page from its file (up to 8.36 MB with inline
//! pictures). Pages are now read on their own threads, which only ever hold page reads, and the
//! served bytes are kept for the next open of the same page while its file, its record and the way
//! it was asked for stay the same, so a page opened again (Retry, the Inbox, a pill shown again, a
//! reload after Send) is answered from memory.

use std::{
    collections::VecDeque,
    path::Path,
    sync::{mpsc, Arc, Mutex, OnceLock},
    time::SystemTime,
};

use bytes::Bytes;

/// The lane's threads: enough for a few pages opened at once, each read taking milliseconds.
const LANE_THREADS: usize = 4;
/// The cache holds at most this many served pages, and at most [`CACHE_MAX_BYTES`] of them.
const CACHE_MAX_ENTRIES: usize = 24;
const CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;
/// A served page larger than this is sent but not kept.
const CACHE_MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;

type Job = Box<dyn FnOnce() + Send>;

/// Runs `work` on the page lane and waits for it without holding an async worker; `None` when it
/// panicked.
pub(super) async fn run<R: Send + 'static>(work: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    let job: Job = Box::new(move || {
        let _ = reply.send(work());
    });
    match lane() {
        // The lane's threads outlive every panic, so a send fails only if none of them started.
        Some(lane) => {
            if let Err(mpsc::SendError(job)) = lane.send(job) {
                tokio::task::spawn_blocking(job).await.ok()?;
            }
        }
        None => tokio::task::spawn_blocking(job).await.ok()?,
    }
    answer.await.ok()
}

/// The lane's queue, started on first use; `None` when not one of its threads could start.
fn lane() -> Option<&'static mpsc::Sender<Job>> {
    static LANE: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();
    LANE.get_or_init(|| {
        let (sender, jobs) = mpsc::channel::<Job>();
        let jobs = Arc::new(Mutex::new(jobs));
        let started = (0..LANE_THREADS)
            .filter(|index| {
                let jobs = Arc::clone(&jobs);
                std::thread::Builder::new()
                    .name(format!("gx-page-{index}"))
                    .spawn(move || loop {
                        let job = jobs.lock().unwrap_or_else(|p| p.into_inner()).recv();
                        let Ok(job) = job else {
                            return;
                        };
                        // A panic drops the job's reply, so its request answers 404, and the
                        // thread goes on serving.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    })
                    .is_ok()
            })
            .count();
        (started > 0).then_some(sender)
    })
    .as_ref()
}

/// What a served page depends on: its file (by length, modification time and, on Unix, inode, read
/// before the file is), its record's exact bytes, and how it was asked for.
#[derive(PartialEq, Eq)]
pub(super) struct ServedKey {
    pub(super) id: String,
    pub(super) page: FileStamp,
    pub(super) record: Option<Vec<u8>>,
    pub(super) page_script: bool,
    pub(super) read_only: bool,
    pub(super) answers_to_thread: bool,
    /// Whether the app shows the page (saves.rs).
    pub(super) in_app: bool,
    /// Whether the page's pictures were split out (assets.rs).
    pub(super) assets: bool,
    /// The width a phone asked its large pictures at (phone_pictures.rs).
    pub(super) pictures: Option<u32>,
    pub(super) policy: String,
    /// Served with its text masked for Broadcast mode (broadcast_mask.rs).
    pub(super) broadcast: bool,
}

#[derive(PartialEq, Eq)]
pub(super) struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    inode: u64,
}

impl FileStamp {
    /// The file's stamp, or `None` when it is not there. Every page write replaces the file
    /// (store.rs writes a temporary file and renames it), which gives it a new inode as well.
    pub(super) fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        #[cfg(unix)]
        let inode = std::os::unix::fs::MetadataExt::ino(&metadata);
        #[cfg(not(unix))]
        let inode = 0;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            inode,
        })
    }
}

struct Entry {
    key: ServedKey,
    body: Bytes,
    /// Lazily cached gzip-encoded form of `body`: `None` = not computed yet,
    /// `Some(Some(gz))` = compressed bytes, `Some(None)` = below threshold / not smaller.
    gzip: Option<Option<Bytes>>,
}

fn entry_bytes(entry: &Entry) -> usize {
    entry.body.len()
        + entry
            .gzip
            .as_ref()
            .and_then(Option::as_ref)
            .map_or(0, Bytes::len)
}

fn trim_cache(cache: &mut VecDeque<Entry>) {
    let mut bytes: usize = cache.iter().map(entry_bytes).sum();
    while cache.len() > CACHE_MAX_ENTRIES || bytes > CACHE_MAX_BYTES {
        let Some(oldest) = cache.pop_front() else {
            break;
        };
        bytes -= entry_bytes(&oldest);
    }
}

/// The pages last served, most recently used last.
static CACHE: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

/// The raw bytes and optional cached gzip bytes last served for `key`, if they are still kept.
pub(super) fn cached(key: &ServedKey) -> Option<(Bytes, Option<Option<Bytes>>)> {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let at = cache.iter().position(|entry| entry.key == *key)?;
    let entry = cache.remove(at)?;
    let body = entry.body.clone();
    let gzip = entry.gzip.clone();
    cache.push_back(entry);
    Some((body, gzip))
}

/// Records the lazily computed gzip bytes for an already-cached `key`.
pub(super) fn keep_gzip(key: &ServedKey, gzip: Option<Bytes>) {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = cache.iter_mut().find(|entry| entry.key == *key) {
        entry.gzip = Some(gzip);
        trim_cache(&mut cache);
    }
}

/// Keeps `body` (and optional precomputed `gzip`) for `key`, in place of what was kept for an
/// older version of the same page and the least recently used pages past the cache's size.
pub(super) fn keep(key: ServedKey, body: Bytes, gzip: Option<Option<Bytes>>) {
    if body.len() > CACHE_MAX_ENTRY_BYTES {
        return;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    // One version of a page asked for one way: an older one can never be asked for again.
    cache.retain(|entry| {
        !(entry.key.id == key.id
            && entry.key.page_script == key.page_script
            && entry.key.read_only == key.read_only
            && entry.key.assets == key.assets
            && entry.key.pictures == key.pictures
            && entry.key.policy == key.policy)
    });
    cache.push_back(Entry { key, body, gzip });
    trim_cache(&mut cache);
}
