//! The rows at the bottom of the sidebar while a computer is short of memory or free disk: this
//! computer and every connected remote computer. Each computer's gxserver reads its own load
//! (`server/src/computer_load.rs`, where the user's Q5399 pick is quoted); this file asks each of
//! them every 30 seconds and keeps what the rows say. A click starts an agent in that computer's
//! No project folder with gxserver's fix prompt typed in its chat box, not sent.
//!
//! CDXC:Resources 2026-12-17 DECISION:
//! User (W582, Q1778–Q1779): clicking a Memory low warning (bottom sidebar row, bell row, or
//! system banner) opens the upgraded Resources popup directly for that computer (local or remote),
//! while Disk almost full (or combined disk+memory) keeps PR #1745's No project fix-agent chat.
//! "Ask an agent…" lives inside Resources' `⋯` menu.
//! SEE-ALSO: server/src/computer_load.rs, server/src/resources/mod.rs,
//! apps/desktop/src/app/window/titlebar_panels/resources.rs,
//! apps/desktop/src/notification_feed/computer_load_banners.rs.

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
    pub(crate) low_memory: bool,
    pub(crate) low_disk: bool,
    /// gxserver's prompt for the fix agent; `None` from an older gxserver.
    pub(crate) fix_draft: Option<String>,
}

/// What a click on the warning or its bell row needs from one reading: the prompt, and the fix
/// session already started this episode (`fixSession`), which a second click opens.
struct FixPlan {
    machine_id: String,
    draft: String,
    session: Option<(String, String)>,
}

static CURRENT: Mutex<Vec<ComputerLoadWarning>> = Mutex::new(Vec::new());
/// Set when a notification feed changes: its computer-load row marked read or dismissed in the bell
/// hides the sidebar row too, so the readings are asked for again within a second.
static REFRESH_SOON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Computers whose fix agent is being started, so a second click in the meantime starts nothing.
static FIX_PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Rows hidden on an older gxserver that cannot keep a dismissal: `(machine id, label)`, for this
/// run of the app; a row whose words change (memory going low too) shows again.
static HIDDEN_HERE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// How long a click waits for the started agent to show up in the reading before a new click may
/// start another.
const FIX_PENDING_FOR: Duration = Duration::from_secs(20);

/// One row per computer that is short of room now, this computer first.
pub(crate) fn current() -> Vec<ComputerLoadWarning> {
    CURRENT
        .lock()
        .map(|current| current.clone())
        .unwrap_or_default()
}

/// Asks every computer for its reading within a second instead of at the next 30-second poll.
pub(crate) fn refresh_soon() {
    REFRESH_SOON.store(true, std::sync::atomic::Ordering::Relaxed);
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
    let memory_line = format_memory_summary_line(name, &reading["memorySummary"]);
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
    if low_memory && !low_disk {
        detail.push_str(" Click to open Resources.");
    } else if fix_draft.is_some() {
        detail.push_str(" Click to start an agent that frees up room there.");
    } else if machine_id == LOCAL_MACHINE_ID {
        detail.push_str(" Click to open Resources.");
    }
    Some(ComputerLoadWarning {
        machine_id: machine_id.to_string(),
        label,
        detail,
        low_memory,
        low_disk,
        fix_draft,
    })
}

fn format_memory_summary_line(name: &str, summary: &Value) -> String {
    let used_mb = summary["usedMb"].as_f64().unwrap_or(0.0);
    let total_mb = summary["totalMb"].as_f64().unwrap_or(0.0);
    if total_mb >= 1024.0 && used_mb > 0.0 {
        let used = gigabytes((used_mb * 1024.0 * 1024.0) as u64);
        let total = gigabytes((total_mb * 1024.0 * 1024.0) as u64);
        if let (Some(top_label), Some(top_mb)) = (
            summary["topItemLabel"].as_str().filter(|s| !s.is_empty()),
            summary["topItemMb"].as_f64().filter(|mb| *mb >= 256.0),
        ) {
            let top = gigabytes((top_mb * 1024.0 * 1024.0) as u64);
            return format!("{name}: {used} / {total} memory used (top: {top_label} {top}).");
        }
        return format!("{name}: {used} / {total} memory used.");
    }
    format!("{name} is running low on memory, which slows the agents.")
}

fn fix_plan(machine_id: &str, reading: &Value) -> Option<FixPlan> {
    let draft = reading["fixDraft"]
        .as_str()
        .filter(|draft| !draft.trim().is_empty())?
        .to_string();
    let session = reading["fixSession"]["projectId"]
        .as_str()
        .zip(reading["fixSession"]["sessionId"].as_str())
        .map(|(project, session)| (project.to_string(), session.to_string()));
    Some(FixPlan {
        machine_id: machine_id.to_string(),
        draft,
        session,
    })
}

fn hidden_here(warning: &ComputerLoadWarning) -> bool {
    HIDDEN_HERE.lock().is_ok_and(|hidden| {
        hidden
            .iter()
            .any(|(machine, label)| *machine == warning.machine_id && *label == warning.label)
    })
}

/// One computer to ask: its id, its name, and how to reach it (`None` for this computer).
type LoadTarget = (String, String, Option<GpuiRemoteGxserverRequestTarget>);

/// A blocking read of one computer's load; run it on the background executor.
fn read_load(target: &Option<GpuiRemoteGxserverRequestTarget>) -> Option<Value> {
    call_load(target, "/api/readComputerLoad")
}

/// A blocking call of one of the two computer-load routes on one computer.
fn call_load(target: &Option<GpuiRemoteGxserverRequestTarget>, path: &str) -> Option<Value> {
    let params = json!({});
    match target {
        None => gpui_gxserver_rpc_result(path, &params, READ_TIMEOUT),
        Some(target) => gpui_remote_gxserver_rpc_result(target, path, &params, READ_TIMEOUT),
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
            #[cfg(not(ghostex_web))]
            if crate::app::gx_store::linked::server(&tab.machine_id).is_some() {
                continue;
            }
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
                            .filter(|warning| !hidden_here(warning))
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
                let tick = Duration::from_secs(1);
                let mut waited = Duration::ZERO;
                while waited < POLL
                    && !REFRESH_SOON.swap(false, std::sync::atomic::Ordering::Relaxed)
                {
                    cx.background_executor().timer(tick).await;
                    waited += tick;
                }
            }
        })
        .detach();
    }

    /// A click on a computer's bottom-sidebar row:
    /// - Memory-only low -> opens the upgraded Resources popup for that computer (`Q1778`).
    /// - Disk low (or disk + memory) -> starts/opens the No project fix-agent chat (`PR #1745`).
    pub(crate) fn activate_computer_load_row(
        &mut self,
        machine_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(warning) = for_machine(machine_id) else {
            return;
        };
        if warning.low_memory && !warning.low_disk {
            self.open_resources_panel_for_machine(machine_id, window, cx);
        } else if warning.fix_draft.is_some() {
            self.fix_computer_load(machine_id, cx);
        } else if machine_id == LOCAL_MACHINE_ID {
            self.open_resources_panel_for_machine(machine_id, window, cx);
        }
    }

    /// Resolves `(machine_id, computer_name, remote_target)` for the Resources popup.
    #[cfg(not(ghostex_web))]
    pub(crate) fn resolve_resources_popup_target(
        &self,
    ) -> (String, String, Option<GpuiRemoteGxserverRequestTarget>) {
        if let Some(wanted) = self.resources_popup_machine_id.as_deref()
            && wanted != LOCAL_MACHINE_ID
            && let Some((id, name, target)) = self
                .computer_load_targets()
                .into_iter()
                .find(|(id, _, _)| id == wanted)
        {
            return (id, name, target);
        }
        (
            LOCAL_MACHINE_ID.to_string(),
            crate::host_name::local_computer_name(),
            None,
        )
    }

    /// Bell row or system notification click for `computer:load`: opens Resources when only memory
    /// is low on that computer (`Q1778`), else starts/opens the No project fix agent.
    pub(crate) fn open_computer_load_notification(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let memory_only =
            for_machine(machine_id).is_some_and(|warning| warning.low_memory && !warning.low_disk);
        #[cfg(not(ghostex_web))]
        if memory_only && let Some(main_window) = self.main_window_handle {
            let machine = machine_id.to_string();
            let app_entity = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = main_window.update(cx, |_, window, cx| {
                    let _ = app_entity.update(cx, |app, cx| {
                        app.open_resources_panel_for_machine(&machine, window, cx);
                    });
                });
            });
            return;
        }
        let _ = memory_only;
        self.fix_computer_load(machine_id, cx);
    }

    /// Focuses a session from the Resources popup (local or remote).
    #[cfg(not(ghostex_web))]
    pub(crate) fn focus_resources_session(
        &mut self,
        machine_id: &str,
        project_id: String,
        session_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_computer_load_fix_session(machine_id, project_id, session_id, cx);
    }

    /// "Ask an agent…" from inside the Resources `⋯` menu: starts a No project memory-cleanup chat
    /// on `machine_id` with a fresh prompt typed (not sent), even if memory isn't currently over
    /// the low-memory threshold.
    #[cfg(not(ghostex_web))]
    pub(crate) fn ask_agent_free_memory(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) {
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
        let fallback_draft = format!(
            "{name} is using a lot of memory. Please inspect `ghostex resources --json` and help me free up memory safely.\n\n\
1. Group what is using memory: builds, agents, MCP helpers, `/tmp` files (if tmpfs), and Ghostex itself.\n\
2. Stop only what is clearly safe (stale caches, leftover dev servers or dead test servers). Never stop an active agent session or my desktop apps.\n\
3. Put anything you are not sure about on a Live page made with `ghostex show` so I can choose.\n\n\
End by saying how much memory is free now."
        );
        cx.spawn(async move |this, cx| {
            let reading_machine = machine_id.clone();
            let plan = cx
                .background_executor()
                .spawn(async move {
                    read_load(&target).and_then(|reading| fix_plan(&reading_machine, &reading))
                })
                .await;
            let _ = this.update(cx, |this, cx| match plan {
                Some(FixPlan {
                    machine_id,
                    session: Some((project_id, session_id)),
                    ..
                }) => {
                    this.open_computer_load_fix_session(&machine_id, project_id, session_id, cx);
                }
                Some(plan) => {
                    let _ = this.start_computer_load_fix_session(&plan.machine_id, &plan.draft, cx);
                }
                None => {
                    let _ = this.start_computer_load_fix_session(&machine_id, &fallback_draft, cx);
                }
            });
        })
        .detach();
    }

    /// The row's ×: hides the warning on every client of that computer until what is low clears
    /// (`/api/dismissComputerLoad`, CDXC:Resources 2026-12-16 in server/src/computer_load/notice.rs).
    /// An older gxserver without the route keeps it hidden here for this run.
    pub(crate) fn dismiss_computer_load_row(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(warning) = for_machine(machine_id) else {
            return;
        };
        if let Ok(mut current) = CURRENT.lock() {
            current.retain(|row| row.machine_id != machine_id);
        }
        cx.notify();
        let target = self
            .computer_load_targets()
            .into_iter()
            .find(|(id, _, _)| id == machine_id)
            .map(|(_, _, target)| target);
        cx.spawn(async move |_, cx| {
            let dismissed = match target {
                Some(target) => {
                    cx.background_executor()
                        .spawn(async move { call_load(&target, "/api/dismissComputerLoad") })
                        .await
                }
                None => None,
            };
            if dismissed.is_none()
                && let Ok(mut hidden) = HIDDEN_HERE.lock()
            {
                hidden.push((warning.machine_id, warning.label));
            }
        })
        .detach();
    }

    /// A click on a computer's row, its `computer:load` bell row or its system notification: opens
    /// the fix agent this episode already has, else starts one, from a fresh reading. A second
    /// click while the first is still starting does nothing.
    pub(crate) fn fix_computer_load(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) {
        let Some((machine_id, _, target)) = self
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
        let claimed = FIX_PENDING.lock().is_ok_and(|mut pending| {
            if pending.contains(&machine_id) {
                return false;
            }
            pending.push(machine_id.clone());
            true
        });
        if !claimed {
            return;
        }
        cx.spawn(async move |this, cx| {
            let reading_machine = machine_id.clone();
            let plan = cx
                .background_executor()
                .spawn(async move {
                    read_load(&target).and_then(|reading| fix_plan(&reading_machine, &reading))
                })
                .await;
            let started = this
                .update(cx, |this, cx| match plan {
                    Some(FixPlan {
                        machine_id,
                        session: Some((project_id, session_id)),
                        ..
                    }) => {
                        this.open_computer_load_fix_session(
                            &machine_id,
                            project_id,
                            session_id,
                            cx,
                        );
                        false
                    }
                    Some(plan) => {
                        this.start_computer_load_fix_session(&plan.machine_id, &plan.draft, cx)
                    }
                    None => {
                        this.gx_store_create_toast(
                            "info",
                            "Enough room again",
                            Some("Nothing needs freeing up on that computer right now."),
                            cx,
                        );
                        false
                    }
                })
                .unwrap_or(false);
            // Once started, the agent shows up as the reading's `fixSession` within moments; until
            // then a second click would start another.
            if started {
                cx.background_executor().timer(FIX_PENDING_FOR).await;
            }
            if let Ok(mut pending) = FIX_PENDING.lock() {
                pending.retain(|id| *id != machine_id);
            }
        })
        .detach();
    }

    fn open_computer_load_fix_session(
        &mut self,
        machine_id: &str,
        project_id: String,
        session_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = if machine_id == LOCAL_MACHINE_ID {
            ghostex_gx_core::SessionKey::local(project_id, session_id)
        } else {
            ghostex_gx_core::SessionKey::remote(machine_id, project_id, session_id)
        };
        #[cfg(not(ghostex_web))]
        self.gx_store_show_session_on_its_machine(
            &session,
            crate::app::gx_store::RowFocusOptions::default(),
            cx,
        );
        #[cfg(ghostex_web)]
        self.web_open_session_in_work_area(session, false, cx);
    }

    /// The agent that gets a prompt Ghostex wrote (Settings' default prompt agent).
    pub(crate) fn default_prompt_agent_id(&self) -> String {
        self.gx_store_launch_hud()
            .as_deref()
            .and_then(|hud| hud.get("settings"))
            .and_then(|settings| settings.get("defaultPromptAgentId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or(DEFAULT_FIX_AGENT_ID)
            .to_string()
    }

    /// Starts the default prompt agent in the computer's No project folder with `draft` typed in
    /// its chat box; only the user's Enter sends it.
    /// True when the agent was asked for.
    fn start_computer_load_fix_session(
        &mut self,
        machine_id: &str,
        draft: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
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
            return false;
        };
        let agent_id = self.default_prompt_agent_id();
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
        true
    }
}
