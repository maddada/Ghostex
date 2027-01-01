//! The rows gxserver takes an answer for only from this app's owner session
//! (server/src/inbox_list/approvals.rs): their answers go the way of the approval card's buttons.

use serde_json::{Value, json};

use super::InboxAnswer;
use crate::GhostexGpuiApp;

pub(super) fn is_approval(command: &Value) -> bool {
    command["type"] == "approvalRequest"
}

/// Whether a row's id is one of these (`approval_row_id` in gxserver).
pub(super) fn is_item(id: &str) -> bool {
    id.starts_with("approval-request:")
}

/// Puts those answers where every view of the list looks for a row's answers. A page in a browser
/// can't give them, so its row says where to.
pub(super) fn offer(list: &mut Value) {
    let rows = list["projects"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter_map(|project| project["pings"].as_array_mut())
        .flatten();
    for row in rows.filter(|row| row["ownerAnswers"].is_array()) {
        if cfg!(ghostex_web) {
            let detail = row["detail"].as_str().unwrap_or_default();
            row["detail"] = json!(format!(
                "{detail} Answer it in the Ghostex app or on your phone."
            ));
        } else {
            row["answers"] = row["ownerAnswers"].take();
        }
    }
}

impl GhostexGpuiApp {
    /// Gives such an answer. The row is back in the list if it did not go through; one that did
    /// stays away until its computer lists it no more ([`super::InboxHost::hold`]).
    #[cfg(not(ghostex_web))]
    pub(super) fn gx_store_answer_approval(
        &mut self,
        answer: InboxAnswer,
        cx: &mut gpui::Context<Self>,
    ) {
        let InboxAnswer { item, command, .. } = answer;
        let host = &mut self.gx_store.inbox;
        let machine = item.session.machine.clone();
        let request = host.lists.get(&machine).and_then(|list| {
            let row = list["projects"]
                .as_array()?
                .iter()
                .filter_map(|project| project["pings"].as_array())
                .flatten()
                .find(|row| row["id"] == item.item.as_str())?;
            serde_json::from_value::<ghostex_gx_protocol::approval::ApprovalRequest>(
                row["approvalRequest"].clone(),
            )
            .ok()
        });
        let Some(mut request) = request.filter(|request| command["id"] == request.id.as_str())
        else {
            return;
        };
        if host.leaving.contains(&item) {
            return;
        }
        request.decided_choice = command["choice"].as_str().map(str::to_string);
        host.leaving.push(item.clone());
        self.gx_store_join_inbox(cx);
        let deny = command["approve"] != true;
        let decided = self.owner_security_decision(&request, deny, machine.remote_id(), cx);
        cx.spawn(async move |this, cx| {
            let taken = decided.await;
            let _ = this.update(cx, |this, cx| {
                if !taken {
                    this.gx_store
                        .inbox
                        .leaving
                        .retain(|leaving| *leaving != item);
                }
                this.gx_store_read_inbox(machine, super::RETRY_FIRST, true, cx);
            });
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    pub(super) fn gx_store_answer_approval(
        &mut self,
        _answer: InboxAnswer,
        _cx: &mut gpui::Context<Self>,
    ) {
    }
}
