//! Where everything is at a moment of story.rs: the sidebar, Classic's card with its tabs, and Flow's
//! strips of panes.

use super::super::native_modal_kit::*;
use super::picture::*;
use super::story::{Goal, Moment};
use gpui::{
    Div, FontWeight, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

const ROW: f32 = 25.0;
const ROW_STEP: f32 = 27.0;
/// The row of Space icons, for someone who has Spaces on.
const SPACES_TALL: f32 = 28.0;
const VIEW: f32 = WIDTH - SIDEBAR - MARGIN;
const STEP: f32 = PANE + GAP;
/// What an empty pane offers here, two in a row, and the one that is picked.
const CARDS: [(&str, &str); 6] = [
    ("Chat", "titlebar/message-circle.svg"),
    ("Terminal", "titlebar/terminal-2.svg"),
    ("Browser", "titlebar/world.svg"),
    ("Automate", "titlebar/bolt.svg"),
    ("Files", "titlebar/file-text.svg"),
    ("Changes", "titlebar/file-diff.svg"),
];
/// How long the line under each name is: a bar, like all words that need not be read.
const CARD_LINES: [f32; 6] = [0.72, 0.84, 0.78, 0.7, 0.8, 0.86];
const PICKED: usize = 4;
const CARDS_LEFT: f32 = 11.0;
const CARDS_TOP: f32 = BAR + 56.0;
const CARD_GAP: f32 = 6.0;
const CARD: f32 = (PANE - 2.0 * CARDS_LEFT - CARD_GAP) / 2.0;
const CARD_TALL: f32 = 46.0;

fn slot(index: usize) -> Rect {
    rect(index as f32 * STEP, MARGIN, PANE, TALL)
}

pub(super) fn tab(index: usize) -> Rect {
    rect(
        5.0 + index as f32 * (TAB + 4.0),
        MARGIN + (BAR - TAB_TALL) / 2.0,
        TAB,
        TAB_TALL,
    )
}

/// The top of a project in the sidebar, `above` it so many rows and projects.
fn project_top(rows: usize, projects: usize, spaces: bool) -> f32 {
    let spaces = if spaces { SPACES_TALL } else { 0.0 };
    spaces + 14.0 + rows as f32 * ROW_STEP + projects as f32 * 33.0
}

fn row_at(top: f32, index: usize) -> Rect {
    rect(
        8.0,
        top + 24.0 + index as f32 * ROW_STEP,
        SIDEBAR - 16.0,
        ROW,
    )
}

/// The row of the first project's chat `index`.
pub(super) fn row(index: usize, spaces: bool) -> Rect {
    row_at(project_top(0, 0, spaces), index)
}

fn project(c: &Colors, project: &Project, top: f32, lit: impl Fn(usize) -> f32) -> Vec<Div> {
    let name = div()
        .absolute()
        .left(px(16.0))
        .top(px(top))
        .w(px(SIDEBAR - 24.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(c.muted))
        .child(modal_icon("titlebar/folder.svg", 13.0, c.muted).flex_none())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(words::tr_text(project.name)),
        );
    let rows = project.chats.iter().enumerate().map(|(index, chat)| {
        row_at(top, index)
            .place()
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(7.0))
            .bg(hsla(rgba_of(c.text, 0.1 * lit(index))))
            .child(label(c, chat, 12.0))
    });
    std::iter::once(name).chain(rows).collect()
}

/// The icons of the Spaces, the one you are in lit.
fn spaces_row(c: &Colors, space: f32) -> Div {
    let icons = [
        "titlebar/rocket.svg",
        "titlebar/home.svg",
        "titlebar/book.svg",
    ];
    let lit = [1.0 - space, space, 0.0];
    rect(8.0, 9.0, SIDEBAR - 16.0, 22.0)
        .place()
        .flex()
        .gap(px(5.0))
        .children(icons.into_iter().zip(lit).map(|(icon, lit)| {
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(hsla(rgba_of(c.text, 0.04 + 0.1 * lit)))
                .child(modal_icon(icon, 12.0, css_mix(c.text, lit, c.muted)))
        }))
}

pub(super) fn sidebar(c: &Colors, m: &Moment, spaces: bool) -> Div {
    let there = m.project.clamp(0.0, 1.0);
    let space = m.space.clamp(0.0, 1.0);
    let list = |away: f32| {
        rect(away * 26.0, 0.0, SIDEBAR, HEIGHT)
            .place()
            .opacity(1.0 - away.abs())
    };
    // In Classic the first tab is the one you are in until the second is clicked.
    let bakery = |index: usize| {
        let lit = match index {
            0 => 1.0 - m.switched,
            1 => m.switched * m.focus[0],
            index => m.focus[index - 1],
        };
        lit * (1.0 - there)
    };
    let garden = |index: usize| if index == 0 { there } else { 0.0 };
    let trip = |index: usize| if index == 0 { 1.0 } else { 0.0 };
    let first = project_top(0, 0, spaces);
    let second = project_top(BAKERY.chats.len(), 1, spaces);
    rect(0.0, 0.0, SIDEBAR, HEIGHT)
        .place()
        .overflow_hidden()
        .when(spaces, |all| all.child(spaces_row(c, space)))
        .when(space < 1.0, |all| {
            all.child(
                list(-space)
                    .children(project(c, &BAKERY, first, bakery))
                    .children(project(c, &GARDEN, second, garden)),
            )
        })
        .when(space > 0.0, |all| {
            all.child(list(1.0 - space).children(project(c, &TRIP, first, trip)))
        })
}

/// Where a pane's name is, on its way from the tab.
fn bar_label(r: Rect, from_tab: f32) -> Rect {
    rect(
        r.x + lerp(9.0, 12.0, from_tab),
        r.y + lerp((TAB_TALL - 16.0) / 2.0, (BAR - 16.0) / 2.0, from_tab),
        r.w - 18.0,
        16.0,
    )
}

fn inside(r: Rect) -> Rect {
    rect(0.0, BAR - 1.0, r.w - 2.0, r.h - BAR - 1.0)
}

fn shows(c: &Colors, r: Rect, chat: &Chat, opacity: f32) -> Div {
    inside(r)
        .place()
        .opacity(opacity)
        .child(body(c, chat, 14.0))
}

/// New pane and close, on the pane you are in.
fn buttons(c: &Colors, opacity: f32, pressed: f32) -> Div {
    let button = |icon: &'static str, lit: f32| {
        div()
            .size(px(20.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .bg(hsla(rgba_of(c.text, 0.14 * lit)))
            .child(modal_icon(icon, 12.0, css_mix(c.text, lit, c.muted)))
    };
    div()
        .absolute()
        .right(px(6.0))
        .top(px((BAR - 20.0) / 2.0 - 1.0))
        .flex()
        .gap(px(2.0))
        .opacity(opacity)
        .child(button("titlebar/layout-grid.svg", pressed))
        .child(button("titlebar/x.svg", 0.0))
}

/// A pane that stands in a strip.
fn standing(c: &Colors, r: Rect, chat: &Chat, focused: f32, bars: f32, pressed: f32) -> Div {
    // Its words keep their place while it opens.
    let whole = Rect { w: PANE, ..r };
    let bar = rect(0.0, 0.0, PANE, BAR);
    // The buttons come once there is room for them beside the name.
    let roomy = ((r.w / PANE - 0.7) / 0.3).clamp(0.0, 1.0);
    pane(c, r, focused, 1.0)
        .child(bar.place().bg(hsla(rgba_of(c.text, 0.12 * bars))))
        .child(
            rect(12.0, (BAR - 16.0) / 2.0 - 1.0, PANE - 74.0, 16.0)
                .place()
                .child(label(c, chat, 12.0)),
        )
        .child(buttons(c, focused * roomy, pressed))
        .child(shows(c, whole, chat, 1.0))
}

/// The left edges of the first project's panes on the strip, in their order there: Menu page, Shop
/// hours, Order form, the dragged one, the view, and the one opened beside; and where the strip is.
struct Places {
    at: [f32; 6],
    camera: f32,
}

fn places(m: &Moment) -> Places {
    let wide = [1.0, 1.0, 1.0, m.room, m.view, m.beside];
    let mut at = [0.0; 6];
    let mut x = 0.0;
    for (index, wide) in wide.into_iter().enumerate() {
        at[index] = x;
        x += STEP * wide.max(0.0);
    }
    // The last pane at the right edge; then the new one there; then two from the left, twice.
    let along = 3.0 * STEP - GAP - VIEW;
    let beside = 4.0 * STEP - GAP - VIEW;
    let camera = along * m.along
        + (beside - along) * m.beside
        + (2.0 * STEP - beside) * m.room
        + STEP * m.view;
    Places { at, camera }
}

/// The left edge of the dragged chat's pane once it stands, before the view opens: the second place.
const DRAGGED_AT: f32 = STEP;

/// The middle of the room the dragged chat gets.
pub(super) fn gap() -> (f32, f32) {
    (DRAGGED_AT + PANE * 0.5, HEIGHT * 0.5)
}

/// The middle of the New pane button that is used.
pub(super) fn new_pane_button() -> (f32, f32) {
    (
        DRAGGED_AT + PANE - 1.0 - 6.0 - 20.0 - 2.0 - 10.0,
        MARGIN + BAR / 2.0,
    )
}

/// The card `index` in an empty pane.
fn card_at(index: usize) -> Rect {
    rect(
        CARDS_LEFT + (index % 2) as f32 * (CARD + CARD_GAP),
        CARDS_TOP + (index / 2) as f32 * (CARD_TALL + CARD_GAP),
        CARD,
        CARD_TALL,
    )
}

/// The middle of the card that is picked: its pane stands where the one with the button stood.
pub(super) fn picked_card() -> (f32, f32) {
    let card = card_at(PICKED);
    (
        DRAGGED_AT + card.x + card.w * 0.6,
        MARGIN + card.y + card.h * 0.6,
    )
}

/// An empty pane, before a view is picked in it.
fn empty_pane(c: &Colors, r: Rect, m: &Moment) -> Div {
    let near = match m.hand {
        Some(hand) if hand.to == Goal::ViewCard => ((hand.near - 0.75) / 0.25).max(0.0),
        _ => 0.0,
    };
    let roomy = ((r.w / PANE - 0.7) / 0.3).clamp(0.0, 1.0);
    let line = |top: f32, size: f32| {
        rect(0.0, top, PANE - 2.0, size + 4.0)
            .place()
            .px(px(CARDS_LEFT))
            .text_center()
            .truncate()
            .text_size(px(size))
            .line_height(px(size + 4.0))
            .text_color(hsla(c.text))
    };
    let cards = CARDS.into_iter().enumerate().map(|(index, (name, icon))| {
        let lit = if index == PICKED { near } else { 0.0 };
        card_at(index)
            .place()
            .px(px(8.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(css_mix(c.focus, lit, c.line)))
            .bg(hsla(rgba_of(c.text, 0.03 + 0.07 * lit)))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(modal_icon(icon, 11.0, css_mix(c.text, lit, c.muted)).flex_none())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .line_height(px(14.0))
                            .text_color(hsla(c.text))
                            .child(words::tr_text(name)),
                    ),
            )
            .child(bar(c.faint, CARD_LINES[index], 4.0))
    });
    pane(c, r, m.focus[4], 1.0)
        .child(
            rect(12.0, (BAR - 16.0) / 2.0 - 1.0, PANE - 74.0, 16.0)
                .place()
                .child(label(c, &EMPTY, 12.0)),
        )
        .child(buttons(c, m.focus[4] * roomy, 0.0))
        .child(
            line(BAR + 26.0, 12.0)
                .font_weight(FontWeight::SEMIBOLD)
                .child(words::tr_text("Open a view")),
        )
        .children(cards)
}

/// The first project's panes side by side, as they open one after the other.
fn bakery(c: &Colors, m: &Moment) -> Vec<Div> {
    let Places { at, camera } = places(m);
    let opened = |index: usize, wide: f32| {
        let w = (PANE * wide).max(0.0);
        rect(at[index] - camera, MARGIN, w, TALL)
    };
    let chats = BAKERY.chats;
    let mut panes = vec![
        standing(c, opened(0, 1.0), &chats[0], 0.0, m.bars, 0.0),
        standing(c, opened(1, 1.0), &chats[1], m.focus[0], m.bars, 0.0),
        standing(c, opened(2, 1.0), &chats[2], m.focus[1], m.bars, 0.0),
    ];
    if m.beside > 0.0 {
        let r = opened(5, m.beside);
        panes.push(standing(c, r, &chats[BESIDE], m.focus[2], 0.0, 0.0));
    }
    if m.room > 0.0 {
        let r = opened(3, m.room);
        if m.placed < 1.0 {
            panes.push(
                r.place()
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_dashed()
                    .border_color(hsla(c.focus))
                    .bg(hsla(rgba_of(c.text, 0.05)))
                    .opacity(m.room.min(1.0)),
            );
        }
        if m.placed > 0.0 {
            let pane = standing(c, r, &chats[DRAGGED], m.focus[3], 0.0, m.pressed);
            panes.push(pane.opacity(m.placed));
        }
    }
    if m.view > 0.0 {
        let r = opened(4, m.view);
        if m.picked < 1.0 {
            panes.push(empty_pane(c, r, m));
        }
        if m.picked > 0.0 {
            let view = standing(c, r, &super::picture::VIEW, m.focus[4], 0.0, 0.0);
            panes.push(view.opacity(m.picked));
        }
    }
    panes
}

/// A project whose panes only stand there.
fn standing_project(c: &Colors, chats: &[Chat], bars: f32) -> Vec<Div> {
    let panes = chats.iter().enumerate();
    panes
        .map(|(index, chat)| {
            let focused = if index == 0 { 1.0 } else { 0.0 };
            standing(c, slot(index), chat, focused, bars, 0.0)
        })
        .collect()
}

pub(super) fn strip(c: &Colors, m: &Moment) -> Div {
    let all = rect(SIDEBAR, 0.0, WIDTH - SIDEBAR, HEIGHT)
        .place()
        .overflow_hidden();
    if !m.in_panes {
        return all.children(opens_out(c, m));
    }
    let layer = |y: f32, opacity: f32| {
        rect(0.0, y, WIDTH - SIDEBAR, HEIGHT)
            .place()
            .opacity(opacity)
    };
    let space = m.space.clamp(0.0, 1.0);
    all.when(space < 1.0, |all| {
        all.child(layer(-HEIGHT * m.project, 1.0 - space).children(bakery(c, m)))
    })
    .when(m.project.abs() > 0.001, |all| {
        let from_below = HEIGHT * (1.0 - m.project);
        all.child(layer(from_below, 1.0).children(standing_project(c, GARDEN.chats, m.bars)))
    })
    .when(space > 0.0, |all| {
        all.child(layer(0.0, space).children(standing_project(c, TRIP.chats, 0.0)))
    })
}

/// Classic turning into Flow: the chat you are in is a card with tabs and becomes the second pane,
/// and the two others grow out of their tabs.
fn opens_out(c: &Colors, m: &Moment) -> Vec<Div> {
    let chats = BAKERY.chats;
    let card = rect(0.0, MARGIN, VIEW, TALL);
    let open = m.flow.clamp(0.0, 1.0);
    let mut drawn = Vec::new();
    // The one you are in goes under the two that grow over it.
    let main = card.toward(slot(1), m.flow);
    drawn.push(
        pane(c, main, open, 1.0)
            .child(shows(c, main, &chats[0], (1.0 - m.switched) * (1.0 - open)))
            .child(shows(c, main, &chats[1], m.switched))
            .child(buttons(c, open, 0.0)),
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
    let main_label = tab(1).toward(rect(slot(1).x, MARGIN, PANE, BAR), m.flow);
    drawn.push(
        bar_label(main_label, open)
            .place()
            .child(label(c, &chats[1], 12.0)),
    );
    for index in [0, 2] {
        // Down first and then across, so they pass over the middle one for a moment only.
        let ahead = 1.0 - (1.0 - open) * (1.0 - open);
        let grown = Rect {
            h: lerp(TAB_TALL, TALL, ahead),
            ..tab(index).toward(slot(index), m.flow)
        };
        // The card shows at once, so the tab is seen turning into it.
        let card_there = (open * 5.0).min(1.0);
        let inside_there = ((open - 0.35) / 0.65).clamp(0.0, 1.0);
        drawn.push(pane(c, grown, 0.0, card_there).child(shows(
            c,
            grown,
            &chats[index],
            inside_there,
        )));
        drawn.push(
            bar_label(grown, open)
                .place()
                .child(label(c, &chats[index], 12.0)),
        );
    }
    drawn
}
