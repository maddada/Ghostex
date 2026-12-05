//! The extension servers this gxserver started, kept on disk so a later gxserver can stop the
//! ones an earlier gxserver left running.
//!
//! CDXC:Extensions 2026-12-05 WHY:
//! An extension server runs in its own process group, so when its gxserver ends without stopping it (killed, crashed, the computer slept through a restart) it keeps running with parent pid 1. Each gxserver makes a new key per extension server, so such an orphan calls `/api/ext/v1/events` with a dead key every 2 seconds for ever, and an update moved its folder away under it. Every started server is recorded here (`server-processes.json`) with its pid, process group and start identity and the identity of the gxserver that started it; the next gxserver, and every update, removal or turning off of the extension, stops the recorded servers whose gxserver is gone. Only a recorded pid whose start identity still matches is ever signalled, never anything found by name or pattern, so a pid the system gave to another program is left alone.
//! SEE-ALSO: server/src/extensions/process.rs (where servers start and stop), server/src/platform/process_start.rs (the start identity).

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::platform::process_start::{own_start_identity, start_identity};

const RECORD_FILE: &str = "server-processes.json";
/// How long a stop waits to see the server gone before it reports it still running.
const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_CONFIRM_POLL: Duration = Duration::from_millis(50);

/// Every read and write of a record file, so a start recording a server never loses a write to a
/// sweep running at the same time.
static RECORD_FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ServerRecord {
    extension_id: String,
    /// The runtime's id for this start, unique per started server.
    generation: String,
    pid: u32,
    /// The process group the server leads (its own pid; on Windows the console process group).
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
    /// `extension_id`'s) and clears their records. Records of a gxserver that is still running,
    /// this one included, are kept. Returns how many servers were stopped.
    pub(crate) fn stop_left_over(&self, extension_id: Option<&str>) -> usize {
        let Some(own_started) = own_start_identity() else {
            return 0;
        };
        let own_pid = std::process::id();
        let mut left_over = Vec::new();
        self.edit(|file| {
            file.servers.retain(|entry| {
                if extension_id.is_some_and(|id| id != entry.extension_id) {
                    return true;
                }
                let owner_is_us = entry.owner_pid == own_pid && entry.owner_started == own_started;
                let owner_runs = owner_is_us
                    || start_identity(entry.owner_pid).as_deref()
                        == Some(entry.owner_started.as_str());
                if owner_runs {
                    return true;
                }
                left_over.push(entry.clone());
                false
            });
        });
        let mut stopped = 0;
        for entry in left_over {
            match stop_recorded_server(&entry) {
                LeftOverStop::Stopped => {
                    stopped += 1;
                    eprintln!(
                        "[gxserver] Stopped extension {} server (pid {}) left running by an earlier gxserver (pid {}).",
                        entry.extension_id, entry.pid, entry.owner_pid
                    );
                }
                LeftOverStop::StillRunning => eprintln!(
                    "[gxserver] Could not stop extension {} server (pid {}) left running by an earlier gxserver (pid {}).",
                    entry.extension_id, entry.pid, entry.owner_pid
                ),
                LeftOverStop::AlreadyGone => {}
            }
        }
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

    fn edit(&self, change: impl FnOnce(&mut RecordFile)) {
        let _lock = RECORD_FILE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut file = fs::read(&self.file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<RecordFile>(&bytes).ok())
            .unwrap_or_default();
        let before = file.servers.clone();
        change(&mut file);
        if file.servers == before {
            return;
        }
        if file.servers.is_empty() {
            let _ = fs::remove_file(&self.file);
            return;
        }
        if let Err(error) = write_record_file(&self.file, &file) {
            eprintln!(
                "[gxserver] Could not write the extension server record {}: {error}",
                self.file.display()
            );
        }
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

/// Stops the recorded server and its process group when the recorded pid is still the same
/// process; waits briefly to see it gone.
fn stop_recorded_server(entry: &ServerRecord) -> LeftOverStop {
    if entry.pid <= 1 || entry.pid == std::process::id() || !is_same_process(entry) {
        return LeftOverStop::AlreadyGone;
    }
    #[cfg(unix)]
    {
        let pid = entry.pid as libc::pid_t;
        let group = entry.process_group as libc::pid_t;
        // The group is the server's while the server still leads it; if it moved to another
        // group, only the server itself is stopped.
        let target = if group > 1 && unsafe { libc::getpgid(pid) } == group {
            -group
        } else {
            pid
        };
        unsafe {
            libc::kill(target, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        // The server's shell and what it started, by parent pid: Windows has no process group
        // that outlives its console, and this pid was just proven to be the recorded server.
        let _ = crate::platform::process::background_command("taskkill")
            .args(["/PID", &entry.pid.to_string(), "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let deadline = Instant::now() + STOP_CONFIRM_TIMEOUT;
    while Instant::now() < deadline {
        if !is_same_process(entry) || is_zombie(entry.pid) {
            return LeftOverStop::Stopped;
        }
        thread::sleep(STOP_CONFIRM_POLL);
    }
    LeftOverStop::StillRunning
}

/// Whether `pid` has exited and only waits for its parent to collect it.
fn is_zombie(pid: u32) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().next().map(|s| s == "Z"))
            })
            .unwrap_or(false)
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
