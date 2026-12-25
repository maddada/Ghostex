//! The pieces every onboarding screen is built from, in the look of Settings and the other app
//! dialogs (`native_modal_kit`): the screen title, the pill buttons, the round Back arrow, the
//! screen's icon, the agent logo, the card a choice sits on and the info icon that shows on hover.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    BoundPress, ICON_LOADER, MODAL_UI_FONT, ModalButtonTone, ModalPalette, PressExt as _, css_mix,
    destructive_button_fills, hsla, modal_icon, neutral_button_fills, rgba_of, ui_focus_ring_inset,
};
use super::super::settings_modal::fields::row::wrapped_tooltip_text;
use super::model::AgentFace;
use crate::app::helpers::ThrottledAnimationExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, TextRun, Transformation,
    Window, div, font, px, radians, rgb, svg,
};
use std::time::Duration;

/// The screen title: one size up from a dialog's, since it is the only heading on the screen.
pub(super) const TITLE_SIZE: f32 = 22.0;
/// The footer's buttons: taller than a dialog's 32px.
pub(super) const BUTTON_HEIGHT: f32 = 40.0;
const BUTTON_MIN_WIDTH: f32 = 128.0;
const INFO_ICON: &str = "modals/settings/info-circle.svg";

/// CDXC:Onboarding 2026-12-10 DECISION:
/// User, on the onboarding vs reference page (Q1166 to Q1178, "Build this flow"): every screen follows the reference flow's frame: a large icon at the top, the title and one line under it centred, one card of content, then a round Back arrow beside a Continue pill, with no step marks. Supersedes the left-aligned titles, the step marks and the corner buttons of onboarding v2 (2026-12-09).
pub(super) fn title(text: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .text_center()
        .text_size(px(TITLE_SIZE))
        .line_height(px(TITLE_SIZE * 1.3))
        .font_weight(FontWeight::SEMIBOLD)
        .child(tr_text(text))
}

pub(super) fn subtitle(p: &ModalPalette, text: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .text_center()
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
        .tooltip_stays_on_press()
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
        .tooltip_stays_on_press()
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
    pill_button(p, id, label, tone, busy, disabled, false, press)
}

/// The screen's Continue: the main pill with an arrow after its label.
pub(super) fn continue_button(
    p: &ModalPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    busy: bool,
    disabled: bool,
    press: BoundPress,
) -> AnyElement {
    pill_button(
        p,
        id,
        label,
        ModalButtonTone::Primary,
        busy,
        disabled,
        true,
        press,
    )
}

/// The round Back arrow left of Continue.
pub(super) fn back_button(p: &ModalPalette, id: &'static str, press: BoundPress) -> AnyElement {
    let fills = neutral_button_fills(p.light);
    let ring = p.focus_border;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(SharedString::from("Back"))
        .accessibility_id(id)
        .flex_none()
        .size(px(BUTTON_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(hsla(fills.rest))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(fills.hover)))
        .active(move |this| this.bg(hsla(fills.pressed)))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| {
            this.border_color(hsla(ring))
                .shadow(ui_focus_ring_inset(ring))
        })
        .on_bound_press(press)
        .child(modal_icon(ARROW_LEFT, 18.0, p.foreground))
        .into_any_element()
}

const ARROW_LEFT: &str = "modals/settings/arrow-left.svg";
const ARROW_RIGHT: &str = "titlebar/arrow-right.svg";

/// The large icon at the top of a screen: `icon` on a rounded tile.
pub(super) fn step_icon(p: &ModalPalette, icon: &'static str) -> AnyElement {
    div()
        .flex_none()
        .size(px(60.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(16.0))
        .bg(hsla(p.raised))
        .border_1()
        .border_color(hsla(p.hairline))
        .child(modal_icon(icon, 30.0, p.foreground))
        .into_any_element()
}

/// The Ghostex app icon (the PNG the Dock shows), `size` square, with a green check on it when
/// `done`.
pub(super) fn app_icon(p: &ModalPalette, size: f32, done: bool) -> AnyElement {
    div()
        .flex_none()
        .relative()
        .size(px(size))
        .child(
            gpui::img("app-icon.png")
                .size(px(size))
                .rounded(px(size * 0.22)),
        )
        .when(done, |this| {
            let badge = size * 0.34;
            this.child(
                div()
                    .absolute()
                    .right(px(-badge * 0.18))
                    .bottom(px(-badge * 0.18))
                    .size(px(badge))
                    .rounded_full()
                    .bg(hsla(p.surface))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(modal_icon(
                        "modals/settings/circle-check-filled.svg",
                        badge * 0.92,
                        p.success,
                    )),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn pill_button(
    p: &ModalPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    tone: ModalButtonTone,
    busy: bool,
    disabled: bool,
    arrow: bool,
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
        .rounded_full()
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
        .when(arrow && !busy, |this| {
            this.child(modal_icon(ARROW_RIGHT, 16.0, text))
        })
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

/// A link inside [`link_sentence`].
pub(super) struct SentenceLink {
    /// Its `{place}` in the sentence, without the braces.
    pub(super) place: &'static str,
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) press: BoundPress,
}

/// One centred sentence with links in it, wrapping between words like plain text. `sentence` is the
/// already translated text with a `{place}` for each link; the only space around a link is the one
/// written there.
pub(super) fn link_sentence(
    p: &ModalPalette,
    sentence: &str,
    mut links: Vec<SentenceLink>,
    window: &Window,
) -> Div {
    const SIZE: f32 = 13.0;
    let ring = p.focus_border;
    // A text item's own width is rounded up, which would widen every word space: each piece gets
    // its measured width instead.
    let width = |text: &SharedString| {
        let run = TextRun {
            len: text.len(),
            font: font(MODAL_UI_FONT),
            color: Default::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text.clone(), px(SIZE), &[run], None)
            .width()
    };
    let piece = |text: &SharedString| {
        div()
            .flex_none()
            .whitespace_nowrap()
            .w(width(text))
            .child(text.clone())
    };
    // An ordinary space at the end of an item is dropped, so each word keeps a no-break one.
    let words = |row: Div, text: &str| {
        row.children(
            text.split_inclusive(' ')
                .map(|word| piece(&word.replace(' ', "\u{a0}").into())),
        )
    };
    let mut row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .justify_center()
        .text_size(px(SIZE))
        .line_height(px(19.0))
        .text_color(hsla(p.muted));
    let mut rest = sentence;
    while let Some((at, index)) = links
        .iter()
        .enumerate()
        .filter_map(|(index, link)| Some((rest.find(&format!("{{{}}}", link.place))?, index)))
        .min()
    {
        let link = links.remove(index);
        row = words(row, &rest[..at]);
        rest = &rest[at + link.place.len() + 2..];
        let label = tr_text(link.label);
        row = row.child(
            piece(&label)
                .id(link.id)
                .role(gpui::Role::Link)
                .aria_label(label)
                .rounded(px(3.0))
                .text_color(hsla(p.foreground))
                .cursor_pointer()
                .hover(|this| this.underline())
                .focusable()
                .tab_stop(true)
                .focus_visible(move |this| this.shadow(ui_focus_ring_inset(ring)))
                .on_bound_press(link.press),
        );
    }
    words(row, rest)
}

/// A turning loader icon.
pub(super) fn spinner(color: gpui::Rgba, size: f32) -> AnyElement {
    modal_icon(ICON_LOADER, size, color)
        .with_throttled_animation(
            SharedString::from(format!("onboarding-spinner-{size}")),
            Duration::from_millis(900),
            |svg, delta| {
                svg.with_transformation(Transformation::rotate(radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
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

/// A small status mark for a setup step.
pub(super) enum Mark {
    Done,
    Info,
    Busy,
    Warning,
}

pub(super) fn status_mark(p: &ModalPalette, mark: Mark, size: f32) -> AnyElement {
    match mark {
        Mark::Done => modal_icon("modals/settings/circle-check.svg", size, p.success)
            .flex_none()
            .into_any_element(),
        Mark::Info => modal_icon(INFO_ICON, size, p.muted)
            .flex_none()
            .into_any_element(),
        Mark::Busy => spinner(p.muted, size),
        Mark::Warning => modal_icon("modals/settings/alert-triangle.svg", size, p.muted)
            .flex_none()
            .into_any_element(),
    }
}
