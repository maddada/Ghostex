//! `ghostex secret`: an agent asks the user for a secret through a private card in the chat
//! (`request`), and the user's secret providers are listed and changed (`providers`).

use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{parse_args, Flags, ParsedArgs};
use crate::ghostex_cli::output::{is_failed_cli_result, print_json};
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};
use crate::ghostex_cli::{notify, selector, set_exit_code, skills, usage};

const DEFAULT_MINUTES: f64 = 10.0;
const MAX_MINUTES: f64 = 60.0;
/// What one wait asks gxserver to hold the call for, and the HTTP limit around it.
const WAIT_MS: u64 = 20_000;
const WAIT_HTTP_TIMEOUT_MS: &str = "40000";

/// How to ask for and use a secret (secret_guide.md), which `ghostex secret guide` prints.
///
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B"): Ghostex's own skills are retired for CLI help; the `ghostex-secrets` skill's text (asking, using the file, a sudo password, 1Password) lives here now. Agents learn the verb itself from the launch note (agents/ghostex_note.rs `SECRETS_NOTE`) and a thread's brief.
const SECRET_GUIDE_MD: &str = include_str!("secret_guide.md");

pub fn secret_command(args: &[String]) -> CliResult<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("help");
    let rest = args.get(1..).unwrap_or_default();
    match subcommand {
        "help" | "-h" | "--help" => {
            println!("{}", usage::secret_usage());
            Ok(())
        }
        "guide" => {
            print!("{SECRET_GUIDE_MD}");
            Ok(())
        }
        "request" | "ask" => request_command(rest),
        "withdraw" => withdraw_command(rest),
        "list" | "ls" | "about" | "describe" => saved_command(subcommand, rest),
        "providers" | "provider" => providers_command(rest),
        "install-skill" => skills::install_secrets_skill_command(rest),
        other => Err(CliError::Other(format!(
            "Unknown secret command: {other}\n\n{}",
            usage::secret_usage()
        ))),
    }
}

fn wants_help(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
}

fn flag_text(parsed: &ParsedArgs, key: &str) -> Option<String> {
    parsed
        .flags
        .string_value(key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The session the card goes to: `--session-id`, else the session this command runs in.
fn request_session(parsed: &ParsedArgs) -> CliResult<(String, String)> {
    if let Some(selector_text) =
        flag_text(parsed, "sessionId").or_else(|| flag_text(parsed, "session"))
    {
        let session = selector::resolve_cli_session_selector(&selector_text, &parsed.flags)?;
        let text = |key: &str| session.get(key).and_then(Value::as_str).map(str::to_string);
        return match (text("projectId"), text("sessionId")) {
            (Some(project_id), Some(session_id)) => Ok((project_id, session_id)),
            _ => Err(CliError::Other(format!(
                "Session \"{selector_text}\" does not report a project id."
            ))),
        };
    }
    notify::session_reference_from_environment().ok_or_else(|| {
        CliError::Other(
            "secret request must run inside a Ghostex session, where the user sees the card, or name one with --session."
                .to_string(),
        )
    })
}

fn wait_flags(flags: &Flags) -> Flags {
    let mut wait = flags.clone();
    wait.0.remove("timeoutMs");
    wait.insert_text("timeout", WAIT_HTTP_TIMEOUT_MS);
    wait
}

fn request_command(args: &[String]) -> CliResult<()> {
    if wants_help(args) {
        println!("{}", usage::secret_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let label = flag_text(&parsed, "label").unwrap_or_default();
    let reason = flag_text(&parsed, "reason").unwrap_or_default();
    if label.is_empty() || reason.is_empty() {
        return Err(CliError::Other(format!(
            "secret request needs --label and --reason.\n\n{}",
            usage::secret_usage()
        )));
    }
    let minutes = parsed
        .flags
        .number("timeoutMinutes")
        .filter(|minutes| minutes.is_finite() && *minutes > 0.0)
        .unwrap_or(DEFAULT_MINUTES)
        .min(MAX_MINUTES);
    let (project_id, session_id) = request_session(&parsed)?;
    // `--timeout` is the CLI's own HTTP limit for every other verb; this verb's wait is
    // `--timeout-minutes`, so neither is mistaken for the other.
    let mut rpc_flags = parsed.flags.clone();
    rpc_flags.0.remove("timeout");
    rpc_flags.0.remove("timeoutMs");
    let outcome = ask_for_secret(
        &project_id,
        &session_id,
        &label,
        &reason,
        flag_text(&parsed, "placeholder"),
        minutes,
        parsed.flags.truthy("askAgain"),
        &rpc_flags,
    )?;
    let Some(outcome) = outcome else {
        set_exit_code(1);
        return Ok(());
    };
    print_json(&describe(&outcome));
    if outcome.get("status").and_then(Value::as_str) != Some("saved") {
        set_exit_code(1);
    }
    Ok(())
}

/// Closes a card the agent no longer needs after the user's reply; one that is being waited on closes
/// when its command is stopped.
fn withdraw_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let Some(id) = parsed.rest.first().filter(|_| !wants_help(args)) else {
        println!("{}", usage::secret_usage());
        return Ok(());
    };
    let result = call_gxserver_rpc(
        "/api/cancelSecretRequest",
        &json!({ "requestId": id }),
        &parsed.flags,
    )?;
    println!(
        "{}",
        if result["cancelled"] == true {
            "The card is closed."
        } else {
            "That card was already closed."
        }
    );
    Ok(())
}

/// Shows the private secret card in session `project_id`/`session_id` and waits for the user's
/// answer: `{status, file?, reused?}` (the file is owner-only), `{status: "replied", reply}` when they
/// wrote back and the card is still open, or `None` when gxserver refused the
/// card (its answer is printed). `ask_again` shows a new card even when the user answered this
/// label recently; without it gxserver hands back that answer (`reused: "saved"`), and a card
/// already open for this label is waited on instead of a second one (`reused: "pending"`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn ask_for_secret(
    project_id: &str,
    session_id: &str,
    label: &str,
    reason: &str,
    placeholder: Option<String>,
    minutes: f64,
    ask_again: bool,
    rpc_flags: &Flags,
) -> CliResult<Option<Value>> {
    let mut payload = Map::new();
    payload.insert("projectId".to_string(), json!(project_id));
    payload.insert("sessionId".to_string(), json!(session_id));
    payload.insert("label".to_string(), json!(label));
    payload.insert("reason".to_string(), json!(reason));
    if let Some(placeholder) = placeholder {
        payload.insert("placeholder".to_string(), json!(placeholder));
    }
    payload.insert(
        "timeoutMs".to_string(),
        json!((minutes * 60_000.0).round() as u64),
    );
    if ask_again {
        payload.insert("askAgain".to_string(), json!(true));
    }
    let created = call_gxserver_rpc(
        "/api/createSecretRequest",
        &Value::Object(payload),
        rpc_flags,
    )?;
    // `id`, not `requestId`: the reply's `requestId` is this RPC call's own id.
    let Some(request_id) = created
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        print_json(&created);
        return Ok(None);
    };
    // An older gxserver sends no `reused`.
    let reused = created
        .get("reused")
        .and_then(Value::as_str)
        .map(str::to_string);
    match reused.as_deref() {
        Some("saved") => {
            eprintln!("The user already answered this recently; using that answer (no new card).")
        }
        Some("pending") => eprintln!(
            "A card for this is already open in the chat; waiting for the user to answer that one…"
        ),
        _ => eprintln!("Waiting for the user to answer the secret request in the chat…"),
    }
    let deadline = Instant::now() + Duration::from_secs_f64(minutes * 60.0 + 30.0);
    let flags = wait_flags(rpc_flags);
    let outcome = loop {
        let result = call_gxserver_rpc(
            "/api/waitSecretRequest",
            &json!({ "requestId": request_id, "waitMs": WAIT_MS, "takesReply": true }),
            &flags,
        );
        match result {
            Ok(mut result) => {
                if result["reply"].is_string() {
                    result["status"] = json!("replied");
                    // The call's own id otherwise.
                    result["requestId"] = json!(request_id);
                    break result;
                }
                let status = result
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if status != "pending" {
                    break result;
                }
            }
            // A dropped connection or a gxserver restart: the request lived in that gxserver.
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(CliError::Rpc { .. }) => return Err(CliError::Other(
                "The secret request ended before it was answered (Ghostex restarted). Ask again."
                    .to_string(),
            )),
            Err(_) => std::thread::sleep(Duration::from_secs(1)),
        }
        if Instant::now() >= deadline {
            let _ = call_gxserver_rpc(
                "/api/cancelSecretRequest",
                &json!({ "requestId": request_id }),
                rpc_flags,
            );
            break json!({ "ok": true, "status": "timedOut" });
        }
    };
    let mut outcome = outcome;
    if let Some(reused) = reused {
        outcome["reused"] = json!(reused);
    }
    Ok(Some(outcome))
}

/// The result an agent reads: the status, the file for a saved secret, and what to do next.
fn describe(outcome: &Value) -> Value {
    let status = outcome
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    // How long the user chose to keep it; a gxserver that sends no choice deletes it after a day.
    let kept = match outcome.get("keep").and_then(Value::as_str) {
        Some("always") => "kept with no expiry",
        Some("hour") => "deleted after 1 hour",
        Some("day") => "deleted after 1 day",
        Some("threeDays") => "deleted after 3 days",
        Some("week") => "deleted after 1 week",
        Some("month") => "deleted after 1 month",
        _ => "deleted after 24 hours",
    };
    let next = match status {
        "saved" => "The secret is in this owner-only file (<kept>). Read it only inside the command that needs it, e.g. TOKEN=\"$(cat '<file>')\" some-cli …, or `sudo -k -S -p '' <command> < '<file>'` after `sudo -n <command>` failed for lack of a password. Never print, echo, copy or commit it, and never repeat it in chat.",
        "declined" => "The user chose not to give it. Do not ask again unless they say so; carry on without it or ask how they want to proceed.",
        "replied" => "The user wrote back about this request; nothing is saved or declined and the card is still open. Act on their reply. If you still need the secret, run the same request again with the same --label to go on waiting on that card, and answer their question in --reason, which the card then shows. If you no longer need it, close the card with `ghostex secret withdraw <id>`.",
        "timedOut" => "The user did not answer in time and the card closed. Ask again only if it is still needed.",
        "cancelled" => "The request ended before it was answered.",
        _ => "The request ended without an answer.",
    };
    let mut result = json!({ "status": status, "next": next });
    if status == "replied" {
        let id = outcome["requestId"].as_str().unwrap_or_default();
        result["reply"] = outcome["reply"].clone();
        result["id"] = json!(id);
        result["next"] = json!(next.replace("<id>", id));
    }
    let reused_answer = outcome.get("reused").and_then(Value::as_str) == Some("saved");
    if reused_answer {
        result["reused"] = json!(true);
    }
    if let Some(file) = outcome.get("file").and_then(Value::as_str) {
        result["file"] = json!(file);
        let mut next = next.replace("<file>", file).replace("<kept>", kept);
        if reused_answer {
            next.push_str(" This is the answer the user already gave for this label a little earlier, so no new card was shown. If it turns out wrong, ask again with --ask-again.");
        }
        result["next"] = json!(next);
        if let Some(keep) = outcome.get("keep").and_then(Value::as_str) {
            result["keep"] = json!(keep);
        }
    }
    result
}

/// What the saved secrets are for: `list`, `about <file>` and `describe <file> --label …`.
fn saved_command(subcommand: &str, args: &[String]) -> CliResult<()> {
    if wants_help(args) {
        println!("{}", usage::secret_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let mut params = json!({});
    if !matches!(subcommand, "list" | "ls") {
        let file = parsed.rest.first().ok_or_else(|| {
            CliError::Other(format!(
                "secret {subcommand} needs the file.\n\n{}",
                usage::secret_usage()
            ))
        })?;
        params["file"] = json!(file);
    }
    if subcommand == "describe" {
        params["label"] = json!(flag_text(&parsed, "label"));
        params["reason"] = json!(flag_text(&parsed, "reason"));
        let result = call_gxserver_rpc("/api/describeSavedSecret", &params, &parsed.flags)?;
        println!("Saved as {}.", result["label"].as_str().unwrap_or_default());
        return Ok(());
    }
    let result = call_gxserver_rpc("/api/listSavedSecrets", &params, &parsed.flags)?;
    if parsed.flags.contains("json") {
        print_json(&result);
        return Ok(());
    }
    let secrets = result["secrets"].as_array().cloned().unwrap_or_default();
    if secrets.is_empty() {
        println!("No saved secrets.");
    }
    let day = |ms: &Value| {
        ms.as_i64()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            })
    };
    for secret in &secrets {
        let text = |key: &str| secret[key].as_str().filter(|text| !text.is_empty());
        println!("{}", text("label").unwrap_or("(no name)"));
        if let Some(reason) = text("reason") {
            println!(
                "  for:   {}",
                reason.split_whitespace().collect::<Vec<_>>().join(" ")
            );
        }
        println!(
            "  saved: {}{}{}",
            day(&secret["savedAtMs"]).unwrap_or_default(),
            text("chat")
                .map(|chat| format!(" in \"{chat}\""))
                .unwrap_or_default(),
            day(&secret["expiresAtMs"])
                .map(|until| format!(", deleted {until}"))
                .unwrap_or_default(),
        );
        if let Some(file) = text("file") {
            println!("  file:  {file}");
        }
    }
    Ok(())
}

fn providers_command(args: &[String]) -> CliResult<()> {
    let action = args.first().map(String::as_str).unwrap_or("list");
    let rest = args.get(1..).unwrap_or_default();
    if wants_help(args) {
        println!("{}", usage::secret_usage());
        return Ok(());
    }
    let parsed = parse_args(rest);
    let flags = &parsed.flags;
    let result = match action {
        "list" | "ls" => call_gxserver_rpc("/api/readSecretProviders", &json!({}), flags)?,
        "add" => {
            let label = flag_text(&parsed, "name")
                .or_else(|| flag_text(&parsed, "label"))
                .ok_or_else(|| CliError::Other("providers add needs --name.".to_string()))?;
            let account = flag_text(&parsed, "account").ok_or_else(|| {
                CliError::Other(
                    "providers add needs --account (the 1Password sign-in address, email or account ID; `op account list` shows them).".to_string(),
                )
            })?;
            call_gxserver_rpc(
                "/api/saveSecretProvider",
                &json!({ "kind": "onePassword", "label": label, "account": account }),
                flags,
            )?
        }
        "remove" | "rm" => {
            let id = parsed
                .rest
                .first()
                .cloned()
                .or_else(|| flag_text(&parsed, "id"))
                .ok_or_else(|| {
                    CliError::Other("providers remove needs the provider id.".to_string())
                })?;
            call_gxserver_rpc("/api/removeSecretProvider", &json!({ "id": id }), flags)?
        }
        "check" => {
            let provider = flag_text(&parsed, "provider").ok_or_else(|| {
                CliError::Other("providers check needs --provider <id>.".to_string())
            })?;
            let reference = flag_text(&parsed, "reference").ok_or_else(|| {
                CliError::Other(
                    "providers check needs --reference op://vault/item/field.".to_string(),
                )
            })?;
            let mut check_flags = flags.clone();
            // 1Password may wait for the user to unlock it.
            check_flags.insert_text("timeout", "60000");
            call_gxserver_rpc(
                "/api/checkSecretReference",
                &json!({ "provider": provider, "reference": reference }),
                &check_flags,
            )?
        }
        other => {
            return Err(CliError::Other(format!(
                "Unknown secret providers command: {other}\n\n{}",
                usage::secret_usage()
            )))
        }
    };
    print_json(&result);
    if is_failed_cli_result(&result) || result.get("readable") == Some(&Value::Bool(false)) {
        set_exit_code(1);
    }
    Ok(())
}
