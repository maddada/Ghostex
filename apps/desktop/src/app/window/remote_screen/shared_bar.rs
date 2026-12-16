//! The thin bar across the top of the Ghostex window while someone sees this computer's screen
//! (the user's pick Q667, CDXC:RemoteScreen 2026-12-06 in app/remote_screen_state.rs), and the
//! locked strip above a remote screen window's screen (window.rs). Drawn from what is passed in,
//! so the preview binary draws the same pieces.

use gpui::{
    AnyElement, App, ClickEvent, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::h_flex;

/// The locked strip's height above a remote screen window's screen.
pub(crate) const LOCKED_STRIP_HEIGHT: f32 = 44.0;

/// The bar's height: one line of text and a compact button.
pub(crate) const SHARED_BAR_HEIGHT: f32 = 30.0;

/// The bar's colours: the window chrome's text, its muted text and its hover wash.
pub(crate) struct SharedBarColors {
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) wash: Hsla,
}

/// "Your screen is shared with <viewer>" and Stop sharing. `leading` keeps the text clear of the
/// Mac's traffic lights.
pub(crate) fn shared_screen_bar(
    viewer: &str,
    colors: SharedBarColors,
    leading: f32,
    on_stop: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let SharedBarColors { text, muted, wash } = colors;
    h_flex()
        .id("remote-screen-shared-bar")
        .flex_none()
        .w_full()
        .h(px(SHARED_BAR_HEIGHT))
        .pl(px(leading))
        .pr(px(8.0))
        .gap(px(8.0))
        .items_center()
        .bg(wash)
        .border_b_1()
        .border_color(text.opacity(0.12))
        .text_size(px(12.5))
        .child(div().flex_none().size(px(7.0)).rounded_full().bg(text))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_none()
                        .text_color(text)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Your screen is shared"),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(muted)
                        // A device's name often holds its owner's name: Broadcast mode leaves it
                        // out (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
                        .child(if crate::app::screenshot_mode::screenshot_mode_on() {
                            ghostex_i18n::tr("with another device").to_string()
                        } else {
                            format!("with {viewer}")
                        }),
                ),
        )
        .child(
            div()
                .id("remote-screen-stop-sharing")
                .flex_none()
                .h(px(22.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .border_1()
                .border_color(text.opacity(0.18))
                .text_color(text)
                .font_weight(gpui::FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(move |this| this.bg(text.opacity(0.08)))
                .child("Stop sharing")
                .on_click(on_stop),
        )
        .into_any_element()
}

/// "This computer is locked": the strip above the screen while its lock screen is up (the phone's
/// words, apps/mobile/app/src/copy.ts `lockedTitle`, `lockedBody`).
pub(crate) fn locked_strip() -> gpui::Div {
    div()
        .flex_none()
        .w_full()
        .h(px(LOCKED_STRIP_HEIGHT))
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .bg(rgb(0x1c1c1c))
        .border_b_1()
        .border_color(rgb(0x2e2e2e))
        .text_size(px(13.0))
        .child(
            div()
                .flex_none()
                .text_color(rgb(0xe6e6e6))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("This computer is locked"),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(rgb(0x9a9da6))
                .child("Unlock it to keep viewing. The screen comes back on its own."),
        )
}
