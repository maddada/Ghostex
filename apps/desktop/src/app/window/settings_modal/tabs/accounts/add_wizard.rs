//! Add account's wizard: the first step picks the agent from six logo tiles (`Pane::AddWizard`), the
//! second is its sign-in (`Pane::Add` for Claude and Codex, `Pane::AddUsage` for the agents that keep
//! one account per computer), and the receipt after it (`render_added` in overview.rs) offers Add
//! another and Done. Back on the second step returns to the first, as in Set up a hub's wizard
//! (hub_wizard.rs).
//!
//! CDXC:Settings 2026-12-14 DECISION:
//! The user approved Add account as a wizard in Set up a hub's style and picked "Logo tiles" for its first step: six square tiles (Claude, Codex, Cursor, Antigravity, Grok Build, Copilot), each with a radio dot, the agent's logo in its colours, its name and a Chats or Usage tag, Claude picked from the start, a quiet "Many accounts on several computers? Set up a hub instead." line and Continue. Each agent's sign-in is the second and last step, and a receipt with Add another and Done ends it. With Q1508 ("for now to simplify just do 1 account for others except for claude and codex can have multiple accounts ok? for others i just want to manage logging in using their cli basically if user isn't logged in already") the second step of Grok Build, Copilot and Antigravity checks the agent's own CLI on this computer, says who is signed in, and runs the CLI's own login when it is signed out. Supersedes the agent list, Track usage only and "Use Claude on this computer" steps of Add account (CDXC:Settings 2026-12-12 in overview.rs).
//! SEE-ALSO: server/src/accounts/usage_only/cli_login.rs (`cliLoginStatus`, `cliLoginStart`, `cliLoginCancel`).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_sized_button,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_copy_to_clipboard};
use super::client::AccountsClient;
use super::connect::SignInFor;
use super::connect::{check_mark, notice_box};
use super::data::{AccountsState, provider_label};
use super::editor::DETAIL_INSET;
use super::hub_wizard::step_label;
use super::sign_in_code_box::{
    CodeBox, CodeBoxPhase, SendCode, code_box, forget_code_fields, waiting_line,
};
use super::widgets::{TagTone, account_logo, account_text, status_tag};
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

/// How often the second step asks where the CLI's login stands while it runs.
const POLL: Duration = Duration::from_millis(1500);

/// The Antigravity code box's id (its code field is dropped when the step ends).
const CODE_BOX: &str = "accounts-add-wizard-antigravity";

/// The first step's tiles in order: the agent, the logo it draws, and its tag.
const TILES: [(&str, &str, &str); 6] = [
    ("claude", "claude", "Chats"),
    ("codex", "codex", "Chats"),
    ("cursor", "cursor-cli", "Usage"),
    ("antigravity", "antigravity-cli", "Usage"),
    ("grok", "grok-build", "Usage"),
    ("copilot", "copilot", "Usage"),
];

/// The second step of an agent that keeps one account per computer: where its CLI's sign-in
/// stands (gxserver's `cliLogin`) and what this step started.
pub(crate) struct CliLoginStep {
    provider: &'static str,
    /// gxserver's last answer; `Null` until the first one.
    state: Value,
    /// A read, start or cancel is on its way.
    reading: bool,
    /// This step started the CLI's login (it starts once by itself).
    started: bool,
    /// The page the login printed was opened already.
    opened: Option<String>,
    /// Antigravity's code is on its way.
    sending: bool,
    /// Why the last read, start or code was refused (gxserver's sentence).
    error: Option<String>,
    /// The usage entry's sign-in was started after the CLI was signed in.
    usage_started: bool,
    /// A preview state: nothing is read or started.
    frozen: bool,
    poll: Option<Task<()>>,
}

impl CliLoginStep {
    fn new(provider: &'static str) -> Self {
        Self {
            provider,
            state: Value::Null,
            reading: false,
            started: false,
            opened: None,
            sending: false,
            error: None,
            usage_started: false,
            frozen: false,
            poll: None,
        }
    }

    /// A preview state's step (bin/native_modal_demo): gxserver's answer as last read.
    pub(crate) fn preview(provider: &'static str, state: Value, started: bool) -> Self {
        Self {
            state,
            started,
            usage_started: true,
            frozen: true,
            ..Self::new(provider)
        }
    }

    fn signing_in(&self) -> bool {
        self.state["signingIn"] == true
    }
}

/// A step's frame: its mark, title and place in the wizard, what it says, and its buttons at the
/// bottom right (with `foot` at the left of them).
#[allow(clippy::too_many_arguments)]
fn wizard_frame(
    p: &SettingsPalette,
    id: String,
    mark: AnyElement,
    title: String,
    step: Option<&str>,
    body: Vec<AnyElement>,
    foot: Option<AnyElement>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    v_flex()
        .id(SharedString::from(id))
        .w_full()
        .p(px(DETAIL_INSET))
        .gap(px(12.0))
        .child(
            h_flex()
                .w_full()
                .gap(px(10.0))
                .items_center()
                .child(mark)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(16.0))
                        .line_height(px(22.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(crate::app::window::native_modal_kit::tr_text(title)),
                )
                .children(step.map(|step| step_label(p, step))),
        )
        .children(body)
        .when(foot.is_some() || !buttons.is_empty(), |frame| {
            frame.child(
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .items_center()
                    .child(div().flex_1().min_w_0().children(foot))
                    .child(
                        h_flex()
                            .flex_none()
                            .gap(px(8.0))
                            .items_center()
                            .children(buttons),
                    ),
            )
        })
        .into_any_element()
}

/// A plain sentence of a step.
fn sentence(p: &SettingsPalette, text: String) -> AnyElement {
    div()
        .text_size(px(12.5))
        .line_height(px(18.0))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}

/// A code to type on the agent's page, large, with Copy code beside it.
fn code_row<V: 'static>(
    p: &SettingsPalette,
    id: &str,
    code: String,
    copy: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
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
                .child(code),
        )
        .child(settings_sized_button(
            p,
            SharedString::from(format!("{id}-copy-code")),
            "Copy code",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            copy,
            cx,
        ))
        .into_any_element()
}

impl AccountsTab {
    /// Add account: the wizard's first step, with Claude picked.
    pub(crate) fn open_add_wizard(&mut self, cx: &mut Context<Self>) {
        self.add_wizard_pick = "claude";
        self.select_pane(Pane::AddWizard, cx);
    }

    /// The tiles the first step offers: Claude and Codex while Ghostex may read their sign-ins,
    /// the others on this computer, and Antigravity on a connected one too.
    fn add_wizard_tiles(&self, cx: &gpui::App) -> Vec<(&'static str, &'static str, &'static str)> {
        let chats = self.sign_in_providers(cx);
        let usage = self.offered_usage_providers(cx);
        let adds_grok = !self.sign_ins_denied(cx)
            && (self.client.read(cx).data.as_ref()).is_some_and(|data| data.adds_grok_account());
        TILES
            .into_iter()
            .filter(|(provider, _, _)| {
                chats.contains(provider)
                    || usage.contains(provider)
                    || (*provider == "grok" && adds_grok)
            })
            .map(|(provider, logo, tag)| {
                let chats = provider == "grok" && adds_grok;
                (provider, logo, if chats { "Chats" } else { tag })
            })
            .collect()
    }

    /// Continue: the picked agent's sign-in, or the one that already waits in the browser.
    fn continue_add_wizard(&mut self, data: &AccountsState, cx: &mut Context<Self>) {
        let provider = self.add_wizard_pick;
        if super::data::chat_provider(provider).is_some()
            && self.flow_running(&format!("setup:{provider}:new"))
        {
            self.pane = Some(Pane::Add(provider));
            self.add_wizard_step_two = true;
            cx.notify();
            return;
        }
        self.pick_provider(provider, data, cx);
        // From the empty page's first step too, Back returns to the first step.
        self.add_wizard_step_two = true;
    }

    /// The first step: which agent's account to add.
    pub(crate) fn render_add_wizard_pane(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tiles = self.add_wizard_tiles(cx);
        if !tiles
            .iter()
            .any(|(provider, _, _)| *provider == self.add_wizard_pick)
            && let Some((first, _, _)) = tiles.first()
        {
            self.add_wizard_pick = first;
        }
        let pick = self.add_wizard_pick;
        let mut body = vec![
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.foreground))
                .child(ghostex_i18n::tr("Which account do you want to add?"))
                .into_any_element(),
        ];
        for row in tiles.chunks(3) {
            let mut cells: Vec<AnyElement> = row
                .iter()
                .map(|&(provider, logo, tag)| {
                    self.add_wizard_tile(p, provider, logo, tag, provider == pick, cx)
                })
                .collect();
            while cells.len() < 3 {
                cells.push(div().flex_1().min_w_0().into_any_element());
            }
            body.push(
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .items_stretch()
                    .children(cells)
                    .into_any_element(),
            );
        }
        if tiles.is_empty() {
            body.push(sentence(
                p,
                ghostex_i18n::tr_args(
                    "No account can be added on {computer}.",
                    &[("computer", &self.helper_place(cx))],
                ),
            ));
        }
        // Hubs are a page of Gx Max only.
        let hub = (!self.sign_ins_denied(cx) && !self.store.read(cx).request().air)
            .then(|| hub_line(p, cx));
        let data = data.clone();
        let continue_button = settings_sized_button(
            p,
            "accounts-add-wizard-continue",
            "Continue",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            tiles.is_empty(),
            None,
            move |page: &mut Self, _window, cx| page.continue_add_wizard(&data, cx),
            cx,
        );
        wizard_frame(
            p,
            "accounts-add-wizard-pane".into(),
            settings_icon("modals/settings/users.svg", 20.0, p.foreground).into_any_element(),
            ghostex_i18n::tr("Add an account").to_string(),
            Some("Step 1 of 2"),
            body,
            hub,
            vec![continue_button],
        )
    }

    /// One agent's tile: its logo, name and tag, with the radio dot at the top right.
    fn add_wizard_tile(
        &self,
        p: &SettingsPalette,
        provider: &'static str,
        logo: &str,
        tag: &'static str,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let radio = div()
            .size(px(14.0))
            .rounded_full()
            .when(selected, |dot| {
                dot.border_4().border_color(hsla(p.foreground))
            })
            .when(!selected, |dot| {
                dot.border_1().border_color(hsla(p.foreground_alpha(0.35)))
            });
        v_flex()
            .id(SharedString::from(format!(
                "accounts-add-wizard-{provider}"
            )))
            .relative()
            .flex_1()
            .min_w_0()
            .min_h(px(128.0))
            .px(px(12.0))
            .py(px(16.0))
            .gap(px(8.0))
            .items_center()
            .justify_center()
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .cursor_pointer()
            .when(selected, |card| {
                card.border_color(hsla(p.foreground_alpha(0.35)))
                    .bg(hsla(p.foreground_alpha(0.05)))
            })
            .when(!selected, |card| {
                card.border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.02)))
                    .hover(|card| card.bg(hsla(p.foreground_alpha(0.04))))
            })
            .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                page.add_wizard_pick = provider;
                cx.notify();
            }))
            .child(div().absolute().top(px(10.0)).right(px(10.0)).child(radio))
            .child(
                super::super::agents::logos::agent_logo(logo, 28.0, p)
                    .unwrap_or_else(|| account_logo(p, provider, 28.0)),
            )
            .child(
                div()
                    .max_w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(provider_label(provider)),
            )
            .child(status_tag(p, tag, TagTone::Plain))
            .into_any_element()
    }

    /// Claude's or Codex's second step: installing Claude Swap or Codex Swap when it is missing,
    /// then the browser sign-in that saves another account.
    pub(crate) fn render_add_step(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let installed = data
            .helper(provider)
            .is_some_and(|helper| helper["installed"] == true);
        let installing = self.helpers.tools.iter().any(|tool| {
            tool.provider() == provider && tool.running_action().as_deref() == Some("install")
        });
        let (body, buttons) = if !installed
            && (self.helper_offers_install(provider)
                || installing
                || self.install_then_sign_in.contains(provider))
        {
            self.install_and_sign_in_parts(p, provider, cx)
        } else {
            (
                self.add_step_body(p, provider, data, window, cx),
                Vec::new(),
            )
        };
        wizard_frame(
            p,
            format!("accounts-{provider}-add-pane"),
            account_logo(p, provider, 20.0),
            ghostex_i18n::tr_args(
                "Add a {agent} account",
                &[("agent", &provider_label(provider))],
            ),
            self.add_wizard_step_two.then_some("Step 2 of 2"),
            body,
            None,
            buttons,
        )
    }

    /// The second step of Grok Build, Copilot, Antigravity or Cursor: starts it on its first
    /// render, so every way in (Continue, an entry's Sign in) shows the same step.
    pub(crate) fn start_cli_login_step(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        self.cli_login = Some(CliLoginStep::new(provider));
        self.cli_login_call("cliLoginStatus", true, cx);
    }

    /// Opens the second step for an account that is saved already, to sign it in again.
    pub(crate) fn open_cli_login_step(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        self.select_pane(Pane::AddUsage(provider), cx);
        self.start_cli_login_step(provider, cx);
    }

    /// Media Gen's Sign In: that agent's second step, whose CLI login the page starts by itself.
    pub(crate) fn show_asked_sign_in(&mut self, cx: &mut Context<Self>) {
        let asked = self
            .store
            .update(cx, |store, _| store.request_mut().accounts_sign_in.take());
        let Some(provider) = asked.and_then(|asked| {
            super::data::USAGE_PROVIDERS
                .into_iter()
                .find(|known| *known == asked)
        }) else {
            return;
        };
        self.open_cli_login_step(provider, cx);
    }

    /// Leaving the second step: its state goes; a login it started keeps running in gxserver
    /// until it ends, and shows again when the step is opened again.
    pub(crate) fn leave_cli_login_step(&mut self, _cx: &mut Context<Self>) {
        if self.cli_login.take().is_some() {
            forget_code_fields(self, CODE_BOX);
        }
    }

    fn cli_login_call(&mut self, operation: &'static str, now: bool, cx: &mut Context<Self>) {
        let Some(step) = self.cli_login.as_mut().filter(|step| !step.frozen) else {
            return;
        };
        step.reading = true;
        if operation != "cliLoginStatus" {
            step.error = None;
        }
        // Cancel also ends a login that was running before this step opened: the "signed out" it
        // answers with starts no new one.
        if operation == "cliLoginCancel" {
            step.started = true;
        }
        let provider = step.provider;
        let (this, computer) = (cx.weak_entity(), self.shown_computer(cx));
        AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": operation, "provider": provider, "now": now }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.shown_computer(cx) == computer {
                        page.apply_cli_login(provider, result, cx)
                    }
                });
            },
            cx,
        );
        cx.notify();
    }

    fn apply_cli_login(
        &mut self,
        provider: &'static str,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let there = self.shown_machine_name(cx).is_some();
        let Some(step) = self
            .cli_login
            .as_mut()
            .filter(|step| step.provider == provider)
        else {
            return;
        };
        step.reading = false;
        let mut open = None;
        match result {
            Ok(answer) => {
                let state = answer["cliLogin"].clone();
                // Grok Build opens the browser itself; Copilot's GitHub page and Antigravity's
                // Google page open here, once, when this step started the login.
                // A Switch Google account on another computer is that computer's: one on 15.0.0
                // still sends its page, which never opens here.
                let own = step.started
                    && state["startedFrom"] == "settings"
                    && !(there && state["switching"] == true);
                open = state["url"]
                    .as_str()
                    .filter(|url| url.starts_with("https://"))
                    .filter(|url| {
                        own && state["kind"] != "browser" && step.opened.as_deref() != Some(*url)
                    })
                    .map(str::to_string);
                if let Some(url) = &open {
                    step.opened = Some(url.clone());
                }
                step.state = state;
            }
            Err(error) => {
                step.error = Some(if error.trim().is_empty() {
                    "Ghostex couldn't check the sign-in. Try again.".to_string()
                } else {
                    error
                });
            }
        }
        if let Some(url) = open {
            post_store_message(
                &self.store,
                json!({ "type": "openExternalUrl", "url": url }),
                cx,
            );
        }
        self.ensure_cli_login_poll(cx);
        self.advance_cli_login(cx);
        cx.notify();
    }

    /// What the step does by itself after an answer: the CLI's login when it is signed out, then
    /// the usage entry once it is signed in.
    fn advance_cli_login(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.cli_login.as_mut() else {
            return;
        };
        if step.frozen || step.reading || step.error.is_some() || step.state.is_null() {
            return;
        }
        let state = step.state.clone();
        let provider = step.provider;
        let has_cli = state["cli"].is_string();
        let installed = state["installed"] == true;
        let account = state["accountId"].as_str().map(str::to_string);
        if step.signing_in() || state["needsUpdate"].is_string() {
            return;
        }
        if has_cli && !installed {
            // Copilot's usage needs no CLI; Grok Build's and Antigravity's are read through it.
            if provider != "copilot" {
                return;
            }
        } else if has_cli && state["signedIn"] == false {
            if !step.started && state["failed"] != true {
                step.started = true;
                self.cli_login_call("cliLoginStart", false, cx);
            }
            return;
        }
        // Already added and signed in: the step says so and starts nothing.
        if (account.is_some() && !step.started) || step.usage_started {
            return;
        }
        step.usage_started = true;
        let running = self.usage_sign_in.as_ref().is_some_and(|flow| {
            flow.provider == provider && flow.account_id == account && flow.active()
        });
        if !running {
            self.start_usage_sign_in(provider, account, cx);
        }
    }

    fn ensure_cli_login_poll(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.cli_login.as_mut() else {
            return;
        };
        if step.frozen || !step.signing_in() || step.poll.is_some() {
            return;
        }
        step.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let keep = this
                    .update(cx, |page, cx| {
                        let Some(step) = page.cli_login.as_ref() else {
                            return false;
                        };
                        if !step.signing_in() {
                            return false;
                        }
                        if !step.reading {
                            page.cli_login_call("cliLoginStatus", false, cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
            let _ = this.update(cx, |page, _| {
                if let Some(step) = page.cli_login.as_mut() {
                    step.poll = None;
                }
            });
        }));
    }

    /// Antigravity's code goes to the sign-in it was shown for, once.
    fn send_cli_login_code(&mut self, sign_in_id: String, code: String, cx: &mut Context<Self>) {
        let Some(step) = self.cli_login.as_mut() else {
            return;
        };
        step.sending = true;
        step.error = None;
        let (this, computer) = (cx.weak_entity(), self.shown_computer(cx));
        AccountsClient::call_at(
            &self.client.clone(),
            "/api/agentSignInCode",
            json!({ "agentId": "antigravity", "signInId": sign_in_id, "code": code }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.shown_computer(cx) != computer {
                        return;
                    }
                    if let Some(step) = page.cli_login.as_mut() {
                        step.sending = false;
                        if let Err(error) = result {
                            step.error = Some(error);
                        }
                    }
                    page.cli_login_call("cliLoginStatus", false, cx);
                });
            },
            cx,
        );
        cx.notify();
    }

    /// Try again: the CLI's login again when it is signed out, else a fresh read.
    fn retry_cli_login(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.cli_login.as_mut() else {
            return;
        };
        step.error = None;
        if step.state["installed"] == true && step.state["signedIn"] == false {
            step.started = true;
            self.cli_login_call("cliLoginStart", false, cx);
        } else {
            self.cli_login_call("cliLoginStatus", true, cx);
        }
    }

    /// The second step of Grok Build, Copilot, Antigravity or Cursor.
    pub(crate) fn render_cli_login_step(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .cli_login
            .as_ref()
            .is_none_or(|step| step.provider != provider)
        {
            self.start_cli_login_step(provider, cx);
        }
        let label = provider_label(provider);
        let hide = self.hide_emails(cx);
        let Some(step) = self.cli_login.as_ref() else {
            return div().into_any_element();
        };
        let (state, reading, started, error) = (
            step.state.clone(),
            step.reading,
            step.started,
            step.error.clone(),
        );
        let has_cli = state["cli"].is_string();
        let installed = state["installed"] == true;
        let signed_in = state["signedIn"].as_bool();
        let account_id = state["accountId"].as_str().map(str::to_string);
        let who = state["who"]
            .as_str()
            .filter(|who| !who.trim().is_empty())
            .map(|who| account_text(who, hide));
        let id = format!("accounts-add-wizard-{provider}");
        let mut body: Vec<AnyElement> = vec![sentence(p, self.step_intro(provider, cx))];
        let mut buttons: Vec<AnyElement> = Vec::new();
        let signing_in = state["signingIn"] == true;
        if !signing_in && let Some(error) = error {
            body.push(failure(p, error));
            buttons.push(self.retry_button(p, &id, cx));
        } else if state.is_null() {
            body.push(waiting_line(
                p,
                format!("{id}-checking"),
                ghostex_i18n::tr_args("Checking {label}…", &[("label", &label)]),
                self.here_or_there(
                    &ghostex_i18n::tr_args(
                        "Ghostex is checking whether {label} is signed in on this computer.",
                        &[("label", &label)],
                    ),
                    |name| {
                        ghostex_i18n::tr_args(
                            "Ghostex is checking whether {label} is signed in on {name}.",
                            &[("label", &label), ("name", &name)],
                        )
                    },
                    cx,
                ),
            ));
        } else if has_cli && !installed && provider != "copilot" {
            body.push(notice_box(
                p,
                settings_icon("modals/settings/download.svg", 16.0, p.foreground)
                    .into_any_element(),
                self.here_or_there(
                    &ghostex_i18n::tr_args("{label} isn't installed here", &[("label", &label)]),
                    |name| {
                        ghostex_i18n::tr_args(
                            "{label} isn't installed on {name}",
                            &[("label", &label), ("name", &name)],
                        )
                    },
                    cx,
                ),
                "Install it in Settings > Agents, then check again.".to_string(),
            ));
            buttons.push(settings_sized_button(
                p,
                SharedString::from(format!("{id}-open-agents")),
                "Open Agents",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        store.set_active_tab(SettingsTabId::Agents, cx)
                    });
                },
                cx,
            ));
            buttons.push(self.check_again_button(p, &id, reading, cx));
        } else if let Some(update) = state["needsUpdate"].as_str() {
            body.push(notice_box(
                p,
                settings_icon("modals/settings/download.svg", 16.0, p.foreground)
                    .into_any_element(),
                ghostex_i18n::tr_args("{label} needs an update", &[("label", &label)]),
                update.to_string(),
            ));
            buttons.push(self.check_again_button(p, &id, reading, cx));
        } else if signing_in {
            // An entry that is signed out signs in again; only one without an entry is new.
            let entry = account_id.as_deref().and_then(|id| {
                let data = self.client.read(cx).data.as_ref()?;
                data.accounts().into_iter().find(|entry| entry.id() == id)
            });
            let who = if state["switching"] == true {
                SignInFor::Another
            } else if let Some(entry) = &entry {
                SignInFor::Account(entry)
            } else if account_id.is_some() {
                SignInFor::Another
            } else {
                SignInFor::New
            };
            body.push(self.account_line(p, provider, who, hide, cx));
            body.push(self.render_cli_login_waiting(p, provider, &state, window, cx));
        } else if account_id.is_some() && !started && (!has_cli || signed_in != Some(false)) {
            body.push(notice_box(
                p,
                check_mark(),
                ghostex_i18n::tr_args("{label} is already added", &[("label", &label)]),
                match &who {
                    Some(who) => ghostex_i18n::tr_args(
                        "Signed in as {who}. Its usage shows here and in the sidebar.",
                        &[("who", &who)],
                    ),
                    None => "Its usage shows here and in the sidebar.".to_string(),
                },
            ));
            let view_id = account_id.clone().unwrap_or_default();
            buttons.push(settings_sized_button(
                p,
                SharedString::from(format!("{id}-view")),
                "View account",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.select_pane(Pane::Account(view_id.clone()), cx)
                },
                cx,
            ));
            buttons.push(settings_sized_button(
                p,
                SharedString::from(format!("{id}-done")),
                "Done",
                None,
                None,
                SizedButtonVariant::Primary,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.leave_focused(cx),
                cx,
            ));
        } else if has_cli && installed && signed_in == Some(false) {
            if state["failed"] == true {
                let reason = state["error"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        if state["timedOut"] == true {
                            "The sign-in timed out.".to_string()
                        } else {
                            ghostex_i18n::tr_args("{label} didn't sign in.", &[("label", &label)])
                        }
                    });
                body.push(failure(p, reason));
                buttons.push(self.retry_button(p, &id, cx));
            } else if reading || !started {
                body.push(waiting_line(
                    p,
                    format!("{id}-starting"),
                    "Starting the sign-in\u{2026}",
                    ghostex_i18n::tr_args(
                        "Ghostex is starting {label}'s own sign-in.",
                        &[("label", &label)],
                    ),
                ));
            } else {
                body.push(sentence(
                    p,
                    self.here_or_there(
                        &ghostex_i18n::tr_args(
                            "{label} isn't signed in on this computer.",
                            &[("label", &label)],
                        ),
                        |name| {
                            ghostex_i18n::tr_args(
                                "{label} isn't signed in on {name}.",
                                &[("label", &label), ("name", &name)],
                            )
                        },
                        cx,
                    ),
                ));
                buttons.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{id}-sign-in")),
                    "Sign in",
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.retry_cli_login(cx),
                    cx,
                ));
            }
        } else {
            // agy models is a preliminary check. Show the usage job's progress or
            // error on its own until the receipt confirms which account was added.
            if provider != "antigravity" && has_cli && installed && signed_in == Some(true) {
                body.push(notice_box(
                    p,
                    check_mark(),
                    match &who {
                        Some(who) => ghostex_i18n::tr_args(
                            "{label} is signed in as {who}",
                            &[("label", &label), ("who", &who)],
                        ),
                        None => ghostex_i18n::tr_args("{label} is signed in", &[("label", &label)]),
                    },
                    if provider == "copilot" {
                        "To read Copilot's usage, GitHub asks for one more code.".to_string()
                    } else {
                        "This is the account Ghostex adds.".to_string()
                    },
                ));
            } else if has_cli && !installed {
                body.push(sentence(
                    p,
                    self.here_or_there("The Copilot CLI isn't installed here, so Ghostex signs in only to read Copilot's usage.", |name| ghostex_i18n::tr_args("The Copilot CLI isn't installed on {computer}, so Ghostex signs in only to read Copilot's usage.", &[("computer", name)]), cx),
                ));
            }
            let usage_account = account_id.filter(|_| started);
            body.push(self.render_usage_sign_in(p, provider, usage_account.as_deref(), window, cx));
        }
        wizard_frame(
            p,
            format!("{id}-pane"),
            account_logo(p, provider, 20.0),
            if state["accountId"].is_string() {
                ghostex_i18n::tr_args("Sign in to {label}", &[("label", &label)])
            } else {
                ghostex_i18n::tr_args("Add {label}", &[("label", &label)])
            },
            self.add_wizard_step_two.then_some("Step 2 of 2"),
            body,
            None,
            buttons,
        )
    }

    /// The CLI's login while it runs: the code to type on GitHub (Copilot), the box for the code
    /// Google's page shows (Antigravity), or the browser it opened (Grok Build).
    fn render_cli_login_waiting(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        state: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = provider_label(provider);
        let id = format!("accounts-add-wizard-{provider}");
        let there = self.shown_machine_name(cx);
        // Switch Google account runs on that computer, which finishes or cancels it.
        if there.is_some() && state["switching"] == true {
            return sentence(
                p,
                "Switch Google account is running on the computer. Finish or cancel it there."
                    .to_string(),
            );
        }
        let url = state["url"]
            .as_str()
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string);
        let from_chat = match state["startedFrom"].as_str() {
            Some("chat") => Some("A chat started this sign-in. "),
            Some("setup") => Some("Setup started this sign-in. "),
            _ => None,
        };
        if state["kind"] == "code" {
            let (sending, error) = self
                .cli_login
                .as_ref()
                .map(|step| (step.sending, step.error.clone()))
                .unwrap_or_default();
            let phase = if state["codeSent"] == true {
                CodeBoxPhase::Checking {
                    title: Some("Checking the code\u{2026}".into()),
                    detail: ghostex_i18n::tr_args(
                        "{label} is checking it. This continues when you're signed in.",
                        &[("label", &label)],
                    ),
                }
            } else {
                CodeBoxPhase::Waiting {
                    title: Some(if url.is_none() {
                        "Opening the sign-in page\u{2026}".to_string()
                    } else {
                        "Waiting for the code\u{2026}".to_string()
                    }),
                    detail: match &there {
                        Some(name) => format!(
                            "{}{}",
                            from_chat.unwrap_or_default(),
                            ghostex_i18n::tr_args(
                                "Sign in with Google in the browser that opened here, then paste the code its last page shows. This signs in Antigravity on {computer}.",
                                &[("computer", name)],
                            )
                        ),
                        None => format!(
                            "{}{}",
                            from_chat.map_or_else(String::new, |line| format!(
                                "{} ",
                                ghostex_i18n::tr(line.trim_end())
                            )),
                            ghostex_i18n::tr(
                                "Sign in with Google in the browser that opened, then paste the code its last page shows."
                            )
                        ),
                    },
                    url: url.clone(),
                    sign_in_id: state["signInId"].as_str().map(str::to_string),
                }
            };
            let view = CodeBox {
                id: CODE_BOX.to_string(),
                phase,
                sending,
                error,
                copy_link: true,
            };
            let on_send: SendCode<Self> = Rc::new(|page: &mut Self, sign_in_id, code, cx| {
                page.send_cli_login_code(sign_in_id, code, cx)
            });
            return code_box(
                self,
                p,
                view,
                on_send,
                |page: &mut Self, _window, cx| {
                    forget_code_fields(page, CODE_BOX);
                    page.cli_login_call("cliLoginCancel", false, cx);
                },
                window,
                cx,
            );
        }
        let user_code = state["userCode"]
            .as_str()
            .filter(|code| !code.is_empty())
            .map(str::to_string);
        let mut children: Vec<AnyElement> = Vec::new();
        let (title, detail) = if user_code.is_some() {
            (
                "Waiting for GitHub\u{2026}".to_string(),
                format!(
                    "{}{}",
                    from_chat.map_or_else(String::new, |line| format!(
                        "{} ",
                        ghostex_i18n::tr(line.trim_end())
                    )),
                    ghostex_i18n::tr_args(
                        "Enter this code on the GitHub page that opened to sign in to {label}. This continues when you're done.",
                        &[("label", &label)]
                    )
                ),
            )
        } else if state["kind"] == "deviceCode" {
            (
                "Starting the sign-in\u{2026}".to_string(),
                ghostex_i18n::tr_args(
                    "Ghostex is starting {label}'s own sign-in.",
                    &[("label", &label)],
                ),
            )
        } else {
            (
                "Waiting for you to sign in\u{2026}".to_string(),
                format!(
                    "{}{}",
                    from_chat.map_or_else(String::new, |line| format!(
                        "{} ",
                        ghostex_i18n::tr(line.trim_end())
                    )),
                    ghostex_i18n::tr_args(
                        "Finish signing in to {label} in your browser. This continues when you're done.",
                        &[("label", &label)]
                    )
                ),
            )
        };
        children.push(waiting_line(p, format!("{id}-waiting"), title, detail));
        if let Some(code) = user_code {
            let copy = code.clone();
            children.push(code_row(
                p,
                &id,
                code,
                move |page: &mut Self, _window, cx| {
                    store_copy_to_clipboard(&page.store, copy.clone(), cx)
                },
                cx,
            ));
        }
        let mut actions: Vec<AnyElement> = Vec::new();
        if let Some(url) = url {
            let link = url.clone();
            actions.push(settings_sized_button(
                p,
                SharedString::from(format!("{id}-open")),
                if state["kind"] == "deviceCode" {
                    "Open GitHub again"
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
                SharedString::from(format!("{id}-copy-link")),
                "Copy link",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    store_copy_to_clipboard(&page.store, link.clone(), cx)
                },
                cx,
            ));
        }
        actions.push(settings_sized_button(
            p,
            SharedString::from(format!("{id}-cancel")),
            "Cancel",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.cli_login_call("cliLoginCancel", false, cx),
            cx,
        ));
        children.push(
            h_flex()
                .flex_wrap()
                .gap(px(8.0))
                .children(actions)
                .into_any_element(),
        );
        v_flex()
            .w_full()
            .gap(px(10.0))
            .children(children)
            .into_any_element()
    }

    fn keeps_several_grok(&self, cx: &gpui::App) -> bool {
        let data = &self.client.read(cx).data;
        data.as_ref()
            .is_some_and(|data| data.raw["grokAtLimitChoices"].is_array())
    }

    /// What the second step says first: one account per computer, and what Ghostex shows of it.
    fn step_intro(&self, provider: &str, cx: &gpui::App) -> String {
        match provider {
            "grok" if self.keeps_several_grok(cx) => {
                "This is the account Grok Build is signed in to on this computer. Ghostex shows its plan usage in the sidebar and here. Once it is added, Add account adds more."
            }
            "grok" => {
                "Grok Build works with one account per computer: the one it is signed in to here. Ghostex shows its plan usage in the sidebar and here."
            }
            "copilot" => {
                "Copilot works with one account per computer: the one its CLI is signed in to here. Ghostex shows its usage in the sidebar and here."
            }
            "antigravity" => return self.antigravity_one_account(cx),
            _ => {
                "Ghostex keeps one Cursor account per computer and shows its usage in the sidebar and here."
            }
        }
        .to_string()
    }

    fn retry_button(&self, p: &SettingsPalette, id: &str, cx: &mut Context<Self>) -> AnyElement {
        settings_sized_button(
            p,
            SharedString::from(format!("{id}-retry")),
            "Try again",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.retry_cli_login(cx),
            cx,
        )
    }

    fn check_again_button(
        &self,
        p: &SettingsPalette,
        id: &str,
        reading: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_sized_button(
            p,
            SharedString::from(format!("{id}-check")),
            if reading {
                "Checking\u{2026}"
            } else {
                "Check again"
            },
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            reading,
            None,
            |page: &mut Self, _window, cx| page.cli_login_call("cliLoginStatus", true, cx),
            cx,
        )
    }
}

/// Why the sign-in stopped, in the destructive colour.
fn failure(p: &SettingsPalette, text: String) -> AnyElement {
    div()
        .text_size(px(12.5))
        .line_height(px(17.0))
        .text_color(hsla(p.destructive))
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}

/// The quiet line under the tiles: a hub for many accounts on several computers.
fn hub_line(p: &SettingsPalette, cx: &mut Context<AccountsTab>) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap(px(4.0))
        .items_center()
        .text_size(px(12.5))
        .line_height(px(18.0))
        .text_color(hsla(p.muted))
        .child(
            div()
                .mr(px(2.0))
                .child(settings_icon("modals/settings/server.svg", 14.0, p.muted)),
        )
        .child(ghostex_i18n::tr("Many accounts on several computers?").to_string())
        .child(
            div()
                .id("accounts-add-wizard-hub")
                .cursor_pointer()
                .text_color(hsla(p.foreground))
                .hover(|link| link.underline())
                .on_click(cx.listener(|page, _: &ClickEvent, _window, cx| page.open_hub_wizard(cx)))
                .child(ghostex_i18n::tr("Set up a hub")),
        )
        .child(ghostex_i18n::tr("instead.").to_string())
        .into_any_element()
}
