//! The password popup's root step: `sudo` runs the package manager with the password written to its
//! standard input (`-S`), without a terminal (agent_cli/password_prompt.rs).
use std::io::{Read as _, Write as _};
use std::process::Stdio;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::programs::{query_within, Program};

/// How long sudo may take to accept a password. Long enough for a fingerprint or security key step
/// that a computer's sudo tries first.
const CHECK_WAIT: Duration = Duration::from_secs(90);
/// What an install's output keeps, for the reason of a failure.
const OUTPUT_KEPT: usize = 64 * 1024;

/// What sudo says before anyone typed a password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SudoCheck {
    /// It asks for the password.
    Asks,
    /// Some rule of this user's needs no password, so the update may run without one.
    MayNotAsk,
    /// There is no sudo here.
    Missing,
}

pub(crate) enum SudoOutcome {
    /// The package manager ran and ended with `code`; `output` is its last part.
    Ran {
        code: i64,
        output: String,
    },
    /// No password was given and sudo wants one.
    AsksForPassword,
    WrongPassword,
    /// sudo takes a password only from a terminal here.
    NeedsTerminal,
    /// sudo won't run it for this user, in plain words.
    Refused(String),
}

/// Whether sudo asks for a password (blocking). `sudo -l` without a password succeeds only when at
/// least one of the user's rules has none; `-k` leaves out a password sudo still remembers.
pub(crate) fn sudo_check() -> SudoCheck {
    if !Program::Sudo.exists() {
        return SudoCheck::Missing;
    }
    match query_within(Program::Sudo, &["-n", "-k", "-l"], Duration::from_secs(10)) {
        Ok(answer) if answer.ok() => SudoCheck::MayNotAsk,
        _ => SudoCheck::Asks,
    }
}

/// Runs `steps` (each `sudo` first, from `sudo_argv`) one after the other until one fails, with a
/// `password` that `check_password` accepted.
/// `accepted` is called once the package manager is about to run. Blocking.
pub(crate) fn run_with_sudo(
    steps: &[Vec<String>],
    password: Option<&str>,
    log: Arc<dyn Fn(&str) + Send + Sync>,
    accepted: impl Fn(),
) -> SudoOutcome {
    let check = sudo_check();
    if check == SudoCheck::Missing {
        return SudoOutcome::NeedsTerminal;
    }
    let mut ran = String::new();
    for step in steps {
        let Some(args) = step.get(1..).filter(|args| !args.is_empty()) else {
            continue;
        };
        // A rule without a password for this very command: sudo never reads the password then, and
        // the package manager would get it as its input. So it is tried without one first.
        if check == SudoCheck::MayNotAsk {
            let quiet: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(|_| {});
            let mut argv = vec!["-n".to_string(), "-k".to_string(), "--".to_string()];
            argv.extend(args.iter().cloned());
            let (code, output) = run(&argv, None, quiet, None);
            if !sudo_refused(code, &output) {
                accepted();
                log(&output);
                ran.push_str(&output);
                if code != 0 {
                    return SudoOutcome::Ran { code, output: ran };
                }
                continue;
            }
        }
        let Some(password) = password else {
            return SudoOutcome::AsksForPassword;
        };
        accepted();
        // `-k` beside a command: sudo asks although it may remember a password, and doesn't
        // remember this one.
        let mut argv: Vec<String> = ["-S", "-k", "-p", "", "--"].map(str::to_string).to_vec();
        argv.extend(args.iter().cloned());
        let (code, output) = run(&argv, Some(password), log.clone(), None);
        ran.push_str(&output);
        if code != 0 {
            return SudoOutcome::Ran { code, output: ran };
        }
    }
    SudoOutcome::Ran {
        code: 0,
        output: ran,
    }
}

/// `sudo -v` with the password, which runs nothing; `None` when sudo took it. Blocking.
pub(crate) fn check_password(password: &str) -> Option<SudoOutcome> {
    if !Program::Sudo.exists() {
        return Some(SudoOutcome::NeedsTerminal);
    }
    let argv: Vec<String> = ["-S", "-k", "-p", "", "-v"].map(str::to_string).to_vec();
    let (code, output) = run(&argv, Some(password), Arc::new(|_| {}), Some(CHECK_WAIT));
    (code != 0).then(|| password_refusal(code, &output))
}

/// Why `sudo -v` didn't take the password, read from its English message (`LC_ALL=C`); anything
/// unknown counts as a wrong password, which lets the user try again.
pub(super) fn password_refusal(code: i64, output: &str) -> SudoOutcome {
    let said = output.to_lowercase();
    if code < 0 || said.contains("must have a tty") || said.contains("terminal is required") {
        return SudoOutcome::NeedsTerminal;
    }
    if said.contains("not in the sudoers") || said.contains("may not run sudo") {
        return SudoOutcome::Refused(
            "Your user isn't allowed to use sudo on this computer, so nothing was installed."
                .to_string(),
        );
    }
    if said.contains("account is locked") || said.contains("account locked") {
        return SudoOutcome::Refused(
            "Too many wrong passwords, so the computer locked sudo for a while. Try again in about 10 minutes."
                .to_string(),
        );
    }
    SudoOutcome::WrongPassword
}

/// Whether sudo ended before it ran the command: everything it printed is its own.
pub(super) fn sudo_refused(code: i64, output: &str) -> bool {
    let mut lines = output.lines().filter(|line| !line.trim().is_empty());
    code != 0 && lines.clone().next().is_some() && lines.all(|line| line.starts_with("sudo:"))
}

/// Runs `sudo` with `argv`, `password` (and a line end) on its standard input, which is then
/// closed. `-1` when it didn't start or took longer than `limit`; an install has no limit and is
/// never interrupted.
fn run(
    argv: &[String],
    password: Option<&str>,
    log: Arc<dyn Fn(&str) + Send + Sync>,
    limit: Option<Duration>,
) -> (i64, String) {
    let mut command = Program::Sudo.command();
    command
        .args(argv)
        .stdin(if password.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = command.spawn() else {
        return (-1, String::new());
    };
    if let (Some(password), Some(mut stdin)) = (password, child.stdin.take()) {
        // Written straight to the pipe, without a buffer that would keep a copy. A failed write
        // shows as sudo refusing.
        let _ = stdin
            .write_all(password.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"));
    }
    let output = Arc::new(Mutex::new(String::new()));
    let streams: Vec<Box<dyn std::io::Read + Send>> = [
        child.stdout.take().map(|out| Box::new(out) as _),
        child.stderr.take().map(|err| Box::new(err) as _),
    ]
    .into_iter()
    .flatten()
    .collect();
    let readers: Vec<_> = streams
        .into_iter()
        .map(|mut stream| {
            let (output, log) = (output.clone(), log.clone());
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(read) = stream.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    let chunk = String::from_utf8_lossy(&buffer[..read]).into_owned();
                    log(&chunk);
                    let mut output = output.lock().unwrap_or_else(|e| e.into_inner());
                    output.push_str(&chunk);
                    if output.len() > OUTPUT_KEPT {
                        let mut start = output.len() - OUTPUT_KEPT;
                        while !output.is_char_boundary(start) {
                            start += 1;
                        }
                        output.drain(..start);
                    }
                }
            })
        })
        .collect();
    let (ended, wait) = mpsc::channel();
    std::thread::spawn(move || {
        let code = child
            .wait()
            .ok()
            .and_then(|status| status.code())
            .map_or(-1, i64::from);
        let _ = ended.send(code);
    });
    let code = match limit {
        // sudo runs as root, so it can't be stopped from here; its input is closed, so it ends by
        // itself.
        Some(limit) => wait.recv_timeout(limit).unwrap_or(-1),
        None => wait.recv().unwrap_or(-1),
    };
    let waited = std::time::Instant::now();
    while readers.iter().any(|reader| !reader.is_finished())
        && waited.elapsed() < Duration::from_secs(5)
    {
        if code < 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = output.lock().unwrap_or_else(|e| e.into_inner()).clone();
    (code, output)
}

#[cfg(test)]
#[path = "sudo_tests.rs"]
mod tests;
