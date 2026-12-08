//! "Ghostex in one minute": a one-page tour of the ideas a new user meets first (chats,
//! coordinators, Autopilot, Boosts, Live pages).
//!
//! Shown once when setup finishes and any time from Help's "Ghostex in one minute" row
//! (`app/ghostex_tour.rs`). Neutral monochrome like the other intro modals: a title, five rows
//! with an icon, a name and one line each, then "Watch the 3-minute tour" (the intro video setup
//! plays) and "Got it". Closes via Got it, Escape or the window's corner close button. Bare Enter
//! is never bound so it cannot steal a chat submit.
//!
//! CDXC:ExplainGhostex 2026-12-08 DECISION:
//! The user picked "Hover text and a one-page tour" on the explain-the-app page, then answered the
//! tour's page: the tour links only the 3-minute video (Q832, no new videos and no interview
//! link), and the phone shows the same five rows once after its first computer is added (Q833,
//! the phone's `GhostexTourScreen`). Keep the words here and on the phone the same.

use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div, px, svg,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const GHOSTEX_TOUR_MODAL_WIDTH: f32 = 500.0;
pub(crate) const GHOSTEX_TOUR_MODAL_INITIAL_HEIGHT: f32 = 560.0;

pub(crate) const GHOSTEX_TOUR_TITLE: &str = "Ghostex in one minute";
const SUBTITLE: &str = "Five ideas you'll meet on day one.";

/// The intro video setup plays (window/onboarding/intro_video.rs `INTRO_VIDEO_ID`).
pub(crate) const GHOSTEX_TOUR_VIDEO_URL: &str = "https://www.youtube.com/watch?v=QzjFB4J6-8E";

/// Icon, name and one line for each idea, in reading order.
const CARDS: [(&str, &str, &str); 5] = [
    (
        "titlebar/message.svg",
        "Chats",
        "Each agent works in its own chat, on this computer or another one. The sidebar lists them by project.",
    ),
    (
        "titlebar/coordinator-crown.svg",
        "Coordinators",
        "One chat that runs other agents for you and tells you when they're done.",
    ),
    (
        "titlebar/plane.svg",
        "Autopilot",
        "Approves agents' requests and continues them when they stop. Off until you turn it on.",
    ),
    (
        "titlebar/sparkles.svg",
        "Boosts",
        "One-click extras for your next message: a Live page, a chart, a browser run. Type * in the chat box.",
    ),
    (
        "titlebar/file-type-html.svg",
        "Live pages",
        "Pages agents make to show their work and ask you things. They wait in your Inbox.",
    ),
];

/// What the tour asks the host to do.
pub(crate) enum GhostexTourCommand {
    /// Opens the 3-minute intro video in the browser; the tour stays open.
    WatchVideo,
    /// Got it, Escape, or corner close.
    Dismiss,
}

pub(crate) type GhostexTourHost = Rc<dyn Fn(GhostexTourCommand, &mut App)>;

pub(crate) struct GhostexTourModalConfig {
    pub(crate) palette: ModalPalette,
}

pub(crate) struct GpuiGhostexTourModalWindow {
    host: GhostexTourHost,
    palette: ModalPalette,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiGhostexTourModalWindow {
    pub(crate) fn new(
        config: GhostexTourModalConfig,
        host: GhostexTourHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            palette: config.palette,
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(GhostexTourCommand::Dismiss, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Never bind bare Enter: this modal auto-focuses on open and could swallow a prompt submit.
        if event.keystroke.key.as_str() == "escape" {
            self.dismiss(window, cx);
            cx.stop_propagation();
        }
    }

    fn render_header(&self) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(36.0))
                    .flex_shrink_0()
                    .rounded(px(10.0))
                    .bg(hsla(p.raised))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("titlebar/ghostex.svg")
                            .size(px(19.0))
                            .text_color(hsla(p.foreground)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .line_height(px(23.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(GHOSTEX_TOUR_TITLE),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(hsla(p.muted))
                            .child(SUBTITLE),
                    ),
            )
            .into_any_element()
    }

    fn render_cards(&self) -> AnyElement {
        let p = self.palette;
        v_flex()
            .w_full()
            .rounded(px(12.0))
            .bg(hsla(p.panel))
            .border_1()
            .border_color(hsla(p.hairline))
            .children(CARDS.iter().enumerate().map(|(index, (icon, name, line))| {
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(12.0))
                    .px(px(14.0))
                    .py(px(11.0))
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(hsla(p.hairline))
                    })
                    .child(
                        svg()
                            .path(*icon)
                            .size(px(16.0))
                            .mt(px(1.0))
                            .flex_shrink_0()
                            .text_color(hsla(p.muted)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .line_height(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.foreground))
                                    .child(*name),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(p.muted))
                                    .child(*line),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let primary_fills = p.primary_button_fills();
        let quiet_fills = neutral_button_fills(p.light);

        let video = div()
            .id("ghostex-tour-video")
            .role(gpui::Role::Button)
            .aria_label("Watch the 3-minute tour")
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .text_color(hsla(p.muted))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(quiet_fills.rest)))
            .active(move |style| style.bg(hsla(quiet_fills.hover)))
            .on_click(cx.listener(|this, _, _window, cx| {
                (this.host)(GhostexTourCommand::WatchVideo, cx);
            }))
            .child(
                svg()
                    .path("titlebar/player-play.svg")
                    .size(px(13.0))
                    .text_color(hsla(p.muted)),
            )
            .child("Watch the 3-minute tour");

        let done = div()
            .id("ghostex-tour-done")
            .role(gpui::Role::Button)
            .aria_label("Got it")
            .h(px(34.0))
            .px(px(18.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .bg(hsla(primary_fills.rest))
            .text_color(hsla(p.primary_button_text()))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(primary_fills.hover)))
            .active(move |style| style.bg(hsla(primary_fills.pressed)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.dismiss(window, cx);
            }))
            .child("Got it");

        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(video)
            .child(done)
            .into_any_element()
    }
}

impl Render for GpuiGhostexTourModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let top_pad = 22.0;
        let side_pad = 22.0;
        let bottom_pad = 18.0;

        let inner = v_flex()
            .w_full()
            .gap(px(14.0))
            .child(self.render_header())
            .child(self.render_cards())
            .child(self.render_actions(cx));

        div()
            .id("ghostex-gpui-ghostex-tour")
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
                v_flex()
                    .size_full()
                    .pt(px(top_pad))
                    .px(px(side_pad))
                    .pb(px(bottom_pad))
                    .on_children_prepainted(self.fit.listener(top_pad + bottom_pad))
                    .child(inner),
            )
    }
}

impl ModalCornerClose for GpuiGhostexTourModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(window, cx);
    }
}
