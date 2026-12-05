//! The board's agent-conversation half: the agents Start work can use, the sessions linked to
//! beads, Start work itself and jumping to a linked session. Like the React board, these go to the
//! Rust store (gx_store/create/board.rs), which owns agents, sessions and focus routing, through
//! the same board request; its answer comes back through `native_kanban_receive_conversation_response`.

use std::time::Duration;

use gpui::Context;
use serde_json::{Value, json};

use super::model::{KanbanConversationState, KanbanStartTarget};
use super::state::{KanbanConversationRequest, KanbanPendingMove, KanbanRefreshMode};
use super::text::agent_work_prompt;
use crate::GhostexGpuiApp;
use crate::app::window::{GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastLevel};

const REQUEST_PREFIX: &str = "native-kanban-";
/// The React board's bridge timeout, after which a request that never came back stops blocking.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Request ids only have to be unique within this app, whose own board receives the answers; a
/// counter also works in the GPUI web build, which has no `uuid`.
static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl GhostexGpuiApp {
    fn native_kanban_conversation_request(
        &mut self,
        action: &str,
        extra: Value,
        kind: KanbanConversationRequest,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(project) = self.native_kanban.project.clone() else {
            return false;
        };
        let request_id = format!(
            "{REQUEST_PREFIX}{}",
            NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let mut request = json!({
            "action": action,
            "projectPath": project.project_path,
            "requestId": request_id,
        });
        if let Some(project_id) = project.project_id {
            request["projectId"] = json!(project_id);
        }
        if let Some(remote_machine_id) = project.remote_machine_id {
            request["remoteMachineId"] = json!(remote_machine_id);
        }
        if let Some(editor_id) = self.native_kanban_project_editor_id() {
            request["projectEditorId"] = json!(editor_id);
        }
        if let (Some(request), Some(extra)) = (request.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                request.insert(key.clone(), value.clone());
            }
        }
        self.native_kanban
            .conversation_requests
            .insert(request_id.clone(), kind);
        if !self.dispatch_gpui_project_board_conversation_request(&request, cx) {
            self.native_kanban.conversation_requests.remove(&request_id);
            return false;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REQUEST_TIMEOUT).await;
            let _ = this.update(cx, |this, cx| {
                match this.native_kanban.conversation_requests.remove(&request_id) {
                    Some(
                        KanbanConversationRequest::StartWork { .. }
                        | KanbanConversationRequest::SendToCoordinator
                        | KanbanConversationRequest::SetStartTarget { .. }
                        | KanbanConversationRequest::Jump,
                    ) => {
                        this.native_kanban.busy_ticket = None;
                        this.native_kanban_notify(cx);
                    }
                    Some(KanbanConversationRequest::State) | None => {}
                }
            });
        })
        .detach();
        true
    }

    pub(crate) fn native_kanban_request_conversation_state(&mut self, cx: &mut Context<Self>) {
        let already_pending = self
            .native_kanban
            .conversation_requests
            .values()
            .any(|kind| matches!(kind, KanbanConversationRequest::State));
        if !already_pending {
            self.native_kanban_conversation_request(
                "getState",
                json!({}),
                KanbanConversationRequest::State,
                cx,
            );
        }
    }

    /// `startTicketWork`: launch the ticket's agent on the bead, then move it to In Progress.
    pub(crate) fn native_kanban_start_work(&mut self, ticket_id: &str, cx: &mut Context<Self>) {
        if self.native_kanban.busy_ticket.is_some() {
            return;
        }
        let Some(ticket) = self.native_kanban.ticket(ticket_id).cloned() else {
            return;
        };
        let Some(agent) = self
            .native_kanban
            .conversation
            .start_agent_for(ticket.issue.assignee.as_deref())
            .cloned()
        else {
            self.native_kanban_toast(
                "Could not start ticket work",
                "No agent is configured to start work with.",
                cx,
            );
            return;
        };
        let request = json!({
            "agentId": agent.agent_id,
            "beadDisplayId": ticket.display_id,
            "beadId": ticket.issue.id,
            "prompt": agent_work_prompt(&ticket),
            "startLocation": "currentProject",
            "ticketTitle": ticket.issue.title,
        });
        if self.native_kanban_conversation_request(
            "startWork",
            request,
            KanbanConversationRequest::StartWork {
                ticket_id: ticket.issue.id.clone(),
            },
            cx,
        ) {
            self.native_kanban.busy_ticket = Some(ticket.issue.id.clone());
        } else {
            self.native_kanban_toast(
                "Could not start ticket work",
                "Ghostex is not ready yet. Try again in a moment.",
                cx,
            );
        }
        self.native_kanban_notify(cx);
    }

    /// Start work as the project's default says: to its coordinator, or a new session. The
    /// ticket panel's button, the card's menu and Create & Start all come here.
    pub(crate) fn native_kanban_start_default(&mut self, ticket_id: &str, cx: &mut Context<Self>) {
        let conversation = &self.native_kanban.conversation;
        if conversation.coordinator.is_some()
            && conversation.start_target == KanbanStartTarget::Coordinator
        {
            self.native_kanban_send_to_coordinator(ticket_id, false, cx);
        } else {
            self.native_kanban_start_work(ticket_id, cx);
        }
    }

    /// A row of the Start work arrow's menu: sends the bead that way now and makes it the
    /// project's default (Q497). The button shows the new default only once gxserver saved it
    /// (the answer's board state), so a failed send leaves it as it was. A new session waits for
    /// the save: both rewrite the project's board details, and the save would drop the new link.
    pub(crate) fn native_kanban_pick_start_target(
        &mut self,
        ticket_id: &str,
        target: KanbanStartTarget,
        cx: &mut Context<Self>,
    ) {
        if self.native_kanban.busy_ticket.is_some() {
            return;
        }
        // As the main button does: the board shows the card move or the notice.
        self.native_kanban.panel = None;
        match target {
            KanbanStartTarget::Coordinator => {
                self.native_kanban_send_to_coordinator(ticket_id, true, cx);
            }
            KanbanStartTarget::NewSession => {
                if self.native_kanban_conversation_request(
                    "setStartWorkTarget",
                    json!({ "target": target.wire() }),
                    KanbanConversationRequest::SetStartTarget {
                        then_start: ticket_id.to_string(),
                    },
                    cx,
                ) {
                    self.native_kanban.busy_ticket = Some(ticket_id.to_string());
                } else {
                    self.native_kanban_start_work(ticket_id, cx);
                }
            }
        }
        self.native_kanban_notify(cx);
    }

    /// Sends the bead to the project's main coordinator. The card keeps its lane until the
    /// coordinator's session links to it (Q500); `remember` also makes the coordinator the
    /// project's default.
    fn native_kanban_send_to_coordinator(
        &mut self,
        ticket_id: &str,
        remember: bool,
        cx: &mut Context<Self>,
    ) {
        if self.native_kanban.busy_ticket.is_some() {
            return;
        }
        let Some(ticket) = self.native_kanban.ticket(ticket_id).cloned() else {
            return;
        };
        if self.native_kanban_conversation_request(
            "sendToCoordinator",
            json!({ "beadId": ticket.issue.id, "rememberTarget": remember }),
            KanbanConversationRequest::SendToCoordinator,
            cx,
        ) {
            self.native_kanban.busy_ticket = Some(ticket.issue.id.clone());
        } else {
            self.native_kanban_toast(
                "Could not send to coordinator",
                "Ghostex is not ready yet. Try again in a moment.",
                cx,
            );
        }
        self.native_kanban_notify(cx);
    }

    /// `jumpToConversation`: open (or resume) the session linked to a bead.
    pub(crate) fn native_kanban_jump_to_session(
        &mut self,
        ticket_id: &str,
        cx: &mut Context<Self>,
    ) {
        if self.native_kanban.busy_ticket.is_some() {
            return;
        }
        let Some(link) = self
            .native_kanban
            .conversation
            .primary_link_for(ticket_id)
            .cloned()
        else {
            return;
        };
        if self.native_kanban_conversation_request(
            "jumpToConversation",
            json!({ "beadId": link.bead_id, "sessionId": link.ghostex_session_id }),
            KanbanConversationRequest::Jump,
            cx,
        ) {
            self.native_kanban.busy_ticket = Some(ticket_id.to_string());
        }
        self.native_kanban_notify(cx);
    }

    /// Takes the store's answer when it belongs to a native Kanban request. Returns
    /// whether it did.
    pub(crate) fn native_kanban_receive_conversation_response(
        &mut self,
        response: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(request_id) = response["requestId"]
            .as_str()
            .filter(|id| id.starts_with(REQUEST_PREFIX))
        else {
            return false;
        };
        let Some(kind) = self.native_kanban.conversation_requests.remove(request_id) else {
            return true;
        };
        let ok = response["ok"] == true;
        let mut changed = false;
        if ok && response["payload"].is_object() {
            let conversation = KanbanConversationState::from_value(&response["payload"]);
            if conversation != self.native_kanban.conversation {
                self.native_kanban.conversation = conversation;
                changed = true;
            }
        }
        match kind {
            KanbanConversationRequest::State => {}
            KanbanConversationRequest::SetStartTarget { then_start } => {
                // The pick starts the bead whether or not the default was saved; the button
                // shows whatever gxserver answered.
                changed = true;
                self.native_kanban.busy_ticket = None;
                self.native_kanban_start_work(&then_start, cx);
            }
            KanbanConversationRequest::SendToCoordinator => {
                changed = true;
                self.native_kanban.busy_ticket = None;
                let sent = &response["payload"]["lastSend"];
                if !ok {
                    let message = response["error"]
                        .as_str()
                        .unwrap_or("The bead could not be sent.")
                        .to_string();
                    self.native_kanban_toast("Could not send to coordinator", &message, cx);
                } else if sent["alreadyLinked"] == true {
                    self.native_kanban_notice(
                        "Already has a session",
                        "This bead is already being worked. Open it with Go to Session.",
                        "info",
                        cx,
                    );
                } else {
                    let coordinator = sent["coordinator"]["title"]
                        .as_str()
                        .map(str::trim)
                        .filter(|title| !title.is_empty())
                        .unwrap_or("The coordinator")
                        .to_string();
                    self.native_kanban_notice(
                        "Sent to coordinator",
                        &format!(
                            "{coordinator} will start a session for it and link it to this card."
                        ),
                        "info",
                        cx,
                    );
                }
            }
            KanbanConversationRequest::Jump => {
                changed = true;
                self.native_kanban.busy_ticket = None;
                if !ok {
                    let message = response["error"]
                        .as_str()
                        .unwrap_or("Could not jump to the linked conversation.")
                        .to_string();
                    self.native_kanban_toast("Could not open the session", &message, cx);
                }
            }
            KanbanConversationRequest::StartWork { ticket_id } => {
                changed = true;
                self.native_kanban.busy_ticket = None;
                if ok {
                    self.native_kanban_mark_in_progress(&ticket_id, cx);
                } else {
                    let message = response["error"]
                        .as_str()
                        .unwrap_or("Could not start ticket work.")
                        .to_string();
                    self.native_kanban_toast("Could not start ticket work", &message, cx);
                }
            }
        }
        // The poll asks for this state every few seconds; redraw only when it moved.
        if changed {
            self.native_kanban_notify(cx);
        }
        true
    }

    /// After Start work: the card moves to In Progress at once, and bd follows in the background.
    fn native_kanban_mark_in_progress(&mut self, ticket_id: &str, cx: &mut Context<Self>) {
        let state = &mut self.native_kanban;
        state.move_serial += 1;
        let token = state.move_serial;
        state.pending_moves.insert(
            ticket_id.to_string(),
            KanbanPendingMove {
                beads_status: "in_progress".to_string(),
                token,
            },
        );
        self.native_kanban_set_local_status(ticket_id, "in_progress");
        let issue_id = ticket_id.to_string();
        self.native_kanban_spawn(
            move |context| async move {
                super::beads::beads_call(
                    &context,
                    json!({ "action": "updateStatus", "issueId": issue_id, "status": "in_progress" }),
                )
                .await
            },
            {
                let ticket_id = ticket_id.to_string();
                move |this, result, cx| {
                    if this
                        .native_kanban
                        .pending_moves
                        .get(&ticket_id)
                        .is_some_and(|pending| pending.token == token)
                    {
                        this.native_kanban.pending_moves.remove(&ticket_id);
                    }
                    if let Err(error) = result {
                        this.native_kanban.error = Some(error);
                        this.native_kanban_notify(cx);
                    }
                    this.native_kanban_refresh(KanbanRefreshMode::Background, cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn native_kanban_toast(
        &mut self,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        self.native_kanban_notice(title, description, "error", cx);
    }

    /// A toast at `level` (`error`, `info`, `success`).
    pub(crate) fn native_kanban_notice(
        &mut self,
        title: &str,
        description: &str,
        level: &str,
        cx: &mut Context<Self>,
    ) {
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                copy_text: None,
                id: format!("native-kanban-{}", title.to_lowercase().replace(' ', "-")),
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: Some(description.to_string()).filter(|text| !text.is_empty()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }
}
