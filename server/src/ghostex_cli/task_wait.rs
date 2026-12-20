//! The command runs here with the calling agent's permissions. gxserver only
//! supervises a verified child and never receives the command or its output.
use super::{
    agents,
    args::Flags,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use crate::{
    coordinators::task_wait::{ENDPOINT, MAX_SECONDS},
    platform::process::ProcessTree,
};
use serde_json::{json, Value};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const HELP: &str = r#"ghostex wait --for <duration> "<reason>" -- <program> [args...]
ghostex wait cancel

Run in a background tool from a local coordinator thread or GBot chat.
Only this session's quiet reminders pause. Use 1s to 8h, for example
  ghostex wait --for 2h "PR 42 checks" -- gh pr checks 42 --watch
The tool gets the program's output and exit status. New input, Stop, a lost
connection or the deadline cancels the task. Run one foreground program
that stays alive for the whole task. Do not detach it."#;

pub(super) fn run(args: &[String]) -> CliResult<()> {
    let error = |s: &str| CliError::Other(s.to_owned());
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("{HELP}");
        return Ok(());
    }
    let caller = agents::caller()?;
    let mut flags = Flags::default();
    flags.insert_text("server", "local");
    flags.insert_text("timeout", "3000");
    let rpc = |mut params: Value| {
        params["projectId"] = caller["projectId"].clone();
        params["sessionId"] = caller["sessionId"].clone();
        call_gxserver_rpc(ENDPOINT, &params, &flags)
    };
    if args == ["cancel"] {
        let answer = rpc(json!({"op":"cancel"}))?;
        println!(
            "{}",
            if answer["removed"] == true {
                "Wait cancelled."
            } else {
                "No active wait."
            }
        );
        return Ok(());
    }
    let [flag, time, reason, separator, program, rest @ ..] = args else {
        return Err(error(HELP));
    };
    let reason = reason.trim();
    if flag != "--for"
        || separator != "--"
        || reason.is_empty()
        || reason.chars().count() > 120
        || reason.chars().any(char::is_control)
    {
        return Err(error(HELP));
    }
    let factor = match time.as_bytes().last() {
        Some(b's') => 1,
        Some(b'm') => 60,
        Some(b'h') => 3600,
        _ => return Err(error(HELP)),
    };
    let seconds = time[..time.len() - 1]
        .parse::<u64>()
        .ok()
        .and_then(|v| v.checked_mul(factor))
        .filter(|v| (1..=MAX_SECONDS).contains(v))
        .ok_or_else(|| error(HELP))?;
    let mut command = Command::new(program);
    command.args(rest).stdin(Stdio::null());
    let deadline = Instant::now() + Duration::from_secs(seconds);
    // Verify the session and reserve the wait before starting anything locally.
    let wrapper = std::process::id();
    let prepared =
        rpc(json!({"op":"prepare","wrapper":wrapper,"seconds":seconds,"reason":reason}))?;
    let id = prepared["id"]
        .as_str()
        .ok_or_else(|| error("Missing wait receipt."))?;
    let finish = || {
        let _ = rpc(json!({"op":"finish","id":id}));
    };
    let mut tree = ProcessTree::spawn_ending_with_server(&mut command).map_err(|e| {
        finish();
        error(&e.to_string())
    })?;
    let result = (|| {
        let mut registration = Some(rpc(
            json!({"op":"start","wrapper":wrapper,"id":id,"task":tree.child().id()}),
        ));
        let mut poll = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = tree.child().try_wait().map_err(|e| error(&e.to_string()))? {
                super::set_exit_code(status.code().unwrap_or(1));
                eprintln!("Background task ended with {status}.");
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(error("Wait expired. Stopped the background task."));
            }
            if let Some(receipt) = registration.take() {
                if let Some(detail) = receipt?["detail"].as_str() {
                    eprintln!("{detail}")
                }
            }
            if Instant::now() >= poll {
                if rpc(json!({"op":"poll","id":id}))?["active"] != true {
                    return Err(error(
                        "Wait ended or was cancelled. Stopped the background task.",
                    ));
                }
                poll = Instant::now() + Duration::from_secs(5);
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    })();
    if result.is_err() {
        tree.end();
    }
    finish();
    result
}
