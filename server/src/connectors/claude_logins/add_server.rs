//! `/api/addServerToClaudeLogin` (`accountId`, `server`: a Connect dialog service with its own MCP
//! server, such as `linear`): adds that server to the login's own Claude settings with Claude's
//! `claude mcp add --transport http -s user`, run through the login's wrapper, and answers the
//! first message of the pop-up Claude chat that signs it in. Owner-only (route_http/connectors.rs):
//! it changes what the login's Claude loads. Blocking.

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::super::servers::{find_known_service, own_server_service};
use super::{claude_account, seen};

const ADD_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn add_server_to_claude_login(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let account = claude_account(state, params)?;
    let wanted = params
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let known = own_server_service(wanted)
        .and_then(find_known_service)
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "That service has no MCP server of its own Ghostex can add. Use claude.ai's connector page instead.",
            )
        })?;
    let url = known.url.unwrap_or_default();
    let name = known.id;
    let home = crate::accounts::launch::home()?;
    let argv = crate::accounts::launch::claude_argv(&home, &account)?;
    let (program, rest) = argv.split_first().ok_or_else(|| {
        DomainStateError::bad_request("Claude Swap isn't set up on this computer.")
    })?;
    let mut command = Command::new(program);
    command
        .args(rest)
        .args(["mcp", "add", "--transport", "http", "-s", "user", name, url])
        .env_remove("CLAUDE_CONFIG_DIR")
        .current_dir(&home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in crate::zmx::agent_cli_session_identity_environment_keys() {
        command.env_remove(key);
    }
    crate::platform::process::NoConsoleWindow::no_console_window(&mut command);
    let (succeeded, said) = run_within(command, ADD_TIMEOUT).map_err(|error| {
        DomainStateError::bad_request(format!("Claude didn't add {}: {error}", known.name))
    })?;
    // A server of this name already on the login is the one the chat signs in to.
    if !succeeded && !said.to_ascii_lowercase().contains("already exists") {
        let line = said
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or("Claude refused the server.");
        return Err(DomainStateError::bad_request(format!(
            "Claude couldn't add {}: {line}",
            known.name
        )));
    }
    seen::update(&account.identity, |login| {
        login.added.insert(
            name.to_string(),
            seen::AddedServer {
                service: known.id.to_string(),
                url: url.to_string(),
                status: None,
            },
        );
    });
    Ok(json!({
        "accountId": account.id,
        "server": name,
        "serviceName": known.name,
        "prompt": sign_in_prompt(known.name, name),
    }))
}

/// Runs `command` for at most `limit`: whether it succeeded, and what it printed.
fn run_within(mut command: Command, limit: Duration) -> Result<(bool, String), String> {
    let mut child = command.spawn().map_err(|error| error.to_string())?;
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
    .map(|mut pipe| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            text
        })
    })
    .collect();
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("it took longer than {} seconds", limit.as_secs()));
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    let said = readers
        .into_iter()
        .filter_map(|reader| reader.join().ok())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((status.success(), said))
}

/// The pop-up chat's first message: Claude signs the server in and checks it, walking the user
/// through the browser step.
fn sign_in_prompt(service: &str, name: &str) -> String {
    format!(
        "Ghostex just added {service}'s MCP server to this Claude login as `{name}`. Please walk me through signing in to it:\n\n1. Run `claude mcp login {name}` in the background. It opens my browser to sign in to {service}; tell me what to do there while it waits.\n2. When it finishes, run `claude mcp get {name}` and tell me whether it says it is connected.\n\nIf this Claude has no `claude mcp login`, tell me to type `/mcp` in Claude's terminal, pick `{name}` and choose Authenticate instead. Don't change anything else."
    )
}
