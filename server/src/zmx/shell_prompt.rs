//! Whether a session's terminal waits at its shell's prompt, so a command can be typed there. The
//! answer guards typing into a terminal that may be busy, so whatever can't be read or is unclear
//! counts as busy.

#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::sync::{LazyLock, Mutex};
#[cfg(unix)]
use std::time::Duration;
use std::time::Instant;

/// `/api/sendSessionText` with `atPromptOnly` found the terminal busy. It promises that nothing was
/// typed, so the caller may type the command somewhere else; after any other error it may have run.
pub(crate) const TERMINAL_BUSY_CODE: &str = "terminalBusy";

/// A command typed a moment ago may not have started yet, and would get the next one as its input.
#[cfg(unix)]
const SETTLES: Duration = Duration::from_secs(2);
/// Whoever asked may have run it another way by then.
#[cfg(unix)]
const TOO_LATE: Duration = Duration::from_secs(10);

/// CDXC:Terminal 2026-12-25 WHY:
/// Run in terminal types into a terminal that is already open. Going by the processes in front was not enough: macOS tells nothing about those of root, so `sudo` waiting for a password looked like an empty prompt and would have taken the command as the password, and in `curl … | sh` the program in front is only called `sh`. So the session's own shell must hold the terminal alone, and its line editor must be reading: zsh and bash turn off line mode, echo and the literal-next key while it does, and none of `read`, `read -s` and `read -n1` turns off all three. A shell that does it otherwise counts as busy, as does another shell started inside the first. What this can't tell from a prompt is the line editor itself waiting for something else in the user's own shell: a question asked with it (`vared`, bash's `read -e`, zsh's `select`), or an unfinished command (an open quote, a `for` loop), which the typed command would join.
///
/// `Some(false)` when busy, `None` where a terminal has no such state to read (Windows).
pub(crate) fn zmx_session_is_at_prompt(zmx_name: &str) -> Option<bool> {
    #[cfg(unix)]
    {
        let tree = super::read_zmx_session_tree(zmx_name).ok().flatten();
        let terminal = tree.and_then(|tree| crate::accounts::exit::shell_owning_terminal(&tree));
        Some(terminal.is_some_and(|terminal| line_editor_waits(&terminal)))
    }
    #[cfg(not(unix))]
    {
        let _ = zmx_name;
        None
    }
}

/// The same right before a command is written, in the session's send queue. Of two quick commands
/// only the first passes.
pub(crate) fn zmx_session_takes_command(zmx_name: &str, asked: Instant) -> bool {
    #[cfg(unix)]
    {
        static TYPED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
        let Ok(mut typed) = TYPED.lock() else {
            return false;
        };
        typed.retain(|_, at| at.elapsed() < SETTLES);
        if asked.elapsed() >= TOO_LATE
            || typed.contains_key(zmx_name)
            || zmx_session_is_at_prompt(zmx_name) != Some(true)
        {
            return false;
        }
        typed.insert(zmx_name.to_string(), Instant::now());
        true
    }
    #[cfg(not(unix))]
    {
        let _ = (zmx_name, asked);
        false
    }
}

/// Whether a shell's line editor reads the terminal (`ttys003`, `pts/3`) with nothing typed ahead.
#[cfg(unix)]
fn line_editor_waits(terminal: &str) -> bool {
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
            && modes.c_cc[libc::VLNEXT] == libc::_POSIX_VDISABLE as libc::cc_t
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
                if line_editor_waits(&self.terminal) == waits {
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
                !line_editor_waits(&shell.terminal),
                "{asks} looks like a prompt"
            );
        }
        assert!(!line_editor_waits(""));
        assert!(!line_editor_waits("ttys-none"));
    }
}
