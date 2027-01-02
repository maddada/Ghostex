//! "Say hello to Ghostex Flow": a title, a small moving picture of how to get around in Flow
//! (story.rs, scene.rs), a dot for each of its steps, and the buttons.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User, on Flow being the default from 14.3.0: "we also need to do a message for returning users saying say hello to flow mode and needs animation basically explaining the difference". Drawn by the app, not a video. Under Reduce Motion, and with Animations set to Off, each step is a still picture.
//!
//! CDXC:Islands 2026-12-28 DECISION:
//! User: "if u have 2 projects in the same space u can swipe on the titlebar of a pane to scroll between those 2 / also if u swipe on the sidebar you scroll through the spaces / please show this same intro to new users but without saying how to switch back to classic / also the part about click on a session it replaces it is not good, instead say option + click or drag a session out to the flow canvas to open in a new pane and click on the new pane button to see a view". The Spaces step is told only while Spaces is on (new users start without them).
//!
//! CDXC:Islands 2026-12-29 DECISION:
//! User, on the button that leads from Classic to Flow: "when clicking this button, it doesn't migrate right away, needs to show the pop-up that shows you the video, what is flow mode", and "I want a button there in this. So they can type in whatever they want. And we send that as an issue to GitHub" (reason.rs). So whoever is in Classic reads here that it goes away, without a date, what stays when they switch and how to get back, and has three buttons: say what keeps them, stay, or switch.
//! SEE-ALSO: apps/desktop/src/app/flow_hello.rs (when it opens, what the buttons do), apps/desktop/src/shared_settings/flow_hello.rs (who sees it), apps/desktop/src/bin/native_modal_demo/flow_hello.rs (preview).

use super::super::native_modal_kit::*;
use super::picture::{Colors, picture};
use super::reason::{Reason, ReasonPost, says, title};
use super::shortcuts::FlowHelloShortcuts;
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
pub(crate) const FLOW_HELLO_MODAL_INITIAL_HEIGHT: f32 = 720.0;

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
    /// What stands under the title, and whether it is the line to notice.
    fn says(self) -> &'static [(&'static str, bool)] {
        match self {
            Self::Offer => &[
                (
                    "Your chats sit side by side instead of behind tabs, with files, changes and web pages next to them.",
                    false,
                ),
                ("Classic goes away in a coming version.", true),
                (
                    "Switching keeps your chats, projects, Spaces, pins and settings. Until Classic is gone, you can go back: turn Flow off in Settings > Flow.",
                    false,
                ),
            ],
            Self::NewUser => &[(
                "Your chats, terminals and web pages sit side by side. This is how you get around.",
                false,
            )],
        }
    }
}

/// A step's name and its sentence.
fn words_of(step: Step, config: &FlowHelloModalConfig) -> (SharedString, SharedString) {
    let (name, says) = match step {
        Step::Classic => (
            "Classic",
            "One chat at a time, the others wait behind tabs.",
        ),
        Step::SideBySide => (
            "Flow",
            match config.kind {
                FlowHelloKind::Offer => "The same chats, side by side.",
                FlowHelloKind::NewUser => "Your chats, side by side.",
            },
        ),
        Step::Sideways if config.shortcuts.shift_on_bar => (
            "Next chat",
            "Swipe sideways, or hold Shift and scroll on a pane's title bar.",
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
    /// Switch to Flow.
    Flow,
    /// Stay in Classic, a new user's Got it, Escape or the corner X: nothing changes.
    Close,
}

pub(crate) type FlowHelloHost = Rc<dyn Fn(FlowHelloCommand, &mut App)>;

pub(crate) struct FlowHelloModalConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) kind: FlowHelloKind,
    pub(crate) shortcuts: FlowHelloShortcuts,
    /// Spaces is on, so the way between them is told, too.
    pub(crate) spaces: bool,
    pub(crate) motion: bool,
    /// Where "Something keeps me on Classic" sends what is written; without it there is no such
    /// button.
    pub(crate) post: Option<ReasonPost>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Film,
    /// What keeps them on Classic (reason.rs).
    Reason,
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
    pub(super) config: FlowHelloModalConfig,
    colors: Colors,
    story: Story,
    fit: ModalFit,
    pub(super) focus_handle: FocusHandle,
    /// The buttons of the page, for the Tab key.
    pub(super) button_focus: [FocusHandle; 3],
    pub(super) page: Page,
    pub(super) reason: Option<Reason>,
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
            button_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            page: Page::Film,
            reason: None,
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

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(FlowHelloCommand::Close, window, cx);
    }

    fn answer(&mut self, command: FlowHelloCommand, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Reason {
            match event.keystroke.key.as_str() {
                "escape" => self.leave_reason(window, cx),
                "tab" => self.go_to_stop(event.keystroke.modifiers.shift, window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        // Enter answers only a button the Tab key went to: this opens by itself, and could catch
        // the send of a message.
        let by = match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
                return;
            }
            "tab" => {
                match event.keystroke.modifiers.shift {
                    true => window.focus_prev(cx),
                    false => window.focus_next(cx),
                }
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
        let (name, says) = words_of(moment.step, &self.config);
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
        div()
            .flex()
            .children(self.story.steps().enumerate().map(|(index, step)| {
                let here = step == now;
                div()
                    .id(("flow-hello-step", index))
                    .role(Role::Button)
                    .aria_label(words_of(step, &self.config).0)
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

impl GpuiFlowHelloModalWindow {
    /// The picture, what it is about, and the buttons.
    fn render_film(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<AnyElement>) {
        let picture = self.render_picture(window, cx);
        let p = self.config.palette;
        let kind = self.config.kind;
        let [to_reason, to_stay, to_flow] = &self.button_focus;
        let mut button =
            |id: &'static str, label: &'static str, tone, focus, natural_width, press: Press| {
                modal_focusable_action_button(
                    &p,
                    id,
                    label,
                    tone,
                    focus,
                    true,
                    natural_width,
                    press,
                    cx,
                )
            };
        use ModalButtonTone::{Neutral, Primary};
        let buttons = match kind {
            FlowHelloKind::Offer => {
                let reason = self.config.post.is_some().then(|| {
                    button(
                        "flow-hello-reason",
                        "Something keeps me on Classic",
                        Neutral,
                        to_reason,
                        true,
                        Self::open_reason,
                    )
                });
                let stay = button(
                    "flow-hello-classic",
                    "Stay in Classic",
                    Neutral,
                    to_stay,
                    // As wide as its words, which are long in Polish, French and Russian.
                    self.config.post.is_some(),
                    Self::close,
                );
                let flow = button(
                    "flow-hello-flow",
                    "Switch to Flow",
                    Primary,
                    to_flow,
                    false,
                    |this, window, cx| this.answer(FlowHelloCommand::Flow, window, cx),
                );
                reason.into_iter().chain([stay, flow]).collect()
            }
            FlowHelloKind::NewUser => vec![button(
                "flow-hello-got-it",
                "Got it",
                Primary,
                to_flow,
                false,
                Self::close,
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
                title(TITLE)
                    .pt(px(12.0))
                    .pb(px(16.0))
                    .children(kind.says().iter().map(|(text, noticed)| {
                        let line = says(&p, *text);
                        match noticed {
                            true => line
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(p.foreground)),
                            false => line,
                        }
                    })),
            )
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .pb(px(16.0))
                    .child(self.config.shortcuts.render(&self.colors)),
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
        (content, buttons)
    }
}

type Press = fn(&mut GpuiFlowHelloModalWindow, &mut Window, &mut Context<GpuiFlowHelloModalWindow>);

impl Render for GpuiFlowHelloModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (content, buttons) = match self.page {
            Page::Film => self.render_film(window, cx),
            Page::Reason => {
                let (page, buttons) = self.render_reason(window, cx);
                // In the window as the picture left it, so nothing jumps.
                let page = div().w_full().flex_1().min_h_0().pb(px(16.0)).child(page);
                (page.into_any_element(), buttons)
            }
        };
        let p = self.config.palette;
        div()
            .id("ghostex-gpui-flow-hello")
            .size_full()
            .overflow_hidden()
            .bg(hsla(p.surface))
            .font_family(MODAL_UI_FONT)
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .capture_action(cx.listener(Self::on_enter_action))
            .capture_action(cx.listener(Self::on_escape_action))
            .capture_action(cx.listener(Self::on_tab_action))
            .capture_action(cx.listener(Self::on_shift_tab_action))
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
        self.close(window, cx);
    }
}
