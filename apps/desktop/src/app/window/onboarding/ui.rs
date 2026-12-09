//! The pieces every onboarding screen is built from, in the look of Settings and the other app
//! dialogs (`native_modal_kit`): the screen title, the big buttons, the agent logo, the card a
//! choice sits on, the info icon that shows on hover, and the step marks at the top.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    BoundPress, ICON_LOADER, ModalButtonTone, ModalPalette, PressExt as _, css_mix,
    destructive_button_fills, hsla, modal_icon, neutral_button_fills, rgba_of, ui_focus_ring_inset,
};
use super::super::settings_modal::fields::row::wrapped_tooltip_text;
use super::model::AgentFace;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Div, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Transformation, div, px, radians, rgb, svg,
};
use std::time::Duration;

/// The screen title: one size up from a dialog's, since it is the only heading on the screen.
pub(super) const TITLE_SIZE: f32 = 22.0;
/// The footer's buttons: taller than a dialog's 32px.
pub(super) const BUTTON_HEIGHT: f32 = 40.0;
const BUTTON_MIN_WIDTH: f32 = 128.0;
const INFO_ICON: &str = "modals/settings/info-circle.svg";

pub(super) fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(TITLE_SIZE))
        .line_height(px(TITLE_SIZE * 1.3))
        .font_weight(FontWeight::SEMIBOLD)
        .child(tr_text(text))
}

pub(super) fn subtitle(p: &ModalPalette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.muted))
        .child(tr_text(text))
}

/// The info icon behind which a card or row keeps its explanation: hidden until the pointer is on
/// the card or row named by `group`.
///
/// CDXC:Onboarding 2026-12-09 DECISION:
/// User (onboarding v2 brief): "Less text: any explanation goes in a tooltip behind an info icon. The icon appears when you hover that card or setting." The same hover-revealed icon Settings rows use (CDXC:Settings 2026-09-09 in settings_modal/fields/row.rs).
pub(super) fn info_icon(
    p: &ModalPalette,
    id: impl Into<SharedString>,
    group: impl Into<SharedString>,
    text: impl Into<SharedString>,
) -> AnyElement {
    let id: SharedString = id.into();
    div()
        .id(id.clone())
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .opacity(0.0)
        .group_hover(group.into(), |this| this.opacity(1.0))
        .aria_label(SharedString::from("More info"))
        .child(modal_icon(INFO_ICON, 16.0, p.muted))
        .tooltip(wrapped_tooltip_text(text))
        .into_any_element()
}

/// An info icon that always shows (a line of its own, where there is no card to hover).
pub(super) fn info_icon_shown(
    p: &ModalPalette,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
) -> AnyElement {
    let id: SharedString = id.into();
    div()
        .id(id)
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .aria_label(SharedString::from("More info"))
        .child(modal_icon(INFO_ICON, 16.0, p.muted))
        .tooltip(wrapped_tooltip_text(text))
        .into_any_element()
}

/// The agent's logo in its brand colour.
pub(super) fn agent_logo(agent: &AgentFace, size: f32, p: &ModalPalette) -> AnyElement {
    let color = agent.brand.map(rgb).unwrap_or(p.foreground);
    svg()
        .path(SharedString::from(format!(
            "agent-icons/{}.svg",
            agent.icon
        )))
        .size(px(size))
        .flex_none()
        .text_color(hsla(color))
        .into_any_element()
}

/// The square tile a logo sits on.
pub(super) fn logo_tile(agent: &AgentFace, tile: f32, p: &ModalPalette) -> Div {
    div()
        .flex_none()
        .size(px(tile))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(hsla(p.raised))
        .child(agent_logo(agent, tile * 0.55, p))
}

/// A card that is one choice on a screen: the section panel's fill and hairline, a hover wash, the
/// picked fill (CDXC:DesignSystem 2026-12-09 on `ModalPalette::card_picked_fill`), a keyboard
/// stop with the one focus ring, and `group` for its info icon.
pub(super) fn choice_card(
    p: &ModalPalette,
    id: impl Into<SharedString>,
    group: impl Into<SharedString>,
    picked: bool,
    press: BoundPress,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let rest = if picked {
        p.card_picked_fill()
    } else {
        p.panel
    };
    let hover = css_mix(p.foreground, 0.04, rest);
    let ring = p.focus_border;
    div()
        .id(id.clone())
        .group(group.into())
        .relative()
        .rounded(px(10.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(rest))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        .role(gpui::Role::RadioButton)
        .aria_label(id)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| {
            this.border_color(hsla(ring))
                .shadow(ui_focus_ring_inset(ring))
        })
        .on_bound_press(press)
}

/// A footer button: 40px tall, at least 128px wide, the kit's filled tones (CDXC:AppModal
/// 2026-10-14 on `neutral_button_fills`), with a spinner while `busy`.
pub(super) fn big_button(
    p: &ModalPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    tone: ModalButtonTone,
    busy: bool,
    disabled: bool,
    press: BoundPress,
) -> AnyElement {
    let label: SharedString = tr_text(label);
    let (fills, text) = match tone {
        ModalButtonTone::Neutral => (neutral_button_fills(p.light), p.foreground),
        ModalButtonTone::Primary => (p.primary_button_fills(), p.primary_button_text()),
        ModalButtonTone::Danger => (destructive_button_fills(p.light), p.destructive),
    };
    let ring = p.focus_border;
    let inactive = disabled || busy;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .accessibility_id(id)
        .flex_none()
        .min_w(px(BUTTON_MIN_WIDTH))
        .h(px(BUTTON_HEIGHT))
        .px(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(hsla(fills.rest))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(text))
        .whitespace_nowrap()
        .when(disabled, |this| this.opacity(0.5))
        .when(!inactive, move |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(fills.hover)))
                .active(move |this| this.bg(hsla(fills.pressed)))
                .focusable()
                .tab_stop(true)
                .focus_visible(move |this| {
                    this.border_color(hsla(ring))
                        .shadow(ui_focus_ring_inset(ring))
                })
                .on_bound_press(press)
        })
        .when(busy, |this| this.child(spinner(text, 15.0)))
        .child(label)
        .into_any_element()
}

/// A text link button (Open the page again, Cancel next to a running sign-in).
pub(super) fn link_button(
    p: &ModalPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    press: BoundPress,
) -> AnyElement {
    let label: SharedString = tr_text(label);
    let hover = p.foreground;
    let ring = p.focus_border;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .text_size(px(13.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(p.muted))
        .cursor_pointer()
        .hover(move |this| this.text_color(hsla(hover)))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| this.shadow(ui_focus_ring_inset(ring)))
        .on_bound_press(press)
        .child(label)
        .into_any_element()
}

/// A turning loader icon.
pub(super) fn spinner(color: gpui::Rgba, size: f32) -> AnyElement {
    modal_icon(ICON_LOADER, size, color)
        .with_animation(
            SharedString::from(format!("onboarding-spinner-{size}")),
            Animation::new(Duration::from_millis(900)).repeat(),
            |svg, delta| {
                svg.with_transformation(Transformation::rotate(radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// The step marks at the top: one short bar per step, the ones reached filled.
pub(super) fn step_marks(p: &ModalPalette, step: usize, count: usize) -> AnyElement {
    div()
        .id("onboarding-steps")
        .flex()
        .gap(px(6.0))
        .aria_label(SharedString::from(format!("Step {step} of {count}")))
        .children((1..=count).map(|index| {
            div()
                .w(px(28.0))
                .h(px(4.0))
                .rounded_full()
                .bg(hsla(if index <= step {
                    rgba_of(p.foreground, 0.85)
                } else {
                    rgba_of(p.foreground, 0.14)
                }))
        }))
        .into_any_element()
}

/// A round mark for the picked one of a list (Permissions).
pub(super) fn radio_mark(p: &ModalPalette, picked: bool) -> AnyElement {
    div()
        .flex_none()
        .size(px(18.0))
        .rounded_full()
        .border_1()
        .border_color(hsla(if picked {
            p.foreground
        } else {
            rgba_of(p.foreground, 0.35)
        }))
        .flex()
        .items_center()
        .justify_center()
        .when(picked, |this| {
            this.child(div().size(px(9.0)).rounded_full().bg(hsla(p.foreground)))
        })
        .into_any_element()
}

/// The mark at the end of a card that can be one of several picked (Pick your agents): a filled
/// circle with a check when picked, an empty ring when not.
pub(super) fn check_mark(p: &ModalPalette, picked: bool, size: f32) -> AnyElement {
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .border_1()
        .border_color(hsla(if picked {
            p.foreground
        } else {
            rgba_of(p.foreground, 0.35)
        }))
        .when(picked, |this| this.bg(hsla(p.foreground)))
        .flex()
        .items_center()
        .justify_center()
        .when(picked, |this| {
            this.child(modal_icon(
                "modals/settings/check.svg",
                size * 0.65,
                p.surface,
            ))
        })
        .into_any_element()
}

/// A small status mark: a check (done), the loader (running) or a warning.
pub(super) enum Mark {
    Done,
    Busy,
    Warning,
}

pub(super) fn status_mark(p: &ModalPalette, mark: Mark, size: f32) -> AnyElement {
    match mark {
        Mark::Done => modal_icon("modals/settings/circle-check.svg", size, p.success)
            .flex_none()
            .into_any_element(),
        Mark::Busy => spinner(p.muted, size),
        Mark::Warning => modal_icon("modals/settings/alert-triangle.svg", size, p.muted)
            .flex_none()
            .into_any_element(),
    }
}
