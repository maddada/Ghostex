//! The one frame of every card that opens over the app from the Inbox: the top band with what the
//! card is at its left and its age, ⋯ and × at its right, the title, the text that scrolls when the
//! card is lower than it, and under a hairline the foot, always in view, with the item pills at its
//! left and the answers at its right. In the chat it fills the card's own window
//! (dock_ask_modal.rs), which it tells its parts' heights so the window fits itself to them; the
//! full Inbox page draws it inside the page (native_inbox/run/floating.rs).
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User, of a secret request opened from the Inbox beside a question's card: "I don't like how we
//! show the secret sharing card in Ghostex when I click on it from the Inbox. Please make it appear
//! exactly like these kinds of cards appear. Same for all such cards we show from clicking on
//! something in the Inbox." Every card a click in the Inbox opens is this one, at the same place and
//! size, over a chat that stays in view and is not dimmed: a question, a to-do, a secret request, an
//! approval, a form. A click beside it leaves it open, as a question's always did. Supersedes the
//! dimmed card with its answers in a numbered column of 2026-12-26 (notice_card.rs) and the forms'
//! popup menu (resource_modal.rs).

use super::appearance::ChatAppearance;
use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::tone_card::{ToneButton, draw_square_icon_button, draw_tone_button};
use crate::app::window::page_band_geometry::{CONTROL_INSET, CONTROL_SIZE, TOP_BAND_HEIGHT};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, BoxShadow, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    MouseDownEvent, ParentElement as _, Pixels, ScrollHandle, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use std::cell::Cell;
use std::rc::Rc;

/// The card's width, what it keeps free of the pane around it, and the most of its window's height
/// it takes.
pub(crate) const CARD_WIDTH: f32 = 680.0;
pub(crate) const CARD_MARGIN: f32 = 16.0;
pub(crate) const CARD_MAX_SHARE: f32 = 0.85;
/// Between the card's edge and its words.
pub(crate) const CARD_PAD_X: f32 = 20.0;
/// The corners of a card drawn inside the app's window, those its own window has.
pub(crate) const CARD_RADIUS: f32 = 18.0;
/// The card's title.
pub(crate) const CARD_TITLE_SIZE: f32 = 15.0;
pub(crate) const CARD_TITLE_LINE: f32 = 22.0;
pub(crate) const CARD_TITLE_WEIGHT: FontWeight = FontWeight::SEMIBOLD;
/// The card's buttons: their height, the room beside their words, their corners (its text boxes'
/// too) and what stands between two of them.
pub(super) const CARD_BUTTON_HEIGHT: f32 = 34.0;
pub(super) const CARD_BUTTON_PAD_X: f32 = 14.0;
pub(crate) const CARD_CONTROL_RADIUS: f32 = 10.0;
const CARD_BUTTON_GAP: f32 = 8.0;
/// What a button is wider than its words.
pub(crate) const CARD_BUTTON_ROOM: f32 = 2.0 * CARD_BUTTON_PAD_X + 2.0;

impl ChatAppearance {
    /// For what is drawn on the card.
    pub(crate) fn on_floating_card(mut self) -> Self {
        self.on_card = true;
        self
    }
}

/// A button of the card, enabled or not: a fill of its own that gets lighter under the pointer. It
/// sets the button's hover style, so the button must not call `hover` itself.
///
/// CDXC:Inbox 2026-12-28 DECISION:
/// User (Q3360) picked a frosted card with a bright rim for the question cards and this card alike
/// (Q3349). Of this card's answers, drawn as one soft tray with a lighter piece sliding under the
/// pointer: "for this one, let's make them 3 buttons not 1 button like this, it doesn't look like he
/// can click on just a button". Each answer is a button of its own, and only the one under the
/// pointer gets lighter.
/// SEE-ALSO: server/src/visual_pages/kit.rs (the question cards of Live pages).
pub(super) fn card_button_look(
    button: Stateful<Div>,
    enabled: bool,
    p: &ChatAppearance,
) -> Stateful<Div> {
    let s = p.scale;
    let button = button
        .h(px(CARD_BUTTON_HEIGHT * s))
        .px(px(CARD_BUTTON_PAD_X * s))
        .rounded(px(CARD_CONTROL_RADIUS * s))
        .border_1()
        .text_size(px(PROSE_SIZE * s))
        .font_weight(FontWeight::NORMAL);
    if p.light {
        let raised = |y: f32, blur: f32, shade: f32| {
            vec![
                BoxShadow::new(px(0.0), px(0.0), card_ink(0.14)).spread_radius(px(0.5)),
                BoxShadow::new(px(0.0), px(y), card_ink(shade)).blur_radius(px(blur)),
            ]
        };
        return button
            .border_color(gpui::transparent_black())
            .bg(gpui::white())
            .shadow(raised(1.0, 3.0, 0.16))
            .when(enabled, |button| {
                button.hover(move |style| style.shadow(raised(2.0, 7.0, 0.22)))
            });
    }
    let fill = |top: f32, bottom: f32| {
        gpui::linear_gradient(
            180.0,
            gpui::linear_color_stop(gpui::white().opacity(top), 0.0),
            gpui::linear_color_stop(gpui::white().opacity(bottom), 1.0),
        )
    };
    button
        .border_color(gpui::white().opacity(0.10))
        .bg(fill(0.13, 0.09))
        .when(enabled, |button| {
            button.hover(move |style| style.bg(fill(0.22, 0.17)))
        })
}

/// The ink the light card's lines and shadows are mixed from.
fn card_ink(alpha: f32) -> Hsla {
    Hsla::from(gpui::rgb(0x18181b)).opacity(alpha)
}

/// The fill of a text box on the card.
pub(crate) fn card_well(light: bool) -> Hsla {
    if light {
        card_ink(0.055)
    } else {
        gpui::white().opacity(0.07)
    }
}

/// A text box on the card, around its bare input: no line until it has the keyboard.
pub(super) fn card_text_box(focused: bool, p: &ChatAppearance) -> Div {
    div()
        .rounded(px(CARD_CONTROL_RADIUS * p.scale))
        .border_1()
        .border_color(if focused {
            p.muted
        } else {
            gpui::transparent_black()
        })
        .bg(card_well(p.light))
}

/// The bright rim around the card, over everything else in it. `radius`: the card's corners.
pub(crate) fn card_rim(radius: Pixels, light: bool) -> AnyElement {
    let line = |radius: Pixels| div().absolute().inset_0().rounded(radius);
    if light {
        return line(radius)
            .border_1()
            .border_color(card_ink(0.13))
            .child(
                line((radius - px(1.0)).max(px(0.0)))
                    .border(px(1.5))
                    .border_color(gpui::white()),
            )
            .into_any_element();
    }
    line(radius)
        .shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), gpui::white().opacity(0.15))
                .spread_radius(px(1.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), gpui::white().opacity(0.48)).inset(),
        ])
        .into_any_element()
}

/// The heights of a card's band and title, its text and its foot, from its last layout.
pub(super) type CardHeights = Rc<Cell<(f32, f32, f32)>>;

/// A right press on the card's text.
type TextPress = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

/// The band's height: the page window's, grown only when a large chat zoom makes the status pill
/// (21pt tall, on the round controls' centre line) reach below it.
pub(super) fn band_height(scale: f32) -> f32 {
    TOP_BAND_HEIGHT.max(CONTROL_INSET + CONTROL_SIZE / 2.0 + 10.5 * scale + 2.0)
}

/// The top band: `mark` at its left, `age` and the round `more` and `close` at its right, the X
/// leading on macOS. `moves` makes its middle move the card's own window.
pub(crate) fn card_band(
    mark: Option<AnyElement>,
    age: String,
    more: Option<AnyElement>,
    close: AnyElement,
    moves: bool,
    p: &ChatAppearance,
) -> Div {
    let s = p.scale;
    let mut close = Some(close);
    let leading = crate::app::window::round_close_button::close_buttons_on_left()
        .then(|| close.take())
        .flatten();
    // On the title's left edge, or beside the X when that leads.
    let mark_lead = if leading.is_some() {
        10.0
    } else {
        CARD_PAD_X * s
    };
    let middle = div().id("dock-ask-drag-band");
    let middle = if moves {
        crate::app::render::window_drag_region::child_window_drag_region(middle)
    } else {
        middle
    };
    div()
        .flex()
        .flex_shrink_0()
        .w_full()
        .h(px(band_height(s)))
        .items_start()
        .when_some(leading, |band, close| {
            band.child(
                div()
                    .flex_shrink_0()
                    .pt(px(CONTROL_INSET))
                    .pl(px(CONTROL_INSET))
                    .child(close),
            )
        })
        .child(
            middle
                .flex_1()
                .min_w_0()
                .h_full()
                .children(mark.map(|mark| {
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .min_w_0()
                        .h(px(CONTROL_SIZE))
                        .mt(px(CONTROL_INSET))
                        .pl(px(mark_lead))
                        .pr(px(12.0))
                        .child(mark)
                })),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(CONTROL_INSET))
                .pr(px(CONTROL_INSET))
                .child(
                    div()
                        .pr(px(4.0))
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(age),
                )
                .children(more)
                .children(close),
        )
}

/// An answer's button in the foot of a card that is in no chat: the one `work_answer_buttons`
/// (work_actions.rs) draws, with its `key` in its tooltip and the recommended one ending in its
/// star.
pub(crate) fn card_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    icon: Option<&'static str>,
    key: String,
    recommended: bool,
    off: bool,
    p: &ChatAppearance,
) -> Stateful<Div> {
    let s = p.scale;
    let says = if recommended { "Recommended" } else { label }.to_string();
    let name = match recommended {
        true => format!("{label}, Recommended"),
        false => label.to_string(),
    };
    draw_tone_button(id, label, icon, ToneButton::Secondary, None, off, None, p)
        .aria_label(name)
        .max_w_full()
        .when(recommended, |button| {
            button.child(
                gpui::svg()
                    .path("titlebar/star-filled.svg")
                    .size(px(10.0 * s))
                    .flex_shrink_0()
                    .text_color(p.foreground),
            )
        })
        .when(recommended || !key.is_empty(), |button| {
            button.tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(says.clone())
                    .keys(key.clone())
                    .build(window, cx)
            })
        })
}

/// The same button that is only an icon: Reply.
pub(crate) fn card_icon_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    key: String,
    p: &ChatAppearance,
) -> Stateful<Div> {
    draw_square_icon_button(id, label, icon, false, p, move |tip| tip.keys(key.clone()))
}

/// What sets Reply apart from the answers.
pub(crate) fn card_divider(p: &ChatAppearance) -> AnyElement {
    super::work_cards::answers_divider(p)
}

/// The parts of one card.
pub(crate) struct CardFrame {
    id: &'static str,
    /// What a screen reader calls it.
    label: String,
    band: Div,
    head: AnyElement,
    body: Option<AnyElement>,
    body_pad_x: f32,
    scroll: Option<ScrollHandle>,
    on_text_menu: Option<TextPress>,
    lead: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
    wraps: bool,
    is_box: bool,
}

impl CardFrame {
    pub(crate) fn new(
        id: &'static str,
        label: String,
        band: Div,
        head: impl gpui::IntoElement,
    ) -> Self {
        Self {
            id,
            label,
            band,
            head: head.into_any_element(),
            body: None,
            body_pad_x: CARD_PAD_X,
            scroll: None,
            on_text_menu: None,
            lead: Vec::new(),
            buttons: Vec::new(),
            wraps: false,
            is_box: false,
        }
    }

    /// The text under the title, which scrolls in a low card.
    pub(crate) fn body(mut self, body: impl gpui::IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    /// Rows with an edge of their own stand that much further out.
    pub(super) fn body_pad_x(mut self, pad: f32) -> Self {
        self.body_pad_x = pad;
        self
    }

    pub(super) fn track_scroll(mut self, scroll: ScrollHandle) -> Self {
        self.scroll = Some(scroll);
        self
    }

    pub(super) fn on_text_menu(
        mut self,
        press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_text_menu = Some(Box::new(press));
        self
    }

    /// The foot, when it holds anything. `wraps`: the buttons take more than one line when they
    /// don't fit on it.
    ///
    /// CDXC:Coordinators 2026-12-15 DECISION:
    /// User: "please make these 2 avoid each other in the floating card here so the right side ones
    /// don't get wrapped". The left side gives way (cut at its edge); a foot of only a few buttons
    /// keeps them on one line, and only a long list of answers wraps.
    pub(crate) fn foot(
        mut self,
        lead: Vec<AnyElement>,
        buttons: Vec<AnyElement>,
        wraps: bool,
    ) -> Self {
        self.lead = lead;
        self.buttons = buttons;
        self.wraps = wraps;
        self
    }

    /// The foot holds a text box, which stands closer to the card's edge than words do.
    pub(crate) fn foot_is_box(mut self, is_box: bool) -> Self {
        self.is_box = is_box;
        self
    }

    /// With `heights` the card fills its own window and says how tall its parts are; without, it is
    /// as tall as they are, up to the height it is given.
    pub(crate) fn draw(self, heights: Option<CardHeights>, p: &ChatAppearance) -> Stateful<Div> {
        let s = p.scale;
        let fills = heights.is_some();
        let has_body = self.body.is_some();
        let has_foot = !self.lead.is_empty() || !self.buttons.is_empty();
        if let Some(heights) = &heights {
            let (head, text, foot) = heights.get();
            heights.set((
                head,
                if has_body { text } else { 0.0 },
                if has_foot { foot } else { 0.0 },
            ));
        }
        let measure = |part: usize| {
            heights.clone().map(|heights| {
                gpui::canvas(
                    move |bounds, _, _| {
                        let mut now = heights.get();
                        let height = f32::from(bounds.size.height);
                        match part {
                            0 => now.0 = height,
                            1 => now.1 = height,
                            _ => now.2 = height,
                        }
                        heights.set(now);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            })
        };
        let foot = has_foot.then(|| {
            div()
                .relative()
                .flex_shrink_0()
                .child(foot(self.lead, self.buttons, self.wraps, self.is_box, p))
                .children(measure(2))
        });
        let scroll = self.scroll;
        let on_text_menu = self.on_text_menu;
        div()
            .id(self.id)
            .relative()
            .when(fills, |card| card.size_full())
            .when(!fills, |card| card.w_full())
            .flex()
            .flex_col()
            .min_h_0()
            .text_color(p.primary)
            .role(gpui::Role::Dialog)
            .aria_label(self.label)
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(self.band)
                    .child(self.head)
                    .children(measure(0)),
            )
            .when_some(self.body, |card, body| {
                card.child(
                    div()
                        .id((self.id, 1usize))
                        .when_some(on_text_menu, |text, press| {
                            text.on_mouse_down(gpui::MouseButton::Right, press)
                        })
                        .when(fills, |text| text.flex_1())
                        .min_h_0()
                        .overflow_y_scroll()
                        .when_some(scroll, |text, scroll| text.track_scroll(&scroll))
                        .child(
                            div()
                                .relative()
                                .px(px(self.body_pad_x * s))
                                .pb(px(16.0 * s))
                                .text_size(px(PROSE_SIZE * s))
                                .line_height(px(PROSE_LINE_HEIGHT * s))
                                .child(body)
                                .children(measure(1)),
                        ),
                )
            })
            // With no text, the foot keeps to the bottom of whatever height the reader gives.
            .when(!has_body && fills, |card| card.child(div().flex_1()))
            .children(foot)
    }
}

fn foot(
    lead: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
    wraps: bool,
    is_box: bool,
    p: &ChatAppearance,
) -> Div {
    let s = p.scale;
    let (pad_x, pad_y) = if is_box {
        (8.0, 8.0)
    } else {
        (CARD_PAD_X, 12.0)
    };
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(10.0 * s))
        .px(px(pad_x * s))
        .py(px(pad_y * s))
        .border_t_1()
        .border_color(p.foreground.opacity(0.08))
        .text_size(px(PROSE_SIZE * s))
        .line_height(px(PROSE_LINE_HEIGHT * s))
        .child(
            div()
                .flex_shrink(1.0)
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(CARD_BUTTON_GAP * s))
                // Room for the shadow of a light button, which the cut would take off.
                .p(px(3.0))
                .m(px(-3.0))
                .children(lead),
        )
        .child(
            div()
                .flex_1()
                .when(!wraps, |side| side.flex_shrink_0())
                .when(wraps, |side| side.min_w_0().flex_wrap())
                .flex()
                .justify_end()
                .items_center()
                .gap(px(CARD_BUTTON_GAP * s))
                .children(buttons),
        )
}

/// Whether `buttons` widths (unscaled) with their gaps are more than a line of the foot holds
/// beside a `lead` that wide, in a card `width` wide.
pub(crate) fn foot_wraps(buttons: &[f32], lead: f32, width: f32) -> bool {
    let gaps = CARD_BUTTON_GAP * buttons.len().saturating_sub(1) as f32;
    let lead = if lead > 0.0 { lead + 10.0 } else { 0.0 };
    buttons.iter().sum::<f32>() + gaps + lead > width - 2.0 * CARD_PAD_X
}
