//! Screen 2, Sign in: whether each picked agent is signed in, one after the other, and its own
//! browser sign-in when it is not (gxserver `/api/agentSignIn`, server/src/agent_sign_in.rs).
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "Screen 2, sign in: sign in to the picked agent automatically (start its login for them)." The screen reads the agent's sign-in, and when it says signed out, starts the agent's own login once by itself (its browser page opens); Try again and Skip for now stay. Supersedes the 2026-11-11 decision's Sign in button as the only way to start it ("Check install and sign-in during setup" still holds: setup checks and says so).
//! SEE-ALSO: server/src/agent_sign_in.rs (the status and login commands), apps/desktop/src/app/onboarding_modal_lifecycle.rs (`AgentSignIn`).
//!
//! CDXC:Onboarding 2026-12-01 DECISION in packages/gx-chat-core/src/questions/sign_in.rs (Q215,
//! "Build it", in the chat card and in first-run setup): an agent whose sign-in page ends on a code
//! (Antigravity, and Claude Code when its printed link is used) gets a box for that code here.
//! Setup opens Antigravity's page itself, since `agy acp --login` opens no browser. The code stays
//! in the box until Finish sign-in sends it once to `/api/agentSignInCode`.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    MODAL_UI_FONT, ModalButtonTone, bind_press, hsla, modal_panel,
};
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::Value;
use std::time::{Duration, Instant};

/// The longest paste the box takes. A pasted page address can be longer than the code gxserver
/// takes out of it (`agent_sign_in::CODE_LIMIT`), and gxserver says when a code is too long.
const CODE_LIMIT: usize = 8192;

/// A pasted sign-in code on its way to gxserver. Its `Debug` never prints it.
#[derive(Clone)]
pub(crate) struct SignInCode(String);

impl SignInCode {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SignInCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignInCode(…)")
    }
}

/// The code box: made while a sign-in that takes a code waits for it, dropped when it ends.
#[derive(Default)]
pub(crate) struct SignInCodeField(Option<(Entity<InputState>, Subscription)>);

/// How often a sign-in in the browser is asked about while it runs. gxserver answers these from
/// its last reading for Antigravity, whose status read asks Google (`agy models`): it runs agy
/// only once the login exits, on Check again, and from its own watcher, which backs off to every
/// 30 s (server/src/agent_sign_in.rs `reading`).
const SIGN_IN_POLL: Duration = Duration::from_secs(2);

/// What the screen knows about the picked agent's sign-in.
#[derive(Clone, Debug, Default)]
pub(crate) struct SignInState {
    pub(crate) agent_id: String,
    /// A status read is on its way.
    pub(crate) checking: bool,
    /// `None` until read, or when the CLI cannot say.
    pub(crate) signed_in: Option<bool>,
    pub(crate) read: bool,
    pub(crate) signing_in: bool,
    pub(crate) url: Option<String>,
    pub(crate) failed: bool,
    /// The CLI is too old for Ghostex: what to update it to (gxserver's `needsUpdate`, an
    /// Antigravity CLI older than 1.5.1). Shown instead of a sign-in.
    pub(crate) needs_update: Option<String>,
    pub(crate) next_poll: Option<Instant>,
    /// The agent's sign-in page ends on a code to paste back (gxserver's `takesCode`).
    pub(crate) takes_code: bool,
    /// The running sign-in, which its code is for (gxserver's `signInId`).
    pub(crate) sign_in_id: Option<String>,
    /// A code was sent and the agent is checking it.
    pub(crate) code_sent: bool,
    /// The last sign-in ended because its code was refused.
    pub(crate) code_refused: bool,
    /// Why the last sign-in ended after its code, in gxserver's fixed words (`signInError`).
    pub(crate) sign_in_error: Option<String>,
    /// A code is on its way to gxserver.
    pub(crate) code_sending: bool,
    /// Why gxserver refused the last code before the agent saw it.
    pub(crate) code_error: Option<String>,
    /// Setup's own sign-in started this one, so the page it brings opens once.
    pub(crate) started_here: bool,
    pub(crate) opened_url: Option<String>,
    /// The login was started by itself once on this screen; only Try again starts another.
    pub(crate) auto_started: bool,
}

impl SignInState {
    /// When a sign-in running in the browser is asked about again.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.next_poll.filter(|_| self.signing_in && !self.checking)
    }
}

impl GpuiOnboardingWindow {
    fn ask_sign_in(&mut self, agent_id: String, operation: &'static str, cx: &mut Context<Self>) {
        self.sign_in.checking = true;
        self.send(
            OnboardingCommand::AgentSignIn {
                agent_id,
                operation,
            },
            cx,
        );
    }

    /// The picked agents Sign in walks through, in pick order: all but those whose setup was
    /// skipped.
    pub(super) fn sign_in_agents(&self) -> Vec<&str> {
        self.picked
            .iter()
            .filter(|agent_id| !self.setup.skipped.contains(agent_id))
            .map(String::as_str)
            .collect()
    }

    /// Next or Skip for now: the next picked agent's sign-in, or how agents ask after the last.
    pub(super) fn sign_in_next(&mut self, cx: &mut Context<Self>) {
        if self.sign_in_index + 1 < self.sign_in_agents().len() {
            self.leave_sign_in(cx);
            self.sign_in_index += 1;
            self.checkpoint();
            self.enter_sign_in(cx);
            cx.notify();
        } else {
            self.go(self.after_agents(), cx);
        }
    }

    /// The screen opens: read the sign-in of the picked agent it shows (a new agent starts over).
    pub(super) fn enter_sign_in(&mut self, cx: &mut Context<Self>) {
        let agents = self.sign_in_agents();
        let Some(agent_id) = agents
            .get(self.sign_in_index.min(agents.len().saturating_sub(1)))
            .map(|agent_id| agent_id.to_string())
        else {
            return;
        };
        if self.sign_in.agent_id != agent_id {
            self.sign_in = SignInState {
                agent_id: agent_id.clone(),
                ..Default::default()
            };
            self.sign_in_code.0 = None;
        }
        if !self.sign_in.signing_in {
            self.ask_sign_in(agent_id, "status", cx);
        }
    }

    /// The screen closes: a login still running in the browser is cancelled.
    pub(super) fn leave_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.sign_in.signing_in && self.sign_in.signed_in != Some(true) {
            self.cancel_sign_in(cx);
        }
    }

    /// Asks again every two seconds while a browser sign-in runs.
    pub(super) fn tick_sign_in(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.sign_in.due().is_some_and(|at| now >= at) {
            self.sign_in.next_poll = None;
            let agent_id = self.sign_in.agent_id.clone();
            self.ask_sign_in(agent_id, "status", cx);
        }
    }

    /// An `/api/agentSignIn` answer (or `None` when gxserver could not be asked).
    pub(crate) fn receive_agent_sign_in(
        &mut self,
        agent_id: &str,
        answer: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        if self.sign_in.agent_id != agent_id {
            return;
        }
        let state = &mut self.sign_in;
        state.checking = false;
        state.read = true;
        match answer {
            Some(answer) => {
                state.signed_in = answer.get("signedIn").and_then(Value::as_bool);
                state.signing_in = answer.get("signingIn").and_then(Value::as_bool) == Some(true);
                state.url = answer
                    .get("signInUrl")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if answer.get("signInFailed").and_then(Value::as_bool) == Some(true) {
                    state.failed = true;
                }
                if state.signed_in == Some(true) {
                    state.failed = false;
                }
                state.needs_update = answer
                    .get("needsUpdate")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let flag = |key: &str| answer.get(key).and_then(Value::as_bool) == Some(true);
                let word = |key: &str| answer.get(key).and_then(Value::as_str).map(str::to_string);
                state.takes_code = flag("takesCode");
                state.code_sent = flag("codeSent");
                state.code_refused = flag("codeRefused");
                state.sign_in_error = word("signInError");
                let sign_in_id = word("signInId");
                // A new sign-in: the box and its refusal were for the one before.
                if sign_in_id != state.sign_in_id {
                    state.sign_in_id = sign_in_id;
                    state.code_error = None;
                    self.sign_in_code.0 = None;
                }
            }
            None => {
                state.signed_in = None;
                state.signing_in = false;
                state.needs_update = None;
            }
        }
        let state = &mut self.sign_in;
        state.next_poll = state.signing_in.then(|| Instant::now() + SIGN_IN_POLL);
        if !state.signing_in {
            state.started_here = false;
            self.sign_in_code.0 = None;
        }
        // `agy acp --login` opens no browser: the page setup's sign-in brought opens once.
        let state = &self.sign_in;
        let open = (state.started_here
            && state.signing_in
            && !state.code_sent
            && state.agent_id.starts_with("antigravity"))
        .then(|| state.url.clone())
        .flatten()
        .filter(|url| url.starts_with("https://") && state.opened_url.as_ref() != Some(url));
        if let Some(url) = open {
            self.sign_in.opened_url = Some(url.clone());
            self.send(OnboardingCommand::OpenExternalUrl(url), cx);
        }
        // Signed out, on this screen: the login starts by itself, once.
        let state = &self.sign_in;
        if self.screen == Screen::SignIn
            && state.signed_in == Some(false)
            && !state.signing_in
            && !state.auto_started
            && !state.failed
            && !state.code_refused
            && state.sign_in_error.is_none()
            && state.needs_update.is_none()
        {
            self.sign_in.auto_started = true;
            self.start_sign_in(cx);
        }
        if self.sign_in.signed_in == Some(true) {
            self.air_signed_in(cx);
        }
        cx.notify();
    }

    /// The answer to Finish sign-in: gxserver's reading after the code went in, or why it was
    /// refused before the agent saw it.
    pub(crate) fn receive_agent_sign_in_code(
        &mut self,
        agent_id: &str,
        answer: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if self.sign_in.agent_id != agent_id {
            return;
        }
        self.sign_in.code_sending = false;
        match answer {
            Ok(status) => {
                self.sign_in.code_error = None;
                self.receive_agent_sign_in(agent_id, Some(status), cx);
            }
            Err(message) => {
                self.sign_in.code_error = Some(message);
                cx.notify();
            }
        }
    }

    pub(super) fn start_sign_in(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.sign_in.agent_id.clone();
        if agent_id.is_empty() {
            return;
        }
        self.sign_in.failed = false;
        self.sign_in.code_refused = false;
        self.sign_in.sign_in_error = None;
        self.sign_in.code_error = None;
        self.sign_in.signing_in = true;
        self.sign_in.started_here = true;
        self.ask_sign_in(agent_id, "start", cx);
        cx.notify();
    }

    /// Whether the code box holds the keyboard.
    pub(super) fn sign_in_code_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.sign_in_code
            .0
            .as_ref()
            .is_some_and(|(input, _)| input.focus_handle(cx).is_focused(window))
    }

    /// The code box, made the first time a waiting sign-in that takes a code draws it.
    fn sign_in_code_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, _)) = &self.sign_in_code.0 {
            return input.clone();
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|value, _| value.len() <= CODE_LIMIT && !value.contains('\n'))
                .placeholder("Paste the code")
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.send_sign_in_code(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.sign_in_code.0 = Some((input.clone(), subscription));
        input
    }

    /// Finish sign-in: the code goes to gxserver once and leaves the box.
    fn send_sign_in_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.sign_in;
        if state.agent_id.is_empty() || state.code_sending || state.code_sent {
            return;
        }
        let Some(sign_in_id) = state.sign_in_id.clone() else {
            return;
        };
        let Some((input, _)) = &self.sign_in_code.0 else {
            return;
        };
        let input = input.clone();
        let code = input.read(cx).value().trim().to_string();
        if code.is_empty() {
            return;
        }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.sign_in.code_sending = true;
        self.sign_in.code_error = None;
        self.send(
            OnboardingCommand::AgentSignInCode {
                agent_id: self.sign_in.agent_id.clone(),
                sign_in_id,
                code: SignInCode(code),
            },
            cx,
        );
        cx.notify();
    }

    /// Check again: gxserver reads the CLI now instead of answering from its last reading.
    fn check_sign_in_again(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.sign_in.agent_id.clone();
        if !agent_id.is_empty() {
            self.ask_sign_in(agent_id, "check", cx);
            cx.notify();
        }
    }

    fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.sign_in.agent_id.clone();
        self.sign_in.signing_in = false;
        self.sign_in.started_here = false;
        self.sign_in.next_poll = None;
        self.ask_sign_in(agent_id, "cancel", cx);
        cx.notify();
    }

    /// Next goes on: signed in, or the agent can't say (or needs an update the chat explains).
    pub(super) fn sign_in_ready(&self) -> bool {
        let state = &self.sign_in;
        state.signed_in == Some(true)
            || (state.read
                && !state.checking
                && !state.signing_in
                && (state.signed_in.is_none() || state.needs_update.is_some()))
    }

    /// What the screen shows: a mark, one line, and the actions beside it.
    pub(super) fn sign_in_status(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> (ui::Mark, String, Option<String>, Vec<AnyElement>) {
        let p = self.palette;
        let state = self.sign_in.clone();
        if state.signed_in == Some(true) {
            return (ui::Mark::Done, "You're signed in".into(), None, Vec::new());
        }
        if !state.read || (state.checking && !state.signing_in) {
            return (
                ui::Mark::Busy,
                "Checking your sign-in…".into(),
                None,
                Vec::new(),
            );
        }
        // CDXC:AgentProviders 2026-11-27: an Antigravity CLI older than 1.5.1 gets the update
        // instruction a Native chat shows, not a sign-in that would end on the same refusal.
        if let Some(update) = state.needs_update.clone() {
            return (
                ui::Mark::Warning,
                update,
                None,
                vec![ui::link_button(
                    &p,
                    "onboarding-sign-in-recheck",
                    "Check again",
                    bind_press(cx, |this: &mut Self, _, cx| this.check_sign_in_again(cx)),
                )],
            );
        }
        if state.signing_in && state.code_sent {
            return (
                ui::Mark::Busy,
                format!("{name} is checking the code…"),
                None,
                vec![self.cancel_link(cx)],
            );
        }
        if state.signing_in {
            let mut actions = Vec::new();
            if let Some(url) = state.url.clone().filter(|url| url.starts_with("https://")) {
                actions.push(ui::link_button(
                    &p,
                    "onboarding-sign-in-page",
                    "Open the page again",
                    bind_press(cx, move |this: &mut Self, _, cx| {
                        this.send(OnboardingCommand::OpenExternalUrl(url.clone()), cx)
                    }),
                ));
            }
            actions.push(self.cancel_link(cx));
            let (line, info) = if state.takes_code {
                (
                    "Sign in in your browser, then paste the code it shows".to_string(),
                    Some(
                        "The last page of the sign-in shows a code. Paste it below and press Finish sign-in."
                            .to_string(),
                    ),
                )
            } else {
                (
                    "Finish signing in in your browser".to_string(),
                    Some(format!(
                        "{name}'s sign-in page opened in your browser. This screen moves on by itself once you're signed in."
                    )),
                )
            };
            return (ui::Mark::Busy, line, info, actions);
        }
        if state.signed_in == Some(false) {
            let line = if state.code_refused {
                "That code didn't work".to_string()
            } else if let Some(error) = state.sign_in_error.clone() {
                error
            } else if state.failed {
                "The sign-in didn't finish".to_string()
            } else {
                format!("{name} isn't signed in yet")
            };
            return (
                ui::Mark::Warning,
                line,
                Some(format!(
                    "Your first message needs {name} to be signed in. You can also sign in later from the chat."
                )),
                Vec::new(),
            );
        }
        // CDXC:Onboarding 2026-12-12 WHY: Pi can be installed without reporting
        // sign-in status. Continue is available in either case, even after a
        // restart while the installation scan is still pending.
        let installed = self
            .agent(&state.agent_id)
            .is_some_and(|agent| agent.installed);
        let line = if installed {
            "Installed. Ghostex can't verify sign-in."
        } else {
            "Ghostex can't verify sign-in."
        };
        (ui::Mark::Info, line.into(), None, Vec::new())
    }

    /// The box shows while a sign-in that takes a code waits for one, once its page is out.
    pub(super) fn sign_in_takes_code_now(&mut self) -> bool {
        let state = &self.sign_in;
        let takes = state.signing_in
            && state.takes_code
            && !state.code_sent
            && state.url.is_some()
            && state.sign_in_id.is_some()
            && state.needs_update.is_none();
        if !takes {
            self.sign_in_code.0 = None;
        }
        takes
    }

    fn cancel_link(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::link_button(
            &self.palette,
            "onboarding-sign-in-cancel",
            "Cancel",
            bind_press(cx, |this: &mut Self, _, cx| this.cancel_sign_in(cx)),
        )
    }

    pub(super) fn render_sign_in(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let agent = self.face(&self.sign_in.agent_id);
        let count = self.sign_in_agents().len();
        let (mark, line, info, actions) = self.sign_in_status(&agent.name, cx);
        let unverified = matches!(mark, ui::Mark::Info);
        let state = self.sign_in.clone();
        let code_row = self
            .sign_in_takes_code_now()
            .then(|| self.render_sign_in_code_row(window, cx));
        let panel = modal_panel(&p)
            .group("onboarding-sign-in-panel")
            .px(px(20.0))
            .py(px(18.0))
            .gap(px(14.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(ui::logo_tile(&agent, 44.0, &p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(15.0))
                            .line_height(px(22.0))
                            .child(ui::status_mark(&p, mark, 17.0))
                            .child(div().min_w_0().child(tr_text(line)))
                            .children(info.map(|info| {
                                ui::info_icon(
                                    &p,
                                    "onboarding-sign-in-info",
                                    "onboarding-sign-in-panel",
                                    info,
                                )
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .children(actions),
                    ),
            )
            .children(code_row);
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title(if unverified && count > 1 {
                format!("{} ({}/{count})", agent.name, self.sign_in_index + 1)
            } else if unverified {
                agent.name.clone()
            } else {
                format!("Sign in to {}", agent.name)
            }))
            .child(
                ui::subtitle(
                    &p,
                    if unverified {
                        "Continue setup. Sign in from chat if asked.".to_string()
                    } else if count > 1 {
                        format!(
                            "Agent {} of {count}, so your first message goes through.",
                            self.sign_in_index + 1
                        )
                    } else {
                        "So your first message goes through.".to_string()
                    },
                )
                .mt(px(6.0)),
            )
            .child(div().mt(px(28.0)).w_full().child(panel))
            .children(self.render_accounts_row(cx))
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-sign-in-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let signed_out = state.read
            && !state.checking
            && !state.signing_in
            && state.signed_in == Some(false)
            && state.needs_update.is_none();
        let mut right = Vec::new();
        if self.sign_in_ready() {
            right.push(ui::continue_button(
                &p,
                "onboarding-sign-in-next",
                "Continue",
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.sign_in_next(cx)),
            ));
        } else {
            right.push(ui::big_button(
                &p,
                "onboarding-sign-in-skip",
                "Skip for now",
                ModalButtonTone::Neutral,
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.sign_in_next(cx)),
            ));
            if signed_out {
                right.push(ui::big_button(
                    &p,
                    "onboarding-sign-in-start",
                    if state.failed || state.code_refused || state.sign_in_error.is_some() {
                        "Try again"
                    } else {
                        "Sign in"
                    },
                    ModalButtonTone::Primary,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| this.start_sign_in(cx)),
                ));
            }
        }
        (body, footer_row(Some(back), right))
    }

    /// The code box with Finish sign-in, and gxserver's refusal of the last code under it.
    /// Signed in to Claude Code or Codex: more accounts can be added now or later.
    fn render_accounts_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let about = match self.sign_in.agent_id.as_str() {
            "claude" => {
                "Use as many Claude accounts as you want, and switch between them any time."
            }
            "codex" => "Use as many Codex accounts as you want, and switch between them any time.",
            _ => return None,
        };
        if self.sign_in.signed_in != Some(true) {
            return None;
        }
        let p = self.palette;
        Some(
            div()
                .mt(px(14.0))
                .w_full()
                .px(px(20.0))
                .py(px(14.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.panel))
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text(about)),
                )
                .child(ui::big_button(
                    &p,
                    "onboarding-sign-in-accounts",
                    "Add account…",
                    ModalButtonTone::Neutral,
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| {
                        this.send(OnboardingCommand::OpenAccounts, cx)
                    }),
                ))
                .into_any_element(),
        )
    }

    pub(super) fn render_sign_in_code_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let input = self.sign_in_code_input(window, cx);
        let sending = self.sign_in.code_sending;
        let empty = input.read(cx).value().trim().is_empty();
        let finish = ui::big_button(
            &p,
            "onboarding-sign-in-code-finish",
            if sending {
                "Checking…"
            } else {
                "Finish sign-in"
            },
            ModalButtonTone::Primary,
            sending,
            empty,
            bind_press(cx, |this: &mut Self, window, cx| {
                this.send_sign_in_code(window, cx)
            }),
        );
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(ui::BUTTON_HEIGHT))
                            .flex()
                            .items_center()
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .bg(hsla(p.raised))
                            .font_family(MODAL_UI_FONT)
                            .child(
                                Input::new(&input)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .disabled(sending)
                                    .w_full()
                                    .p_0()
                                    .text_size(px(14.0))
                                    .text_color(hsla(p.foreground))
                                    .placeholder_color(hsla(p.muted)),
                            ),
                    )
                    .child(finish),
            )
            .when_some(self.sign_in.code_error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.destructive))
                        .child(crate::app::screenshot_mode::masked_string(error)),
                )
            })
            .into_any_element()
    }
}
