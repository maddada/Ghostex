//! For a measuring copy on somebody's own Windows computer; never merged. The copy sends no input,
//! so any input the system hears is a person: the copy and everything started from its folder close
//! at once. Lives inside the app, so nothing outside has to stay alive for it.
//!
//! GHOSTEX_TEST_GUARD        the copy's folder; without it nothing here runs
//! GHOSTEX_TEST_GUARD_INPUT  the tick of the last input as the script read it before the start
//! GHOSTEX_TEST_GUARD_MOST   seconds after which the copy closes whatever happens (default 900)

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

fn last_input() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the structure and its size match.
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.dwTime)
}

fn setting(name: &str) -> Option<u32> {
    std::env::var(name).ok()?.trim().parse().ok()
}

pub(crate) fn start() {
    let Some(root) = std::env::var_os("GHOSTEX_TEST_GUARD").filter(|root| !root.is_empty()) else {
        return;
    };
    let root = PathBuf::from(root);
    let first = setting("GHOSTEX_TEST_GUARD_INPUT").or_else(last_input);
    let most = Duration::from_secs(setting("GHOSTEX_TEST_GUARD_MOST").unwrap_or(900) as u64);
    let guard = std::thread::Builder::new()
        .name("test-guard".into())
        .spawn({
            let root = root.clone();
            move || {
                let started = Instant::now();
                let why = loop {
                    if last_input() != first {
                        break "input";
                    }
                    if root.join("stop.txt").exists() {
                        break "asked";
                    }
                    if started.elapsed() > most {
                        break "time";
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                close(&root, why, started);
            }
        });
    if guard.is_err() {
        close(&root, "no guard", Instant::now());
    }
}

fn close(root: &Path, why: &str, started: Instant) {
    let after = started.elapsed().as_secs_f32();
    let _ = std::fs::write(
        root.join("closed.txt"),
        format!("{why} after {after:.2} s\n"),
    );
    // Twice: a process that was just starting another one.
    for _ in 0..2 {
        end_processes_of(root);
        std::thread::sleep(Duration::from_millis(150));
    }
    std::process::exit(0);
}

struct Running {
    pid: u32,
    parent: u32,
    started: u64,
    ours: bool,
}

/// Ends the processes whose program lies in `root` and what those started (shells in terminals),
/// except this one. A child counts only when it started after its living parent: Windows hands out
/// process numbers again, and somebody else's program must never be taken for one of ours.
fn end_processes_of(root: &Path) {
    let inside = format!("{}\\", root.to_string_lossy().trim_end_matches('\\')).to_lowercase();
    let mut all = running(&inside);
    loop {
        let found: Vec<usize> = (0..all.len())
            .filter(|&i| !all[i].ours && all[i].started > 0)
            .filter(|&i| {
                all.iter().any(|parent| {
                    parent.ours
                        && parent.pid == all[i].parent
                        && parent.started > 0
                        && parent.started <= all[i].started
                })
            })
            .collect();
        if found.is_empty() {
            break;
        }
        for i in found {
            all[i].ours = true;
        }
    }
    for process in all.iter().filter(|process| process.ours) {
        if process.pid == std::process::id() {
            continue;
        }
        // SAFETY: the handle is opened and closed here.
        unsafe {
            let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
            let handle = OpenProcess(rights, 0, process.pid);
            if !handle.is_null() {
                if started_at(handle) == process.started {
                    TerminateProcess(handle, 0);
                }
                CloseHandle(handle);
            }
        }
    }
}

fn started_at(process: HANDLE) -> u64 {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut made, mut left, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: four structures of the kind it fills.
    if unsafe { GetProcessTimes(process, &mut made, &mut left, &mut kernel, &mut user) } == 0 {
        return 0;
    }
    (made.dwHighDateTime as u64) << 32 | made.dwLowDateTime as u64
}

fn running(inside: &str) -> Vec<Running> {
    let mut found = Vec::new();
    // SAFETY: every handle opened here is closed here, and the buffers match their sizes.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all, &mut entry) != 0;
        while more {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
            if entry.th32ProcessID != 0 && !process.is_null() {
                let mut name = [0u16; 1024];
                let mut length = name.len() as u32;
                let known =
                    QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut length) != 0;
                let path = OsString::from_wide(&name[..length as usize]);
                found.push(Running {
                    pid: entry.th32ProcessID,
                    parent: entry.th32ParentProcessID,
                    started: started_at(process),
                    ours: known && path.to_string_lossy().to_lowercase().starts_with(inside),
                });
            }
            if !process.is_null() {
                CloseHandle(process);
            }
            more = Process32NextW(all, &mut entry) != 0;
        }
        CloseHandle(all);
    }
    found
}
