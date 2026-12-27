//! Whether a native Windows session waits at PowerShell's prompt (`shell_prompt.rs`).

use std::process::Stdio;
use std::time::Instant;

use crate::agent_hooks::nested_agent::ProcessTable;
use crate::platform::process::background_command;

use super::shell_prompt::{PROMPT_POLL, PROMPT_RETURNS};

/// The hidden verb gxserver runs itself with to look at the console of the shell with the given
/// process id: exit 0 when that shell alone is on it and its line editor reads.
pub const CONSOLE_AT_PROMPT_COMMAND: &str = "__console-at-prompt";
const BUSY_EXIT: i32 = 1;
/// PSReadLine's Ctrl+C: the line stays on the screen and a new prompt comes below it.
const CANCEL_LINE: &str = "\u{3}";

/// CDXC:Terminal 2026-12-28 WHY:
/// Windows has no process group in front, but a console knows which processes are on it and how it is read. PSReadLine turns off line input and Ctrl+C's signal while it waits at the prompt; a running cmdlet, `Read-Host` and `Start-Sleep` have both on, and any other program is on the console's list. A process can look at one console only, so a child of gxserver attaches to the session's. cmd.exe reads its prompt like any other line, so it always counts as busy.
pub(crate) fn powershell_waits(zmx_name: &str) -> bool {
    powershell(zmx_name).is_some_and(console_at_prompt)
}

fn powershell(zmx_name: &str) -> Option<u32> {
    let tree = super::read_zmx_session_tree(zmx_name).ok().flatten()?;
    let shell = u32::try_from(tree.root).ok()?;
    let name = ProcessTable::read().executable_stem(shell)?;
    ["pwsh", "powershell"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
        .then_some(shell)
}

fn console_at_prompt(shell: u32) -> bool {
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    background_command(program)
        .arg(CONSOLE_AT_PROMPT_COMMAND)
        .arg(shell.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Drops whatever stands at the prompt, which stays on the screen above the new one. False when the
/// terminal is busy, or when the prompt does not come back in time.
pub(super) fn clear_prompt(zmx_name: &str) -> bool {
    let screen = || super::read_zmx_session_grid_capture(zmx_name).map(|screen| screen.text);
    let Some(shell) = powershell(zmx_name) else {
        return false;
    };
    let Ok(before) = screen() else {
        return false;
    };
    if !console_at_prompt(shell)
        || !matches!(super::session_chat_zmx_write(zmx_name, CANCEL_LINE), Ok(0))
    {
        return false;
    }
    let sent = Instant::now();
    while sent.elapsed() < PROMPT_RETURNS {
        std::thread::sleep(PROMPT_POLL);
        if screen().is_ok_and(|now| now != before) && console_at_prompt(shell) {
            return true;
        }
    }
    false
}

/// The child of [`CONSOLE_AT_PROMPT_COMMAND`]; answers its exit code.
pub fn run_console_at_prompt_child() -> i32 {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::System::Console::{
        AttachConsole, FreeConsole, GetConsoleMode, GetConsoleProcessList,
        GetNumberOfConsoleInputEvents, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    };
    let Some(shell) = std::env::args()
        .nth(2)
        .and_then(|pid| pid.parse::<u32>().ok())
    else {
        return BUSY_EXIT;
    };
    // SAFETY: plain console calls of this process, which has no other thread and ends right after.
    unsafe {
        FreeConsole();
        if AttachConsole(shell) == 0 {
            return BUSY_EXIT;
        }
        let mut on_console = [0_u32; 8];
        let count = GetConsoleProcessList(on_console.as_mut_ptr(), on_console.len() as u32);
        let me = std::process::id();
        let alone = count == 2 && on_console[..2].contains(&shell) && on_console[..2].contains(&me);
        let Ok(input) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("CONIN$")
        else {
            return BUSY_EXIT;
        };
        let (mut mode, mut unread) = (0, 0);
        let read = GetConsoleMode(input.as_raw_handle() as _, &mut mode) != 0
            && GetNumberOfConsoleInputEvents(input.as_raw_handle() as _, &mut unread) != 0;
        let waits = read && unread == 0 && mode & (ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT) == 0;
        if alone && waits {
            0
        } else {
            BUSY_EXIT
        }
    }
}
