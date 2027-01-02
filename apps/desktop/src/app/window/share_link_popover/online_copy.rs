//! "Keep a copy online" in the Share link popover: the switch for a new link, and how the copy of a
//! link that is there is doing (server/src/sharing/online/mod.rs, with the user's decision).

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use serde_json::{Value, json};

use super::super::native_modal_kit::*;
use super::{ShareLinkPopoverWindow, ShareLinkTarget, update_active_shares_from_state};
use crate::app::gx_store::gx_rpc;

/// How often an open popover looks whether the copy is online yet.
const LOOK_AGAIN: Duration = Duration::from_secs(4);

/// CDXC:Sharing 2026-12-29 DECISION:
/// User, on the switch's seven lines: "bit too long text here please shorten it and split to 2 paragraphs if still long", then on naming the repository there: "bad example please improve the explanation say we'll create a public repo for you for these live pages and they'll be server from there (so this isn't intended for private content basically)".
const STOPPING: &str =
    "Stopping takes up to ten minutes, and people who had the link may still open the old copy.";

/// Over the link of a page that has a copy online.
pub(super) fn note(online: &Value) -> SharedString {
    let answers = if online["answersViaRelay"] == true {
        "Answers arrive in this chat, through our relay in case it is offline."
    } else {
        "Answers arrive in this chat when this computer is on and their page is open."
    };
    format!("Anyone with the link can view this Live page, also while this computer is off. {answers}\n\n{STOPPING}").into()
}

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
    fn available(&self) -> bool {
        matches!(self, Self::Known(account) if account["available"] == true)
    }

    fn text(&self) -> String {
        match self {
            Self::Asking => "Checking your GitHub sign-in…".to_string(),
            Self::Unsupported => String::new(),
            Self::Known(account) if account["available"] != true => account["reason"]
                .as_str()
                .unwrap_or("Needs GitHub.")
                .to_string(),
            Self::Known(account) => {
                let page = if account["first"] == true {
                    "Opens while this computer is off. We'll create a public GitHub repository for your Live pages and serve them from there, so don't use this for private content."
                } else {
                    "Opens while this computer is off. It is served from the public GitHub repository for your Live pages, so don't use this for private content."
                };
                if account["answersViaRelay"] == true {
                    format!(
                        "{page}\n\nAnswers come back through our relay in case this computer is offline."
                    )
                } else {
                    page.to_string()
                }
            }
        }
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

    /// Whether the new link is to have a copy online.
    pub(super) fn keeps_online(&self) -> bool {
        self.online_on && self.online_account.available()
    }

    /// The switch, over Require passcode; none for a port or an older gxserver.
    pub(super) fn online_row(
        &self,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !matches!(self.target, ShareLinkTarget::Page { .. })
            || matches!(self.online_account, OnlineAccount::Unsupported)
        {
            return None;
        }
        let (on, off) = (
            self.keeps_online(),
            self.busy || !self.online_account.available(),
        );
        Some(
            modal_panel_row(
                p,
                "Keep a copy online",
                Some(self.online_account.text()),
                modal_switch(p, on, off),
                false,
            )
            .id("share-popover-online-row")
            .switch_row_press(
                p.raised_hover,
                off,
                RowToggle {
                    press: bind_press(cx, |this: &mut Self, _window, cx| {
                        this.online_on = !this.online_on;
                        this.fit.refit();
                        cx.notify();
                    }),
                    switch: Some(RowSwitchA11y {
                        label: SharedString::from("Keep a copy online"),
                        checked: on,
                        accessibility_id: Some(SharedString::from("share-popover-online")),
                    }),
                },
            )
            .into_any_element(),
        )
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
pub(super) fn leaving_note(p: &ModalPalette, leaving: &Value) -> Option<AnyElement> {
    if leaving["count"].as_u64().unwrap_or_default() == 0 {
        return None;
    }
    let problem = leaving["problem"].as_str();
    let text = match problem {
        Some(problem) => format!(
            "The copy you stopped is still online. Ghostex keeps trying to take it off. {problem}"
        ),
        None => "The copy you stopped is going offline. That can take ten minutes.".to_string(),
    };
    let amber = if p.light {
        gpui::rgb(0xb45309)
    } else {
        gpui::rgb(0xfbbf24)
    };
    Some(
        div()
            .w_full()
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(hsla(p.muted))
            .when(problem.is_some(), |this| this.text_color(amber))
            .child(crate::app::screenshot_mode::masked_string(text))
            .into_any_element(),
    )
}
