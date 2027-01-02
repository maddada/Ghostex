//! The real program behind a connector's relay (relay.rs): how it starts, and how it ends together
//! with everything it started, also when the relay itself is killed.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! A program never outlives its chat. The relay ends it in order when it can, but a Native chat's host kills the agent's whole process group a second after asking (server/src/acp/child_lifetime.rs), and an agent kills a connector that is slow to end: then something outside the relay has to do it. macOS has no signal for a parent that died, and Linux's reaches only the program itself, not the Node that `npx` started. So the relay forks a keeper before each start: it leads the process group the program joins, reads from a pipe the relay holds, and ends the group when that pipe closes. It makes only system calls, so it needs no other program file and next to no memory. On Windows the program is in a job that Windows ends with the relay.
//! A program starts with the signals blocked that its parent blocks (Rust's `Command` hands them on), and the relay blocks SIGTERM, SIGINT and SIGHUP to wait for them. They are unblocked before the program runs, or it could only be killed.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a program that was told to stop may take to end by itself.
const STOP_WAIT: Duration = Duration::from_secs(3);
/// The same when the chat itself is ending: within the second its host leaves the agent.
pub(crate) const QUICK_STOP_WAIT: Duration = Duration::from_millis(300);
/// How long the last words of a program that no longer reads may take to arrive.
const LAST_WORDS_WAIT: Duration = Duration::from_secs(1);

pub(crate) struct RealProgram {
    child: Child,
    /// To the thread that writes to it, so that a program that stopped reading never holds up the
    /// relay.
    input: Option<mpsc::Sender<Vec<u8>>>,
    group: Group,
}

impl RealProgram {
    /// Its error output is the agent's log of the connector, as it is without the relay. `deaf` is
    /// called when it no longer reads its input.
    pub(crate) fn start(
        command: &str,
        args: &[String],
        deaf: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<(Self, ChildStdout)> {
        let mut group = Group::new()?;
        let mut start = Command::new(program_path(command));
        start
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        group.take_in(&mut start);
        let mut child = start.spawn()?;
        group.has(&child);
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::other("it has no input or output"));
        };
        let (input, lines) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for line in lines {
                if stdin.write_all(&line).and_then(|()| stdin.flush()).is_err() {
                    // One that ended closes its output too, and what it said last counts.
                    std::thread::sleep(LAST_WORDS_WAIT);
                    return deaf();
                }
            }
        });
        let program = Self {
            child,
            input: Some(input),
            group,
        };
        Ok((program, stdout))
    }

    pub(crate) fn send(&self, line: Vec<u8>) {
        if let Some(input) = &self.input {
            let _ = input.send(line);
        }
    }

    /// Closing its input is how a connector is asked to stop; one that doesn't is ended, and what it
    /// started and left behind ends with it.
    pub(crate) fn end(mut self, stopping: &AtomicBool) -> Option<ExitStatus> {
        self.input = None;
        let mut asked = Instant::now();
        let mut told = false;
        loop {
            match self.child.try_wait() {
                Ok(None) => {}
                Ok(status) => return status,
                Err(_) => return None,
            }
            let wait = if stopping.load(Ordering::Relaxed) {
                QUICK_STOP_WAIT
            } else {
                STOP_WAIT
            };
            if asked.elapsed() >= wait {
                if told {
                    self.group.kill();
                    let _ = self.child.kill();
                    return self.child.wait().ok();
                }
                self.group.ask_to_end();
                told = true;
                asked = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// How a program ended, for the agent: its own last words may name keys and go to its log only.
pub(crate) fn how_it_ended(status: Option<ExitStatus>) -> String {
    #[cfg(unix)]
    if let Some(signal) =
        status.and_then(|status| std::os::unix::process::ExitStatusExt::signal(&status))
    {
        return format!("it was ended by signal {signal}");
    }
    match status.and_then(|status| status.code()) {
        Some(code) => format!("it ended with code {code}"),
        None => "it ended".to_string(),
    }
}

/// The program and all it starts.
#[cfg(unix)]
struct Group {
    /// The keeper's process id, which is the group's.
    keeper: libc::pid_t,
    /// Closes with the relay, however that ends.
    _line: std::io::PipeWriter,
}

#[cfg(unix)]
impl Group {
    fn new() -> std::io::Result<Self> {
        use std::os::fd::AsRawFd;
        let (end, line) = std::io::pipe()?;
        // SAFETY: the child makes only system calls until it ends (`keep`).
        let keeper = unsafe { libc::fork() };
        match keeper {
            -1 => Err(std::io::Error::last_os_error()),
            // SAFETY: this is the forked child, with one thread.
            0 => unsafe { keep(end.as_raw_fd()) },
            _ => {
                // The keeper does the same; the group has to be there before the program starts.
                // SAFETY: a plain system call.
                unsafe { libc::setpgid(keeper, keeper) };
                Ok(Self {
                    keeper,
                    _line: line,
                })
            }
        }
    }

    fn take_in(&self, command: &mut Command) {
        use std::os::unix::process::CommandExt;
        command.process_group(self.keeper);
        // SAFETY: the calls are async-signal-safe, and the set is initialised before use.
        unsafe {
            command.pre_exec(|| {
                let mut none: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut none);
                if libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    fn has(&mut self, _child: &Child) {}

    fn signal(&self, signal: libc::c_int) {
        // SAFETY: the keeper isn't reaped before `drop`, so the group's id is still its own.
        unsafe {
            libc::kill(-self.keeper, signal);
        }
    }

    /// The keeper blocks this signal.
    fn ask_to_end(&self) {
        self.signal(libc::SIGTERM);
    }

    fn kill(&self) {
        self.signal(libc::SIGKILL);
    }
}

#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
        // SAFETY: the keeper is this process's own child, reaped only here.
        unsafe {
            while libc::waitpid(self.keeper, std::ptr::null_mut(), 0) == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
            {}
        }
    }
}

/// The keeper: waits until the relay's end of `line` closes, then ends its own process group.
#[cfg(unix)]
unsafe fn keep(line: libc::c_int) -> ! {
    // SAFETY: only async-signal-safe calls, on values of this function's own.
    unsafe {
        let mut all: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        libc::sigprocmask(libc::SIG_SETMASK, &all, std::ptr::null_mut());
        libc::setpgid(0, 0);
        // The agent's pipes end with the relay, and so must the relay's own end of this one.
        for file in 0..1024 {
            if file != line {
                libc::close(file);
            }
        }
        let mut byte = 0u8;
        while libc::read(line, (&raw mut byte).cast(), 1) == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
        {}
        libc::kill(0, libc::SIGTERM);
        libc::poll(std::ptr::null_mut(), 0, 1000);
        libc::kill(0, libc::SIGKILL);
        libc::_exit(0)
    }
}

#[cfg(windows)]
struct Group {
    job: Option<std::os::windows::io::OwnedHandle>,
}

#[cfg(windows)]
impl Group {
    fn new() -> std::io::Result<Self> {
        Ok(Self { job: None })
    }

    fn take_in(&self, command: &mut Command) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    fn has(&mut self, child: &Child) {
        self.job = crate::windows_job::ends_with_this_process(child);
    }

    /// Windows has no signal that asks.
    fn ask_to_end(&mut self) {
        self.kill();
    }

    fn kill(&mut self) {
        self.job = None;
    }
}

#[cfg(unix)]
fn program_path(command: &str) -> PathBuf {
    PathBuf::from(command)
}

/// `npx` is `npx.cmd` on Windows, which only a shell finds without its ending. npm puts a shell
/// script called just `npx` beside it, which Windows cannot start, so a file without an ending is
/// never taken (as in server/src/platform/live_path.rs), and neither is one in the current folder.
#[cfg(windows)]
fn program_path(command: &str) -> PathBuf {
    let plain = PathBuf::from(command);
    let endings = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    let endings: Vec<&str> = endings
        .split(';')
        .map(str::trim)
        .filter(|ending| ending.starts_with('.'))
        .collect();
    let has_one = plain
        .extension()
        .and_then(|own| own.to_str())
        .is_some_and(|own| {
            endings
                .iter()
                .any(|ending| ending[1..].eq_ignore_ascii_case(own))
        });
    let names: Vec<String> = if has_one {
        vec![command.to_string()]
    } else {
        endings
            .iter()
            .map(|ending| format!("{command}{ending}"))
            .collect()
    };
    let folders: Vec<PathBuf> = if plain.components().count() > 1 {
        vec![PathBuf::new()]
    } else {
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .filter(|folder| folder.is_absolute())
            .collect()
    };
    folders
        .iter()
        .flat_map(|folder| names.iter().map(|name| folder.join(name)))
        .find(|path| path.is_file())
        .unwrap_or(plain)
}
