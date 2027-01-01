//! A secret request answered on the Inbox page.
//!
//! CDXC:Secrets 2026-12-25 WHY:
//! The value goes once, straight to the gxserver of the chat that asked (`/api/answerSecretRequest`,
//! as its card in the chat sends it), and never through `/api/updateInbox`: that holds an answer for
//! its Undo and reads chats around it, and a value has no business in either. So a saved or declined
//! request has no Undo here, as it has none in the chat.
//! SEE-ALSO: app/native_inbox/run/secret.rs (the form), native_chat/secret_request.rs (the card).

use serde_json::{Value, json};

use super::{InboxItemRef, RETRY_FIRST, gx_rpc};
use crate::GhostexGpuiApp;

const ANSWER_ENDPOINT: &str = "/api/answerSecretRequest";

impl GhostexGpuiApp {
    /// `answer` is what the card's own call carries (`save`, `decline` or `reply`). A reply leaves
    /// the request open; anything else takes its row out of the list.
    pub(crate) fn gx_store_answer_inbox_secret(
        &mut self,
        item: InboxItemRef,
        request_id: String,
        answer: Value,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        let Some(route) = self.gx_store_inbox_route(&item.session.machine) else {
            return gpui::Task::ready(Err("This computer can't be reached now.".to_string()));
        };
        let settles = answer["type"] != "reply";
        let params = json!({
            "projectId": item.session.project_id,
            "sessionId": item.session.session_id,
            "requestId": request_id,
            "answer": answer,
        });
        cx.spawn(async move |this, cx| {
            let sent = gx_rpc(route, ANSWER_ENDPOINT, params).await;
            let machine = item.session.machine.clone();
            let _ = this.update(cx, |this, cx| {
                if sent.is_ok() && settles {
                    this.gx_store.inbox.leaving.push(item.clone());
                    this.gx_store_join_inbox(cx);
                }
                this.gx_store_read_inbox(machine, RETRY_FIRST, true, cx);
            });
            sent.map(|_| ()).map_err(|error| error.message)
        })
    }
}
