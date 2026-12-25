//! The voice panel's talk controls: the icon-only hold button beside Mute, the Space keycap in the
//! header, and the strip between the transcript and the buttons that shows Stop talking and the
//! short hints ("Unmute to talk"). Depends only on gpui and gpui-component, so the preview binary
//! (`src/bin/native_modal_demo/voice_panel.rs`) draws the same controls.
//!
//! CDXC:VoiceMode 2026-10-24 DECISION: User, on the push-to-talk page: "i want to not have buttons change when "stop talking" appears while agent is talking. we need to show that as a pill bottom centered below the chat but above the buttons at the bottom that exist now (shouldn't shift things) but this new pill shouldn't cover the chat text also". Stop talking is a pill centred in a strip of its own, always kept between the transcript and the buttons during a call, so it covers no caption and moves no button; the buttons stay Mute, the hold button and Hang up for the whole call. SEE-ALSO: the phone's `apps/mobile/app/src/voice/VoiceStopPill.tsx`.
//! CDXC:VoiceMode 2026-10-24 DECISION: User: "The button on the computer is the tiny icon-only one beside Mute" (the push-to-talk page). The hold button is a 28px icon-only button right after Mute, with a waveform icon so it doesn't read as Mute's microphone; its tooltip names it and its keys.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, rgba, svg,
};
use gpui_component::h_flex;

pub(crate) const ICON_HOLD_TO_TALK: &str = "titlebar/hold-to-talk.svg";
pub(crate) const ICON_STOP_TALKING: &str = "titlebar/player-stop.svg";
/// The strip between the transcript and the buttons, kept for the whole call so nothing moves when
/// Stop talking or a hint shows in it.
pub(crate) const STATUS_STRIP_HEIGHT: f32 = 32.0;

/// The colours the controls take from the panel.
#[derive(Clone, Copy)]
pub(crate) struct ControlColors {
    pub(crate) ink: Hsla,
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) border: Hsla,
    pub(crate) background: Hsla,
    /// A neutral button's fill: the frosted dialogs' raised wash under window glass.
    pub(crate) raised: Hsla,
}

/// How the hold button looks, from what holding would do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HoldLook {
    /// Holding talks (a push-to-talk call) or unmutes (a muted Regular call).
    Ready,
    /// It is held.
    Held,
    /// Holding does nothing now: a muted push-to-talk call (Mute wins), a Regular call that
    /// already listens, or a call still connecting.
    Unavailable,
}

/// The hold button's tooltip: what holding does now, with Space as its key, and the Hold to Talk
/// hotkey (`holdToTalk`, no default key) on a row of its own when the user set one.
///
/// CDXC:Tooltips 2026-12-06 DECISION: User, of tooltips that put two keys or actions on one line: "put those on 2 lines please. check other places where we have similar please and fix those too." The hold button's "Hold to talk (Space or ⌃⌥Space)" text becomes the title with a Space key cap, and the hotkey a "While typing" row with its own caps (`Tooltip::row`), since it is the key that still works while a text field has the keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HoldTip {
    pub(crate) label: SharedString,
    pub(crate) hotkey: Option<SharedString>,
}

/// What the strip between the transcript and the buttons shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StripContent {
    Empty,
    /// The agent is speaking: a Stop talking pill.
    StopTalking,
    /// A short note ("Hold to talk, then let go to send", "Unmute to talk").
    Hint(SharedString),
}

fn icon(path: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg().size(px(size)).path(path).text_color(color)
}

/// The icon-only hold button. `on_press` runs on the mouse-down; the release is the panel's own
/// window-wide mouse-up, so letting go anywhere ends the hold.
pub(crate) fn hold_button(
    look: HoldLook,
    tooltip: HoldTip,
    colors: ControlColors,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    // Neutral like the app's primary buttons (CDXC:DesignSystem 2026-12-09 on panel.rs
    // `state_color`): the ink at the primary fill, one hover wash brighter, pressed while held.
    let wash = crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA;
    let (fill, hover, foreground): (Hsla, Hsla, Hsla) = match look {
        HoldLook::Ready => (
            colors.ink.opacity(0.2),
            colors.ink.opacity(0.2 + wash),
            colors.text,
        ),
        HoldLook::Held => (
            colors.ink.opacity(0.32),
            colors.ink.opacity(0.32),
            colors.text,
        ),
        HoldLook::Unavailable => (colors.raised, colors.raised, colors.muted.opacity(0.7)),
    };
    let held = look == HoldLook::Held;
    let label = tooltip.label.clone();
    div()
        .id("voice-panel-hold-to-talk")
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(28.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        // The panel's other buttons' radius (`RESOURCE_CONTROL_RADIUS`, which this file can't name
        // because the preview binary compiles it too).
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
        .bg(fill)
        .cursor_default()
        .when(look == HoldLook::Unavailable, |this| {
            this.border_1().border_color(colors.border)
        })
        .when(held, |this| {
            this.border_2().border_color(colors.ink.opacity(0.24))
        })
        .hover(move |this| this.bg(hover))
        .tooltip(move |window, cx| {
            use gpui_component::tooltip::TooltipRow;
            crate::app::screenshot_mode::tooltip(tooltip.label.clone())
                .keys("Space")
                .when_some(tooltip.hotkey.clone(), |tip, hotkey| {
                    tip.row(TooltipRow::new("While typing").keys(hotkey))
                })
                .build(window, cx)
        })
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            on_press(window, cx);
        })
        .on_mouse_up(MouseButton::Left, |_: &MouseUpEvent, window, _| {
            window.prevent_default();
        })
        .child(icon(ICON_HOLD_TO_TALK, 15.0, foreground))
        .into_any_element()
}

pub(crate) const ICON_MIC: &str = "titlebar/microphone.svg";
pub(crate) const ICON_MIC_OFF: &str = "titlebar/microphone-off.svg";
pub(crate) const ICON_VOICE: &str = "titlebar/volume.svg";
pub(crate) const ICON_VOICE_OFF: &str = "titlebar/volume-off.svg";

/// The microphone toggle's icon and tooltip: the icon shows the state, the tooltip what a click does.
pub(crate) fn mic_toggle(muted: bool) -> (&'static str, &'static str) {
    if muted {
        (ICON_MIC_OFF, "Unmute microphone")
    } else {
        (ICON_MIC, "Mute microphone")
    }
}

/// The agent's voice toggle's icon and tooltip.
pub(crate) fn voice_toggle(voice_muted: bool) -> (&'static str, &'static str) {
    if voice_muted {
        (ICON_VOICE_OFF, "Unmute voice")
    } else {
        (ICON_VOICE, "Mute voice")
    }
}

/// One of the panel's two mute toggles (the microphone and the agent's voice): 28px and icon only
/// like the hold button, its icon and tooltip following the state. On (muted), it takes a soft red
/// tint with a red icon, readable on window glass without a dark fill. `on_click` runs on the
/// release over it, as the panel's other buttons do.
pub(crate) fn toggle_button(
    id: &'static str,
    icon_path: &'static str,
    tooltip: SharedString,
    on: bool,
    colors: ControlColors,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let red: Hsla = rgba(0xef4444ff).into();
    let (fill, hover, border, foreground) = if on {
        (
            red.opacity(0.16),
            red.opacity(0.24),
            red.opacity(0.5),
            rgba(0xf87171ff).into(),
        )
    } else {
        (
            colors.raised,
            colors.ink.opacity(0.13),
            colors.border,
            colors.text,
        )
    };
    let on_click = std::rc::Rc::new(on_click);
    let label = tooltip.clone();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(28.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
        .border_1()
        .border_color(border)
        .bg(fill)
        .cursor_default()
        .hover(move |this| this.bg(hover))
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
        })
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_mouse_up(MouseButton::Left, {
            let on_click = on_click.clone();
            move |_: &MouseUpEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                on_click(window, cx);
            }
        })
        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
            on_click(window, cx)
        })
        .child(icon(icon_path, 15.0, foreground))
        .into_any_element()
}

/// The header's key hint: "Space" while Space would hold Talk, lit while it is held.
pub(crate) fn keycap(text: &'static str, lit: bool, colors: ControlColors) -> AnyElement {
    let label = crate::hotkey_label::key_cap_label(text);
    let outlined = crate::hotkey_label::is_outlined_label(&label);
    div()
        .flex_none()
        .h(px(16.0))
        .flex()
        .items_center()
        .when(!outlined, |this| {
            this.px(px(5.0))
                .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                .border_1()
                .border_b_2()
                .border_color(if lit {
                    colors.text.opacity(0.7)
                } else {
                    colors.border
                })
                .when(lit, |this| this.bg(colors.ink.opacity(0.12)))
        })
        .text_size(px(crate::hotkey_label::key_text_size(11.0)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if lit { colors.text } else { colors.muted })
        .child(label)
        .into_any_element()
}

/// The strip between the transcript and the buttons, always `STATUS_STRIP_HEIGHT` tall during a
/// call; Stop talking and the hints show centred in it.
pub(crate) fn status_strip(
    content: StripContent,
    colors: ControlColors,
    on_stop: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let pill = match content {
        StripContent::Empty => None,
        StripContent::StopTalking => Some(
            h_flex()
                .id("voice-panel-stop-talking")
                .role(gpui::Role::Button)
                .aria_label(SharedString::new_static("Stop talking"))
                .h(px(24.0))
                .px(px(10.0))
                .gap(px(5.0))
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(colors.border)
                .bg(colors.background)
                .text_size(px(12.0))
                .text_color(colors.text)
                .cursor_default()
                .hover(move |this| this.bg(colors.ink.opacity(0.10)))
                .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    on_stop(window, cx);
                })
                .child(icon(ICON_STOP_TALKING, 12.0, colors.text))
                .child("Stop talking")
                .into_any_element(),
        ),
        StripContent::Hint(text) => Some(
            h_flex()
                .h(px(24.0))
                .px(px(10.0))
                .items_center()
                .rounded_full()
                .bg(colors.ink.opacity(0.06))
                .text_size(px(12.0))
                .text_color(colors.text)
                .child(crate::app::screenshot_mode::masked_string(text.to_string()))
                .into_any_element(),
        ),
    };
    h_flex()
        .h(px(STATUS_STRIP_HEIGHT))
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .children(pill)
        .into_any_element()
}
