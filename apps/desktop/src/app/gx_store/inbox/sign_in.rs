//! Sign in again in the full Inbox, on the item of a coordinator's thread whose saved account is
//! signed out: Settings > Accounts of the computer that keeps the account, unless that is this one.
//! The rows are made on the coordinator's computer, which can't know the device that shows them, so
//! the app takes the press itself (`sign_in_of` in gx-chat-core extras/relayed_approvals.rs).

use ghostex_gx_chat_core::extras::relayed_approvals::sign_in_there_line;
use serde_json::Value;

use super::{InboxHost, InboxItemRef};
use crate::GhostexGpuiApp;

impl InboxHost {
    /// The sign-in the answer `command` of `item` starts on another computer than this one.
    fn sign_in_elsewhere(&self, item: &InboxItemRef, command: &Value) -> Option<Value> {
        let list = self.lists.get(&item.session.machine)?;
        let sign_in = (list["projects"].as_array()?.iter())
            .filter(|project| project["projectId"] == item.session.project_id.as_str())
            .flat_map(|project| project["pings"].as_array().into_iter().flatten())
            .filter(|row| {
                row["id"] == item.item.as_str()
                    && row["sessionId"] == item.session.session_id.as_str()
            })
            .flat_map(|row| row["answers"].as_array().into_iter().flatten())
            .find(|answer| answer["command"] == *command)
            .map(|answer| &answer["signIn"])
            .filter(|sign_in| sign_in.is_object())?;
        let elsewhere = !item.session.machine.is_local() || sign_in["serverId"] != "";
        elsewhere.then(|| sign_in.clone())
    }
}

impl GhostexGpuiApp {
    /// Opens the accounts `command` asks for, when they are on another computer: the item stays in
    /// the Inbox until its thread goes on, and says where to sign in when this app can't open them.
    /// `false` for every other answer, which is sent as usual.
    pub(super) fn gx_store_inbox_signs_in(
        &mut self,
        item: &InboxItemRef,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(sign_in) = self.gx_store.inbox.sign_in_elsewhere(item, command) else {
            return false;
        };
        self.gx_store
            .inbox
            .sign_in_there
            .retain(|(on, _)| on != item);
        self.gx_store_join_inbox(cx);
        let item = item.clone();
        let failed = {
            let (item, sign_in) = (item.clone(), sign_in.clone());
            move |this: &mut Self, cx: &mut gpui::Context<Self>| {
                let own = (this.gx_store_inbox_machines().into_iter())
                    .find(|(machine, ..)| *machine == item.session.machine)
                    .map(|(_, name, _)| name)
                    .unwrap_or_default();
                let words = sign_in_there_line(match sign_in["serverId"].as_str() {
                    Some("") | None => &own,
                    Some(_) => sign_in["computer"].as_str().unwrap_or_default(),
                });
                let there = &mut this.gx_store.inbox.sign_in_there;
                there.retain(|(on, _)| *on != item);
                there.push((item, words));
                this.gx_store_join_inbox(cx);
            }
        };
        #[cfg(not(ghostex_web))]
        self.open_accounts_of_thread_computer(item.session.machine, &sign_in, failed, cx);
        // A page in a browser reaches no other computer's Settings.
        #[cfg(ghostex_web)]
        failed(self, cx);
        true
    }
}
