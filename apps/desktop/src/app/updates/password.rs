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
use crate::app::window::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
};

/// The rows whose terminal this app opened and that haven't ended yet: their end gets a notice.
static WATCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The terminal each watched row's update runs in (`machine_id`, `project_id`, `session_id`), for
/// the notices' Go to terminal.
static TERMINALS: Mutex<Vec<(String, Terminal)>> = Mutex::new(Vec::new());

/// The rows whose failure already got its notice, so the next list doesn't raise it again.
static FAILURES_SHOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone)]
struct Terminal {
    machine_id: Option<String>,
    project_id: String,
    session_id: String,
    /// A list read before the terminal opened can still show the row as it was (Update, or the
    /// last failure); for a few seconds that is not this run's end.
    opened: std::time::Instant,
}

const SETTLE_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

impl Terminal {
    fn action(&self) -> GpuiAppToastAction {
        GpuiAppToastAction::OpenPasswordTerminal {
            machine_id: self.machine_id.clone(),
            project_id: self.project_id.clone(),
            session_id: self.session_id.clone(),
        }
    }
}

/// One notice per computer: "needs your password" while sudo waits, replaced by the failure.
fn notice_id(machine_id: Option<&str>) -> String {
    format!(
        "gpui-app-toast-password-update-{}",
        machine_id.unwrap_or("local")
    )
}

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

    /// The terminal of an update that needs the password opened (gx_store/create/
    /// shown_command_terminal.rs; `list` is `claude,codex`): a notice says what it is waiting for,
    /// since a terminal asking for a password that stays hidden as it is typed explains nothing
    /// to someone who just clicked Update.
    ///
    /// CDXC:Updates 2026-12-14 DECISION: User: "when i click to update something on my arch machine and it needs password entered please show a toast explaining what happened cuz it's not clear ... some users don't even know that password doesn't show when u type it for linux". The notice names the agents and the computer, says the password stays hidden while typed, and its Go to terminal shows that terminal; the end gets a notice too (success, or the failure with Go to terminal).
    pub(crate) fn password_update_terminal_opened(
        &mut self,
        machine_id: Option<String>,
        list: &str,
        project_id: &str,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let items = self.updates_items();
        let mut names = Vec::new();
        let mut computer = None;
        let terminal = Terminal {
            machine_id: machine_id.clone(),
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            opened: std::time::Instant::now(),
        };
        for agent_id in list.split(',').map(str::trim).filter(|id| !id.is_empty()) {
            let inner = format!("agent:{agent_id}");
            let id = match machine_id.as_deref() {
                Some(machine_id) => remote::remote_item_id(machine_id, &inner),
                None => inner,
            };
            let item = items.iter().find(|item| item["id"] == id.as_str());
            names.push(
                item.and_then(|item| item["name"].as_str())
                    .unwrap_or(agent_id)
                    .to_string(),
            );
            if machine_id.is_some() && computer.is_none() {
                computer = item
                    .and_then(|item| item["computerName"].as_str())
                    .map(str::to_string);
            }
            let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            if !watched.contains(&id) {
                watched.push(id.clone());
            }
            let mut terminals = TERMINALS.lock().unwrap_or_else(|e| e.into_inner());
            terminals.retain(|(known, _)| known != &id);
            terminals.push((id.clone(), terminal.clone()));
            FAILURES_SHOWN
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|known| known != &id);
        }
        // A run that ends inside the first seconds is read again once they are over.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SETTLE_AFTER + std::time::Duration::from_millis(200))
                .await;
            let _ = this.update(cx, |this, cx| this.publish_updates(cx));
        })
        .detach();
        let password = match &computer {
            Some(computer) => format!("{computer}'s password"),
            None if machine_id.is_some() => "that computer's password".to_string(),
            None => "your computer password".to_string(),
        };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: notice_id(machine_id.as_deref()),
                level: GpuiAppToastLevel::Info,
                title: format!("Updating {} needs your password", joined(&names)),
                description: Some(format!(
                    "Type {password} in the terminal that just opened and press Enter. Nothing shows while you type; that's normal."
                )),
                copy_text: None,
                action: Some(terminal.action()),
                loading: false,
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// After a list arrives: one notice per computer for the watched rows that are now up to date.
    pub(super) fn announce_password_updates(
        &mut self,
        items: &[Value],
        cx: &mut gpui::Context<Self>,
    ) {
        let mut finished: BTreeMap<String, Vec<String>> = BTreeMap::new();
        // Computers whose "needs your password" notice is over (the update ended or its terminal
        // closed), and the failures to say, each with its terminal.
        let mut settled: Vec<Option<String>> = Vec::new();
        let mut failures: Vec<(Option<String>, String, String, Option<Terminal>)> = Vec::new();
        {
            let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            if watched.is_empty() {
                return;
            }
            watched.retain(|id| {
                let Some(item) = items.iter().find(|item| item["id"] == id.as_str()) else {
                    return true;
                };
                let machine_id =
                    remote::split_remote_item_id(id).map(|(machine_id, _)| machine_id.to_string());
                let terminal = || {
                    TERMINALS
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .iter()
                        .find(|(known, _)| known == id)
                        .map(|(_, terminal)| terminal.clone())
                };
                if terminal().is_some_and(|terminal| terminal.opened.elapsed() < SETTLE_AFTER)
                    && item["state"] != "upToDate"
                {
                    return true;
                }
                let mut shown = FAILURES_SHOWN.lock().unwrap_or_else(|e| e.into_inner());
                if item["state"] != "failed" {
                    shown.retain(|known| known != id);
                }
                match item["state"].as_str() {
                    Some("failed") if !shown.contains(id) => {
                        shown.push(id.clone());
                        failures.push((
                            machine_id,
                            item["name"].as_str().unwrap_or("The agent").to_string(),
                            item["error"]
                                .as_str()
                                .unwrap_or("The update didn't finish.")
                                .to_string(),
                            terminal(),
                        ));
                        true
                    }
                    // Back at Update: its terminal closed early. Its notice ends once, so a later
                    // update on that computer keeps its own.
                    Some("available") => {
                        if terminal().is_some() {
                            settled.push(machine_id);
                        }
                        TERMINALS
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .retain(|(known, _)| known != id);
                        true
                    }
                    Some("upToDate") => {
                        settled.push(machine_id);
                        TERMINALS
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .retain(|(known, _)| known != id);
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
        // A computer's notice stays while another of its updates still waits in a terminal.
        for machine_id in settled {
            let waiting = TERMINALS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|(_, terminal)| terminal.machine_id == machine_id);
            if !waiting {
                self.remove_gpui_app_toast(&notice_id(machine_id.as_deref()), cx);
            }
        }
        // One failure notice per computer, naming every agent that failed (an Update all run
        // fails them together, usually for one reason).
        let mut by_computer: BTreeMap<
            Option<String>,
            (Vec<String>, Vec<String>, Option<Terminal>),
        > = BTreeMap::new();
        for (machine_id, name, error, terminal) in failures {
            let entry = by_computer.entry(machine_id).or_default();
            entry.0.push(name);
            if !entry.1.contains(&error) {
                entry.1.push(error);
            }
            if entry.2.is_none() {
                entry.2 = terminal;
            }
        }
        for (machine_id, (names, errors, terminal)) in by_computer {
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    id: notice_id(machine_id.as_deref()),
                    level: GpuiAppToastLevel::Error,
                    title: format!("Couldn't update {}", joined(&names)),
                    description: Some(format!(
                        "{} Press Enter in its terminal to try again.",
                        errors.join(" ")
                    )),
                    copy_text: None,
                    action: terminal.map(|terminal| terminal.action()),
                    loading: false,
                    persistent: false,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS * 2,
                    epoch: 0,
                },
                cx,
            );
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
