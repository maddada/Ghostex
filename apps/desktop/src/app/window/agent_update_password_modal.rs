//! The password popup of an agent CLI update that needs sudo: a small update card with the agent, its
//! two versions and one masked field, then how the update goes. gxserver on the agent's computer runs
//! the update; this dialog only hands it the password, once.
//!
//! CDXC:Updates 2026-12-22 DECISION: User picked the update card and "Only after the update finishes"
//! for how to stop needing the password; the asking popup says "password" once. The full decision is
//! in server/src/agent_cli/password_prompt.rs.
//!
//! CDXC:Updates 2026-12-22 WHY: the typed password lives only in this dialog's own masked field and is
//! emptied the moment it is sent; it is never put in a message to the main window, a toast or the
//! client storage. The dialog stays open on a click away, so a password can be pasted from another
//! app's window.
//! SEE-ALSO: apps/desktop/src/app/agent_update_password_modal_lifecycle.rs (open, and the terminal it
//! falls back to), apps/mobile/app/src/components/machines/AgentUpdatePasswordSheet.tsx (the phone).
use super::agent_hooks_required_modal::agent_hooks_logo_for_agent_id;
use super::native_modal_kit::*;
use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img, px,
};
use gpui_component::input::{Enter, Escape, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

pub(crate) const AGENT_UPDATE_PASSWORD_MODAL_WIDTH: f32 = 340.0;
pub(crate) const AGENT_UPDATE_PASSWORD_MODAL_INITIAL_HEIGHT: f32 = 230.0;

const ICON_DONE: &str = "modals/settings/circle-check.svg";
const ICON_AGENT: &str = "modals/settings/tools.svg";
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
    /// "Set it up": this agent's switch to its own installer, which ends the password prompts.
    OpenSwitch(String),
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
    /// "Set it up" on the finished card: what the switch of this agent (its index) does.
    SetUp(usize),
}

/// What gxserver said about the update (`passwordPromptOpen`).
#[derive(Default)]
struct Offer {
    run: String,
    computer: String,
    agents: Vec<OfferedUpdate>,
}

struct OfferedUpdate {
    id: String,
    name: String,
    /// Empty from a gxserver that doesn't say.
    from: String,
    to: String,
    /// The switch to the agent's own installer, when it has one: the package manager whose copy goes
    /// away and the folder the new copy lands in.
    switch: Option<(String, String)>,
}

impl OfferedUpdate {
    fn of(agent: &Value) -> Self {
        let to = text(agent, "to");
        Self {
            id: text(agent, "id"),
            name: text(agent, "name"),
            from: text(agent, "from"),
            to: if to.is_empty() {
                text(agent, "version")
            } else {
                to
            },
            switch: agent["switch"].is_object().then(|| {
                (
                    text(&agent["switch"], "manager"),
                    text(&agent["switch"], "folder"),
                )
            }),
        }
    }
}

impl Offer {
    fn ids(&self) -> Vec<String> {
        self.agents.iter().map(|agent| agent.id.clone()).collect()
    }

    /// "Claude", "Claude and Codex", "Claude, Codex and Grok".
    fn names(&self) -> String {
        let names: Vec<&str> = self.agents.iter().map(|agent| &*agent.name).collect();
        match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => names.concat(),
        }
    }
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
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut subscriptions = vec![cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.has_text = !input.read(cx).value().is_empty();
                    if this.has_text && matches!(this.step, Step::Ask(Some(_))) {
                        this.step = Step::Ask(None);
                        this.fit.refit();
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
            details_scroll: ScrollHandle::new(),
            fit: ModalFit::any_blocks(),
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
                        computer: text(&answer, "computer"),
                        agents: list(&answer["agents"], OfferedUpdate::of),
                    };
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
            "agentIds": self.offer.ids(),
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
            // The first output brings the Show details line.
            if self.output.is_empty() {
                self.fit.refit();
            }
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
                    let ids = self.offer.ids();
                    (self.host)(AgentUpdatePasswordCommand::Updating(ids), cx);
                }
                false
            }
            "succeeded" => {
                // The update is planned again when it starts, so a newer version than the offered
                // one can be installed. A gxserver that doesn't say keeps the offered one.
                for agent in &mut self.offer.agents {
                    if let Some(version) = answer["versions"][&agent.id].as_str() {
                        agent.to = version.to_string();
                    }
                }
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
            Step::Running(_) => self.offer.ids(),
            _ => Vec::new(),
        };
        (self.host)(AgentUpdatePasswordCommand::Closed { running }, cx);
    }

    fn try_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.details_open = false;
        self.show(Step::Ask(None), window, cx);
    }

    fn open_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::SetUp(index) = self.step else {
            return;
        };
        let Some(agent) = self.offer.agents.get(index) else {
            return;
        };
        let agent_id = agent.id.clone();
        window.remove_window();
        (self.host)(AgentUpdatePasswordCommand::OpenSwitch(agent_id), cx);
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
                Step::SetUp(_) => self.open_switch(window, cx),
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
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
                this.fit.refit();
                cx.notify();
            }))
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

    fn logo(&self, agent: &OfferedUpdate, size: f32) -> AnyElement {
        let p = self.palette;
        match agent_hooks_logo_for_agent_id(&agent.id) {
            Some(logo) if logo.multicolor => img(logo.asset)
                .size(px(size))
                .flex_shrink_0()
                .into_any_element(),
            Some(logo) => {
                let color = if logo.neutral {
                    p.foreground
                } else {
                    gpui::rgb(logo.color)
                };
                modal_icon(logo.asset, size, color).into_any_element()
            }
            None => modal_icon(ICON_AGENT, size, p.foreground).into_any_element(),
        }
    }

    /// The card: a row per agent with its logo, name and the two versions. One agent also names its
    /// computer; for several the field's label does.
    fn render_card(&self) -> AnyElement {
        let p = self.palette;
        let one = self.offer.agents.len() == 1;
        let rows = self.offer.agents.iter().map(|agent| {
            let arrow = (!agent.from.is_empty()).then(|| format!("{} →", agent.from));
            h_flex()
                .w_full()
                .items_center()
                .gap(px(if one { 12.0 } else { 10.0 }))
                .child(self.logo(agent, if one { 28.0 } else { 18.0 }))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(if one { UI_TEXT_TITLE } else { UI_TEXT_BODY }))
                                .line_height(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(agent.name.clone()),
                        )
                        .when(one && !self.offer.computer.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_size(px(UI_TEXT_BODY))
                                    .line_height(px(18.0))
                                    .text_color(hsla(p.muted))
                                    .truncate()
                                    .child(format!("on {}", self.offer.computer)),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .text_size(px(UI_TEXT_SMALL))
                        .text_color(hsla(p.muted))
                        .children(arrow)
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(p.foreground))
                                .child(agent.to.clone()),
                        ),
                )
        });
        v_flex()
            .w_full()
            .gap(px(10.0))
            .p(px(12.0))
            .rounded(px(MODAL_RADIUS_SECTION))
            .bg(hsla(p.raised))
            .children(rows)
            .into_any_element()
    }

    /// The agent's logo, what is happening and one quiet line under it, and a mark at the right.
    fn render_status(
        &self,
        title: impl Into<SharedString>,
        line: impl Into<SharedString>,
        mark: Option<AnyElement>,
    ) -> AnyElement {
        let p = self.palette;
        let line: SharedString = line.into();
        let size = if self.offer.agents.len() == 1 {
            28.0
        } else {
            18.0
        };
        let logos = self.offer.agents.iter().take(3);
        h_flex()
            .w_full()
            .items_center()
            .gap(px(12.0))
            .when(!self.offer.agents.is_empty(), |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(5.0))
                        .children(logos.map(|agent| self.logo(agent, size))),
                )
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_size(px(UI_TEXT_TITLE))
                            .line_height(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.into()),
                    )
                    .when(!line.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(px(UI_TEXT_BODY))
                                .line_height(px(18.0))
                                .text_color(hsla(p.muted))
                                .child(line),
                        )
                    }),
            )
            .children(mark.map(|mark| div().flex_shrink_0().child(mark)))
            .into_any_element()
    }

    /// After the update: how to stop needing the password, per agent that has an installer of its own.
    fn render_tip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let one = self.offer.agents.len() == 1;
        let rows: Vec<AnyElement> = self
            .offer
            .agents
            .iter()
            .enumerate()
            .filter(|(_, agent)| agent.switch.is_some())
            .map(|(index, agent)| {
                let question = if one {
                    tr_text("Want one-click updates next time?")
                } else {
                    format!("One-click updates for {}?", agent.name).into()
                };
                let fills = neutral_button_fills(p.light);
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(UI_TEXT_SMALL))
                            .line_height(px(17.0))
                            .child(question),
                    )
                    .child(
                        div()
                            .id(("agent-update-password-set-up", index))
                            .role(gpui::Role::Button)
                            .aria_label("Set it up")
                            .flex_shrink_0()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(MODAL_RADIUS_CONTROL))
                            .bg(hsla(fills.rest))
                            .hover(move |this| this.bg(hsla(fills.hover)))
                            .active(move |this| this.bg(hsla(fills.pressed)))
                            .cursor_pointer()
                            .text_size(px(UI_TEXT_SMALL))
                            .line_height(px(17.0))
                            .child(tr_text("Set it up"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.show(Step::SetUp(index), window, cx)
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        (!rows.is_empty()).then(|| {
            modal_raised_box(&p)
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(9.0))
                .children(rows)
                .into_any_element()
        })
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let names = self.offer.names();
        let many = self.offer.agents.len() > 1;
        match &self.step {
            Step::Opening => vec![self.render_status(
                tr_text("Checking the update…"),
                "",
                Some(modal_spinner(p.muted)),
            )],
            Step::Ask(error) => {
                let label = if self.offer.computer.is_empty() {
                    tr_text("Your password")
                } else {
                    format!("Your {} password", self.offer.computer).into()
                };
                vec![
                    self.render_card(),
                    v_flex()
                        .w_full()
                        .gap(px(7.0))
                        .child(
                            div()
                                .text_size(px(UI_TEXT_BODY))
                                .line_height(px(18.0))
                                .child(label),
                        )
                        .child(modal_text_input_marked(
                            &p,
                            &self.input,
                            false,
                            error.is_some(),
                            window,
                            cx,
                        ))
                        .children(error.as_ref().map(|error| modal_error(&p, error.clone())))
                        .into_any_element(),
                ]
            }
            Step::Running(updating) => {
                let line = if *updating {
                    "You can close this. It keeps going."
                } else {
                    "Checking…"
                };
                let mut body = vec![self.render_status(
                    format!("Updating {names}"),
                    tr_text(line),
                    Some(modal_spinner(p.muted)),
                )];
                body.extend(self.render_details(cx));
                body
            }
            Step::Done(_) => {
                let line = match self.offer.agents.as_slice() {
                    [agent] => format!("Version {}", agent.to),
                    agents => agents
                        .iter()
                        .map(|agent| format!("{} {}", agent.name, agent.to))
                        .collect::<Vec<_>>()
                        .join(", "),
                };
                let mut body = vec![self.render_status(
                    format!("{names} {} up to date", if many { "are" } else { "is" }),
                    line,
                    Some(modal_icon(ICON_DONE, 20.0, p.success).into_any_element()),
                )];
                body.extend(self.render_tip(cx));
                body.extend(self.render_details(cx));
                body
            }
            Step::Failed(message, _) => {
                let title = if names.is_empty() {
                    tr_text("Couldn't start the update")
                } else {
                    format!("Couldn't update {names}").into()
                };
                let mut body = vec![
                    self.render_status(title, "", None),
                    modal_error(&p, message.clone()),
                ];
                body.extend(self.render_details(cx));
                body
            }
            Step::SetUp(index) => self
                .offer
                .agents
                .get(*index)
                .and_then(|agent| Some((agent, agent.switch.as_ref()?)))
                .map(|(agent, (manager, folder))| {
                    let text = format!(
                        "Ghostex installs its own copy of {} in {folder} and removes the {manager} one. A terminal opens and asks for your password one last time.",
                        agent.name
                    );
                    vec![
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(12.0))
                            .child(self.logo(agent, 28.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(UI_TEXT_TITLE))
                                    .line_height(px(20.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("One-click updates for {}", agent.name)),
                            )
                            .into_any_element(),
                        div()
                            .w_full()
                            .text_size(px(UI_TEXT_BODY))
                            .line_height(px(20.0))
                            .text_color(hsla(p.muted))
                            .child(text)
                            .into_any_element(),
                    ]
                })
                .unwrap_or_default(),
        }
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
        let action = |id, label: SharedString, tone, disabled, press: Press, cx: &mut _| {
            modal_action_button(&p, id, label, None, tone, disabled, press, cx)
        };
        modal_footer(match &self.step {
            Step::Opening => vec![close("Cancel", ModalButtonTone::Neutral, cx)],
            Step::Ask(_) => vec![action(
                "agent-update-password-update",
                match self.offer.agents.as_slice() {
                    [agent] => format!("Update {}", agent.name).into(),
                    agents => format!("Update {} agents", agents.len()).into(),
                },
                ModalButtonTone::Primary,
                !self.has_text,
                Self::update_clicked,
                cx,
            )],
            Step::Done(_) => vec![close("Done", ModalButtonTone::Primary, cx)],
            Step::Failed(_, true) if !self.offer.run.is_empty() => vec![
                close("Close", ModalButtonTone::Neutral, cx),
                action(
                    "agent-update-password-retry",
                    "Try again".into(),
                    ModalButtonTone::Primary,
                    false,
                    Self::try_again,
                    cx,
                ),
            ],
            Step::Running(_) | Step::Failed(..) => {
                vec![close("Close", ModalButtonTone::Neutral, cx)]
            }
            Step::SetUp(_) => vec![
                close("Not now", ModalButtonTone::Neutral, cx),
                action(
                    "agent-update-password-switch",
                    "Open terminal".into(),
                    ModalButtonTone::Primary,
                    false,
                    Self::open_switch,
                    cx,
                ),
            ],
        })
    }
}

/// What a footer button runs.
type Press = fn(
    &mut GpuiAgentUpdatePasswordModalWindow,
    &mut Window,
    &mut Context<GpuiAgentUpdatePasswordModalWindow>,
);

fn list<T>(value: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    value.as_array().into_iter().flatten().map(read).collect()
}

impl Render for GpuiAgentUpdatePasswordModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let content = self.render_body(window, cx);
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
