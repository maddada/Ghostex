//! Why a setup step failed: one plain line the user reads, and the raw output behind Copy details.
//! The desktop's own installs (the Cua Driver skill, the bundled Ghostex skill, the Cua Driver
//! installer job) all report their failures through this, and the notice or the onboarding card
//! shows them with Retry and Copy details (`dispatch_gpui_setup_failure`).

use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::app::helpers::os_cli::command_exec::*;
use crate::prelude::*;

/// How much of a setup command's output is kept for Copy details.
const SETUP_OUTPUT_LIMIT: usize = 32 * 1024;
/// The longest raw error line shown in the card itself.
const SETUP_REASON_LINE_LIMIT: usize = 160;

/// A failed setup step.
///
/// CDXC:Onboarding 2026-12-08 DECISION: User (feedback issue 13, option A "Failure messages say
/// why, with Retry and Copy details"): when a first-run setup step or a Settings install fails,
/// the message says why in plain words, with Retry and Copy details buttons the user can paste to
/// support. "Current integration status was refreshed" told them nothing. The card's text is a
/// short plain reason (`gpui_setup_failure_reason`); the command, its exit and its full output go
/// behind Copy details only (CDXC:Notices 2026-11-06, Q1411).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuiSetupFailure {
    /// One or two plain sentences: what went wrong and, when known, what to do.
    pub(crate) reason: String,
    /// What support needs: the step, the command, how it ended and its output.
    pub(crate) details: Option<String>,
}

impl From<String> for GpuiSetupFailure {
    fn from(reason: String) -> Self {
        Self {
            reason,
            details: None,
        }
    }
}

impl From<&str> for GpuiSetupFailure {
    fn from(reason: &str) -> Self {
        reason.to_string().into()
    }
}

/// How a setup command ended.
pub(crate) enum GpuiSetupCommandEnd {
    /// It could not be started at all.
    NotStarted(String),
    TimedOut(Duration),
    /// It exited; `None` when a signal ended it.
    Exited(Option<i32>),
}

/// Runs a setup command to completion (or `timeout`), keeping its output for Copy details.
/// `Ok` when it exited successfully; otherwise the failure, with `step` naming it in the details.
pub(crate) fn gpui_run_setup_command(
    step: &str,
    command: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(), GpuiSetupFailure> {
    let shown = std::iter::once(
        command
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| command.display().to_string()),
    )
    .chain(args.iter().map(|arg| arg.to_string()))
    .collect::<Vec<_>>()
    .join(" ");
    let mut child = match gpui_background_command(command)
        .args(args)
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return Err(gpui_setup_failure(
                step,
                &shown,
                GpuiSetupCommandEnd::NotStarted(error.to_string()),
                "",
            ));
        }
    };
    let stdout = child
        .stdout
        .take()
        .map(|stream| gpui_capture_child_output_stream(stream, SETUP_OUTPUT_LIMIT));
    let stderr = child
        .stderr
        .take()
        .map(|stream| gpui_capture_child_output_stream(stream, SETUP_OUTPUT_LIMIT));
    let started = Instant::now();
    let end = loop {
        match child.try_wait() {
            Ok(Some(status)) => break GpuiSetupCommandEnd::Exited(status.code()),
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break GpuiSetupCommandEnd::TimedOut(timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break GpuiSetupCommandEnd::NotStarted(error.to_string());
            }
        }
    };
    if matches!(end, GpuiSetupCommandEnd::Exited(Some(0))) {
        return Ok(());
    }
    // A program the timed-out command started can keep its pipes open, so its output is read only
    // when the command itself exited.
    let output = if matches!(end, GpuiSetupCommandEnd::TimedOut(_)) {
        String::new()
    } else {
        let stdout = gpui_join_captured_output(stdout);
        let stderr = gpui_join_captured_output(stderr);
        [stdout.trim_end(), stderr.trim_end()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    Err(gpui_setup_failure(step, &shown, end, &output))
}

/// The failure of `step`, run as `command`, which ended as `end` after printing `output`.
pub(crate) fn gpui_setup_failure(
    step: &str,
    command: &str,
    end: GpuiSetupCommandEnd,
    output: &str,
) -> GpuiSetupFailure {
    let output = gpui_setup_plain_output(output);
    let ended = match &end {
        GpuiSetupCommandEnd::NotStarted(error) => format!("could not start ({error})"),
        GpuiSetupCommandEnd::TimedOut(after) => {
            format!("stopped after {} seconds", after.as_secs())
        }
        GpuiSetupCommandEnd::Exited(Some(code)) => format!("exit code {code}"),
        GpuiSetupCommandEnd::Exited(None) => "ended by a signal".to_string(),
    };
    GpuiSetupFailure {
        reason: gpui_setup_failure_reason(&end, &output),
        details: Some(gpui_setup_failure_details(
            step,
            Some(command),
            &ended,
            &output,
        )),
    }
}

/// What Copy details holds: enough for support to see what ran and how it ended.
pub(crate) fn gpui_setup_failure_details(
    step: &str,
    command: Option<&str>,
    ended: &str,
    output: &str,
) -> String {
    let mut details = format!(
        "Step: {step}\nResult: {ended}\nGhostex: {}\nComputer: {} {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    if let Some(command) = command {
        details.push_str(&format!("Command: {command}\n"));
    }
    let output = output.trim();
    details.push_str("\nOutput:\n");
    details.push_str(if output.is_empty() {
        "(nothing)"
    } else {
        output
    });
    details
}

/// A failure's plain reason: a known cause in plain words, or the command's last error line after
/// a plain lead-in, so a raw line never stands alone.
pub(crate) fn gpui_setup_failure_reason(end: &GpuiSetupCommandEnd, output: &str) -> String {
    if let Some(known) = gpui_setup_known_cause(output) {
        return known.to_string();
    }
    match end {
        GpuiSetupCommandEnd::NotStarted(error) => {
            format!("Ghostex couldn't start the installer: {error}.")
        }
        GpuiSetupCommandEnd::TimedOut(after) => format!(
            "It didn't finish within {} seconds, so Ghostex stopped it. Check your internet connection, then try again.",
            after.as_secs()
        ),
        GpuiSetupCommandEnd::Exited(code) => match gpui_setup_last_error_line(output) {
            Some(line) => format!("It stopped with this error: {line}"),
            None => match code {
                Some(code) => format!("It stopped with exit code {code} and printed no reason."),
                None => "It was stopped before it finished.".to_string(),
            },
        },
    }
}

/// The reason for a failure whose own message is all there is (an install job's last line).
pub(crate) fn gpui_setup_reason_from_message(message: &str, output: &str) -> String {
    let output = gpui_setup_plain_output(output);
    if let Some(known) = gpui_setup_known_cause(&output).or_else(|| gpui_setup_known_cause(message))
    {
        return known.to_string();
    }
    match gpui_setup_last_error_line(&output).or_else(|| gpui_setup_last_error_line(message)) {
        Some(line) => format!("It stopped with this error: {line}"),
        None => "It stopped before it finished and printed no reason.".to_string(),
    }
}

/// Causes common enough to name in plain words, read from the output's last lines only (earlier
/// lines may be progress that merely mentions SSL or a timeout setting).
fn gpui_setup_known_cause(output: &str) -> Option<&'static str> {
    let mut tail = output
        .lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(12)
        .collect::<Vec<_>>();
    tail.reverse();
    let lower = tail.join("\n").to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if has(&[
        "could not resolve host",
        "name or service not known",
        "nodename nor servname",
        "temporary failure in name resolution",
        "no such host is known",
        "getaddrinfo",
    ]) {
        return Some(
            "Couldn't reach the download server. Check your internet connection, then try again.",
        );
    }
    if has(&["timed out", "operation timeout", "timeout was reached"]) {
        return Some("The download timed out. Check your internet connection, then try again.");
    }
    if has(&[
        "connection refused",
        "network is unreachable",
        "connection reset",
        "failed to connect",
    ]) {
        return Some(
            "Couldn't connect to the download server. Check your internet connection, then try again.",
        );
    }
    if has(&[
        "certificate verify failed",
        "ssl certificate problem",
        "ssl connect error",
        "tls handshake",
        "unable to get local issuer certificate",
    ]) {
        return Some(
            "The secure connection to the download server failed. A proxy, VPN or firewall may be blocking it.",
        );
    }
    if has(&["no space left on device", "disk full"]) {
        return Some("Your disk is full. Free some space, then try again.");
    }
    if has(&[
        "permission denied",
        "eacces",
        "operation not permitted",
        "access is denied",
    ]) {
        return Some(
            "Ghostex wasn't allowed to write a file it needs. Copy details shows which one.",
        );
    }
    None
}

/// `output` without colour codes or carriage-return redraws.
fn gpui_setup_plain_output(output: &str) -> String {
    let mut plain = String::with_capacity(output.len());
    let mut chars = output.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            // Parameter and intermediate bytes, then one final byte.
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }
        plain.push(ch);
    }
    plain
        .lines()
        .map(|line| line.rsplit('\r').next().unwrap_or(line).trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The output's last line that reads as an error, else its last line, short enough for the card.
fn gpui_setup_last_error_line(output: &str) -> Option<String> {
    let lines = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    let line = lines
        .iter()
        .rev()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("error") || lower.contains("failed") || lower.contains("fatal")
        })
        .or_else(|| lines.last())?;
    let mut line = line.to_string();
    if line.chars().count() > SETUP_REASON_LINE_LIMIT {
        line = line
            .chars()
            .take(SETUP_REASON_LINE_LIMIT)
            .collect::<String>();
        line.push('…');
    }
    Some(line)
}
