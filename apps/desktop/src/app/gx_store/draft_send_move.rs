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

/// Whether a project's session list has the chat, or `None` while nobody has said.
fn lists_chat(answer: &Result<Value, GxRpcError>, session_id: &str) -> Option<bool> {
    match answer {
        Ok(listed) => listed["sessions"]
            .as_array()
            .map(|sessions| sessions.iter().any(|row| row["sessionId"] == session_id)),
        // The project is gone there. Any other failure says nothing about the chat.
        Err(error) => (error.code.as_deref() == Some("notFound")).then_some(false),
    }
}

/// Whether gxserver refused a call for good, rather than being away, starting or in trouble.
fn refused(error: &GxRpcError) -> bool {
    !matches!(
        error.code.as_deref(),
        None | Some("requestTimeout" | "internalError" | "serverStarting" | "unauthorized")
    )
}

impl GhostexGpuiApp {
    /// Whether a chat of the workspace is on its way to another project with its first message.
    pub(crate) fn draft_send_is_moving(&self, cx: &gpui::App) -> bool {
        #[cfg(ghostex_web)]
        let mut views = self.native_chats.values().map(|(_, view)| view);
        #[cfg(not(ghostex_web))]
        let mut views = self
            .native_chat_views
            .iter()
            .filter(|(id, _)| self.agents_workspace.session(**id).is_some())
            .map(|(_, view)| view);
        views.any(|view| view.read(cx).pending_target_move_in_flight)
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
                    && !refused(&error)
                {
                    return DraftSendMove::NotMoved(error.message);
                }
            }

            let key = |project_id: &str| {
                if machine_id == LOCAL_MACHINE_ID {
                    SessionKey::local(project_id, session_id.as_str())
                } else {
                    SessionKey::remote(machine_id.as_str(), project_id, session_id.as_str())
                }
            };
            let (source, target) = (key(&send.from_project_id), key(&target_project_id));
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
                    // Ids are unique in a project only: another chat there can have this one's, so
                    // the chat has moved once its old project no longer has it.
                    store.loaded_live(&target.machine).is_some()
                        && store.session(&target).is_some()
                        && store.session(&source).is_none()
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

            let list = |project_id: &str| {
                json!({ "projectId": project_id, "includeStopped": false, "slim": true })
            };
            let (mut told, mut not_there) = (false, false);
            loop {
                let mut there = None;
                for (project_id, is_target) in
                    [(&send.from_project_id, false), (&target_project_id, true)]
                {
                    let Ok(listed) = this.update(cx, |this, cx| {
                        let params = list(project_id);
                        this.gx_store_ask_machine(&machine_id, "/api/listSessions", params, cx)
                    }) else {
                        return gone();
                    };
                    there = lists_chat(&listed.await, &session_id).map(|has| has == is_target);
                    // Still in its old project, or nobody said.
                    if there != Some(true) {
                        break;
                    }
                }
                match there {
                    Some(true) => return moved(),
                    // Twice, 2 seconds apart: a slow move runs on after its line was cut.
                    Some(false) if not_there => return DraftSendMove::NotMoved(error.message),
                    Some(false) => not_there = true,
                    None => {
                        not_there = false;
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
                    }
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
        assert_eq!(lists_chat(&listed("G1"), "G1"), Some(true));
        assert_eq!(lists_chat(&listed("G2"), "G1"), Some(false));
        assert_eq!(lists_chat(&Ok(json!({})), "G1"), None);
        let failed = |code: Option<&str>| {
            let mut error = GxRpcError::transport("/api/listSessions", "failed");
            error.code = code.map(str::to_string);
            error
        };
        for code in [
            None,
            Some("requestTimeout"),
            Some("internalError"),
            Some("serverStarting"),
            Some("unauthorized"),
        ] {
            assert_eq!(lists_chat(&Err(failed(code)), "G1"), None, "{code:?}");
            assert!(!refused(&failed(code)), "{code:?}");
        }
        assert_eq!(
            lists_chat(&Err(failed(Some("notFound"))), "G1"),
            Some(false)
        );
        assert!(refused(&failed(Some("notFound"))));
    }
}
