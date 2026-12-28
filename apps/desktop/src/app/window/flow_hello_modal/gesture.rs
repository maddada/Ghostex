//! The hand in the picture: the pointer and its click, a held key, two fingers on a touchpad, and the
//! chat that is dragged.

use super::super::native_modal_kit::*;
use super::picture::*;
use super::scene;
use super::story::{Goal, Moment, Way};
use ghostex_settings_catalog::Platform;
use ghostex_settings_catalog::swipe_keys::keys_label;
use gpui::{Div, FontWeight, ParentElement as _, Rgba, Styled as _, div, px};

const PAD_WIDE: f32 = 98.0;
const PAD_TALL: f32 = 62.0;
const FINGER: f32 = 14.0;

/// The key held to open a chat beside, as this computer calls it: Option or Alt.
pub(super) fn beside_key() -> String {
    keys_label("alt", Platform::current())
}

fn place_of(goal: Goal, spaces: bool) -> (f32, f32) {
    let on_row = |index: usize| {
        let row = scene::row(index, spaces);
        (row.x + row.w * 0.55, row.y + row.h * 0.55)
    };
    let on_strip = |(x, y): (f32, f32)| (SIDEBAR + x, y);
    match goal {
        Goal::Aside => (0.0, 0.0),
        Goal::Tab => {
            let tab = scene::tab(1);
            on_strip((tab.x + tab.w * 0.62, tab.y + tab.h * 0.55))
        }
        Goal::Pane => on_strip((PANE + GAP + PANE * 0.5, HEIGHT * 0.42)),
        // The pane the strip stopped at, at its right edge.
        Goal::Bar => on_strip((WIDTH - SIDEBAR - MARGIN - PANE * 0.55, MARGIN + BAR * 0.5)),
        Goal::BesideRow => on_row(BESIDE),
        Goal::DragRow => on_row(DRAGGED),
        Goal::Gap => on_strip(scene::gap()),
        Goal::NewPaneButton => on_strip(scene::new_pane_button()),
        Goal::ViewCard => on_strip(scene::picked_card()),
        Goal::Sidebar => (SIDEBAR * 0.42, HEIGHT * 0.4),
    }
}

pub(super) fn hand(c: &Colors, m: &Moment, spaces: bool) -> Option<Div> {
    let hand = m.hand?;
    let to = place_of(hand.to, spaces);
    let from = match hand.from {
        Goal::Aside => (to.0 + 64.0, to.1 + 74.0),
        goal => place_of(goal, spaces),
    };
    let x = lerp(from.0, to.0, hand.near);
    let y = lerp(from.1, to.1, hand.near);
    let at = |dx: f32, dy: f32, w: f32, h: f32| rect(dx, dy, w, h).place();
    let mut all = rect(x, y, 0.0, 0.0).place().opacity(hand.opacity);
    if hand.carries {
        all = all.child(
            at(9.0, 9.0, 118.0, 27.0)
                .px(px(9.0))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .border_1()
                .border_color(hsla(c.focus))
                .bg(hsla(c.pane))
                .shadow_lg()
                .child(label(c, &BAKERY.chats[DRAGGED], 12.0)),
        );
    }
    if let Some(far) = hand.click {
        let size = lerp(8.0, 30.0, far);
        all = all.child(
            at(-size / 2.0, -size / 2.0, size, size)
                .rounded_full()
                .border_2()
                .border_color(hsla(rgba_of(c.text, 0.55 * (1.0 - far)))),
        );
    }
    let arrow = |size: f32, inset: f32, color: Rgba| {
        at(-3.0 - inset, -3.0 - inset, size, size).child(modal_icon(
            "titlebar/pointer-filled.svg",
            size,
            color,
        ))
    };
    all = all
        .child(arrow(22.0, 1.0, c.pane))
        .child(arrow(20.0, 0.0, c.text));
    if let Some(held) = hand.key {
        all = all.child(key(c, held));
    }
    if let Some((way, far)) = hand.fingers {
        // Beside the pointer, and all of it in the picture.
        let dx = (x + 22.0).min(WIDTH - PAD_WIDE - 12.0) - x;
        let dy = (y + 20.0).min(HEIGHT - PAD_TALL - 12.0) - y;
        all = all.child(touchpad(c, way, far).left(px(dx)).top(px(dy)));
    }
    Some(all)
}

/// The key, pressed down while it is held.
fn key(c: &Colors, held: f32) -> Div {
    div()
        .absolute()
        .left(px(17.0))
        .top(px(12.0 + 1.5 * held))
        .h(px(24.0))
        .px(px(9.0))
        .flex()
        .flex_none()
        .items_center()
        .whitespace_nowrap()
        .rounded(px(6.0))
        .border_1()
        .border_color(hsla(css_mix(c.text, held, c.focus)))
        .bg(hsla(css_mix(c.text, held, c.pane)))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(css_mix(c.pane, held, c.text)))
        .shadow_md()
        .child(beside_key())
}

/// A small touchpad with two fingers on it, and an arrow for where they go.
fn touchpad(c: &Colors, way: Way, far: f32) -> Div {
    let from_middle = lerp(-1.0, 1.0, far);
    let (dx, dy, icon, arrow) = match way {
        Way::Left => (
            -13.0 * from_middle,
            0.0,
            "titlebar/arrow-left.svg",
            (7.0, (PAD_TALL - 14.0) / 2.0),
        ),
        Way::Up => (
            0.0,
            -13.0 * from_middle,
            "titlebar/arrow-up.svg",
            (PAD_WIDE - 23.0, (PAD_TALL - 14.0) / 2.0),
        ),
        Way::Down => (
            0.0,
            13.0 * from_middle,
            "titlebar/arrow-down.svg",
            (PAD_WIDE - 23.0, (PAD_TALL - 14.0) / 2.0),
        ),
    };
    let finger = |side: f32| {
        rect(
            PAD_WIDE / 2.0 + dx + side * 9.0 - FINGER / 2.0,
            PAD_TALL / 2.0 + dy - FINGER / 2.0,
            FINGER,
            FINGER,
        )
        .place()
        .rounded_full()
        .bg(hsla(rgba_of(c.text, 0.8)))
    };
    rect(0.0, 0.0, PAD_WIDE, PAD_TALL)
        .place()
        .rounded(px(11.0))
        .border_1()
        .border_color(hsla(c.focus))
        .bg(hsla(c.pane))
        .shadow_lg()
        .child(
            rect(arrow.0 - 1.0, arrow.1 - 1.0, 14.0, 14.0)
                .place()
                .child(modal_icon(icon, 14.0, c.muted)),
        )
        .child(finger(-1.0))
        .child(finger(1.0))
}
