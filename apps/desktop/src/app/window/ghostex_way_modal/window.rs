//! "How Ghostex works": the explainer that opens once onboarding closes (app/onboarding_wrap_up.rs),
//! drawn in GPUI. A hero with a chat box that types the lines people say, the first chat step by
//! step, five ways people use Ghostex (each with what you'd type and the README picture of what
//! comes back) and one button to start. The sections are `sections.rs`.
//!
//! CDXC:Onboarding 2026-12-12 DECISION:
//! User, on the HTML Live page that opened after setup: "please make the pop up you show to explain how ghostex works not have all the buttons at the top there just should have an x button when i hover near the top of it please", and "please build this page using gpui not using html and make it really nice looking and explains ghostex well". So it is a native app modal, not a Live page: no ⋯, pin or minimize; the app modal frame's round X shows only while the pointer is in its top 80px or on the X (window/modal_window_frame.rs), and Escape closes it. Supersedes the 2026-12-09 Live page (server/src/ghostex_way_page.rs), which gxserver still serves to older apps.
//! SEE-ALSO: apps/desktop/src/app/onboarding_wrap_up.rs (opens it), apps/desktop/src/bin/native_modal_demo/ghostex_way.rs (preview).
use super::super::native_modal_kit::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, Div, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use std::rc::Rc;
use std::time::Duration;

pub(crate) const GHOSTEX_WAY_MODAL_WIDTH: f32 = 1000.0;
pub(crate) const GHOSTEX_WAY_MODAL_HEIGHT: f32 = 760.0;

/// The entrance: each piece fades in and rises this far, one after another.
///
/// CDXC:Onboarding 2026-12-12 DECISION:
/// User, on How Ghostex works: "i also want it to animate nicely please". It opens with a short staggered entrance: the hero's label, title, line, chat box and suggestions, then the rest, each fading in as it rises 12px (480ms, ease-out, 60ms apart, about 0.8s in all), and the corner X fades in and out (`ModalCornerCloseFade`). Every control works from the first frame. Reduce Motion, and Panel animations set to None, open it still: no entrance and no typing.
const ENTRANCE_RISE: f32 = 12.0;
const ENTRANCE_PIECE: Duration = Duration::from_millis(480);
const ENTRANCE_STAGGER: Duration = Duration::from_millis(60);

/// What the explainer asks the host to do.
pub(crate) enum GhostexWayCommand {
    /// Start using Ghostex, Escape or the corner X.
    Close,
}

pub(crate) type GhostexWayHost = Rc<dyn Fn(GhostexWayCommand, &mut App)>;

/// The lines the hero's chat box types, one after another.
const TYPED_PHRASES: [&str; 5] = [
    "live page: where is everything?",
    "show me options for the invite screen",
    "split this into threads and report back",
    "make a plan for the rest of offline mode",
    "tell me when it's done",
];

pub(crate) struct GpuiGhostexWayModalWindow {
    host: GhostexWayHost,
    pub(super) palette: ModalPalette,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    /// The hero's typing: which line, how much of it shows, and whether it is being erased.
    phrase: usize,
    shown: usize,
    erasing: bool,
    /// Opens with the entrance (`enter`).
    entrance: bool,
}

impl GpuiGhostexWayModalWindow {
    /// `motion`: the entrance and the typing chat box; false under Reduce Motion (and for the
    /// preview's still states).
    pub(crate) fn new(
        palette: ModalPalette,
        host: GhostexWayHost,
        motion: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        if motion {
            Self::start_typing(cx);
        }
        Self {
            host,
            palette,
            focus_handle,
            scroll: ScrollHandle::new(),
            phrase: 0,
            shown: TYPED_PHRASES[0].len(),
            erasing: true,
            entrance: motion,
        }
    }

    /// `piece`, the `order`th of the entrance, fading in as it rises into place.
    pub(super) fn enter(&self, id: &'static str, order: u32, piece: Div) -> AnyElement {
        if !self.entrance {
            return piece.into_any_element();
        }
        let delay = ENTRANCE_STAGGER * order;
        let total = delay + ENTRANCE_PIECE;
        let start = delay.as_secs_f32() / total.as_secs_f32();
        let ease = gpui::ease_out_quint();
        piece
            .relative()
            .with_animation(id, Animation::new(total), move |piece, delta| {
                let t = ((delta - start) / (1.0 - start)).clamp(0.0, 1.0);
                let shown = ease(t);
                piece.top(px(ENTRANCE_RISE * (1.0 - shown))).opacity(shown)
            })
            .into_any_element()
    }

    /// Types and erases the hero's lines until the window closes (the entity is dropped).
    fn start_typing(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut wait = Duration::from_millis(2600);
            loop {
                cx.background_executor().timer(wait).await;
                match this.update(cx, |this, cx| this.tick_typing(cx)) {
                    Ok(next) => wait = next,
                    Err(_) => break,
                }
            }
        })
        .detach();
    }

    fn tick_typing(&mut self, cx: &mut Context<Self>) -> Duration {
        let text = TYPED_PHRASES[self.phrase];
        let wait = if self.erasing {
            self.shown = self.shown.saturating_sub(1);
            if self.shown == 0 {
                self.erasing = false;
                self.phrase = (self.phrase + 1) % TYPED_PHRASES.len();
            }
            Duration::from_millis(22)
        } else {
            self.shown = (self.shown + 1).min(text.len());
            if self.shown >= text.len() {
                self.erasing = true;
                Duration::from_millis(1900)
            } else {
                Duration::from_millis(46)
            }
        };
        cx.notify();
        wait
    }

    /// The preview's `scroll-<points>` state: starts scrolled down that far.
    #[allow(dead_code)]
    pub(crate) fn preview_scroll_to(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll.set_offset(gpui::point(px(0.0), px(-y)));
        cx.notify();
    }

    pub(super) fn typed_text(&self) -> &'static str {
        let text = TYPED_PHRASES[self.phrase];
        // Every line is ASCII, so any length is a character boundary.
        &text[..self.shown.min(text.len())]
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(GhostexWayCommand::Close, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Never bind bare Enter: this window takes focus on open and could catch a chat submit.
        if event.keystroke.key.as_str() == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }
}

impl Render for GpuiGhostexWayModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let column = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(64.0))
            .pb(px(48.0))
            .px(px(56.0))
            .child(self.render_hero())
            .child(
                self.enter(
                    "ghostex-way-enter-rest",
                    5,
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(self.render_first_chat())
                        .child(self.render_ways())
                        .child(self.render_finish(cx)),
                ),
            );
        div()
            .id("ghostex-gpui-ghostex-way")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hsla(p.surface))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .id("ghostex-way-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(column),
            )
            .child(modal_edge_scrollbar(&self.scroll))
    }
}

impl ModalCornerClose for GpuiGhostexWayModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }
}
