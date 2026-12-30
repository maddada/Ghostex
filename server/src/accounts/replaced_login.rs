//! Clears away what a forced `cswap switch` keeps of the login it replaces.
//!
//! CDXC:Security 2026-12-29 WHY:
//! `cswap switch --force` keeps the default login it replaces in `credentials/.unclaimed-*.enc` for good: base64 in an owner-only file, on macOS too, where the login and the connector sign-ins in it were only in the Keychain before. A sign-in can be cancelled or cut off between the switch and the cleanup, so what is about to be replaced is noted first, without a key. The file goes right after the switch; a note that is still there says that somebody else has to look. Only a file made since the note that holds the very sign-in it names (or an empty signed-out login when `sign_in` is `None`) is deleted: any other can be the only copy of a login.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{
    claude_resets,
    default_login::{output_within, status_within},
    helpers, restore,
    restore::SignIn,
};
use crate::platform::process::{run_bounded_ending_with_this_process, Keep, RunLimits};

/// How long a forced switch may take.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize)]
pub(super) struct Note {
    #[serde(skip)]
    file: PathBuf,
    /// `Some` when replacing a live sign-in; `None` when replacing a signed-out/empty own login.
    sign_in: Option<SignIn>,
    noted_at: i64,
    /// The process that makes the switch.
    pid: u32,
}

impl Note {
    /// To be written before the switch. `None` when it can't be: then nothing may be replaced.
    pub(super) fn write(sign_in: Option<SignIn>) -> Option<Self> {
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
    /// Returns `true` when the switch exited successfully.
    pub(super) fn run(&self, switch: std::process::Command) -> bool {
        if cfg!(windows) {
            let limits = RunLimits {
                timeout: SWITCH_TIMEOUT,
                stdin: None,
                stdout: Keep::Head(0),
                stderr: Keep::Head(0),
            };
            run_bounded_ending_with_this_process(switch, limits)
                .is_ok_and(|output| output.status.success())
        } else {
            status_within(switch, SWITCH_TIMEOUT)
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
            let matches = match &self.sign_in {
                Some(sign_in) => login
                    .and_then(|login| SignIn::read(&login))
                    .is_some_and(|kept| kept.is(sign_in)),
                None => login.as_deref().is_some_and(restore::is_empty_login),
            };
            if matches {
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

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn empty_note_deletes_only_empty_unclaimed_and_spares_live_logins() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let creds_dir = claude_resets::swap_root(home).join("credentials");
        std::fs::create_dir_all(&creds_dir).unwrap();

        let now = chrono::Utc::now();
        let stamp = now.format("%Y%m%dT%H%M%S").to_string();
        let empty_path = creds_dir.join(format!(".unclaimed-{stamp}-aaaaaaaaaaaa-111111.enc"));
        let live_path = creds_dir.join(format!(".unclaimed-{stamp}-bbbbbbbbbbbb-222222.enc"));
        let token_path = creds_dir.join(format!(".unclaimed-{stamp}-cccccccccccc-333333.enc"));

        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        std::fs::write(
            &empty_path,
            b64(r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""},"mcpOAuth":{}}"#),
        )
        .unwrap();
        std::fs::write(
            &live_path,
            b64(r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-live","refreshToken":"sk-ant-ort01-live","expiresAt":9999999999999}}"#),
        )
        .unwrap();
        std::fs::write(
            &token_path,
            b64(r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-oneyear","scopes":["user:inference"]}}"#),
        )
        .unwrap();

        let note_file = home.join("note.json");
        std::fs::write(&note_file, "{}").unwrap();
        let note = Note {
            file: note_file.clone(),
            sign_in: None,
            noted_at: now.timestamp() - 1,
            pid: std::process::id(),
        };
        // Non-existent cswap binary makes `delete` fall back to removing the matched file directly.
        note.clear_until(home, &home.join("no-cswap"), now.timestamp() + 1);

        assert!(!empty_path.exists(), "empty stashed login should be purged");
        assert!(
            live_path.exists(),
            "live sign-in stash must never be deleted"
        );
        assert!(
            token_path.exists(),
            "one-year token stash must never be deleted"
        );
        assert!(!note_file.exists(), "note should be removed after cleanup");
    }

    #[test]
    fn older_note_json_with_sign_in_deserializes() {
        let sign_in = SignIn::read(
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-a","refreshToken":"sk-ant-ort01-a","expiresAt":1000}}"#,
        )
        .unwrap();
        let raw = serde_json::json!({
            "sign_in": sign_in,
            "noted_at": 1_700_000_000,
            "pid": 42
        })
        .to_string();
        let parsed: Note = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.sign_in, Some(sign_in));
    }
}
