//! The other picture for the user to choose from: Classic and Flow beside each other, the same three
//! chats opened one after the other in both.

use super::super::native_modal_kit::*;
use super::picture::{
    BAR, CHATS, Colors, HEIGHT, Rect, WIDTH, body, frame, label, lerp, pane, pointer_at, rect,
};
use super::story::{ramp, sprung};
use gpui::{
    AnyElement, Div, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, px,
};

const BETWEEN: f32 = 16.0;
const SIDE: f32 = (WIDTH - BETWEEN) / 2.0;
const WORDS: f32 = 26.0;
const TALL: f32 = HEIGHT - WORDS;
const MARGIN: f32 = 8.0;
const TAB: f32 = (SIDE - 2.0 * MARGIN - 8.0) / 3.0;
const PANE: f32 = 134.0;
const GAP: f32 = 6.0;

pub(super) const LENGTH: f32 = 8.6;
const FIRST: f32 = 1.8;
const SECOND: f32 = 4.6;

fn frame_of(c: &Colors) -> Div {
    frame(c, SIDE, TALL)
}

fn chat_at(c: &Colors, r: Rect, index: usize, opacity: f32) -> Div {
    rect(0.0, BAR - 1.0, r.w - 2.0, r.h - BAR - 1.0)
        .place()
        .opacity(opacity)
        .child(body(c, &CHATS[index], 11.0))
}

fn classic(c: &Colors, t: f32) -> Div {
    let first = ramp(t, FIRST + 0.05, 0.16);
    let second = ramp(t, SECOND + 0.05, 0.16);
    let shown = [1.0 - first, first * (1.0 - second), second];
    let card = rect(MARGIN, MARGIN, SIDE - 2.0 * MARGIN, TALL - 2.0 * MARGIN);
    let tab = |index: usize| {
        rect(
            MARGIN + 4.0 + index as f32 * TAB,
            MARGIN + 5.0,
            TAB,
            BAR - 10.0,
        )
    };
    let pointer = [(FIRST, 1), (SECOND, 2)]
        .into_iter()
        .find_map(|(click, index)| {
            let near = ramp(t, click - 0.9, 0.75);
            let there = (click - 0.9..click + 0.8).contains(&t);
            let goal = tab(index);
            there.then(|| {
                let opacity = near.min(0.2) * 5.0 * (1.0 - ramp(t, click + 0.5, 0.3));
                let ring = (0.0..=0.5)
                    .contains(&(t - click))
                    .then_some((t - click) / 0.5);
                let eased = near * near * (3.0 - 2.0 * near);
                pointer_at(
                    c,
                    lerp(SIDE * 0.62, goal.x + goal.w * 0.6, eased),
                    lerp(TALL * 0.66, goal.y + goal.h * 0.6, eased),
                    opacity,
                    ring,
                )
            })
        });
    frame_of(c)
        .child(
            pane(c, card, 0.0, 1.0)
                .children((0..3).map(|index| chat_at(c, card, index, shown[index]))),
        )
        .children((0..3).map(|index| {
            tab(index)
                .place()
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .bg(hsla(rgba_of(c.text, 0.11 * shown[index])))
                .child(label(c, &CHATS[index], 11.0))
        }))
        .children(pointer)
}

fn flow(c: &Colors, t: f32) -> Div {
    let along = sprung(t, SECOND);
    let first = ramp(t, FIRST, 0.25);
    let second = ramp(t, SECOND, 0.25);
    let focus = [1.0 - first, first * (1.0 - second), second];
    let far = 3.0 * PANE + 2.0 * GAP + 2.0 * MARGIN - SIDE;
    frame_of(c).children((0..3).map(|index| {
        let at = rect(
            MARGIN + index as f32 * (PANE + GAP) - far * along,
            MARGIN,
            PANE,
            TALL - 2.0 * MARGIN,
        );
        pane(c, at, focus[index], 1.0)
            .child(chat_at(c, at, index, 1.0))
            .child(
                rect(11.0, (BAR - 15.0) / 2.0, PANE - 22.0, 15.0)
                    .place()
                    .child(label(c, &CHATS[index], 11.0)),
            )
    }))
}

/// The moment after `played` seconds.
pub(super) fn picture(c: &Colors, t: f32) -> AnyElement {
    let words = |name: &'static str, says: &'static str| {
        div()
            .h(px(WORDS))
            .flex()
            .items_end()
            .justify_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.text))
                    .child(name),
            )
            .child(div().text_color(hsla(c.muted)).child(words::tr_text(says)))
    };
    div()
        .flex()
        .gap(px(BETWEEN))
        .child(
            div()
                .child(classic(c, t))
                .child(words("Classic", "one chat, the others behind tabs")),
        )
        .child(
            div()
                .child(flow(c, t))
                .child(words("Flow", "side by side, swipe along them")),
        )
        .into_any_element()
}
