//! GitHub in the Share window: the account a page would go to, and how the copy of a link that is
//! there is doing (server/src/sharing/online/mod.rs, with the user's decision).

use std::time::Duration;

use gpui::Context;
use serde_json::{Value, json};

use super::{ShareLinkPopoverWindow, ShareLinkTarget, update_active_shares_from_state};
use crate::app::gx_store::gx_rpc;

/// How often an open popover looks whether the copy is online yet.
const LOOK_AGAIN: Duration = Duration::from_secs(4);

/// Under the link of a page on GitHub.
pub(super) const STOPPING: &str =
    "Stopping takes up to ten minutes, and people who had the link may still open the old copy.";

/// CDXC:Sharing 2026-12-29 DECISION:
/// User, of what the window says about GitHub: "bad example please improve the explanation say we'll create a public repo for you for these live pages and they'll be server from there (so this isn't intended for private content basically)". Said with the first link there; the place's own line names the repository from then on (view.rs `Place::fact`).
const FIRST: &str = "Ghostex makes that repository with this first link. The address is public, so don't use this for private content.";

/// What the popover knows of the GitHub account a copy would go to.
#[derive(Clone, Default)]
pub(super) enum OnlineAccount {
    #[default]
    Asking,
    /// `onlineAccount`'s answer.
    Known(Value),
    /// A gxserver from before copies online.
    Unsupported,
}

impl OnlineAccount {
    /// Why no page can go there, once that is known.
    pub(super) fn missing(&self) -> Option<String> {
        match self {
            Self::Known(account) if account["available"] != true => Some(
                account["reason"]
                    .as_str()
                    .unwrap_or("Needs GitHub.")
                    .to_string(),
            ),
            _ => None,
        }
    }

    pub(super) fn first_link(&self) -> Option<&'static str> {
        matches!(self, Self::Known(account) if account["first"] == true).then_some(FIRST)
    }
}

impl ShareLinkPopoverWindow {
    pub(super) fn ask_online_account(&self, cx: &mut Context<Self>) {
        if !matches!(self.target, ShareLinkTarget::Page { .. }) {
            return;
        }
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(remote, "/api/sharing", json!({ "op": "onlineAccount" })).await;
            let _ = this.update(cx, |this, cx| {
                this.online_account = match answer {
                    Ok(account) => OnlineAccount::Known(account),
                    Err(_) => OnlineAccount::Unsupported,
                };
                this.fit.refit();
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks again while the copy of the link on screen is still going online.
    pub(super) fn watch_copy(&mut self, cx: &mut Context<Self>) {
        let going = self
            .active_share()
            .is_some_and(|share| share["online"]["state"] == "goingOnline");
        if !going || std::mem::replace(&mut self.watching_copy, true) {
            return;
        }
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOOK_AGAIN).await;
            let state = gx_rpc(remote, "/api/sharing", json!({ "op": "read" })).await;
            let _ = this.update(cx, |this, cx| {
                this.watching_copy = false;
                if let Ok(state) = state
                    && !this.busy
                {
                    if this.remote.is_none() {
                        update_active_shares_from_state(&state);
                    }
                    this.state = Some(state);
                    this.fit.refit();
                    cx.notify();
                }
                this.watch_copy(cx);
            });
        })
        .detach();
    }
}

/// What there is to say about the copy `online` of a link: how it is doing (amber when something
/// is wrong), `None` while all is well.
pub(super) fn copy_note(online: &Value) -> Option<(String, bool)> {
    if let Some(problem) = online["problem"].as_str() {
        return Some((problem.to_string(), true));
    }
    if online["state"] == "goingOnline" {
        return Some((
            "GitHub is putting the page online. That usually takes a minute, at most ten."
                .to_string(),
            false,
        ));
    }
    (online["answersWait"] == true).then(|| {
        (
            "The page opens, but answers can't reach this computer right now. They wait in the visitor's browser.".to_string(),
            true,
        )
    })
}

/// Said over a new link while the copy of an ended one is still being taken off GitHub.
pub(super) fn leaving_note(leaving: &Value) -> Option<(String, bool)> {
    if leaving["count"].as_u64().unwrap_or_default() == 0 {
        return None;
    }
    Some(match leaving["problem"].as_str() {
        Some(problem) => (
            format!(
                "The copy you stopped is still online. Ghostex keeps trying to take it off. {problem}"
            ),
            true,
        ),
        None => (
            "The copy you stopped is going offline. That can take ten minutes.".to_string(),
            false,
        ),
    })
}
