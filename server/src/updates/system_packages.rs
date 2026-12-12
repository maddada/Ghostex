//! The Updates row of an agent CLI the Linux distribution's package manager installed
//! (agent_cli/system_package/), and how a request sees it: Update for the Ghostex app on this
//! computer with someone at it, the command and Run in terminal for everyone else (the phone,
//! another computer's Ghostex, the web build, the CLI) and where no password prompt can open.
use serde_json::{json, Map, Value};

use super::items::{agent_icon, item, job_active, Usage};
use crate::agent_cli::system_package::PromptGrant;

pub(super) fn agent_item(
    agent: &Value,
    package: &Map<String, Value>,
    id: &str,
    name: String,
    usage: &Usage,
) -> Value {
    let text = |key: &str| package.get(key).and_then(Value::as_str).map(str::to_string);
    let candidate = text("candidate");
    let refusal = text("refusal");
    let manager = text("manager").unwrap_or_default();
    let job = &agent["job"];
    let mut row = item(
        format!("agent:{id}"),
        "agent",
        "agents",
        name,
        agent_icon(id),
        format!("Agent · {manager}"),
        text("installed").or_else(|| agent["version"].as_str().map(str::to_string)),
        candidate.clone(),
    );
    let settled = if candidate.is_some() {
        "available"
    } else if refusal.is_some() {
        // The package manager couldn't say (an AUR package, no answer): never "up to date".
        "unknown"
    } else {
        "upToDate"
    };
    let failed = job["status"] == "failed" && job["operation"] == "update";
    let state = if job_active(job) {
        row.insert(
            "progress".into(),
            json!(if job["waitingForPassword"] == true {
                "Waiting for password"
            } else if job["status"] == "queued" {
                "Waiting…"
            } else {
                "Updating…"
            }),
        );
        "updating"
    } else if failed {
        row.insert(
            "error".into(),
            json!(job["error"].as_str().unwrap_or("The update failed.")),
        );
        row.insert("settledState".into(), json!(settled));
        "failed"
    } else {
        settled
    };
    let note = refusal
        .clone()
        .or_else(|| candidate.as_ref().and_then(|_| text("plan")));
    row.insert("note".into(), json!(note));
    row.insert("state".into(), json!(state));
    // Only a request that may open the password prompt here gets Update (`present`), and the
    // "Update automatically" pass never opens one.
    row.insert("canUpdate".into(), json!(false));
    row.insert("canAuto".into(), json!(false));
    // "Switch, no more passwords" on the card (agent_cli/switch_runs.rs).
    if let Some(offer) = agent["noPasswordSwitch"].as_object() {
        let mut offer = offer.clone();
        offer.insert(
            "runInTerminal".into(),
            json!(format!(
                "{}{id}",
                crate::shown_commands::AGENT_SWITCH_INSTALL
            )),
        );
        row.insert("noPasswordSwitch".into(), Value::Object(offer));
    }
    row.insert("topBar".into(), json!(usage.in_use(id)));
    row.insert("inUse".into(), json!(usage.working(id)));
    row.insert(
        "systemPackage".into(),
        json!({
            "agent": id,
            "manager": manager,
            "command": text("command"),
            "homepage": text("homepage"),
            "ready": candidate.is_some() && refusal.is_none(),
            "noPrompt": crate::agent_cli::system_jobs::no_prompt_lately(job),
        }),
    );
    Value::Object(row)
}

/// Whether `items` hold a system-package update Update could run.
pub(super) fn wants_grant(items: &[Value]) -> bool {
    items
        .iter()
        .any(|item| item["systemPackage"]["ready"] == true)
}

/// Lays the request's view over the system-package rows and takes off their internal part.
pub(super) fn present(items: &mut [Value], grant: Option<PromptGrant>) {
    for item in items.iter_mut() {
        let Some(package) = item
            .as_object_mut()
            .and_then(|object| object.remove("systemPackage"))
        else {
            continue;
        };
        if package["ready"] != true {
            continue;
        }
        if grant.is_some() && package["noPrompt"] != true {
            item["canUpdate"] = json!(item["state"] != "updating");
        } else {
            // Update opens a terminal there with the update already running, where the password is
            // typed into sudo (agent_cli/password_runs.rs); a desktop older than that reads only
            // `linuxUpdate` and shows the command with Run in terminal.
            item["passwordUpdate"] = json!(true);
            item["linuxUpdate"] = json!({
                "kind": package["manager"],
                "command": package["command"],
                "runInTerminal": format!(
                    "{}{}",
                    crate::shown_commands::AGENT_SYSTEM_UPDATE,
                    package["agent"].as_str().unwrap_or_default()
                ),
                "releaseUrl": package["homepage"],
            });
        }
    }
}
