//! A secret typed or pasted at a terminal is read without the terminal showing it.

/// The terminal's echo is off for stdin while this lives; dropping it puts the mode back.
///
/// CDXC:Security 2026-11-28 WHY:
/// `ghostex issues linear-key` and `ghostex issues jira` printed the pasted key back, so in a Ghostex pane it stayed in the terminal's history, which every agent can read (`ghostex read-text`) and the phone's terminal view shows. A Ctrl-C while the echo is off needs no handler here: bash, zsh and fish put the terminal's modes back when a foreground job is killed by a signal.
pub(super) struct EchoOff {
    #[cfg(unix)]
    original: libc::termios,
    #[cfg(windows)]
    original: (windows_sys::Win32::Foundation::HANDLE, u32),
}

impl EchoOff {
    /// Turns the echo off; `None` when stdin's terminal mode can't be read or set (the caller only
    /// asks when stdin is a terminal).
    #[cfg(unix)]
    pub(super) fn start() -> Option<Self> {
        // SAFETY: tcgetattr and tcsetattr on stdin with a termios this function owns.
        unsafe {
            let mut original: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut original) != 0 {
                return None;
            }
            let mut hidden = original;
            hidden.c_lflag &= !libc::ECHO;
            (libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &hidden) == 0)
                .then_some(Self { original })
        }
    }

    #[cfg(windows)]
    pub(super) fn start() -> Option<Self> {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
        };
        // SAFETY: the console mode of this process's own stdin handle.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0u32;
            if GetConsoleMode(handle, &mut mode) == 0 {
                return None;
            }
            (SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) != 0).then_some(Self {
                original: (handle, mode),
            })
        }
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        // SAFETY: puts back the mode `start` read from the same stdin.
        #[cfg(unix)]
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.original);
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleMode(self.original.0, self.original.1);
        }
        // The Enter that ended the line was not shown either.
        eprintln!();
    }
}
