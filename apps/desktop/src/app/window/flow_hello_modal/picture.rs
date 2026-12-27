//! Draws a moment of story.rs: a small window with made-up chats, in the dialog's own colours.

use super::super::native_modal_kit::*;
use super::story::{Goal, Moment};
use gpui::{
    AnyElement, Div, FontWeight, IntoElement as _, ParentElement as _, Rgba, Styled as _, div,
    prelude::FluentBuilder as _, px, rgb,
};

pub(super) const WIDTH: f32 = 640.0;
pub(super) const HEIGHT: f32 = 292.0;

const SIDEBAR: f32 = 146.0;
const MARGIN: f32 = 8.0;
const GAP: f32 = 8.0;
const PANE: f32 = 210.0;
const TALL: f32 = HEIGHT - 2.0 * MARGIN;
pub(super) const BAR: f32 = 34.0;
const RADIUS: f32 = 10.0;
const TAB: f32 = 128.0;
const TAB_TALL: f32 = 24.0;
const ROW: f32 = 28.0;
const ROWS_TOP: f32 = 44.0;

#[derive(Clone, Copy)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub(super) fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Rect {
    pub(super) fn toward(self, other: Self, t: f32) -> Self {
        rect(
            lerp(self.x, other.x, t),
            lerp(self.y, other.y, t),
            lerp(self.w, other.w, t),
            lerp(self.h, other.h, t),
        )
    }

    pub(super) fn place(self) -> Div {
        div()
            .absolute()
            .left(px(self.x))
            .top(px(self.y))
            .w(px(self.w))
            .h(px(self.h))
    }
}

/// The chats of a made-up project.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Chat {
    pub name: &'static str,
    icon: &'static str,
    /// In dark and in light; none takes the text's colour.
    brand: Option<(u32, u32)>,
    shows: Shows,
}

#[derive(Clone, Copy, PartialEq)]
enum Shows {
    Menu,
    Hours,
    Orders,
    Photos,
}

const CLAUDE: Option<(u32, u32)> = Some((0xd97757, 0xc4613f));

pub(super) const CHATS: [Chat; 4] = [
    Chat {
        name: "Menu page",
        icon: "agent-icons/claude.svg",
        brand: CLAUDE,
        shows: Shows::Menu,
    },
    Chat {
        name: "Shop hours",
        icon: "agent-icons/codex.svg",
        brand: None,
        shows: Shows::Hours,
    },
    Chat {
        name: "Order form",
        icon: "agent-icons/claude.svg",
        brand: CLAUDE,
        shows: Shows::Orders,
    },
    Chat {
        name: "Photo album",
        icon: "agent-icons/codex.svg",
        brand: None,
        shows: Shows::Photos,
    },
];

#[derive(Clone, Copy)]
pub(super) struct Colors {
    light: bool,
    pub ground: Rgba,
    pub pane: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    bar: Rgba,
    faint: Rgba,
    said: Rgba,
    focus: Rgba,
}

impl Colors {
    pub(super) fn new(p: &ModalPalette) -> Self {
        let base = rgba_of(p.solid_surface, 1.0);
        let ink = p.foreground;
        let ground = css_mix(ink, if p.light { 0.055 } else { 0.05 }, base);
        let pane = if p.light {
            rgb(0xffffff)
        } else {
            css_mix(ink, 0.095, base)
        };
        Self {
            light: p.light,
            ground,
            pane,
            line: css_mix(ink, if p.light { 0.13 } else { 0.17 }, base),
            text: ink,
            muted: p.muted,
            bar: css_mix(ink, if p.light { 0.2 } else { 0.27 }, pane),
            faint: css_mix(ink, if p.light { 0.09 } else { 0.12 }, pane),
            said: css_mix(ink, if p.light { 0.08 } else { 0.13 }, pane),
            focus: css_mix(ink, 0.5, pane),
        }
    }

    fn brand(&self, chat: &Chat) -> Rgba {
        match chat.brand {
            Some((dark, light)) => rgb(if self.light { light } else { dark }),
            None => self.text,
        }
    }
}

fn bar(color: Rgba, w: f32, h: f32) -> Div {
    div()
        .flex_none()
        .w(gpui::relative(w))
        .h(px(h))
        .rounded_full()
        .bg(hsla(color))
}

/// A chat's icon and name.
pub(super) fn label(c: &Colors, chat: &Chat, size: f32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .min_w_0()
        .child(modal_icon(chat.icon, size + 1.0, c.brand(chat)).flex_none())
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(size))
                .line_height(px(size + 4.0))
                .text_color(hsla(c.text))
                .child(words::tr_text(chat.name)),
        )
}

/// What is in a chat under its bar: a message, the answer with something of its own, and the box
/// for the next one. Bars stand for the words, so nothing here has to be read.
pub(super) fn body(c: &Colors, chat: &Chat, pad: f32) -> Div {
    let said = div().w_full().flex().justify_end().child(
        div()
            .w(gpui::relative(0.62))
            .max_w(px(170.0))
            .h(px(24.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .rounded(px(8.0))
            .bg(hsla(c.said))
            .child(bar(c.bar, 1.0, 5.0)),
    );
    let answer = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(bar(c.bar, 0.92, 5.0))
        .child(bar(c.bar, 0.66, 5.0));
    let next = div()
        .w_full()
        .h(px(26.0))
        .px(px(9.0))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(c.line))
        .child(bar(c.faint, 0.4, 5.0));
    div()
        .size_full()
        .p(px(pad))
        .flex()
        .flex_col()
        .gap(px(11.0))
        .child(said)
        .child(answer)
        .child(
            div()
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(thing(c, chat)),
        )
        .child(next)
}

fn thing(c: &Colors, chat: &Chat) -> Div {
    let warm = rgb(if c.light { 0xd98a4b } else { 0xc98352 });
    let green = rgb(if c.light { 0x4c9a6b } else { 0x5fae80 });
    let blue = rgb(if c.light { 0x5b8fc7 } else { 0x6d9fd4 });
    let rows = |gap: f32| div().size_full().flex().flex_col().gap(px(gap));
    match chat.shows {
        // Dishes and their prices.
        Shows::Menu => rows(9.0)
            .p(px(11.0))
            .rounded(px(8.0))
            .bg(hsla(c.faint))
            .child(bar(warm, 0.38, 7.0))
            .children([0.52, 0.4, 0.58, 0.46].map(|w| {
                div()
                    .w_full()
                    .flex()
                    .justify_between()
                    .child(bar(c.bar, w, 5.0))
                    .child(bar(c.bar, 0.12, 5.0))
            })),
        // A day per line, open from here to there.
        Shows::Hours => rows(9.0).pt(px(3.0)).children(
            [
                (0.1, 0.62),
                (0.1, 0.62),
                (0.22, 0.5),
                (0.1, 0.74),
                (0.3, 0.34),
            ]
            .map(|(from, long)| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(div().w(px(22.0)).flex_none().child(bar(c.bar, 1.0, 5.0)))
                    .child(
                        div()
                            .flex_1()
                            .h(px(9.0))
                            .flex()
                            .rounded_full()
                            .bg(hsla(c.faint))
                            .child(div().flex_none().w(gpui::relative(from)))
                            .child(bar(blue, long, 9.0)),
                    )
            }),
        ),
        // Orders, the first ones done.
        Shows::Orders => rows(9.0).pt(px(1.0)).children(
            [(0.62, true), (0.48, true), (0.7, true), (0.54, false)].map(|(w, done)| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .map(|tick| match done {
                                true => tick.bg(hsla(green)).child(modal_icon(
                                    "titlebar/check-bold.svg",
                                    9.0,
                                    c.pane,
                                )),
                                false => tick.border_1().border_color(hsla(c.bar)),
                            }),
                    )
                    .child(bar(if done { c.bar } else { c.faint }, w, 5.0))
            }),
        ),
        Shows::Photos => {
            let photo = |color: Rgba, strength: f32| {
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(6.0))
                    .bg(hsla(css_mix(color, strength, c.pane)))
            };
            let line = || div().w_full().flex_1().min_h_0().flex().gap(px(6.0));
            rows(6.0)
                .child(line().child(photo(warm, 0.75)).child(photo(blue, 0.55)))
                .child(
                    line()
                        .child(photo(green, 0.5))
                        .child(photo(warm, 0.4))
                        .child(photo(blue, 0.8)),
                )
        }
    }
}

/// One chat's pane: its card, its bar, and what is in it.
pub(super) fn pane(c: &Colors, at: Rect, focused: f32, opacity: f32) -> Div {
    at.place()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(hsla(css_mix(c.focus, focused, c.line)))
        .bg(hsla(c.pane))
        .overflow_hidden()
        .opacity(opacity)
}

fn slot(index: usize) -> Rect {
    rect(index as f32 * (PANE + GAP), MARGIN, PANE, TALL)
}

fn tab(index: usize) -> Rect {
    rect(
        5.0 + index as f32 * (TAB + 4.0),
        MARGIN + (BAR - TAB_TALL) / 2.0,
        TAB,
        TAB_TALL,
    )
}

fn row(index: usize) -> Rect {
    rect(
        8.0,
        ROWS_TOP + index as f32 * (ROW + 2.0),
        SIDEBAR - 16.0,
        ROW,
    )
}

/// How far the strip can move along with three panes in it.
const ALONG: f32 = 3.0 * PANE + 2.0 * GAP - (WIDTH - SIDEBAR - MARGIN);

fn sidebar(c: &Colors, m: &Moment) -> Div {
    let along = m.along.clamp(0.0, 1.0);
    // Which chat is the one you are in.
    let chosen = [
        1.0 - m.switched,
        m.switched * (1.0 - along),
        along * (1.0 - m.taken),
        m.taken,
    ];
    rect(0.0, 0.0, SIDEBAR, HEIGHT)
        .place()
        .child(
            div()
                .absolute()
                .left(px(16.0))
                .top(px(17.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.muted))
                .child(modal_icon("titlebar/folder.svg", 13.0, c.muted))
                .child(words::tr_text("Corner bakery")),
        )
        .children(CHATS.iter().enumerate().map(|(index, chat)| {
            row(index)
                .place()
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .bg(hsla(rgba_of(c.text, 0.1 * chosen[index])))
                .child(label(c, chat, 12.0))
        }))
}

/// The chat you are in, in Classic a card with tabs and in Flow the second pane; and the two others,
/// which grow out of their tabs.
fn strip(c: &Colors, m: &Moment) -> Div {
    let card = rect(0.0, MARGIN, WIDTH - SIDEBAR - MARGIN, TALL);
    let open = m.flow.clamp(0.0, 1.0);
    let along = m.along.clamp(0.0, 1.0);
    let shift = -ALONG * m.along;
    let moved = |r: Rect| rect(r.x + shift, r.y, r.w, r.h);
    let inside = |r: Rect| rect(0.0, BAR - 1.0, r.w - 2.0, r.h - BAR - 1.0);
    let full = |r: Rect, chat: &Chat, opacity: f32| {
        inside(r)
            .place()
            .opacity(opacity)
            .child(body(c, chat, 14.0))
    };
    let at_label = |r: Rect, from_tab: f32| {
        rect(
            r.x + lerp(9.0, 12.0, from_tab),
            r.y + lerp((TAB_TALL - 16.0) / 2.0, (BAR - 16.0) / 2.0, from_tab),
            r.w - 18.0,
            16.0,
        )
    };
    let mut drawn = Vec::new();
    // The one you are in goes under the two that grow over it.
    let main = moved(card.toward(slot(1), m.flow));
    drawn.push(
        pane(c, main, open * (1.0 - along), 1.0)
            .child(full(main, &CHATS[0], (1.0 - m.switched) * (1.0 - open)))
            .child(full(main, &CHATS[1], m.switched)),
    );
    // In Classic the tab that is open is lit.
    for (index, lit) in [(0, 1.0 - m.switched), (1, m.switched)] {
        drawn.push(
            tab(index)
                .place()
                .rounded(px(6.0))
                .bg(hsla(rgba_of(c.text, 0.11 * lit)))
                .opacity(1.0 - open),
        );
    }
    let main_label = moved(tab(1).toward(rect(slot(1).x, MARGIN, PANE, BAR), m.flow));
    drawn.push(
        at_label(main_label, open)
            .place()
            .child(label(c, &CHATS[1], 12.0)),
    );
    for index in [0, 2] {
        // Down first and then across, so they pass over the middle one for a moment only.
        let ahead = 1.0 - (1.0 - open) * (1.0 - open);
        let grown = Rect {
            h: lerp(TAB_TALL, TALL, ahead),
            ..tab(index).toward(slot(index), m.flow)
        };
        let grown = moved(grown);
        // The card shows at once, so the tab is seen turning into it.
        let card_there = (open * 5.0).min(1.0);
        let inside_there = ((open - 0.35) / 0.65).clamp(0.0, 1.0);
        let focused = if index == 2 { along } else { 0.0 };
        let mut one = pane(c, grown, focused, card_there);
        let stays = if index == 2 { 1.0 - m.taken } else { 1.0 };
        one = one.child(full(grown, &CHATS[index], inside_there * stays));
        if index == 2 {
            one = one.child(full(grown, &CHATS[3], m.taken));
        }
        drawn.push(one);
        let name = at_label(grown, open);
        drawn.push(
            name.place()
                .opacity(stays)
                .child(label(c, &CHATS[index], 12.0)),
        );
        if index == 2 && m.taken > 0.0 {
            drawn.push(
                name.place()
                    .opacity(m.taken)
                    .child(label(c, &CHATS[3], 12.0)),
            );
        }
    }
    rect(SIDEBAR, 0.0, WIDTH - SIDEBAR, HEIGHT)
        .place()
        .overflow_hidden()
        .children(drawn)
}

fn pointer(c: &Colors, m: &Moment) -> Option<Div> {
    let pointer = m.pointer?;
    let (goal, from) = match pointer.goal {
        Goal::Tab => (tab(1), (SIDEBAR + 300.0, 190.0)),
        Goal::Row => (row(3), (SIDEBAR + 90.0, 236.0)),
    };
    let left = if pointer.goal == Goal::Tab {
        SIDEBAR
    } else {
        0.0
    };
    let x = lerp(from.0, left + goal.x + goal.w * 0.62, pointer.near);
    let y = lerp(from.1, goal.y + goal.h * 0.55, pointer.near);
    Some(pointer_at(c, x, y, pointer.opacity, pointer.click))
}

/// A mouse pointer with its tip at `x`, `y`, and the ring of its click.
pub(super) fn pointer_at(c: &Colors, x: f32, y: f32, opacity: f32, click: Option<f32>) -> Div {
    let ring = click.map(|far| {
        let size = lerp(8.0, 30.0, far);
        rect(-size / 2.0, -size / 2.0, size, size)
            .place()
            .rounded_full()
            .border_2()
            .border_color(hsla(rgba_of(c.text, 0.55 * (1.0 - far))))
    });
    let arrow = |size: f32, inset: f32, color: Rgba| {
        rect(-3.0 - inset, -3.0 - inset, size, size)
            .place()
            .child(modal_icon("titlebar/pointer-filled.svg", size, color))
    };
    rect(x, y, 0.0, 0.0)
        .place()
        .opacity(opacity)
        .children(ring)
        .child(arrow(22.0, 1.0, c.pane))
        .child(arrow(20.0, 0.0, c.text))
}

/// The small window both pictures are drawn in.
pub(super) fn frame(c: &Colors, width: f32, height: f32) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(12.0))
        .bg(hsla(c.ground))
        .overflow_hidden()
}

pub(super) fn picture(c: &Colors, m: &Moment) -> AnyElement {
    frame(c, WIDTH, HEIGHT)
        .child(
            rect(0.0, 0.0, WIDTH, HEIGHT)
                .place()
                .opacity(m.opacity)
                .child(sidebar(c, m))
                .child(strip(c, m))
                .children(pointer(c, m)),
        )
        .into_any_element()
}
