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

const HELP: &str = r#"ghostex wait --for <duration> --wake-me "<reason>" -- <program> [args...]
  Leaves the command running and returns at once. Run it as a normal command, then end your turn:
  you may be stopped meanwhile, and this chat gets a message with the exit status and the end of
  the output when the command ends. For example
    ghostex wait --for 2h --wake-me "PR 42 checks" -- gh pr checks 42 --watch
  It runs in this folder with this environment and with no more rights than you have. For several
  commands use `-- bash -c "..."`. Nothing that deletes: do that in your own turn.
  From an agent chat on this computer, at most 5 at once; not on Windows. A coordinator's worker
  stays loaded while it waits, as with the plain form below.

ghostex wait list
ghostex wait cancel <id>
  What you left running, and ending one of them (no message then).

ghostex wait --for <duration> "<reason>" -- <program> [args...]
ghostex wait cancel
  Waits itself: run it in a background tool, from a local coordinator thread or GBot chat. You stay
  loaded, and the tool gets the program's output and exit status. New input, Stop, a lost
  connection or the deadline cancels the task.

Use 1s to 8h; when the time is over the command is stopped. Run one foreground program that stays
alive for the whole task. Do not detach it."#;

const WAKE_ME: &str = "--wake-me";

pub(super) fn run(args: &[String]) -> CliResult<()> {
    let error = |s: &str| CliError::Other(s.to_owned());
    if args.is_empty() || super::args::asks_for_help(args) {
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
    let left_running = || -> CliResult<Vec<String>> {
        let answer = rpc(json!({"op":"keepList"}))?;
        Ok(answer["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|command| {
                format!(
                    "{}  {} (until {}{})\n  output: {}",
                    command["id"].as_str().unwrap_or_default(),
                    command["reason"].as_str().unwrap_or_default(),
                    command["until"].as_str().unwrap_or_default(),
                    if command["stopping"] == true {
                        ", being stopped"
                    } else {
                        ""
                    },
                    command["output"].as_str().unwrap_or_default(),
                )
            })
            .collect())
    };
    match args {
        [op] if op == "cancel" => {
            if rpc(json!({"op":"cancel"}))?["removed"] == true {
                println!("Wait cancelled.");
                return Ok(());
            }
            let commands = left_running()?;
            if commands.is_empty() {
                println!("No active wait.");
                return Ok(());
            }
            return Err(error(&format!(
                "Name the one to end, `ghostex wait cancel <id>`:\n{}",
                commands.join("\n")
            )));
        }
        [op, id] if op == "cancel" => {
            rpc(json!({"op":"keepCancel","id":id}))?;
            println!("{id} is being ended. No message comes for it.");
            return Ok(());
        }
        [op] if op == "list" => {
            let commands = left_running()?;
            if commands.is_empty() {
                println!("You left no command running with {WAKE_ME}.");
            } else {
                println!("{}", commands.join("\n"));
            }
            return Ok(());
        }
        _ => {}
    }
    // The flag stands before the reason or before `--for`; what follows `--` is the program's.
    let own = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let wake_me = args[..own].iter().position(|arg| arg == WAKE_ME);
    let mut args = args.to_vec();
    if let Some(at) = wake_me {
        args.remove(at);
    }
    let [flag, time, reason, separator, program, rest @ ..] = args.as_slice() else {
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
    if wake_me.is_some() {
        return leave_running(&rpc, reason, seconds, &args[4..]);
    }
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

/// Hands `program` to a runner of its own (kept_commands/) and returns once it has started.
#[cfg(unix)]
fn leave_running(
    rpc: &dyn Fn(Value) -> CliResult<Value>,
    reason: &str,
    seconds: u64,
    program: &[String],
) -> CliResult<()> {
    use crate::kept_commands::{deletes, start_runner, GO, HEARD, NOT_STARTED, STARTED};
    use std::io::{BufRead, BufReader, Write};
    let error = |why: String| CliError::Other(why);
    if deletes(program) {
        return Err(error(format!(
            "A command that deletes runs in your own turn, not with {WAKE_ME}. Nothing was started."
        )));
    }
    let kept = rpc(json!({"op":"keep","seconds":seconds,"reason":reason}))?;
    let (Some(id), Some(folder)) = (kept["id"].as_str(), kept["folder"].as_str()) else {
        return Err(error("Missing wait receipt.".to_string()));
    };
    let forget = || {
        let _ = rpc(json!({"op":"keepForget","id":id}));
    };
    let mut runner = start_runner(id, std::path::Path::new(folder), seconds, program)
        .inspect_err(|_| forget())
        .map_err(|why| error(why.to_string()))?;
    let (Some(mut to_runner), Some(from_runner)) = (runner.stdin.take(), runner.stdout.take())
    else {
        forget();
        return Err(error("The runner has no input.".to_string()));
    };
    // Nothing has started yet: without `go` the runner ends by itself.
    let started = rpc(json!({"op":"keepStarted","id":id,"runner":runner.id()}))?;
    let mut answer = String::new();
    writeln!(to_runner, "{GO}")
        .and_then(|()| BufReader::new(from_runner).read_line(&mut answer))
        .map_err(|why| error(why.to_string()))?;
    let answer = answer.trim_end();
    if let Some(why) = answer.strip_prefix(NOT_STARTED) {
        // Only when gxserver has let go of it, or a message would say the same again.
        if rpc(json!({"op":"keepForget","id":id})).is_ok() {
            let _ = writeln!(to_runner, "{HEARD}");
        }
        return Err(error(why.to_string()));
    }
    if answer != STARTED {
        return Err(error(
            "The command's runner ended before it could start it. This chat gets a message about it."
                .to_string(),
        ));
    }
    println!(
        "Ghostex keeps \"{reason}\" running ({id}, until {}).\n\
         End your turn now, without waiting or looking in on it: when it ends, this chat gets a message with the exit status and the end of its output.\n\
         All of its output: {}\n\
         To end it: ghostex wait cancel {id}",
        started["until"].as_str().unwrap_or_default(),
        kept["output"].as_str().unwrap_or_default(),
    );
    Ok(())
}

#[cfg(not(unix))]
fn leave_running(
    rpc: &dyn Fn(Value) -> CliResult<Value>,
    reason: &str,
    seconds: u64,
    _program: &[String],
) -> CliResult<()> {
    // gxserver says what to do instead.
    rpc(json!({"op":"keep","seconds":seconds,"reason":reason})).map(|_| ())
}
