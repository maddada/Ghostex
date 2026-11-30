//! The Agents panel's sign-in line: whether the chosen agent is installed and signed in, and its own
//! browser sign-in when it is not (gxserver `/api/agentSignIn`, server/src/agent_sign_in.rs).
//!
//! CDXC:Onboarding 2026-11-11 DECISION:
//! User, on the first-run page (step 15), picked "Check install and sign-in during setup": setup checks that the chosen agent is installed and signed in, says so, and offers the sign-in when it is not, so the first message goes through instead of meeting a "Sign in to Claude" card. Agents whose CLI cannot say (anything but Claude Code, Codex and Cursor) only read as installed.
//! SEE-ALSO: server/src/agent_sign_in.rs (the status and login commands), apps/desktop/src/app/onboarding_modal_lifecycle.rs (`AgentSignIn`).
//!
//! CDXC:Onboarding 2026-12-01 DECISION in packages/gx-chat-core/src/questions/sign_in.rs (Q215,
//! "Build it", in the chat card and in first-run setup): an agent whose sign-in page ends on a code
//! (Antigravity, and Claude Code when its printed link is used) gets a box for that code here, in
//! place of Check again. Setup opens Antigravity's page itself, since `agy acp --login` opens no
//! browser. The code stays in the box until Finish sign-in sends it once to `/api/agentSignInCode`.
use super::interact;
use super::model::{default_agent_id, installed_agents};
use super::primitives::*;
use super::stage::*;
use super::{GpuiOnboardingWindow, OnboardingCommand};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    Styled as _, Subscription, Window, div,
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

/// What the panel knows about the chosen agent's sign-in.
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
    /// Setup's own Sign in started this sign-in, so the page it brings opens once.
    pub(crate) started_here: bool,
    pub(crate) opened_url: Option<String>,
}

impl GpuiOnboardingWindow {
    /// The agent the first session starts with: the default when it is installed, else the first
    /// installed one (the radio the panel shows as chosen).
    fn chosen_agent(&self) -> Option<(String, String)> {
        let id = default_agent_id(&self.settings, &self.agents)?;
        installed_agents(&self.agents)
            .into_iter()
            .find(|agent| agent.agent_id == id)
            .map(|agent| (agent.agent_id.clone(), agent.name.clone()))
    }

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

    /// Reads the chosen agent's sign-in once the scan settles, again whenever the choice changes,
    /// and every two seconds while a browser sign-in runs.
    pub(super) fn tick_sign_in(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.agents_loading {
            return;
        }
        let Some((agent_id, _)) = self.chosen_agent() else {
            self.sign_in = SignInState::default();
            return;
        };
        if self.sign_in.agent_id != agent_id {
            let previous = std::mem::take(&mut self.sign_in);
            if previous.signing_in && !previous.agent_id.is_empty() {
                self.send(
                    OnboardingCommand::AgentSignIn {
                        agent_id: previous.agent_id,
                        operation: "cancel",
                    },
                    cx,
                );
            }
            self.sign_in.agent_id = agent_id.clone();
            self.ask_sign_in(agent_id, "status", cx);
            return;
        }
        if !self.sign_in.checking
            && self.sign_in.signing_in
            && self.sign_in.next_poll.is_some_and(|at| now >= at)
        {
            self.sign_in.next_poll = None;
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
        state.next_poll = state.signing_in.then(|| Instant::now() + SIGN_IN_POLL);
        if !state.signing_in {
            state.started_here = false;
            self.sign_in_code.0 = None;
        }
        // `agy acp --login` opens no browser: the page setup's Sign in brought opens once.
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

    fn start_sign_in(&mut self, cx: &mut Context<Self>) {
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

    /// The preview binary presses Sign in.
    #[allow(dead_code)]
    pub(crate) fn preview_start_sign_in(&mut self, cx: &mut Context<Self>) {
        self.start_sign_in(cx);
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

    /// The line under the integration row: what the chosen agent needs before the first message.
    pub(super) fn render_sign_in_line(
        &mut self,
        s: S,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.agents_loading {
            return None;
        }
        let chosen = self.chosen_agent();
        let state = self.sign_in.clone();
        // The box shows while a sign-in that takes a code waits for one, once its page is out.
        let code_box = chosen.is_some()
            && state.signing_in
            && state.takes_code
            && !state.code_sent
            && state.url.is_some()
            && state.sign_in_id.is_some()
            && state.needs_update.is_none();
        let code_row = if code_box {
            Some(self.render_sign_in_code_row(s, window, cx))
        } else {
            self.sign_in_code.0 = None;
            None
        };
        let (lead, text, actions): (AnyElement, String, Vec<AnyElement>) = match chosen {
            None => (
                icon(s, "x", 18.0, 1.6, hex(0xffc46b)).into_any_element(),
                "No agent is installed yet. Install one above, so your first message has an agent to answer it.".to_string(),
                Vec::new(),
            ),
            Some((_, name)) if state.checking && !state.signing_in => (
                spinner(s, 16.0, 1.8, self.opened_at, now).into_any_element(),
                format!("Checking that {name} is signed in…"),
                Vec::new(),
            ),
            // CDXC:AgentProviders 2026-11-27: an Antigravity CLI older than 1.5.1 gets the update
            // instruction a Native chat shows, not a sign-in that would end on the same refusal.
            Some(_) if state.needs_update.is_some() => (
                icon(s, "x", 18.0, 1.6, hex(0xffc46b)).into_any_element(),
                state.needs_update.clone().unwrap_or_default(),
                vec![
                    self.control(
                        s,
                        ghost(s, "sign-in-recheck", "Check again", 14.5, false),
                        "sign-in-recheck",
                        interact::Ring::new(0.0, 0.0),
                        interact::Keys::EnterSpace,
                        cx,
                        |this, _, cx| this.check_sign_in_again(cx),
                    )
                    .into_any_element(),
                ],
            ),
            Some((_, name)) if state.signing_in && state.code_sent => (
                spinner(s, 16.0, 1.8, self.opened_at, now).into_any_element(),
                format!("{name} is checking the code…"),
                vec![self.sign_in_cancel_button(s, cx)],
            ),
            Some((agent_id, name)) if state.signing_in => {
                let mut actions = Vec::new();
                if let Some(url) = state.url.clone().filter(|url| url.starts_with("https://")) {
                    actions.push(
                        self.control(
                            s,
                            ghost(s, "sign-in-page", "Open the sign-in page", 14.5, false),
                            "sign-in-page",
                            interact::Ring::new(0.0, 0.0),
                            interact::Keys::EnterSpace,
                            cx,
                            move |this, _, cx| {
                                this.send(OnboardingCommand::OpenExternalUrl(url.clone()), cx)
                            },
                        )
                        .into_any_element(),
                    );
                }
                actions.push(self.sign_in_cancel_button(s, cx));
                let text = if !state.takes_code {
                    format!("Finish signing in to {name} in the browser that opened.")
                } else if agent_id.starts_with("antigravity") {
                    format!("Sign in to {name} in your browser, then paste the code its last page shows.")
                } else {
                    format!("Finish signing in to {name} in your browser. If its last page shows a code, paste it below.")
                };
                (
                    spinner(s, 16.0, 1.8, self.opened_at, now).into_any_element(),
                    text,
                    actions,
                )
            }
            Some((_, name)) if state.signed_in == Some(false) => (
                icon(s, "lock", 18.0, 1.6, hex(0xffc46b)).into_any_element(),
                if state.code_refused {
                    format!("That code didn't work, so {name} is still signed out. Try again, and paste the code from the new page.")
                } else if let Some(error) = state.sign_in_error.clone() {
                    error
                } else if state.failed {
                    format!("The sign-in to {name} didn't finish. Try again, so your first message goes through.")
                } else {
                    format!("{name} isn't signed in yet. Sign in now, so your first message goes through.")
                },
                vec![
                    self.control(
                        s,
                        cta(
                            s,
                            "sign-in-start",
                            if state.failed || state.code_refused || state.sign_in_error.is_some() {
                                "Try again"
                            } else {
                                "Sign in"
                            },
                            true,
                            false,
                            false,
                            CtaSize::Small,
                        ),
                        "sign-in-start",
                        interact::Ring::new(10.0, 1.0),
                        interact::Keys::EnterSpace,
                        cx,
                        |this, _, cx| this.start_sign_in(cx),
                    )
                    .into_any_element(),
                ],
            ),
            Some((_, name)) if state.signed_in == Some(true) => (
                icon(s, "checkCircle", 18.0, 1.6, hex(0x3be3a2)).into_any_element(),
                format!("{name} is installed and signed in."),
                Vec::new(),
            ),
            // The CLI cannot say whether it is signed in, or it was not read yet.
            Some((_, name)) if state.read => (
                icon(s, "checkCircle", 18.0, 1.6, hex(0x3be3a2)).into_any_element(),
                format!("{name} is installed."),
                Vec::new(),
            ),
            Some(_) => return None,
        };
        let line = div()
            .flex()
            .items_center()
            .gap(s.px(16.0))
            .child(div().flex_none().child(lead))
            .child(
                sans(s, 14.5, 400.0, hex(0xdfe4ee))
                    .flex_1()
                    .min_w_0()
                    .line_height(s.px(14.5 * 1.4))
                    .child(text),
            )
            .when(!actions.is_empty(), |this| {
                this.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(s.px(10.0))
                        .children(actions),
                )
            });
        Some(
            glass(s)
                .absolute()
                .left(s.px(48.0))
                .top(s.px(660.0))
                .w(s.px(706.0))
                .min_h(s.px(64.0))
                .flex()
                .flex_col()
                .justify_center()
                .gap(s.px(10.0))
                .py(s.px(10.0))
                .pl(s.px(22.0))
                .pr(s.px(14.0))
                .child(line)
                .children(code_row)
                .into_any_element(),
        )
    }

    fn sign_in_cancel_button(&self, s: S, cx: &mut Context<Self>) -> AnyElement {
        self.control(
            s,
            ghost(s, "sign-in-cancel", "Cancel", 14.5, false),
            "sign-in-cancel",
            interact::Ring::new(0.0, 0.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| this.cancel_sign_in(cx),
        )
        .into_any_element()
    }

    /// The code box with Finish sign-in, under the waiting line, and gxserver's refusal of the
    /// last code under it.
    fn render_sign_in_code_row(
        &mut self,
        s: S,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.sign_in_code_input(window, cx);
        let sending = self.sign_in.code_sending;
        let empty = input.read(cx).value().trim().is_empty();
        let disabled = sending || empty;
        let finish = cta(
            s,
            "sign-in-code-finish",
            if sending {
                "Checking…"
            } else {
                "Finish sign-in"
            },
            true,
            false,
            disabled,
            CtaSize::Small,
        );
        let finish = if disabled {
            finish.into_any_element()
        } else {
            self.control(
                s,
                finish,
                "sign-in-code-finish",
                interact::Ring::new(10.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                |this, window, cx| this.send_sign_in_code(window, cx),
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(s.px(6.0))
            // In line with the text above, past the spinner.
            .pl(s.px(34.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(s.px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(s.px(38.0))
                            .flex()
                            .items_center()
                            .px(s.px(12.0))
                            .rounded(s.px(10.0))
                            .border_1()
                            .border_color(white(0.14))
                            .bg(white(0.06))
                            .child(
                                Input::new(&input)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .disabled(sending)
                                    .w_full()
                                    .p_0()
                                    .text_size(s.px(14.0))
                                    .text_color(hex(0xeef1f7))
                                    .placeholder_color(white(0.4))
                                    .caret_color(gpui::white()),
                            ),
                    )
                    .child(finish),
            )
            .when_some(self.sign_in.code_error.clone(), |this, error| {
                this.child(sans(s, 13.0, 400.0, hex(0xffc46b)).child(error))
            })
            .into_any_element()
    }
}
