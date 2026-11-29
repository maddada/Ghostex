//! `ghostex issues` (Issues Workflow; `ghostex work-mode` is its old name and still works) and
//! `ghostex link-session` (crate::work_mode): the Linear key, a workspace's Jira sign-in, the
//! primary tracker, creating a
//! ticket, starting work on a ticket, the Clean up answer, and a session's hand-set links.

use std::io::{BufRead, IsTerminal, Write};

use serde_json::{json, Map, Value};

use super::actions::with_resolved_gxserver_session_params;
use super::args::parse_args;
use super::output::print_json;
use super::rpc::{self, CliError, CliResult};

/// `ghostex issues status|linear-key|jira|tracker|create-ticket|start|cleanup|cleanup-threads …`. `on|off` are left from
/// the retired per-project switch: they change nothing and print what the project has.
pub(super) fn work_mode_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let subcommand = parsed.rest.first().map(String::as_str).unwrap_or("status");
    match subcommand {
        "on" | "off" => {
            let mut params = project_selector(flags);
            params.insert("enabled".to_string(), json!(subcommand == "on"));
            let result =
                rpc::call_gxserver_rpc("/api/setProjectWorkMode", &Value::Object(params), flags)?;
            print_json(&result);
            Ok(())
        }
        "status" => {
            let result = rpc::call_gxserver_rpc("/api/readWorkModeStatus", &json!({}), flags)?;
            print_json(&result);
            Ok(())
        }
        "linear-key" => {
            let mut params = Map::new();
            if let Some(project_id) = flags.string_value("projectId") {
                params.insert("projectId".to_string(), json!(project_id));
            }
            if !flags.truthy("clear") {
                params.insert("apiKey".to_string(), json!(read_secret_line()?));
            }
            let result =
                rpc::call_gxserver_rpc("/api/setLinearApiKey", &Value::Object(params), flags)?;
            print_json(&result);
            Ok(())
        }
        // The token comes from stdin, like the Linear key, so it never sits in the shell's history.
        "jira" => {
            let mut params = Map::new();
            if let Some(workspace) = flags.string_value("workspace") {
                params.insert("workspaceId".to_string(), json!(workspace));
            }
            if flags.truthy("clear") {
                params.insert("clear".to_string(), json!(true));
            } else {
                let (Some(site), Some(email)) =
                    (flags.string_value("site"), flags.string_value("email"))
                else {
                    return Err(CliError::Other(
                        "Pass --site acme.atlassian.net and --email you@acme.com, then paste the API token (or --clear to sign out).".to_string(),
                    ));
                };
                params.insert("site".to_string(), json!(site));
                params.insert("email".to_string(), json!(email));
                params.insert(
                    "apiToken".to_string(),
                    json!(read_stdin_line(
                        "Paste your Jira API token and press Enter: ",
                        "the token",
                        "No token was given. Pipe it in, or pass --clear to sign out.".to_string(),
                    )?),
                );
            }
            let result = rpc::call_gxserver_rpc(
                "/api/setJiraSignIn",
                &Value::Object(params),
                &with_default_timeout(flags, "30000"),
            )?;
            print_json(&result);
            Ok(())
        }
        "create-ticket" => create_ticket(&parsed.rest[1..], flags),
        "tracker" => tracker_command(parsed.rest.get(1).map(String::as_str), flags),
        "start" => {
            let ticket = parsed
                .rest
                .get(1)
                .map(String::as_str)
                .or_else(|| flags.string_value("pr"))
                // `start --cloud SPX-1245`: the parser gave the ticket to the flag.
                .or_else(|| flags.string_value("cloud"))
                .ok_or_else(|| {
                    CliError::Other("Pass the ticket: ghostex issues start SPX-1245 (or #218, or --pr 412).".to_string())
                })?;
            let ticket = if flags.contains("pr") && !ticket.contains("/pull/") {
                format!("pr:{}", ticket.trim_start_matches('#'))
            } else {
                ticket.to_string()
            };
            let result = start_work(&ticket, flags.string_value("source"), flags)?;
            print_json(&result);
            Ok(())
        }
        "cleanup" => answer_cleanup(&parsed.rest[1..], flags),
        "cleanup-threads" => answer_cleanup_threads(&parsed.rest[1..], flags),
        other => Err(CliError::Other(format!(
            "Unknown issues command \"{other}\". Use status, linear-key, jira, tracker, create-ticket, start, cleanup or cleanup-threads."
        ))),
    }
}

/// `ghostex issues tracker [linear|github|jira] [--workspace W | --project-id id | --path p]`: the
/// workspace's primary tracker (Linear tickets & projects, GitHub issues & projects, or Jira), or sets
/// it; gxserver says which values it takes. A team workspace's choice is the team's, which only
/// its owners can change.
fn tracker_command(value: Option<&str>, flags: &super::args::Flags) -> CliResult<()> {
    let params = match flags.string_value("workspace") {
        Some(workspace) => {
            let mut params = Map::new();
            params.insert("workspaceId".to_string(), json!(workspace));
            params
        }
        None => project_selector(flags),
    };
    let current = rpc::call_gxserver_rpc(
        "/api/readWorkTracker",
        &Value::Object(params.clone()),
        &with_default_timeout(flags, "30000"),
    )?;
    let Some(value) = value else {
        print_json(&current);
        return Ok(());
    };
    let result = rpc::call_gxserver_rpc(
        "/api/setWorkTracker",
        &set_tracker_params(&current, value),
        &with_default_timeout(flags, "30000"),
    )?;
    print_json(&result);
    Ok(())
}

/// `/api/setWorkTracker`'s request: the workspace `/api/readWorkTracker` resolved, and the value as
/// typed, which gxserver checks.
fn set_tracker_params(current: &Value, value: &str) -> Value {
    json!({
        "workspaceId": current.get("workspaceId").cloned().unwrap_or(Value::Null),
        "tracker": value,
    })
}

/// `ghostex issues create-ticket --title T [--description D] [--team-id id]
/// [--linear-project-id id] [--no-assign] [--start [--agent id] [--model m] [--effort e]]`. In a
/// workspace whose primary tracker is GitHub it creates a GitHub issue in the project's repo
/// instead (the Linear flags are ignored).
fn create_ticket(rest: &[String], flags: &super::args::Flags) -> CliResult<()> {
    let title = flags
        .string_value("title")
        .map(str::to_string)
        .or_else(|| (!rest.is_empty()).then(|| rest.join(" ")))
        .ok_or_else(|| CliError::Other("Pass --title \"…\".".to_string()))?;
    let mut params = project_selector(flags);
    let tracker = rpc::call_gxserver_rpc(
        "/api/readWorkTracker",
        &Value::Object(params.clone()),
        &with_default_timeout(flags, "30000"),
    )?;
    if tracker.get("tracker").and_then(Value::as_str) == Some("github") {
        params.insert("title".to_string(), json!(title));
        if let Some(value) = flags.string_value("description") {
            params.insert("description".to_string(), json!(value));
        }
        params.insert("assignToMe".to_string(), json!(!flags.truthy("noAssign")));
        let created = rpc::call_gxserver_rpc(
            "/api/createGithubIssue",
            &Value::Object(params),
            &with_default_timeout(flags, "60000"),
        )?;
        if !flags.truthy("start") {
            print_json(&created);
            return Ok(());
        }
        let number = created
            .get("number")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                CliError::Other("GitHub did not say which issue it created.".to_string())
            })?;
        let started = start_work(&number.to_string(), Some("github"), flags)?;
        print_json(&json!({ "ticket": created, "started": started }));
        return Ok(());
    }
    params.insert("title".to_string(), json!(title));
    for (flag, key) in [
        ("description", "description"),
        ("teamId", "teamId"),
        ("linearProjectId", "linearProjectId"),
    ] {
        if let Some(value) = flags.string_value(flag) {
            params.insert(key.to_string(), json!(value));
        }
    }
    params.insert("assignToMe".to_string(), json!(!flags.truthy("noAssign")));
    let created = rpc::call_gxserver_rpc(
        "/api/createLinearIssue",
        &Value::Object(params),
        &with_default_timeout(flags, "30000"),
    )?;
    if !flags.truthy("start") {
        print_json(&created);
        return Ok(());
    }
    let identifier = created
        .get("identifier")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            CliError::Other("Linear did not say which ticket it created.".to_string())
        })?;
    let started = start_work(identifier, Some("linear"), flags)?;
    print_json(&json!({ "ticket": created, "started": started }));
    Ok(())
}

/// Starts an agent on a ticket (`SPX-1245`, `#218` / `218` for a GitHub issue, `pr:412` or a PR
/// link for a pull request) in a worktree on the ticket's branch, linked to it, with nothing sent
/// to the agent. With `--cloud [--provider claude-code] [--prompt-file path]` it starts a cloud
/// session on the ticket's branch instead (`/api/startCloudWork`, the Work page's Start in cloud),
/// whose task is the file's text or the one Ghostex drafts from the ticket.
fn start_work(ticket: &str, source: Option<&str>, flags: &super::args::Flags) -> CliResult<Value> {
    let mut params = project_selector(flags);
    params.extend(start_ticket_params(ticket, source));
    if flags.truthy("cloud") {
        params.insert(
            "provider".to_string(),
            json!(flags.string_value("provider").unwrap_or("claude-code")),
        );
        if let Some(path) = flags.string_value("promptFile") {
            let text = std::fs::read_to_string(path)
                .map_err(|error| CliError::Other(format!("Could not read {path}: {error}")))?;
            params.insert("prompt".to_string(), json!(text));
        }
        // The cloud start alone may take up to three minutes (crate::cloud_runner).
        return rpc::call_gxserver_rpc(
            "/api/startCloudWork",
            &Value::Object(params),
            &with_default_timeout(flags, "240000"),
        );
    }
    for (flag, key) in [
        ("agent", "agentId"),
        ("model", "model"),
        ("effort", "effort"),
    ] {
        if let Some(value) = flags.string_value(flag) {
            params.insert(key.to_string(), json!(value));
        }
    }
    rpc::call_gxserver_rpc(
        "/api/startWorkOnTicket",
        &Value::Object(params),
        &with_default_timeout(flags, "180000"),
    )
}

/// What names the ticket in a start request: a PR, or a ticket ID with `source` only when one was
/// given (`--source linear|github`, or the tracker a ticket was just created in). Without it
/// gxserver reads the ID in the project's workspace.
fn start_ticket_params(ticket: &str, source: Option<&str>) -> serde_json::Map<String, Value> {
    let mut params = serde_json::Map::new();
    let ticket = ticket.trim();
    if let Some(number) = ticket.strip_prefix("pr:") {
        params.insert("pullRequest".to_string(), json!(number));
    } else if ticket.contains("/pull/") {
        params.insert("pullRequest".to_string(), json!(ticket));
    } else {
        if let Some(source) = source {
            params.insert("source".to_string(), json!(source));
        }
        params.insert("ticketId".to_string(), json!(ticket));
    }
    params
}

/// `ghostex issues cleanup <session> clean-up|keep`: answers the Clean up / Keep offer a
/// session gets when its linked PR is merged, as the card's chips do (`/api/answerWorkCleanup`).
fn answer_cleanup(rest: &[String], flags: &super::args::Flags) -> CliResult<()> {
    let (selector, answer) =
        match rest {
            [answer] => (None, answer),
            [selector, answer] => (Some(selector), answer),
            _ => return Err(CliError::Other(
                "Pass the session and the answer: ghostex issues cleanup <session> clean-up|keep."
                    .to_string(),
            )),
        };
    let answer = match answer.trim().to_ascii_lowercase().as_str() {
        "clean-up" | "cleanup" => "cleanUp",
        "keep" => "keep",
        _ => {
            return Err(CliError::Other(
                "The answer is clean-up or keep.".to_string(),
            ))
        }
    };
    let mut payload = Map::new();
    if let Some(selector) = flags
        .string_value("sessionId")
        .map(str::to_string)
        .or_else(|| selector.cloned())
    {
        payload.insert("sessionId".to_string(), json!(selector));
    }
    let mut params = with_resolved_gxserver_session_params(&Value::Object(payload), flags)?
        .as_object()
        .cloned()
        .unwrap_or_default();
    params.insert("answer".to_string(), json!(answer));
    // Cleaning up removes the session's worktree, which can outlast the CLI's 15s default.
    let result = rpc::call_gxserver_rpc(
        "/api/answerWorkCleanup",
        &Value::Object(params),
        &with_default_timeout(flags, "60000"),
    )?;
    print_json(&result);
    Ok(())
}

/// `ghostex issues cleanup-threads <coordinator> clean-up|keep|undo|dismiss`: a coordinator's
/// banner, for all its threads at once: answers each merged-PR offer, puts back the worktrees
/// cleaned up by themselves, or hides the line about them (`/api/answerWorkCleanupThreads`).
fn answer_cleanup_threads(rest: &[String], flags: &super::args::Flags) -> CliResult<()> {
    let usage = "Pass the coordinator and the answer: ghostex issues cleanup-threads <coordinator> clean-up|keep|undo|dismiss.";
    let (selector, answer) = match rest {
        [answer] => (None, answer),
        [selector, answer] => (Some(selector), answer),
        _ => return Err(CliError::Other(usage.to_string())),
    };
    let answer = match answer.trim().to_ascii_lowercase().as_str() {
        "clean-up" | "cleanup" => "cleanUp",
        "keep" => "keep",
        "undo" => "undo",
        "dismiss" => "dismiss",
        _ => return Err(CliError::Other(usage.to_string())),
    };
    let mut payload = Map::new();
    if let Some(selector) = flags
        .string_value("sessionId")
        .map(str::to_string)
        .or_else(|| selector.cloned())
    {
        payload.insert("sessionId".to_string(), json!(selector));
    }
    let mut params = with_resolved_gxserver_session_params(&Value::Object(payload), flags)?
        .as_object()
        .cloned()
        .unwrap_or_default();
    params.insert("answer".to_string(), json!(answer));
    // Each thread's worktree is removed or put back in turn.
    let result = rpc::call_gxserver_rpc(
        "/api/answerWorkCleanupThreads",
        &Value::Object(params),
        &with_default_timeout(flags, "180000"),
    )?;
    print_json(&result);
    Ok(())
}

/// Linear calls take a few seconds, and starting work fetches the branch, cuts the worktree, runs
/// the project's setup command and starts the agent: longer than the CLI's 15s default.
pub(super) fn with_default_timeout(
    flags: &super::args::Flags,
    timeout_ms: &str,
) -> super::args::Flags {
    let mut flags = flags.clone();
    if !flags.contains("timeout") && !flags.contains("timeoutMs") {
        flags.insert_text("timeout", timeout_ms);
    }
    flags
}

/// `ghostex link-session <selector> [--pr N|URL|none] [--linear SPX-1,SPX-2|none]
/// [--issue N|none] [--linear-project NAME|none]
/// [--github-project OWNER/NUMBER|none] [--auto]`, or
/// `ghostex link-session <selector> --candidates
/// pullRequest|linearIssue|linearProject|githubIssue|githubProject [--query text]` to list what the
/// Link to picker suggests.
pub(super) fn link_session_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let mut payload = Map::new();
    if let Some(selector) = flags
        .string_value("sessionId")
        .map(str::to_string)
        .or_else(|| parsed.rest.first().cloned())
    {
        payload.insert("sessionId".to_string(), json!(selector));
    }
    let mut params = with_resolved_gxserver_session_params(&Value::Object(payload), flags)?
        .as_object()
        .cloned()
        .unwrap_or_default();
    // CDXC:WorkMode 2026-10-09 SEE-ALSO: the phone's Link to picker (apps/mobile/app/src/screens/sessions-screen/work-link-picker.tsx) reads the same suggestions the desktop picker does through this flag, and saves through the flags below.
    if let Some(kind) = flags.string_value("candidates") {
        params.insert("kind".to_string(), json!(kind));
        if let Some(query) = flags.string_value("query") {
            params.insert("query".to_string(), json!(query));
        }
        let result = rpc::call_gxserver_rpc(
            "/api/listWorkLinkCandidates",
            &Value::Object(params),
            &with_default_timeout(flags, "30000"),
        )?;
        print_json(&result);
        return Ok(());
    }
    if flags.truthy("auto") {
        params.insert("clear".to_string(), json!(true));
    }
    for (flag, key) in [
        ("pr", "pullRequest"),
        ("linear", "linearIssues"),
        ("issue", "githubIssues"),
        ("jira", "jiraIssues"),
        ("linearProject", "linearProject"),
        ("githubProject", "githubProject"),
    ] {
        if let Some(value) = flags.string_value(flag) {
            // `none` unlinks. The other kinds read it themselves; a Linear project is a name, so
            // the server takes the empty string for "explicitly none" (what the desktop's Unlink sends).
            let value = if key == "linearProject" && value.trim().eq_ignore_ascii_case("none") {
                ""
            } else {
                value
            };
            params.insert(key.to_string(), json!(value));
        }
    }
    if !params.contains_key("clear")
        && ![
            "pullRequest",
            "linearIssues",
            "githubIssues",
            "jiraIssues",
            "linearProject",
            "githubProject",
        ]
        .iter()
        .any(|key| params.contains_key(*key))
    {
        return Err(CliError::Other(
            "Pass --pr, --linear, --issue, --jira, --linear-project, --github-project or --auto."
                .to_string(),
        ));
    }
    let result = rpc::call_gxserver_rpc("/api/setSessionWorkLinks", &Value::Object(params), flags)?;
    print_json(&result);
    Ok(())
}

/// `--project-id`, else `--path`, else the current folder.
fn project_selector(flags: &super::args::Flags) -> Map<String, Value> {
    let mut params = Map::new();
    if let Some(project_id) = flags.string_value("projectId") {
        params.insert("projectId".to_string(), json!(project_id));
    } else if let Some(path) = flags.string_value("path") {
        params.insert("path".to_string(), json!(path));
    } else if let Ok(cwd) = std::env::current_dir() {
        params.insert("path".to_string(), json!(cwd.to_string_lossy()));
    }
    params
}

/// Reads the key from stdin, so it never lands in shell history or the process list.
fn read_secret_line() -> CliResult<String> {
    read_stdin_line(
        "Paste your Linear API key and press Enter: ",
        "the key",
        "No key was given. Pipe it in, or pass --clear to remove the key.".to_string(),
    )
}

/// One line from stdin, trimmed, for a value that must not sit in the shell's history or on the
/// screen (a Linear key, a Jira API token). `prompt` asks for it when stdin is a terminal; `what`
/// names it in a read error; `missing` is the error for a blank line.
fn read_stdin_line(prompt: &str, what: &str, missing: String) -> CliResult<String> {
    let stdin = std::io::stdin();
    // At a terminal the value is typed or pasted unseen (hidden_input.rs).
    let hidden = stdin.is_terminal().then(|| {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        super::hidden_input::EchoOff::start()
    });
    let mut line = String::new();
    let read = stdin.lock().read_line(&mut line);
    drop(hidden);
    read.map_err(|error| CliError::Other(format!("Could not read {what}: {error}")))?;
    let value = line.trim().to_string();
    if value.is_empty() {
        return Err(CliError::Other(missing));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::start_ticket_params;

    /// A ticket ID goes without a source unless one is named, so gxserver reads it in the
    /// project's workspace; a PR goes as a PR.
    #[test]
    fn start_sends_a_source_only_when_one_is_named() {
        let params = |ticket: &str, source: Option<&str>| {
            serde_json::Value::Object(start_ticket_params(ticket, source))
        };
        assert_eq!(params("ACM-12", None), json!({ "ticketId": "ACM-12" }));
        assert_eq!(params("#218", None), json!({ "ticketId": "#218" }));
        assert_eq!(
            params("ACM-12", Some("linear")),
            json!({ "source": "linear", "ticketId": "ACM-12" })
        );
        assert_eq!(
            params("pr:412", Some("github")),
            json!({ "pullRequest": "412" })
        );
    }
}
