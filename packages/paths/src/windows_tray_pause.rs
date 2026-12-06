//! Holding the Windows tray helper (`ghostex-tray.exe`) off while its app folder is swapped.
//!
//! CDXC:Tray 2026-12-06 WHY:
//! gxserver starts the tray helper from the installed app folder (`<app>\resources\native`) and starts it again two seconds after it ends. A program running from a folder is what makes Velopack's Setup and Update.exe fail with "exited with code 1" (CDXC:PlatformSupport 2026-12-05 in apps/desktop/src/bin/ghostex_windows_installer.rs), and a gxserver running from outside the folder (an older install's managed package) would start the helper again in the middle of the swap. So whatever swaps the folder (the in-app update, the website installer, Go back) first writes a pause file beside the app folder and stops the helper by its exact path; gxserver starts no helper while the file holds a deadline that has not passed. The swapper removes the file when it is done and the app removes it on every start, and a deadline that has passed counts as no pause, so a swap that dies halfway never hides the icon for long.
//! SEE-ALSO: server/src/tray/supervisor.rs (the reader), apps/desktop/src/windows_updater.rs, apps/desktop/src/bin/ghostex_windows_installer.rs, apps/desktop/src/go_back/swap.rs (the PowerShell copy of `write` and `stop_helper`), apps/desktop/src/windows_terminal_backend/native_package.rs (the app start that clears it).

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The pause file's name, beside the app folder (`%LOCALAPPDATA%\Ghostex\ghostex-tray-paused-until`
/// for the per-user install, whose app folder is Velopack's `current`). Go back's script writes the
/// same name.
pub const PAUSE_FILE_NAME: &str = "ghostex-tray-paused-until";
/// How long a pause lasts when nobody removes it: longer than any swap, short enough that a swap
/// that died halfway hides the icon only briefly.
pub const PAUSE_FOR: Duration = Duration::from_secs(10 * 60);
/// A deadline further ahead than this was not written by a swapper and is ignored.
const LONGEST_PAUSE: Duration = Duration::from_secs(15 * 60);

/// The helper inside an app folder.
pub fn helper_in(app_dir: &Path) -> PathBuf {
    app_dir
        .join("resources")
        .join("native")
        .join("ghostex-tray.exe")
}

/// The app folder a helper path sits in (`<app>\resources\native\ghostex-tray.exe`).
pub fn app_dir_of_helper(helper: &Path) -> Option<&Path> {
    helper.parent()?.parent()?.parent()
}

/// The pause file for an app folder, beside it so it outlives the folder being swapped.
pub fn pause_file(app_dir: &Path) -> Option<PathBuf> {
    Some(app_dir.parent()?.join(PAUSE_FILE_NAME))
}

/// Holds gxserver off starting the helper from `app_dir` for `PAUSE_FOR`.
pub fn pause(app_dir: &Path) -> io::Result<()> {
    let file = pause_file(app_dir)
        .ok_or_else(|| io::Error::other("the app folder has no parent folder"))?;
    let until = now_millis().saturating_add(PAUSE_FOR.as_millis() as u64);
    fs::write(file, until.to_string())
}

/// Lets gxserver start the helper from `app_dir` again.
pub fn resume(app_dir: &Path) {
    if let Some(file) = pause_file(app_dir) {
        let _ = fs::remove_file(file);
    }
}

/// Whether a swapper holds the helper at `helper` off right now.
pub fn is_paused(helper: &Path) -> bool {
    let Some(file) = app_dir_of_helper(helper).and_then(pause_file) else {
        return false;
    };
    let Ok(text) = fs::read_to_string(file) else {
        return false;
    };
    let Ok(until) = text.trim().parse::<u64>() else {
        return false;
    };
    let now = now_millis();
    until > now && until - now <= LONGEST_PAUSE.as_millis() as u64
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Stops every `ghostex-tray.exe` started from `app_dir`, found by the exact path of its program
/// (never by its name, so a helper of another install or a test copy is left alone). Returns the
/// pids it stopped.
#[cfg(windows)]
pub fn stop_helper(app_dir: &Path) -> Vec<u32> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            },
        },
    };

    let wanted = comparable(&helper_in(app_dir));
    let mut stopped = Vec::new();
    // SAFETY: plain Win32 calls on handles this function opens and closes itself.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return stopped;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let name_len = entry
                .szExeFile
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..name_len]);
            if name.eq_ignore_ascii_case("ghostex-tray.exe") {
                let process = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                    0,
                    entry.th32ProcessID,
                );
                if !process.is_null() {
                    let mut buffer = [0_u16; 1024];
                    let mut len = buffer.len() as u32;
                    if QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) != 0 {
                        let image = String::from_utf16_lossy(&buffer[..len as usize]);
                        if comparable(Path::new(&image)) == wanted
                            && TerminateProcess(process, 1) != 0
                        {
                            WaitForSingleObject(process, 5_000);
                            stopped.push(entry.th32ProcessID);
                        }
                    }
                    CloseHandle(process);
                }
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    stopped
}

#[cfg(not(windows))]
pub fn stop_helper(_app_dir: &Path) -> Vec<u32> {
    Vec::new()
}

/// A lowercase path without the `\\?\` prefix, for comparing program paths.
#[cfg(windows)]
fn comparable(path: &Path) -> String {
    let path = path.to_string_lossy().replace('/', "\\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    path.trim_end_matches('\\').to_lowercase()
}

/// Pauses the helper and stops it for as long as the guard lives; dropping it resumes.
pub struct PauseGuard {
    app_dir: PathBuf,
}

impl PauseGuard {
    /// Pauses gxserver's restarts of the helper in `app_dir`, then stops the running one. Returns
    /// the guard and the pids it stopped.
    pub fn pause_and_stop(app_dir: &Path) -> (Self, io::Result<()>, Vec<u32>) {
        let paused = pause(app_dir);
        let stopped = stop_helper(app_dir);
        (
            Self {
                app_dir: app_dir.to_path_buf(),
            },
            paused,
            stopped,
        )
    }
}

impl Drop for PauseGuard {
    fn drop(&mut self) {
        resume(&self.app_dir);
    }
}
