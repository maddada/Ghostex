//! Native Windows: an update of Ghostex leaves the running terminals and agents alone.
//!
//! CDXC:Updates 2027-01-01 WHY:
//! Velopack's Update.exe (1.2.0, `force_stop_package`) ends every program whose file lies anywhere in the install folder, `Data` and `Runtime` included, and only then replaces `current`. Session hosts (`wmx.exe`) and what Ghostex runs under them (`ghostex.exe acp-host`, `connectors mcp`, `tools mcp`) start from there, so every terminal and agent ended with an update, which macOS and Linux never do. Windows lets a running program's file be moved within its drive, and Update.exe asks where that file is now. So right before Update.exe looks, the files that sessions run from move out of the install folder, and the same files go back under their old names as hard links: nothing is copied or started anew, the signatures stay, the install is whole at every moment an update can fail, and paths a session was given (`GHOSTEX_CLI_EXECUTABLE`, hooks, PATH) lead to the new version afterwards. Running the hosts from a copy outside the folder was the other way: about 225 MB more for each version, new programs started from a new place for virus scanners to judge, and old paths in every session.
//! The moved files stay while a program runs from them. gxserver's sweep deletes them after that, and uninstalling ends and deletes them.
//! SEE-ALSO: apps/desktop/src/windows_updater.rs (the hook Update.exe runs before it ends programs), apps/desktop/src/bin/ghostex_windows_installer.rs (Setup run over an install), server/src/server/storage_cleanup_sweep.rs (the clean-up), apps/desktop/src/go_back/swap.rs (Go back moves the whole folder aside instead).
#![cfg_attr(not(windows), allow(dead_code))]

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// One running program, as the snapshot saw it.
#[derive(Clone, Debug)]
struct Program {
    pid: u32,
    parent: u32,
    /// FILETIME; tells a parent from a later program that got its pid.
    created: u64,
    /// Where its file is now.
    path: String,
    /// The same, lowercase (`comparable`).
    image: String,
    command_line: String,
}

impl Program {
    fn image_name(&self) -> &str {
        file_name(&self.image)
    }

    /// The name it was started by and its first argument. `ghostex.exe` and `gxserver.exe` are one
    /// file with two names, and Windows may report either as the image.
    fn started_as(&self) -> (String, &str) {
        let line = self.command_line.trim_start();
        let (program, rest) = match line.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            // Without quotes a user name with a space splits the path, so it ends at `.exe`.
            None => match line.to_ascii_lowercase().find(".exe ") {
                Some(at) => line.split_at(at + 4),
                None if line.to_ascii_lowercase().ends_with(".exe") => (line, ""),
                None => line.split_once(char::is_whitespace).unwrap_or((line, "")),
            },
        };
        let name = match program {
            "" => self.image_name().to_string(),
            program => file_name(&program.to_lowercase()).to_string(),
        };
        (name, rest.split_whitespace().next().unwrap_or(""))
    }

    /// The app itself, its tray icon or gxserver: an update always ends these.
    fn ends_with_update(&self) -> bool {
        let (name, argument) = self.started_as();
        // The app's own programs lie right in `current`, or in the folder Go back moved aside.
        let folder = self.image.rsplit('\\').nth(1).unwrap_or("");
        folder.starts_with("current")
            || matches!(name.as_str(), "ghostex-tray.exe" | "ghostexeditor.exe")
            || (matches!(name.as_str(), "gxserver.exe" | "gxserver")
                && (argument.is_empty() || argument.starts_with("--")))
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn is_inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('\\'))
}

/// A lowercase path without the `\\?\` prefix or a trailing separator, for prefix checks.
fn comparable(path: &Path) -> String {
    let path = path.to_string_lossy().replace('/', "\\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    path.trim_end_matches('\\').to_lowercase()
}

/// The programs in `root` that sessions need: every wmx, and whatever runs below one.
fn session_programs<'a>(programs: &'a [Program], root: &str) -> Vec<&'a Program> {
    let below_wmx = |program: &Program| {
        let mut current = program;
        for _ in 0..64 {
            if current.image_name() == "wmx.exe" {
                return true;
            }
            let Some(parent) = programs.iter().find(|parent| {
                parent.pid == current.parent
                    && parent.pid != current.pid
                    && parent.created <= current.created
            }) else {
                return false;
            };
            current = parent;
        }
        false
    };
    programs
        .iter()
        .filter(|program| {
            is_inside(&program.image, root) && !program.ends_with_update() && below_wmx(program)
        })
        .collect()
}

/// Moves a running program's file into `folder` and puts the same file back under its old name.
/// Until `deadline` it tries again when something holds the file; one try is always made.
///
/// The file that goes back is there before the running one moves, so whatever fails or a virus
/// scanner takes away in between, the installed Ghostex keeps its program.
fn move_out(image: &Path, folder: &Path, deadline: Instant) -> io::Result<PathBuf> {
    let name = image
        .file_name()
        .ok_or_else(|| io::Error::other("no file name"))?;
    let spare_folder = folder.join("back");
    fs::create_dir_all(&spare_folder)?;
    let (to, spare) = (folder.join(name), spare_folder.join(name));
    let result = fs::hard_link(image, &spare)
        .or_else(|_| fs::copy(image, &spare).map(|_| ()))
        .and_then(|()| rename_until(image, &to, deadline))
        .and_then(|()| {
            rename_until(&spare, image, deadline).or_else(|error| {
                fs::rename(&to, image)?;
                Err(error)
            })
        });
    let _ = fs::remove_file(&spare);
    let _ = fs::remove_dir(&spare_folder);
    let _ = fs::remove_dir(folder);
    result.map(|()| to)
}

fn rename_until(from: &Path, to: &Path, deadline: Instant) -> io::Result<()> {
    while let Err(error) = fs::rename(from, to) {
        if Instant::now() >= deadline {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(windows)]
pub use windows::{delete_unused, end_and_delete_all, keep_running, update_keeps_sessions};

#[cfg(not(windows))]
pub fn keep_running(_install_root: &Path) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
mod windows {
    use super::{comparable, is_inside, move_out, session_programs, Path, Program};
    use std::{
        fs,
        path::PathBuf,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use windows_sys::{
        Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
        Win32::{
            Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING},
            Storage::FileSystem::GetVolumePathNameW,
            System::{
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                    TH32CS_SNAPPROCESS,
                },
                Threading::{
                    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
                    WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
                },
            },
        },
    };

    /// A virus scanner can hold a file for a moment; Update.exe gives its hook 15 seconds in all.
    const MOVE_TIME: Duration = Duration::from_secs(9);
    /// A folder this new may belong to an update that still runs.
    const UPDATE_GRACE: Duration = Duration::from_secs(10 * 60);

    /// Where the programs of sessions go while they run: beside the install folder's other
    /// neighbours in `GhostexData`, which no update replaces. `None` where their files can't be
    /// moved there, so an update ends them: a portable copy, or an install on another drive.
    fn kept_root(install_root: &Path) -> Option<PathBuf> {
        if install_root.join(crate::portable::MARKER_FILE).is_file() {
            return None;
        }
        let root = crate::nonempty_env_path("LOCALAPPDATA")?
            .join("GhostexData")
            .join("running-programs");
        let outside = !is_inside(&comparable(&root), &comparable(install_root));
        (outside && volume(&root)? == volume(install_root)?).then_some(root)
    }

    fn volume(path: &Path) -> Option<String> {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut buffer = [0u16; 1024];
        // SAFETY: both buffers outlive the call and the path is NUL-terminated.
        let read =
            unsafe { GetVolumePathNameW(path.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        let length = buffer.iter().position(|unit| *unit == 0)?;
        (read != 0).then(|| String::from_utf16_lossy(&buffer[..length]).to_lowercase())
    }

    /// Whether an update of the app in `app_dir` (Velopack's `current`) leaves its sessions running.
    pub fn update_keeps_sessions(app_dir: &Path) -> bool {
        app_dir
            .parent()
            .filter(|root| root.join("Update.exe").is_file())
            .and_then(kept_root)
            .is_some()
    }

    /// Ends the app, its tray icon and gxserver, so nothing new starts, then moves the files that
    /// sessions run from out of `install_root`. Returns one line per step for the caller's log.
    pub fn keep_running(install_root: &Path) -> Vec<String> {
        let Some(kept_root) = kept_root(install_root) else {
            return vec!["Sessions end: their programs can't move from this folder".to_string()];
        };
        let root = comparable(install_root);
        let deadline = Instant::now() + MOVE_TIME;
        let mut log = Vec::new();
        for program in programs() {
            if is_inside(&program.image, &root)
                && program.pid != std::process::id()
                && program.ends_with_update()
            {
                let ended = end(program.pid);
                log.push(format!(
                    "Ending {} ({}): {ended}",
                    program.image, program.pid
                ));
            }
        }
        let folder = kept_root.join(format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis()),
            std::process::id()
        ));
        // One program can start another while the files move, so it looks again.
        for round in 0..3 {
            let programs = programs();
            let mut images: Vec<&str> = session_programs(&programs, &root)
                .iter()
                .map(|program| program.path.as_str())
                .collect();
            images.sort_unstable();
            images.dedup();
            if images.is_empty() {
                break;
            }
            for (index, image) in images.into_iter().enumerate() {
                let image = Path::new(image);
                let moved = move_out(image, &folder.join(format!("{round}-{index}")), deadline);
                log.push(match moved {
                    Ok(to) => format!("Sessions keep {} as {}", image.display(), to.display()),
                    Err(error) => format!("{} could not move: {error}", image.display()),
                });
            }
        }
        log
    }

    fn kept_folders(kept_root: &Path) -> Vec<PathBuf> {
        fs::read_dir(kept_root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect()
    }

    /// Deletes the kept folders no program runs from any more, for the app in `app_dir`. Returns how many went.
    pub fn delete_unused(app_dir: &Path) -> usize {
        let Some(kept_root) = app_dir.parent().and_then(kept_root) else {
            return 0;
        };
        let folders = kept_folders(&kept_root);
        if folders.is_empty() {
            return 0;
        }
        let programs = programs();
        if programs.is_empty() {
            return 0;
        }
        let deleted = folders
            .iter()
            .filter(|folder| {
                fs::metadata(folder)
                    .and_then(|metadata| metadata.created())
                    .is_ok_and(|made| made.elapsed().is_ok_and(|age| age > UPDATE_GRACE))
            })
            .filter(|folder| {
                let path = comparable(folder);
                !programs
                    .iter()
                    .any(|program| is_inside(&program.image, &path))
                    && all_unlocked(folder)
            })
            .filter(|folder| fs::remove_dir_all(folder).is_ok())
            .count();
        let _ = fs::remove_dir(&kept_root);
        deleted
    }

    /// Windows refuses to open a file for writing with no sharing while a program runs from it,
    /// also one this user may not look at.
    fn all_unlocked(folder: &Path) -> bool {
        use std::os::windows::fs::OpenOptionsExt;
        let Ok(entries) = fs::read_dir(folder) else {
            return false;
        };
        entries.into_iter().all(|entry| {
            let Ok(path) = entry.map(|entry| entry.path()) else {
                return false;
            };
            if path.is_dir() {
                return all_unlocked(&path);
            }
            fs::OpenOptions::new()
                .write(true)
                .share_mode(0)
                .open(&path)
                .is_ok()
        })
    }

    /// Uninstalling: ends what still runs from the kept folders and deletes them.
    pub fn end_and_delete_all(install_root: &Path) {
        let Some(kept_root) = kept_root(install_root).filter(|root| root.is_dir()) else {
            return;
        };
        let path = comparable(&kept_root);
        for _ in 0..20 {
            for program in programs() {
                if is_inside(&program.image, &path) {
                    end(program.pid);
                }
            }
            if fs::remove_dir_all(&kept_root).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        // Only when nothing else is in it.
        if let Some(parent) = kept_root.parent() {
            let _ = fs::remove_dir(parent);
        }
    }

    fn end(pid: u32) -> bool {
        // SAFETY: plain Win32 calls on a handle this function opens and closes itself.
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if process.is_null() {
                return false;
            }
            let ended = TerminateProcess(process, 1) != 0;
            if ended {
                WaitForSingleObject(process, 3_000);
            }
            CloseHandle(process);
            ended
        }
    }

    /// Every running program this user may look at.
    fn programs() -> Vec<Program> {
        let mut found = Vec::new();
        // SAFETY: plain Win32 calls on handles this function opens and closes itself.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let pid = entry.th32ProcessID;
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !process.is_null() {
                    if let Some(path) = path(process) {
                        found.push(Program {
                            pid,
                            parent: entry.th32ParentProcessID,
                            created: created(process),
                            image: comparable(Path::new(&path)),
                            path,
                            command_line: command_line(process).unwrap_or_default(),
                        });
                    }
                    CloseHandle(process);
                }
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        found
    }

    unsafe fn path(process: HANDLE) -> Option<String> {
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut length,
        );
        (read != 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
    }

    unsafe fn created(process: HANDLE) -> u64 {
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [creation, exit, kernel, user] = &mut times;
        GetProcessTimes(process, creation, exit, kernel, user);
        (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime)
    }

    /// Read the way server/src/agent_hooks/wmx_pane.rs does.
    unsafe fn command_line(process: HANDLE) -> Option<String> {
        let mut length = 0u32;
        NtQueryInformationProcess(
            process,
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &mut length,
        );
        if (length as usize) < std::mem::size_of::<UNICODE_STRING>() {
            return None;
        }
        // u64 cells keep the UNICODE_STRING header at the alignment it is read with.
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        let status = NtQueryInformationProcess(
            process,
            ProcessCommandLineInformation,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            &mut length,
        );
        let text = &*(buffer.as_ptr() as *const UNICODE_STRING);
        if status < 0 || text.Buffer.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(text.Buffer, usize::from(text.Length) / 2);
        Some(String::from_utf16_lossy(units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r"c:\users\a b\appdata\local\ghostex";

    fn program(pid: u32, parent: u32, image: &str, command_line: &str) -> Program {
        Program {
            pid,
            parent,
            created: u64::from(pid),
            path: image.replace("ROOT", ROOT),
            image: image.replace("ROOT", ROOT),
            command_line: command_line.replace("ROOT", ROOT),
        }
    }

    /// A wrong pick here ends somebody's agents, or leaves an old gxserver holding the port.
    #[test]
    fn sessions_keep_their_programs_and_the_app_and_server_do_not_stay() {
        const CLI: &str = r"ROOT\current\resources\native\ghostex.exe";
        // Windows may name the one file either way.
        const SERVER: &str = r"ROOT\current\resources\native\gxserver.exe";
        let programs = [
            program(10, 1, r"ROOT\current\ghostex-gpui-runtime.exe", ""),
            program(
                20,
                10,
                CLI,
                r#""ROOT\current\resources\native\gxserver.exe" --foreground"#,
            ),
            program(
                30,
                2,
                r"ROOT\current\resources\native\wmx.exe",
                "wmx.exe serve-encoded e30=",
            ),
            program(
                31,
                30,
                r"c:\program files\powershell\7\pwsh.exe",
                "pwsh.exe",
            ),
            program(
                32,
                31,
                SERVER,
                r#""ROOT\current\resources\native\ghostex.exe" acp-host"#,
            ),
            program(33, 31, r"c:\users\a b\.local\bin\claude.exe", "claude.exe"),
            program(
                34,
                33,
                SERVER,
                r#""ROOT\current\resources\native\ghostex.exe" connectors mcp"#,
            ),
            // gxserver started by hand in a session, and the app opened from one.
            program(
                35,
                31,
                SERVER,
                "ROOT\\current\\resources\\native\\gxserver.exe",
            ),
            program(36, 31, r"ROOT\current\ghostex.exe", "ghostex.exe"),
            // A host that an earlier update moved out, and what runs below it.
            program(
                40,
                2,
                r"c:\users\a b\appdata\local\ghostexdata\running-programs\1\wmx.exe",
                "",
            ),
            program(41, 40, CLI, "ghostex.exe tools mcp"),
            // Not below a session.
            program(50, 2, CLI, "ghostex.exe app-update"),
            // Older than what now has its parent's pid.
            program(5, 30, CLI, "ghostex.exe tools mcp"),
        ];
        let kept: Vec<u32> = session_programs(&programs, ROOT)
            .iter()
            .map(|program| program.pid)
            .collect();
        assert_eq!(kept, [30, 32, 34, 41]);
        let ended: Vec<u32> = programs
            .iter()
            .filter(|program| program.ends_with_update())
            .map(|program| program.pid)
            .collect();
        assert_eq!(ended, [10, 20, 35, 36]);
    }

    /// Without its program under the old name an update that then fails leaves a broken Ghostex.
    #[test]
    fn the_program_stays_under_its_old_name_whether_it_can_move_or_not() {
        let folder = std::env::temp_dir().join(format!("ghostex-move-out-{}", std::process::id()));
        let installed = folder.join("installed");
        fs::create_dir_all(&installed).unwrap();
        let image = installed.join("wmx.exe");
        fs::write(&image, "program").unwrap();

        let to = move_out(&image, &folder.join("0-0"), Instant::now()).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "program");
        assert_eq!(fs::read_to_string(&image).unwrap(), "program");
        assert_eq!(fs::read_dir(folder.join("0-0")).unwrap().count(), 1);

        // Something in the way of the new name.
        fs::create_dir_all(folder.join("0-1").join("wmx.exe").join("full")).unwrap();
        assert!(move_out(&image, &folder.join("0-1"), Instant::now()).is_err());
        assert_eq!(fs::read_to_string(&image).unwrap(), "program");
        fs::remove_dir_all(&folder).unwrap();
    }
}
