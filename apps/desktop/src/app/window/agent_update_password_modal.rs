//! The password popup of an agent CLI update that needs sudo: why it asks, one masked field, how
//! the update goes, and how to stop needing the password. gxserver on the agent's computer runs the
//! update; this dialog only hands it the password, once.
//!
//! CDXC:Updates 2026-12-22 DECISION: User: "instead of showing this terminal when I update … we just
//! show a small pop up saying that the sudo is needed and the sudo password will be directly passed
//! to the terminal on the linux machine … Also we should mention how to not need to use sudo, even
//! if [it's a] link to an article." The full decision is in server/src/agent_cli/password_prompt.rs.
//!
//! CDXC:Updates 2026-12-22 WHY: the typed password lives only in this dialog's own masked field and is
//! emptied the moment it is sent; it is never put in a message to the main window, a toast or the
//! client storage. The dialog stays open on a click away, so a password can be pasted from another
//! app's window.
//! SEE-ALSO: apps/desktop/src/app/agent_update_password_modal_lifecycle.rs (open, and the terminal it
//! falls back to), apps/mobile/app/src/components/machines/AgentUpdatePasswordSheet.tsx (the phone).
use super::native_modal_kit::*;
use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{Enter, Escape, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

pub(crate) const AGENT_UPDATE_PASSWORD_MODAL_WIDTH: f32 = 440.0;
pub(crate) const AGENT_UPDATE_PASSWORD_MODAL_INITIAL_HEIGHT: f32 = 230.0;

const ICON_DONE: &str = "modals/settings/circle-check.svg";
const ENDPOINT: &str = "/api/agentCliMaintenance";
const POLL: Duration = Duration::from_millis(600);
/// How many reads in a row may get no answer (a dropped link, gxserver restarting) before the
/// dialog says it lost touch with the update.
const LOST_READS: u32 = 100;
const DETAILS_HEIGHT: f32 = 150.0;

/// What the dialog tells its host.
pub(crate) enum AgentUpdatePasswordCommand {
    /// The password was accepted and these agents are being updated.
    Updating(Vec<String>),
    /// The update ended while the dialog was open, which shows the result itself.
    Ended,
    /// This computer's Ghostex or sudo can't take the password from here.
    OpenTerminal,
    /// The dialog is gone; `running` names the agents whose update goes on without it.
    Closed { running: Vec<String> },
}

pub(crate) type AgentUpdatePasswordHost = Rc<dyn Fn(AgentUpdatePasswordCommand, &mut App)>;

pub(crate) struct AgentUpdatePasswordConfig {
    pub(crate) agent_ids: Vec<String>,
    /// The gxserver of the agents' computer: `None` for this one.
    pub(crate) remote: Option<GpuiRemoteGxserverRequestTarget>,
    pub(crate) palette: ModalPalette,
}

#[derive(Clone, PartialEq)]
enum Step {
    /// Reading what the update needs.
    Opening,
    /// The field; the error under it when the last password was wrong.
    Ask(Option<String>),
    /// Sent: `true` once the package manager runs.
    Running(bool),
    Done(String),
    /// `true` when Try again can help (the update itself failed, not the reading of it).
    Failed(String, bool),
}

/// What gxserver said about the update (`passwordPromptOpen`).
#[derive(Default)]
struct Offer {
    run: String,
    title: String,
    reason: String,
    computer: String,
    agent_ids: Vec<String>,
    skip_text: String,
    skip_links: Vec<(String, String)>,
}

pub(crate) struct GpuiAgentUpdatePasswordModalWindow {
    host: AgentUpdatePasswordHost,
    palette: ModalPalette,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    offer: Offer,
    step: Step,
    input: Entity<InputState>,
    has_text: bool,
    output: String,
    details_open: bool,
    skip_open: bool,
    details_scroll: ScrollHandle,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// A gxserver from before the popup: it knows no such action and asks for an agent id first.
fn too_old_for_popup(message: &str) -> bool {
    matches!(message, "Missing agent id." | "Unknown CLI action.")
}

impl GpuiAgentUpdatePasswordModalWindow {
    pub(crate) fn new(
        config: AgentUpdatePasswordConfig,
        host: AgentUpdatePasswordHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let mut subscriptions = vec![cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.has_text = !input.read(cx).value().is_empty();
                    if this.has_text && matches!(this.step, Step::Ask(Some(_))) {
                        this.step = Step::Ask(None);
                    }
                    cx.notify();
                }
            },
        )];
        subscriptions.push(cx.observe_window_activation(window, Self::keep_keyboard));
        input.update(cx, |input, cx| input.focus(window, cx));
        let this = Self {
            host,
            palette: config.palette,
            remote: config.remote,
            offer: Offer::default(),
            step: Step::Opening,
            input,
            has_text: false,
            output: String::new(),
            details_open: false,
            skip_open: false,
            details_scroll: ScrollHandle::new(),
            fit: ModalFit::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.read_offer(config.agent_ids, window, cx);
        this
    }

    fn read_offer(&self, agent_ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let remote = self.remote.clone();
        cx.spawn_in(window, async move |this, cx| {
            let params = json!({ "action": "passwordPromptOpen", "agentIds": agent_ids });
            let answer = gx_rpc(remote, ENDPOINT, params).await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(answer) if answer["terminal"] == true => this.open_terminal(window, cx),
                Ok(answer) => {
                    this.offer = Offer {
                        run: text(&answer, "run"),
                        title: text(&answer, "title"),
                        reason: text(&answer, "reason"),
                        computer: text(&answer, "computer"),
                        agent_ids: list(&answer["agents"], |agent| text(agent, "id")),
                        skip_text: text(&answer["skip"], "text"),
                        skip_links: list(&answer["skip"]["links"], |link| {
                            (text(link, "label"), text(link, "url"))
                        }),
                    };
                    let placeholder = format!("Password on {}", this.offer.computer);
                    this.input.update(cx, |input, cx| {
                        input.set_placeholder(placeholder, window, cx)
                    });
                    if answer["tryWithout"] == true {
                        // One of this user's sudo rules needs no password, maybe this one.
                        this.submit(None, window, cx);
                    } else {
                        this.show(Step::Ask(None), window, cx);
                    }
                }
                Err(error) if too_old_for_popup(&error.message) => this.open_terminal(window, cx),
                Err(error) => this.show(Step::Failed(error.message, false), window, cx),
            });
        })
        .detach();
    }

    /// Moves to `step` and fits the window to it; the field takes the keyboard when it shows.
    fn show(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        self.fit.refit();
        if matches!(self.step, Step::Ask(_)) {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// CDXC:Updates 2026-12-22 WHY: a click beside the dialog put the cursor in Settings' search box
    /// behind it, and the password was typed there in plain text. While the dialog asks, it takes the
    /// keyboard back from the app's other windows; another app can still have it (a password
    /// manager to copy from).
    fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            return;
        }
        let own = window.window_handle();
        cx.spawn_in(window, async move |this, cx| {
            // The other window reports that it is active just after this one reports it isn't.
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let asks = matches!(this.step, Step::Opening | Step::Ask(_));
                if asks && cx.active_window().is_some_and(|active| active != own) {
                    window.activate_window();
                    #[cfg(ghostex_web)]
                    crate::app::web_host::modals::focus_window_keyboard(window);
                    this.input.update(cx, |input, cx| input.focus(window, cx));
                }
            });
        })
        .detach();
    }

    /// The typed password, taken out of the field: it is empty from here on.
    fn take_password(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let password = self.input.read(cx).value().to_string();
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.has_text = false;
        password
    }

    fn update_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.step, Step::Ask(_)) || !self.has_text {
            return;
        }
        let password = self.take_password(window, cx);
        self.submit(Some(password), window, cx);
    }

    fn submit(&mut self, password: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.output.clear();
        self.details_open = false;
        self.show(Step::Running(false), window, cx);
        let remote = self.remote.clone();
        let run = self.offer.run.clone();
        let mut params = json!({
            "action": "passwordPromptSubmit",
            "run": run,
            "agentIds": self.offer.agent_ids,
        });
        if let Some(password) = password {
            params["password"] = Value::String(password);
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut answer = gx_rpc(remote.clone(), ENDPOINT, params).await;
            let mut lost = 0;
            loop {
                match answer {
                    Ok(answer) => {
                        lost = 0;
                        let ended =
                            this.update_in(cx, |this, window, cx| this.follow(&answer, window, cx));
                        if ended.unwrap_or(true) {
                            return;
                        }
                    }
                    // gxserver answered with a refusal; no answer at all has no code.
                    Err(error) if error.code.is_some() || lost >= LOST_READS => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.end(Step::Failed(error.message, true), window, cx)
                        });
                        return;
                    }
                    Err(_) => lost += 1,
                }
                cx.background_executor().timer(POLL).await;
                let read = json!({ "action": "passwordPromptRead", "run": run });
                answer = gx_rpc(remote.clone(), ENDPOINT, read).await;
            }
        })
        .detach();
    }

    /// One reading of the update; `true` once it ended.
    fn follow(&mut self, answer: &Value, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let output = text(answer, "output");
        if output != self.output {
            self.output = output;
            self.details_scroll.scroll_to_bottom();
            cx.notify();
        }
        let message = text(answer, "message");
        match answer["phase"].as_str().unwrap_or_default() {
            "updating" => {
                if self.step != Step::Running(true) {
                    self.step = Step::Running(true);
                    cx.notify();
                    let ids = self.offer.agent_ids.clone();
                    (self.host)(AgentUpdatePasswordCommand::Updating(ids), cx);
                }
                false
            }
            "succeeded" => {
                self.end(Step::Done(message), window, cx);
                true
            }
            "failed" => {
                self.end(Step::Failed(message, true), window, cx);
                true
            }
            "wrongPassword" => {
                self.show(Step::Ask(Some(message)), window, cx);
                true
            }
            "password" => {
                self.show(Step::Ask(None), window, cx);
                true
            }
            "terminal" => {
                self.open_terminal(window, cx);
                true
            }
            _ => false,
        }
    }

    fn end(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.show(step, window, cx);
        (self.host)(AgentUpdatePasswordCommand::Ended, cx);
    }

    fn open_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(AgentUpdatePasswordCommand::OpenTerminal, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.take_password(window, cx);
        window.remove_window();
        let running = match self.step {
            Step::Running(_) => self.offer.agent_ids.clone(),
            _ => Vec::new(),
        };
        (self.host)(AgentUpdatePasswordCommand::Closed { running }, cx);
    }

    fn try_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.details_open = false;
        self.show(Step::Ask(None), window, cx);
    }

    fn on_enter_action(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.update_clicked(window, cx);
    }

    fn on_escape_action(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.close(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "enter" if !event.is_held => match self.step {
                Step::Done(_) => self.close(window, cx),
                _ => self.update_clicked(window, cx),
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    /// A quiet line that opens and closes a part of the dialog.
    fn disclosure(
        &self,
        id: &'static str,
        label: &'static str,
        open: bool,
        toggle: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        h_flex()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .gap(px(4.0))
            .items_center()
            .cursor_pointer()
            .text_size(px(12.0))
            .line_height(px(17.4))
            .text_color(hsla(p.muted))
            .hover(move |this| this.text_color(hsla(p.foreground)))
            .child(tr_text(label))
            .child(modal_icon(
                if open {
                    crate::app::consts::TITLEBAR_ICON_CHEVRON_DOWN
                } else {
                    crate::app::consts::TITLEBAR_ICON_CHEVRON_RIGHT
                },
                12.0,
                p.muted,
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                toggle(this);
                // Reading the help keeps the cursor in the password field.
                if matches!(this.step, Step::Ask(_)) {
                    this.input.update(cx, |input, cx| input.focus(window, cx));
                }
                this.fit.refit();
                cx.notify();
            }))
            .into_any_element()
    }

    /// "Skip the password next time": a sentence and the links gxserver gave.
    fn render_skip(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let links = self
            .offer
            .skip_links
            .iter()
            .enumerate()
            .map(|(index, (label, url))| {
                let url = url.clone();
                div()
                    .id(("agent-update-password-link", index))
                    .role(gpui::Role::Link)
                    .aria_label(SharedString::from(label.clone()))
                    .cursor_pointer()
                    .underline()
                    .text_size(px(12.0))
                    .line_height(px(17.4))
                    .text_color(hsla(p.foreground))
                    .child(label.clone())
                    .on_click(move |_, _, cx| cx.open_url(&url))
            });
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(self.disclosure(
                "agent-update-password-skip",
                "Skip the password next time",
                self.skip_open,
                |this| this.skip_open = !this.skip_open,
                cx,
            ))
            .when(self.skip_open, |this| {
                this.child(modal_hint(&p, self.offer.skip_text.clone()))
                    .child(h_flex().flex_wrap().gap(px(14.0)).children(links))
            })
            .into_any_element()
    }

    /// Show details: sudo's and the package manager's own output.
    fn render_details(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.output.trim().is_empty() {
            return None;
        }
        let p = self.palette;
        Some(
            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(self.disclosure(
                    "agent-update-password-details",
                    if self.details_open {
                        "Hide details"
                    } else {
                        "Show details"
                    },
                    self.details_open,
                    |this| {
                        this.details_open = !this.details_open;
                        this.details_scroll.scroll_to_bottom();
                    },
                    cx,
                ))
                .when(self.details_open, |this| {
                    this.child(
                        modal_raised_box(&p)
                            .id("agent-update-password-output")
                            .w_full()
                            .max_h(px(DETAILS_HEIGHT))
                            .overflow_y_scroll()
                            .track_scroll(&self.details_scroll)
                            .p(px(10.0))
                            .font_family(MODAL_MONO_FONT)
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(self.output.trim().to_string()),
                    )
                })
                .into_any_element(),
        )
    }

    fn status_line(&self, icon: AnyElement, message: impl Into<SharedString>) -> AnyElement {
        h_flex()
            .w_full()
            .items_start()
            .gap(px(8.0))
            .child(div().flex_shrink_0().pt(px(2.0)).child(icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .child(message.into()),
            )
            .into_any_element()
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let body = v_flex().w_full().gap(px(10.0));
        match &self.step {
            Step::Opening => body
                .child(self.status_line(modal_spinner(p.muted), tr_text("Checking the update…"))),
            Step::Ask(error) => body
                .child(modal_text_input(&p, &self.input, false, window, cx))
                .child(match error {
                    Some(error) => modal_error(&p, error.clone()),
                    None => modal_hint(&p, "It goes straight to sudo and is never saved.")
                        .into_any_element(),
                })
                .child(self.render_skip(cx)),
            Step::Running(updating) => body
                .child(self.status_line(
                    modal_spinner(p.muted),
                    tr_text(if *updating {
                        "Updating… It keeps going if you close this."
                    } else {
                        "Checking the password…"
                    }),
                ))
                .children(self.render_details(cx)),
            Step::Done(message) => body
                .child(self.status_line(
                    modal_icon(ICON_DONE, 15.0, p.success).into_any_element(),
                    message.clone(),
                ))
                .children(self.render_details(cx))
                .child(self.render_skip(cx)),
            Step::Failed(message, _) => body
                .child(modal_error(&p, message.clone()))
                .children(self.render_details(cx)),
        }
        .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let close = |label: &'static str, tone, cx: &mut Context<Self>| {
            modal_action_button(
                &p,
                "agent-update-password-close",
                label,
                None,
                tone,
                false,
                |this: &mut Self, window, cx| this.close(window, cx),
                cx,
            )
        };
        modal_footer(match &self.step {
            Step::Opening => vec![close("Cancel", ModalButtonTone::Neutral, cx)],
            Step::Ask(_) => vec![
                close("Cancel", ModalButtonTone::Neutral, cx),
                modal_action_button(
                    &p,
                    "agent-update-password-update",
                    "Update",
                    None,
                    ModalButtonTone::Primary,
                    !self.has_text,
                    |this: &mut Self, window, cx| this.update_clicked(window, cx),
                    cx,
                ),
            ],
            Step::Done(_) => vec![close("Done", ModalButtonTone::Primary, cx)],
            Step::Failed(_, true) if !self.offer.run.is_empty() => vec![
                close("Close", ModalButtonTone::Neutral, cx),
                modal_action_button(
                    &p,
                    "agent-update-password-retry",
                    "Try again",
                    None,
                    ModalButtonTone::Primary,
                    false,
                    |this: &mut Self, window, cx| this.try_again(window, cx),
                    cx,
                ),
            ],
            Step::Running(_) | Step::Failed(..) => {
                vec![close("Close", ModalButtonTone::Neutral, cx)]
            }
        })
    }

    /// The title follows the update: what it asks, then what happened.
    fn title(&self) -> SharedString {
        let names = self
            .offer
            .title
            .strip_prefix("Password needed to update ")
            .unwrap_or_default();
        match &self.step {
            Step::Opening => tr_text("Password needed"),
            _ if names.is_empty() => tr_text("Couldn't start the update"),
            Step::Ask(_) => self.offer.title.clone().into(),
            Step::Running(_) => format!("Updating {names}").into(),
            Step::Done(_) => format!("{names} updated").into(),
            Step::Failed(..) => format!("Couldn't update {names}").into(),
        }
    }
}

fn list<T>(value: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    value.as_array().into_iter().flatten().map(read).collect()
}

impl Render for GpuiAgentUpdatePasswordModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let reason = matches!(self.step, Step::Ask(_)).then(|| self.offer.reason.clone());
        let content = vec![
            modal_header(&p, self.title(), reason),
            self.render_body(window, cx),
        ];
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-agent-update-password-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
        .capture_action(cx.listener(Self::on_enter_action))
        .capture_action(cx.listener(Self::on_escape_action))
    }
}

impl ModalCornerClose for GpuiAgentUpdatePasswordModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }
}
