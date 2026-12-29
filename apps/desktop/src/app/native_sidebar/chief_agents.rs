//! The agents Ghostex AI can run on, as its menu's Change Agent lists them and as the chat's model
//! picker moves it to one: read from `/api/chief` status per computer, again each time the menu
//! opens.
//!
//! CDXC:Chief 2026-12-17 WHY (GitHub #1807): Change Agent used the list a click on the old static
//! row had read, and a click on Ghostex AI's session row never reads it, so the row stayed greyed
//! out with no reason. Its items also went in front of the row menu's placeholder, which only loads
//! as the menu's first item, so "Loading…" never went away. They now join the menu when it is
//! answered ([`GhostexGpuiApp::with_native_sidebar_chief_rows`]), and the list says when it is
//! still loading or failed.
//! SEE-ALSO: packages/gx-chat-core/src/menus/picker/actions.rs (`changeChiefAgent`),
//! server/src/chief/endpoint.rs (`setAgent`).

use std::time::Duration;

use ghostex_gx_core::{LOCAL_MACHINE_ID, SessionKey};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

/// The waits before each read of the list; after the last one fails the menu offers Try Again.
const READ_WAITS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(3),
];

/// How long one read may take, so one that never answers still reaches the next try.
const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// The key a menu's Change Agent row names its computer with, so an open menu can be filled in.
const AGENTS_OF: &str = "chiefAgentsOf";

/// One agent of `/api/chief` status `agents`.
#[derive(Clone, Debug)]
pub(crate) struct ChiefAgent {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    family: Option<String>,
}

/// One past chat of Ghostex AI, from `/api/chief` status `pastChats`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChiefEarlierChat {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) title: String,
    /// ISO time; empty when unknown.
    pub(super) last_active_at: String,
    /// It is restored to open it.
    pub(super) closed: bool,
}

/// What this app knows of one computer's list.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChiefAgents {
    pub(crate) agents: Vec<ChiefAgent>,
    /// The agent its Ghostex AI runs on now.
    pub(crate) current: Option<String>,
    /// Its gxserver gives the same chat to the picked agent; an older one starts a new chat.
    pub(super) in_place: bool,
    /// Last-seen earlier chats from `/api/chief` status so Earlier Chats… opens instantly.
    pub(super) earlier_chats: Option<Vec<ChiefEarlierChat>>,
    reading: bool,
    /// `None` before the first read ended, else whether the last one was answered.
    answered: Option<bool>,
}

impl ChiefAgents {
    /// Change Agent's submenu.
    fn menu_rows(&self, machine_id: &str) -> Vec<Value> {
        if !self.agents.is_empty() {
            return self
                .agents
                .iter()
                .map(|agent| {
                    json!({
                        "label": agent.name,
                        "checked": self.current.as_deref() == Some(agent.agent_id.as_str()),
                        "command": { "type": "chief", "op": "setAgent", "agentId": agent.agent_id, "machineId": machine_id },
                    })
                })
                .collect();
        }
        match self.answered {
            Some(true) if !self.reading => {
                vec![json!({ "label": "No agent can run Ghostex AI yet", "disabled": true })]
            }
            Some(false) if !self.reading => vec![
                json!({ "label": "The agents didn't load", "disabled": true }),
                json!({
                    "label": "Try Again",
                    "icon": "refresh",
                    "keepOpen": true,
                    "command": { "type": "chief", "op": "loadAgents", "machineId": machine_id },
                }),
            ],
            _ => vec![json!({ "label": "Loading agents…", "icon": "loader2", "disabled": true })],
        }
    }
}

async fn read_chief_status(
    target: Option<crate::GpuiRemoteGxserverRequestTarget>,
) -> Result<Value, crate::app::gx_store::GxRpcError> {
    crate::app::gx_store::gx_rpc_with_timeout(
        target,
        "/api/chief",
        json!({ "op": "status" }),
        READ_TIMEOUT,
    )
    .await
}

impl GhostexGpuiApp {
    /// Ghostex AI's Change Agent row for `machine_id`'s menu.
    pub(super) fn native_sidebar_chief_agents_row(
        &self,
        machine_id: &str,
        has_chief: bool,
    ) -> Value {
        let rows = self
            .native_sidebar
            .chief_agents
            .get(machine_id)
            .cloned()
            .unwrap_or_default()
            .menu_rows(machine_id);
        json!({
            "label": "Change Agent",
            "icon": "robot",
            "disabled": !has_chief,
            "children": rows,
            AGENTS_OF: machine_id,
        })
    }

    /// The menu rows of the session row `session_id`, with Ghostex AI's own first when that row is
    /// a computer's Ghostex AI. Both stores answer a row's menu through this.
    pub(crate) fn with_native_sidebar_chief_rows(
        &mut self,
        session_id: &str,
        rows: Vec<Value>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<Value> {
        let Some(key) = SessionKey::parse_sidebar_session_id(session_id) else {
            return rows;
        };
        let is_chief = self
            .gx_store
            .core
            .presentation()
            .loaded(&key.machine)
            .and_then(|loaded| loaded.server_session(&key.project_id, &key.session_id))
            .is_some_and(|session| session.is_chief);
        if rows.is_empty() || !is_chief {
            return rows;
        }
        let machine = key.machine.remote_id().unwrap_or(LOCAL_MACHINE_ID);
        self.load_native_sidebar_chief_agents(machine, cx);
        let mut items = self.native_sidebar_chief_menu_rows(machine, true);
        items.push(json!({ "separator": true }));
        items.extend(rows);
        items
    }

    /// Keeps what `/api/chief` status says of `machine_id`'s agents.
    pub(super) fn remember_native_sidebar_chief_status(
        &mut self,
        machine_id: &str,
        status: &Value,
    ) {
        let text = |row: &Value, key: &str| row[key].as_str().map(str::to_string);
        let agents = status["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let agent_id = text(row, "agentId")?;
                Some(ChiefAgent {
                    name: text(row, "name").unwrap_or_else(|| agent_id.clone()),
                    family: text(row, "family"),
                    agent_id,
                })
            })
            .collect();
        // A computer from before `pastChats` says only the ones still open.
        let earlier_chats = status["pastChats"]
            .as_array()
            .or(status["earlierChats"].as_array())
            .map(|chats| {
                chats
                    .iter()
                    .filter_map(|chat| {
                        Some(ChiefEarlierChat {
                            project_id: chat["projectId"].as_str()?.to_string(),
                            session_id: chat["sessionId"].as_str()?.to_string(),
                            title: chat["title"]
                                .as_str()
                                .unwrap_or(super::chief_row_view::CHIEF_LABEL)
                                .to_string(),
                            last_active_at: text(chat, "lastActiveAt").unwrap_or_default(),
                            closed: chat["closed"] == true,
                        })
                    })
                    .collect::<Vec<_>>()
            });
        let known = self
            .native_sidebar
            .chief_agents
            .entry(machine_id.to_string())
            .or_default();
        known.agents = agents;
        known.current = text(&status["chief"], "agentId");
        known.in_place = status["changesAgentInPlace"] == true;
        if earlier_chats.is_some() {
            known.earlier_chats = earlier_chats;
        }
        known.answered = Some(true);
        self.refill_open_chief_agents_menu(machine_id);
    }

    /// Reads `machine_id`'s list, trying again by itself a couple of times, and fills the menu in
    /// if it is open.
    pub(super) fn load_native_sidebar_chief_agents(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = machine_id.to_string();
        let known = self
            .native_sidebar
            .chief_agents
            .entry(machine.clone())
            .or_default();
        if known.reading {
            return;
        }
        known.reading = true;
        self.refill_open_chief_agents_menu(&machine);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut answer = None;
            for wait in READ_WAITS {
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                let Ok(target) =
                    this.update(cx, |app, _| app.native_sidebar_chief_target(&machine))
                else {
                    return;
                };
                let Ok(target) = target else {
                    continue;
                };
                let status = read_chief_status(target).await;
                if let Ok(status) = status {
                    answer = Some(status);
                    break;
                }
            }
            let _ = this.update(cx, |app, cx| {
                if let Some(known) = app.native_sidebar.chief_agents.get_mut(&machine) {
                    known.reading = false;
                    known.answered = Some(answer.is_some());
                }
                match answer {
                    Some(status) => app.remember_native_sidebar_chief_status(&machine, &status),
                    None => app.refill_open_chief_agents_menu(&machine),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the list as it is now into an open menu of `machine_id`'s Ghostex AI, and into its
    /// Change Agent submenu when that is open too.
    fn refill_open_chief_agents_menu(&mut self, machine_id: &str) {
        let rows = self
            .native_sidebar
            .chief_agents
            .get(machine_id)
            .cloned()
            .unwrap_or_default()
            .menu_rows(machine_id);
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        for index in 0..menu.panels.len() {
            let panel = &mut menu.panels[index];
            let Some(row) = panel
                .items
                .iter()
                .position(|item| item[AGENTS_OF] == machine_id)
            else {
                continue;
            };
            if panel.items[row]["children"] == json!(rows) {
                return;
            }
            panel.items[row]["children"] = json!(rows);
            if panel.child_item == Some(row)
                && let Some(submenu) = menu.panels.get_mut(index + 1)
            {
                submenu.replace_items(rows);
            }
            return;
        }
    }

    /// The model picker of `session`'s chat, a computer's Ghostex AI, chose another agent's model:
    /// the same change as Change Agent, asked the same way, starting on that model.
    pub(crate) fn change_chief_agent_from_chat(
        &mut self,
        session: &SessionKey,
        pick: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| {
            pick[key]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let Some(provider) = text("provider") else {
            return;
        };
        let (model, effort) = (text("model"), text("effort"));
        let (project_id, chat_id) = (session.project_id.clone(), session.session_id.clone());
        let machine = session
            .machine
            .remote_id()
            .unwrap_or(LOCAL_MACHINE_ID)
            .to_string();
        let Some(target) = self.chief_target_or_toast(&machine, cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let status = read_chief_status(target).await;
            let _ = this.update(cx, |app, cx| {
                let status = match status {
                    Ok(status) => status,
                    Err(error) => {
                        app.dispatch_gpui_app_modal_toast(
                            "warning",
                            "The agent didn't change",
                            &error.message,
                            cx,
                        );
                        return;
                    }
                };
                app.remember_native_sidebar_chief_status(&machine, &status);
                // An open chat can still say it is Ghostex AI after another client replaced it.
                let chief = &status["chief"];
                if chief["projectId"].as_str() != Some(project_id.as_str())
                    || chief["sessionId"].as_str() != Some(chat_id.as_str())
                {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "This is an earlier chat",
                        "Ghostex AI has moved to a newer chat. Open it from the sidebar to change its agent.",
                        cx,
                    );
                    return;
                }
                let agent = app
                    .native_sidebar
                    .chief_agents
                    .get(&machine)
                    .and_then(|known| {
                        known
                            .agents
                            .iter()
                            .find(|agent| agent.family.as_deref() == Some(provider.as_str()))
                    })
                    .cloned();
                let Some(agent) = agent else {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Ghostex AI can't run on that agent",
                        "Pick one that Change Agent lists: right-click Ghostex AI in the sidebar.",
                        cx,
                    );
                    return;
                };
                let mut params = json!({ "op": "setAgent", "agentId": agent.agent_id });
                if let Some(model) = model {
                    params["agentModel"] = json!(model);
                }
                if let Some(effort) = effort {
                    params["agentEffort"] = json!(effort);
                }
                app.change_native_sidebar_chief_agent(machine, params, cx);
            });
        })
        .detach();
    }
}
