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

/// The programs in `root` that sessions need: every wmx, and whatever runs below one. What lies
/// right in `root` is Update.exe and the start link, also when a session started them.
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
            is_inside(&program.image, root)
                && program
                    .image
                    .rsplit_once('\\')
                    .is_some_and(|(folder, _)| folder != root)
                && !program.ends_with_update()
                && below_wmx(program)
        })
        .collect()
}

/// Putting a program back under its old name gets this long, whatever the moves before it took.
const PUT_BACK_TIME: Duration = Duration::from_secs(2);

/// Moves a running program's file into `folder` and puts the same file back under its old name.
/// Until `deadline` it tries again when something holds the file.
///
/// The file that goes back is there before the running one moves, so the installed Ghostex never
/// waits for it.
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
        .and_then(|()| put_back(&spare, &to, image, Instant::now() + PUT_BACK_TIME));
    if image.is_file() {
        let _ = fs::remove_file(&spare);
    }
    let _ = fs::remove_dir(&spare_folder);
    let _ = fs::remove_dir(folder);
    result.map(|()| to)
}

/// Gives `image` its file again after the running one moved to `to`. An error means the running
/// one is back there itself, or that nothing worked and the spare stays.
///
/// The spare and the moved file are one file with two names, so a scanner that holds it without
/// sharing blocks renaming both. Reading it is usually still allowed, hence the copy.
fn put_back(spare: &Path, to: &Path, image: &Path, deadline: Instant) -> io::Result<()> {
    let Err(error) = rename_until(spare, image, deadline) else {
        return Ok(());
    };
    // Under a name of its own until it is whole: Update.exe can stop this at any moment.
    let copy = image.with_extension("copy");
    for from in [to, spare] {
        let whole = fs::copy(from, &copy)
            .and_then(|_| rename_until(&copy, image, Instant::now() + Duration::from_millis(500)));
        if whole.is_ok() {
            return Ok(());
        }
    }
    let _ = fs::remove_file(&copy);
    let _ = fs::rename(to, image);
    Err(error)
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

/// The name of an install's own folder in `running-programs`, from its install folder: one Windows
/// user can have several, and uninstalling one must not touch the sessions of another.
fn install_name(install_root: &Path) -> String {
    // FNV-1a, the same in every version of Ghostex.
    let hash = comparable(install_root)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    format!("{:08x}", (hash >> 32) as u32 ^ hash as u32)
}

/// Deletes what can go in `folder`, past files that are in use.
fn delete_what_goes(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            delete_what_goes(&entry.path());
        } else {
            let _ = fs::remove_file(entry.path());
        }
    }
    let _ = fs::remove_dir(folder);
}

/// The first argument with which gxserver.exe does this for the small `Ghostex.exe`, whose hooks
/// Update.exe runs. Then `KEEP` or `END`, and the install folder.
///
/// CDXC:Updates 2027-01-01 WHY:
/// `Ghostex.exe` only starts the app, and gxserver is the program that starts, watches and ends session programs, so the work is done there.
/// SEE-ALSO: server/src/main.rs (the command), apps/desktop/src/windows_updater.rs (the hooks).
pub const SESSION_PROGRAMS_COMMAND: &str = "__session-programs";
pub const KEEP: &str = "keep";
pub const END: &str = "end";

#[cfg(windows)]
pub use windows::{delete_unused, keep_running, run_command, update_keeps_sessions};

#[cfg(not(windows))]
pub fn keep_running(_install_root: &Path) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
mod windows {
    use super::{
        comparable, delete_what_goes, install_name, is_inside, move_out, session_programs, Path,
        Program,
    };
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

    /// Update.exe gives its hook 15 seconds in all: no program starts to move after this, which
    /// leaves time to put the last one back.
    const MOVE_TIME: Duration = Duration::from_secs(9);
    /// A virus scanner can hold a file for a moment; the other files get their turn in between.
    const FILE_TIME: Duration = Duration::from_secs(2);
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
            .join("running-programs")
            .join(install_name(install_root));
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
        keep_running_for(install_root, false)
    }

    /// `hook_waits`: the parent is the hook of `Ghostex.exe`, and Update.exe goes on once it ends.
    fn keep_running_for(install_root: &Path, hook_waits: bool) -> Vec<String> {
        let Some(kept_root) = kept_root(install_root) else {
            return vec!["Sessions end: their programs can't move from this folder".to_string()];
        };
        let root = comparable(install_root);
        let deadline = Instant::now() + MOVE_TIME;
        let mut log = Vec::new();
        let kept = comparable(&kept_root);
        let programs_now = programs();
        let waiting = programs_now
            .iter()
            .find(|program| hook_waits && program.pid == std::process::id())
            .map(|program| program.parent);
        for program in programs_now {
            // After an update that failed, a new gxserver can run as the file that moved out.
            if (is_inside(&program.image, &root) || is_inside(&program.image, &kept))
                && program.pid != std::process::id()
                && Some(program.pid) != waiting
                && program.ends_with_update()
            {
                let ended = end(&program, deadline);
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
        // One program can start another while the files move, so it looks until none is left.
        for round in 0.. {
            let programs = programs();
            let mut images: Vec<&str> = session_programs(&programs, &root)
                .iter()
                .filter(|program| program.pid != std::process::id())
                .map(|program| program.path.as_str())
                .collect();
            images.sort_unstable();
            images.dedup();
            // An empty list of programs is one that couldn't be read.
            if images.is_empty() && !programs.is_empty() {
                break;
            }
            if Instant::now() >= deadline {
                log.push(format!("No time left, these end: {}", images.join(", ")));
                break;
            }
            for (index, image) in images.into_iter().enumerate() {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let image = Path::new(image);
                let moved = move_out(
                    image,
                    &folder.join(format!("{round}-{index}")),
                    deadline.min(now + FILE_TIME),
                );
                log.push(match moved {
                    Ok(to) => format!("Sessions keep {} as {}", image.display(), to.display()),
                    Err(error) => format!("{} could not move: {error}", image.display()),
                });
            }
            std::thread::sleep(Duration::from_millis(50));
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

    /// Deletes the kept folders no program runs from any more, for the app in `app_dir`, and what
    /// Update.exe left of the versions it replaced. Returns how many kept folders went.
    pub fn delete_unused(app_dir: &Path) -> usize {
        let Some(install_root) = app_dir.parent() else {
            return 0;
        };
        let Some(kept_root) = kept_root(install_root) else {
            return 0;
        };
        // A computer that went off between Update.exe's two renames has its only Ghostex in there.
        let replaced = if app_dir.join("Ghostex.exe").is_file() {
            kept_folders(&install_root.join("packages").join("VelopackTemp"))
        } else {
            Vec::new()
        };
        let folders = kept_folders(&kept_root);
        if folders.is_empty() && replaced.is_empty() {
            return 0;
        }
        let programs = programs();
        let updater = comparable(&install_root.join("Update.exe"));
        if programs.is_empty() || programs.iter().any(|program| program.image == updater) {
            return 0;
        }
        // Update.exe stops deleting a replaced version at the first file it can't delete, and those
        // are the other names of the files that sessions still run from.
        for folder in &replaced {
            delete_what_goes(folder);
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
        remove_empty(&kept_root);
        deleted
    }

    /// Removes an install's folder and the ones above it, each only when nothing is in it.
    fn remove_empty(kept_root: &Path) {
        for folder in kept_root.ancestors().take(3) {
            if fs::remove_dir(folder).is_err() && folder.exists() {
                break;
            }
        }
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

    /// The process of [`super::SESSION_PROGRAMS_COMMAND`]; answers its exit code.
    pub fn run_command(mut arguments: impl Iterator<Item = std::ffi::OsString>) -> i32 {
        let action = arguments.next().unwrap_or_default();
        let Some(install_root) = arguments.next().map(PathBuf::from) else {
            return 2;
        };
        if action == super::KEEP {
            let log = keep_running_for(&install_root, true);
            let _ = fs::write(
                install_root.join("Logs").join("update-sessions.log"),
                log.join("\r\n"),
            );
        } else if action == super::END {
            end_and_delete_all(&install_root);
        } else {
            return 2;
        }
        0
    }

    /// Uninstalling: ends what still runs from the kept folders and deletes them.
    fn end_and_delete_all(install_root: &Path) {
        let Some(kept_root) = kept_root(install_root).filter(|root| root.is_dir()) else {
            return;
        };
        let path = comparable(&kept_root);
        for _ in 0..20 {
            for program in programs() {
                if is_inside(&program.image, &path) && program.pid != std::process::id() {
                    end(&program, Instant::now() + Duration::from_secs(3));
                }
            }
            if fs::remove_dir_all(&kept_root).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        remove_empty(&kept_root);
    }

    /// Ends `program` and waits for that until `deadline`. Windows gives a number out again once its
    /// program is gone, so the one that has it now must still be the same.
    fn end(program: &Program, deadline: Instant) -> bool {
        // SAFETY: plain Win32 calls on a handle this function opens and closes itself.
        unsafe {
            let process = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                0,
                program.pid,
            );
            if process.is_null() {
                return false;
            }
            let same = created(process) == program.created
                && path(process).is_some_and(|path| comparable(Path::new(&path)) == program.image);
            let ended = same && TerminateProcess(process, 1) != 0;
            if ended {
                let left = deadline.saturating_duration_since(Instant::now());
                WaitForSingleObject(process, left.as_millis().min(3_000) as u32);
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
            // The updater, started from a session.
            program(37, 31, r"ROOT\update.exe", "ROOT\\Update.exe apply"),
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

    /// The running file has moved and the old name is free: each way it can get a program again.
    #[test]
    fn a_program_that_moved_gets_back_to_its_old_name() {
        let folder = std::env::temp_dir().join(format!("ghostex-put-back-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (to, spare, image) = (
            folder.join("to"),
            folder.join("spare"),
            folder.join("image"),
        );
        fs::write(&to, "program").unwrap();

        // The spare can't be renamed (here: it is gone), the moved file can be read.
        put_back(&spare, &to, &image, Instant::now()).unwrap();
        assert_eq!(fs::read_to_string(&image).unwrap(), "program");
        assert!(to.is_file());

        // The moved file is gone, as when a scanner took it.
        fs::remove_file(&image).unwrap();
        fs::rename(&to, &spare).unwrap();
        put_back(&spare, &to, &image, Instant::now()).unwrap();
        assert_eq!(fs::read_to_string(&image).unwrap(), "program");

        // Nothing can take the old name: an error, and both files are still there.
        fs::remove_file(&image).unwrap();
        fs::create_dir_all(image.join("full")).unwrap();
        fs::write(&to, "program").unwrap();
        fs::write(&spare, "program").unwrap();
        assert!(put_back(&spare, &to, &image, Instant::now()).is_err());
        assert!(to.is_file() && spare.is_file());
        assert!(!folder.join("image.copy").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn every_install_has_its_own_folder() {
        let name = install_name(Path::new(r"C:\Users\a b\AppData\Local\Ghostex"));
        assert_eq!(
            name,
            install_name(Path::new(r"\\?\c:\users\a b\appdata\local\ghostex\"))
        );
        assert_ne!(
            name,
            install_name(Path::new(r"C:\Users\a b\AppData\Local\Ghostex 2"))
        );
        assert_eq!(name.len(), 8);
    }
}
