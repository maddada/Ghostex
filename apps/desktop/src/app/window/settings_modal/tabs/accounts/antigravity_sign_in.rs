//! Settings > Accounts' Antigravity entry: its Sign in and Switch Google account, with the code box
//! the chat card has. gxserver runs the one Antigravity sign-in of the computer and says where it
//! stands (`antigravitySignInStatus`, server/src/agent_sign_in.rs `antigravity_settings_state`);
//! this follows it and draws it. A sign-in a chat or setup already runs shows here too, and a code
//! pasted here or in the chat finishes it.
//!
//! CDXC:AgentProviders 2026-12-01 DECISION:
//! The user approved the mockups (Q228, "Build it as drawn", docs/2026-12-01/settings-accounts-code-box/mockups/ d1–d8) and picked the button words "Continue on the computer, Finish on the phone" (Q232). Switch Google account keeps the old account until the new code works (Q229): the pane says so and keeps the old account's usage until it lands.
//! SEE-ALSO: tabs/accounts/sign_in_code_box.rs (the box), server/src/accounts/usage_only/antigravity.rs (`switch_account`), apps/mobile/app/src/accounts/AntigravitySignInCard.tsx (the phone's).

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{SizedButtonSize, SizedButtonVariant, settings_sized_button};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::AccountsTab;
use super::client::AccountsClient;
use super::sign_in_code_box::{CodeBox, CodeBoxPhase, SendCode, code_box, forget_code_fields};
use super::widgets::account_text;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _};
use gpui::{Task, Window, div, px};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

/// How often the pane asks where the sign-in stands while it runs.
const POLL: Duration = Duration::from_secs(1);

/// Switch Google account's note while a sign-in is open (gxserver refuses it with the same words).
pub(super) const SIGN_IN_OPEN: &str = "A sign-in is open. Finish or cancel it first.";

/// The Antigravity sign-in the entry's pane shows.
pub(crate) struct AntigravityFlow {
    /// The Antigravity entry it is for.
    pub(crate) account_id: String,
    /// This pane's Sign in or Switch Google account started (or reused) it, so the page it prints
    /// opens in the browser once; one found running (a chat's) is only shown.
    pressed: bool,
    /// gxserver's last answer (`antigravitySignIn`).
    state: Value,
    /// The sign-in this pane follows (its `signInId`).
    sign_in_id: Option<String>,
    /// The page opened already.
    opened: Option<String>,
    /// A code is on its way.
    sending: bool,
    /// Why the start or the last code was refused (gxserver's sentence).
    error: Option<String>,
    /// The sign-in ended without signing in: its fixed sentence, with Try again.
    failed: Option<String>,
    /// The last press was Switch Google account (Try again switches again).
    switch: bool,
    poll: Option<Task<()>>,
}

impl AntigravityFlow {
    fn new(account_id: &str, pressed: bool, switch: bool) -> Self {
        Self {
            account_id: account_id.to_string(),
            pressed,
            state: Value::Null,
            sign_in_id: None,
            opened: None,
            sending: false,
            error: None,
            failed: None,
            switch,
            poll: None,
        }
    }

    /// A preview state's sign-in (bin/native_modal_demo): gxserver's answer as the pane last read
    /// it, or the sentence it ended with.
    pub(crate) fn preview(
        account_id: &str,
        switch: bool,
        state: Value,
        failed: Option<&str>,
    ) -> Self {
        let mut flow = Self::new(account_id, true, switch);
        flow.sign_in_id = state["signInId"].as_str().map(str::to_string);
        flow.opened = state["url"].as_str().map(str::to_string);
        flow.failed = failed.map(str::to_string);
        flow.state = state;
        flow
    }

    /// The sign-in runs (its page is out or coming, or its code is being checked).
    pub(crate) fn running(&self) -> bool {
        matches!(self.state["state"].as_str(), Some("waiting" | "checking"))
    }

    /// The running sign-in is Switch Google account.
    pub(crate) fn switching(&self) -> bool {
        self.running() && self.state["switching"] == true
    }
}

impl AccountsTab {
    /// The entry's Sign in (`switch` false) or Switch Google account: starts the sign-in, or shows
    /// the one that already runs.
    pub(crate) fn sign_in_antigravity(&mut self, id: &str, switch: bool, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.antigravity_sign_in = Some(AntigravityFlow::new(id, true, switch));
        let operation = if switch {
            "switchAntigravityAccount"
        } else {
            "signInAntigravity"
        };
        let this = cx.weak_entity();
        AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": operation, "id": id }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| page.apply_antigravity_answer(result, cx));
            },
            cx,
        );
        cx.notify();
    }

    /// Opening the entry's pane shows a sign-in a chat or setup already runs.
    pub(crate) fn look_for_antigravity_sign_in(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.antigravity_looked.as_deref() == Some(id) {
            return;
        }
        self.antigravity_looked = Some(id.to_string());
        let (this, id) = (cx.weak_entity(), id.to_string());
        AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "antigravitySignInStatus" }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let running = result.as_ref().is_ok_and(|answer| {
                        matches!(
                            answer["antigravitySignIn"]["state"].as_str(),
                            Some("waiting" | "checking")
                        )
                    });
                    if running && page.antigravity_sign_in.is_none() {
                        page.antigravity_sign_in = Some(AntigravityFlow::new(&id, false, false));
                        page.apply_antigravity_answer(result, cx);
                    }
                });
            },
            cx,
        );
    }

    fn apply_antigravity_answer(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(flow) = self.antigravity_sign_in.as_mut() else {
            return;
        };
        let state = match result {
            Ok(answer) => answer["antigravitySignIn"].clone(),
            Err(error) => {
                // Refused at the start (no agy, too old, another sign-in open): the sentence shows
                // where the box would, with Try again.
                if flow.sign_in_id.is_none() {
                    flow.failed = Some(if error.trim().is_empty() {
                        "The sign-in didn't start. Try again.".to_string()
                    } else {
                        error
                    });
                    flow.poll = None;
                }
                cx.notify();
                return;
            }
        };
        // Sign in found agy already signed in (some other way): the entry shows it signed in and
        // reads its usage again, instead of an error.
        if state["alreadySignedIn"] == true {
            let account_id = flow.account_id.clone();
            self.antigravity_sign_in = None;
            forget_code_fields(self, &format!("antigravity-{account_id}"));
            self.mark_connected(account_id, cx);
            cx.notify();
            return;
        }
        let id = state["signInId"].as_str().map(str::to_string);
        match state["state"].as_str() {
            Some("waiting" | "checking") => {
                // A newer sign-in (Try again in the chat) is the one to follow.
                let newer = flow.sign_in_id.is_some() && flow.sign_in_id != id;
                // Kept for when it fails: a failed one no longer says it was a switch, and one
                // started elsewhere wasn't pressed here.
                flow.switch = state["switching"] == true || (flow.switch && !newer);
                flow.sign_in_id = id;
                flow.failed = None;
                let url = state["url"]
                    .as_str()
                    .filter(|url| url.starts_with("https://"))
                    .map(str::to_string);
                // agy opens no browser itself: this pane opens the page once when its own press
                // started the sign-in; a chat's opened it already.
                let own = flow.pressed && state["startedFrom"] == "settings";
                let open = url
                    .filter(|url| own && flow.opened.as_deref() != Some(url.as_str()))
                    .inspect(|url| flow.opened = Some(url.clone()));
                flow.state = state;
                if let Some(url) = open {
                    post_store_message(
                        &self.store,
                        json!({ "type": "openExternalUrl", "url": url }),
                        cx,
                    );
                }
                self.ensure_antigravity_poll(cx);
            }
            // Its own press's first answer may already be the end (a Switch agy ends at once):
            // that failure is this pane's too.
            Some("failed")
                if id.is_some()
                    && (id == flow.sign_in_id
                        || (flow.pressed && flow.sign_in_id.is_none() && flow.state.is_null())) =>
            {
                flow.failed = state["error"].as_str().map(str::to_string);
                flow.state = state;
                flow.poll = None;
                let prefix = format!("antigravity-{}", flow.account_id);
                forget_code_fields(self, &prefix);
            }
            _ => {
                // Ended: signed in (the sign-in this pane followed), or cancelled elsewhere.
                let signed_in = flow.sign_in_id.is_some()
                    && state["signedInId"].as_str() == flow.sign_in_id.as_deref();
                let account_id = flow.account_id.clone();
                self.antigravity_sign_in = None;
                forget_code_fields(self, &format!("antigravity-{account_id}"));
                if signed_in {
                    self.mark_connected(account_id, cx);
                } else {
                    self.account_request(json!({ "operation": "list" }), None, cx);
                }
            }
        }
        cx.notify();
    }

    fn ensure_antigravity_poll(&mut self, cx: &mut Context<Self>) {
        let Some(flow) = self.antigravity_sign_in.as_mut() else {
            return;
        };
        if flow.poll.is_some() {
            return;
        }
        flow.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let keep = this
                    .update(cx, |page, cx| {
                        let Some(flow) = page.antigravity_sign_in.as_ref() else {
                            return false;
                        };
                        if !flow.running() {
                            return false;
                        }
                        let this = cx.weak_entity();
                        AccountsClient::call(
                            &page.client.clone(),
                            json!({ "operation": "antigravitySignInStatus" }),
                            move |result, cx| {
                                let _ = this.update(cx, |page, cx| {
                                    page.apply_antigravity_answer(result, cx)
                                });
                            },
                            cx,
                        );
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
            let _ = this.update(cx, |page, _| {
                if let Some(flow) = page.antigravity_sign_in.as_mut() {
                    flow.poll = None;
                }
            });
        }));
    }

    /// Continue: the code goes to the sign-in it was shown for, once.
    fn send_antigravity_code(&mut self, sign_in_id: String, code: String, cx: &mut Context<Self>) {
        let Some(flow) = self.antigravity_sign_in.as_mut() else {
            return;
        };
        flow.sending = true;
        flow.error = None;
        let this = cx.weak_entity();
        AccountsClient::call_at(
            &self.client.clone(),
            "/api/agentSignInCode",
            json!({ "agentId": "antigravity", "signInId": sign_in_id, "code": code }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Some(flow) = page.antigravity_sign_in.as_mut() {
                        flow.sending = false;
                        if let Err(error) = result {
                            flow.error = Some(error);
                        }
                    }
                    cx.notify();
                    // The next status says Checking the code… (or how it ended).
                    let this = cx.weak_entity();
                    AccountsClient::call(
                        &page.client.clone(),
                        json!({ "operation": "antigravitySignInStatus" }),
                        move |result, cx| {
                            let _ = this
                                .update(cx, |page, cx| page.apply_antigravity_answer(result, cx));
                        },
                        cx,
                    );
                });
            },
            cx,
        );
        cx.notify();
    }

    /// Cancel stops the sign-in for every place showing it (a chat's card too).
    fn cancel_antigravity_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(flow) = self.antigravity_sign_in.take() {
            forget_code_fields(self, &format!("antigravity-{}", flow.account_id));
        }
        AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "cancelAntigravitySignIn" }),
            |_, _| {},
            cx,
        );
        self.account_request(json!({ "operation": "list" }), None, cx);
        cx.notify();
    }

    /// The status tag while the entry's sign-in runs: Signing in, or Switching.
    pub(crate) fn antigravity_sign_in_tag(&self, id: &str) -> Option<&'static str> {
        self.antigravity_sign_in
            .as_ref()
            .filter(|flow| flow.account_id == id && flow.running())
            .map(|flow| {
                if flow.switching() {
                    "Switching"
                } else {
                    "Signing in"
                }
            })
    }

    /// Whether the entry's sign-in, running or just failed, is Switch Google account.
    pub(crate) fn antigravity_switch(&self, id: &str) -> bool {
        self.antigravity_sign_in
            .as_ref()
            .is_some_and(|flow| flow.account_id == id && (flow.switch || flow.switching()))
    }

    /// Whether the entry's pane shows a sign-in (running, starting or just failed) instead of
    /// its signed-out card.
    pub(crate) fn antigravity_sign_in_shown(&self, id: &str) -> bool {
        self.antigravity_sign_in
            .as_ref()
            .is_some_and(|flow| flow.account_id == id)
    }

    /// The sign-in as the entry's pane draws it: the box while it runs, the checking line, or why
    /// it ended with Try again.
    pub(crate) fn render_antigravity_sign_in(
        &mut self,
        p: &SettingsPalette,
        id: &str,
        email: &str,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let flow = self
            .antigravity_sign_in
            .as_ref()
            .filter(|flow| flow.account_id == id)?;
        if let Some(failed) = flow.failed.clone() {
            let (retry_id, switch) = (id.to_string(), flow.switch);
            // A Switch that agy ended at once, still signed in, ends the same way again: Close
            // instead of Try again.
            let kept_account = flow.state["keptAccount"] == true;
            let button = if kept_account {
                settings_sized_button(
                    p,
                    SharedString::from(format!("antigravity-{id}-close")),
                    "Close",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.antigravity_sign_in = None;
                        cx.notify();
                    },
                    cx,
                )
            } else {
                settings_sized_button(
                    p,
                    SharedString::from(format!("antigravity-{id}-try-again")),
                    "Try again",
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.sign_in_antigravity(&retry_id, switch, cx)
                    },
                    cx,
                )
            };
            return Some(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.destructive))
                            .child(failed),
                    )
                    .child(h_flex().child(button))
                    .into_any_element(),
            );
        }
        let state = flow.state.clone();
        let url = state["url"]
            .as_str()
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string);
        let phase = if state["state"] == "checking" {
            CodeBoxPhase::Checking {
                title: Some("Checking the code\u{2026}".into()),
                detail: "Antigravity is checking it. This closes when you're signed in.".into(),
            }
        } else {
            let (title, detail) = if url.is_none() {
                (
                    "Opening the sign-in page\u{2026}".to_string(),
                    "Ghostex is starting the Antigravity sign-in.".to_string(),
                )
            } else if flow.switching() {
                let stay = if email.is_empty() {
                    ghostex_i18n::tr("You stay signed in until it's accepted.").to_string()
                } else {
                    ghostex_i18n::tr_args(
                        "You stay signed in as {account} until it's accepted.",
                        &[("account", &account_text(email, hide))],
                    )
                };
                (
                    "Switching Google account".to_string(),
                    format!(
                        "{} {}",
                        ghostex_i18n::tr(
                            "Sign in with the account you want, then paste the code its last page shows."
                        ),
                        stay
                    ),
                )
            } else {
                let detail = match state["startedFrom"].as_str() {
                    Some("chat") => {
                        "A chat started this sign-in. Paste the code from its last page here or in the chat."
                    }
                    Some("setup") => {
                        "Setup started this sign-in. Paste the code from its last page here or in setup."
                    }
                    _ if flow.pressed => {
                        "Sign in with Google in the browser that opened, then paste the code its last page shows."
                    }
                    _ => {
                        "Open the sign-in page, sign in with Google, then paste the code its last page shows."
                    }
                };
                // Antigravity keeps whichever Google account is picked, so the one it had is named.
                let detail = if email.is_empty() {
                    detail.to_string()
                } else {
                    format!(
                        "{detail} {}",
                        ghostex_i18n::tr_args(
                            "Pick {account} there: another Google account would replace it.",
                            &[("account", &account_text(email, hide))],
                        )
                    )
                };
                ("Waiting for the code\u{2026}".to_string(), detail)
            };
            CodeBoxPhase::Waiting {
                title: Some(title),
                detail,
                url,
                sign_in_id: state["signInId"].as_str().map(str::to_string),
            }
        };
        let view = CodeBox {
            id: format!("antigravity-{id}"),
            phase,
            sending: flow.sending,
            error: flow.error.clone(),
            copy_link: true,
        };
        let on_send: SendCode<Self> = Rc::new(|page: &mut Self, sign_in_id, code, cx| {
            page.send_antigravity_code(sign_in_id, code, cx)
        });
        Some(code_box(
            self,
            p,
            view,
            on_send,
            |page: &mut Self, _window, cx| page.cancel_antigravity_sign_in(cx),
            window,
            cx,
        ))
    }
}
