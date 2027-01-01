use base64::Engine as _;
use serde_json::{json, Value};

use crate::ghostex_cli::args::{multi_value_flag, parse_args};
use crate::ghostex_cli::output::{is_failed_cli_result, print_json};
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

/// How long a send may take: five 5 MB screenshots on a slow line, as the pop-up allows
/// (gxserver gives the relay 170 seconds).
const SEND_TIMEOUT_MS: &str = "180000";

/// `ghostex feedback send` files a Ghostex bug or feedback issue through gxserver's feedback relay,
/// the same post the Send Bug / Feedback pop-up makes. The feedback agent that pop-up starts posts
/// with it (server/src/feedback/agent.rs writes its instructions), so the issue says
/// `collectedByAgent: true`; `--dry-run` prints the exact request instead of posting.
/// `ghostex feedback brief` gives any other agent that files a report (Ask Ghostex AI) that same
/// agent's steps and a report folder of its own (server/src/feedback/brief.rs).
/// `ghostex feedback comment` posts a follow-up on an issue sent earlier
/// (server/src/feedback/follow_up.rs).
pub fn feedback_command(args: &[String]) -> CliResult<()> {
    match args.first().map(String::as_str) {
        Some("send") => send(&args[1..]),
        Some("comment") | Some("follow-up") => comment(&args[1..]),
        Some("brief") => brief(&args[1..]),
        Some("waiting") => waiting(&args[1..]),
        Some("cancel") => cancel(&args[1..]),
        None | Some("help") | Some("-h") | Some("--help") => {
            println!("{}", crate::ghostex_cli::usage::feedback_usage());
            Ok(())
        }
        Some(other) => Err(CliError::Other(format!(
            "Unknown feedback command: {other}\n\n{}",
            crate::ghostex_cli::usage::feedback_usage()
        ))),
    }
}

/// What `send` and `comment` say when the post waits: an agent that reads this has nothing left to do.
fn print_waiting(result: &Value) {
    println!(
        "Not posted yet. {}\nNothing more to do: don't send it again and don't set a timer. `ghostex feedback waiting` lists it; `ghostex feedback cancel {}` takes it back.",
        result["message"].as_str().unwrap_or_default(),
        result["waitingId"].as_str().unwrap_or_default(),
    );
}

/// `ghostex feedback waiting`: the reports that go out later by themselves, and the links of those
/// that waited and are out (server/src/feedback/outbox.rs).
fn waiting(args: &[String]) -> CliResult<()> {
    let flags = parse_args(args).flags;
    let result = call_gxserver_rpc("/api/feedbackWaiting", &json!({}), &flags)?;
    if is_failed_cli_result(&result) || flags.truthy("json") {
        print_json(&result);
        if is_failed_cli_result(&result) {
            crate::ghostex_cli::set_exit_code(1);
        }
        return Ok(());
    }
    let reports = result["reports"].as_array().cloned().unwrap_or_default();
    if reports.is_empty() {
        println!("No feedback is waiting.");
    }
    for report in reports {
        let text = |key: &str| report[key].as_str().unwrap_or_default().to_string();
        let how = match report["status"].as_str() {
            Some("sent") => format!("Posted: {}", text("issueUrl")),
            Some("refused") => format!("Not posted: {}", text("why")),
            Some("sending") => "Being sent right now.".to_string(),
            _ => text("why"),
        };
        println!("{}  {}\n  {how}", text("id"), text("title"));
    }
    Ok(())
}

/// `ghostex feedback cancel <id>`: takes a waiting report back and prints its text.
fn cancel(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let Some(id) = parsed.rest.first() else {
        return Err(CliError::Other(format!(
            "feedback cancel requires the id `ghostex feedback waiting` shows.\n\n{}",
            crate::ghostex_cli::usage::feedback_usage()
        )));
    };
    let result = call_gxserver_rpc(
        "/api/feedbackWaiting",
        &json!({ "cancel": id }),
        &parsed.flags,
    )?;
    if is_failed_cli_result(&result) || parsed.flags.truthy("json") {
        print_json(&result);
        if is_failed_cli_result(&result) {
            crate::ghostex_cli::set_exit_code(1);
        }
        return Ok(());
    }
    if result["status"] == "sent" {
        println!(
            "Not cancelled: it is posted already. {}",
            result["issueUrl"].as_str().unwrap_or_default()
        );
        crate::ghostex_cli::set_exit_code(1);
        return Ok(());
    }
    let posted = if result["mayBePosted"] == true {
        "Cancelled. It may be on GitHub already: look there before you send it again."
    } else {
        "Cancelled. It was not posted."
    };
    println!(
        "{posted}\n\n{}\n\n{}",
        result["title"].as_str().unwrap_or_default(),
        result["body"].as_str().unwrap_or_default()
    );
    Ok(())
}

/// The files `--image` names, as the relay's `images` (`{ name, dataBase64 }`).
fn image_params(args: &[String]) -> CliResult<Vec<Value>> {
    multi_value_flag(args, &["image"])
        .iter()
        .map(|path| {
            let bytes = std::fs::read(path)
                .map_err(|error| CliError::Other(format!("Could not read {path}: {error}")))?;
            let name = std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            Ok(json!({
                "name": name,
                "dataBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }))
        })
        .collect()
}

/// The files `--attach` names, as the relay's `attachments` (`{ name, dataBase64 }`); gxserver
/// checks their kind and size.
fn attachment_params(args: &[String]) -> CliResult<Vec<Value>> {
    multi_value_flag(args, &["attach"])
        .iter()
        .map(|path| {
            let bytes = std::fs::read(path)
                .map_err(|error| CliError::Other(format!("Could not read {path}: {error}")))?;
            let name = std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            Ok(json!({
                "name": name,
                "dataBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }))
        })
        .collect()
}

/// `--body-file <file>` or `--body <text>`.
fn body_text(flags: &crate::ghostex_cli::args::Flags) -> CliResult<Option<String>> {
    match (flags.text("bodyFile"), flags.text("body")) {
        (Some(path), _) => std::fs::read_to_string(&path)
            .map(Some)
            .map_err(|error| CliError::Other(format!("Could not read {path}: {error}"))),
        (None, body) => Ok(body),
    }
}

/// `ghostex feedback brief --github-user <name> [--image <file>]...`: a new report folder (the
/// screenshots copied into it) and the steps to file the report, printed for the agent to follow.
/// Nothing is posted.
fn brief(args: &[String]) -> CliResult<()> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{}", crate::ghostex_cli::usage::feedback_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let github_user = flags
        .text("githubUser")
        .or_else(|| flags.text("githubUsername"))
        .unwrap_or_default();
    if github_user.trim().is_empty() {
        return Err(CliError::Other(format!(
            "feedback brief requires --github-user: ask the user for their GitHub username.\n\n{}",
            crate::ghostex_cli::usage::feedback_usage()
        )));
    }
    let payload = json!({
        "githubUsername": github_user,
        "images": image_params(args)?,
    });
    let mut rpc_flags = flags.clone();
    if rpc_flags.text("timeout").is_none() {
        rpc_flags.insert_text("timeout", SEND_TIMEOUT_MS);
    }
    let result = call_gxserver_rpc("/api/feedbackBrief", &payload, &rpc_flags)?;
    if is_failed_cli_result(&result) || flags.truthy("json") {
        print_json(&result);
        if is_failed_cli_result(&result) {
            crate::ghostex_cli::set_exit_code(1);
        }
        return Ok(());
    }
    println!("{}", result["brief"].as_str().unwrap_or_default());
    Ok(())
}

fn send(args: &[String]) -> CliResult<()> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{}", crate::ghostex_cli::usage::feedback_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let usage_error = |message: &str| {
        CliError::Other(format!(
            "{message}\n\n{}",
            crate::ghostex_cli::usage::feedback_usage()
        ))
    };
    let title = flags.text("title").unwrap_or_default();
    if title.trim().is_empty() {
        return Err(usage_error("feedback send requires --title."));
    }
    let Some(body) = body_text(flags)? else {
        return Err(usage_error("feedback send requires --body-file or --body."));
    };
    let github_user = flags
        .text("githubUser")
        .or_else(|| flags.text("githubUsername"))
        .unwrap_or_default();
    if github_user.trim().is_empty() {
        return Err(usage_error("feedback send requires --github-user."));
    }
    let dry_run = flags.truthy("dryRun");
    if !dry_run {
        if let Some(reason) = crate::feedback::feedback_send_blocked_reason() {
            print_json(&json!(crate::protocol::rpc_error(
                crate::feedback::TEST_COPY_FEEDBACK_BLOCKED_CODE,
                reason,
                None,
            )));
            crate::ghostex_cli::set_exit_code(1);
            return Ok(());
        }
    }
    let images = image_params(args)?;
    let payload = json!({
        "app": "desktop",
        "title": title,
        "body": body,
        "githubUsername": github_user,
        "images": images,
        "attachments": attachment_params(args)?,
        "collectedByAgent": true,
        "dryRun": dry_run,
    });
    let mut rpc_flags = flags.clone();
    if rpc_flags.text("timeout").is_none() {
        rpc_flags.insert_text("timeout", SEND_TIMEOUT_MS);
    }
    let result = call_gxserver_rpc("/api/sendFeedback", &payload, &rpc_flags)?;
    if is_failed_cli_result(&result) {
        print_json(&result);
        crate::ghostex_cli::set_exit_code(1);
        return Ok(());
    }
    if flags.truthy("json") || flags.truthy("dryRun") {
        print_json(&result);
    } else if result["waiting"] == true {
        print_waiting(&result);
    } else {
        let number = result["issueNumber"].as_u64().unwrap_or_default();
        let url = result["issueUrl"].as_str().unwrap_or_default();
        println!("Filed issue #{number}: {url}");
        if result["followUpToken"].is_string() {
            println!("Follow up on it later with: ghostex feedback comment --issue {number} --body-file <file>");
        }
    }
    Ok(())
}

/// `ghostex feedback comment --issue <n> (--body-file <file> | --body <text>) [--github-user <name>]
/// [--image <file>]... [--attach <file>]... [--token <key>] [--dry-run] [--json]`: a follow-up on
/// an issue sent earlier, posted by the relay as a comment there.
fn comment(args: &[String]) -> CliResult<()> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{}", crate::ghostex_cli::usage::feedback_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let usage_error = |message: &str| {
        CliError::Other(format!(
            "{message}\n\n{}",
            crate::ghostex_cli::usage::feedback_usage()
        ))
    };
    let issue = flags.text("issue").unwrap_or_default();
    if issue.trim().is_empty() {
        return Err(usage_error("feedback comment requires --issue <number>."));
    }
    let Some(body) = body_text(flags)? else {
        return Err(usage_error(
            "feedback comment requires --body-file or --body.",
        ));
    };
    let dry_run = flags.truthy("dryRun");
    if !dry_run {
        if let Some(reason) = crate::feedback::feedback_send_blocked_reason() {
            print_json(&json!(crate::protocol::rpc_error(
                crate::feedback::TEST_COPY_FEEDBACK_BLOCKED_CODE,
                reason,
                None,
            )));
            crate::ghostex_cli::set_exit_code(1);
            return Ok(());
        }
    }
    let mut payload = json!({
        "app": "desktop",
        "issue": issue,
        "body": body,
        "images": image_params(args)?,
        "attachments": attachment_params(args)?,
        "collectedByAgent": true,
        "dryRun": dry_run,
    });
    if let Some(github_user) = flags
        .text("githubUser")
        .or_else(|| flags.text("githubUsername"))
    {
        payload["githubUsername"] = json!(github_user);
    }
    if let Some(token) = flags.text("token") {
        payload["followUpToken"] = json!(token);
    }
    let mut rpc_flags = flags.clone();
    if rpc_flags.text("timeout").is_none() {
        rpc_flags.insert_text("timeout", SEND_TIMEOUT_MS);
    }
    let result = call_gxserver_rpc("/api/feedbackComment", &payload, &rpc_flags)?;
    if is_failed_cli_result(&result) {
        print_json(&result);
        crate::ghostex_cli::set_exit_code(1);
        return Ok(());
    }
    if flags.truthy("json") || flags.truthy("dryRun") {
        print_json(&result);
    } else if result["waiting"] == true {
        print_waiting(&result);
    } else {
        let number = result["issueNumber"].as_u64().unwrap_or_default();
        let url = result["commentUrl"].as_str().unwrap_or_default();
        println!("Posted a follow-up on issue #{number}: {url}");
    }
    Ok(())
}
