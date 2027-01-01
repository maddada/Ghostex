//! Opening what the search found that no other list opens: a Live page, an Inbox item, the chat of a
//! work item or an answered question, a Space, a GBot or an automation. Chats, projects, files, commands, settings and prompts go the way their
//! own rows always went. The GPUI web build compiles this file too.

#[cfg(not(ghostex_web))]
use std::time::Duration;

use ghostex_gx_core::{MachineId, SessionKey};
use gpui::Window;
use serde_json::{Map, Value};

use crate::GhostexGpuiApp;

/// The `sidebarCommand` types this file answers.
pub(crate) const QUICK_ACCESS_FOUND_TYPES: [&str; 6] = [
    "openSearchPage",
    "openSearchInboxItem",
    "openSearchChat",
    "openSearchSpace",
    "openSearchBot",
    "openSearchAutomation",
];

/// How long an automation waits for its project to become the active one.
#[cfg(not(ghostex_web))]
const PROJECT_ACTIVATION_POLL: Duration = Duration::from_millis(50);
#[cfg(not(ghostex_web))]
const PROJECT_ACTIVATION_POLLS: usize = 100;

impl GhostexGpuiApp {
    /// Answers one of [`QUICK_ACCESS_FOUND_TYPES`].
    pub(crate) fn open_quick_access_found(
        &mut self,
        command_type: &str,
        command: &Map<String, Value>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| {
            command
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let machine_id = text("machineId");
        match command_type {
            "openSearchPage" => self.open_found_page(&machine_id, text("url"), cx),
            "openSearchInboxItem" => self.open_found_inbox_item(&text("itemId"), cx),
            "openSearchChat" => {
                let session = SessionKey {
                    machine: machine_of(&machine_id),
                    project_id: text("projectId"),
                    session_id: text("sessionId"),
                };
                self.open_inbox_chat(&session, None, cx);
            }
            "openSearchSpace" => self.dispatch_native_sidebar_ui(
                serde_json::json!({ "type": "selectSpace", "spaceId": text("spaceId") }),
                cx,
            ),
            "openSearchBot" => {
                let machine = if machine_id.is_empty() {
                    ghostex_gx_core::LOCAL_MACHINE_ID.to_string()
                } else {
                    machine_id
                };
                self.open_native_sidebar_gbot_main(&machine, text("botId"), cx);
            }
            "openSearchAutomation" => self.open_found_automation(
                machine_id,
                text("projectId"),
                text("automationId"),
                window,
                cx,
            ),
            _ => {}
        }
    }

    /// Opens a page of the computer `machine_id`, empty for this one, where a link to a page opens.
    pub(crate) fn open_found_page(
        &mut self,
        machine_id: &str,
        url: String,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        {
            let remote =
                (!machine_id.is_empty()).then(|| crate::app::helpers::GpuiRemoteProjectReference {
                    remote_machine_id: machine_id.to_string(),
                    project_id: String::new(),
                });
            self.open_visual_page_link(url, remote, cx);
        }
        #[cfg(ghostex_web)]
        {
            let _ = machine_id;
            crate::app::helpers::gpui_open_external_url(&url, cx);
        }
    }

    /// A page opens as a page; anything else opens its chat, at the question when it asks one.
    fn open_found_inbox_item(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let list = self.gx_store.inbox.list();
        let rows = (list.shown())
            .flat_map(|project| project.rows().map(move |row| (project, row)))
            .chain(list.snoozed());
        let Some((session, row)) = rows
            .filter(|(project, row)| inbox_row_id(&project.machine, row) == id)
            .find_map(|(project, row)| {
                let session = SessionKey {
                    machine: project.machine.clone(),
                    project_id: project.project_id.clone(),
                    session_id: row["sessionId"].as_str()?.to_string(),
                };
                Some((session, row))
            })
        else {
            return;
        };
        if let Some(url) = row["page"]["url"].as_str().filter(|url| !url.is_empty()) {
            self.open_inbox_page(&session, url, cx);
            return;
        }
        let ask = (row["finished"] != true)
            .then(|| row["id"].as_str().map(str::to_string))
            .flatten();
        self.open_inbox_chat(&session, ask, cx);
    }

    #[cfg(ghostex_web)]
    fn open_found_automation(
        &mut self,
        _machine_id: String,
        _project_id: String,
        _automation_id: String,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_native_sidebar_command(
            serde_json::json!({ "type": "openAutomationsPage" }),
            cx,
        );
    }

    /// The Automate view of the automation's project, with the automation selected.
    #[cfg(not(ghostex_web))]
    fn open_found_automation(
        &mut self,
        machine_id: String,
        project_id: String,
        automation_id: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = (!machine_id.is_empty()).then_some(machine_id);
        if self.open_native_automate_for_routine(
            machine.as_deref(),
            &project_id,
            &automation_id,
            window,
            cx,
        ) {
            return;
        }
        let workspace_id = ghostex_gx_core::ProjectKey {
            machine: machine_of(machine.as_deref().unwrap_or_default()),
            project_id: project_id.clone(),
        }
        .to_workspace_project_id();
        if !self.dispatch_gpui_menu_bar_project_activation(&workspace_id, cx) {
            // A project that is not in the sidebar: every automation is on this page.
            if !ghostex_gx_core::sidebar_rail::rail_item_ready("allAutomations") {
                self.dispatch_gpui_app_modal_toast(
                    "info",
                    "Its project isn't open",
                    "Add the automation's project to the sidebar, then open its Automate view.",
                    cx,
                );
                return;
            }
            self.dispatch_native_sidebar_command(
                serde_json::json!({ "type": "openAutomationsPage" }),
                cx,
            );
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..PROJECT_ACTIVATION_POLLS {
                cx.background_executor()
                    .timer(PROJECT_ACTIVATION_POLL)
                    .await;
                let opened = this.update_in(cx, |app, window, cx| {
                    app.open_native_automate_for_routine(
                        machine.as_deref(),
                        &project_id,
                        &automation_id,
                        window,
                        cx,
                    )
                });
                if !matches!(opened, Ok(false)) {
                    return;
                }
            }
        })
        .detach();
    }
}

fn machine_of(machine_id: &str) -> MachineId {
    if machine_id.is_empty() {
        MachineId::Local
    } else {
        MachineId::Remote(machine_id.to_string())
    }
}

/// One Inbox row's key in the search: its own id is only its computer's.
pub(crate) fn inbox_row_id(machine: &MachineId, row: &Value) -> String {
    format!(
        "{}:{}",
        machine.remote_id().unwrap_or_default(),
        row["id"].as_str().unwrap_or_default()
    )
}
