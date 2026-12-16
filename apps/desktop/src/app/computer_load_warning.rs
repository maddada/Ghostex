//! The rows at the bottom of the sidebar while a computer is short of memory or free disk: this
//! computer and every connected remote computer. Each computer's gxserver reads its own load
//! (`server/src/computer_load.rs`, where the user's Q5399 pick is quoted); this file asks each of
//! them every 30 seconds and keeps what the rows say. A click starts an agent in that computer's
//! No project folder with gxserver's fix prompt typed in its chat box, not sent.
//!
//! CDXC:Resources 2026-12-16 DECISION:
//! User: "move disk full and similar notifications to the bottom of the sidebar please and show it as notification on phone and pc also for which machine has this issue. make clicking on it start a session in "no project" folder with text written but not sent about fixing the storage being full -> safe actions done automatically, stuff not sure about it gives a live page about what can be done to fix those". One row per low computer at the sidebar's bottom (`native_sidebar/computer_load_rows.rs`), named after the computer, gone by itself once it has room again; the bell row gxserver writes (`computer:load`) starts the same fix. This supersedes Q5900's chip in the sidebar's top row. An older gxserver sends no `fixDraft`: its row still shows, and this computer's opens Resources as before.
//! SEE-ALSO: server/src/computer_load.rs (the reading, `fixDraft`, the bell row and the phone push), apps/desktop/src/notification_feed/computer_load_banners.rs (the system notification).

use std::sync::Mutex;
use std::time::Duration;

use ghostex_gx_core::{LOCAL_MACHINE_ID, MachineId};
use serde_json::{Value, json};

use crate::app::gx_store::unified_new_session::{group_id_of, no_project_row};
use crate::app::helpers::*;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::*;

/// How often the readings are asked for.
const POLL: Duration = Duration::from_secs(30);
/// How long one computer's answer may take.
const READ_TIMEOUT: Duration = Duration::from_secs(3);
/// The agent the fix starts when Settings names no default prompt agent.
const DEFAULT_FIX_AGENT_ID: &str = "claude";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComputerLoadWarning {
    /// [`LOCAL_MACHINE_ID`] or the remote machine's settings id.
    pub(crate) machine_id: String,
    /// The row's words, naming the computer.
    pub(crate) label: String,
    /// Its tooltip.
    pub(crate) detail: String,
    /// gxserver's prompt for the fix agent; `None` from an older gxserver.
    pub(crate) fix_draft: Option<String>,
}

static CURRENT: Mutex<Vec<ComputerLoadWarning>> = Mutex::new(Vec::new());

/// One row per computer that is short of room now, this computer first.
pub(crate) fn current() -> Vec<ComputerLoadWarning> {
    CURRENT
        .lock()
        .map(|current| current.clone())
        .unwrap_or_default()
}

fn for_machine(machine_id: &str) -> Option<ComputerLoadWarning> {
    current()
        .into_iter()
        .find(|warning| warning.machine_id == machine_id)
}

fn gigabytes(bytes: u64) -> String {
    let gigabytes = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

/// The warning for one computer's `/api/readComputerLoad` reading; `name` is used when the
/// reading has no `computerName` (an older gxserver).
fn warning_from(machine_id: &str, name: &str, reading: &Value) -> Option<ComputerLoadWarning> {
    let low_memory = reading["lowMemory"] == true;
    let low_disk = reading["lowDisk"] == true;
    let name = reading["computerName"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(name);
    let disk = reading["freeDiskBytes"].as_u64().map(gigabytes);
    let disk_line = disk.map(|free| {
        format!("Only {free} of disk left on {name}: agents and worktrees may fail to save files.")
    });
    let memory_line = format!("{name} is running low on memory, which slows the agents.");
    let (label, lines) = match (low_memory, low_disk) {
        (true, true) => (
            format!("Memory and disk low on {name}"),
            vec![memory_line, disk_line.unwrap_or_default()],
        ),
        (true, false) => (format!("Memory low on {name}"), vec![memory_line]),
        (false, true) => (
            format!("Disk almost full on {name}"),
            vec![disk_line.unwrap_or_default()],
        ),
        (false, false) => return None,
    };
    let fix_draft = reading["fixDraft"]
        .as_str()
        .filter(|draft| !draft.trim().is_empty())
        .map(str::to_string);
    let mut detail = lines
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if fix_draft.is_some() {
        detail.push_str(" Click to start an agent that frees up room there.");
    } else if machine_id == LOCAL_MACHINE_ID {
        detail.push_str(" Click to open Resources.");
    }
    Some(ComputerLoadWarning {
        machine_id: machine_id.to_string(),
        label,
        detail,
        fix_draft,
    })
}

/// One computer to ask: its id, its name, and how to reach it (`None` for this computer).
type LoadTarget = (String, String, Option<GpuiRemoteGxserverRequestTarget>);

/// A blocking read of one computer's load; run it on the background executor.
fn read_load(target: &Option<GpuiRemoteGxserverRequestTarget>) -> Option<Value> {
    let params = json!({});
    match target {
        None => gpui_gxserver_rpc_result("/api/readComputerLoad", &params, READ_TIMEOUT),
        Some(target) => {
            gpui_remote_gxserver_rpc_result(target, "/api/readComputerLoad", &params, READ_TIMEOUT)
        }
    }
    .ok()
}

impl GhostexGpuiApp {
    /// This computer and every connected remote computer, as the sidebar's machine tabs list them.
    fn computer_load_targets(&self) -> Vec<LoadTarget> {
        let mut targets: Vec<LoadTarget> = vec![(
            LOCAL_MACHINE_ID.to_string(),
            crate::host_name::local_computer_name(),
            None,
        )];
        for tab in &self.gx_store.sidebar_list.last_inputs.host.machines {
            if tab.machine_id == LOCAL_MACHINE_ID
                || tab.this_computer
                || tab.state != ghostex_gx_core::MACHINE_STATE_CONNECTED
            {
                continue;
            }
            if let Some(target) = self.gpui_remote_gxserver_request_target(&tab.machine_id) {
                targets.push((tab.machine_id.clone(), tab.label.clone(), Some(target)));
            }
        }
        targets
    }

    /// Asks every computer for its reading now and every 30 seconds, and redraws the sidebar when
    /// the rows change.
    pub(crate) fn start_computer_load_polling(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(targets) = this.update(cx, |this, _| this.computer_load_targets()) else {
                    break;
                };
                let next = cx
                    .background_executor()
                    .spawn(async move {
                        // An older gxserver without the route, or one that is restarting or out of
                        // reach, shows nothing.
                        targets
                            .iter()
                            .filter_map(|(machine_id, name, target)| {
                                warning_from(machine_id, name, &read_load(target)?)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let changed = CURRENT.lock().is_ok_and(|mut current| {
                    let changed = *current != next;
                    *current = next;
                    changed
                });
                if changed && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                cx.background_executor().timer(POLL).await;
            }
        })
        .detach();
    }

    /// A click on a computer's row: the fix agent when its gxserver wrote a prompt, else this
    /// computer's Resources (an older gxserver).
    pub(crate) fn activate_computer_load_row(
        &mut self,
        machine_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(warning) = for_machine(machine_id) else {
            return;
        };
        match warning.fix_draft {
            Some(draft) => self.start_computer_load_fix_session(machine_id, &draft, cx),
            None if machine_id == LOCAL_MACHINE_ID => {
                self.open_sidebar_menu_panel(ghostex_gx_core::MENU_PANEL_RESOURCES, window, cx);
            }
            None => {}
        }
    }

    /// A click on a computer's `computer:load` bell row or system notification: the same fix as
    /// its sidebar row, with a fresh reading when none is held yet.
    pub(crate) fn fix_computer_load(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) {
        if let Some(draft) = for_machine(machine_id).and_then(|warning| warning.fix_draft) {
            self.start_computer_load_fix_session(machine_id, &draft, cx);
            return;
        }
        let Some((machine_id, name, target)) = self
            .computer_load_targets()
            .into_iter()
            .find(|(id, _, _)| id == machine_id)
        else {
            self.gx_store_create_toast(
                "warning",
                "Computer not connected",
                Some("Connect to that computer first, then try again."),
                cx,
            );
            return;
        };
        cx.spawn(async move |this, cx| {
            let warning = cx
                .background_executor()
                .spawn(async move {
                    read_load(&target)
                        .and_then(|reading| warning_from(&machine_id, &name, &reading))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match warning.and_then(|warning| Some((warning.fix_draft?, warning.machine_id))) {
                    Some((draft, machine_id)) => {
                        this.start_computer_load_fix_session(&machine_id, &draft, cx)
                    }
                    None => this.gx_store_create_toast(
                        "info",
                        "Enough room again",
                        Some("Nothing needs freeing up on that computer right now."),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// Starts the default prompt agent in the computer's No project folder with `draft` typed in
    /// its chat box; only the user's Enter sends it.
    fn start_computer_load_fix_session(
        &mut self,
        machine_id: &str,
        draft: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = if machine_id == LOCAL_MACHINE_ID {
            MachineId::Local
        } else {
            MachineId::Remote(machine_id.to_string())
        };
        let project_id = self
            .gx_store
            .core
            .presentation()
            .loaded(&machine)
            .and_then(|loaded| no_project_row(loaded.projects()))
            .map(|project| project.project_id.clone());
        let Some(project_id) = project_id else {
            self.gx_store_create_toast(
                "warning",
                "Couldn't start the fix",
                Some("That computer's sessions haven't loaded yet. Try again in a moment."),
                cx,
            );
            return;
        };
        let agent_id = self
            .gx_store_launch_hud()
            .as_deref()
            .and_then(|hud| hud.get("settings"))
            .and_then(|settings| settings.get("defaultPromptAgentId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or(DEFAULT_FIX_AGENT_ID)
            .to_string();
        let group_id = group_id_of(machine_id, &project_id);
        self.gx_store_request_agent_launch_with_draft(
            &agent_id,
            Some(&group_id),
            None,
            Some(draft),
            cx,
        );
        self.gx_store_create_toast(
            "info",
            "Press Enter to start freeing up room.",
            Some("Read the prompt first and change it if you like."),
            cx,
        );
    }
}
