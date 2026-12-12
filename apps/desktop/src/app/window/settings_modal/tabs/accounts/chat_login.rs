//! The first agent choice. A chat-only login uses onboarding's agentSignIn service, never
//! the Swap registration path. The computer that owns the login must start it locally.
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::client::AccountsClient;
use super::data::{AccountsState, provider_label};
use super::overview::{AccountsView, destination, focused_stage};
use super::sign_in_code_box::{CodeBox, CodeBoxPhase, SendCode, code_box, forget_code_fields};
use super::widgets::account_logo;
use super::{AccountsTab, Pane};
use gpui::{AnyElement, Context, IntoElement, Window};
use serde_json::{Value, json};
use std::{rc::Rc, time::Duration};

#[derive(Default)]
pub(super) struct Login {
    status: Value,
    error: Option<String>,
    busy: bool,
    request: u64,
}

impl AccountsTab {
    pub(super) fn render_purpose(
        &mut self,
        p: &SettingsPalette,
        agent: &'static str,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = provider_label(agent);
        let data = data.clone();
        let save = destination(
            p,
            "accounts-save-login".into(),
            account_logo(p, agent, 22.0),
            format!("Save a {label} account"),
            Some(
                "See usage and switch accounts. Saved accounts for this agent share chat history."
                    .into(),
            ),
            cx.listener(move |page, _, _, cx| page.pick_provider(agent, &data, cx)),
        );
        let remote = self.shown_machine_name(cx);
        let own = destination(
            p,
            "accounts-chat-only".into(),
            settings_icon("modals/settings/message-circle.svg", 20.0, p.muted).into_any_element(),
            "Sign in to chat".into(),
            Some(match &remote {
                Some(name) => format!("Start this on {name}. No saved account needed."),
                None => "Use the agent’s own login without adding a saved account.".into(),
            }),
            cx.listener(move |page, _, _, cx| {
                page.select_pane(Pane::ChatLogin(agent), cx);
                if remote.is_none() {
                    page.login_request(agent, "check", None, cx);
                }
            }),
        );
        let privacy = settings_sized_button(
            p,
            "review-reads",
            "Review what Ghostex reads",
            None,
            None,
            SizedButtonVariant::Ghost,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _, cx| page.show_view(AccountsView::Privacy, cx),
            cx,
        );
        focused_stage(
            p,
            "accounts-purpose",
            account_logo(p, agent, 26.0),
            format!("Use {label} on {}", self.helper_place(cx)),
            Some("You can save another account later.".into()),
            vec![save, own],
            vec![privacy],
        )
    }

    fn login_request(
        &mut self,
        agent: &'static str,
        op: &'static str,
        code: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.pane != Some(Pane::ChatLogin(agent))
            || self.client.read(cx).machine().is_some()
            || self.sign_ins_denied(cx)
        {
            return;
        }
        let flow = self.chat_login.get_or_insert_with(Login::default);
        if flow.busy && op == "status" {
            return;
        }
        flow.request += 1;
        let request = flow.request;
        flow.busy = true;
        if op != "status" {
            flow.error = None;
        }
        let (path, params) = if let Some((id, code)) = code {
            (
                "/api/agentSignInCode",
                json!({"agentId":agent,"signInId":id,"code":code}),
            )
        } else {
            ("/api/agentSignIn", json!({"agentId":agent,"operation":op}))
        };
        let this = cx.weak_entity();
        AccountsClient::call_at(
            &self.client,
            path,
            params,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.pane != Some(Pane::ChatLogin(agent)) {
                        return;
                    }
                    let Some(flow) = page.chat_login.as_mut().filter(|l| l.request == request)
                    else {
                        return;
                    };
                    flow.busy = false;
                    match result {
                        Ok(status) => {
                            flow.status = status;
                            if op == "cancel" {
                                forget_code_fields(page, "accounts-chat-login");
                                page.leave_focused(cx);
                                return;
                            }
                            if op == "check"
                                && flow.status["signedIn"] != true
                                && flow.status["signingIn"] != true
                            {
                                page.login_request(agent, "start", None, cx);
                                return;
                            }
                        }
                        Err(reason) => flow.error = Some(reason),
                    }
                    if flow.status["signingIn"] == true && (op == "code" || flow.error.is_none()) {
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(1)).await;
                            let _ = this.update(cx, |page, cx| {
                                if page.was_active
                                    && page
                                        .chat_login
                                        .as_ref()
                                        .is_some_and(|l| l.request == request)
                                {
                                    page.login_request(agent, "status", None, cx);
                                }
                            });
                        })
                        .detach();
                    }
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn render_chat_login(
        &mut self,
        p: &SettingsPalette,
        agent: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = provider_label(agent);
        let mut body = Vec::new();
        let mut buttons = Vec::new();
        let (title, note) = if let Some(name) = self.shown_machine_name(cx) {
            (
                format!("Continue on {name}"),
                format!(
                    "On {name}, open Settings › Accounts, choose {label}, then Sign in to chat."
                ),
            )
        } else {
            let flow = self.chat_login.get_or_insert_with(Login::default);
            let status = flow.status.clone();
            let busy = flow.busy;
            let error = flow.error.clone();
            if status["signedIn"] == true && status["signingIn"] != true {
                buttons.push(settings_sized_button(
                    p,
                    "chat-login-start",
                    "Start chatting",
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Default,
                    self.chat_launch_block(cx).is_some(),
                    self.chat_launch_block(cx),
                    move |page: &mut Self, window, cx| page.start_chat_on(agent, "", window, cx),
                    cx,
                ));
                (
                    format!("Ready to chat with {label}"),
                    "You’re signed in on this computer. No saved account was added.".into(),
                )
            } else if status["signingIn"] == true
                && (error.is_none() || status["takesCode"] == true)
            {
                let url = status["signInUrl"]
                    .as_str()
                    .filter(|u| u.starts_with("https://"))
                    .map(str::to_string);
                let note = if let Some(code) = status["userCode"].as_str() {
                    format!("Enter {code} on the sign-in page.")
                } else {
                    "Finish in your browser, then return here.".to_string()
                };
                if status["takesCode"] == true {
                    let phase = if status["codeSent"] == true {
                        CodeBoxPhase::Checking {
                            title: None,
                            detail: "Checking the code…".into(),
                        }
                    } else {
                        CodeBoxPhase::Waiting {
                            title: None,
                            detail: "If your browser shows a code, paste it here.".into(),
                            url,
                            sign_in_id: status["signInId"].as_str().map(str::to_string),
                        }
                    };
                    let view = CodeBox {
                        id: "accounts-chat-login".into(),
                        phase,
                        sending: busy,
                        error,
                        copy_link: true,
                    };
                    let send: SendCode<Self> = Rc::new(move |page: &mut Self, id, code, cx| {
                        page.login_request(agent, "code", Some((id, code)), cx)
                    });
                    body.push(code_box(
                        self,
                        p,
                        view,
                        send,
                        move |page: &mut Self, _, cx| page.login_request(agent, "cancel", None, cx),
                        window,
                        cx,
                    ));
                } else {
                    if let Some(url) = url {
                        buttons.push(settings_sized_button(
                            p,
                            "chat-login-open",
                            "Open browser again",
                            None,
                            None,
                            SizedButtonVariant::Primary,
                            SizedButtonSize::Default,
                            false,
                            None,
                            move |page: &mut Self, _, cx| {
                                post_store_message(
                                    &page.store,
                                    json!({"type":"openExternalUrl","url":url}),
                                    cx,
                                )
                            },
                            cx,
                        ));
                    }
                    buttons.push(settings_sized_button(
                        p,
                        "chat-login-cancel",
                        "Cancel",
                        None,
                        None,
                        SizedButtonVariant::Outline,
                        SizedButtonSize::Default,
                        false,
                        None,
                        move |page: &mut Self, _, cx| page.login_request(agent, "cancel", None, cx),
                        cx,
                    ));
                }
                (format!("Sign in to {label}"), note)
            } else if busy {
                (
                    format!("Checking {label}…"),
                    "Your browser opens if you need to sign in.".to_string(),
                )
            } else {
                buttons.push(settings_sized_button(
                    p,
                    "chat-login-retry",
                    "Try again",
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Default,
                    false,
                    None,
                    move |page: &mut Self, _, cx| page.login_request(agent, "check", None, cx),
                    cx,
                ));
                (
                    format!("{label} sign-in stopped"),
                    error
                        .or_else(|| status["signInError"].as_str().map(str::to_string))
                        .unwrap_or_else(|| {
                            format!("Check that {label} is installed, then try again.")
                        }),
                )
            }
        };
        focused_stage(
            p,
            "accounts-chat-login",
            account_logo(p, agent, 26.0),
            title,
            Some(note),
            body,
            buttons,
        )
    }
}
