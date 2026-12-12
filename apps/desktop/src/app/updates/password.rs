//! Updates that need the password on their computer (an agent CLI the Linux package manager
//! installed, which gxserver marks `passwordUpdate`): Update opens a terminal on that computer with
//! the update already running, so sudo waits for the password there; Update all opens one such
//! terminal per computer for all of its rows, and a notice says when they finished.
//!
//! SEE-ALSO: server/src/agent_cli/password_runs.rs (CDXC:Updates 2026-12-12, the user's decision),
//! server/src/shown_commands/terminal.rs (the terminal), app/gx_store/create/shown_command_terminal.rs.
use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use super::remote;
use crate::GhostexGpuiApp;

/// The rows whose terminal this app opened and that haven't ended yet: their end gets a notice.
static WATCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether `item` updates in a terminal where the password is typed.
pub(crate) fn is_password_update(item: &Value) -> bool {
    item["passwordUpdate"] == true
        && matches!(
            item["state"].as_str(),
            Some("available" | "failed" | "updating")
        )
}

impl GhostexGpuiApp {
    /// Opens the terminals of the password updates among `ids` (one per computer) and returns the
    /// other ids, which update as before.
    pub(super) fn take_password_updates(
        &mut self,
        ids: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<String> {
        let items = self.updates_items();
        let (password, rest): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| {
            items
                .iter()
                .any(|item| item["id"] == id.as_str() && is_password_update(item))
        });
        // Each computer's agent ids, this computer's under `None`.
        let mut by_computer: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
        for id in &password {
            let (machine_id, inner) = match remote::split_remote_item_id(id) {
                Some((machine_id, inner)) => (Some(machine_id.to_string()), inner),
                None => (None, id.as_str()),
            };
            if let Some(agent_id) = inner.strip_prefix("agent:") {
                by_computer
                    .entry(machine_id)
                    .or_default()
                    .push(agent_id.to_string());
            }
        }
        if by_computer.is_empty() {
            return rest;
        }
        // The rows say so now, not when the computer's answer arrives.
        super::with_snapshot(|snapshot| {
            for item in &mut snapshot.items {
                if item["id"]
                    .as_str()
                    .is_some_and(|id| password.iter().any(|wanted| wanted == id))
                {
                    item["state"] = json!("updating");
                    item["progress"] = json!("Waiting for password");
                    item["error"] = Value::Null;
                }
            }
            snapshot.running = true;
        });
        for machine_id in by_computer.keys().flatten() {
            remote::mark_waiting_for_password(machine_id, &password);
        }
        {
            let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            for id in &password {
                if !watched.contains(id) {
                    watched.push(id.clone());
                }
            }
        }
        for (machine_id, agent_ids) in by_computer {
            let command_id = format!("agentSystemUpdate:{}", agent_ids.join(","));
            self.gx_store_open_shown_command_terminal(machine_id, command_id, None, cx);
        }
        rest
    }

    /// After a list arrives: one notice per computer for the watched rows that are now up to date.
    pub(super) fn announce_password_updates(
        &mut self,
        items: &[Value],
        cx: &mut gpui::Context<Self>,
    ) {
        let mut finished: BTreeMap<String, Vec<String>> = BTreeMap::new();
        {
            let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            if watched.is_empty() {
                return;
            }
            watched.retain(|id| {
                let Some(item) = items.iter().find(|item| item["id"] == id.as_str()) else {
                    return true;
                };
                match item["state"].as_str() {
                    Some("upToDate") => {
                        let computer = item["computerName"]
                            .as_str()
                            .filter(|_| remote::split_remote_item_id(id).is_some())
                            .unwrap_or_default()
                            .to_string();
                        finished
                            .entry(computer)
                            .or_default()
                            .push(item["name"].as_str().unwrap_or("The agent").to_string());
                        false
                    }
                    // A failed row (Enter in its terminal tries again) or one back at Update (its
                    // terminal closed early) stays watched: if it updates later, the notice is true.
                    _ => true,
                }
            });
        }
        for (computer, names) in finished {
            let title = format!("{} updated", joined(&names));
            let description = if computer.is_empty() {
                "New sessions use the new versions.".to_string()
            } else {
                format!("On {computer}. New sessions use the new versions.")
            };
            self.gx_store_create_toast("success", &title, Some(&description), cx);
        }
    }
}

/// "Claude and Codex", "Claude, Codex and Gemini".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
