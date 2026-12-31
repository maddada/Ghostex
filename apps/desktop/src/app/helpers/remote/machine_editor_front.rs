//! Ctrl+G on Windows with the machine's own editor (Notepad): its window comes in front of Ghostex.

use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
};

/// The agent writes its prompt to a file and starts two programs before the editor's window is there.
const LONGEST_START: Duration = Duration::from_secs(15);

#[derive(Clone, PartialEq, Eq, Hash)]
struct OpenWindow {
    handle: isize,
    process: u32,
    /// Part of what makes a window new: Notepad can open the file as a tab of a window it already has.
    title: String,
}

/// CDXC:PromptEditor 2026-12-31 WHY:
/// The machine's editor is started by a program inside the terminal, and Windows lets only the app in front give the front away. Notepad therefore opened behind Ghostex, and Ctrl+G seemed to do nothing. Ghostex hands the front over itself, and only while it still has it: whoever went to another app meanwhile stays there.
pub(crate) struct MachineEditorWatch {
    known: HashSet<OpenWindow>,
    pressed_at: u64,
}

impl MachineEditorWatch {
    /// Call before the key goes to the terminal: every window open now is not the editor's.
    pub(crate) fn before_key() -> Self {
        Self {
            known: open_windows().into_iter().collect(),
            pressed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
        }
    }

    pub(crate) fn bring_forward_when_open(mut self) {
        std::thread::spawn(move || {
            let deadline = Instant::now() + LONGEST_START;
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
                if another_app_is_in_front() {
                    return;
                }
                let new: Vec<_> = open_windows()
                    .into_iter()
                    .filter(|window| !self.known.contains(window))
                    .collect();
                if new.is_empty() {
                    continue;
                }
                let Some(programs) = Programs::running() else {
                    return;
                };
                for window in new {
                    if programs.opened_by_prompt_editor(window.process, self.pressed_at) {
                        // SAFETY: a window that is gone by now makes this answer 0.
                        unsafe { SetForegroundWindow(window.handle as HWND) };
                        return;
                    }
                    self.known.insert(window);
                }
            }
        });
    }
}

struct Programs(System);

impl Programs {
    fn running() -> Option<Self> {
        let mut system = System::new().ok()?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        Some(Self(system))
    }

    /// Whether the window belongs to an editor that `ghostex prompt-editor` started after the key.
    /// A Notepad that already ran takes the file over from the one just started, so it counts
    /// while such a `ghostex` runs.
    fn opened_by_prompt_editor(&self, process: u32, pressed_at: u64) -> bool {
        let started_after_key = |process: &sysinfo::Process| {
            process.name().eq_ignore_ascii_case("ghostex.exe") && process.start_time() >= pressed_at
        };
        let mut next = Some(Pid::from_u32(process));
        // Windows reuses process ids, so the parents can form a circle.
        for _ in 0..16 {
            let Some(process) = next.and_then(|pid| self.0.process(pid)) else {
                break;
            };
            if started_after_key(process) {
                return true;
            }
            next = process.parent();
        }
        self.0
            .process(Pid::from_u32(process))
            .is_some_and(|process| process.name().eq_ignore_ascii_case("notepad.exe"))
            && self.0.processes().values().any(started_after_key)
    }
}

/// Nothing in front counts as Ghostex: Windows has a moment without one while the front changes.
fn another_app_is_in_front() -> bool {
    // SAFETY: only reads; a window that is gone by now leaves the process at 0.
    unsafe {
        let front = GetForegroundWindow();
        let mut process = 0u32;
        !front.is_null()
            && GetWindowThreadProcessId(front, &mut process) != 0
            && process != std::process::id()
    }
}

/// The windows of other programs that a person can see and that belong to no other window.
fn open_windows() -> Vec<OpenWindow> {
    unsafe extern "system" fn found(handle: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the vector below, alive for the whole enumeration.
        let list = unsafe { &mut *(list as *mut Vec<OpenWindow>) };
        let mut process = 0u32;
        // SAFETY: only reads; a window that is gone by now makes these answer nothing.
        let shows = unsafe {
            GetWindowThreadProcessId(handle, &mut process);
            IsWindowVisible(handle) != 0
                && IsIconic(handle) == 0
                && GetWindow(handle, GW_OWNER).is_null()
        };
        if shows && process != std::process::id() {
            let mut title = [0u16; 512];
            // SAFETY: writes at most `title.len()` characters.
            let length = unsafe { GetWindowTextW(handle, title.as_mut_ptr(), title.len() as i32) };
            list.push(OpenWindow {
                handle: handle as isize,
                process,
                title: String::from_utf16_lossy(&title[..length.max(0) as usize]),
            });
        }
        1
    }
    let mut windows = Vec::new();
    // SAFETY: `found` gets this vector, and nothing else uses it meanwhile.
    unsafe { EnumWindows(Some(found), &mut windows as *mut Vec<OpenWindow> as LPARAM) };
    windows
}
