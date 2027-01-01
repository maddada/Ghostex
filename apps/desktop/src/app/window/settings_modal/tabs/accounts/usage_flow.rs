//! Cursor, Antigravity and Copilot in Settings > Accounts: their sign-in (gxserver's `usageSignIn*`
//! job: the page it opens, a code to type for Copilot; Antigravity opens nothing and only asks the
//! Antigravity CLI on this computer for its usage) and the
//! pane of a saved one (its usage, plan, name, sidebar switch and ⋯ menu).
//!
//! CDXC:Settings 2026-11-05 DECISION:
//! The Add account picker signs in the way the reference flow the user chose does: picking a provider opens the browser at once, the pane says it is waiting with Copy link and Open browser, shows a code to type when the provider has one, and closes on the new account when the sign-in is saved; the sidebar's usage strip then pins with it (CDXC:Sidebar 2026-11-05 on `update_titlebar_account_from_ui`).
//! Since 2026-12-14 (CDXC:Settings in add_wizard.rs, Q1508) this sign-in runs on Add account's second step once the agent's own CLI is signed in, and a new account ends on the "Account added" receipt instead of its pane.
//! SEE-ALSO: server/src/accounts/usage_only/signin.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    CONTROL_LANE_WIDTH, FieldStates, ROW_PADDING_X, RowSpec, SizedButtonSize, SizedButtonVariant,
    setting_row, settings_note_row, settings_section, settings_sized_button, settings_text_input,
    switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_copy_to_clipboard};
use super::client::ACCOUNT_SETUP_OWNER;
use super::connect::SignInFor;
use super::connect::spinner;
use super::data::{Account, provider_label};
use super::details_usage::usage_rows;
use super::menus::MenuRow;
use super::widgets::{TagTone, account_logo, account_text, status_tag};
use super::{AccountsTab, Pane};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(1);

/// The usage sign-in in progress (one at a time).
pub(crate) struct UsageSignIn {
    pub(crate) provider: String,
    /// The saved account being signed in again.
    pub(crate) account_id: Option<String>,
    job: Option<Value>,
    starting: bool,
    error: String,
    /// The page the job named was opened already.
    opened: Option<String>,
    code: String,
    poll: Option<Task<()>>,
}

impl UsageSignIn {
    /// A preview state's sign-in (bin/native_modal_demo): the job as gxserver last reported it.
    pub(crate) fn preview(provider: &str, job: Value) -> Self {
        Self {
            provider: provider.to_string(),
            account_id: None,
            job: Some(job),
            starting: false,
            error: String::new(),
            opened: None,
            code: String::new(),
            poll: None,
        }
    }

    /// It is starting, or its job still runs.
    pub(crate) fn active(&self) -> bool {
        self.starting || self.job.as_ref().is_some_and(job_active)
    }
}

fn job_active(job: &Value) -> bool {
    matches!(
        job["status"].as_str(),
        Some("starting" | "waiting" | "saving")
    )
}

impl AccountsTab {
    /// Reconnect of an account Ghostex shows the usage of. Antigravity on a connected computer
    /// signs in through its CLI there, in the second step of Add account.
    pub(crate) fn reconnect_usage_account(&mut self, account: &Account, cx: &mut Context<Self>) {
        if account.provider() == "antigravity" && self.shown_machine_name(cx).is_some() {
            self.open_cli_login_step("antigravity", cx);
        } else {
            self.start_usage_sign_in(&account.provider(), Some(account.id()), cx);
        }
    }

    /// Starts signing in to `provider`, or signing `account_id` in again.
    pub(crate) fn start_usage_sign_in(
        &mut self,
        provider: &str,
        account_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.usage_sign_in = Some(UsageSignIn {
            provider: provider.to_string(),
            account_id: account_id.clone(),
            job: None,
            starting: true,
            error: String::new(),
            opened: None,
            code: String::new(),
            poll: None,
        });
        let (this, computer) = (cx.weak_entity(), self.shown_computer(cx));
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({
                "operation": "usageSignInStart",
                "owner": ACCOUNT_SETUP_OWNER,
                "provider": provider,
                "accountId": account_id,
            }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.shown_computer(cx) != computer {
                        return;
                    }
                    page.apply_usage_job(result, cx);
                    page.ensure_usage_poll(cx);
                });
            },
            cx,
        );
        cx.notify();
    }

    /// Whether a sign-in for this saved account is under way.
    pub(crate) fn usage_sign_in_active_for(&self, id: &str) -> bool {
        self.usage_sign_in.as_ref().is_some_and(|flow| {
            flow.account_id.as_deref() == Some(id)
                && (flow.starting || flow.job.as_ref().is_some_and(job_active))
        })
    }

    fn apply_usage_job(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(flow) = self.usage_sign_in.as_mut() else {
            return;
        };
        flow.starting = false;
        let job = match result {
            Ok(answer) => answer["usageSignIn"].clone(),
            Err(error) => {
                flow.error = if error.trim().is_empty() {
                    "Could not start the sign-in.".into()
                } else {
                    error
                };
                cx.notify();
                return;
            }
        };
        let url = job["url"]
            .as_str()
            .filter(|url| !url.is_empty())
            .map(str::to_string);
        let open = url
            .clone()
            .filter(|url| flow.opened.as_deref() != Some(url.as_str()));
        if let Some(url) = &open {
            flow.opened = Some(url.clone());
        }
        let finished = (job["status"] == "complete")
            .then(|| job["accountId"].as_str().map(str::to_string))
            .flatten();
        flow.job = Some(job);
        if let Some(url) = open {
            // The browser opens by itself, like the Claude and Codex sign-ins.
            post_store_message(
                &self.store,
                json!({ "type": "openExternalUrl", "url": url }),
                cx,
            );
        }
        if let Some(id) = finished {
            self.finish_usage_sign_in(id, cx);
        }
        cx.notify();
    }

    /// The account is saved: show it (Add account's receipt for a new one), say Connected, and
    /// pin its usage in the sidebar.
    fn finish_usage_sign_in(&mut self, id: String, cx: &mut Context<Self>) {
        let job_id = self
            .usage_sign_in
            .as_ref()
            .and_then(|flow| flow.job.as_ref())
            .and_then(|job| job["id"].as_str().map(str::to_string));
        let added = self
            .usage_sign_in
            .as_ref()
            .is_some_and(|flow| flow.account_id.is_none())
            && matches!(self.pane, Some(Pane::AddUsage(_)));
        self.usage_sign_in = None;
        if let Some(job_id) = job_id {
            super::client::AccountsClient::call(
                &self.client.clone(),
                json!({ "operation": "usageSignInAcknowledge", "owner": ACCOUNT_SETUP_OWNER, "jobId": job_id }),
                |_, _| {},
                cx,
            );
        }
        self.duplicate = None;
        self.select_pane(
            if added {
                Pane::Added(id.clone())
            } else {
                Pane::Account(id.clone())
            },
            cx,
        );
        self.mark_connected(id, cx);
    }

    fn ensure_usage_poll(&mut self, cx: &mut Context<Self>) {
        let Some(flow) = self.usage_sign_in.as_mut() else {
            return;
        };
        if !flow.job.as_ref().is_some_and(job_active) {
            flow.poll = None;
            return;
        }
        if flow.poll.is_some() {
            return;
        }
        flow.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let keep = this
                    .update(cx, |page, cx| page.poll_usage_sign_in(cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn poll_usage_sign_in(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(job_id) = self
            .usage_sign_in
            .as_ref()
            .and_then(|flow| flow.job.as_ref())
            .filter(|job| job_active(job))
            .and_then(|job| job["id"].as_str().map(str::to_string))
        else {
            if let Some(flow) = self.usage_sign_in.as_mut() {
                flow.poll = None;
            }
            return false;
        };
        let (this, computer) = (cx.weak_entity(), self.shown_computer(cx));
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "usageSignInStatus", "owner": ACCOUNT_SETUP_OWNER, "jobId": job_id }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.shown_computer(cx) == computer {
                        page.apply_usage_job(result, cx)
                    }
                });
            },
            cx,
        );
        true
    }

    fn usage_job_call(&mut self, operation: &str, input: Option<String>, cx: &mut Context<Self>) {
        let Some(job_id) = self
            .usage_sign_in
            .as_ref()
            .and_then(|flow| flow.job.as_ref())
            .and_then(|job| job["id"].as_str().map(str::to_string))
        else {
            return;
        };
        let (this, computer) = (cx.weak_entity(), self.shown_computer(cx));
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": operation, "owner": ACCOUNT_SETUP_OWNER, "jobId": job_id, "input": input }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.shown_computer(cx) == computer {
                        page.apply_usage_job(result, cx)
                    }
                });
            },
            cx,
        );
    }

    /// The sign-in for `provider` as the pane shows it: waiting with its page, a code, the box
    /// for a pasted code, or why it stopped.
    pub(crate) fn render_usage_sign_in(
        &mut self,
        p: &SettingsPalette,
        provider: &str,
        account_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = provider_label(provider);
        let state = self
            .usage_sign_in
            .as_ref()
            .filter(|flow| flow.provider == provider && flow.account_id.as_deref() == account_id);
        let Some(flow) = state else {
            let provider = provider.to_string();
            let again = account_id.map(str::to_string);
            return h_flex()
                .child(settings_sized_button(
                    p,
                    SharedString::from(format!("usage-{provider}-start")),
                    // Grok Build's sign-in is its own: adding it only reads it.
                    if provider == "grok" {
                        "Read Grok Build's usage"
                    } else {
                        "Sign in with browser"
                    },
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Default,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.start_usage_sign_in(&provider, again.clone(), cx)
                    },
                    cx,
                ))
                .into_any_element();
        };
        let job = flow.job.clone().unwrap_or(Value::Null);
        let (starting, error, code) = (flow.starting, flow.error.clone(), flow.code.clone());
        let status = job["status"].as_str().unwrap_or_default().to_string();
        let mut children: Vec<AnyElement> = Vec::new();
        if !error.is_empty() || status == "failed" {
            let message = if error.is_empty() {
                job["error"]
                    .as_str()
                    .unwrap_or("The sign-in stopped.")
                    .to_string()
            } else {
                error
            };
            children.push(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(p.destructive))
                    .child(ghostex_i18n::tr_sent(&message))
                    .into_any_element(),
            );
            if let Some(said) = job["errorDetail"].as_str().filter(|said| !said.is_empty()) {
                children.push(super::super::super::fields::notice::raw_details(
                    p,
                    format!("usage-{provider}-error"),
                    said.to_string(),
                    &self.store,
                ));
            }
            let retry_provider = provider.to_string();
            let again = account_id.map(str::to_string);
            children.push(
                h_flex()
                    .child(settings_sized_button(
                        p,
                        SharedString::from(format!("usage-{provider}-retry")),
                        "Try again",
                        None,
                        None,
                        SizedButtonVariant::Primary,
                        SizedButtonSize::Sm,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            if matches!(page.pane, Some(Pane::AddUsage("antigravity"))) {
                                page.start_cli_login_step("antigravity", cx);
                            } else {
                                page.start_usage_sign_in(&retry_provider, again.clone(), cx);
                            }
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
        } else {
            let (title, detail) = if provider == "antigravity" {
                (
                    "Reading Antigravity usage…".to_string(),
                    self.here_or_there(
                        "Ghostex is asking the Antigravity CLI on this computer.",
                        |name| {
                            ghostex_i18n::tr_args(
                                "Ghostex is asking the Antigravity CLI on {computer}.",
                                &[("computer", name)],
                            )
                        },
                        cx,
                    ),
                )
            } else if provider == "grok" {
                (
                    "Reading Grok Build usage…".to_string(),
                    self.here_or_there(
                        "Ghostex is reading the plan usage of Grok Build on this computer.",
                        |name| {
                            ghostex_i18n::tr_args(
                                "Ghostex is reading the plan usage of Grok Build on {computer}.",
                                &[("computer", name)],
                            )
                        },
                        cx,
                    ),
                )
            } else if starting || status == "starting" {
                (
                    "Opening your browser…".to_string(),
                    ghostex_i18n::tr_args(
                        "Ghostex is starting the {label} sign-in.",
                        &[("label", &label)],
                    ),
                )
            } else if status == "saving" {
                (
                    "Saving the account…".to_string(),
                    "Signed in. Ghostex is reading its usage.".to_string(),
                )
            } else if job["userCode"].is_string() {
                (
                    "Waiting for your browser…".to_string(),
                    "Type this code on the page that opened. This closes when you're signed in."
                        .to_string(),
                )
            } else {
                (
                    "Waiting for your browser…".to_string(),
                    "Continue in your browser. This closes when you're signed in.".to_string(),
                )
            };
            children.push(
                h_flex()
                    .gap(px(10.0))
                    .items_start()
                    .child(
                        div()
                            .pt(px(2.0))
                            .child(spinner(format!("usage-{provider}-spinner"), p.foreground)),
                    )
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(p.foreground))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(17.0))
                                    .text_color(hsla(p.muted))
                                    .child(detail),
                            ),
                    )
                    .into_any_element(),
            );
            if let Some(user_code) = job["userCode"].as_str().map(str::to_string) {
                let copy = user_code.clone();
                children.push(
                    h_flex()
                        .gap(px(10.0))
                        .items_center()
                        .child(
                            div()
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(MODAL_RADIUS_CONTROL))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .bg(hsla(p.foreground_alpha(0.04)))
                                .font_family(MODAL_MONO_FONT)
                                .text_size(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(p.foreground))
                                .child(user_code),
                        )
                        .child(settings_sized_button(
                            p,
                            SharedString::from(format!("usage-{provider}-copy-code")),
                            "Copy code",
                            None,
                            None,
                            SizedButtonVariant::Outline,
                            SizedButtonSize::Sm,
                            false,
                            None,
                            move |page: &mut Self, _window, cx| {
                                store_copy_to_clipboard(&page.store, copy.clone(), cx)
                            },
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            if job["acceptsCode"] == true && status == "waiting" {
                let code_id = SharedString::from(format!("usage-{provider}-code"));
                let input = FieldStates::text_state(
                    self,
                    &code_id,
                    &code,
                    Some("Code or the page's address"),
                    move |page: &mut Self, text, _window, cx| {
                        if let Some(flow) = page.usage_sign_in.as_mut() {
                            flow.code = text;
                        }
                        cx.notify();
                    },
                    window,
                    cx,
                );
                children.push(
                    v_flex()
                        .gap(px(6.0))
                        .child(
                            div().text_size(px(12.0)).text_color(hsla(p.muted)).child(
                                ghostex_i18n::tr_sent(
                                    job["note"].as_str().unwrap_or(
                                        "Paste the code here if your browser shows one.",
                                    ),
                                ),
                            ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div().flex_1().min_w_0().child(settings_text_input(
                                        p, &input, None, false, window, cx,
                                    )),
                                )
                                .child(settings_sized_button(
                                    p,
                                    SharedString::from(format!("usage-{provider}-send-code")),
                                    "Continue",
                                    None,
                                    None,
                                    SizedButtonVariant::Primary,
                                    SizedButtonSize::Default,
                                    code.trim().is_empty(),
                                    None,
                                    |page: &mut Self, _window, cx| {
                                        let code = page
                                            .usage_sign_in
                                            .as_mut()
                                            .map(|flow| std::mem::take(&mut flow.code))
                                            .unwrap_or_default();
                                        page.usage_job_call("usageSignInInput", Some(code), cx)
                                    },
                                    cx,
                                )),
                        )
                        .into_any_element(),
                );
            }
            let mut actions: Vec<AnyElement> = Vec::new();
            if let Some(url) = job["url"]
                .as_str()
                .filter(|url| !url.is_empty())
                .map(str::to_string)
            {
                let copy = url.clone();
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("usage-{provider}-copy-link")),
                    "Copy link",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        store_copy_to_clipboard(&page.store, copy.clone(), cx)
                    },
                    cx,
                ));
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("usage-{provider}-open")),
                    "Open browser",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        post_store_message(
                            &page.store,
                            json!({ "type": "openExternalUrl", "url": url }),
                            cx,
                        );
                    },
                    cx,
                ));
            }
            actions.push(settings_sized_button(
                p,
                SharedString::from(format!("usage-{provider}-cancel")),
                "Cancel",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                starting,
                None,
                |page: &mut Self, _window, cx| {
                    page.usage_job_call("usageSignInCancel", None, cx);
                    page.usage_sign_in = None;
                    cx.notify();
                },
                cx,
            ));
            children.push(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .children(actions)
                    .into_any_element(),
            );
        }
        v_flex()
            .w_full()
            .gap(px(10.0))
            .children(children)
            .into_any_element()
    }

    /// A saved Cursor, Antigravity or Copilot account.
    pub(crate) fn render_usage_account_detail(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hide = self.hide_emails(cx);
        let busy = self.client.read(cx).off(cx);
        let id = account.id();
        let provider = account.provider();
        let connected = self
            .connected
            .as_ref()
            .is_some_and(|(shown, _)| *shown == id);
        let signing_in = self
            .usage_sign_in
            .as_ref()
            .is_some_and(|flow| flow.account_id.as_deref() == Some(id.as_str()));
        let mut menu = Vec::new();
        let antigravity = provider == "antigravity";
        // Another computer's entry: its Sign in runs on Add account's step, and Switch Google
        // account stays on that computer (CDXC:AgentProviders 2026-12-29 in manager.rs).
        let there = self.shown_machine_name(cx).is_some();
        if antigravity && !there {
            self.look_for_antigravity_sign_in(&id, cx);
        }
        let antigravity_tag = antigravity
            .then(|| self.antigravity_sign_in_tag(&id))
            .flatten();
        if antigravity && there {
            // Nothing to add to its menu.
        } else if antigravity && !account.user_disabled() {
            let switch_id = id.clone();
            // One sign-in at a time: Switch Google account waits for the open one.
            let open = antigravity_tag.is_some();
            menu.push(
                MenuRow::action("Switch Google account", move |page, cx| {
                    page.sign_in_antigravity(&switch_id, true, cx)
                })
                .detail(if open {
                    super::antigravity_sign_in::SIGN_IN_OPEN
                } else {
                    "Sign in with another Google account in your browser."
                })
                .enabled(!open),
            );
        } else if provider == "grok" && !account.user_disabled() {
            // Grok Build's sign-in is its own: Ghostex looks at it again, and its Sign in runs
            // Grok Build's login (add_wizard.rs).
            let (again_provider, again_id) = (provider.clone(), id.clone());
            menu.push(
                MenuRow::action("Check Grok Build's sign-in", move |page, cx| {
                    page.start_usage_sign_in(&again_provider, Some(again_id.clone()), cx)
                })
                .detail("After signing in to Grok Build again."),
            );
        } else if !account.user_disabled() {
            let (again_provider, again_id) = (provider.clone(), id.clone());
            menu.push(MenuRow::action("Sign in again", move |page, cx| {
                page.start_usage_sign_in(&again_provider, Some(again_id.clone()), cx)
            }));
        }
        let (toggle_id, enable) = (id.clone(), account.user_disabled());
        menu.push(
            MenuRow::action(
                if enable {
                    "Resume account"
                } else {
                    "Pause account"
                },
                move |page, cx| {
                    page.account_request(
                        json!({ "operation": "setEnabled", "id": toggle_id, "enabled": enable }),
                        None,
                        cx,
                    )
                },
            )
            .detail(if enable {
                "Read its usage again."
            } else {
                "Hide it from the sidebar and stop usage checks. Keep the login."
            })
            .off(busy),
        );
        let remove_id = id.clone();
        menu.push(
            MenuRow::action("Remove…", move |page, cx| {
                page.update_editor(&remove_id, cx, |draft| draft.remove = true)
            })
            .destructive()
            .group(),
        );
        let more = self.render_more_menu(
            p,
            &format!("account-{id}"),
            "More account actions",
            menu,
            cx,
        );
        let tag = if account.user_disabled() {
            Some(status_tag(p, "Paused", TagTone::Warning))
        } else if let Some(running) = antigravity_tag {
            Some(status_tag(p, running, TagTone::Plain))
        } else if connected {
            Some(status_tag(p, "Connected", TagTone::Success))
        } else if account.status() == "loginRequired" {
            Some(status_tag(p, "Needs sign-in", TagTone::Warning))
        } else {
            account
                .shown_plan()
                .map(|plan| status_tag(p, plan, TagTone::Plain))
        };
        let email = account.email();
        let mut subtitle = vec![provider_label(&provider).to_string()];
        if !email.is_empty() && !email.eq_ignore_ascii_case(&account.name()) {
            subtitle.push(account_text(&email, hide));
        }
        subtitle.push(tr_text("One account per computer").to_string());
        let mut blocks: Vec<AnyElement> = vec![
            h_flex()
                .gap(px(12.0))
                .items_center()
                .child(
                    div()
                        .size(px(42.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.foreground_alpha(0.03)))
                        .child(account_logo(p, &provider, 22.0)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(21.0))
                                .line_height(px(26.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .child(account_text(&account.shown_name(), hide)),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.5))
                                .text_color(hsla(p.muted))
                                .child(subtitle.join(" · ")),
                        ),
                )
                .children(tag)
                .child(more)
                .into_any_element(),
        ];
        let antigravity_flow = antigravity
            .then(|| self.render_antigravity_sign_in(p, &id, &email, hide, window, cx))
            .flatten();
        if antigravity_flow.is_some() || signing_in {
            let who = if antigravity && self.antigravity_switch(&id) {
                SignInFor::Another
            } else {
                SignInFor::Account(account)
            };
            blocks.push(self.account_line(p, &provider, who, hide, cx));
        }
        if let Some(flow) = antigravity_flow {
            blocks.push(flow);
        } else if signing_in {
            let flow = self.render_usage_sign_in(p, &provider, Some(&id), window, cx);
            blocks.push(flow);
        } else if account.status() == "loginRequired" {
            let (again_provider, again_id) = (provider.clone(), id.clone());
            let (card_text, button) = if antigravity {
                (
                    self.here_or_there("The Antigravity CLI on this computer is signed out, so Ghostex can't read its usage.", |name| ghostex_i18n::tr_args("The Antigravity CLI on {computer} is signed out, so Ghostex can't read its usage.", &[("computer", name)]), cx),
                    "Sign in",
                )
            } else if provider == "grok" {
                (
                    self.here_or_there("Grok Build on this computer is signed out or its sign-in expired, so Ghostex can't read its usage.", |name| ghostex_i18n::tr_args("Grok Build on {computer} is signed out or its sign-in expired, so Ghostex can't read its usage.", &[("computer", name)]), cx),
                    "Sign in",
                )
            } else {
                (
                    "Its sign-in stopped working, so Ghostex can't read its usage.".to_string(),
                    "Sign in again",
                )
            };
            // The same neutral card as a signed-out account's (CDXC:Accounts 2026-11-18 in editor.rs).
            blocks.push(
                h_flex()
                    .gap(px(12.0))
                    .px(px(ROW_PADDING_X))
                    .py(px(12.0))
                    .items_center()
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.025)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(card_text),
                    )
                    .child(h_flex().flex_shrink_0().child(settings_sized_button(
                        p,
                        SharedString::from(format!("account-{id}-usage-reconnect")),
                        button,
                        None,
                        None,
                        SizedButtonVariant::Default,
                        SizedButtonSize::Default,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            if again_provider == "antigravity" && there {
                                page.open_cli_login_step("antigravity", cx);
                            } else if again_provider == "antigravity" {
                                page.sign_in_antigravity(&again_id, false, cx)
                            } else if again_provider == "grok" {
                                page.open_cli_login_step("grok", cx);
                            } else {
                                page.start_usage_sign_in(
                                    &again_provider,
                                    Some(again_id.clone()),
                                    cx,
                                )
                            }
                        },
                        cx,
                    )))
                    .into_any_element(),
            );
        }
        let bars = account.usage_bars();
        let details = account.details();
        // A signed-out entry's error is its sign-in card's, not the usage box's: with nothing else
        // to show, no box is drawn (an empty one sat under the card).
        let shows_error = account.usage_error().is_some() && account.status() != "loginRequired";
        let reading = account.status() == "loading" && bars.is_empty() && details.is_empty();
        if !account.user_disabled()
            && (!bars.is_empty() || !details.is_empty() || shows_error || reading)
        {
            let mut rows = usage_rows(p, &bars, window);
            rows.extend(reading.then(|| settings_note_row(p, "Checking…")));
            rows.extend(details.into_iter().map(|(label, value)| {
                h_flex()
                    .w_full()
                    .min_h(px(40.0))
                    .px(px(ROW_PADDING_X))
                    .gap(px(12.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.0))
                            .text_color(hsla(p.foreground))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(hsla(p.muted))
                            .child(value),
                    )
                    .into_any_element()
            }));
            if shows_error {
                rows.extend(
                    account
                        .usage_error()
                        .map(|error| settings_note_row(p, error)),
                );
                rows.extend(account.usage_error_detail().map(|said| {
                    div()
                        .px(px(ROW_PADDING_X))
                        .py(px(10.0))
                        .child(super::super::super::fields::notice::raw_details(
                            p,
                            format!("account-{id}-usage-error"),
                            said,
                            &self.store,
                        ))
                        .into_any_element()
                }));
            }
            blocks.extend(
                settings_section(p, "Usage", None, None, rows).map(IntoElement::into_any_element),
            );
        }
        // Name and Show usage in the sidebar, as on a Claude or Codex account.
        let draft = self.editor_draft(account);
        let name_id = SharedString::from(format!("account-editor-{id}-name"));
        let name_input = FieldStates::text_state(
            self,
            &name_id,
            &draft.name,
            None,
            {
                let id = id.clone();
                move |page: &mut Self, text, _window, cx| {
                    let text: String = text.chars().take(80).collect();
                    page.update_editor(&id, cx, |draft| draft.name = text)
                }
            },
            window,
            cx,
        );
        self.commit_on_blur(&name_id, &name_input, &id, window, cx);
        super::widgets::sync_masked(
            &mut self.masked_inputs,
            &name_id,
            &name_input,
            hide && draft.name.contains('@'),
            window,
            cx,
        );
        let mut rows = vec![setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-name-row")),
            RowSpec::new("Name").description("Saves when you press Enter or click away."),
            None,
            settings_text_input(p, &name_input, Some(CONTROL_LANE_WIDTH), false, window, cx),
            cx,
        )];
        if !account.user_disabled() {
            let sidebar_account = account.clone();
            rows.push(setting_row(
                p,
                SharedString::from(format!("account-editor-{id}-sidebar")),
                RowSpec::new("Show its usage in the sidebar")
                    .description("Keeps this account's usage at the bottom of the sidebar."),
                None,
                switch_control(
                    p,
                    SharedString::from(format!("account-editor-{id}-sidebar-switch")),
                    "Show its usage in the sidebar",
                    account.show_in_titlebar(),
                    busy,
                    Some("Accounts are being updated.".into()),
                    move |page: &mut Self, next, _window, cx| {
                        page.set_sidebar_usage(&sidebar_account, next, cx)
                    },
                    cx,
                ),
                cx,
            ));
        }
        blocks.extend(settings_section(p, "", None, None, rows).map(IntoElement::into_any_element));
        if antigravity {
            blocks.push(
                div()
                    .px(px(2.0))
                    .child(antigravity_one_account_note(
                        p,
                        self.antigravity_one_account(cx),
                    ))
                    .into_any_element(),
            );
        }
        if draft.remove {
            blocks.push(self.render_remove_confirmation(p, account, busy, hide, cx));
        }
        v_flex()
            .id(SharedString::from(format!("account-{id}-detail")))
            .w_full()
            .pt(px(4.0))
            .gap(px(24.0))
            .children(blocks)
            .into_any_element()
    }

    /// [`ANTIGRAVITY_ONE_ACCOUNT`], naming the other computer the page shows.
    pub(super) fn antigravity_one_account(&self, cx: &gpui::App) -> String {
        self.here_or_there(
            ANTIGRAVITY_ONE_ACCOUNT,
            |name| ghostex_i18n::tr_args("Antigravity works with one account per computer: the one signed in on {computer}. Using Antigravity regularly in Ghostex is safe as per the latest Google policy (1 December 2026). Switching between several accounts on one computer isn't recommended, since Google doesn't allow it (unlike Claude and Codex, which allow several accounts). To use another account, sign it in on another computer and run a coordinator's threads there.", &[("computer", name)]),
            cx,
        )
    }
}

/// One Antigravity account per computer, on the Antigravity entry and on Add account's Antigravity
/// step.
///
/// CDXC:AgentProviders 2026-12-01 DECISION:
/// User (Q330): "we need to explain that we dont support multi account on 1 machine for antigravity". On the approved page they picked Antigravity only (Q337) and no CLIProxyAPI mention (Q336, which Ghostex refuses for an Antigravity login, server/src/accounts/hub/mod.rs), and added: "please mention that using antigravity regularly on ghostex is safe as per the latest google policy (1st Dec 2026)". A quiet note (not a row subtitle, CDXC:Settings 2026-09-09 in fields/row.rs) says exactly that and no more about the policy: one account per computer, regular use in Ghostex is safe as per that policy, switching between several accounts on one computer isn't recommended, and another account belongs on another computer with a coordinator's threads there.
/// Since 2026-12-14 the user approved the reason's new words: switching isn't recommended "since Google doesn't allow it (unlike Claude and Codex, which allow several accounts)", replacing "since it can get an account banned".
fn antigravity_one_account_note(p: &SettingsPalette, note: String) -> AnyElement {
    div()
        .text_size(px(12.0))
        .line_height(px(17.0))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(note))
        .into_any_element()
}

const ANTIGRAVITY_ONE_ACCOUNT: &str = "Antigravity works with one account per computer: the one signed in here. Using Antigravity regularly in Ghostex is safe as per the latest Google policy (1 December 2026). Switching between several accounts on one computer isn't recommended, since Google doesn't allow it (unlike Claude and Codex, which allow several accounts). To use another account, sign it in on another computer and run a coordinator's threads there.";
