//! Tells a reader at once that a file was written to (Linux: inotify, macOS: kqueue).
//!
//! One queue and one waiting thread serve every watched file of the process. It is a hint, never
//! the only way to find out: a watch that can't start, a file on a network share and a file put in
//! this one's place are all left to the reader's own look. Windows has no such hint, because there
//! the size of a file that its writer keeps open is reported only when the writer closes it.
//! SEE-ALSO: server/src/session_chat_follower/drain.rs (`FollowerFileState::grew`),
//! folder_watch.rs (whole folders, for the Git answers).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::sync::Notify;

/// Files watched at once. On macOS each holds a descriptor of the process.
const MAX_WATCHES: usize = 64;
/// The pause after each batch, so writers that never stop cost the thread 20 rounds a second at
/// most, however many there are.
const REST: Duration = Duration::from_millis(50);

struct Watches {
    queue: libc::c_int,
    /// Who hears of each watched file, by the system's name for the watch.
    files: Mutex<HashMap<libc::c_int, Vec<Arc<Notify>>>>,
}

impl Watches {
    fn files(&self) -> MutexGuard<'_, HashMap<libc::c_int, Vec<Arc<Notify>>>> {
        self.files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn add(&self, key: libc::c_int, changed: &Arc<Notify>) {
        let mut files = self.files();
        files.entry(key).or_default().push(Arc::clone(changed));
    }

    fn remove(&self, key: libc::c_int, changed: &Arc<Notify>) {
        let mut files = self.files();
        let Some(readers) = files.get_mut(&key) else {
            return;
        };
        readers.retain(|reader| !Arc::ptr_eq(reader, changed));
        if readers.is_empty() {
            files.remove(&key);
            system::unwatch(self.queue, key);
        }
    }
}

fn watches() -> Option<&'static Watches> {
    static WATCHES: OnceLock<Option<Watches>> = OnceLock::new();
    let watches = WATCHES
        .get_or_init(|| {
            Some(Watches {
                queue: system::queue()?,
                files: Mutex::new(HashMap::new()),
            })
        })
        .as_ref()?;
    static THREAD: OnceLock<bool> = OnceLock::new();
    let runs = THREAD.get_or_init(|| {
        std::thread::Builder::new()
            .name("file-watch".to_string())
            .stack_size(128 * 1024)
            .spawn(move || {
                while let Some(changed) = system::wait(watches.queue) {
                    {
                        let files = watches.files();
                        for reader in changed.iter().filter_map(|key| files.get(key)).flatten() {
                            reader.notify_one();
                        }
                    }
                    std::thread::sleep(REST);
                }
            })
            .is_ok()
    });
    runs.then_some(watches)
}

/// A watch over one file, for one reader; dropping it ends it.
pub(crate) struct FileWatch {
    key: libc::c_int,
    changed: Arc<Notify>,
}

impl FileWatch {
    /// Watches the file that is at `path` now. Asks the disk, so call it where reading is allowed.
    pub(crate) fn start(path: &Path) -> Option<Self> {
        let watches = watches()?;
        if watches.files().values().map(Vec::len).sum::<usize>() >= MAX_WATCHES {
            return None;
        }
        let changed = Arc::new(Notify::new());
        // What was written while the watch started is heard of too.
        changed.notify_one();
        for _ in 0..3 {
            let key = system::watch(watches.queue, path)?;
            watches.add(key, &changed);
            // Another reader's watch on the same file, which this one shares, may just have ended.
            if system::still_watches(watches.queue, path, key) {
                return Some(Self { key, changed });
            }
            watches.remove(key, &changed);
        }
        None
    }

    /// Resolves once the file was written to since the last time.
    pub(crate) async fn changed(&self) {
        self.changed.notified().await;
    }
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        if let Some(watches) = watches() {
            watches.remove(self.key, &self.changed);
        }
    }
}

fn c_path(path: &Path) -> Option<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).ok()
}

fn interrupted() -> bool {
    std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
}

#[cfg(target_os = "linux")]
mod system {
    use super::{c_path, interrupted, Path};

    pub(super) fn queue() -> Option<libc::c_int> {
        // SAFETY: takes no pointers.
        let queue = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        (queue >= 0).then_some(queue)
    }

    /// The same file gets the same number again while it is watched.
    pub(super) fn watch(queue: libc::c_int, path: &Path) -> Option<libc::c_int> {
        let path = c_path(path)?;
        // SAFETY: `path` ends with a zero byte and outlives the call.
        let key = unsafe { libc::inotify_add_watch(queue, path.as_ptr(), libc::IN_MODIFY) };
        (key >= 0).then_some(key)
    }

    pub(super) fn still_watches(queue: libc::c_int, path: &Path, key: libc::c_int) -> bool {
        watch(queue, path) == Some(key)
    }

    pub(super) fn unwatch(queue: libc::c_int, key: libc::c_int) {
        // SAFETY: takes no pointers. It fails, without harm, for a file that is gone.
        unsafe { libc::inotify_rm_watch(queue, key) };
    }

    /// Blocks until watched files change, and names them.
    pub(super) fn wait(queue: libc::c_int) -> Option<Vec<libc::c_int>> {
        const EVENT: usize = std::mem::size_of::<libc::inotify_event>();
        let mut buffer = [0u8; 4096];
        let read = loop {
            // SAFETY: reads at most the buffer's length into it.
            let read = unsafe { libc::read(queue, buffer.as_mut_ptr().cast(), buffer.len()) };
            if read > 0 {
                break read as usize;
            }
            if !interrupted() {
                return None;
            }
        };
        let mut changed = Vec::new();
        let mut at = 0;
        while at + EVENT <= read {
            // SAFETY: a whole event stands here; the buffer has no alignment of its own.
            let event: libc::inotify_event =
                unsafe { std::ptr::read_unaligned(buffer.as_ptr().add(at).cast()) };
            changed.push(event.wd);
            at += EVENT + event.len as usize;
        }
        Some(changed)
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{c_path, interrupted, Path};

    pub(super) fn queue() -> Option<libc::c_int> {
        // SAFETY: takes no pointers.
        let queue = unsafe { libc::kqueue() };
        if queue < 0 {
            return None;
        }
        // SAFETY: a plain flag on the descriptor just made.
        unsafe { libc::fcntl(queue, libc::F_SETFD, libc::FD_CLOEXEC) };
        Some(queue)
    }

    /// Each watch has a descriptor of its own, opened for events only.
    pub(super) fn watch(queue: libc::c_int, path: &Path) -> Option<libc::c_int> {
        let path = c_path(path)?;
        // SAFETY: `path` ends with a zero byte and outlives the call.
        let file = unsafe { libc::open(path.as_ptr(), libc::O_EVTONLY | libc::O_CLOEXEC) };
        if file < 0 {
            return None;
        }
        let change = libc::kevent {
            ident: file as libc::uintptr_t,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_WRITE | libc::NOTE_EXTEND,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: one change is read and no event is written.
        let added =
            unsafe { libc::kevent(queue, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if added < 0 {
            unwatch(queue, file);
            return None;
        }
        Some(file)
    }

    pub(super) fn still_watches(_queue: libc::c_int, _path: &Path, _key: libc::c_int) -> bool {
        true
    }

    /// Closing the descriptor takes its watch along.
    pub(super) fn unwatch(_queue: libc::c_int, key: libc::c_int) {
        // SAFETY: `watch` opened it, and only its last reader's end comes here.
        unsafe { libc::close(key) };
    }

    /// Blocks until watched files change, and names them.
    pub(super) fn wait(queue: libc::c_int) -> Option<Vec<libc::c_int>> {
        // SAFETY: zeroes are a valid event: numbers and a null pointer.
        let mut events: [libc::kevent; 32] = unsafe { std::mem::zeroed() };
        loop {
            // SAFETY: writes at most the array's length into it.
            let count = unsafe {
                libc::kevent(
                    queue,
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as libc::c_int,
                    std::ptr::null(),
                )
            };
            if count > 0 {
                let changed = events[..count as usize].iter();
                return Some(changed.map(|event| event.ident as libc::c_int).collect());
            }
            if count < 0 && !interrupted() {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct Written(std::path::PathBuf);

    impl Written {
        fn new(name: &str) -> Self {
            let name = format!("ghostex-file-watch-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, "first\n").expect("a file");
            Self(path)
        }

        fn write(&self) {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&self.0)
                .expect("the file");
            writeln!(file, "more").expect("a line");
        }
    }

    impl Drop for Written {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    async fn hears(watch: &FileWatch, within_ms: u64) -> bool {
        tokio::time::timeout(Duration::from_millis(within_ms), watch.changed())
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn every_reader_of_a_file_hears_that_it_was_written_to() {
        let file = Written::new("two-readers");
        let first = FileWatch::start(&file.0).expect("a watch");
        let second = FileWatch::start(&file.0).expect("a watch");
        // Once for what may have been written while it started.
        assert!(hears(&first, 1_000).await && hears(&second, 1_000).await);
        assert!(!hears(&first, 200).await, "nothing was written");
        file.write();
        assert!(hears(&first, 2_000).await && hears(&second, 2_000).await);
        // One reader's end leaves the other's watch.
        drop(first);
        file.write();
        assert!(hears(&second, 2_000).await);
    }

    #[tokio::test]
    async fn another_file_is_not_heard_and_a_missing_one_has_no_watch() {
        let file = Written::new("quiet");
        let other = Written::new("other");
        let watch = FileWatch::start(&file.0).expect("a watch");
        assert!(hears(&watch, 1_000).await);
        other.write();
        assert!(!hears(&watch, 300).await);
        assert!(FileWatch::start(Path::new("/no/such/file.jsonl")).is_none());
    }
}
