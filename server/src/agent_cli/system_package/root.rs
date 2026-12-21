//! The root step: `pkexec` runs the package manager with the system's password prompt.
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::origin::{someone_at_the_computer, PromptGrant};
use super::plan::{root_argv, Manager, Plan};
use super::programs::{query_text, query_within, Program};

/// How long the prompt may wait for an answer before Ghostex closes it (as Cancel would). Once
/// it was answered the package manager runs to its end, never interrupted.
const PROMPT_WAIT: Duration = Duration::from_secs(2 * 60);

/// pkexec's exit codes before it runs the program: the prompt was dismissed, or it didn't run it
/// (127: no prompt could open, its message says "No authentication agent found", on an SSH-only
/// computer; or the password wasn't accepted, "Not authorized").
const DISMISSED: i32 = 126;
const NOT_RUN: i32 = 127;

pub(crate) enum RootOutcome {
    Installed,
    /// Cancel, or nobody answered: nothing ran, nothing failed.
    Cancelled,
    /// No password prompt can open on this computer.
    NoPrompt,
    Failed(String),
}

/// Runs the update of `plans` (one manager's) with one password prompt. `names` are the agents'
/// names (with their package's when it differs) and versions, for Omarchy's prompt heading; `log`
/// gets the output as it comes and
/// `answered` is called once the prompt was answered and the package manager started.
pub(crate) fn run_root(
    plans: &[Plan],
    names: &[(String, String)],
    _grant: PromptGrant,
    log: Arc<dyn Fn(&str) + Send + Sync>,
    answered: impl Fn(),
) -> RootOutcome {
    let Some(argv) = root_argv(plans) else {
        return RootOutcome::Failed("Ghostex couldn't build the update command.".to_string());
    };
    let manager = plans[0].manager;
    if manager == Manager::Pacman && pacman_busy() {
        return RootOutcome::Failed(
            "pacman is busy with another install. Try again once it finishes.".to_string(),
        );
    }
    // The click may have been long ago (an Update all waits for the updates before it).
    if !someone_at_the_computer() {
        return RootOutcome::Failed(
            "The computer was locked or left, so Ghostex didn't ask for the password. Update again when you're back.".to_string(),
        );
    }
    label_prompt(&argv[2..].join(" "), names);
    let mut child = match Command::new(&argv[0])
        .args(&argv[1..])
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return RootOutcome::NoPrompt,
    };
    let output = Arc::new(Mutex::new(String::new()));
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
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
                if output.len() > 64 * 1024 {
                    let mut start = output.len() - 64 * 1024;
                    while !output.is_char_boundary(start) {
                        start += 1;
                    }
                    output.drain(..start);
                }
            }
        })
    })
    .collect();
    // The names the process takes once pkexec runs the program (`env` then `apt-get` for apt).
    let programs: Vec<String> = argv[2..]
        .iter()
        .filter(|arg| arg.starts_with('/'))
        .filter_map(|arg| std::path::Path::new(arg).file_name()?.to_str())
        .map(|name| name.chars().take(15).collect())
        .collect();
    let started = Instant::now();
    let pid = child.id();
    let mut running_program = false;
    let mut closed_unanswered = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        // pkexec runs the program in its own process once the prompt was answered.
        if !running_program && runs_program(pid, &programs) {
            running_program = true;
            answered();
        }
        if !running_program && started.elapsed() > PROMPT_WAIT {
            match child.kill() {
                Ok(()) => {
                    closed_unanswered = true;
                    let _ = child.wait();
                    break None;
                }
                // Answered just now: pkexec already runs the program as root, which can't be
                // stopped from here, so it runs to its end and its result counts.
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    running_program = true;
                    answered();
                }
                Err(_) => {}
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    // The output ends with the process, unless something it started keeps the pipes open: wait a
    // little for the last lines, never for that.
    let readers_waited = Instant::now();
    while readers.iter().any(|reader| !reader.is_finished())
        && readers_waited.elapsed() < Duration::from_secs(5)
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    if closed_unanswered {
        return RootOutcome::Cancelled;
    }
    let code = status.and_then(|status| status.code());
    let output = output.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match code {
        Some(0) => RootOutcome::Installed,
        Some(DISMISSED) if !running_program => RootOutcome::Cancelled,
        Some(NOT_RUN) if !running_program && output.contains("No authentication agent") => {
            RootOutcome::NoPrompt
        }
        Some(NOT_RUN) if !running_program => RootOutcome::Failed(
            "The password wasn't accepted, so nothing was installed.".to_string(),
        ),
        _ => RootOutcome::Failed(failure(manager, plans, &output)),
    }
}

/// Whether `pid` (started as `pkexec`) now runs the program it was asked for, which it does in
/// its own process once the prompt was answered. Its name is compared with the program's own:
/// for a moment after it starts, a process can still carry the name of the thread that started it.
fn runs_program(pid: u32, programs: &[String]) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .is_ok_and(|name| programs.iter().any(|program| program == name.trim()))
}

pub(crate) fn pacman_busy() -> bool {
    query_text(Program::PacmanConf, &["DBPath"])
        .ok()
        .and_then(|path| path.lines().next().map(|path| path.trim().to_string()))
        .is_some_and(|path| std::path::Path::new(&path).join("db.lck").exists())
}

/// CDXC:Updates 2026-12-03 DECISION: User, Q1 on the Live page ("ghostex label"): the prompt's
/// heading names the update ("Ghostex: update Claude (claude-code) to 2.1.335-1", the package in
/// brackets so the heading names what is installed), with pkexec's own command line under it. Omarchy's prompt shows a label a program asked for just before
/// (`omarchy-shell -q omarchy.polkit expect <command line> <label>`, kept 60 seconds and shown only
/// on the prompt for that exact command line); other desktops show their usual prompt, which
/// names the command line itself.
fn label_prompt(command_line: &str, names: &[(String, String)]) {
    if !Program::OmarchyShell.exists() || names.is_empty() {
        return;
    }
    let label = match names {
        [(name, version)] => format!("Ghostex: update {name} to {version}"),
        [(first, first_version), (second, second_version)] => {
            format!("Ghostex: update {first} to {first_version} and {second} to {second_version}")
        }
        more => {
            let (last, rest) = more.split_last().expect("three or more");
            let rest: Vec<&str> = rest.iter().map(|(name, _)| name.as_str()).collect();
            format!("Ghostex: update {} and {}", rest.join(", "), last.0)
        }
    };
    let _ = query_within(
        Program::OmarchyShell,
        &["-q", "omarchy.polkit", "expect", command_line, &label],
        Duration::from_secs(5),
    );
}

/// The plain reason for a failed install: the manager's own error line, Ghostex's words for the
/// usual ones.
pub(crate) fn failure(manager: Manager, plans: &[Plan], output: &str) -> String {
    let what = plans
        .iter()
        .map(|plan| {
            format!(
                "{} {}",
                plan.package,
                plan.candidate.as_deref().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let lowered = output.to_lowercase();
    if manager == Manager::Pacman
        && (lowered.contains("signature from") || lowered.contains("pgp signature"))
    {
        return format!(
            "pacman didn't install {what}: its signature isn't from a key this computer trusts. Nothing was changed."
        );
    }
    if manager == Manager::Apt {
        // A download that doesn't match the signed lists also fails to fetch: checked first.
        if lowered.contains("hash sum mismatch") || lowered.contains("file has unexpected size") {
            return "The download didn't match what the repository signed, so apt installed nothing. Run sudo apt update in a terminal, then try again.".to_string();
        }
        if lowered.contains("unable to fetch some archives") || lowered.contains("failed to fetch")
        {
            return "apt couldn't download the update, so nothing was installed. Run sudo apt update in a terminal, then try again.".to_string();
        }
        if lowered.contains("dpkg returned an error code") {
            return "apt couldn't finish the install. Run sudo dpkg --configure -a in a terminal to see why.".to_string();
        }
    }
    if manager == Manager::Dnf {
        if lowered.contains("signature verification failed")
            || lowered.contains("openpgp check")
            || lowered.contains("gpg check failed")
        {
            return "dnf couldn't verify the update's signature with a key this computer trusts, so nothing was installed.".to_string();
        }
        if lowered.contains("cannot download") || lowered.contains("failed to download packages") {
            return "dnf couldn't download the update, so nothing was installed. Run sudo dnf upgrade --refresh in a terminal, or try again later.".to_string();
        }
    }
    let line = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .rfind(|line| {
            let line = line.to_lowercase();
            line.starts_with("error") || line.starts_with("e:")
        })
        .or_else(|| output.lines().map(str::trim).rfind(|line| !line.is_empty()))
        .map(|line| {
            line.trim_start_matches("error:")
                .trim_start_matches("E:")
                .trim()
                .chars()
                .take(200)
                .collect::<String>()
        });
    match line {
        Some(line) if !line.is_empty() => {
            format!("{} didn't install {what}: {line}", manager.id())
        }
        _ => format!("{} didn't install {what}.", manager.id()),
    }
}
