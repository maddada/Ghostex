//! `ghostex connectors executor`: the computer's Executor CLI (crate::connectors): its state,
//! installing it with Executor's own installer, signing it in (`executor login`) or out, and
//! removing what the old built-in Executor left. Apps and their accounts are managed in Executor.

use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::args::{FlagValue, Flags};
use super::connectors::slow;
use super::output::print_json;
use super::rpc::{self, CliError, CliResult};

/// How long `install` follows the installer and `sign-in` waits for the browser.
const WAIT_AT_MOST: Duration = Duration::from_secs(15 * 60);

fn call(path: &str, params: &Map<String, Value>, flags: &Flags) -> CliResult<Value> {
    rpc::call_gxserver_rpc(path, &Value::Object(params.clone()), &slow(flags))
}

fn executor_status(flags: &Flags) -> CliResult<Value> {
    let result = rpc::call_gxserver_rpc("/api/readConnectors", &json!({}), flags)?;
    Ok(result.get("executor").cloned().unwrap_or(Value::Null))
}

/// `ghostex connectors executor [status] | setup --server-id <id> [--local | --hosted] [--cancel <id>] |
/// install | sign-in [--host <url>] [--no-open] |
/// this-computer | sign-out | remove-old`.
pub(super) fn executor_command(
    rest: &[String],
    params: Map<String, Value>,
    flags: &Flags,
    open_in_browser: impl Fn(&str) -> CliResult<()>,
) -> CliResult<()> {
    let subcommand = rest.first().map(String::as_str).unwrap_or("status");
    if subcommand != "setup" && (flags.contains("local") || flags.contains("hosted")) {
        return Err(CliError::Other("Use ghostex connectors executor setup --server-id <id> --local or --hosted. No action started.".into()));
    }
    match subcommand {
        "setup" => setup_from_chat(rest, flags, &open_in_browser),
        "status" => {
            print_json(&executor_status(flags)?);
            Ok(())
        }
        "install" => {
            call("/api/installExecutorCli", &params, flags)?;
            wait_for_install(flags)
        }
        "sign-in" | "login" => {
            let mut params = params;
            if let Some(host) = flags.text("host") {
                params.insert("host".to_string(), json!(host));
            }
            let started = call("/api/signInExecutorCli", &params, flags)?;
            let url = started.get("url").and_then(Value::as_str).unwrap_or_default();
            let code = started.get("code").and_then(Value::as_str).unwrap_or_default();
            println!("Open {url}\nand check it shows the code {code}, then approve.");
            if !flags.contains("no-open") {
                open_in_browser(url)?;
            }
            wait_for_sign_in(flags)
        }
        "this-computer" | "local" => {
            let mut params = params;
            params.insert("local".to_string(), json!(true));
            call("/api/signInExecutorCli", &params, flags)?;
            println!("Agents now use the Local Executor on this computer, without a sign-in. Stop with: ghostex connectors executor sign-out");
            Ok(())
        }
        "sign-out" | "logout" => {
            call("/api/signOutExecutorCli", &params, flags)?;
            println!("Stopped local use or signed out of the selected hosted account. Check Executor status.");
            Ok(())
        }
        "remove-old" => {
            call("/api/removeOldExecutor", &params, flags)?;
            println!("Removed what the old built-in Executor left on this computer.");
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown executor command \"{other}\". Use status, setup, install, sign-in, this-computer, sign-out or remove-old."
        ))),
    }
}

/// Follows the installer, printing its output.
fn wait_for_install(flags: &Flags) -> CliResult<()> {
    let deadline = Instant::now() + WAIT_AT_MOST;
    let mut printed = 0usize;
    loop {
        let status = executor_status(flags)?;
        if let Some(output) = status.pointer("/install/output").and_then(Value::as_str) {
            if output.len() > printed {
                print!("{}", &output[printed..]);
                printed = output.len();
            }
        }
        match status.pointer("/install/status").and_then(Value::as_str) {
            Some("queued" | "running") => {}
            _ if status.get("installed") == Some(&Value::Bool(true)) => {
                println!("The Executor CLI is installed. Choose setup --server-id <id> --local for this computer or --hosted for executor.sh.");
                return Ok(());
            }
            _ => {
                let error = status
                    .pointer("/install/error")
                    .and_then(Value::as_str)
                    .unwrap_or("it isn't found afterwards");
                return Err(CliError::Other(format!(
                    "The Executor CLI couldn't be installed: {error}"
                )));
            }
        }
        if Instant::now() >= deadline {
            return Err(CliError::Other(
                "The installer is still running. Check with ghostex connectors executor status."
                    .to_string(),
            ));
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Waits until the browser approval finished and the CLI reports its sign-in.
fn wait_for_sign_in(flags: &Flags) -> CliResult<()> {
    let deadline = Instant::now() + WAIT_AT_MOST;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let status = executor_status(flags)?;
        if status.get("signedIn") == Some(&Value::Bool(true)) {
            match status.get("error").and_then(Value::as_str) {
                Some(error) => println!("Signed in, but: {error}"),
                None => println!("The Executor CLI is signed in."),
            }
            return Ok(());
        }
        if status.get("signingIn") != Some(&Value::Bool(true)) {
            return Err(CliError::Other(
                "The sign-in ended without signing in. Try again.".to_string(),
            ));
        }
        if Instant::now() >= deadline {
            return Err(CliError::Other(
                "Nobody approved the sign-in in time.".to_string(),
            ));
        }
    }
}

/// Like other connector setup commands, hand only the service's own sign-in to
/// the user. Resolve the local chat once and require the exact hub on every call.
fn setup_from_chat(
    rest: &[String],
    flags: &Flags,
    open: &dyn Fn(&str) -> CliResult<()>,
) -> CliResult<()> {
    use super::connectors_setup::{follow, hand_to_user, UserStep};
    let usage = || {
        CliError::Other("On the main computer for connectors, run ghostex connectors executor setup --server-id <id> [--local | --hosted] [--cancel <request-id>].".into())
    };
    if rest.len() != 1
        || flags
            .0
            .keys()
            .any(|key| !matches!(key.as_str(), "serverId" | "cancel" | "local" | "hosted"))
    {
        return Err(usage());
    }
    let use_local = flags.contains("local");
    let hosted = flags.contains("hosted");
    if (use_local && hosted)
        || ["local", "hosted"].iter().any(|key| {
            flags
                .get(key)
                .is_some_and(|v| !matches!(v, FlagValue::Bool(true)))
        })
    {
        return Err(usage());
    }
    let server = flags
        .string_value("server-id")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(usage)?;
    let target = rpc::resolve_local_gxserver_target()?;
    let mut local = slow(flags);
    local.insert_bool("noWait", true);
    local.insert_text("server", "local");
    let send = |action: &str, approval: Option<&str>| {
        let mut params = json!({"action": action, "serverId": server});
        if let Some(id) = approval {
            params["approvalId"] = json!(id);
        }
        rpc::request_gxserver_rpc(&target, "/api/requestExecutorSetup", &params, &local)
    };
    if flags.contains("cancel") {
        let id = flags
            .string_value("cancel")
            .filter(|s| !s.is_empty())
            .ok_or_else(usage)?;
        send("cancel", Some(id))?;
        println!("Cancelled the Executor setup request on {server}.");
        return Ok(());
    }
    // A local request must never fall through to hosted login, including
    // against an older server that does not understand the new operation.
    if use_local {
        let mut result = send("requestLocal", None)?;
        if result["serverId"] != server {
            return Err(usage());
        }
        let name = result["name"].as_str().ok_or_else(usage)?.to_owned();
        if result["next"] == "useLocal" {
            let id = result
                .pointer("/approval/id")
                .and_then(Value::as_str)
                .ok_or_else(usage)?;
            if result.pointer("/approval/action").and_then(Value::as_str)
                != Some("useLocalExecutor")
                || result.pointer("/approval/target").and_then(Value::as_str) != Some(server)
            {
                return Err(usage());
            }
            eprintln!("To withdraw, run ghostex connectors executor setup --server-id {server} --cancel {id}");
            let approved =
                rpc::wait_for_approval(&target, "Local Executor needs approval.", &result, &local)?;
            if approved != id {
                return Err(usage());
            }
            result = send("useLocal", Some(id))?;
        }
        if result["next"] != "localSelected" || result["serverId"] != server {
            return Err(CliError::Other(
                "Could not confirm the selected local Executor.".into(),
            ));
        }
        println!("Local Executor selected on {name} ({server}) for all workspaces. The dashboard at http://127.0.0.1:4312 is local to {name}. Hosted sign-in is unchanged.");
        if result["ready"] == false {
            return Err(CliError::Other("The local service isn't ready. Check ghostex connectors executor status. No hosted fallback.".into()));
        }
        return Ok(());
    }
    let mut status = send("request", None)?;
    if status["serverId"] != server {
        return Err(usage());
    }
    let computer = status["name"].as_str().ok_or_else(usage)?.to_owned();
    if status["next"] == "install" {
        let id = status
            .pointer("/approval/id")
            .and_then(Value::as_str)
            .ok_or_else(usage)?;
        eprintln!("To withdraw before installation starts, run ghostex connectors executor setup --server-id {server} --cancel {id}");
        let approved =
            rpc::wait_for_approval(&target, "Executor needs approval.", &status, &local)?;
        if approved != id {
            return Err(usage());
        }
        let started = send("install", Some(&approved))?;
        let job = started["jobId"].as_str().ok_or_else(usage)?;
        let deadline = Instant::now() + WAIT_AT_MOST;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            status = send("check", None)?;
            if status["jobId"] != job || Instant::now() >= deadline {
                return Err(CliError::Other(
                    "Could not confirm this installation. Check Executor status.".into(),
                ));
            }
            match status["installStatus"].as_str() {
                Some("succeeded") => break,
                Some("running" | "queued") => continue,
                _ => {
                    return Err(CliError::Other(
                        "Installation failed. No sign-in started.".into(),
                    ))
                }
            }
        }
    }
    if !hosted {
        if status["next"] == "check" && status["version"].is_null() {
            return Err(CliError::Other(
                status["message"]
                    .as_str()
                    .unwrap_or("Check Executor status.")
                    .into(),
            ));
        }
        println!("No hosted sign-in started. For local apps run ghostex connectors executor setup --server-id {server} --local. Only for hosted executor.sh use --hosted.");
        return Ok(());
    }
    if status["next"] == "manage" {
        println!(
            "Executor on {computer} ({server}) is ready. Manage apps at https://app.executor.sh/"
        );
        return Ok(());
    }
    if status["next"] != "signIn" {
        return Err(CliError::Other(
            status["message"]
                .as_str()
                .unwrap_or("Check Executor status.")
                .into(),
        ));
    }
    // Old clients automatically continued to signIn. Only an explicit
    // --hosted may send this operation.
    let login = send("signInHosted", None)?;
    let url = login["url"].as_str().ok_or_else(usage)?;
    let code = login["code"].as_str().ok_or_else(usage)?;
    let mut wait = local.clone();
    wait.insert_text("wait", "15");
    let tag = hand_to_user(
        UserStep {
            title: format!(
                "Sign in to Executor on {computer} ({server}) and choose Model for approvals"
            ),
            url,
            code: Some(code),
            this_computer_only: false,
        },
        &wait,
        false,
        open,
    )?;
    follow(
        &wait,
        tag.as_deref(),
        "ghostex connectors executor status",
        &|| {
            let status = send("check", None)?;
            if status["next"] == "manage" {
                return Ok(Some(format!("Executor on {computer} ({server}) is ready for all workspaces. Manage apps at https://app.executor.sh/")));
            }
            if status["signingIn"] == true {
                return Ok(None);
            }
            Err(CliError::Other(
                status["message"]
                    .as_str()
                    .unwrap_or("Sign-in stopped.")
                    .into(),
            ))
        },
    )?;
    Ok(())
}
