//! Moves a chat to another project, as the same chat: a row dropped on that project, and Move to
//! project in the menu of a chat in No project.
//!
//! CDXC:Projects 2026-11-27 DECISION:
//! User (Q5262 B, Q5284 A), of the menu: the chat moves at once, with no confirm, and opens in its
//! new project. gxserver does the move (`/api/moveSessionToProject`, server/src/no_project/
//! move_chat.rs). The row the menu came from goes away with the gxserver update; this opens the
//! chat it became.
//! CDXC:Sidebar 2026-12-23 SEE-ALSO: packages/gx-core/src/sidebar_drag/session_to_project.rs (the
//! drop, with the user's decision), packages/gx-core/src/sidebar_menu/session.rs
//! (`move_to_project_item`), packages/gx-chat-core/src/extras/chat_move.rs (the chat's where pill,
//! which asks about a working agent in the same words).

use std::time::Duration;

use ghostex_gx_core::{CloseConfirmation, ProjectKey, SessionKey, resolve_sidebar_agent};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::git::calls;

/// Stopping the agent and carrying a long chat take a while.
const MOVE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone)]
struct ProjectMove {
    session: SessionKey,
    target: ProjectKey,
    /// The user-made group of the target project the chat was dropped on.
    subgroup: Option<String>,
    /// Whether gxserver may stop a working agent. `None` does not ask it, and it stops one.
    stop_working: Option<bool>,
}

/// Where the chat is after gxserver's answer, which carries it as `session`.
fn moved_session(answer: &Value, asked: &ProjectMove) -> SessionKey {
    let session = &answer.get("result").unwrap_or(answer)["session"];
    let text = |key: &str, otherwise: &str| session[key].as_str().unwrap_or(otherwise).to_string();
    SessionKey {
        machine: asked.session.machine.clone(),
        project_id: text("projectId", &asked.target.project_id),
        session_id: text("sessionId", &asked.session.session_id),
    }
}

impl GhostexGpuiApp {
    /// `{type: "moveSessionToProject", sessionId: <sidebar session id>, targetProjectId}`.
    pub(crate) fn move_native_sidebar_session_to_project(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session) = message["sessionId"]
            .as_str()
            .and_then(SessionKey::parse_sidebar_session_id)
        else {
            return;
        };
        let Some(target_project_id) = message["targetProjectId"].as_str() else {
            return;
        };
        let target = ProjectKey {
            machine: session.machine.clone(),
            project_id: target_project_id.to_string(),
        };
        self.run_native_sidebar_project_move(
            ProjectMove {
                session,
                target,
                subgroup: None,
                stop_working: None,
            },
            cx,
        );
    }

    /// A row released on another project (`drop_command` with `toProject`), planned again as the
    /// drop line's own drops are.
    pub(super) fn move_dropped_native_sidebar_session_to_project(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(drop) = self
            .gx_store_plan_sidebar_session_drop(command)
            .and_then(|drop| drop.to_project)
        else {
            return;
        };
        self.run_native_sidebar_project_move(
            ProjectMove {
                session: drop.session,
                target: drop.target,
                subgroup: drop.subgroup,
                stop_working: Some(false),
            },
            cx,
        );
    }

    fn run_native_sidebar_project_move(&mut self, go: ProjectMove, cx: &mut gpui::Context<Self>) {
        // A connected computer's chat moves on that computer's gxserver.
        let remote = match go.session.machine.remote_id() {
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Couldn't move the chat",
                        "That computer isn't connected.",
                        cx,
                    );
                    return;
                }
            },
            None => None,
        };
        let mut params = json!({
            "projectId": go.session.project_id,
            "sessionId": go.session.session_id,
            "targetProjectId": go.target.project_id,
        });
        if let Some(stop_working) = go.stop_working {
            params["stopWorking"] = json!(stop_working);
        }
        cx.spawn(async move |this, cx| {
            let result = calls::call(
                remote,
                "/api/moveSessionToProject",
                params,
                Some(MOVE_TIMEOUT),
            )
            .await;
            let moved = match result {
                Ok(answer) => moved_session(&answer, &go),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        if error.code.as_deref() == Some("agentWorking")
                            && go.stop_working == Some(false)
                        {
                            this.ask_before_moving_working_session(go, cx);
                            return;
                        }
                        this.dispatch_gpui_workspace_action_toast(
                            "error",
                            "Couldn't move the chat",
                            &error.message,
                            cx,
                        );
                    });
                    return;
                }
            };
            if let Some(subgroup) = go.subgroup {
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_place_created_session_in_subgroup(
                        &moved.project_key(),
                        &moved.session_id,
                        &subgroup,
                        cx,
                    );
                });
            }
            // The moved chat's row arrives with gxserver's project update; give it a moment so the
            // focus finds it.
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.dispatch_native_sidebar_command(
                    json!({
                        "type": "focusSession",
                        "sessionId": moved.to_sidebar_session_id(),
                    }),
                    cx,
                );
            });
        })
        .detach();
    }

    /// The dropped chat's agent is working: moving stops it, so that is asked once.
    fn ask_before_moving_working_session(&mut self, go: ProjectMove, cx: &mut gpui::Context<Self>) {
        let agent_id = self
            .gx_store
            .core
            .presentation()
            .session(&go.session)
            .and_then(|row| row.agent_id.clone())
            .unwrap_or_default();
        let hud = self
            .gx_store
            .runtime_facts
            .hud()
            .map(std::ops::Deref::deref);
        let agent = resolve_sidebar_agent(hud, &agent_id)
            .map(|agent| agent.name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "The agent".to_string());
        self.gx_store_confirm_in_app(
            CloseConfirmation {
                title: format!("{agent} is still working"),
                message: "Moving stops it. Anything it was in the middle of stays unfinished."
                    .to_string(),
                confirm_label: "Stop and move".to_string(),
            },
            Box::new(move |app, cx| {
                app.run_native_sidebar_project_move(
                    ProjectMove {
                        stop_working: Some(true),
                        ..go
                    },
                    cx,
                );
            }),
            cx,
        );
    }
}
