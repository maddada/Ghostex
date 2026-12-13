//! A chat on the chosen hub can ask for one installation or local selection. The requesting command
//! must still be running to spend the signed approval. No remote command or URL.
use super::{cli, local, setup, signin, status};
use crate::{
    audit::{self, Action, Actor, ApprovalRef, Outcome},
    domain::DomainStateError,
    security::{self, ActionRequest, PresenceOutcome, Principal, SecurityEvent, SensitiveAction},
    server::AppState,
};
use serde_json::{json, Map, Value};

fn install_action(server: &str, name: &str) -> ActionRequest {
    let installer = if cfg!(windows) {
        "https://executor.sh/docs/install.ps1"
    } else {
        "https://executor.sh/docs/install.sh"
    };
    ActionRequest::new(
        SensitiveAction::InstallExecutor,
        format!("Install Executor on {name} ({server})?"),
    )
    .target(server)
    .params(json!({"installer": installer, "scope": "user", "computer": name, "serverId": server}))
    .detail(format!(
        "Run {installer} once as your user for all workspaces. Choose Local or hosted separately."
    ))
}

/// CDXC:Connectors 2026-12-13 DECISION:
/// Switching a hub to Local is a separate owner decision from installing its CLI.
/// No URL, service arguments, credential or routing preferences come from chat.
fn local_action(server: &str, name: &str) -> ActionRequest {
    ActionRequest::new(
        SensitiveAction::UseLocalExecutor,
        format!("Use local Executor on {name} ({server})?"),
    )
    .target(server)
    .params(json!({"origin": local::LOCAL_DASHBOARD, "scope":"allWorkspaces", "computer":name, "serverId":server, "keepHosted":true}))
    .detail("All workspaces will use local apps at 127.0.0.1:4312. Startup may download dependencies. Keep hosted sign-in and tool rules.".to_string())
}

fn check_local(state: &AppState) -> Result<(), DomainStateError> {
    let bad = |message: &str| DomainStateError::bad_request(message.to_string());
    if crate::connectors::main_computer::other_main(state).is_some() {
        return Err(bad(
            "Run this in a chat on the main computer for connectors.",
        ));
    }
    if signin::signing_in()
        || crate::managed_tools::jobs::get(status::INSTALL_JOB).is_some_and(|j| j.active())
    {
        return Err(bad(
            "Finish the pending Executor installation or sign-in first.",
        ));
    }
    if !cli::find().is_some_and(|cli| cli.usable()) {
        return Err(bad("Install Executor 2 first with setup --server-id <id>, then request --local. No hosted login is needed."));
    }
    local::check_service(false).map_err(DomainStateError::bad_request)
}

pub(crate) fn request_setup(
    state: &AppState,
    caller: &Principal,
    mut params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let bad = |msg: &str| DomainStateError::bad_request(msg.to_string());
    if !matches!(caller, Principal::Session { .. } | Principal::LocalAgent) {
        return Err(bad("Ask in a chat on the main computer for connectors."));
    }
    let server = state.metadata.server_id.as_str();
    if server.is_empty() || params.get("serverId").and_then(Value::as_str) != Some(server) {
        return Err(bad(
            "Wrong computer. Check the server ID on the main computer for connectors.",
        ));
    }
    let action = params
        .remove("action")
        .ok_or_else(|| bad("Choose an Executor setup action."))?;
    let approval = params.remove("approvalId");
    let id = approval
        .as_ref()
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty());
    if params.len() != 1
        || match action.as_str() {
            Some("request" | "requestLocal" | "check" | "signInHosted" | "signIn") => {
                approval.is_some()
            }
            Some("install" | "useLocal" | "cancel") => id.is_none(),
            _ => true,
        }
    {
        return Err(bad("Unknown Executor setup request."));
    }
    let security = &state.security;
    if action == "cancel" {
        let request = security
            .approvals
            .cancel_executor(id.unwrap_or_default(), caller, security::now_ms())
            .map_err(|error| bad(&error.to_string()))?;
        security.publish(SecurityEvent::ApprovalDenied {
            request: request.clone(),
            by: caller.clone(),
        });
        audit::record(
            Action::from_approval(&request),
            Actor::from(caller),
            Outcome::Denied,
            Some(ApprovalRef::from(&request)),
        );
        return Ok(json!({"cancelled": true}));
    }

    let run = |operation: &str| {
        let mut direct = params.clone();
        direct.insert("action".into(), json!(operation));
        setup::setup(state, &direct)
    };
    // Hosted login is already agent-accessible. Use the same fixed host, URL
    // validation and existing-account checks as the owner's Settings button.
    if action == "signIn" {
        return Err(bad(
            "Choose --local or --hosted with an updated Ghostex CLI. No hosted sign-in started.",
        ));
    }
    if action == "signInHosted" {
        return run("signIn");
    }
    if action == "check" {
        return run("check");
    }
    let name = crate::connected_computers::this_computer_name();
    let local = action == "requestLocal" || action == "useLocal";
    let change = if local {
        local_action(server, &name)
    } else {
        install_action(server, &name)
    };
    if action == "request" || action == "requestLocal" {
        let mut checked = if local {
            check_local(state)?;
            if local::choice() == local::Choice::Pinned {
                let snapshot = status::snapshot();
                return Ok(
                    json!({"serverId": server, "name": name, "next":"localSelected",
                    "ready": snapshot.local && snapshot.usable().is_some()}),
                );
            }
            json!({"serverId": server, "name": name, "next": "useLocal"})
        } else {
            run("check")?
        };
        if checked["next"] != "install" && checked["next"] != "useLocal" {
            return Ok(checked);
        }
        let PresenceOutcome::Pending(request) =
            crate::server::presence_outcome(state, caller, change, &Value::Null)
        else {
            return Err(bad("This Executor change needs an owner approval."));
        };
        checked["approval"] = json!(request);
        return Ok(checked);
    }

    // Never turn a failed spend into another prompt. The store spends atomically,
    // and the same Settings implementation rechecks the hub and missing CLI.
    let request = security
        .approvals
        .consume(id.unwrap_or_default(), caller, &change, security::now_ms())
        .map_err(|error| bad(&error.to_string()))?;
    security.publish(SecurityEvent::SensitiveActionAuthorized {
        action: request.action.clone(),
        target: request.target.clone(),
        approval_id: request.id.clone(),
        caller: caller.clone(),
    });
    let result = if local {
        // The signature has been spent. A failed recheck cannot be retried with it.
        check_local(state).and_then(|()| {
            signin::use_this_computer(true).map_err(DomainStateError::bad_request)?;
            let snapshot = status::snapshot();
            Ok(
                json!({"serverId": server, "name": name, "next": "localSelected",
                "ready": snapshot.local && snapshot.usable().is_some()}),
            )
        })
    } else {
        run("install")
    };
    audit::record(
        Action::new(
            if local {
                "executor.useLocal"
            } else {
                "executor.install"
            },
            request.summary.clone(),
        )
        .target(server.to_string()),
        Actor::from(caller),
        if result.is_ok() {
            Outcome::Done
        } else {
            Outcome::Refused("Executor setup could not finish.".to_string())
        },
        Some(ApprovalRef::from(&request)),
    );
    security.record_performed(request.action, request.target, caller, result.is_ok());
    result
}
