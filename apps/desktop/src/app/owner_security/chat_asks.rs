//! An answer pressed in a chat's Inbox to what only the user may allow (gx-chat-core
//! `extras/owner_asks.rs`): it goes the way of the approval card's buttons, as this computer's owner.

use ghostex_gx_protocol::approval::ApprovalRequest;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::model::TerminalSessionId;

impl GhostexGpuiApp {
    pub(crate) fn answer_owner_ask_of_chat(
        &mut self,
        session_id: TerminalSessionId,
        answer: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Ok(mut request) = serde_json::from_value::<ApprovalRequest>(answer["request"].clone())
        else {
            return;
        };
        request.decided_choice = answer["choice"].as_str().map(str::to_string);
        let machine = answer["machineId"]
            .as_str()
            .filter(|id| !matches!(*id, "" | crate::app::gx_chat::LOCAL_MACHINE_ID));
        let decided =
            self.owner_security_decision(&request, answer["approve"] != true, machine, cx);
        cx.spawn(async move |this, cx| {
            let taken = decided.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(chat) = this.native_chat_view_for_shell_session(session_id) {
                    chat.update(cx, |chat, cx| {
                        chat.invoke(
                            json!({ "type": "ownerAskSettled", "id": request.id, "taken": taken }),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
    }
}
