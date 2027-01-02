//! The runner: a small `ghostex` process between an agent's command and gxserver. The agent's own
//! `ghostex wait` starts it, so it has that agent's sandbox, environment and folder, and it leaves
//! the agent's process tree, so the agent can be stopped. It writes the output and how the command
//! ended into the folder gxserver made, and needs neither gxserver nor a token for it.

/// Whether these arguments of a `ghostex` process make it a runner.
pub(crate) fn is_runner_arguments(arguments: &[String]) -> bool {
    arguments
        .get(1)
        .is_some_and(|word| word == super::RUNNER_COMMAND)
}

/// Whether the command deletes something. Ghostex asks the agent's supervisor or the user about
/// those (acp/delete_check.rs), which it can't for a command that has left the agent.
pub fn deletes(program: &[String]) -> bool {
    use crate::acp::delete_check::is_delete_command;
    // With an argument vector we can skip Git's global options and their values before
    // passing the subcommand to the normal check. A folder name can be several words.
    if let Some((name, mut args)) = program.split_first() {
        if std::path::Path::new(name)
            .file_name()
            .is_some_and(|file| file == "git")
        {
            while let Some((option, rest)) = args.split_first() {
                if !option.starts_with('-') {
                    break;
                }
                args = match option.as_str() {
                    "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env" => {
                        rest.get(1..).unwrap_or_default()
                    }
                    _ => rest,
                };
            }
            if is_delete_command(&format!("git {}", args.join(" "))) {
                return true;
            }
        }
    }
    // A script after `bash -c` is one argument, so one with several words is looked at by itself too.
    is_delete_command(&program.join(" "))
        || program
            .iter()
            .any(|part| part.contains(char::is_whitespace) && is_delete_command(part))
}

#[cfg(not(unix))]
pub fn run(_args: &[String]) -> i32 {
    eprintln!("This command is only used by Ghostex itself.");
    2
}

#[cfg(unix)]
pub use unix::{run, start};

#[cfg(unix)]
mod unix {
    use std::fs::{File, OpenOptions};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::super::endpoint::INSTEAD;
    use super::super::message::Ending;
    use super::super::{GO, HEARD, NOT_STARTED, OUTPUT_FILE, RESULT_FILE, RUNNER_COMMAND, STARTED};
    use crate::ghostex_cli::launchers::{cli_command, running_program};
    use crate::platform::orphans;
    use crate::session_details::{end_kept_processes, KeptEnd};

    const TICK: Duration = Duration::from_millis(400);
    /// How long a command gets to end by itself after it was asked to.
    const GRACE: Duration = Duration::from_secs(5);
    /// How long what it left running gets after it ended.
    const LEFTOVER_GRACE: Duration = Duration::from_secs(2);

    static ASKED_TO_END: AtomicBool = AtomicBool::new(false);

    extern "C" fn end_was_asked(_signal: libc::c_int) {
        ASKED_TO_END.store(true, Ordering::Release);
    }

    extern "C" fn nothing(_signal: libc::c_int) {}

    /// Starts the runner for the kept command `id`. It waits for [`GO`] on its input before it
    /// starts anything, and answers on its output.
    pub fn start(
        id: &str,
        folder: &Path,
        seconds: u64,
        program: &[String],
    ) -> std::io::Result<Child> {
        let mut command = cli_command(&running_program()?);
        command
            .args([RUNNER_COMMAND, id])
            .arg(folder)
            .arg(seconds.to_string())
            .arg("--")
            .args(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: both calls are async-signal-safe and touch only the new process.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                close_the_rest_on_exec();
                Ok(())
            });
        }
        command.spawn()
    }

    /// The agent's tool waits for the end of pipes the runner would otherwise hold open.
    fn close_the_rest_on_exec() {
        #[cfg(target_os = "linux")]
        // SAFETY: a plain system call on this process's own descriptors.
        unsafe {
            if libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_uint,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) == 0
            {
                return;
            }
        }
        for fd in 3..1024 {
            // SAFETY: a descriptor that isn't open only makes the call fail.
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
    }

    fn take_signals() {
        // A handler and not "ignore": the command starts with the defaults again.
        // SAFETY: the handlers only store to an atomic, or do nothing.
        unsafe {
            let end = end_was_asked as extern "C" fn(libc::c_int) as libc::sighandler_t;
            let nothing = nothing as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::signal(libc::SIGTERM, end);
            libc::signal(libc::SIGHUP, nothing);
            libc::signal(libc::SIGINT, nothing);
            libc::signal(libc::SIGPIPE, nothing);
        }
    }

    fn asked_to_end() -> bool {
        ASKED_TO_END.load(Ordering::Acquire)
    }

    fn line_of(input: &mut impl BufRead) -> Option<String> {
        let mut line = String::new();
        (input.read_line(&mut line).ok()? > 0).then(|| line.trim_end().to_string())
    }

    pub fn run(args: &[String]) -> i32 {
        let [_id, folder, seconds, separator, program @ ..] = args else {
            eprintln!("This command is only used by Ghostex itself.");
            return 2;
        };
        let (Ok(seconds), true, false) = (
            seconds.parse::<u64>(),
            separator == "--",
            program.is_empty(),
        ) else {
            return 2;
        };
        take_signals();
        orphans::take_in();
        let folder = PathBuf::from(folder);
        let mut input = BufReader::new(std::io::stdin());
        let say = |line: &str| {
            let mut output = std::io::stdout();
            writeln!(output, "{line}").and_then(|()| output.flush())
        };
        if line_of(&mut input).as_deref() != Some(GO) {
            return not_started(&folder, "`ghostex wait` ended before it was started.");
        }
        if asked_to_end() {
            return i32::from(write_ending(&folder, &Ending::Stopped).is_err());
        }
        let began = (Instant::now(), chrono::Utc::now().timestamp_millis());
        let child = match spawn(&folder, program) {
            Ok(child) => child,
            Err(why) => {
                let _ = say(&format!("{NOT_STARTED}{why}"));
                // Said to the agent already, unless nobody listens any more.
                return match line_of(&mut input).as_deref() {
                    Some(HEARD) => 1,
                    _ => not_started(&folder, &why),
                };
            }
        };
        let _ = say(STARTED);
        drop(input);
        leave_stdio();
        let ending = watch(child, began, seconds);
        i32::from(write_ending(&folder, &ending).is_err())
    }

    fn not_started(folder: &Path, why: &str) -> i32 {
        let _ = write_ending(
            folder,
            &Ending::NotStarted {
                why: why.to_string(),
            },
        );
        1
    }

    fn spawn(folder: &Path, program: &[String]) -> Result<Child, String> {
        // An agent's sandbox may let it write to its project only, and this process is in it too.
        let (output, errors) = OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(folder.join(OUTPUT_FILE))
            .and_then(|file| Ok((file.try_clone()?, file)))
            .map_err(|error| {
                format!(
                    "This agent can't write to {}, where Ghostex keeps the output ({error}). Nothing was started. {INSTEAD}",
                    folder.display()
                )
            })?;
        let mut command = Command::new(&program[0]);
        command
            .args(&program[1..])
            .stdin(Stdio::null())
            .stdout(output)
            .stderr(errors)
            .process_group(0);
        #[cfg(target_os = "linux")]
        {
            let runner = std::process::id();
            // SAFETY: async-signal-safe calls on the new process only.
            unsafe {
                command.pre_exec(move || {
                    // A runner that is killed takes its command along, so none runs unseen.
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong);
                    if libc::getppid() as u32 != runner {
                        libc::_exit(1);
                    }
                    Ok(())
                });
            }
        }
        command
            .spawn()
            .map_err(|error| format!("{} could not be started: {error}", program[0]))
    }

    /// Nothing of this process may keep a pipe of the agent's tool open.
    fn leave_stdio() {
        if let Ok(null) = OpenOptions::new().read(true).write(true).open("/dev/null") {
            use std::os::fd::AsRawFd;
            for fd in 0..=2 {
                // SAFETY: both descriptors are open and this process's own.
                unsafe {
                    libc::dup2(null.as_raw_fd(), fd);
                }
            }
        }
    }

    fn ending_of(status: ExitStatus) -> Ending {
        match (status.code(), status.signal()) {
            (Some(code), _) => Ending::Exited { code },
            (None, Some(signal)) => Ending::Signal { signal },
            (None, None) => Ending::Exited { code: 1 },
        }
    }

    fn watch(mut child: Child, began: (Instant, i64), seconds: u64) -> Ending {
        let limit = Duration::from_secs(seconds);
        let until_ms = began.1 + limit.as_millis() as i64;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    // End leftovers in this session, leaving independent services running.
                    end_kept_processes(KeptEnd::Finished, LEFTOVER_GRACE);
                    return ending_of(status);
                }
                Ok(None) => {}
                Err(_) => return Ending::Stopped,
            }
            // By both clocks: the time the computer slept counts too, as the chat shows the time of
            // day it waits until.
            let over =
                began.0.elapsed() >= limit || chrono::Utc::now().timestamp_millis() >= until_ms;
            if asked_to_end() || over {
                return stop(
                    child,
                    if over {
                        Ending::Deadline
                    } else {
                        Ending::Stopped
                    },
                );
            }
            orphans::reap(child.id());
            std::thread::sleep(TICK);
        }
    }

    /// Ends the command because it was asked for or its time is over, with everything it started;
    /// on Linux what left this session comes to this process when its parent ends.
    fn stop(mut child: Child, why: Ending) -> Ending {
        end_kept_processes(KeptEnd::Stopped, GRACE);
        // Whatever it is called, this one is this process's own child to end.
        let _ = child.kill();
        let _ = child.wait();
        why
    }

    /// Whole or not at all: gxserver reads the file while this may still be writing it.
    fn write_ending(folder: &Path, ending: &Ending) -> std::io::Result<()> {
        let new = folder.join("result.new");
        let mut file: File = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&serde_json::to_vec(ending)?)?;
        file.sync_all()?;
        std::fs::rename(new, folder.join(RESULT_FILE))
    }
}
