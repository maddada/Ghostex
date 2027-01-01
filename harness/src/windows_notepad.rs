//! Waits for the machine's editor on Windows, and knows when Windows 11's own Notepad still holds
//! text the file doesn't have.
//!
//! CDXC:PromptEditor 2027-01-01 WHY:
//! The agent reads its file when the editor call returns. Windows 11's Notepad puts a file into a tab of the Notepad that is already open, and the program just started stays until that tab is closed (11.2609, checked on Windows 11 26200); should a version's start end at once, the open window is waited for instead. Closing the whole window asks nothing: Notepad keeps the unsaved text for its next start, so the agent got the old text back and nobody was told. The person is asked in the terminal then.

use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant, SystemTime};

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

const LOOK_EVERY: Duration = Duration::from_millis(150);
/// A start that ends sooner may have handed the file to a Notepad that was already open.
const QUICK_END: Duration = Duration::from_secs(3);
const KEY_SEQUENCE: Duration = Duration::from_millis(30);
const ESCAPE: u32 = 27;
const ENTER: u32 = 13;
/// Ctrl+G, so that the Ghostex app sees the key and brings the new window to the front.
const OPEN_AGAIN: u32 = 7;
/// `_getwch` has no keyboard to read from.
const NO_KEYBOARD: u32 = 0xffff;

pub(crate) enum Ended {
    With(ExitStatus),
    OpenAgain,
    /// Unsaved text, and nobody to ask.
    NotSaved,
}

/// Notepad's window, as it was when its title last named the file.
struct Seen {
    window: isize,
    unsaved: bool,
    at: SystemTime,
}

impl Seen {
    /// Whether Notepad held text that has not reached the file since.
    fn misses_in(&self, file: &Path) -> bool {
        let saved_since = file
            .metadata()
            .and_then(|file| file.modified())
            .is_ok_and(|saved| saved > self.at);
        self.unsaved && !saved_since
    }
}

pub(crate) fn run(command_args: &[String], cwd: &Path, file: &Path) -> io::Result<Ended> {
    let (program, program_args) = command_args
        .split_first()
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut seen: Option<Seen> = None;
    let mut told = false;
    let started = Instant::now();
    let mut editor = Command::new(program)
        .args(program_args)
        .current_dir(cwd)
        .spawn()?;
    let status = loop {
        if let Some(status) = editor.try_wait()? {
            break status;
        }
        if let Some(now) = look(&name) {
            seen = Some(now);
            if !told {
                told = true;
                eprintln!("Waiting for Notepad: save your text there and close it to go on.");
            }
        }
        std::thread::sleep(LOOK_EVERY);
    };
    // A window takes a moment to go after its program ended. Another editor's end needs no such wait.
    let may_be_notepad = seen.is_some() || started.elapsed() < QUICK_END;
    if may_be_notepad {
        std::thread::sleep(LOOK_EVERY * 4);
    }
    if let Some(now) = look(&name).filter(|_| may_be_notepad) {
        let window = now.window;
        seen = Some(now);
        eprintln!("Waiting for Notepad: save your text there, then close it or press Enter here to go on.");
        forget_keys();
        while is_open(window) {
            if let Some(now) = look(&name) {
                seen = Some(now);
            }
            match key_pressed() {
                // An arrow key or a click can arrive as several keys that begin with this one.
                Some(ESCAPE) => {
                    std::thread::sleep(KEY_SEQUENCE);
                    match key_pressed() {
                        None => break,
                        Some(_) => forget_keys(),
                    }
                }
                Some(ENTER) if seen.as_ref().is_some_and(|seen| seen.misses_in(file)) => {
                    eprintln!("Not saved yet. Save it in Notepad first, or press Esc to go on with the text from before.");
                }
                Some(ENTER) => break,
                _ => {}
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }
    // Only the window's own close keeps text unsaved without a question: a tab's asks.
    if !seen.is_some_and(|seen| !is_open(seen.window) && seen.misses_in(file)) {
        return Ok(Ended::With(status));
    }
    eprintln!(
        "Notepad was closed, but what you wrote is not saved in the file.\n\
         Press Ctrl+G to open it again and save it, or Esc to go on with the text from before."
    );
    forget_keys();
    loop {
        // SAFETY: waits for one key of this console and returns it.
        match unsafe { _getwch() } & 0xffff {
            OPEN_AGAIN => return Ok(Ended::OpenAgain),
            ESCAPE => return Ok(Ended::With(status)),
            NO_KEYBOARD => return Ok(Ended::NotSaved),
            _ => {}
        }
    }
}

unsafe extern "C" {
    fn _kbhit() -> i32;
    fn _getwch() -> u32;
}

fn key_pressed() -> Option<u32> {
    // SAFETY: `_getwch` returns at once when `_kbhit` says a key is waiting.
    unsafe { (_kbhit() != 0).then(|| _getwch() & 0xffff) }
}

/// Keys from before the question are no answer to it.
fn forget_keys() {
    while key_pressed().is_some_and(|key| key != NO_KEYBOARD) {}
}

fn is_open(window: isize) -> bool {
    // SAFETY: only reads; a window that is gone answers 0.
    unsafe { IsWindowVisible(window as HWND) != 0 }
}

/// The window of Windows 11's Notepad whose title names the file now. The title is the open tab's,
/// with a star in front while it holds unsaved text, and can leave the file's ending out where
/// Explorer hides those. The older Notepad asks before it closes.
fn look(name: &str) -> Option<Seen> {
    notepad_windows().into_iter().find_map(|(window, title)| {
        let unsaved = title.starts_with('*');
        let without_ending = Path::new(name).file_stem().and_then(|stem| stem.to_str());
        let names_file = [Some(name), without_ending]
            .into_iter()
            .flatten()
            .filter_map(|name| title.trim_start_matches('*').strip_prefix(name))
            .any(|rest| {
                rest.strip_prefix(' ')
                    .is_some_and(|rest| rest.starts_with(['-', '–', '—']))
            });
        (names_file && is_windows_11_notepad(window)).then(|| Seen {
            window,
            unsaved,
            at: SystemTime::now(),
        })
    })
}

fn is_windows_11_notepad(window: isize) -> bool {
    let mut process = 0u32;
    // SAFETY: only reads; a window that is gone leaves the process at 0.
    unsafe { GetWindowThreadProcessId(window as HWND, &mut process) };
    crate::platform::process::process_image_path(process).is_some_and(|program| {
        program
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case("WindowsApps"))
    })
}

fn notepad_windows() -> Vec<(isize, String)> {
    unsafe extern "system" fn found(window: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the vector below, alive for the whole enumeration.
        let list = unsafe { &mut *(list as *mut Vec<(isize, String)>) };
        // SAFETY: both write at most the length given; a window that is gone answers 0.
        let text = |read: unsafe extern "system" fn(HWND, *mut u16, i32) -> i32| {
            let mut text = [0u16; 512];
            let length = unsafe { read(window, text.as_mut_ptr(), text.len() as i32) };
            String::from_utf16_lossy(&text[..length.max(0) as usize])
        };
        if is_open(window as isize) && text(GetClassNameW) == "Notepad" {
            list.push((window as isize, text(GetWindowTextW)));
        }
        1
    }
    let mut windows = Vec::new();
    // SAFETY: `found` gets this vector, and nothing else uses it meanwhile.
    unsafe {
        EnumWindows(
            Some(found),
            &mut windows as *mut Vec<(isize, String)> as LPARAM,
        )
    };
    windows
}
