//! Ctrl+G on Windows with the machine's own editor (Notepad): its window comes in front of Ghostex.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
};

use crate::support_logs::{self, GpuiSupportLog};

/// The agent writes its prompt to a file and starts two programs before the editor's window is there.
const LONGEST_START: Duration = Duration::from_secs(15);
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// A window counts as in front once this many looks in a row find it there: while a program
/// starts, the front can change hands for a moment, and a new window can lose it again.
const LOOKS_TO_SETTLE: u32 = 3;
/// How long Windows is asked again for an editor window that does not stay in front.
const LONGEST_HANDOVER: Duration = Duration::from_secs(2);

/// When the newest key came, while a watch runs. A key during a watch only gives that one more
/// time: pressed twice because Notepad is slow, the editor still belongs to the first key.
static RUNNING: Mutex<Option<Instant>> = Mutex::new(None);

fn running() -> MutexGuard<'static, Option<Instant>> {
    RUNNING.lock().unwrap_or_else(|error| error.into_inner())
}

/// Ends the watch, unless a key came since it read `newest_key`.
fn ends(newest_key: Option<Instant>) -> bool {
    let mut running = running();
    let ends = *running == newest_key;
    if ends {
        *running = None;
    }
    ends
}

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
    other_new_windows: u32,
}

impl MachineEditorWatch {
    /// Call as the key goes to the terminal, before a program can have started: every window open
    /// now is not the editor's.
    pub(crate) fn start_at_key() {
        if running().replace(Instant::now()).is_some() {
            return;
        }
        let watch = Self {
            known: open_windows().into_iter().collect(),
            pressed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
            other_new_windows: 0,
        };
        std::thread::spawn(move || watch.run());
    }

    fn run(mut self) {
        let (outcome, asked) = self.bring_forward_when_open();
        support_logs::append_always(
            GpuiSupportLog::HostLifecycle,
            "gpui.machineEditor.front",
            serde_json::json!({
                "outcome": outcome,
                "asked": asked,
                "otherNewWindows": self.other_new_windows,
            }),
        );
    }

    /// How it ended, and how often Windows was asked to put the editor in front.
    fn bring_forward_when_open(&mut self) -> (&'static str, u32) {
        let mut editor: Option<(isize, Instant)> = None;
        let (mut asked, mut editor_looks, mut away_looks) = (0, 0, 0);
        loop {
            std::thread::sleep(LOOK_EVERY);
            let newest_key = *running();
            // A program can show a short-lived window before its real one.
            // SAFETY: only reads; a window that is gone answers 0.
            if editor.is_some_and(|(handle, _)| unsafe { IsWindowVisible(handle as HWND) } == 0) {
                editor = None;
                editor_looks = 0;
            }
            let (over, outcome) = match editor {
                Some((_, found)) => (
                    found.elapsed() >= LONGEST_HANDOVER,
                    "the editor did not stay in front",
                ),
                None => (
                    newest_key.is_none_or(|key| key.elapsed() >= LONGEST_START),
                    "no editor window",
                ),
            };
            if over && ends(newest_key) {
                return (outcome, asked);
            }
            let front = window_in_front();
            if let Some((handle, _)) = editor
                && front.is_some_and(|(front, _)| front == handle)
            {
                away_looks = 0;
                editor_looks += 1;
                if editor_looks >= LOOKS_TO_SETTLE && ends(newest_key) {
                    return ("in front", asked);
                }
                continue;
            }
            editor_looks = 0;
            if is_another_app(front) {
                away_looks += 1;
                if away_looks >= LOOKS_TO_SETTLE && ends(newest_key) {
                    return ("another app is in front", asked);
                }
                continue;
            }
            away_looks = 0;
            if editor.is_none() {
                editor = self
                    .new_editor_window()
                    .map(|handle| (handle, Instant::now()));
            }
            // The look at the programs took a moment, so the front is read again.
            if let Some((handle, _)) = editor
                && !is_another_app(window_in_front())
            {
                asked += 1;
                // SAFETY: a window that is gone by now makes this answer 0.
                unsafe { SetForegroundWindow(handle as HWND) };
            }
        }
    }

    fn new_editor_window(&mut self) -> Option<isize> {
        let new: Vec<_> = open_windows()
            .into_iter()
            .filter(|window| !self.known.contains(window))
            .collect();
        if new.is_empty() {
            return None;
        }
        let programs = Programs::since(self.pressed_at)?;
        for window in new {
            if programs.opened_by_prompt_editor(window.process) {
                return Some(window.handle);
            }
            self.other_new_windows += 1;
            self.known.insert(window);
        }
        None
    }
}

struct Programs {
    system: System,
    /// The `ghostex prompt-editor` runs that began after the key. Agents run `ghostex` for much
    /// else, and a window one of those opens has nothing to do with the key.
    prompt_editors: HashSet<Pid>,
}

impl Programs {
    fn since(pressed_at: u64) -> Option<Self> {
        let mut system = System::new().ok()?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let recent: Vec<Pid> = system
            .processes()
            .iter()
            .filter(|(_, process)| {
                process.name().eq_ignore_ascii_case("ghostex.exe")
                    && process.start_time() >= pressed_at
            })
            .map(|(pid, _)| *pid)
            .collect();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&recent),
            false,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
        );
        let prompt_editors = recent
            .into_iter()
            .filter(|pid| {
                system
                    .process(*pid)
                    .and_then(|process| process.cmd().get(1))
                    .is_some_and(|verb| verb == "prompt-editor")
            })
            .collect();
        Some(Self {
            system,
            prompt_editors,
        })
    }

    /// Whether the window belongs to an editor that one of those runs started. A Notepad that
    /// already ran takes the file over from the one just started, so it counts while one runs.
    fn opened_by_prompt_editor(&self, process: u32) -> bool {
        let Some(window_owner) = self.system.process(Pid::from_u32(process)) else {
            return false;
        };
        let mut program = window_owner;
        for _ in 0..16 {
            if self.prompt_editors.contains(&program.pid()) {
                return true;
            }
            // Windows reuses process ids: a parent that began later is another program.
            let Some(parent) = program
                .parent()
                .and_then(|parent| self.system.process(parent))
                .filter(|parent| parent.start_time() <= program.start_time())
            else {
                break;
            };
            program = parent;
        }
        !self.prompt_editors.is_empty() && window_owner.name().eq_ignore_ascii_case("notepad.exe")
    }
}

/// The window in front and the program it belongs to.
fn window_in_front() -> Option<(isize, u32)> {
    // SAFETY: only reads; a window that is gone by now leaves the process at 0.
    unsafe {
        let front = GetForegroundWindow();
        let mut process = 0u32;
        (!front.is_null() && GetWindowThreadProcessId(front, &mut process) != 0)
            .then_some((front as isize, process))
    }
}

/// Nothing in front counts as Ghostex: Windows has a moment without one while the front changes.
fn is_another_app(front: Option<(isize, u32)>) -> bool {
    front.is_some_and(|(_, process)| process != std::process::id())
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
