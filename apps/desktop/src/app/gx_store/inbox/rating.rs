//! The user's own rating of a suggestion in the Inbox of every project. The row says it and moves at
//! the click, before its computer has answered; when that fails, it goes back.
//! SEE-ALSO: a chat's own Inbox does the same in gx-chat-core extras/suggestion_rating.rs.

use ghostex_gx_core::MachineId;
use serde_json::{Value, json};

use super::{InboxHost, InboxItemRef, change_inbox};
use crate::GhostexGpuiApp;

/// A rating on its way to its computer.
pub(super) struct Rated {
    item: InboxItemRef,
    rating: String,
    call: u64,
}

impl InboxHost {
    /// Puts the ratings on their way on `rows`, one project's suggestions.
    pub(super) fn show_rated(&self, machine: &MachineId, project_id: &Value, rows: &mut [Value]) {
        for rated in &self.rated {
            let session = &rated.item.session;
            if session.machine != *machine || *project_id != session.project_id.as_str() {
                continue;
            }
            let own = rows.iter_mut().find(|row| {
                row["sessionId"] == session.session_id.as_str()
                    && row["id"] == rated.item.item.as_str()
            });
            let Some(row) = own else { continue };
            row["priority"] = json!(rated.rating);
            for choice in row["rate"].as_array_mut().into_iter().flatten() {
                choice["checked"] = json!(choice["id"] == rated.rating.as_str());
            }
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn gx_store_rate_suggestion(
        &mut self,
        item: InboxItemRef,
        rating: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let inbox = &mut self.gx_store.inbox;
        inbox.rating_calls += 1;
        let own = inbox.rating_calls;
        inbox.rated.retain(|rated| rated.item != item);
        inbox.rated.push(Rated {
            item: item.clone(),
            rating: rating.to_string(),
            call: own,
        });
        self.gx_store_join_inbox(cx);
        let machine = item.session.machine;
        let params = json!({
            "op": "rate",
            "projectId": item.session.project_id,
            "sessionId": item.session.session_id,
            "item": item.item,
            "priority": rating,
        });
        cx.spawn(async move |this, cx| {
            let done = change_inbox(&this, &machine, params, cx).await;
            let _ = this.update(cx, |this, cx| {
                // A later choice for the same row has a call of its own.
                (this.gx_store.inbox.rated).retain(|rated| rated.call != own);
                if let Some((call, answer)) = done {
                    this.gx_store_take_inbox_update(machine, call, answer, "Rating not saved", cx);
                }
            });
        })
        .detach();
    }
}
