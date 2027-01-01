//! The temporary browser profile, and clearing out old ones.

use super::*;

const SCRATCH_PREFIX: &str = "ghostex-page-check-";
const OWNER_PID_FILE: &str = "owner.pid";
const STALE_SCRATCH_AGE: Duration = Duration::from_secs(10 * 60);

/// Throwaway scratch folder for one page check; cleans up identifiable leftovers from earlier
/// crashed runs on creation, and retries removal on drop so transient Chrome file locks never
/// strand the profile folder.
pub(super) struct ScratchDir(pub(super) Option<tempfile::TempDir>);

impl ScratchDir {
    pub(super) fn new() -> CliResult<Self> {
        let dir = tempfile::Builder::new()
            .prefix(SCRATCH_PREFIX)
            .tempdir()
            .map_err(|error| {
                CliError::Other(format!("Could not make a scratch folder: {error}"))
            })?;
        let _ = std::fs::write(
            dir.path().join(OWNER_PID_FILE),
            std::process::id().to_string(),
        );
        cleanup_stale_scratch_dirs(dir.path());
        Ok(Self(Some(dir)))
    }

    pub(super) fn path(&self) -> &Path {
        self.0
            .as_ref()
            .expect("scratch directory exists while alive")
            .path()
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let Some(dir) = self.0.take() else {
            return;
        };
        let path = dir.path().to_path_buf();
        remove_singleton_socket_dir(&path.join("profile"));
        if dir.close().is_err() {
            for _ in 0..10 {
                if !path.exists() {
                    break;
                }
                if std::fs::remove_dir_all(&path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Writes a new profile's `Local State` so that the browser leaves the Windows account alone.
///
/// CDXC:Visualizer 2026-12-29 WHY: On Windows, Chromium tests once per profile whether the account's
/// password is blank, by signing in with a blank one (`CheckBlankPasswordWithPrefs` in
/// password_manager_util_win.cc). Every check has a profile of its own, so every check was a failed
/// sign-in, and Windows locks an account after ten of them in ten minutes. Chromium skips the test
/// when the profile holds an answer newer than the password's last change. The profile stays a new
/// one for each check, so nothing of one page reaches the next.
#[cfg(any(windows, test))]
pub(super) fn settle_blank_password_test(profile: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(profile)?;
    let state = serde_json::json!({
        "password_manager": {
            "os_password_blank": false,
            // Chromium keeps 64-bit numbers as text.
            "os_password_last_changed": i64::MAX.to_string(),
        }
    });
    std::fs::write(profile.join("Local State"), state.to_string())
}

/// Removes stale `ghostex-page-check-*` folders left in `temp_dir` by earlier killed or crashed
/// runs, without touching the current run or any live concurrent check.
fn cleanup_stale_scratch_dirs(current: &Path) {
    let temp_dir = std::env::temp_dir();
    let Ok(entries) = std::fs::read_dir(&temp_dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path == current {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with(SCRATCH_PREFIX) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        if !is_scratch_dir_stale(&path) {
            continue;
        }
        remove_singleton_socket_dir(&path.join("profile"));
        let _ = std::fs::remove_dir_all(&path);
    }
}

fn is_scratch_dir_stale(dir: &Path) -> bool {
    if let Ok(text) = std::fs::read_to_string(dir.join(OWNER_PID_FILE)) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            return !is_pid_alive(pid);
        }
    }
    #[cfg(unix)]
    if let Ok(target) = std::fs::read_link(dir.join("profile").join("SingletonLock")) {
        if let Some(pid) = target
            .to_string_lossy()
            .rsplit('-')
            .next()
            .and_then(|value| value.parse::<u32>().ok())
        {
            return !is_pid_alive(pid);
        }
    }
    let modified = std::fs::metadata(dir).and_then(|meta| meta.modified()).ok();
    modified
        .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
        .is_some_and(|age| age >= STALE_SCRATCH_AGE)
}

/// When Chrome exits abnormally on Unix, its `profile/SingletonSocket` symlink points to a
/// per-instance socket folder directly inside `temp_dir` (e.g. `com.google.Chrome.XXXXXX`).
/// Remove that folder when we know its owning check is finished or dead.
fn remove_singleton_socket_dir(profile: &Path) {
    #[cfg(unix)]
    {
        let Ok(target) = std::fs::read_link(profile.join("SingletonSocket")) else {
            return;
        };
        let Some(socket_dir) = target.parent() else {
            return;
        };
        let temp_dir = std::env::temp_dir();
        let Ok(temp_canon) = std::fs::canonicalize(&temp_dir) else {
            return;
        };
        let Ok(parent_canon) = socket_dir
            .parent()
            .ok_or(())
            .and_then(|p| std::fs::canonicalize(p).map_err(|_| ()))
        else {
            return;
        };
        if parent_canon != temp_canon {
            return;
        }
        let Some(name) = socket_dir.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        let browser_socket = name.starts_with("com.google.Chrome.")
            || name.starts_with("org.chromium.")
            || name.starts_with("com.microsoft.edgemac.")
            || name.starts_with("com.brave.Browser.");
        if browser_socket {
            let _ = std::fs::remove_dir_all(socket_dir);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = profile;
    }
}

fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        if pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: `kill(pid, 0)` only checks process existence without sending a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: Win32 handle opened for query-only and closed immediately below.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
        unsafe { CloseHandle(handle) };
        ok != 0 && exit_code == STILL_ACTIVE as u32
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names and the number's form are Chromium's; with any other it signs in again.
    #[test]
    fn a_new_profile_holds_the_answer_to_the_blank_password_test() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let profile = dir.path().join("profile");
        settle_blank_password_test(&profile).expect("the profile");
        let state: serde_json::Value = serde_json::from_slice(
            &std::fs::read(profile.join("Local State")).expect("the Local State file"),
        )
        .expect("JSON");
        assert_eq!(
            state,
            serde_json::json!({
                "password_manager": {
                    "os_password_blank": false,
                    "os_password_last_changed": "9223372036854775807",
                }
            })
        );
    }
}
