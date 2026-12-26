//! The move of a new chat to another project of its computer, asked as its message is sent, and
//! what became of it when the answer did not arrive.
//!
//! CDXC:Drafts 2026-12-26 WHY: a move can succeed while its answer is lost (the remote call gives
//! up after 15 seconds, or gxserver fails after it saved the move). The app took that for a refusal
//! and put the message back into the old chat's box, which closed a moment later because the chat
//! had moved, and the message went with it. So a missing answer decides nothing: the message stays
//! on screen as sent until the sessions of the target project say whether the chat is there. The
//! box's text is saved before the move, and gxserver takes it along, so closing the app in between
//! loses nothing either.

use std::time::Duration;

use futures::future::{Either, select};
use ghostex_gx_chat_core::composer::draft_sync::keeps_out_of_drafts;
use ghostex_gx_core::{LOCAL_MACHINE_ID, SessionKey};
use serde_json::{Value, json};

use super::rpc_types::GxRpcError;
use super::unified_new_session::is_move_draft_unsupported_error;
use crate::GhostexGpuiApp;
use crate::app::native_chat::state::PendingDraftSend;
use crate::app::remote_conn::sidebar_rpc::{
    GpuiRemoteSidebarRpcMode, gpui_remote_sidebar_rpc_failure_reason,
};

const REMOTE_TIMEOUT: Duration = Duration::from_secs(15);
/// How often the sidebar's own sessions are looked at while the move has not answered.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// How long until the computer is asked again where the chat is.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(2);

/// What became of the move.
pub(super) enum DraftSendMove {
    Moved {
        project_id: String,
        session_id: String,
    },
    /// The computer's gxserver is from before moves.
    Unsupported,
    /// The chat is where it was; the reason for the user.
    NotMoved(String),
}

/// Whether the target project's session list has the chat, or `None` while nobody has said.
fn chat_is_there(answer: &Result<Value, GxRpcError>, session_id: &str) -> Option<bool> {
    match answer {
        Ok(listed) => listed["sessions"]
            .as_array()
            .map(|sessions| sessions.iter().any(|row| row["sessionId"] == session_id)),
        // gxserver's own refusal (the project is gone there) is an answer; a dead line is not.
        Err(error) => error.code.is_some().then_some(false),
    }
}

impl GhostexGpuiApp {
    /// Whether a chat of the workspace is on its way to another project with its first message.
    pub(crate) fn draft_send_is_moving(&self, cx: &gpui::App) -> bool {
        self.native_chat_views.iter().any(|(session_id, view)| {
            self.agents_workspace.session(*session_id).is_some()
                && view.read(cx).pending_target_move_in_flight
        })
    }

    /// Moves `send`'s chat with `params` (`/api/moveDraftSession`) and answers once it is known
    /// where the chat is, however long the computer is away.
    pub(super) fn gx_store_move_draft_for_send(
        &mut self,
        send: &PendingDraftSend,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<DraftSendMove> {
        let send = send.clone();
        cx.spawn(async move |this, cx| {
            let gone = || DraftSendMove::NotMoved(String::new());
            let machine_id = send.target.machine_id.clone();
            let target_project_id = send.target.project_id.clone();
            let session_id = send.from_session_id.clone();

            // The text the old chat holds goes along with the move (gxserver, agents/drafts.rs).
            if !send.original_draft.trim().is_empty() && !keeps_out_of_drafts(&send.original_draft)
            {
                let mut version = send.submission["draftVersion"].clone();
                // A coordinator's message is the draft's next revision, with its guide line.
                if send.starting_coordinator {
                    version["revision"] =
                        json!(version["revision"].as_u64().unwrap_or(1).saturating_sub(1));
                }
                let save = json!({
                    "projectId": send.from_project_id,
                    "sessionId": send.from_session_id,
                    "clientId": "desktop-draft-send",
                    "content": send.original_draft,
                    "draftVersion": version,
                });
                let Ok(saved) = this.update(cx, |this, cx| {
                    this.gx_store_ask_machine(&machine_id, "/api/setSessionChatDraft", save, cx)
                }) else {
                    return gone();
                };
                // Nobody there: nothing was asked to move.
                if let Err(error) = saved.await
                    && error.code.is_none()
                {
                    return DraftSendMove::NotMoved(error.message);
                }
            }

            let target = if machine_id == LOCAL_MACHINE_ID {
                SessionKey::local(target_project_id.as_str(), session_id.as_str())
            } else {
                SessionKey::remote(
                    machine_id.as_str(),
                    target_project_id.as_str(),
                    session_id.as_str(),
                )
            };
            let moved = || DraftSendMove::Moved {
                project_id: target_project_id.clone(),
                session_id: session_id.clone(),
            };
            let Ok(mut answer) =
                this.update(cx, |this, cx| this.gx_store_ask_draft_move(&machine_id, params, cx))
            else {
                return gone();
            };
            // The sidebar may show the chat in its new project before, or without, an answer.
            let answer = loop {
                let look = cx.background_executor().timer(LOOK_EVERY);
                match select(answer, look).await {
                    Either::Left((answer, _)) => break answer,
                    Either::Right((_, waiting)) => answer = waiting,
                }
                let seen = this.update(cx, |this, _| {
                    let store = this.gx_store.core.presentation();
                    store.loaded_live(&target.machine).is_some() && store.session(&target).is_some()
                });
                match seen {
                    Ok(true) => return moved(),
                    Ok(false) => {}
                    Err(_) => return gone(),
                }
            };
            let error = match answer {
                Ok(response) => {
                    let id = |key: &str, otherwise: &str| {
                        response[key].as_str().unwrap_or(otherwise).to_string()
                    };
                    return DraftSendMove::Moved {
                        project_id: id("projectId", &target_project_id),
                        session_id: id("sessionId", &session_id),
                    };
                }
                Err(error)
                    if is_move_draft_unsupported_error(error.code.as_deref(), &error.message) =>
                {
                    return DraftSendMove::Unsupported;
                }
                Err(error) => error,
            };

            let list = json!({
                "projectId": target_project_id,
                "includeStopped": false,
                "slim": true,
            });
            let mut told = false;
            loop {
                let Ok(listed) = this.update(cx, |this, cx| {
                    this.gx_store_ask_machine(&machine_id, "/api/listSessions", list.clone(), cx)
                }) else {
                    return gone();
                };
                match chat_is_there(&listed.await, &session_id) {
                    Some(true) => return moved(),
                    Some(false) => return DraftSendMove::NotMoved(error.message),
                    None => {}
                }
                if !std::mem::replace(&mut told, true) {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_create_toast(
                            "warning",
                            "Message is waiting",
                            Some("The connection was lost. Your message stays in the chat until the connection is back."),
                            cx,
                        );
                    });
                }
                cx.background_executor().timer(ASK_AGAIN_AFTER).await;
            }
        })
    }

    /// The move itself. A remote failure has no code: only its words tell a refusal.
    fn gx_store_ask_draft_move(
        &mut self,
        machine_id: &str,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<Value, GxRpcError>> {
        const PATH: &str = "/api/moveDraftSession";
        if machine_id == LOCAL_MACHINE_ID {
            return cx.spawn(async move |_, _| super::rpc::gx_rpc(None, PATH, params).await);
        }
        let task = self.start_gpui_remote_sidebar_rpc(
            machine_id,
            PATH,
            Some(params),
            REMOTE_TIMEOUT,
            GpuiRemoteSidebarRpcMode::Awaited,
            cx,
        );
        cx.spawn(async move |_, _| {
            task.await.map_err(|error| {
                let reason = gpui_remote_sidebar_rpc_failure_reason(
                    &error,
                    "Could not move the draft to that project.",
                );
                GxRpcError::transport(PATH, reason)
            })
        })
    }

    /// One call to the computer's gxserver, over the connection it has now.
    fn gx_store_ask_machine(
        &self,
        machine_id: &str,
        path: &'static str,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<Value, GxRpcError>> {
        let remote = if machine_id == LOCAL_MACHINE_ID {
            None
        } else {
            let Some(target) = self.gpui_remote_gxserver_request_target(machine_id) else {
                return gpui::Task::ready(Err(GxRpcError::unanswered(
                    path,
                    "That computer is not connected.",
                )));
            };
            Some(target)
        };
        cx.spawn(async move |_, _| {
            super::rpc::gx_rpc_with_timeout(remote, path, params, REMOTE_TIMEOUT).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Taking a lost answer for "not moved" is what lost the message.
    #[test]
    fn only_an_answer_says_where_the_chat_is() {
        let listed = |id: &str| Ok(json!({ "sessions": [{ "sessionId": id }] }));
        assert_eq!(chat_is_there(&listed("G1"), "G1"), Some(true));
        assert_eq!(chat_is_there(&listed("G2"), "G1"), Some(false));
        let path = "/api/listSessions";
        let lost = Err(GxRpcError::unanswered(path, "no reply"));
        assert_eq!(chat_is_there(&lost, "G1"), None);
        let cut_off = Err(GxRpcError::transport(path, "unreadable"));
        assert_eq!(chat_is_there(&cut_off, "G1"), None);
        assert_eq!(chat_is_there(&Ok(json!({})), "G1"), None);
        let mut refused = GxRpcError::transport(path, "no such project");
        refused.code = Some("notFound".to_string());
        assert_eq!(chat_is_there(&Err(refused), "G1"), Some(false));
    }
}
