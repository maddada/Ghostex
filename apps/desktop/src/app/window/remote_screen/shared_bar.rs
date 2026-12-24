//! The thin bar across the top of the Ghostex window while someone sees this computer's screen
//! (the user's pick Q667, CDXC:RemoteScreen 2026-12-06 in app/remote_screen_state.rs), and the
//! locked strip above a remote screen window's screen (window.rs). Drawn from what is passed in,
//! so the preview binary draws the same pieces.

use ghostex_i18n::tr;
use gpui::{
    AnyElement, App, ClickEvent, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgb,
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

/// Live sharing state rendered by [`shared_screen_bar`].
pub(crate) struct SharedBarState<'a> {
    /// The device that sees the screen; `None` while only an agent uses it.
    pub(crate) viewer: Option<&'a str>,
    pub(crate) other_viewers: usize,
    pub(crate) scope_label: Option<&'a str>,
    pub(crate) scope_is_window: bool,
    pub(crate) listening: bool,
    pub(crate) mic_active: bool,
    pub(crate) mic_muted_for_session: bool,
}

/// "Your screen is shared with <viewer> · Display 1" ("Your screen and sound are shared" while a
/// viewer has its sound on, "Your screen is used by an agent" while only an agent uses it), the
/// live microphone chip with this sharing's Mute/Unmute, and Stop sharing. `leading` keeps the text
/// clear of the Mac's traffic lights.
pub(crate) fn shared_screen_bar(
    state: SharedBarState<'_>,
    colors: SharedBarColors,
    leading: f32,
    on_toggle_mic_mute: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_stop: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let SharedBarColors { text, muted, wash } = colors;
    let masked = crate::app::screenshot_mode::screenshot_mode_on();
    let red: Hsla = rgb(0xef4444).into();
    let red_ink: Hsla = if text.l < 0.5 {
        rgb(0xb91c1c).into()
    } else {
        rgb(0xff9b9b).into()
    };

    let viewer = match state.viewer {
        Some(_) if masked => "another device",
        Some(viewer) => viewer,
        None => "an agent",
    };
    let (headline, mut detail) = match (state.viewer, state.other_viewers) {
        (None, _) => ("Your screen is used", format!("by {viewer}")),
        (Some(_), 0) if masked => (
            shared_words(state.listening),
            ghostex_i18n::tr("with another device").to_string(),
        ),
        (Some(_), 0) => (shared_words(state.listening), format!("with {viewer}")),
        (Some(_), 1) => (
            shared_words(state.listening),
            format!("with {viewer} and 1 other"),
        ),
        (Some(_), n) => (
            shared_words(state.listening),
            format!("with {viewer} and {n} others"),
        ),
    };
    if let Some(scope) = state.scope_label.filter(|s| !s.trim().is_empty()) {
        let shown_scope = if masked && state.scope_is_window {
            "Only one window"
        } else {
            scope
        };
        detail.push_str(" · ");
        detail.push_str(shown_scope);
    }

    let mic_live = state.mic_active && !state.mic_muted_for_session;
    let mic_speaker = if state.viewer.is_some() && !masked {
        viewer
    } else {
        "Another device"
    };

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
                        .child(headline),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(muted)
                        // A device's name often holds its owner's name: Broadcast mode leaves it
                        // out (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
                        .child(detail),
                ),
        )
        .children(mic_live.then(|| {
            h_flex()
                .id("remote-screen-mic-live")
                .flex_none()
                .h(px(22.0))
                .pl(px(7.0))
                .pr(px(9.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(6.0))
                .bg(red.opacity(0.18))
                .text_color(red_ink)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(
                    gpui::svg()
                        .path("titlebar/microphone.svg")
                        .size(px(13.0))
                        .text_color(red_ink),
                )
                .child(format!("{mic_speaker} is using the microphone"))
        }))
        .children(state.mic_muted_for_session.then(|| {
            h_flex()
                .id("remote-screen-mic-muted")
                .flex_none()
                .h(px(22.0))
                .pl(px(7.0))
                .pr(px(9.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(6.0))
                .bg(text.opacity(0.08))
                .text_color(muted)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child("Microphone muted")
        }))
        .children(
            (mic_live || state.mic_muted_for_session)
                .then_some(on_toggle_mic_mute)
                .flatten()
                .map(|on_toggle| {
                    let muted = state.mic_muted_for_session;
                    div()
                        .id(if muted {
                            "remote-screen-mic-unmute"
                        } else {
                            "remote-screen-mic-mute"
                        })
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
                        .child(if muted { "Unmute" } else { "Mute" })
                        .on_click(move |event, window, cx| on_toggle(event, window, cx))
                }),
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

fn shared_words(listening: bool) -> &'static str {
    if listening {
        "Your screen and sound are shared"
    } else {
        "Your screen is shared"
    }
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

/// The problem strip's height above a remote screen window's screen: a title line and two steps lines.
pub(crate) const PROBLEM_STRIP_HEIGHT: f32 = 76.0;

/// Copies the computer's report (Copied once clicked), for a bug report or an agent there.
fn copy_report_button(
    label: &'static str,
    copied: bool,
    on_copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let text = rgb(0xe6e6e6);
    div()
        .id("remote-screen-copy-fix-steps")
        .flex_none()
        .h(px(26.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(0x3a3a3a))
        .text_size(px(12.5))
        .text_color(text)
        .font_weight(gpui::FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|this| this.bg(rgb(0x262626)))
        .child(tr(if copied { "Copied" } else { label }))
        .on_click(on_copy)
        .into_any_element()
}

/// Above an open screen that works only in part ("You can watch <computer> but not control it"):
/// what to do on that computer, and Copy fix steps.
pub(crate) fn problem_strip(
    title: &str,
    steps: &str,
    copy: Option<(bool, impl Fn(&ClickEvent, &mut Window, &mut App) + 'static)>,
) -> gpui::Div {
    div()
        .flex_none()
        .w_full()
        .h(px(PROBLEM_STRIP_HEIGHT))
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .bg(rgb(0x1c1c1c))
        .border_b_1()
        .border_color(rgb(0x2e2e2e))
        .text_size(px(13.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_color(rgb(0xe6e6e6))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(crate::app::screenshot_mode::masked_string(
                            tr(title).to_string(),
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(0x9a9da6))
                        .line_height(px(18.0))
                        .line_clamp(2)
                        .child(crate::app::screenshot_mode::masked_string(
                            tr(steps).to_string(),
                        )),
                ),
        )
        .children(
            copy.map(|(copied, on_copy)| copy_report_button("Copy fix steps", copied, on_copy)),
        )
}

/// In place of the screen when it could not open or ended by itself: why, what to do, and Copy
/// report when the computer sent one.
pub(crate) fn problem_card(
    title: &str,
    steps: &str,
    copy: Option<(bool, impl Fn(&ClickEvent, &mut Window, &mut App) + 'static)>,
) -> gpui::Div {
    div()
        .max_w(px(560.0))
        .px(px(24.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.0))
        .text_center()
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(0xe6e6e6))
                .child(crate::app::screenshot_mode::masked_string(
                    tr(title).to_string(),
                )),
        )
        .when(!steps.is_empty(), |card| {
            card.child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(rgb(0x9a9da6))
                    .child(crate::app::screenshot_mode::masked_string(
                        tr(steps).to_string(),
                    )),
            )
        })
        .children(copy.map(|(copied, on_copy)| {
            div()
                .pt(px(6.0))
                .child(copy_report_button("Copy report", copied, on_copy))
        }))
}
