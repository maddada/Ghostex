//! Moves a chat to another project, as the same chat: Move to Project in its menu.
//!
//! CDXC:Projects 2026-12-25 DECISION:
//! User (Q2817): "Make it harder to do by accident", in the menu as in the pill: it asks once, also
//! for a chat in No project (Q2824), opens the chat in its new project and offers Undo. Supersedes
//! the move at once with no confirm (2026-11-27, Q5262 B, Q5284 A). gxserver knows what to ask
//! (`/api/checkProjectMove`) and does the move (`/api/moveSessionToProject`, server/src/no_project/
//! move_chat.rs). The row the menu came from goes away with the gxserver update; this opens the
//! chat it became.
//! CDXC:Sidebar 2026-12-24 SEE-ALSO: packages/gx-core/src/sidebar_drag/session_place.rs (a drop on
//! another project, which changes only where the chat stands), packages/gx-core/src/sidebar_menu/session.rs
//! (`move_to_project_item`), packages/gx-chat-core/src/extras/chat_move.rs (the question's words, and
//! the chat's where pill).

use std::time::Duration;

use ghostex_gx_chat_core::extras::chat_move::MoveQuestion;
use ghostex_gx_core::{CloseConfirmation, ProjectKey, SessionKey, resolve_sidebar_agent};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::chat_move::read_move_question;
use crate::app::gx_store::chat_places::why_not_changed;
use crate::app::gx_store::git::calls::{self, Remote};

/// Stopping the agent and carrying a long chat take a while.
const MOVE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone)]
struct ProjectMove {
    session: SessionKey,
    target: ProjectKey,
    /// Whether gxserver may stop a working agent.
    stop_working: bool,
    /// Back to the project it came from, which is not asked about.
    undo: bool,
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
    /// `{type: "moveSessionToProject", sessionId: <sidebar session id>, targetProjectId, undo?}`.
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
        let go = ProjectMove {
            session,
            target,
            stop_working: false,
            undo: message["undo"] == true,
        };
        if go.undo {
            self.run_native_sidebar_project_move(go, cx);
        } else {
            self.ask_native_sidebar_project_move(go, cx);
        }
    }

    /// The computer the chat is on, whose gxserver moves it. Says so when it isn't connected.
    fn project_move_remote(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Remote> {
        let Some(machine_id) = session.machine.remote_id() else {
            return Some(None);
        };
        let target = self.gpui_remote_gxserver_request_target(machine_id);
        if target.is_none() {
            self.say_chat_not_moved("That computer isn't connected.", cx);
        }
        target.map(Some)
    }

    fn say_chat_not_moved(&mut self, reason: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast("error", "Couldn't move the chat", reason, cx);
    }

    fn ask_native_sidebar_project_move(&mut self, go: ProjectMove, cx: &mut gpui::Context<Self>) {
        let Some(remote) = self.project_move_remote(&go.session, cx) else {
            return;
        };
        let store = self.gx_store.core.presentation();
        let target = store.loaded(&go.target.machine);
        let target = target.and_then(|loaded| loaded.project(&go.target.project_id));
        let name = target.map_or_else(
            || "that project".to_string(),
            |project| project.title.clone(),
        );
        cx.spawn(async move |this, cx| {
            let question =
                read_move_question(remote, &go.session, &go.target.project_id, &name).await;
            let _ = this.update(cx, |this, cx| match question {
                Ok(question) => this.confirm_native_sidebar_project_move(go, question, cx),
                Err(error) => this.say_chat_not_moved(&why_not_changed(error.message), cx),
            });
        })
        .detach();
    }

    fn confirm_native_sidebar_project_move(
        &mut self,
        go: ProjectMove,
        question: MoveQuestion,
        cx: &mut gpui::Context<Self>,
    ) {
        let go = ProjectMove {
            stop_working: question.stops_work,
            ..go
        };
        self.gx_store_confirm_with_checkbox(
            CloseConfirmation {
                title: question.title,
                message: question.body,
                confirm_label: question.go,
            },
            None,
            // Red only when it stops something.
            !go.stop_working,
            Box::new(move |app, _, cx| app.run_native_sidebar_project_move(go, cx)),
            cx,
        );
    }

    /// "Moved to shop-website" with Undo, from a gxserver that can take the chat back.
    pub(crate) fn offer_project_move_undo(
        &mut self,
        from: &SessionKey,
        moved: &SessionKey,
        answer: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let answer = answer.get("result").unwrap_or(answer);
        let Some(project) = answer["projectName"].as_str() else {
            return;
        };
        if answer["canUndo"] != true {
            return;
        }
        let row = moved.to_sidebar_session_id();
        let back = json!({
            "type": "moveSessionToProject",
            "sessionId": row,
            "targetProjectId": from.project_id,
            "undo": true,
        });
        let title = ghostex_i18n::tr_args("Moved to {project}", &[("project", project)]);
        self.moved_chat_undo_record(back, title, row, cx);
    }

    fn run_native_sidebar_project_move(&mut self, go: ProjectMove, cx: &mut gpui::Context<Self>) {
        let Some(remote) = self.project_move_remote(&go.session, cx) else {
            return;
        };
        let params = json!({
            "projectId": go.session.project_id,
            "sessionId": go.session.session_id,
            "targetProjectId": go.target.project_id,
            "stopWorking": go.stop_working,
            "undo": go.undo,
        });
        self.gx_store_chat_moves(&go.session, &go.target, cx);
        cx.spawn(async move |this, cx| {
            let result = calls::call(
                remote,
                "/api/moveSessionToProject",
                params,
                Some(MOVE_TIMEOUT),
            )
            .await;
            let (moved, answer) = match result {
                Ok(answer) => (moved_session(&answer, &go), answer),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_chat_move_over(&go.session, cx);
                        if error.code.as_deref() == Some("agentWorking") && !go.stop_working {
                            this.ask_before_moving_working_session(go, &error.message, cx);
                            return;
                        }
                        this.say_chat_not_moved(&why_not_changed(error.message), cx);
                    });
                    return;
                }
            };
            // The moved chat's row arrives with gxserver's project update; give it a moment so the
            // focus finds it.
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_chat_move_over(&go.session, cx);
                this.dispatch_native_sidebar_command(
                    json!({
                        "type": "focusSession",
                        "sessionId": moved.to_sidebar_session_id(),
                    }),
                    cx,
                );
                if !go.undo {
                    this.offer_project_move_undo(&go.session, &moved, &answer, cx);
                }
            });
        })
        .detach();
    }

    /// The chat's agent started working after the question, or on an older gxserver.
    fn ask_before_moving_working_session(
        &mut self,
        go: ProjectMove,
        reason: &str,
        cx: &mut gpui::Context<Self>,
    ) {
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
        self.confirm_native_sidebar_project_move(go, MoveQuestion::working(&agent, reason), cx);
    }
}
