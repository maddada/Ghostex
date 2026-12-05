//! The extension servers this gxserver started, kept on disk so a later gxserver can stop the
//! ones an earlier gxserver left running.
//!
//! CDXC:Extensions 2026-12-05 WHY:
//! An extension server runs in its own process group, so when its gxserver ends without stopping it (killed, crashed, the computer slept through a restart) it keeps running with parent pid 1. Each gxserver makes a new key per extension server, so such an orphan calls `/api/ext/v1/events` with a dead key every 2 seconds for ever, and an update moved its folder away under it. Every started server is recorded here (`server-processes.json`) with its pid, process group and start identity and the identity of the gxserver that started it; the next gxserver, and every update, removal or turning off of the extension, stops the recorded servers whose gxserver is gone. Only a recorded pid whose start identity still matches is ever signalled, never anything found by name or pattern, so a pid the system gave to another program is left alone. A record is cleared only once its server is seen gone, so a stop that times out, or a gxserver that ends mid-sweep, leaves it for the next one, and a removal waits for a stop of the same record already under way instead of replacing the folder under a server still running. On Windows the server's job already ends it with its gxserver (`ProcessTree::spawn_ending_with_server`), so a record there is only a safety net, and its stop ends only the recorded process, through the handle its identity was checked on.
//! SEE-ALSO: server/src/extensions/process.rs (where servers start and stop), server/src/platform/process_start.rs (the start identity), `ProcessTree::spawn_ending_with_server` in server/src/platform/process.rs.

use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::platform::process_start::{own_start_identity, start_identity};

const RECORD_FILE: &str = "server-processes.json";
/// Held (an OS file lock) around every read and write of the record file, so a gxserver that is
/// exiting and the one replacing it never lose each other's writes.
const LOCK_FILE: &str = "server-processes.lock";
/// How long a stop waits to see the server gone before it reports it still running.
const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_CONFIRM_POLL: Duration = Duration::from_millis(50);
/// The longest a stop waits for another caller's stop of the same records.
const IN_FLIGHT_WAIT_LIMIT: Duration = Duration::from_secs(15);

/// Every read and write of a record file within this process (the file lock covers the others).
static RECORD_FILE_LOCK: Mutex<()> = Mutex::new(());
/// The records (by generation) a caller in this process is stopping right now, and the signal it
/// gives when it is done with one.
static IN_FLIGHT: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static IN_FLIGHT_DONE: Condvar = Condvar::new();

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ServerRecord {
    extension_id: String,
    /// The runtime's id for this start, unique per started server.
    generation: String,
    pid: u32,
    /// The process group the server leads: its own pid (on Windows its console process group).
    process_group: u32,
    /// The server's start identity (`platform::process_start`).
    started: String,
    owner_pid: u32,
    owner_started: String,
}

#[derive(Default, Serialize, Deserialize)]
struct RecordFile {
    #[serde(default)]
    servers: Vec<ServerRecord>,
}

#[derive(Clone)]
pub(crate) struct ServerRecords {
    file: PathBuf,
    lock_file: PathBuf,
}

/// Removes its server's record when the server's monitor ends (stopped, exited or failed).
pub(crate) struct ServerRecordGuard {
    records: ServerRecords,
    generation: String,
}

impl Drop for ServerRecordGuard {
    fn drop(&mut self) {
        self.records.remove(&self.generation);
    }
}

impl ServerRecords {
    pub(crate) fn new(extensions_dir: &Path) -> Self {
        Self {
            file: extensions_dir.join(RECORD_FILE),
            lock_file: extensions_dir.join(LOCK_FILE),
        }
    }

    /// Records the server `pid` just started for `extension_id`; the record goes when the guard
    /// drops. Nothing is recorded when the server's or gxserver's start identity cannot be read
    /// (a server that is already gone cannot be left behind).
    pub(crate) fn track(
        &self,
        extension_id: &str,
        generation: &str,
        pid: u32,
    ) -> Option<ServerRecordGuard> {
        let started = start_identity(pid)?;
        let owner_started = own_start_identity()?;
        let record = ServerRecord {
            extension_id: extension_id.to_string(),
            generation: generation.to_string(),
            pid,
            process_group: pid,
            started,
            owner_pid: std::process::id(),
            owner_started,
        };
        self.edit(|file| {
            file.servers
                .retain(|entry| entry.generation != record.generation);
            file.servers.push(record);
        });
        Some(ServerRecordGuard {
            records: self.clone(),
            generation: generation.to_string(),
        })
    }

    fn remove(&self, generation: &str) {
        self.edit(|file| file.servers.retain(|entry| entry.generation != generation));
    }

    /// Stops the servers an earlier gxserver started and left running (all of them, or only
    /// `extension_id`'s) and clears the record of each one seen gone. Records of a gxserver that
    /// is still running, this one included, are kept, and so is the record of a server that did
    /// not stop. When another caller in this process is already stopping one of these records,
    /// this waits for it. Returns how many servers this call stopped.
    pub(crate) fn stop_left_over(&self, extension_id: Option<&str>) -> usize {
        let Some(own_started) = own_start_identity() else {
            return 0;
        };
        let own_pid = std::process::id();
        let left_over = self.edit(|file| {
            file.servers
                .iter()
                .filter(|entry| extension_id.is_none_or(|id| id == entry.extension_id))
                .filter(|entry| {
                    let owner_is_us =
                        entry.owner_pid == own_pid && entry.owner_started == own_started;
                    let owner_runs = owner_is_us
                        || (start_identity(entry.owner_pid).as_deref()
                            == Some(entry.owner_started.as_str())
                            && !has_exited(entry.owner_pid));
                    !owner_runs
                })
                .cloned()
                .collect::<Vec<_>>()
        });
        let (mine, others) = claim(left_over);
        let mut stopped = 0;
        for entry in mine {
            let outcome = stop_recorded_server(&entry);
            match outcome {
                LeftOverStop::Stopped => {
                    stopped += 1;
                    eprintln!(
                        "[gxserver] Stopped extension {} server (pid {}) left running by an earlier gxserver (pid {}).",
                        entry.extension_id, entry.pid, entry.owner_pid
                    );
                }
                LeftOverStop::StillRunning => eprintln!(
                    "[gxserver] Could not stop extension {} server (pid {}) left running by an earlier gxserver (pid {}); its record is kept for the next try.",
                    entry.extension_id, entry.pid, entry.owner_pid
                ),
                LeftOverStop::AlreadyGone => {}
            }
            if !matches!(outcome, LeftOverStop::StillRunning) {
                self.remove(&entry.generation);
            }
            release(&entry.generation);
        }
        wait_for_release(&others);
        stopped
    }

    /// [`Self::stop_left_over`] for every extension, on its own thread so gxserver's start never
    /// waits for it.
    pub(crate) fn stop_left_over_in_background(&self) {
        let records = self.clone();
        let _ = thread::Builder::new()
            .name("extension-server-sweep".to_string())
            .spawn(move || {
                records.stop_left_over(None);
            });
    }

    /// Runs `change` on the record file under both locks and writes it back when it changed.
    fn edit<T>(&self, change: impl FnOnce(&mut RecordFile) -> T) -> T {
        let _thread_lock = RECORD_FILE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _file_lock = self.lock_across_processes();
        let mut file = fs::read(&self.file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<RecordFile>(&bytes).ok())
            .unwrap_or_default();
        let before = file.servers.clone();
        let answer = change(&mut file);
        if file.servers == before {
            return answer;
        }
        let written = if file.servers.is_empty() {
            match fs::remove_file(&self.file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            write_record_file(&self.file, &file)
        };
        if let Err(error) = written {
            eprintln!(
                "[gxserver] Could not write the extension server record {}: {error}",
                self.file.display()
            );
        }
        answer
    }

    /// The OS lock on the lock file, released when the returned file closes; `None` (and the
    /// in-process lock alone) when it cannot be taken.
    fn lock_across_processes(&self) -> Option<fs::File> {
        if let Some(parent) = self.lock_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.lock_file)
            .ok()?;
        file.lock().ok()?;
        Some(file)
    }
}

/// Splits `records` into the ones this caller now stops and the ones another caller in this
/// process is already stopping.
fn claim(records: Vec<ServerRecord>) -> (Vec<ServerRecord>, Vec<String>) {
    let mut in_flight = IN_FLIGHT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let in_flight = in_flight.get_or_insert_with(HashSet::new);
    let mut mine = Vec::new();
    let mut others = Vec::new();
    for record in records {
        if in_flight.insert(record.generation.clone()) {
            mine.push(record);
        } else {
            others.push(record.generation);
        }
    }
    (mine, others)
}

fn release(generation: &str) {
    let mut in_flight = IN_FLIGHT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(in_flight) = in_flight.as_mut() {
        in_flight.remove(generation);
    }
    IN_FLIGHT_DONE.notify_all();
}

/// Waits, up to [`IN_FLIGHT_WAIT_LIMIT`], until no other caller is stopping any of `generations`.
fn wait_for_release(generations: &[String]) {
    if generations.is_empty() {
        return;
    }
    let deadline = Instant::now() + IN_FLIGHT_WAIT_LIMIT;
    let mut in_flight = IN_FLIGHT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    loop {
        let busy = in_flight.as_ref().is_some_and(|in_flight| {
            generations
                .iter()
                .any(|generation| in_flight.contains(generation))
        });
        let now = Instant::now();
        if !busy || now >= deadline {
            return;
        }
        in_flight = IN_FLIGHT_DONE
            .wait_timeout(in_flight, deadline - now)
            .map(|(guard, _)| guard)
            .unwrap_or_else(|poisoned| poisoned.into_inner().0);
    }
}

fn write_record_file(path: &Path, file: &RecordFile) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("record file has no parent folder"))?;
    fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec_pretty(file).map_err(std::io::Error::other)?;
    let temp_path = parent.join(format!(".{RECORD_FILE}-{}.tmp", uuid::Uuid::new_v4()));
    let written = (|| {
        let mut temp = fs::File::create(&temp_path)?;
        temp.write_all(&bytes)?;
        temp.write_all(b"\n")?;
        temp.sync_all()?;
        fs::rename(&temp_path, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    written
}

enum LeftOverStop {
    Stopped,
    StillRunning,
    AlreadyGone,
}

fn is_same_process(entry: &ServerRecord) -> bool {
    start_identity(entry.pid).as_deref() == Some(entry.started.as_str())
}

/// Stops the recorded server when the recorded pid is still the same process (with its process
/// group on Unix); waits briefly to see it gone.
fn stop_recorded_server(entry: &ServerRecord) -> LeftOverStop {
    if entry.pid <= 1 || entry.pid == std::process::id() {
        return LeftOverStop::AlreadyGone;
    }
    #[cfg(unix)]
    {
        if !is_same_process(entry) || has_exited(entry.pid) {
            return LeftOverStop::AlreadyGone;
        }
        let Ok(pid) = libc::pid_t::try_from(entry.pid) else {
            return LeftOverStop::AlreadyGone;
        };
        // The group is the server's only while the server still leads it: the record says it
        // led its own group and the system still says so. Otherwise only the server is stopped.
        let leads_group = entry.process_group == entry.pid && unsafe { libc::getpgid(pid) } == pid;
        let target = if leads_group { -pid } else { pid };
        unsafe {
            libc::kill(target, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        match terminate_if_same(entry) {
            WindowsStop::NotThere => return LeftOverStop::AlreadyGone,
            WindowsStop::Ended => {}
        }
    }
    let deadline = Instant::now() + STOP_CONFIRM_TIMEOUT;
    while Instant::now() < deadline {
        if !is_same_process(entry) || has_exited(entry.pid) {
            return LeftOverStop::Stopped;
        }
        thread::sleep(STOP_CONFIRM_POLL);
    }
    LeftOverStop::StillRunning
}

#[cfg(windows)]
enum WindowsStop {
    NotThere,
    Ended,
}

/// Ends the recorded process alone, through one handle that its creation time is checked on, so
/// a pid Windows has since given to another program is never ended. What the server started ended
/// with its job when its gxserver ended (`ProcessTree::spawn_ending_with_server`).
#[cfg(windows)]
fn terminate_if_same(entry: &ServerRecord) -> WindowsStop {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, STILL_ACTIVE},
        System::Threading::{
            GetExitCodeProcess, GetProcessTimes, OpenProcess, TerminateProcess,
            WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE,
        },
    };
    unsafe {
        let process = OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            entry.pid,
        );
        if process.is_null() {
            return WindowsStop::NotThere;
        }
        let mut created: FILETIME = std::mem::zeroed();
        let mut exited: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        let mut code = 0u32;
        let same = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) != 0
            && ((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
                .to_string()
                == entry.started
            && GetExitCodeProcess(process, &mut code) != 0
            && code == STILL_ACTIVE as u32;
        if !same {
            CloseHandle(process);
            return WindowsStop::NotThere;
        }
        TerminateProcess(process, 1);
        WaitForSingleObject(process, STOP_CONFIRM_TIMEOUT.as_millis() as u32);
        CloseHandle(process);
        WindowsStop::Ended
    }
}

/// Whether `pid` has exited (gone, or a zombie waiting for its parent to collect it).
fn has_exited(pid: u32) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().next().map(|s| s == "Z"))
            })
            .unwrap_or(true)
    }
    #[cfg(target_os = "macos")]
    {
        crate::zmx::process_table_macos::process_parent_start_stopped(i64::from(pid)).is_none()
    }
    #[cfg(windows)]
    {
        !crate::platform::process::process_is_alive(pid)
    }
}
