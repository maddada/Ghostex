//! "Say hello to Ghostex Flow": a title, a small moving picture of the difference between Classic
//! and Flow (picture.rs, story.rs), and two buttons.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User, on Flow being the default from 14.3.0: "we also need to do a message for returning users saying say hello to flow mode and needs animation basically explaining the difference". Drawn by the app, not a video. Under Reduce Motion, and with Animations set to Off, it is a still picture of Flow.
//! SEE-ALSO: apps/desktop/src/app/flow_hello.rs (when it opens, what the buttons do), apps/desktop/src/shared_settings/flow_hello.rs (who sees it), apps/desktop/src/bin/native_modal_demo/flow_hello.rs (preview).

use super::super::native_modal_kit::*;
use super::picture::{Colors, picture};
use super::{pair, story};
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Styled as _, Task, Window, div, px,
};
use gpui_component::v_flex;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

const PAD: f32 = 24.0;
pub(crate) const FLOW_HELLO_MODAL_WIDTH: f32 = super::picture::WIDTH + 2.0 * PAD;
pub(crate) const FLOW_HELLO_MODAL_INITIAL_HEIGHT: f32 = 512.0;

const TITLE: &str = "Say hello to Ghostex Flow";

/// What happens to people who update.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FlowHelloKind {
    /// They are in Classic, and may try Flow.
    Offer,
    /// They are in Flow now, and may go back.
    Switched,
}

impl FlowHelloKind {
    fn says(self) -> &'static str {
        match self {
            Self::Offer => {
                "Your chats sit side by side instead of behind tabs, and you swipe along them. You can always go back to Classic, and Flow is also in Settings > Interface > Flow."
            }
            Self::Switched => {
                "Your chats now sit side by side instead of behind tabs, and you swipe along them. Everything you had open in Classic is still there, and you can always go back."
            }
        }
    }

    fn classic(self) -> &'static str {
        match self {
            Self::Offer => "Stay in Classic",
            Self::Switched => "Go back to Classic",
        }
    }

    fn flow(self) -> &'static str {
        match self {
            Self::Offer => "Try Flow",
            Self::Switched => "Keep Flow",
        }
    }
}

pub(crate) enum FlowHelloCommand {
    /// Try Flow, or Keep Flow.
    Flow,
    /// Stay in Classic, or Go back to Classic.
    Classic,
    /// Escape or the corner X: nothing changes.
    Close,
}

pub(crate) type FlowHelloHost = Rc<dyn Fn(FlowHelloCommand, &mut App)>;

/// Which picture explains it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FlowHelloPicture {
    OpensOut,
    Pair,
}

pub(crate) struct FlowHelloModalConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) kind: FlowHelloKind,
    pub(crate) picture: FlowHelloPicture,
    pub(crate) motion: bool,
}

enum Clock {
    /// Not drawn yet.
    Waiting,
    Since(Instant),
    /// The preview holds this many seconds.
    Held(f32),
    Still,
}

pub(crate) struct GpuiFlowHelloModalWindow {
    host: FlowHelloHost,
    config: FlowHelloModalConfig,
    colors: Colors,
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
                false => Clock::Still,
            },
            config,
            due: None,
        }
    }

    /// The preview draws one moment at a time, for a film.
    #[allow(dead_code)]
    pub(crate) fn hold_at(&mut self, seconds: f32, cx: &mut Context<Self>) {
        self.clock = Clock::Held(seconds);
        cx.notify();
    }

    fn answer(&mut self, command: FlowHelloCommand, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // No button answers Enter: this opens by itself, and could catch the send of a message.
        if event.keystroke.key.as_str() == "escape" {
            self.answer(FlowHelloCommand::Close, window, cx);
            cx.stop_propagation();
        }
    }

    /// Seconds since the picture started, `None` while it stands still.
    fn played(&mut self) -> Option<f32> {
        match self.clock {
            Clock::Still => None,
            Clock::Held(seconds) => Some(seconds),
            Clock::Since(start) => Some(start.elapsed().as_secs_f32()),
            Clock::Waiting => {
                self.clock = Clock::Since(Instant::now());
                Some(0.0)
            }
        }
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
        let played = self.played();
        let c = self.colors;
        if self.config.picture == FlowHelloPicture::Pair {
            let t = played.map_or(pair::LENGTH - 0.5, |played| played % pair::LENGTH);
            if played.is_some() {
                self.draw_again(0.0, window, cx);
            }
            return vec![pair::picture(&c, t)];
        }
        let (moment, next) = match played {
            Some(played) => story::playing(played),
            None => (story::still(), None),
        };
        if let Some(after) = next {
            self.draw_again(after, window, cx);
        }
        let (name, says) = story::LINES[moment.line];
        let line = div()
            .w_full()
            .h(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.0))
            .opacity(moment.line_opacity.min(moment.opacity))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.text))
                    .child(name),
            )
            .child(div().text_color(hsla(c.muted)).child(words::tr_text(says)));
        vec![picture(&c, &moment), line.into_any_element()]
    }
}

impl Render for GpuiFlowHelloModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picture = self.render_picture(window, cx);
        let p = self.config.palette;
        let kind = self.config.kind;
        let classic = modal_action_button(
            &p,
            "flow-hello-classic",
            kind.classic(),
            None,
            ModalButtonTone::Neutral,
            false,
            |this: &mut Self, window, cx| this.answer(FlowHelloCommand::Classic, window, cx),
            cx,
        );
        let flow = modal_action_button(
            &p,
            "flow-hello-flow",
            kind.flow(),
            None,
            ModalButtonTone::Primary,
            false,
            |this: &mut Self, window, cx| this.answer(FlowHelloCommand::Flow, window, cx),
            cx,
        );
        let inner = v_flex()
            .w_full()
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
            )
            .child(modal_footer(vec![classic, flow]));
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
                v_flex()
                    .size_full()
                    .p(px(PAD))
                    .on_children_prepainted(self.fit.listener(2.0 * PAD))
                    .child(inner),
            )
    }
}

impl ModalCornerClose for GpuiFlowHelloModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(FlowHelloCommand::Close, window, cx);
    }
}
