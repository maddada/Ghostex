//! Which programs keep Setup from replacing the install folder: stopping the ones Ghostex started, and naming the others for the error window.
//! Used by src/bin/ghostex_windows_installer.rs only.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// One running program, as Setup sees it.
#[derive(Clone, Debug)]
pub(crate) struct Program {
    pub(crate) pid: u32,
    pub(crate) parent: Option<u32>,
    /// Seconds; tells a parent from a later program that got its pid.
    pub(crate) started: u64,
    /// Comparable path (`comparable_path`), `None` when Windows won't say.
    pub(crate) executable: Option<String>,
    /// File name, for people.
    pub(crate) name: String,
}

#[derive(Debug, Default)]
struct Plan {
    /// Started from the install folder.
    running_from: Vec<u32>,
    /// Ghostex's own, but started from elsewhere: what the programs above started, and the ssh tunnels a Ghostex that is gone left behind. pid to start time.
    started_by_ghostex: HashMap<u32, u64>,
}

/// CDXC:PlatformSupport 2026-12-22 WHY:
/// Ghostex's SSH tunnels run Windows' own `ssh.exe`, so stopping what runs from the install folder missed them. Five outlived the app holding `Ghostex\current` (their working folder) and `Cache\cef\chrome_debug.log` (a handle inherited from the app), Windows refused to rename the folder, and Setup failed with "Access is denied" until they were ended by hand (13.8.0 to 14.0.0). The app ends its tunnels with itself since the same day (`gpui_spawn_remote_process`), but Setup meets the versions before that. A program outside the folder is only ever stopped when it holds the folder and is Ghostex's: started by a program running from the folder, or Windows' ssh whose starter is gone. The user's own ssh, whose terminal is still there, is never stopped, and neither is a program with a window on screen (an editor opened from Ghostex may have unsaved work): those are named in the error window instead.
fn plan(
    programs: &[Program],
    install_root: &str,
    system_ssh: &str,
    own_pid: u32,
    preserve: bool,
) -> Plan {
    let by_pid: HashMap<u32, &Program> = programs
        .iter()
        .map(|program| (program.pid, program))
        .collect();
    // Windows keeps a dead parent's pid, and hands it out again.
    let living_parent = |program: &Program| {
        program
            .parent
            .and_then(|parent| by_pid.get(&parent).copied())
            .filter(|parent| parent.pid != program.pid && parent.started <= program.started)
    };
    // The program and everything above it, nearest first.
    let line = |program: &Program| {
        let mut pids = vec![program.pid];
        let mut current = program.clone();
        while let Some(parent) = living_parent(&current) {
            if pids.contains(&parent.pid) {
                break;
            }
            pids.push(parent.pid);
            current = parent.clone();
        }
        pids
    };

    // Even a retained terminal may still have gxserver as a parent and current as a working
    // folder. Only spare those outside the install: a server started from a terminal still
    // needs to stop, especially an older one that can start sessions without the launch lock.
    // sessions_clear has checked that no session program remains in the install.
    let session = |program: &Program| {
        preserve
            && !program
                .executable
                .as_deref()
                .is_some_and(|image| is_inside(image, install_root))
            && line(program).iter().any(|pid| {
                by_pid
                    .get(pid)
                    .is_some_and(|p| p.name.eq_ignore_ascii_case("wmx.exe"))
            })
    };
    let running_from: Vec<u32> = programs
        .iter()
        .filter(|program| program.pid != own_pid && !session(program))
        .filter(|program| {
            program
                .executable
                .as_deref()
                .is_some_and(|executable| is_inside(executable, install_root))
        })
        .map(|program| program.pid)
        .collect();
    let mut ghostex: HashSet<u32> = running_from.iter().copied().collect();
    ghostex.extend(
        programs
            .iter()
            .filter(|program| program.executable.as_deref() == Some(system_ssh))
            .filter(|program| living_parent(program).is_none())
            .map(|program| program.pid),
    );
    // Setup may have been started from a Ghostex terminal.
    let own_line: HashSet<u32> = by_pid
        .get(&own_pid)
        .map(|own| line(own).into_iter().collect())
        .unwrap_or_default();
    let started_by_ghostex = programs
        .iter()
        .filter(|program| {
            !session(program)
                && !running_from.contains(&program.pid)
                && !own_line.contains(&program.pid)
        })
        .filter(|program| line(program).iter().any(|pid| ghostex.contains(pid)))
        .map(|program| (program.pid, program.started))
        .collect();
    Plan {
        running_from,
        started_by_ghostex,
    }
}

fn is_inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('\\'))
}

/// A lowercase path without the `\\?\` prefix or a trailing separator, for prefix checks.
fn comparable_path(path: &Path) -> String {
    let path = path.to_string_lossy().replace('/', "\\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    path.trim_end_matches('\\').to_lowercase()
}

/// The error window's sentences: who uses the folder, and what to do.
pub(crate) fn in_use_text(names: &[String], folder: &Path) -> String {
    const NAMED: usize = 3;
    let folder = folder.display();
    let (who, verb, them) = match names {
        [] => ("Another program".to_string(), "is", "it"),
        [name] => (name.clone(), "is", "it"),
        names if names.len() <= NAMED => {
            let (last, others) = names.split_last().expect("at least two names");
            (format!("{} and {last}", others.join(", ")), "are", "them")
        }
        names => (
            format!(
                "{} and {} more",
                names[..NAMED].join(", "),
                names.len() - NAMED
            ),
            "are",
            "them",
        ),
    };
    format!(
        "{who} {verb} using files in {folder}. Close {them} or restart Windows, then run Setup again"
    )
}

#[cfg(target_os = "windows")]
pub(crate) use windows::{programs_holding, stop_programs_using};

#[cfg(target_os = "windows")]
mod windows {
    use super::{HashMap, HashSet, Path, Program, comparable_path, plan};
    use std::{
        collections::VecDeque,
        fs::{self, OpenOptions},
        os::windows::{fs::OpenOptionsExt as _, io::AsRawHandle as _},
        path::PathBuf,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
        System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };

    const STOP_TIME: Duration = Duration::from_secs(8);
    /// A very large folder is read only this long; its top folders come first.
    const LOOK_TIME: Duration = Duration::from_secs(4);

    /// Stops every program started from `install_root` (the app, gxserver, wmx and their helpers), as Velopack's Setup and Update.exe do, and then what Ghostex started that still holds `replaced`, the folder Setup is about to move.
    pub(crate) fn stop_programs_using(
        install_root: &Path,
        replaced: &Path,
        log: &dyn Fn(&str),
        preserve: bool,
    ) -> bool {
        let root = comparable_path(install_root);
        let ssh = system_ssh();
        let deadline = Instant::now() + STOP_TIME;
        // Kept across rounds: once its starter is stopped, nothing links a program to Ghostex.
        let mut ours: HashMap<u32, u64> = HashMap::new();
        let mut logged = HashSet::new();
        let mut stop = |program: &Program| {
            let stopped = terminate(program.pid);
            if logged.insert((program.pid, program.started)) {
                log(&format!(
                    "Stopping {} ({}): {}",
                    program.executable.as_deref().unwrap_or(&program.name),
                    program.pid,
                    if stopped { "stopped" } else { "failed" }
                ));
            }
        };
        loop {
            let programs = running_programs();
            if preserve && !ghostex_paths::windows_running_programs::sessions_clear(install_root) {
                return false;
            }
            let plan = plan(&programs, &root, &ssh, std::process::id(), preserve);
            ours.extend(&plan.started_by_ghostex);
            for program in &programs {
                if plan.running_from.contains(&program.pid) {
                    stop(program);
                }
            }
            let holders = pids_holding(replaced);
            let on_screen = pids_with_windows();
            let leftovers: Vec<&Program> = programs
                .iter()
                .filter(|program| {
                    holders.contains(&program.pid)
                        && ours.get(&program.pid) == Some(&program.started)
                        && !on_screen.contains(&program.pid)
                })
                .collect();
            for program in &leftovers {
                stop(program);
            }
            // A stopped program is gone a moment later, so the last round finds nothing to stop.
            if (plan.running_from.is_empty() && leftovers.is_empty()) || Instant::now() >= deadline
            {
                return !preserve
                    || ghostex_paths::windows_running_programs::sessions_clear(install_root);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The programs with a file or folder open inside `folder`.
    pub(crate) fn programs_holding(folder: &Path) -> Vec<Program> {
        let holders = pids_holding(folder);
        let mut programs = running_programs();
        programs.retain(|program| holders.contains(&program.pid));
        programs.sort_by_key(|program| program.pid);
        programs
    }

    fn system_ssh() -> String {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        comparable_path(&PathBuf::from(windows).join(r"System32\OpenSSH\ssh.exe"))
    }

    fn running_programs() -> Vec<Program> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

        let Ok(mut system) = System::new() else {
            return Vec::new();
        };
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
        );
        system
            .processes()
            .iter()
            .map(|(pid, process)| Program {
                pid: pid.as_u32(),
                parent: process.parent().map(|parent| parent.as_u32()),
                started: process.start_time(),
                executable: process.exe().map(comparable_path),
                name: process.name().to_string_lossy().into_owned(),
            })
            .collect()
    }

    fn terminate(pid: u32) -> bool {
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if process.is_null() {
                return false;
            }
            let stopped = TerminateProcess(process, 1) != 0;
            CloseHandle(process);
            stopped
        }
    }

    fn pids_holding(folder: &Path) -> HashSet<u32> {
        let deadline = Instant::now() + LOOK_TIME;
        let mut pids = pids_using(folder);
        let mut folders = VecDeque::from([folder.to_path_buf()]);
        while let Some(folder) = folders.pop_front() {
            let Ok(entries) = fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                if Instant::now() >= deadline {
                    return without_self(pids);
                }
                let path = entry.path();
                pids.extend(pids_using(&path));
                // A link or junction (neither counts as a folder here) leads out of the install.
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    folders.push_back(path);
                }
            }
        }
        without_self(pids)
    }

    fn without_self(mut pids: HashSet<u32>) -> HashSet<u32> {
        pids.remove(&std::process::id());
        pids
    }

    /// The programs with this one file or folder open. A working folder counts, which Windows' Restart Manager can't look up.
    fn pids_using(path: &Path) -> HashSet<u32> {
        use windows_sys::{
            Wdk::Storage::FileSystem::{
                FileProcessIdsUsingFileInformation, NtQueryInformationFile,
            },
            Win32::System::IO::IO_STATUS_BLOCK,
        };

        let Ok(file) = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        else {
            return HashSet::new();
        };
        // FILE_PROCESS_IDS_USING_FILE_INFORMATION: a u32 count, padding, then the pids.
        let mut answer = [0_usize; 512];
        let mut status: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
        let result = unsafe {
            NtQueryInformationFile(
                file.as_raw_handle(),
                &mut status,
                answer.as_mut_ptr().cast(),
                std::mem::size_of_val(&answer) as u32,
                FileProcessIdsUsingFileInformation,
            )
        };
        if result < 0 {
            return HashSet::new();
        }
        let count = answer[0] as u32 as usize;
        answer[1..]
            .iter()
            .take(count)
            .map(|pid| *pid as u32)
            .collect()
    }

    fn pids_with_windows() -> HashSet<u32> {
        unsafe extern "system" fn note(window: HWND, pids: LPARAM) -> i32 {
            unsafe {
                if IsWindowVisible(window) != 0 {
                    let mut pid = 0;
                    GetWindowThreadProcessId(window, &mut pid);
                    (*(pids as *mut HashSet<u32>)).insert(pid);
                }
            }
            1
        }
        let mut pids = HashSet::new();
        unsafe {
            EnumWindows(Some(note), &mut pids as *mut HashSet<u32> as LPARAM);
        }
        pids
    }
}

#[cfg(test)]
#[path = "windows_installer_processes_tests.rs"]
mod tests;
