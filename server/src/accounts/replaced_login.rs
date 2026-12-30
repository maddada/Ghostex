//! Clears away what a forced `cswap switch` keeps of the login it replaces.
//!
//! CDXC:Security 2026-12-29 WHY:
//! `cswap switch --force` keeps the default login it replaces in `credentials/.unclaimed-*.enc` for good: base64 in an owner-only file, on macOS too, where the login and the connector sign-ins in it were only in the Keychain before. A sign-in can be cancelled or cut off between the switch and the cleanup, so what is about to be replaced is noted first, without a key. The file goes right after the switch; a note that is still there says that somebody else has to look. Only a file made since the note that holds the very sign-in it names is deleted: any other can be the only copy of a login.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{claude_resets, default_login::output_within, helpers, restore, restore::SignIn};
use crate::platform::process::{run_bounded_ending_with_this_process, Keep, RunLimits};

/// How long a forced switch may take.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize)]
pub(super) struct Note {
    #[serde(skip)]
    file: PathBuf,
    sign_in: SignIn,
    noted_at: i64,
    /// The process that makes the switch.
    pid: u32,
}

impl Note {
    /// To be written before the switch. `None` when it can't be: then nothing may be replaced.
    pub(super) fn write(sign_in: SignIn) -> Option<Self> {
        let note = Self {
            file: folder().join(format!("{}.json", uuid::Uuid::new_v4())),
            sign_in,
            noted_at: chrono::Utc::now().timestamp(),
            pid: std::process::id(),
        };
        let text = serde_json::to_string(&note).ok()?;
        crate::agent_folder_trust::files::write_atomically(&note.file, &text).ok()?;
        Some(note)
    }

    /// Runs the switch, which must not outlive this process: its file would come after the cleanup.
    /// Cancel ends the sign-in's process group (setup.rs), so off Windows the switch stays in it.
    pub(super) fn run(&self, switch: std::process::Command) {
        if cfg!(windows) {
            let limits = RunLimits {
                timeout: SWITCH_TIMEOUT,
                stdin: None,
                stdout: Keep::Head(0),
                stderr: Keep::Head(0),
            };
            let _ = run_bounded_ending_with_this_process(switch, limits);
        } else {
            output_within(switch, SWITCH_TIMEOUT);
        }
    }

    /// The switch has just ended, however it did.
    pub(super) fn clear(&self, home: &Path, cswap: &Path) {
        self.clear_until(home, cswap, chrono::Utc::now().timestamp());
    }

    /// Deletes the file that Claude Swap made of the replaced login until `ended_by`, and this note.
    /// The note stays when that can't be told or done now.
    fn clear_until(&self, home: &Path, cswap: &Path, ended_by: i64) {
        let folder = claude_resets::swap_root(home).join("credentials");
        let Ok(files) = std::fs::read_dir(folder) else {
            return;
        };
        let mut all_gone = true;
        for path in files.flatten().map(|entry| entry.path()) {
            if !self.is_of_the_switch(&path, ended_by) {
                continue;
            }
            let login = std::fs::read(&path).map(|_| restore::read_vault(&path));
            let Ok(login) = login else {
                all_gone = false;
                continue;
            };
            let kept = login.and_then(|login| SignIn::read(&login));
            if kept.is_some_and(|kept| kept.is(&self.sign_in)) {
                delete(home, cswap, &path);
                all_gone &= !path.exists();
            }
        }
        if all_gone {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    /// When the switch had to be over, for a process that didn't run it.
    fn ended_by(&self) -> i64 {
        self.noted_at + SWITCH_TIMEOUT.as_secs() as i64
    }

    /// By its name, Claude Swap made this file while the switch ran.
    fn is_of_the_switch(&self, path: &Path, ended_by: i64) -> bool {
        let made_at = file_id(path)
            .and_then(|id| id.get(..15))
            .and_then(|at| chrono::NaiveDateTime::parse_from_str(at, "%Y%m%dT%H%M%S").ok());
        made_at.is_some_and(|at| (self.noted_at..=ended_by).contains(&at.and_utc().timestamp()))
    }
}

fn delete(home: &Path, cswap: &Path, path: &Path) {
    // Claude Swap also has a list of them. A write that was cut off left only the file.
    if let Some(id) = file_id(path).and_then(|id| id.strip_suffix(".enc")) {
        let mut purge = crate::platform::process::background_command(cswap);
        purge
            .args(["unclaimed", "--purge", id])
            .current_dir(home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR");
        output_within(purge, Duration::from_secs(30));
    }
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
}

/// `20261229T105110-c70f99a85127-112f43.enc` of Claude Swap's `.unclaimed-…` files.
fn file_id(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()?.strip_prefix(".unclaimed-")
}

fn folder() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .root_dir
        .join("replaced-logins")
}

/// Clears up after sign-ins that were stopped in the middle: when a sign-in has ended, before the
/// next one replaces a login, and when gxserver starts. BLOCKING.
pub(crate) fn clear_left(home: &Path) {
    let notes: Vec<Note> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let raw = std::fs::read(entry.path()).ok()?;
            let note: Note = serde_json::from_slice(&raw).ok()?;
            Some(Note {
                file: entry.path(),
                ..note
            })
        })
        // A sign-in that still runs clears up after itself. After a restart of the computer its pid
        // can be another process.
        .filter(|note| {
            chrono::Utc::now().timestamp() > note.ended_by()
                || note.pid == std::process::id()
                || !crate::platform::process::process_is_alive(note.pid)
        })
        .collect();
    if notes.is_empty() || !crate::agent_data_access::sign_ins_allowed() {
        return;
    }
    let Some(cswap) = helpers::executable(home, "cswap") else {
        return;
    };
    for note in notes {
        note.clear_until(home, &cswap, note.ended_by());
    }
}
