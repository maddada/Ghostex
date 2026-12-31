//! `AccountConnectFlow` (accounts/connect-flow.tsx (deleted 2026-10-01)): signing in from Settings.
//! Reconnect starts at once from the account's Reconnect button; Add account asks only what it
//! must (shared conversations the first time, and the email for Codex), then Sign in with
//! browser. While the sign-in runs the flow waits ("Waiting for you to sign in…") with Open the
//! page again, Cancel, a code box when the helper asks for one, and the helper's output under
//! Details; it ends Connected, on the account the browser chose instead ("You signed in as …"),
//! or on the Codex windows that stopped it.
//!
//! CDXC:Settings 2026-09-07 DECISION:
//! Login commands are hidden in Accounts and its tutorial. Click to run login starts the flow; hovering the button reveals the command. This replaces the visible login command boxes and Log in to fix label.
//! The command stays hidden behind the start button's tooltip, and the sign-in runs inside Settings (server/src/accounts/setup.rs, 2026-09-08 DECISION).
//!
//! CDXC:AgentProviders 2026-10-14 DECISION:
//! User picked "One-click Reconnect: no email box, no second click; the log hides under Details" and "Add account without typing the email". Reconnect starts the sign-in the moment it is clicked and gxserver pre-fills the browser with the saved account's email; a Claude account is added without an email (the browser decides). Codex Swap (xswap) still needs the email of a new Codex account up front, so Add account asks for it there only. The flow shows Waiting for you to sign in…, a code box only when the helper asks for a code, Connected when done, and the account the browser signed in to when it was the wrong one. Supersedes the 2026-09-07 email field and the separate Reconnect account button.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    FieldStates, SizedButtonSize, SizedButtonVariant, settings_icon, settings_sized_button,
    settings_text_input, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::client::ACCOUNT_SETUP_OWNER;
use super::data::{Account, helper_label, provider_label};
use super::widgets::account_text;
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Transformation, Window, div, percentage,
    px, svg,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

/// `setInterval(poll, 1000)` while a sign-in runs.
const JOB_POLL: Duration = Duration::from_secs(1);

/// One flow's state (its React `useState`s).
pub(crate) struct FlowState {
    pub(crate) email: String,
    pub(crate) consent: bool,
    pub(crate) job: Option<Value>,
    pub(crate) error: String,
    /// The helpers were read again after this sign-in was refused for a missing one, so the page's
    /// list is newer than the refusal.
    helper_reread: bool,
    pub(crate) starting: bool,
    /// Details (the helper's output) is open.
    pub(crate) terminal: bool,
    pub(crate) code: String,
    pub(crate) poll: Option<Task<()>>,
    /// The sign-in page of a sign-in on another computer was opened on this device.
    pub(crate) opened_url: bool,
    /// A Codex sign-in on another computer runs the usual login (`codexBrowser`) instead of the
    /// one-time code, after Sign in another way.
    pub(crate) codex_browser: bool,
}

/// What a sign-in is for (`account_line`).
pub(super) enum SignInFor<'a> {
    /// Add account: the browser decides which one.
    New,
    Account(&'a Account),
    /// Switch Google account: any but the one signed in, so none is named.
    Another,
}

impl FlowState {
    pub(crate) fn new(email: String, consent: bool, job: Option<Value>) -> Self {
        Self {
            email,
            consent,
            job,
            error: String::new(),
            helper_reread: false,
            starting: false,
            terminal: false,
            code: String::new(),
            poll: None,
            opened_url: false,
            codex_browser: false,
        }
    }
}

/// Whether gxserver refused a sign-in because Claude Swap or Codex Swap isn't installed there
/// (`setupStart` in server/src/accounts/setup.rs).
fn refused_for_missing_helper(error: &str) -> bool {
    error.contains("in Settings > Accounts first")
}

pub(crate) fn job_active(job: &Value) -> bool {
    !matches!(job["status"].as_str(), Some("complete" | "failed"))
}

/// `quote(value)` for the tooltip's shell command.
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// The helper is asking for a code the browser shows (Claude's "Paste code here if prompted").
fn asks_for_code(output: &str) -> bool {
    let output = output.to_lowercase();
    output.contains("paste code")
        || output.contains("enter code")
        || output.contains("authorization code")
        || output.contains("paste the code")
}

/// The login command a flow runs, for the start button's tooltip.
fn login_command(provider: &str, account: Option<&Account>, email: &str) -> String {
    match (provider, account) {
        ("claude", Some(account)) => format!(
            "ghostex account-login claude --account {} --json",
            quote(&account.selector())
        ),
        ("claude", None) => "ghostex account-login claude --json".to_string(),
        ("grok", Some(account)) => format!(
            "ghostex account-login grok --account {} --json",
            quote(&account.selector())
        ),
        ("grok", None) => "ghostex account-login grok --json".to_string(),
        (_, Some(account)) => format!("xswap login {}", quote(&account.selector())),
        (_, None) if !email.is_empty() => format!(
            "xswap add --login --share-history --email {} --json",
            quote(email)
        ),
        (_, None) => "xswap add --login --share-history --any-account --json".to_string(),
    }
}

/// A spinning loader icon.
pub(super) fn spinner(id: impl Into<SharedString>, color: gpui::Rgba) -> AnyElement {
    svg()
        .path("modals/settings/loader-2.svg")
        .size(px(16.0))
        .flex_shrink_0()
        .text_color(hsla(color))
        .with_animation(
            gpui::ElementId::Name(id.into()),
            Animation::new(Duration::from_millis(900))
                .repeat()
                .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
            |icon, delta| icon.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

impl AccountsTab {
    /// Forgets the Add account flows of `provider` (a finished sign-in's success message, its
    /// email and consent) so the next Add account starts from an empty form.
    pub(crate) fn reset_setup_flows(&mut self, provider: &str) {
        let prefix = format!("setup:{provider}:");
        self.flows.retain(|key, _| !key.starts_with(&prefix));
    }

    /// Reconnect: the account's sign-in starts at once, the browser pre-filled with its email.
    pub(crate) fn start_reconnect(&mut self, account: &Account, cx: &mut Context<Self>) {
        let key = format!("reconnect:{}", account.id());
        if self.flow_running(&key) {
            return;
        }
        self.flows
            .insert(key.clone(), FlowState::new(account.email(), true, None));
        let provider = super::data::chat_provider(&account.provider()).unwrap_or("codex");
        self.start_flow(&key, provider, Some(account.clone()), None, cx);
    }

    /// Starts the one-second status poll of a flow whose job is running.
    pub(super) fn ensure_flow_poll(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(flow) = self.flows.get_mut(key) else {
            return;
        };
        let active = flow.job.as_ref().is_some_and(job_active);
        if !active {
            flow.poll = None;
            return;
        }
        if flow.poll.is_some() {
            return;
        }
        let key = key.to_string();
        flow.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(JOB_POLL).await;
                let keep = this
                    .update(cx, |page, cx| page.poll_flow_job(&key, cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    /// One poll: the job's latest state. Returns whether to keep polling.
    fn poll_flow_job(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(job_id) = self
            .flows
            .get(key)
            .and_then(|flow| flow.job.as_ref())
            .filter(|job| job_active(job))
            .and_then(|job| job["id"].as_str().map(str::to_string))
        else {
            if let Some(flow) = self.flows.get_mut(key) {
                flow.poll = None;
            }
            return false;
        };
        let this = cx.weak_entity();
        let key = key.to_string();
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "setupStatus", "owner": ACCOUNT_SETUP_OWNER }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let remote = page.client.read(cx).machine().is_some();
                    let Some(flow) = page.flows.get_mut(&key) else {
                        return;
                    };
                    if flow.job.as_ref().is_none_or(|job| job["id"] != job_id) {
                        return;
                    }
                    let mut connected = None;
                    let mut open_url = None;
                    match result {
                        Ok(state) => {
                            if let Some(next) = state["setupJobs"].as_array().and_then(|jobs| {
                                jobs.iter().find(|job| job["id"] == job_id.as_str())
                            }) {
                                if next["status"] == "complete" {
                                    connected = Some(next.clone());
                                }
                                // A sign-in on another computer opens nothing here by itself:
                                // its page opens on this device once, as a local one opens in
                                // this computer's browser.
                                if remote
                                    && !flow.opened_url
                                    && let Some(url) =
                                        next["url"].as_str().filter(|url| !url.is_empty())
                                {
                                    flow.opened_url = true;
                                    open_url = Some(url.to_string());
                                }
                                flow.job = Some(next.clone());
                            }
                        }
                        Err(error) => flow.error = error,
                    }
                    if let Some(url) = open_url {
                        post_store_message(
                            &page.store,
                            json!({ "type": "openExternalUrl", "url": url }),
                            cx,
                        );
                    }
                    if let Some(job) = connected {
                        page.finish_setup(&job, cx);
                    }
                    cx.notify();
                });
            },
            cx,
        );
        true
    }

    /// `start(stop?)`: `setupStart`, optionally sleeping the sessions and closing the Codex
    /// windows that stopped the last attempt.
    pub(crate) fn start_flow(
        &mut self,
        key: &str,
        provider: &'static str,
        account: Option<Account>,
        stop: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(flow) = self.flows.get_mut(key) else {
            return;
        };
        flow.starting = true;
        flow.error.clear();
        flow.helper_reread = false;
        flow.job = None;
        flow.code.clear();
        flow.opened_url = false;
        flow.terminal = false;
        let mut params = json!({
            "operation": "setupStart",
            "owner": ACCOUNT_SETUP_OWNER,
            "provider": provider,
            "shareHistory": true,
        });
        if !flow.email.trim().is_empty() {
            params["email"] = json!(flow.email.trim());
        }
        if flow.codex_browser {
            params["codexBrowser"] = json!(true);
        }
        if let Some(account) = &account {
            if account.registered() {
                params["accountId"] = json!(account.id());
            }
            params["selector"] = json!(account.selector());
        }
        if let Some(stop) = stop {
            params["stopCodex"] = json!(true);
            params["sleepSessions"] = Value::Array(
                stop["sessions"]
                    .as_array()
                    .map(|sessions| {
                        sessions
                            .iter()
                            .map(|session| {
                                json!({ "projectId": session["projectId"], "sessionId": session["sessionId"] })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            );
        }
        cx.notify();
        let this = cx.weak_entity();
        let epoch = self.helpers.computer_epoch;
        let key = key.to_string();
        super::client::AccountsClient::call(
            &self.client.clone(),
            params,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    // The page moved to another computer since, whose flow may have the same key.
                    if page.helpers.computer_epoch != epoch {
                        return;
                    }
                    if let Err(error) = &result
                        && refused_for_missing_helper(error)
                    {
                        page.show_refusal_after_reread(key, error.clone(), cx);
                        return;
                    }
                    if let Some(flow) = page.flows.get_mut(&key) {
                        flow.starting = false;
                        match result {
                            Ok(state) => {
                                flow.job = state["setupJobs"].as_array().and_then(|jobs| {
                                    jobs.iter()
                                        .filter(|job| {
                                            job["acknowledged"].as_bool() != Some(true)
                                                && job["provider"] == provider
                                        })
                                        .next_back()
                                        .cloned()
                                });
                            }
                            Err(error) => {
                                flow.error = if error.trim().is_empty() {
                                    "Could not start the sign-in.".into()
                                } else {
                                    error
                                };
                            }
                        }
                    }
                    if let Some(job) = page
                        .flows
                        .get(&key)
                        .and_then(|flow| flow.job.clone())
                        .filter(|job| job["status"] == "complete")
                    {
                        page.finish_setup(&job, cx);
                    }
                    page.ensure_flow_poll(&key, cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// A sign-in refused for a missing helper keeps its starting state until the helpers are read
    /// again, so what it then says (and whether Install shows) follows that computer's current
    /// helpers instead of the list from when the page opened.
    fn show_refusal_after_reread(&mut self, key: String, error: String, cx: &mut Context<Self>) {
        self.load_helper_tools_then(
            false,
            self.helpers_were_read(),
            Some(Box::new(move |page, tools, cx| {
                if let Some(flow) = page.flows.get_mut(&key) {
                    flow.starting = false;
                    flow.helper_reread = tools.is_ok();
                    flow.error = error;
                }
                cx.notify();
            })),
            cx,
        );
    }

    /// Sign in another way: cancels a Codex one-time-code sign-in on another computer and starts
    /// its usual login there, whose page's last address is pasted here (`codexBrowser`, see
    /// CDXC:AgentProviders 2026-12-12 in server/src/agent_sign_in_address.rs).
    fn sign_in_another_way(
        &mut self,
        key: &str,
        job_id: Value,
        account: Option<Account>,
        cx: &mut Context<Self>,
    ) {
        let Some(flow) = self.flows.get_mut(key) else {
            return;
        };
        flow.codex_browser = true;
        flow.opened_url = false;
        flow.code.clear();
        flow.starting = true;
        cx.notify();
        let this = cx.weak_entity();
        let key = key.to_string();
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "setupCancel", "owner": ACCOUNT_SETUP_OWNER, "jobId": job_id }),
            move |_, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.start_flow(&key, "codex", account.clone(), None, cx)
                });
            },
            cx,
        );
    }

    /// A job operation (`setupCancel`, `setupInput`) whose failure shows as the flow's error.
    fn flow_job_call(
        &mut self,
        key: &str,
        params: Value,
        clear_code: bool,
        cx: &mut Context<Self>,
    ) {
        let cancel = params["operation"] == "setupCancel";
        let job_id = params["jobId"].clone();
        let this = cx.weak_entity();
        let key = key.to_string();
        super::client::AccountsClient::call(
            &self.client.clone(),
            params,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Some(flow) = page.flows.get_mut(&key) {
                        match result {
                            Ok(_) if flow.job.as_ref().is_none_or(|job| job["id"] != job_id) => {
                                return;
                            }
                            Ok(_) if cancel => {
                                if let Some(id) = job_id.as_str() {
                                    page.completed_jobs.insert(id.to_owned());
                                }
                                page.flows.remove(&key);
                                page.pending_job = None;
                                if matches!(page.pane, Some(Pane::Add(_))) {
                                    page.leave_focused(cx);
                                }
                            }
                            Ok(_) if clear_code => flow.code.clear(),
                            Ok(_) => {}
                            Err(error) => flow.error = error,
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Whether the flow keyed `key` is starting or waiting for its sign-in.
    pub(crate) fn flow_running(&self, key: &str) -> bool {
        self.flows
            .get(key)
            .is_some_and(|flow| flow.starting || flow.job.as_ref().is_some_and(job_active))
    }

    /// Whether the flow keyed `key` has started (running, or finished with a result to show).
    pub(crate) fn flow_started(&self, key: &str) -> bool {
        self.flows
            .get(key)
            .is_some_and(|flow| flow.starting || flow.job.is_some() || !flow.error.is_empty())
    }

    /// The flow keyed `key` (created on first render). `consent_needed` asks to share
    /// conversations (only for a provider's first account); `guide` draws it in the guide dialog's
    /// 12px type instead of the Settings 13px.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_connect_flow(
        &mut self,
        p: &SettingsPalette,
        key: String,
        provider: &'static str,
        account: Option<Account>,
        initial_job: Option<Value>,
        consent_needed: bool,
        guide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hide = self.hide_emails(cx);
        if !self.flows.contains_key(&key) {
            self.flows.insert(
                key.clone(),
                FlowState::new(
                    account.as_ref().map(Account::email).unwrap_or_default(),
                    account.is_some() || !consent_needed,
                    initial_job,
                ),
            );
        }
        self.ensure_flow_poll(&key, cx);
        let (email, job, error, starting, terminal, code) = {
            let flow = &self.flows[&key];
            (
                flow.email.clone(),
                flow.job.clone(),
                flow.error.clone(),
                flow.starting,
                flow.terminal,
                flow.code.clone(),
            )
        };
        let text_size = if guide { 12.0 } else { 13.0 };
        let label = provider_label(provider);
        // The computer the sign-in runs on when it isn't this one (the machine picker's pick).
        let machine_name = self.shown_machine_name(cx);
        let user_code = job
            .as_ref()
            .and_then(|job| job["userCode"].as_str())
            .filter(|code| !code.is_empty())
            .map(str::to_string);
        let takes_address = job.as_ref().is_some_and(|job| job["takesAddress"] == true);
        let status = job
            .as_ref()
            .and_then(|job| job["status"].as_str().map(str::to_string));
        let active = starting || job.as_ref().is_some_and(job_active);
        let mut children: Vec<AnyElement> = Vec::new();
        if active || job.is_some() || !error.is_empty() {
            children.push(self.account_line(
                p,
                provider,
                account.as_ref().map_or(SignInFor::New, SignInFor::Account),
                hide,
                cx,
            ));
        }
        let output = job
            .as_ref()
            .and_then(|job| job["output"].as_str())
            .filter(|output| !output.is_empty())
            .map(str::to_string);
        if active {
            let saving = job.as_ref().is_some_and(|job| job["status"] == "saving");
            let shown_email = job
                .as_ref()
                .and_then(|job| job["email"].as_str())
                .filter(|email| !email.is_empty())
                .map(str::to_string)
                .or_else(|| (!email.is_empty()).then(|| email.clone()));
            let (title, detail) = if let (Some(name), false) = (&machine_name, saving) {
                // CDXC:AgentProviders 2026-11-13 DECISION: Q2779 B and Q2782: a sign-in on
                // another computer says where it runs; its page opens here, Claude's code (if the
                // page shows one) is pasted below, and Codex's one-time code is entered on the page.
                (
                    ghostex_i18n::tr_args("Signing in on {name}…", &[("name", &name)]),
                    if starting && job.is_none() {
                        ghostex_i18n::tr_args(
                            "Ghostex is starting the {label} sign-in on {name}. Its page opens here.",
                            &[("label", &label), ("name", &name)],
                        )
                    } else if takes_address {
                        match &shown_email {
                            Some(email) => ghostex_i18n::tr_args(
                                "Sign in as {account} on the page that opened. Its last page won't load: copy that page's address from the address bar and paste it below.",
                                &[("account", &account_text(email, hide))],
                            ),
                            None => "Sign in on the page that opened. Its last page won't load: copy that page's address from the address bar and paste it below.".to_string(),
                        }
                    } else if user_code.is_some() {
                        match &shown_email {
                            Some(email) => ghostex_i18n::tr_args(
                                "Enter the code below on the page that opened, then sign in as {account}. Ghostex finishes the rest.",
                                &[("account", &account_text(email, hide))],
                            ),
                            None => "Enter the code below on the page that opened, then sign in. Ghostex finishes the rest.".to_string(),
                        }
                    } else {
                        match &shown_email {
                            Some(email) => ghostex_i18n::tr_args(
                                "Finish on the page that opened as {account}. If it shows a code, paste it below.",
                                &[("account", &account_text(email, hide))],
                            ),
                            None => ghostex_i18n::tr_args(
                                "Finish on the page that opened with the {label} account you want. If it shows a code, paste it below.",
                                &[("label", &label)],
                            ),
                        }
                    },
                )
            } else if starting && job.is_none() {
                (
                    "Opening your browser…".to_string(),
                    match &shown_email {
                        Some(email) => ghostex_i18n::tr_args(
                            "Pick {account} there.",
                            &[("account", &account_text(email, hide))],
                        ),
                        None => ghostex_i18n::tr_args(
                            "Ghostex is starting the {label} sign-in.",
                            &[("label", &label)],
                        ),
                    },
                )
            } else if saving {
                (
                    "Saving the account…".to_string(),
                    "Signed in. Ghostex is checking and saving the login.".to_string(),
                )
            } else {
                (
                    "Waiting for you to sign in…".to_string(),
                    match &shown_email {
                        Some(email) => ghostex_i18n::tr_args(
                            "Finish in your browser as {account}, then come back here.",
                            &[("account", &account_text(email, hide))],
                        ),
                        None => ghostex_i18n::tr_args(
                            "Finish in your browser with the {label} account you want to add, then come back here.",
                            &[("label", &label)],
                        ),
                    },
                )
            };
            children.push(notice_box(
                p,
                spinner(format!("{key}-spinner"), p.foreground),
                title,
                detail,
            ));
            let mut actions: Vec<AnyElement> = Vec::new();
            if let Some(url) = job
                .as_ref()
                .and_then(|job| job["url"].as_str())
                .filter(|url| !url.is_empty())
            {
                let url = url.to_string();
                let link = url.clone();
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{key}-open-page")),
                    if machine_name.is_some() {
                        "Open the sign-in page"
                    } else {
                        "Open browser again"
                    },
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
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{key}-copy-link")),
                    "Copy link",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _, cx| {
                        super::super::super::store::store_copy_to_clipboard(
                            &page.store,
                            link.clone(),
                            cx,
                        )
                    },
                    cx,
                ));
            }
            if let Some(job_id) = job.as_ref().map(|job| job["id"].clone()) {
                let cancel_key = key.clone();
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{key}-cancel")),
                    "Cancel",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.flow_job_call(
                            &cancel_key,
                            json!({ "operation": "setupCancel", "owner": ACCOUNT_SETUP_OWNER, "jobId": job_id }),
                            false,
                            cx,
                        )
                    },
                    cx,
                ));
            }
            // CDXC:AgentProviders 2026-12-12: a Codex one-time code on another computer offers Sign
            // in another way, for a ChatGPT workspace that has code sign-in turned off.
            if user_code.is_some()
                && !saving
                && provider == "codex"
                && let Some(job) = job.as_ref().filter(|job| job["fromAnotherDevice"] == true)
            {
                let other_key = key.clone();
                let job_id = job["id"].clone();
                let other_account = account.clone();
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{key}-sign-in-another-way")),
                    "Sign in another way",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.sign_in_another_way(
                            &other_key,
                            job_id.clone(),
                            other_account.clone(),
                            cx,
                        )
                    },
                    cx,
                ));
            }
            if !saving && job.is_some() {
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{key}-later")),
                    "Finish later",
                    None,
                    None,
                    SizedButtonVariant::Ghost,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _, cx| page.leave_focused(cx),
                    cx,
                ));
            }
            if let Some(user_code) = user_code.filter(|_| !saving) {
                children.push(self.render_user_code(p, &key, user_code, cx));
            }
            if !actions.is_empty() {
                children.push(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .children(actions)
                        .into_any_element(),
                );
            }
            if !saving
                && let Some(job) = job.as_ref()
                && takes_address
            {
                children.push(self.render_code_box(
                    p,
                    &key,
                    job,
                    &code,
                    ghostex_i18n::tr("Paste the address"),
                    "http://localhost:1455/auth/callback?code=…",
                    window,
                    cx,
                ));
            } else if !saving
                && let Some(job) = job.as_ref()
                && output.as_deref().is_some_and(asks_for_code)
            {
                children.push(self.render_code_box(
                    p,
                    &key,
                    job,
                    &code,
                    ghostex_i18n::tr("If your browser shows a code, paste it here."),
                    "Code",
                    window,
                    cx,
                ));
            }
            // A refused code or address while the sign-in still waits (the reason gxserver gave).
            if !error.is_empty() && job.is_some() {
                children.push(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.destructive))
                        .child(crate::app::screenshot_mode::masked_string(error.clone()))
                        .into_any_element(),
                );
            }
        } else if status.as_deref() == Some("complete") {
            let email = job
                .as_ref()
                .and_then(|job| job["email"].as_str())
                .filter(|email| !email.is_empty())
                .map(|email| account_text(email, hide));
            let signed_in = match &email {
                Some(account) => ghostex_i18n::tr_args(
                    "Signed in as {account}. Usage is up to date.",
                    &[("account", account)],
                ),
                None => ghostex_i18n::tr("Signed in. Usage is up to date.").to_string(),
            };
            children.push(notice_box(
                p,
                check_mark(),
                "Connected".to_string(),
                signed_in,
            ));
        } else if status.as_deref() == Some("failed") || !error.is_empty() {
            let job = job.clone().unwrap_or(Value::Null);
            children.push(self.render_flow_failure(
                p,
                &key,
                provider,
                account.as_ref(),
                &job,
                &error,
                hide,
                cx,
            ));
        } else if account.is_none() {
            // CDXC:AgentProviders 2026-11-05 DECISION:
            // User picked "Drop it" for the Share chat history tick box (Q1334) and "No email, like Claude" for Codex (Q1331): adding an account asks nothing. Shared history is always on (the Add account picker says so once) and Codex Swap saves whichever account the browser signs in to. Picking a provider in Add account starts this sign-in at once; this button is only left for a sign-in that could not start (a helper installed meanwhile, a cancelled one). Supersedes the consent box and Codex email of the 2026-10-14 decision above.
            let command = login_command(provider, None, "");
            let start_key = key.clone();
            children.push(
                h_flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("{key}-start-tooltip")))
                            .flex()
                            .tooltip(tooltip_text(account_text(&command, hide)))
                            .child(settings_sized_button(
                                p,
                                SharedString::from(format!("{key}-start")),
                                "Sign in with browser",
                                None,
                                None,
                                SizedButtonVariant::Primary,
                                SizedButtonSize::Default,
                                false,
                                None,
                                move |page: &mut Self, _window, cx| {
                                    page.start_flow(&start_key, provider, None, None, cx)
                                },
                                cx,
                            )),
                    )
                    .into_any_element(),
            );
        }
        // A failed login keeps its reason short; what the helper printed, and its own error line,
        // fold under Details with Copy details for a bug report.
        let failure_detail = job
            .as_ref()
            .filter(|_| status.as_deref() == Some("failed"))
            .map(|job| {
                [job["output"].as_str(), job["detail"].as_str()]
                    .into_iter()
                    .flatten()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .filter(|text| !text.is_empty());
        if let Some(raw) = failure_detail {
            children.push(super::super::super::fields::notice::raw_details(
                p,
                format!("{key}-failure-details"),
                account_text(&raw, hide),
                &self.store,
            ));
        } else if let Some(output) = output
            && active
        {
            children.push(self.render_details(p, &key, terminal, &output, hide, cx));
        }
        v_flex()
            .w_full()
            .items_stretch()
            .gap(px(10.0))
            .text_size(px(text_size))
            .children(children)
            .into_any_element()
    }

    /// Which account the sign-in is for, over every step of it: "Work · work@example.com ·
    /// Claude account 3 · on m7-arch", or "New Claude account · on m7-arch".
    ///
    /// CDXC:AgentProviders 2027-01-01 DECISION: User, of a sign-in that named only the computer: "Didn't even say which account I'm logging into". Every sign-in says from the first moment to the last which account it is for: agent, number, name, address and computer. Broadcast mode leaves the number.
    /// SEE-ALSO: server/src/session_chat_sign_in_words.rs, and the phone's src/accounts/SignInWho.tsx.
    pub(super) fn account_line(
        &self,
        p: &SettingsPalette,
        provider: &str,
        account: SignInFor<'_>,
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agent = provider_label(provider);
        let mut parts: Vec<String> = Vec::new();
        match account {
            SignInFor::New => parts.push(ghostex_i18n::tr_args(
                "New {label} account",
                &[("label", &agent)],
            )),
            SignInFor::Another => parts.push(agent.to_string()),
            SignInFor::Account(account) => {
                if !crate::app::screenshot_mode::screenshot_mode_on() {
                    for part in [account.name(), account.email()] {
                        let part = account_text(&part, hide);
                        if !part.is_empty() && !parts.contains(&part) {
                            parts.push(part);
                        }
                    }
                }
                let selector = account.selector();
                parts.push(if selector.is_empty() {
                    agent.to_string()
                } else {
                    ghostex_i18n::tr_args(
                        "{label} account {number}",
                        &[("label", &agent), ("number", &selector)],
                    )
                });
            }
        }
        parts.push(ghostex_i18n::tr_args(
            "on {computer}",
            &[("computer", &self.helper_place(cx))],
        ));
        h_flex()
            .w_full()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.5))
            .line_height(px(17.0))
            .text_color(hsla(p.foreground))
            .child(super::widgets::account_logo(p, provider, 14.0))
            .child(div().flex_1().min_w_0().child(parts.join(" · ")))
            .into_any_element()
    }

    /// A Codex device-code sign-in's one-time code (`userCode`), to enter on the page that opened,
    /// with Copy.
    fn render_user_code(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        user_code: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copied = user_code.clone();
        let copy = settings_sized_button(
            p,
            SharedString::from(format!("{key}-copy-user-code")),
            "Copy",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                super::super::super::store::store_copy_to_clipboard(
                    &page.store,
                    copied.clone(),
                    cx,
                );
            },
            cx,
        );
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("One-time code")),
            )
            .child(
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .child(
                        div()
                            .font_family(
                                super::super::super::super::native_modal_kit::MODAL_MONO_FONT,
                            )
                            .text_size(px(20.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(user_code),
                    )
                    .child(copy),
            )
            .into_any_element()
    }

    /// The code box: shown while the helper asks for a code the browser displays, or for the
    /// address a usual Codex sign-in on another computer ended on (`takesAddress`).
    #[allow(clippy::too_many_arguments)]
    fn render_code_box(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        job: &Value,
        code: &str,
        label: &'static str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let code_id = SharedString::from(format!("{key}-code"));
        let code_key = key.to_string();
        let input = FieldStates::text_state(
            self,
            &code_id,
            code,
            Some(placeholder),
            move |page: &mut Self, text, _window, cx| {
                if let Some(flow) = page.flows.get_mut(&code_key) {
                    flow.code = text;
                    flow.error.clear();
                }
                cx.notify();
            },
            window,
            cx,
        );
        let send_key = key.to_string();
        let job_id = job["id"].clone();
        let send = settings_sized_button(
            p,
            SharedString::from(format!("{key}-send-code")),
            "Continue",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Default,
            code.trim().is_empty(),
            None,
            move |page: &mut Self, _window, cx| {
                let input = page
                    .flows
                    .get(&send_key)
                    .map(|flow| flow.code.clone())
                    .unwrap_or_default();
                page.flow_job_call(
                    &send_key,
                    json!({ "operation": "setupInput", "owner": ACCOUNT_SETUP_OWNER, "jobId": job_id, "input": input }),
                    true,
                    cx,
                )
            },
            cx,
        );
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(crate::app::window::native_modal_kit::tr_text(label)),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(settings_text_input(p, &input, None, false, window, cx)),
                    )
                    .child(send),
            )
            .into_any_element()
    }

    /// A finished sign-in that did not save the account: the wrong account, Codex still running,
    /// or the helper's error, each with its way forward.
    #[allow(clippy::too_many_arguments)]
    fn render_flow_failure(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        provider: &'static str,
        account: Option<&Account>,
        job: &Value,
        error: &str,
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut children: Vec<AnyElement> = Vec::new();
        let retry_key = key.to_string();
        let retry_account = account.cloned();
        let try_again = settings_sized_button(
            p,
            SharedString::from(format!("{key}-retry")),
            "Try again",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.start_flow(&retry_key, provider, retry_account.clone(), None, cx)
            },
            cx,
        );
        if job["wrongAccount"].is_object() {
            let signed_in = job["wrongAccount"]["signedIn"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let wanted = account
                .map(Account::email)
                .unwrap_or_else(|| job["email"].as_str().unwrap_or_default().to_string());
            let message = match (signed_in.is_empty(), wanted.is_empty()) {
                (false, false) => ghostex_i18n::tr_args(
                    "You signed in as {account}, not {other}.",
                    &[
                        ("account", &account_text(&signed_in, hide)),
                        ("other", &account_text(&wanted, hide)),
                    ],
                ),
                (false, true) => ghostex_i18n::tr_args(
                    "You signed in as {account}, a different account.",
                    &[("account", &account_text(&signed_in, hide))],
                ),
                _ => "The browser signed in to a different account.".to_string(),
            };
            children.push(warning_text(p, message));
            let mut actions = vec![try_again];
            if account.is_some() {
                let label = if signed_in.is_empty() {
                    "Add it as a new account".to_string()
                } else {
                    ghostex_i18n::tr_args(
                        "Add {account} as a new account",
                        &[("account", &account_text(&signed_in, hide))],
                    )
                };
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{key}-add-instead")),
                    label,
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.select_pane(Pane::Add(provider), cx);
                        let setup_key = format!("setup:{provider}:new");
                        page.flows
                            .insert(setup_key, FlowState::new(signed_in.clone(), true, None));
                        cx.notify();
                    },
                    cx,
                ));
            }
            children.push(button_row(actions));
        } else if let Some(blockers) = job
            .get("blockers")
            .filter(|blockers| blockers.is_object())
            .cloned()
        {
            let sessions = blockers["sessions"].as_array().cloned().unwrap_or_default();
            let others = blockers["others"].as_u64().unwrap_or(0) as usize;
            let mut message = if sessions.is_empty() {
                match others.max(1) {
                    1 => ghostex_i18n::tr("Codex is open in 1 window.").to_string(),
                    count => ghostex_i18n::tr_args(
                        "Codex is open in {count} windows.",
                        &[("count", &count.to_string())],
                    ),
                }
            } else if sessions.len() == 1 {
                ghostex_i18n::tr("1 session is running Codex on this account. It pauses while you sign in and picks up when you open it.").to_string()
            } else {
                ghostex_i18n::tr_args(
                    "{count} sessions are running Codex on this account. They pause while you sign in and pick up when you open them.",
                    &[("count", &sessions.len().to_string())],
                )
            };
            if !sessions.is_empty() && others > 0 {
                message.push_str(&format!(
                    " {}",
                    match others {
                        1 => ghostex_i18n::tr("Also closes 1 Codex window outside Ghostex.")
                            .to_string(),
                        count => ghostex_i18n::tr_args(
                            "Also closes {count} Codex windows outside Ghostex.",
                            &[("count", &count.to_string())]
                        ),
                    }
                ));
            } else if sessions.is_empty() {
                message.push(' ');
                message.push_str(ghostex_i18n::tr("Signing in closes it."));
            }
            children.push(warning_text(p, message));
            if !sessions.is_empty() {
                children.push(
                    v_flex()
                        .pl(px(12.0))
                        .text_size(px(12.0))
                        .text_color(hsla(p.muted))
                        .children(sessions.iter().map(|session| {
                            div().child(format!(
                                "• {}",
                                session["title"].as_str().unwrap_or_default()
                            ))
                        }))
                        .into_any_element(),
                );
            }
            let stop_key = key.to_string();
            let stop_account = account.cloned();
            let label = if sessions.is_empty() {
                "Close Codex and continue".to_string()
            } else {
                match sessions.len() {
                    1 => ghostex_i18n::tr("Pause 1 session and continue").to_string(),
                    count => ghostex_i18n::tr_args(
                        "Pause {count} sessions and continue",
                        &[("count", &count.to_string())],
                    ),
                }
            };
            children.push(button_row(vec![settings_sized_button(
                p,
                SharedString::from(format!("{key}-stop-codex")),
                label,
                None,
                None,
                SizedButtonVariant::Primary,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.start_flow(
                        &stop_key,
                        provider,
                        stop_account.clone(),
                        Some(blockers.clone()),
                        cx,
                    )
                },
                cx,
            )]));
        } else if let Some(missing) = self.helper_missing_sentence(provider, cx) {
            // The setup row at the top owns Install while saved accounts wait for the helper; a
            // sign-in refused for it never names a Settings page (CDXC:AgentProviders 2026-11-17
            // in helper_tools.rs).
            children.push(warning_text(p, missing));
        } else if let Some(install) = self
            .helpers
            .tools
            .iter()
            .any(|tool| tool.provider() == provider && !tool.installed())
            .then(|| self.render_helper_install_button(p, provider, "flow", cx))
            .flatten()
        {
            children.push(warning_text(
                p,
                ghostex_i18n::tr_args(
                    "Signing in needs {helper}, which isn't on {computer} yet.",
                    &[
                        ("helper", &helper_label(provider)),
                        ("computer", &self.helper_place(cx)),
                    ],
                ),
            ));
            children.push(button_row(vec![install]));
        } else {
            let message = if !error.is_empty() {
                error.to_string()
            } else {
                job["error"]
                    .as_str()
                    .filter(|error| !error.is_empty())
                    .unwrap_or("The sign-in did not finish.")
                    .to_string()
            };
            // Refused while the helper was missing, which it no longer is: only a list read after
            // the refusal can say so.
            let installed = self.flows.get(key).is_some_and(|flow| flow.helper_reread)
                && self
                    .helpers
                    .tools
                    .iter()
                    .any(|tool| tool.provider() == provider && tool.installed());
            let message = if installed && refused_for_missing_helper(&message) {
                ghostex_i18n::tr_args(
                    "{helper} is installed now. Try again to sign in.",
                    &[("helper", &helper_label(provider))],
                )
            } else {
                message
            };
            children.push(warning_text(p, account_text(&message, hide)));
            children.push(button_row(vec![try_again]));
        }
        v_flex()
            .w_full()
            .gap(px(10.0))
            .p(px(12.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(modal_rgba(0xfbbf24, 0.3)))
            .bg(hsla(modal_rgba(0xfbbf24, 0.05)))
            .children(children)
            .into_any_element()
    }

    /// Details: the helper's output, closed until asked for.
    fn render_details(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        open: bool,
        output: &str,
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle_key = key.to_string();
        let toggle = h_flex()
            .id(SharedString::from(format!("{key}-details")))
            .gap(px(6.0))
            .items_center()
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(hsla(p.muted))
            .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                if let Some(flow) = page.flows.get_mut(&toggle_key) {
                    flow.terminal = !flow.terminal;
                }
                cx.notify();
            }))
            .child(settings_icon(
                if open {
                    "modals/settings/chevron-down.svg"
                } else {
                    "modals/settings/chevron-right.svg"
                },
                12.0,
                p.muted,
            ))
            .child(ghostex_i18n::tr("Details"));
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(toggle)
            .when(open, |this| {
                this.child(
                    div()
                        .id(SharedString::from(format!("{key}-output")))
                        .w_full()
                        .max_h(px(200.0))
                        .overflow_y_scroll()
                        .p(px(10.0))
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .bg(hsla(if p.glass {
                            p.modal.solid_surface
                        } else {
                            p.surface
                        }))
                        .font_family(MODAL_MONO_FONT)
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(p.foreground))
                        .child(account_text(output, hide)),
                )
            })
            .into_any_element()
    }
}

/// A rounded box with an icon, a bold line and a muted line ("Waiting for you to sign in…").
pub(super) fn notice_box(
    p: &SettingsPalette,
    icon: AnyElement,
    title: String,
    detail: String,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(10.0))
        .p(px(12.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.03)))
        .child(div().pt(px(1.0)).child(icon))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(crate::app::window::native_modal_kit::tr_text(title)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(p.muted))
                        .child(crate::app::window::native_modal_kit::tr_text(detail)),
                ),
        )
        .into_any_element()
}

/// The green check of a finished sign-in.
pub(super) fn check_mark() -> AnyElement {
    div()
        .size(px(18.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(modal_rgba(0x34d399, 0.16)))
        .child(settings_icon(
            super::super::super::fields::CHECK_ICON,
            12.0,
            gpui::rgb(0x34d399),
        ))
        .into_any_element()
}

fn warning_text(p: &SettingsPalette, text: String) -> AnyElement {
    div()
        .text_size(px(12.5))
        .line_height(px(17.0))
        .text_color(hsla(if p.light {
            gpui::rgb(0xb45309)
        } else {
            gpui::rgb(0xfcd34d)
        }))
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}

fn button_row(buttons: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap(px(8.0))
        .items_center()
        .children(buttons)
        .into_any_element()
}
