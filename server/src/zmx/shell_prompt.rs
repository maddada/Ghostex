//! Whether a session's terminal waits at its shell's prompt, so a command can be typed there. The
//! answer guards typing into a terminal that may be busy, so whatever can't be read or is unclear
//! counts as busy.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use super::shell_prompt_windows::clear_prompt;

/// `/api/sendSessionText` with `atPromptOnly` found the terminal busy. It promises that nothing was
/// typed (text left at the prompt may be gone), so the caller may type the command elsewhere; after any other error it may have run.
pub(crate) const TERMINAL_BUSY_CODE: &str = "terminalBusy";

/// A command typed a moment ago may not have started yet, and would get the next one as its input.
const SETTLES: Duration = Duration::from_secs(2);
/// Whoever asked may have run it another way by then.
const TOO_LATE: Duration = Duration::from_secs(10);

/// How long the shell may take to show its prompt again after the interrupt.
pub(super) const PROMPT_RETURNS: Duration = Duration::from_secs(3);
pub(super) const PROMPT_POLL: Duration = Duration::from_millis(60);
/// How many looks in a row must find fish at its prompt after a key or the interrupt.
#[cfg(unix)]
const FISH_LOOKS: u32 = 4;
/// Alt+#: fish makes what is typed a comment and enters it.
#[cfg(unix)]
const FISH_COMMENT_LINE: &str = "\u{1b}#";
/// Home and Left: the start of fish's line, or the end of the one above it.
#[cfg(unix)]
const FISH_LINE_START: &str = "\u{1b}[H\u{1b}[D";
/// End.
#[cfg(unix)]
const FISH_LINE_END: &str = "\u{1b}[F";

/// CDXC:Terminal 2026-12-25 WHY:
/// Run in terminal types into a terminal that is already open. Going by the processes in front was not enough: macOS tells nothing about those of root, so `sudo` waiting for a password looked like an empty prompt and would have taken the command as the password, and in `curl … | sh` the program in front is only called `sh`. So the session's own shell must hold the terminal alone, and its line editor must be reading: zsh and bash turn off line mode, echo and the literal-next key while it does, and none of `read`, `read -s` and `read -n1` turns off all three. fish turns off the suspend key instead (3.7 to 4.9), also for its own `read`. Any other shell counts as busy, as does one started inside the first. What this can't tell from a prompt is the line editor itself waiting for something else in the user's own shell: a question asked with it (`vared`, bash's `read -e`, zsh's `select`, fish's `read`), which is cancelled, or an unfinished command (an open quote, a `for` loop), which is dropped like any other text at the prompt (`clear_prompt`).
///
/// SEE-ALSO: shell_prompt_windows.rs, the same for PowerShell.
#[cfg(unix)]
pub(crate) fn zmx_session_is_at_prompt(zmx_name: &str) -> bool {
    shell_in_front(zmx_name).is_some_and(|shell| shell.waits())
}
#[cfg(windows)]
pub(crate) use super::shell_prompt_windows::powershell_waits as zmx_session_is_at_prompt;

/// Whether the session's shell waits at its prompt and nothing else runs in the session, so closing it ends no program.
///
/// CDXC:Terminal 2027-01-01 WHY:
/// A terminal that moves to another computer is closed here, and one with a dev server sent to the background (`npm run dev &`) waits at its prompt like an empty one. Helpers of the prompt itself run all the time and don't count: powerlevel10k's gitstatus, and the workers zsh themes start on a terminal of their own.
#[cfg(unix)]
pub(crate) fn zmx_session_is_idle(zmx_name: &str) -> bool {
    let Some(shell) = shell_in_front(zmx_name).filter(ShellInFront::waits) else {
        return false;
    };
    let Some(tree) = super::read_zmx_session_tree(zmx_name).ok().flatten() else {
        return false;
    };
    let own = |process: &super::SessionProcess| {
        process.pid == tree.root || process.pid == i64::from(shell.pid)
    };
    let on_another_terminal = |process: &super::SessionProcess| {
        let terminal = process.terminal.as_deref();
        terminal.is_some_and(|terminal| terminal != shell.terminal)
    };
    !tree.processes.iter().any(|process| {
        !own(process) && !on_another_terminal(process) && !process.command.contains("gitstatus")
    })
}
/// The console's list has every program on it, in front or not.
#[cfg(windows)]
pub(crate) use super::shell_prompt_windows::powershell_waits as zmx_session_is_idle;

/// The same right before a command is written, in the session's send queue, and with the prompt
/// left empty for it. Of two quick commands only the first passes.
pub(crate) fn zmx_session_takes_command(zmx_name: &str, asked: Instant) -> bool {
    static TYPED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
    let just_typed = TYPED.lock().map_or(true, |mut typed| {
        typed.retain(|_, at| at.elapsed() < SETTLES);
        typed.contains_key(zmx_name)
    });
    if just_typed || asked.elapsed() >= TOO_LATE || !clear_prompt(zmx_name) {
        return false;
    }
    let Ok(mut typed) = TYPED.lock() else {
        return false;
    };
    typed.insert(zmx_name.to_string(), Instant::now());
    true
}

#[cfg(unix)]
struct ShellInFront {
    pid: libc::pid_t,
    terminal: String,
    fish: bool,
}

#[cfg(unix)]
impl ShellInFront {
    /// Whether its line editor reads the terminal with nothing typed ahead.
    fn waits(&self) -> bool {
        line_editor_waits(&self.terminal, self.fish)
    }
}

/// The session's own zsh, bash or fish, if it holds the terminal alone.
#[cfg(unix)]
fn shell_in_front(zmx_name: &str) -> Option<ShellInFront> {
    let tree = super::read_zmx_session_tree(zmx_name).ok().flatten()?;
    let shell = crate::accounts::exit::shell_alone_in_terminal(&tree)?;
    let program = shell.command.split_whitespace().next()?;
    let name = program.rsplit('/').next()?.trim_start_matches('-');
    Some(ShellInFront {
        pid: libc::pid_t::try_from(shell.pid)
            .ok()
            .filter(|pid| *pid > 1)?,
        terminal: shell.terminal.clone()?,
        fish: name == "fish",
    })
    .filter(|_| matches!(name, "zsh" | "bash" | "fish"))
}

/// Drops whatever stands at the prompt, which stays on the screen above the new one. False when the
/// terminal is busy, or when the prompt does not come back in time.
///
/// CDXC:Terminal 2026-12-25 WHY:
/// Nothing tells whether something is typed at a prompt, and Ctrl-U does not always clear it: bash keeps what is right of the cursor, and after Escape in vi mode or on the second line of an open quote the command joined the old text and ran with it. Ctrl-C clears all of these. As a key it goes to whatever is in front by then, so it could stop a program started since the look, and Linux throws away what is typed right after it. The signal goes to the shell alone. The changed screen says that the shell has dealt with it: until then the prompt still looks free, and the command would be dropped with the old text. Something else may have changed it, so the command clears the line once more (`interrupted_prompt_text`).
///
/// CDXC:Terminal 2026-12-28 WHY:
/// fish since 4.4 (not yet in 4.0) wipes the line from the screen when it is interrupted, and the user wants half-typed text to stay there to read. So fish first makes it a comment with its own Alt+#, which leaves it on the screen and in its history. That key toggles: on several lines it also takes the # off a line the user had commented out and runs it, and on an empty prompt it does so with the last comment in the history. So only one line that surely stands there alone gets it (`fish_line`). An empty prompt needs only the interrupt, and with more than one row the terminal counts as busy, so its text stays as it is. A single line that is a comment already is lost from the screen. On an empty prompt the interrupt changes nothing on fish's screen, so there several looks in a row say that fish has dealt with it.
#[cfg(unix)]
fn clear_prompt(zmx_name: &str) -> bool {
    let screen = || super::read_zmx_session_grid_capture(zmx_name).map(|screen| screen.text);
    let Some(shell) = shell_in_front(zmx_name).filter(ShellInFront::waits) else {
        return false;
    };
    let still_in_front = || shell_in_front(zmx_name).is_some_and(|now| now.pid == shell.pid);
    // Waits until `looks` looks in a row find the line editor reading and the screen changed.
    let returns = |before: Option<&str>, looks: u32| {
        let since = Instant::now();
        let mut free = 0;
        while free < looks && since.elapsed() < PROMPT_RETURNS {
            std::thread::sleep(PROMPT_POLL);
            let back = shell.waits()
                && before.is_none_or(|before| screen().is_ok_and(|now| now != before));
            free = if back { free + 1 } else { 0 };
        }
        free == looks && still_in_front()
    };
    if shell.fish {
        let press = |keys: &str| {
            matches!(super::session_chat_zmx_write(zmx_name, keys), Ok(0))
                && returns(None, FISH_LOOKS)
        };
        match fish_line(zmx_name, &press) {
            Some(FishLine::Empty) => {}
            Some(FishLine::OneRow) if press(FISH_COMMENT_LINE) => {}
            _ => return false,
        }
    }
    let Ok(before) = screen() else {
        return false;
    };
    // SAFETY: a signal to a process that was this session's shell a moment ago.
    if !shell.waits() || unsafe { libc::kill(shell.pid, libc::SIGINT) } != 0 {
        return false;
    }
    match shell.fish {
        true => returns(None, FISH_LOOKS),
        false => returns(Some(&before), 2),
    }
}

/// What stands at fish's prompt.
#[cfg(unix)]
enum FishLine {
    Empty,
    OneRow,
    MoreRows,
}

/// Looks where the cursor goes with Home and Left, then with End, which fish binds in its normal
/// and its vi mode. fish may still be busy with a key: then the cursor has not moved, which counts
/// as empty, or it is found in another row.
#[cfg(unix)]
fn fish_line(zmx_name: &str, press: impl Fn(&str) -> bool) -> Option<FishLine> {
    let cursor = || {
        let screen = super::read_zmx_session_grid_capture_vt(zmx_name).ok()?;
        cursor_cell(&screen.text)
    };
    let stood = cursor()?;
    let start = press(FISH_LINE_START).then(cursor)??;
    let end = press(FISH_LINE_END).then(cursor)??;
    let screen = super::read_zmx_session_grid_capture(zmx_name).ok()?;
    let mut below = screen.text.lines().skip(end.0);
    let more_rows = below.any(|row| !row.trim().is_empty())
        || start.0 != stood.0
        || end.0 != stood.0
        || end.1 < start.1;
    Some(match more_rows {
        true => FishLine::MoreRows,
        false if end == start => FishLine::Empty,
        false => FishLine::OneRow,
    })
}

/// The cursor's row and column, from 1: a styled capture of the grid ends with moving it there.
#[cfg(unix)]
fn cursor_cell(styled: &str) -> Option<(usize, usize)> {
    styled.rsplit("\u{1b}[").find_map(|sequence| {
        let (cell, _) = sequence.split_once('H')?;
        let (row, column) = cell.split_once(';')?;
        Some((row.parse().ok()?, column.parse().ok()?))
    })
}

/// Whether a shell's line editor reads the terminal (`ttys003`, `pts/3`) with nothing typed ahead.
#[cfg(unix)]
fn line_editor_waits(terminal: &str, fish: bool) -> bool {
    if terminal.is_empty() || terminal.starts_with('?') {
        return false;
    }
    let path = match terminal.starts_with('/') {
        true => terminal.to_string(),
        false => format!("/dev/{terminal}"),
    };
    let Ok(path) = std::ffi::CString::new(path) else {
        return false;
    };
    // SAFETY: open, two reads of its state and close on a NUL-terminated path; the fd never escapes.
    unsafe {
        let flags = libc::O_RDONLY | libc::O_NOCTTY | libc::O_NONBLOCK;
        let fd = libc::open(path.as_ptr(), flags);
        if fd < 0 {
            return false;
        }
        let mut modes: libc::termios = std::mem::zeroed();
        let mut unread: libc::c_int = 0;
        let read = libc::tcgetattr(fd, &mut modes) == 0
            && libc::ioctl(fd, libc::FIONREAD as _, &mut unread) == 0;
        libc::close(fd);
        read && unread == 0
            && modes.c_lflag & (libc::ICANON | libc::ECHO) == 0
            && modes.c_cc[if fish { libc::VSUSP } else { libc::VLNEXT }]
                == libc::_POSIX_VDISABLE as libc::cc_t
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::io::Write as _;
    use std::os::fd::FromRawFd as _;

    /// bash in a terminal of its own.
    struct Shell {
        pid: libc::pid_t,
        keys: std::fs::File,
        terminal: String,
    }

    impl Shell {
        fn new() -> Self {
            let args = ["/bin/bash", "--norc", "--noprofile", "-i"];
            let args = args.map(|arg| CString::new(arg).unwrap());
            let mut argv = args.iter().map(|arg| arg.as_ptr()).collect::<Vec<_>>();
            argv.push(std::ptr::null());
            let mut fd = 0;
            let mut name = [0 as libc::c_char; 128];
            // SAFETY: the child only calls execv, with arguments made before the fork.
            let pid = unsafe {
                let pid = libc::forkpty(
                    &mut fd,
                    name.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if pid == 0 {
                    libc::execv(argv[0], argv.as_ptr());
                    libc::_exit(127);
                }
                pid
            };
            assert!(pid > 0);
            // SAFETY: forkpty filled `name` and gave `fd` to this process alone.
            let (keys, terminal) = unsafe {
                let name = CStr::from_ptr(name.as_ptr());
                (
                    std::fs::File::from_raw_fd(fd),
                    name.to_string_lossy().into_owned(),
                )
            };
            let mut output = keys.try_clone().unwrap();
            std::thread::spawn(move || std::io::copy(&mut output, &mut std::io::sink()));
            Self {
                pid,
                keys,
                terminal,
            }
        }

        fn comes_to(&self, waits: bool) -> bool {
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(10) {
                if line_editor_waits(&self.terminal, false) == waits {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        }
    }

    impl Drop for Shell {
        fn drop(&mut self) {
            // SAFETY: the child this test started.
            unsafe {
                libc::kill(self.pid, libc::SIGKILL);
                libc::waitpid(self.pid, std::ptr::null_mut(), 0);
            }
        }
    }

    /// A command typed into any of these would be an answer, or a password.
    #[test]
    fn only_a_prompt_takes_a_command() {
        for asks in [
            "read answer",
            "read -s password",
            "read -n1 key",
            "read -s -n1 key",
            "select one in a b; do :; done",
            "cat",
            "echo 'read answer </dev/tty' | sh",
            "(read answer)",
        ] {
            let mut shell = Shell::new();
            assert!(shell.comes_to(true), "no prompt before {asks}");
            shell
                .keys
                .write_all(format!("{asks}\r").as_bytes())
                .unwrap();
            assert!(shell.comes_to(false), "{asks} never started");
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                !line_editor_waits(&shell.terminal, false),
                "{asks} looks like a prompt"
            );
        }
        assert!(!line_editor_waits("", false));
        assert!(!line_editor_waits("ttys-none", false));
    }
}
