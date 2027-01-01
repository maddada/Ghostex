//! What the picture is made of: its colours, the made-up chats, and what a pane shows. scene.rs puts
//! them where a moment of story.rs has them, and gesture.rs draws the hand.

use super::super::native_modal_kit::*;
use super::story::Moment;
use super::{gesture, scene};
use gpui::{
    AnyElement, Div, IntoElement as _, ParentElement as _, Rgba, Styled as _, div,
    prelude::FluentBuilder as _, px, rgb,
};

pub(super) const WIDTH: f32 = 640.0;
pub(super) const HEIGHT: f32 = 292.0;

pub(super) const SIDEBAR: f32 = 146.0;
pub(super) const MARGIN: f32 = 8.0;
pub(super) const GAP: f32 = 8.0;
pub(super) const PANE: f32 = 210.0;
pub(super) const TALL: f32 = HEIGHT - 2.0 * MARGIN;
pub(super) const BAR: f32 = 34.0;
pub(super) const RADIUS: f32 = 10.0;
pub(super) const TAB: f32 = 128.0;
pub(super) const TAB_TALL: f32 = 24.0;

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

/// A made-up chat, or a view.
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
    Files,
}

const CLAUDE: Option<(u32, u32)> = Some((0xd97757, 0xc4613f));

const fn claude(name: &'static str, shows: Shows) -> Chat {
    Chat {
        name,
        icon: "agent-icons/claude.svg",
        brand: CLAUDE,
        shows,
    }
}

const fn codex(name: &'static str, shows: Shows) -> Chat {
    Chat {
        name,
        icon: "agent-icons/codex.svg",
        brand: None,
        shows,
    }
}

/// A project of the sidebar.
pub(super) struct Project {
    pub name: &'static str,
    pub chats: &'static [Chat],
}

/// The chat that is opened beside, the one that is dragged out, and the view.
pub(super) const BESIDE: usize = 3;
pub(super) const DRAGGED: usize = 4;
pub(super) const VIEW: Chat = Chat {
    name: "Files",
    icon: "titlebar/file-text.svg",
    brand: None,
    shows: Shows::Files,
};

/// A pane nothing is open in yet.
pub(super) const EMPTY: Chat = Chat {
    name: "New pane",
    icon: "titlebar/layout-grid.svg",
    brand: None,
    shows: Shows::Files,
};

/// The first Space: a project with three chats open, and one with two.
pub(super) const BAKERY: Project = Project {
    name: "Corner bakery",
    chats: &[
        claude("Menu page", Shows::Menu),
        codex("Shop hours", Shows::Hours),
        claude("Order form", Shows::Orders),
        codex("Photo album", Shows::Photos),
        claude("Price list", Shows::Menu),
    ],
};
pub(super) const GARDEN: Project = Project {
    name: "Garden club",
    chats: &[
        codex("Planting plan", Shows::Hours),
        claude("Spring letter", Shows::Photos),
    ],
};
/// The next Space.
pub(super) const TRIP: Project = Project {
    name: "Family trip",
    chats: &[
        claude("Packing list", Shows::Orders),
        codex("Train times", Shows::Hours),
        claude("Places to eat", Shows::Menu),
    ],
};

#[derive(Clone, Copy)]
pub(super) struct Colors {
    light: bool,
    pub ground: Rgba,
    pub pane: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    bar: Rgba,
    pub faint: Rgba,
    said: Rgba,
    pub focus: Rgba,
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

pub(super) fn bar(color: Rgba, w: f32, h: f32) -> Div {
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
    // A view has no messages.
    if chat.shows == Shows::Files {
        return div().size_full().p(px(pad)).child(thing(c, chat));
    }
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
        // Folders with their files under them.
        Shows::Files => rows(10.0).pt(px(2.0)).children(
            [
                (0.0, true, 0.42),
                (1.0, false, 0.5),
                (1.0, false, 0.36),
                (0.0, true, 0.34),
                (1.0, false, 0.58),
                (1.0, false, 0.44),
                (0.0, false, 0.4),
                (0.0, false, 0.3),
            ]
            .map(|(deep, folder, w)| {
                let (icon, color) = match folder {
                    true => ("titlebar/folder.svg", blue),
                    false => ("titlebar/file.svg", c.muted),
                };
                div()
                    .w_full()
                    .pl(px(16.0 * deep))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(modal_icon(icon, 12.0, color).flex_none())
                    .child(bar(c.bar, w, 5.0))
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

/// The made-up window's own ground.
fn frame() -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .rounded(px(12.0))
        .overflow_hidden()
}

pub(super) fn picture(c: &Colors, m: &Moment, spaces: bool) -> AnyElement {
    let inside = rect(0.0, 0.0, WIDTH, HEIGHT)
        .place()
        .opacity(m.opacity)
        .child(scene::sidebar(c, m, spaces))
        .child(scene::strip(c, m))
        .children(gesture::hand(c, m, spaces));
    frame().bg(hsla(c.ground)).child(inside).into_any_element()
}
