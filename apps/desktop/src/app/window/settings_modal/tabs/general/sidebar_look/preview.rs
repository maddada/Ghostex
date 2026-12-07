//! The Sidebar page's preview: a small sidebar with made-up projects, a session group and
//! sessions, drawn with the sidebar's own icons and sizes, showing what the saved settings show. A
//! part a change brings in grows in with a highlight; a part it takes away is outlined with a
//! dashed line, then folds out. The parts of the row the pointer is on are outlined.
//!
//! CDXC:Settings 2026-12-07 WHY:
//! The preview is drawn, not the real sidebar scaled down, for the reason the Experience preview
//! is (tabs/general/experience/preview.rs): the sidebar renderer draws live sessions from the
//! app's stores, which the Settings window does not hold, and GPUI cannot scale an element tree.
//! The highlights are the page's foreground, never a colour, so nothing reads as an accent.
use super::super::super::super::super::native_modal_kit::*;
use super::super::super::super::palette::SettingsPalette;
use super::motion::{Look, Part, SidebarLookMotion};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rgba,
    SharedString, Styled as _, div, px, rgb,
};
use gpui_component::{h_flex, v_flex};
use std::collections::HashMap;

/// The preview's scale: the sidebar's own sizes times this.
const SCALE: f32 = 0.86;
/// The preview's width and height, before the scale.
pub(super) const WIDTH: f32 = 340.0;
const HEIGHT: f32 = 600.0;

fn z(size: f32) -> Pixels {
    px(size * SCALE)
}

fn icon(path: &'static str, size: f32, color: Rgba) -> gpui::Svg {
    modal_icon(path, size * SCALE, color)
}

/// The colours the preview draws with, from the Settings palette.
struct Ink {
    window: Rgba,
    side: Rgba,
    card: Rgba,
    line: Rgba,
    fg: Rgba,
    muted: Rgba,
    dim: Rgba,
    selected: Rgba,
    gold: Rgba,
    claude: Rgba,
    codex: Rgba,
    pink: Rgba,
    added: Rgba,
    removed: Rgba,
}

impl Ink {
    fn new(p: &SettingsPalette) -> Self {
        let tone = |dark: u32, light: u32| rgb(if p.light { light } else { dark });
        Self {
            window: p.surface,
            side: css_mix(p.foreground, 0.025, p.surface),
            card: p.raised,
            line: p.hairline,
            fg: p.foreground,
            muted: p.muted,
            dim: css_mix(p.muted, 0.7, p.surface),
            selected: css_mix(p.foreground, 0.11, p.surface),
            gold: tone(0xd6a740, 0xa87a12),
            claude: tone(0xd97757, 0xc4623f),
            codex: tone(0xd4d4d4, 0x404040),
            pink: tone(0xe0679b, 0xc2407a),
            added: tone(0x7fbf7f, 0x2f7d32),
            removed: tone(0xc98585, 0xb44444),
        }
    }
}

/// What the preview needs from the page: whether each part shows, and how it moves.
pub(super) struct PreviewState<'a> {
    pub(super) shown: HashMap<Part, bool>,
    pub(super) motion: &'a SidebarLookMotion,
}

impl PreviewState<'_> {
    fn shows(&self, part: Part) -> bool {
        self.shown.get(&part).copied().unwrap_or(false)
    }

    fn look(&self, part: Part) -> Look {
        self.motion.look(part, self.shows(part))
    }
}

/// The highlight, the going-away outline or the pointed-at outline around a part, all in the
/// page's foreground.
fn marked(look: Look, ink: &Ink, content: impl IntoElement) -> gpui::Div {
    let edge = if look.leaving {
        css_fade(ink.muted, 0.9)
    } else if look.glow > 0.0 {
        css_fade(ink.fg, 0.6 * look.glow)
    } else if look.lit {
        css_fade(ink.fg, 0.4)
    } else {
        css_fade(ink.fg, 0.0)
    };
    div()
        .rounded(z(6.0))
        .border_1()
        .border_color(hsla(edge))
        .when(look.leaving, |this| this.border_dashed().opacity(0.55))
        .when(look.glow > 0.0, |this| {
            this.bg(hsla(css_fade(ink.fg, 0.12 * look.glow)))
        })
        .child(content)
}

/// A part in a row: `width` (with its `gap` before it) times how much of it shows.
fn inline_part(
    look: Look,
    width: f32,
    gap: f32,
    ink: &Ink,
    content: impl IntoElement,
) -> AnyElement {
    if look.size <= 0.0 {
        return div().into_any_element();
    }
    div()
        .flex_shrink_0()
        .w(z((width + gap) * look.size))
        .overflow_hidden()
        .opacity(look.size)
        .child(
            h_flex().w(z(width + gap)).pl(z(gap)).child(
                marked(look, ink, content)
                    .w(z(width))
                    .flex()
                    .items_center()
                    .justify_center(),
            ),
        )
        .into_any_element()
}

/// A part on its own line, `height` tall, times how much of it shows.
fn block_part(look: Look, height: f32, ink: &Ink, content: impl IntoElement) -> AnyElement {
    if look.size <= 0.0 {
        return div().into_any_element();
    }
    div()
        .w_full()
        .flex_shrink_0()
        .h(z(height * look.size))
        .overflow_hidden()
        .opacity(look.size)
        .child(marked(look, ink, content).w_full().h(z(height)))
        .into_any_element()
}

fn label(text: &'static str, size: f32, color: Rgba) -> gpui::Div {
    div()
        .text_size(z(size))
        .line_height(z(size * 1.35))
        .text_color(hsla(color))
        .whitespace_nowrap()
        .child(text)
}

/// A part that shows only while its row is pointed at, when `on_hover` is on: clear at rest, in
/// full while `group` is hovered. While it is going away it stays in sight for its outline.
fn hover_only(content: gpui::Div, look: Look, on_hover: bool, group: &SharedString) -> gpui::Div {
    content.when(on_hover && !look.leaving, |this| {
        this.opacity(0.0)
            .group_hover(group.clone(), |style| style.opacity(1.0))
    })
}

pub(super) fn preview(p: &SettingsPalette, state: &PreviewState) -> AnyElement {
    let ink = Ink::new(p);
    h_flex()
        .id("sidebar-look-preview")
        .w(px(WIDTH))
        .h(z(HEIGHT))
        .flex_shrink_0()
        .items_stretch()
        .rounded(z(14.0))
        .border_1()
        .border_color(hsla(ink.line))
        .bg(hsla(ink.window))
        .overflow_hidden()
        .child(inline_part(
            state.look(Part::Rail),
            44.0,
            0.0,
            &ink,
            rail(&ink),
        ))
        .child(sidebar(&ink, state))
        .into_any_element()
}

fn rail(ink: &Ink) -> gpui::Div {
    let icons = [
        "titlebar/layout-sidebar.svg",
        "titlebar/search.svg",
        "titlebar/users.svg",
        "titlebar/clock.svg",
        "titlebar/dots.svg",
    ];
    v_flex()
        .h(z(HEIGHT))
        .w_full()
        .items_center()
        .gap(z(18.0))
        .pt(z(16.0))
        .border_r_1()
        .border_color(hsla(ink.line))
        .children(icons.map(|path| icon(path, 17.0, ink.muted)))
}

fn sidebar(ink: &Ink, state: &PreviewState) -> gpui::Div {
    let top = h_flex()
        .h(z(30.0))
        .px(z(4.0))
        .items_center()
        .child(inline_part(
            state.look(Part::ClassicTop),
            44.0,
            0.0,
            ink,
            h_flex()
                .gap(z(10.0))
                .child(icon("titlebar/layout-sidebar.svg", 15.0, ink.muted))
                .child(icon("titlebar/search.svg", 15.0, ink.muted)),
        ))
        .child(div().flex_1())
        .child(
            h_flex()
                .gap(z(10.0))
                .child(icon("titlebar/folder-plus.svg", 15.0, ink.muted))
                .child(icon("titlebar/bell.svg", 15.0, ink.muted))
                .child(icon("titlebar/menu-2.svg", 15.0, ink.muted)),
        );
    let new_session = h_flex()
        .h(z(32.0))
        .px(z(10.0))
        .gap(z(8.0))
        .items_center()
        .rounded(z(8.0))
        .bg(hsla(ink.card))
        .child(icon("titlebar/plus.svg", 14.0, ink.muted))
        .child(label("New session", 13.5, ink.fg));
    v_flex()
        .flex_1()
        .min_w_0()
        .px(z(8.0))
        .py(z(10.0))
        .bg(hsla(ink.side))
        .child(top)
        .child(block_part(
            state.look(Part::NewSessionButton),
            40.0,
            ink,
            div().pt(z(8.0)).child(new_session),
        ))
        .child(div().h(z(8.0)))
        .child(project_header(
            0,
            Header {
                name: "Atlas",
                tile: Tile::Letter("A", 0x3b6fd6),
                open: true,
                stats: true,
                computers: true,
                folder: false,
            },
            ink,
            state,
        ))
        .child(session_row(
            0,
            &Row {
                agent: Agent::Coordinator,
                title: "Release plan",
                computer: None,
                time: Some("4m"),
                selected: false,
                question: false,
                links: 0,
            },
            ink,
            state,
        ))
        .child(session_row(
            1,
            &Row {
                agent: Agent::Claude,
                title: "Login redirect fix",
                computer: None,
                time: Some("2m"),
                selected: true,
                question: false,
                links: 2,
            },
            ink,
            state,
        ))
        .child(block_part(
            state.look(Part::LinksSelected),
            24.0,
            ink,
            links_line(
                &[
                    ("titlebar/git-pull-request.svg", "#482"),
                    ("titlebar/circle-dot.svg", "#477"),
                ],
                ink,
            ),
        ))
        .child(session_row(
            2,
            &Row {
                agent: Agent::Codex,
                title: "Flaky test hunt",
                computer: Some(WINDOWS),
                time: Some("18m"),
                selected: false,
                question: true,
                links: 0,
            },
            ink,
            state,
        ))
        .child(session_row(
            3,
            &Row {
                agent: Agent::Browser,
                title: "Pricing page",
                computer: None,
                time: Some("1h"),
                selected: false,
                question: false,
                links: 0,
            },
            ink,
            state,
        ))
        .child(project_header(
            1,
            Header {
                name: "Experiments",
                tile: Tile::Folder,
                open: true,
                stats: false,
                computers: false,
                folder: true,
            },
            ink,
            state,
        ))
        .child(session_row(
            4,
            &Row {
                agent: Agent::Claude,
                title: "Docs cleanup",
                computer: None,
                time: Some("3h"),
                selected: false,
                question: false,
                links: 1,
            },
            ink,
            state,
        ))
        .child(block_part(
            state.look(Part::LinksOther),
            24.0,
            ink,
            links_line(&[("titlebar/git-merge.svg", "#471")], ink),
        ))
        .child(project_header(
            2,
            Header {
                name: "Website",
                tile: Tile::Letter("W", 0x2f8f6a),
                open: false,
                stats: true,
                computers: false,
                folder: false,
            },
            ink,
            state,
        ))
}

const APPLE: &str = "titlebar/brand-apple.svg";
const WINDOWS: &str = "titlebar/brand-windows.svg";

#[derive(Clone, Copy)]
enum Tile {
    Letter(&'static str, u32),
    Folder,
}

struct Header {
    name: &'static str,
    tile: Tile,
    open: bool,
    /// Draws git stats (a project; a session group has none).
    stats: bool,
    /// Draws this computer's and another computer's icons.
    computers: bool,
    /// A session group: its new-session button is one "+".
    folder: bool,
}

/// A computer's icon after a name: shown only on hover when that setting is on, with the dot
/// under it on the computer you're on.
fn computer_icon(
    path: &'static str,
    this_computer: bool,
    group: &SharedString,
    ink: &Ink,
    state: &PreviewState,
) -> gpui::Div {
    let hover_look = state.look(Part::ComputerIconsOnHover);
    let mark = state.look(Part::ComputerMark);
    let content = v_flex()
        .items_center()
        .gap(z(1.5))
        .child(icon(path, 12.0, ink.dim))
        .child(
            div()
                .size(z(3.0))
                .rounded_full()
                .bg(hsla(ink.muted))
                .opacity(if this_computer { mark.size } else { 0.0 }),
        );
    let marked_content = marked(
        if this_computer && (mark.glow > 0.0 || mark.leaving || mark.lit) {
            mark
        } else {
            hover_look
        },
        ink,
        content,
    )
    .px(z(1.0));
    hover_only(
        marked_content,
        hover_look,
        state.shows(Part::ComputerIconsOnHover),
        group,
    )
}

fn project_header(
    index: usize,
    header: Header,
    ink: &Ink,
    state: &PreviewState,
) -> gpui::Stateful<gpui::Div> {
    let group: SharedString = format!("sidebar-look-preview-header-{index}").into();
    let tile = match header.tile {
        Tile::Letter(letter, color) => div()
            .size(z(16.0))
            .rounded(z(3.0))
            .bg(hsla(rgb(color)))
            .flex()
            .items_center()
            .justify_center()
            .text_size(z(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(rgb(0xffffff)))
            .child(letter),
        Tile::Folder => div().child(icon("titlebar/folder.svg", 16.0, ink.muted)),
    };
    let new_session = if header.folder {
        h_flex().child(
            div()
                .size(z(22.0))
                .flex()
                .items_center()
                .justify_center()
                .child(icon("titlebar/plus.svg", 14.0, ink.muted)),
        )
    } else {
        h_flex()
            .child(
                div()
                    .h(z(22.0))
                    .w(z(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("titlebar/message.svg", 14.0, ink.muted)),
            )
            .child(
                div()
                    .h(z(22.0))
                    .w(z(17.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("titlebar/chevron-down.svg", 14.0, ink.muted)),
            )
    };
    let new_width = if header.folder { 22.0 } else { 41.0 };
    h_flex()
        .id(group.clone())
        .group(group.clone())
        .h(z(30.0))
        .mt(z(6.0))
        .px(z(4.0))
        .gap(z(6.0))
        .items_center()
        .rounded(z(5.0))
        .child(icon(
            if header.open {
                "titlebar/chevron-down.svg"
            } else {
                "titlebar/chevron-right.svg"
            },
            12.0,
            ink.muted,
        ))
        .child(inline_part(
            state.look(Part::ProjectIcons),
            16.0,
            0.0,
            ink,
            tile,
        ))
        .child(
            label(header.name, 15.0, ink.fg)
                .font_weight(FontWeight::LIGHT)
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis(),
        )
        .when(header.computers, |this| {
            this.child(computer_icon(APPLE, true, &group, ink, state))
                .child(computer_icon(WINDOWS, false, &group, ink, state))
        })
        .child(div().flex_1())
        .when(header.stats, |this| {
            this.child(inline_part(
                state.look(Part::DiffStats),
                58.0,
                0.0,
                ink,
                h_flex()
                    .gap(z(4.0))
                    .child(label("+128", 12.5, ink.added))
                    .child(label("−42", 12.5, ink.removed)),
            ))
            .child(inline_part(
                state.look(Part::FileCount),
                40.0,
                4.0,
                ink,
                label("6 files", 12.0, ink.dim),
            ))
        })
        .child(inline_part(
            state.look(Part::HeaderNewSession),
            new_width,
            4.0,
            ink,
            new_session,
        ))
}

#[derive(Clone, Copy)]
enum Agent {
    Coordinator,
    Claude,
    Codex,
    Browser,
}

struct Row {
    agent: Agent,
    title: &'static str,
    computer: Option<&'static str>,
    time: Option<&'static str>,
    selected: bool,
    /// Has an unanswered question (Highlight unanswered questions tints it).
    question: bool,
    /// How many pull requests and issues it is linked to.
    links: usize,
}

fn session_row(index: usize, row: &Row, ink: &Ink, state: &PreviewState) -> AnyElement {
    let group: SharedString = format!("sidebar-look-preview-row-{index}").into();
    let (path, color, hover_part) = match row.agent {
        Agent::Coordinator => (
            "titlebar/coordinator-crown.svg",
            ink.gold,
            Part::AgentIconsOnHover,
        ),
        Agent::Claude => (
            "agent-icons/claude.svg",
            ink.claude,
            Part::AgentIconsOnHover,
        ),
        Agent::Codex => ("agent-icons/codex.svg", ink.codex, Part::AgentIconsOnHover),
        Agent::Browser => ("titlebar/world.svg", ink.muted, Part::FaviconsOnHover),
    };
    let hover_look = state.look(hover_part);
    let agent = hover_only(
        marked(hover_look, ink, icon(path, 15.0, color))
            .flex_shrink_0()
            .p(z(1.0)),
        hover_look,
        state.shows(hover_part),
        &group,
    );
    let coordinator = matches!(row.agent, Agent::Coordinator);
    let bold = state.look(Part::BoldCoordinator);
    let title = label(
        row.title,
        13.5,
        if coordinator {
            ink.fg
        } else {
            css_mix(ink.fg, 0.85, ink.side)
        },
    )
    .min_w_0()
    .overflow_hidden()
    .text_ellipsis()
    .when(coordinator && state.shows(Part::BoldCoordinator), |this| {
        this.font_weight(FontWeight::SEMIBOLD)
    });
    let title = if coordinator {
        marked(bold, ink, title).px(z(2.0)).min_w_0()
    } else {
        div().min_w_0().child(title)
    };
    let question = state.look(Part::QuestionHighlight);
    let tint = if row.question { question.size } else { 0.0 };
    let body = h_flex()
        .id(group.clone())
        .group(group.clone())
        .h(z(28.0))
        .pl(z(20.0))
        .pr(z(6.0))
        .gap(z(7.0))
        .items_center()
        .rounded(z(6.0))
        .when(row.selected, |this| this.bg(hsla(ink.selected)))
        .when(tint > 0.0, |this| {
            this.bg(hsla(css_fade(ink.pink, 0.16 * tint)))
        })
        .child(agent)
        .child(title)
        .child(div().flex_1())
        .children(
            row.computer
                .map(|path| computer_icon(path, false, &group, ink, state)),
        )
        .when(row.links > 0, |this| {
            this.child(inline_part(
                state.look(Part::LinkBadges),
                20.0,
                2.0,
                ink,
                h_flex()
                    .h(z(16.0))
                    .px(z(4.0))
                    .gap(z(2.0))
                    .rounded(z(4.0))
                    .bg(hsla(css_fade(ink.fg, 0.1)))
                    .items_center()
                    .child(icon("titlebar/git-pull-request.svg", 10.0, ink.muted))
                    .child(label(
                        if row.links == 1 { "1" } else { "2" },
                        10.5,
                        ink.muted,
                    )),
            ))
        })
        .children(row.time.map(|time| {
            inline_part(
                state.look(Part::LastActive),
                24.0,
                2.0,
                ink,
                label(time, 12.0, ink.dim),
            )
        }));
    if row.question && (question.glow > 0.0 || question.leaving || question.lit) {
        marked(question, ink, body).into_any_element()
    } else {
        body.into_any_element()
    }
}

/// The line of a session's links under its row.
fn links_line(links: &[(&'static str, &'static str)], ink: &Ink) -> gpui::Div {
    h_flex()
        .h_full()
        .pl(z(42.0))
        .gap(z(6.0))
        .items_center()
        .children(links.iter().map(|(path, text)| {
            h_flex()
                .h(z(18.0))
                .px(z(5.0))
                .gap(z(3.0))
                .items_center()
                .rounded(z(5.0))
                .border_1()
                .border_color(hsla(ink.line))
                .child(icon(path, 11.0, ink.muted))
                .child(label(text, 11.0, ink.muted))
        }))
}
