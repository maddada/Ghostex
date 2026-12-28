//! "Say hello to Ghostex Flow": a title, a small moving picture of how to get around in Flow
//! (story.rs, scene.rs), a dot for each of its steps, and the buttons.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User, on Flow being the default from 14.3.0: "we also need to do a message for returning users saying say hello to flow mode and needs animation basically explaining the difference". Drawn by the app, not a video. Under Reduce Motion, and with Animations set to Off, each step is a still picture.
//!
//! CDXC:Islands 2026-12-28 DECISION:
//! User: "if u have 2 projects in the same space u can swipe on the titlebar of a pane to scroll between those 2 / also if u swipe on the sidebar you scroll through the spaces / please show this same intro to new users but without saying how to switch back to classic / also the part about click on a session it replaces it is not good, instead say option + click or drag a session out to the flow canvas to open in a new pane and click on the new pane button to see a view". The Spaces step is told only while Spaces is on (new users start without them).
//! SEE-ALSO: apps/desktop/src/app/flow_hello.rs (when it opens, what the buttons do), apps/desktop/src/shared_settings/flow_hello.rs (who sees it), apps/desktop/src/bin/native_modal_demo/flow_hello.rs (preview).

use super::super::native_modal_kit::*;
use super::picture::{Colors, picture};
use super::story::{Step, Story};
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};
use gpui_component::v_flex;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

const PAD: f32 = 24.0;
pub(crate) const FLOW_HELLO_MODAL_WIDTH: f32 = super::picture::WIDTH + 2.0 * PAD;
pub(crate) const FLOW_HELLO_MODAL_INITIAL_HEIGHT: f32 = 560.0;

const TITLE: &str = "Say hello to Ghostex Flow";

/// Who is told.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FlowHelloKind {
    /// People who update: they are in Classic, and may try Flow.
    Offer,
    /// New users, who are in Flow. Nothing here speaks of Classic, which they never saw.
    NewUser,
}

impl FlowHelloKind {
    fn says(self) -> &'static str {
        match self {
            Self::Offer => {
                "Your chats sit side by side instead of behind tabs. Once you try it, click the Flow button on the rail to change between Flow and Classic. You can also turn Flow on later in Settings > Flow."
            }
            Self::NewUser => {
                "Your chats, terminals and web pages sit side by side. This is how you get around."
            }
        }
    }
}

/// A step's name and its sentence.
fn words_of(step: Step, kind: FlowHelloKind) -> (SharedString, SharedString) {
    let (name, says) = match step {
        Step::Classic => (
            "Classic",
            "One chat at a time, the others wait behind tabs.",
        ),
        Step::SideBySide => (
            "Flow",
            match kind {
                FlowHelloKind::Offer => "The same chats, side by side.",
                FlowHelloKind::NewUser => "Your chats, side by side.",
            },
        ),
        Step::Sideways => (
            "Next chat",
            "Swipe or scroll sideways, anywhere over the panes.",
        ),
        Step::Projects => (
            "Next project",
            "Swipe or scroll up or down on a pane's title bar.",
        ),
        Step::Beside => {
            let key = super::gesture::beside_key();
            let says = ghostex_i18n::tr_args(
                "{key} + click a chat in the sidebar.",
                &[("key", key.as_str())],
            );
            return (words::tr_text("New pane"), says.into());
        }
        Step::DragOut => (
            "New pane where you want it",
            "Drag a chat out of the sidebar and let go between two panes.",
        ),
        Step::NewPane => (
            "Files, Changes and more",
            "Click New pane at the top right of a pane, then pick what to open.",
        ),
        Step::Spaces => ("Next Space", "Swipe sideways on the sidebar."),
    };
    (words::tr_text(name), words::tr_text(says))
}

pub(crate) enum FlowHelloCommand {
    /// Try Flow.
    Flow,
    /// Stay in Classic, a new user's Got it, Escape or the corner X: nothing changes.
    Close,
}

pub(crate) type FlowHelloHost = Rc<dyn Fn(FlowHelloCommand, &mut App)>;

pub(crate) struct FlowHelloModalConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) kind: FlowHelloKind,
    /// Spaces is on, so the way between them is told, too.
    pub(crate) spaces: bool,
    pub(crate) motion: bool,
}

enum Clock {
    /// Not drawn yet.
    Waiting,
    /// When it was told from which second on.
    Since(Instant, f32),
    /// The preview holds this many seconds.
    Held(f32),
    /// Nothing may move: one step stands there.
    Still(Step),
}

pub(crate) struct GpuiFlowHelloModalWindow {
    host: FlowHelloHost,
    config: FlowHelloModalConfig,
    colors: Colors,
    story: Story,
    fit: ModalFit,
    focus_handle: FocusHandle,
    clock: Clock,
    /// Draws again when the next movement is due.
    due: Option<Task<()>>,
}

impl GpuiFlowHelloModalWindow {
    pub(crate) fn new(
        config: FlowHelloModalConfig,
        host: FlowHelloHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            colors: Colors::new(&config.palette),
            fit: ModalFit::new(),
            focus_handle,
            clock: match config.motion {
                true => Clock::Waiting,
                false => Clock::Still(Step::SideBySide),
            },
            story: Story::new(config.kind == FlowHelloKind::Offer, config.spaces),
            config,
            due: None,
        }
    }

    /// The preview can stand at one moment.
    #[allow(dead_code)]
    pub(crate) fn hold_at(&mut self, seconds: f32, cx: &mut Context<Self>) {
        self.clock = Clock::Held(seconds);
        cx.notify();
    }

    /// The preview goes to the step at this place, counted from 0.
    #[allow(dead_code)]
    pub(crate) fn go_to(&mut self, place: usize, cx: &mut Context<Self>) {
        let step = self.story.steps().nth(place);
        self.show(step.unwrap_or(Step::SideBySide), cx);
    }

    fn answer(&mut self, command: FlowHelloCommand, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // No button answers Enter: this opens by itself, and could catch the send of a message.
        let by = match event.keystroke.key.as_str() {
            "escape" => {
                self.answer(FlowHelloCommand::Close, window, cx);
                cx.stop_propagation();
                return;
            }
            "left" => -1,
            "right" => 1,
            _ => return,
        };
        self.show(self.story.beside(self.step(), by), cx);
        cx.stop_propagation();
    }

    /// Seconds since the picture started, `None` while it stands still.
    fn played(&self) -> Option<f32> {
        match self.clock {
            Clock::Still(_) => None,
            Clock::Held(seconds) => Some(seconds),
            Clock::Since(start, from) => Some(from + start.elapsed().as_secs_f32()),
            Clock::Waiting => Some(0.0),
        }
    }

    /// The step on screen.
    fn step(&self) -> Step {
        match (&self.clock, self.played()) {
            (Clock::Still(step), _) => *step,
            (_, played) => self.story.step_at(played.unwrap_or(0.0)),
        }
    }

    /// Goes to `step`, and on from there.
    fn show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.clock = match self.config.motion {
            true => Clock::Since(Instant::now(), self.story.start(step) + 0.001),
            false => Clock::Still(step),
        };
        cx.notify();
    }

    fn draw_again(&mut self, after: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.due = None;
        if matches!(self.clock, Clock::Held(_)) {
            return;
        }
        if after <= 0.0 {
            window.request_animation_frame();
            return;
        }
        let timer = cx
            .background_executor()
            .timer(Duration::from_secs_f32(after));
        self.due = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
    }

    fn render_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if matches!(self.clock, Clock::Waiting) {
            self.clock = Clock::Since(Instant::now(), 0.0);
        }
        let c = self.colors;
        let (moment, next) = match self.clock {
            Clock::Still(step) => (self.story.still(step), None),
            _ => self.story.playing(self.played().unwrap_or(0.0)),
        };
        if let Some(after) = next {
            self.draw_again(after, window, cx);
        }
        let (name, says) = words_of(moment.step, self.config.kind);
        let line = |text: SharedString| {
            div()
                .w_full()
                .text_center()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .child(text)
        };
        let words = v_flex()
            .w_full()
            // A long sentence of another language takes a second line, and nothing jumps.
            .min_h(px(38.0))
            .gap(px(2.0))
            .opacity(moment.words.min(moment.opacity))
            .child(
                line(name)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.text)),
            )
            .child(line(says).text_color(hsla(c.muted)));
        vec![
            picture(&c, &moment, self.config.spaces),
            words.into_any_element(),
            self.render_steps(moment.step, cx).into_any_element(),
        ]
    }

    /// A dot for each step, to look at one again.
    fn render_steps(&self, now: Step, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let kind = self.config.kind;
        div()
            .flex()
            .children(self.story.steps().enumerate().map(|(index, step)| {
                let here = step == now;
                div()
                    .id(("flow-hello-step", index))
                    .role(Role::Button)
                    .aria_label(words_of(step, kind).0)
                    .h(px(20.0))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(if here { 18.0 } else { 7.0 }))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(hsla(rgba_of(c.text, if here { 0.75 } else { 0.25 }))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.show(step, cx)))
            }))
    }
}

impl Render for GpuiFlowHelloModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picture = self.render_picture(window, cx);
        let p = self.config.palette;
        let kind = self.config.kind;
        let mut button =
            |id: &'static str, label: &'static str, tone, says: fn() -> FlowHelloCommand| {
                modal_action_button(
                    &p,
                    id,
                    label,
                    None,
                    tone,
                    false,
                    move |this: &mut Self, window, cx| this.answer(says(), window, cx),
                    cx,
                )
            };
        let buttons = match kind {
            FlowHelloKind::Offer => vec![
                button(
                    "flow-hello-classic",
                    "Stay in Classic",
                    ModalButtonTone::Neutral,
                    || FlowHelloCommand::Close,
                ),
                button(
                    "flow-hello-flow",
                    "Try Flow",
                    ModalButtonTone::Primary,
                    || FlowHelloCommand::Flow,
                ),
            ],
            FlowHelloKind::NewUser => vec![button(
                "flow-hello-got-it",
                "Got it",
                ModalButtonTone::Primary,
                || FlowHelloCommand::Close,
            )],
        };
        let content = v_flex()
            .w_full()
            .on_children_prepainted(self.fit.listener(2.0 * PAD + MODAL_FOOTER_BUTTON_HEIGHT))
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.0))
                    .children(picture),
            )
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .pt(px(20.0))
                    .pb(px(20.0))
                    .gap(px(7.0))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(21.0))
                            .line_height(px(27.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(words::tr_text(TITLE)),
                    )
                    .child(
                        div()
                            .max_w(px(580.0))
                            .text_center()
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(hsla(p.muted))
                            .child(words::tr_text(kind.says())),
                    ),
            );
        // On a very low screen the picture and the words scroll, and the buttons stay.
        let content = match self.fit.scrolls() {
            true => div()
                .id("flow-hello-content")
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content)
                .into_any_element(),
            false => content.into_any_element(),
        };
        div()
            .id("ghostex-gpui-flow-hello")
            .size_full()
            .overflow_hidden()
            .bg(hsla(p.surface))
            .font_family(MODAL_UI_FONT)
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                v_flex().size_full().p(px(PAD)).child(content).child(
                    div()
                        .w_full()
                        .flex_none()
                        .h(px(MODAL_FOOTER_BUTTON_HEIGHT))
                        .child(modal_footer(buttons)),
                ),
            )
    }
}

impl ModalCornerClose for GpuiFlowHelloModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(FlowHelloCommand::Close, window, cx);
    }
}
