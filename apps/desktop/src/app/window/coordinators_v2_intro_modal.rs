//! First-launch desktop modal announcing Coordinators v2.
//!
//! Shown once on startup only to users who already have at least one open coordinator
//! (`app/coordinators_v2_intro.rs`). Uses pure neutral monochrome tokens, a two-line subtitle,
//! four headline numbers, and two buttons: "Look at the numbers"
//! (opens the shipped plain-language report Live page) and "Done". Closes via Done, Escape, or
//! the window's corner close button. Bare Enter is never bound so it cannot steal a chat submit.

use super::native_modal_kit::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div, px, svg,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const COORDINATORS_V2_INTRO_MODAL_WIDTH: f32 = 520.0;
pub(crate) const COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT: f32 = 520.0;

const TITLE: &str = "Meet Coordinators v2";
const SUBTITLE: &str = "Coordinators are lighter, quieter, and keep your Inbox up to date without waking up for every small step.";
const FOOTER_NOTE: &str = "Existing coordinators stay on v1 until you convert them. Click Upgrade to v2 inside any coordinator's chat toolbar whenever you are ready.";

/// CDXC:Coordinators 2026-12-07 DECISION:
/// User: "i don't like the subtitles here, please make them not talk about the tests we ran, should be about the performance improvement in general show numbers but don't explain in depth". Each title keeps its headline number; each subtitle is one short sentence about the general improvement with at most one number and no trials or before/after detail, which stays on the "Look at the numbers" page (server/src/coordinators/v2_numbers_page.rs).
const BENEFITS: [(&str, &str, &str); 4] = [
    (
        "titlebar/bolt.svg",
        "68% fewer coordinator tokens",
        "Coordinators use about a third of the tokens and wake up far less often.",
    ),
    (
        "titlebar/checkbox.svg",
        "100% of active tasks tracked",
        "Everything being worked on shows up in Being built by itself, and finished work lands quietly.",
    ),
    (
        "titlebar/file.svg",
        "0 broken Live pages slipped through",
        "Pages are checked before they reach you and arrive in your Inbox right away.",
    ),
    (
        "titlebar/book.svg",
        "76% shorter rulebook",
        "A much shorter rulebook keeps coordinators focused, and your own changes never block updates.",
    ),
];

/// What the Coordinators v2 announcement modal asks the host to do.
pub(crate) enum CoordinatorsV2IntroCommand {
    /// Opens the shipped plain-language "Look at the numbers" Live page.
    LookAtNumbers,
    /// Done, Escape, or corner close: closes the modal permanently.
    Dismiss,
}

pub(crate) type CoordinatorsV2IntroHost = Rc<dyn Fn(CoordinatorsV2IntroCommand, &mut App)>;

pub(crate) struct CoordinatorsV2IntroModalConfig {
    pub(crate) palette: ModalPalette,
}

pub(crate) struct GpuiCoordinatorsV2IntroModalWindow {
    host: CoordinatorsV2IntroHost,
    palette: ModalPalette,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiCoordinatorsV2IntroModalWindow {
    pub(crate) fn new(
        config: CoordinatorsV2IntroModalConfig,
        host: CoordinatorsV2IntroHost,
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

    fn look_at_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(CoordinatorsV2IntroCommand::LookAtNumbers, cx);
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(CoordinatorsV2IntroCommand::Dismiss, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Never bind bare Enter: this modal auto-focuses on open and could swallow a prompt submit.
        if event.keystroke.key.as_str() == "escape" {
            self.dismiss(window, cx);
            cx.stop_propagation();
        }
    }

    fn render_benefits(&self) -> AnyElement {
        let p = self.palette;
        v_flex()
            .w_full()
            .gap(px(10.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(hsla(p.panel))
            .border_1()
            .border_color(hsla(p.hairline))
            .children(BENEFITS.iter().map(|(icon, heading, body)| {
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(28.0))
                            .mt(px(1.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(hsla(p.raised))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(*icon)
                                    .size(px(14.0))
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
                                    .text_size(px(13.0))
                                    .line_height(px(17.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.foreground))
                                    .child(*heading),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(17.5))
                                    .text_color(hsla(p.muted))
                                    .child(*body),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let primary_fills = p.primary_button_fills();
        let secondary_fills = neutral_button_fills(p.light);

        let numbers = div()
            .id("coordinators-v2-intro-numbers")
            .role(gpui::Role::Button)
            .aria_label("Look at the numbers")
            .h(px(36.0))
            .px(px(14.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .bg(hsla(secondary_fills.rest))
            .border_1()
            .border_color(hsla(p.hairline))
            .text_color(hsla(p.foreground))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(secondary_fills.hover)))
            .active(move |style| style.bg(hsla(secondary_fills.pressed)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.look_at_numbers(window, cx);
            }))
            .child("Look at the numbers");

        let done = div()
            .id("coordinators-v2-intro-done")
            .role(gpui::Role::Button)
            .aria_label("Done")
            .h(px(36.0))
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
            .child(ghostex_i18n::tr("Done"));

        h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .mt(px(2.0))
            .child(numbers)
            .child(done)
            .into_any_element()
    }
}

impl Render for GpuiCoordinatorsV2IntroModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let top_pad = 26.0;
        let side_pad = 26.0;
        let bottom_pad = 22.0;

        let crown = div()
            .size(px(44.0))
            .rounded(px(12.0))
            .bg(hsla(p.raised))
            .border_1()
            .border_color(hsla(p.hairline))
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path("titlebar/coordinator-crown-points.svg")
                    .size(px(22.0))
                    .text_color(hsla(p.foreground)),
            );

        let inner = v_flex()
            .w_full()
            .items_center()
            .gap(px(15.0))
            .child(crown)
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(21.0))
                            .line_height(px(26.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(TITLE),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(405.0))
                            .text_center()
                            .text_size(px(13.5))
                            .line_height(px(20.0))
                            .text_color(hsla(p.muted))
                            .child(SUBTITLE),
                    ),
            )
            .child(self.render_benefits())
            .child(
                div()
                    .w_full()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(hsla(p.hairline))
                    .text_center()
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .child(FOOTER_NOTE),
            )
            .child(self.render_actions(cx));

        div()
            .id("ghostex-gpui-coordinators-v2-intro")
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

impl ModalCornerClose for GpuiCoordinatorsV2IntroModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(window, cx);
    }
}
