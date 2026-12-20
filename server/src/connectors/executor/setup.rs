//! Paired Settings clients check this computer directly. No connector relay, installer output,
//! account data or arbitrary host crosses the link. The ordinary local Settings routes still
//! own cleanup, switching modes and signing out.

use super::{cli, signin, status};
use crate::{domain::DomainStateError, managed_tools::jobs, server::AppState};
use serde_json::{json, Map, Value};

/// CDXC:Connectors 2026-12-13 WHY:
/// readConnectors may show the main computer's Executor while the CLI installer and login always run here. Bind each change to the server checked by the user and refuse it when this computer uses another hub. An SSH token or a computer link alone is insufficient (route_http/connectors.rs).
pub(crate) fn setup(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let bad = DomainStateError::bad_request;
    let id = &state.metadata.server_id;
    let action = params.get("action").and_then(Value::as_str);
    if params
        .keys()
        .any(|key| !matches!(key.as_str(), "action" | "serverId"))
        || !matches!(action, Some("check" | "install" | "signIn"))
    {
        return Err(bad("Unknown Executor setup request.".to_string()));
    }
    if (action != Some("check") || params.contains_key("serverId"))
        && params.get("serverId").and_then(Value::as_str) != Some(id.as_str())
    {
        return Err(bad(
            "The computer changed. Check Executor again.".to_string()
        ));
    }
    if let Some(name) = crate::connectors::main_computer::other_main(state) {
        return Err(bad(format!(
            "This computer uses {name} for connectors. Select {name} and check Executor there."
        )));
    }

    let job = jobs::get(status::INSTALL_JOB);
    let mut answer = json!({
        "serverId": id,
        "name": crate::connected_computers::this_computer_name(),
    });
    if let Some(job) = &job {
        answer["installStatus"] = json!(job.status);
        answer["jobId"] = json!(job.id);
    }
    answer["signingIn"] = json!(signin::signing_in());
    let (next, message) = if job.as_ref().is_some_and(jobs::Job::active) {
        ("check", "Installation is in progress. Check again shortly.")
    } else if answer["signingIn"] == true {
        (
            "check",
            "Waiting for browser approval. Check again after signing in.",
        )
    } else if let Some(found) = cli::find() {
        if !found.usable() {
            ("check", "An existing Executor needs attention. Check its version in your own terminal. Ghostex needs Executor 2.")
        } else {
            answer["version"] = json!(found.version);
            if super::local::choice() == super::local::Choice::Pinned {
                ("check", "Ghostex uses this computer’s local Executor. Hosted sign-in is unchanged. Check Executor status for local apps.")
            } else if super::local::choice() == super::local::Choice::Unreadable {
                (
                    "check",
                    "Could not read the Executor choice. Check this computer.",
                )
            } else {
                match cli::whoami(&found.executable) {
                Err(_) => ("check", "Executor could not check its account. Run executor whoami in your own terminal."),
                Ok(Some(account)) if account.mode != "model" => ("check", "Signed in. Ghostex needs Model approvals. Review the sign-in in Executor."),
                Ok(Some(account)) if account.host == cli::HOSTED_HOST => ("manage", "Signed in with Model approvals. Manage apps for all workspaces in Executor."),
                Ok(Some(_)) => ("check", "Already signed in to a different Executor host. Manage it there."),
                Ok(None) if super::local::choice() == super::local::Choice::Legacy => ("check", "Local Executor is selected. Manage it on that computer."),
                Ok(None) => ("signIn", "Sign in to executor.sh for all workspaces on this computer. Choose Model for approvals."),
            }
            }
        }
    } else if let Some(reason) = installer_unavailable() {
        ("check", reason)
    } else if job.is_some() {
        ("install", "Executor was not found after installation. Check the official installer in your own terminal before retrying.")
    } else {
        ("install", "Executor is missing. Run the official executor.sh installer in this computer’s user account.")
    };
    answer["message"] = json!(message);
    answer["next"] = json!(next);
    if action == Some("check") {
        return Ok(answer);
    }
    if action != Some(next) {
        return Err(bad("Executor changed. Check its status again.".to_string()));
    }
    if next == "install" {
        let started = status::install()
            .map_err(|_| bad("Could not start the Executor installer.".to_string()))?;
        if started["started"] != true {
            return Err(bad(
                "An install is already running. Check again.".to_string()
            ));
        }
        answer["jobId"] = started["jobId"].clone();
        answer["message"] = json!("Installation requested. Check again shortly.");
    } else {
        let login = signin::sign_in(Some(cli::HOSTED_HOST)).map_err(|_| {
            bad("Could not start hosted Executor sign-in. Check the CLI and try again.".to_string())
        })?;
        let url = login["url"]
            .as_str()
            .and_then(|link| url::Url::parse(link).ok())
            .filter(|url| {
                url.scheme() == "https"
                    && !url.as_str().contains(['(', ')', '<', '>'])
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port().is_none()
                    && matches!(
                        url.host_str(),
                        Some("executor.sh" | "app.executor.sh" | "api.executor.sh")
                    )
            });
        let code = login["code"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
        let (Some(url), Some(code)) = (url, code) else {
            return Err(bad(
                "Unexpected Executor sign-in page or code. Check the CLI in your own terminal."
                    .to_string(),
            ));
        };
        answer["url"] = json!(url.as_str());
        answer["code"] = json!(code);
        answer["message"] = json!(format!(
            "Match code {code} before approving. Choose Model for approvals, then check again."
        ));
    }
    answer["next"] = json!("check");
    Ok(answer)
}

/// Check prerequisites for the two fixed installers in status::install.
fn installer_unavailable() -> Option<&'static str> {
    let missing = |name| crate::platform::live_path::find(name, &[]).is_none();
    if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
        || !cfg!(any(windows, target_os = "macos", target_os = "linux"))
        || cfg!(target_env = "musl")
    {
        return Some("The Executor installer does not support this platform.");
    }
    if cfg!(windows) {
        return (missing("powershell") || missing("tar"))
            .then_some("The installer needs Windows PowerShell and tar on this computer.");
    }
    if missing("curl") || missing("sh") || missing("tar") {
        return Some("The installer needs curl, sh and tar on this computer.");
    }
    (missing("sha256sum") && missing("shasum"))
        .then_some("The installer needs sha256sum or shasum to verify the download.")
}
