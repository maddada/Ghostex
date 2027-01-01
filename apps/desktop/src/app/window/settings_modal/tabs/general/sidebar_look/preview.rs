//! The Sidebar page's preview: a small sidebar with made-up projects, a session group and
//! sessions, drawn with the sidebar's own icons and sizes, showing what the saved settings show. A
//! part a change brings in grows in with a highlight; a part it takes away is outlined with a
//! dashed line, then folds out. The parts of the row the pointer is on are outlined.
//!
//! CDXC:Settings 2026-12-07 WHY:
//! The preview is drawn, not the real sidebar scaled down, for the reason the old Experience preview
//! is (tabs/general/experience/preview.rs): the sidebar renderer draws live sessions from the
//! app's stores, which the Settings window does not hold, and GPUI cannot scale an element tree.
//! The highlights are the page's foreground, never a colour, so nothing reads as an accent.
use super::super::super::super::super::native_modal_kit::*;
use super::super::super::super::palette::SettingsPalette;
use super::motion::{Layout, Look, Part, SidebarLookMotion};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Rgba, SharedString, Styled as _, div, px, rgb,
};
use gpui_component::{h_flex, v_flex};
use std::collections::HashMap;

/// The preview's scale: the sidebar's own sizes times this.
const SCALE: f32 = 0.86;
/// The preview's width and height, before the scale.
pub(super) const WIDTH: f32 = 340.0;
const HEIGHT: f32 = 600.0;
/// The drawn height of the whole preview.
pub(super) const FULL_HEIGHT: f32 = HEIGHT * SCALE;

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
    pub(super) layout: Layout,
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
    let size = size.max(crate::app::window::native_modal_kit::UI_TEXT_MIN);
    div()
        .text_size(z(size))
        .line_height(z(size * 1.35))
        .text_color(hsla(color))
        .whitespace_nowrap()
        .child(crate::app::window::native_modal_kit::tr_text(text))
}

/// A part that shows only while its row is pointed at, when `on_hover` is on: clear at rest, in
/// full while `group` is hovered. While it is going away it stays in sight for its outline.
fn hover_only(content: gpui::Div, look: Look, on_hover: bool, group: &SharedString) -> gpui::Div {
    content.when(on_hover && !look.leaving, |this| {
        this.opacity(0.0)
            .group_hover(group.clone(), |style| style.opacity(1.0))
    })
}

/// CDXC:Settings 2026-12-10 DECISION:
/// User, of this preview: "please make it not bluish make it match the current theme more pleease". The preview takes the real sidebar's fill (helpers/window_glass.rs `sidebar_chrome_fill`) and, on an art theme, the artwork behind it (helpers/space_tint.rs `sidebar_preview_chrome`), instead of the Settings window's colours with a fixed blue Space tint; the Space tint row fades in the selected Space's own colour, none when it has none.
///
/// `height` up to [`FULL_HEIGHT`]: less, or a lower room for it, shows the top of the sidebar.
pub(super) fn preview(
    p: &SettingsPalette,
    state: &PreviewState,
    height: f32,
    cx: &mut App,
) -> AnyElement {
    let ink = Ink::new(p);
    let (art, top, bottom) =
        crate::app::helpers::sidebar_preview_chrome(state.look(Part::SpaceTint).size, cx);
    let fill = gpui::linear_gradient(
        180.0,
        gpui::linear_color_stop(top, 0.0),
        gpui::linear_color_stop(bottom, 1.0),
    );
    h_flex()
        .id("sidebar-look-preview")
        .relative()
        .w(px(WIDTH))
        .max_w_full()
        .h(px(height))
        .min_h_0()
        .items_stretch()
        .rounded(z(14.0))
        .border_1()
        .border_color(hsla(ink.line))
        .bg(hsla(ink.window))
        .overflow_hidden()
        .children(art)
        .child(div().absolute().top_0().left_0().size_full().bg(fill))
        .child(div().flex_shrink_0().w(z(44.0)).child(rail(&ink)))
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
        .flex_shrink_0()
        .h(z(30.0))
        .px(z(4.0))
        .items_center()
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
    let tint = state.look(Part::SpaceTint);
    let column = v_flex()
        .size_full()
        .px(z(8.0))
        .py(z(10.0))
        .child(top)
        .child(block_part(
            state.look(Part::SpacesBar),
            32.0,
            ink,
            spaces_bar(ink, state),
        ))
        .child(block_part(
            state.look(Part::ComputerTabs),
            32.0,
            ink,
            computer_tabs(ink),
        ))
        .child(block_part(
            state.look(Part::NewSessionButton),
            40.0,
            ink,
            div().pt(z(8.0)).child(new_session),
        ))
        .child(div().flex_shrink_0().h(z(8.0)))
        .child(
            marked(
                state.look(Part::SessionList),
                ink,
                v_flex().children(session_list(ink, state)),
            )
            .w_full(),
        );
    // The tint's own outline goes round the whole column; it has no size to grow.
    marked(Look { size: 1.0, ..tint }, ink, column)
        .flex_1()
        .min_w_0()
        .h_full()
        .rounded(z(0.0))
}

/// The Spaces bar: the Active projects star first, then a tile for each Space.
fn spaces_bar(ink: &Ink, state: &PreviewState) -> gpui::Div {
    let tile = |path: &'static str, selected: bool| {
        div()
            .size(z(24.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(z(6.0))
            .when(selected, |this| this.bg(hsla(ink.selected)))
            .child(icon(path, 14.0, if selected { ink.fg } else { ink.muted }))
    };
    h_flex()
        .h_full()
        .px(z(2.0))
        .items_center()
        .child(inline_part(
            state.look(Part::ActiveStar),
            24.0,
            0.0,
            ink,
            tile("titlebar/star.svg", false),
        ))
        .child(
            h_flex()
                .pl(z(4.0))
                .gap(z(4.0))
                .child(tile("titlebar/briefcase.svg", true))
                .child(tile("titlebar/home.svg", false))
                .child(tile("titlebar/rocket.svg", false)),
        )
}

/// One tab per computer, this computer's selected.
fn computer_tabs(ink: &Ink) -> gpui::Div {
    let tab = |path: &'static str, name: &'static str, selected: bool| {
        h_flex()
            .h(z(24.0))
            .px(z(8.0))
            .gap(z(5.0))
            .items_center()
            .rounded(z(6.0))
            .when(selected, |this| this.bg(hsla(ink.selected)))
            .child(icon(path, 12.0, if selected { ink.fg } else { ink.muted }))
            .child(label(name, 12.5, if selected { ink.fg } else { ink.muted }))
    };
    h_flex()
        .h_full()
        .px(z(2.0))
        .gap(z(4.0))
        .items_center()
        .child(tab(APPLE, "Studio", true))
        .child(tab(WINDOWS, "Office PC", false))
}

/// The made-up sessions, in the order they were last dragged into (Manual).
const SESSIONS: [Session; 7] = [
    Session {
        project: Project::Atlas,
        agent: Agent::Coordinator,
        title: "Release plan",
        computer: None,
        time: "4m",
        minutes: 4,
        created: 1,
        selected: false,
        question: false,
        working: false,
        offline: false,
        copy: false,
        links: 0,
    },
    Session {
        project: Project::Atlas,
        agent: Agent::Claude,
        title: "Login redirect fix",
        computer: None,
        time: "2m",
        minutes: 2,
        created: 4,
        selected: true,
        question: false,
        working: false,
        offline: false,
        copy: false,
        links: 2,
    },
    Session {
        project: Project::Atlas,
        agent: Agent::Codex,
        title: "Flaky test hunt",
        computer: Some(WINDOWS),
        time: "18m",
        minutes: 18,
        created: 3,
        selected: false,
        question: true,
        working: false,
        offline: false,
        copy: false,
        links: 0,
    },
    Session {
        project: Project::Atlas,
        agent: Agent::Claude,
        title: "Pricing page copy",
        computer: None,
        time: "1m",
        minutes: 1,
        created: 5,
        selected: false,
        question: false,
        working: true,
        offline: false,
        copy: false,
        links: 0,
    },
    Session {
        project: Project::Atlas,
        agent: Agent::Codex,
        title: "Nightly build",
        computer: Some(LINUX),
        time: "2d",
        minutes: 2880,
        created: 0,
        selected: false,
        question: false,
        working: false,
        offline: true,
        copy: false,
        links: 0,
    },
    Session {
        project: Project::Experiments,
        agent: Agent::Claude,
        title: "Docs cleanup",
        computer: None,
        time: "3h",
        minutes: 180,
        created: 2,
        selected: false,
        question: false,
        working: false,
        offline: false,
        copy: false,
        links: 1,
    },
    Session {
        project: Project::Atlas,
        agent: Agent::Claude,
        title: "Checkout flow",
        computer: None,
        time: "6m",
        minutes: 6,
        created: 6,
        selected: false,
        question: false,
        working: false,
        offline: false,
        copy: true,
        links: 0,
    },
];

/// The session in Atlas's Launch group, drawn only while session groups are allowed.
const GROUPED_SESSION: Session = Session {
    project: Project::Atlas,
    agent: Agent::Claude,
    title: "Launch checklist",
    computer: None,
    time: "9m",
    minutes: 9,
    created: 0,
    selected: false,
    question: false,
    working: false,
    offline: false,
    copy: false,
    links: 0,
};

/// The sessions that pass `keep`, in the saved order.
fn ordered(order: &str, keep: impl Fn(&Session) -> bool) -> Vec<usize> {
    let mut list: Vec<usize> = (0..SESSIONS.len())
        .filter(|index| keep(&SESSIONS[*index]))
        .collect();
    match order {
        "alphabetical" => list.sort_by_key(|index| SESSIONS[*index].title),
        "created" => list.sort_by_key(|index| std::cmp::Reverse(SESSIONS[*index].created)),
        "manual" => {}
        _ => list.sort_by_key(|index| SESSIONS[*index].minutes),
    }
    list
}

/// A part's look turned around: what shows while `look`'s part does not (the row a collapsed
/// section takes in, the Show all projects line).
fn inverse(look: Look) -> Look {
    Look {
        size: 1.0 - look.size,
        glow: 0.0,
        leaving: false,
        lit: false,
    }
}

/// The list under the New session button, arranged as the saved settings arrange it. Rows move
/// at once when the arrangement changes; the headers and sections it brings in grow in.
fn session_list(ink: &Ink, state: &PreviewState) -> Vec<AnyElement> {
    let layout = &state.layout;
    // A tab each shows this computer only; the Unified sidebar leaves a computer that isn't
    // connected out.
    let shown = |session: &Session| {
        !(layout.separate && session.computer.is_some()) && !(layout.unified && session.offline)
    };
    let mut items: Vec<AnyElement> = Vec::new();
    let rows = |items: &mut Vec<AnyElement>, list: &[usize], indent: f32| {
        for index in list {
            let session = &SESSIONS[*index];
            let row = session_row(*index, session, indent, ink, state);
            items.push(if session.offline {
                block_part(state.look(Part::OfflineRow), 28.0, ink, row)
            } else {
                row
            });
            if session.selected {
                items.push(block_part(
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
                ));
            } else if matches!(session.agent, Agent::Coordinator) {
                items.push(block_part(
                    state.look(Part::CoordinatorLinksLine),
                    24.0,
                    ink,
                    links_line(&[("titlebar/git-pull-request.svg", "#486")], ink),
                ));
            } else if session.links > 0 {
                items.push(block_part(
                    state.look(Part::LinksOther),
                    24.0,
                    ink,
                    links_line(&[("titlebar/git-merge.svg", "#471")], ink),
                ));
            }
        }
    };
    let moving = state.look(Part::MovingSection);
    if layout.tags {
        let groups: [(&'static str, fn(&Session) -> bool); 3] = [
            ("Question", |session| session.question),
            ("Working", |session| session.working),
            ("Idle", |session| !session.question && !session.working),
        ];
        for (name, belongs) in groups {
            let list = ordered(&layout.order, |session| shown(session) && belongs(session));
            items.push(block_part(
                state.look(Part::TagGroups),
                26.0,
                ink,
                section_heading(name, list.len(), true, ink),
            ));
            rows(&mut items, &list, 20.0);
        }
    } else if !layout.unified || layout.by_project {
        let headers = state.look(Part::ProjectHeaders);
        for (index, project) in [Project::Atlas, Project::Experiments]
            .into_iter()
            .enumerate()
        {
            items.push(block_part(
                headers,
                36.0,
                ink,
                project_header(index, project.header(), ink, state),
            ));
            let in_project = |session: &Session| shown(session) && session.project == project;
            let working = ordered(&layout.order, |session| {
                in_project(session) && session.working
            });
            if layout.unified {
                let resting = ordered(&layout.order, |session| {
                    in_project(session) && !(moving.size > 0.0 && session.working)
                });
                rows(&mut items, &resting, 20.0);
                if moving.size > 0.0 && !working.is_empty() {
                    items.push(block_part(
                        moving,
                        26.0,
                        ink,
                        section_heading("Moving", working.len(), true, ink),
                    ));
                    rows(&mut items, &working, 20.0);
                }
            } else {
                // Group working sessions folds them into a collapsed Working section first.
                let fold = state.look(Part::WorkingSection);
                if !working.is_empty() {
                    items.push(block_part(
                        fold,
                        26.0,
                        ink,
                        section_heading("Working", working.len(), false, ink),
                    ));
                }
                for index in ordered(&layout.order, in_project) {
                    if SESSIONS[index].copy {
                        // Under its repository's project while copies merge; its own project below
                        // while they don't.
                        let row = session_row(index, &SESSIONS[index], 20.0, ink, state);
                        items.push(block_part(
                            inverse(state.look(Part::RepoCopy)),
                            28.0,
                            ink,
                            row,
                        ));
                    } else if SESSIONS[index].working {
                        let row = session_row(index, &SESSIONS[index], 20.0, ink, state);
                        items.push(block_part(inverse(fold), 28.0, ink, row));
                    } else {
                        rows(&mut items, &[index], 20.0);
                    }
                }
                if project == Project::Atlas {
                    // A group of sessions inside the project, made with Move to New Group.
                    let group = state.look(Part::SessionGroup);
                    items.push(block_part(
                        group,
                        26.0,
                        ink,
                        h_flex()
                            .h_full()
                            .pl(z(20.0))
                            .gap(z(6.0))
                            .items_center()
                            .child(icon("titlebar/chevron-down.svg", 11.0, ink.dim))
                            .child(icon("titlebar/folder.svg", 13.0, ink.muted))
                            .child(
                                label("Launch", 12.5, ink.muted).font_weight(FontWeight::MEDIUM),
                            ),
                    ));
                    items.push(block_part(
                        group,
                        28.0,
                        ink,
                        session_row(99, &GROUPED_SESSION, 34.0, ink, state),
                    ));
                }
            }
        }
        if !layout.unified {
            let copy = state.look(Part::RepoCopy);
            items.push(block_part(
                copy,
                36.0,
                ink,
                project_header(3, Project::AtlasCopy.header(), ink, state),
            ));
            for index in ordered(&layout.order, |session| shown(session) && session.copy) {
                let row = session_row(index, &SESSIONS[index], 20.0, ink, state);
                items.push(block_part(copy, 28.0, ink, row));
            }
            let empty = state.look(Part::EmptyProject);
            items.push(block_part(
                empty,
                36.0,
                ink,
                project_header(2, Project::Website.header(), ink, state),
            ));
            items.push(block_part(
                inverse(empty),
                26.0,
                ink,
                h_flex().h_full().pl(z(6.0)).items_center().child(label(
                    "Show all projects",
                    12.5,
                    ink.dim,
                )),
            ));
        }
    } else {
        // One list, the sessions that need you on top; working ones gather in Moving at the
        // bottom while it is on.
        let to_moving = moving.size > 0.0;
        let mut list = ordered(&layout.order, |session| {
            shown(session) && !(to_moving && session.working)
        });
        list.sort_by_key(|index| !SESSIONS[*index].question);
        rows(&mut items, &list, 8.0);
        let working = ordered(&layout.order, |session| shown(session) && session.working);
        if to_moving && !working.is_empty() {
            items.push(block_part(
                moving,
                26.0,
                ink,
                section_heading("Moving", working.len(), true, ink),
            ));
            rows(&mut items, &working, 8.0);
        }
    }
    items
}

/// A section's heading in the list: its name and how many sessions it has, open or folded.
fn section_heading(name: &'static str, count: usize, open: bool, ink: &Ink) -> gpui::Div {
    h_flex()
        .h_full()
        .pl(z(6.0))
        .gap(z(6.0))
        .items_center()
        .child(icon(
            if open {
                "titlebar/chevron-down.svg"
            } else {
                "titlebar/chevron-right.svg"
            },
            11.0,
            ink.dim,
        ))
        .child(label(name, 12.5, ink.muted).font_weight(FontWeight::MEDIUM))
        .child(label(COUNTS[count.min(COUNTS.len() - 1)], 12.0, ink.dim))
}

const COUNTS: [&str; 7] = ["0", "1", "2", "3", "4", "5", "6"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Project {
    Atlas,
    Experiments,
    /// A second folder with a copy of Atlas's repository, while copies don't merge.
    AtlasCopy,
    /// A project with no sessions.
    Website,
}

impl Project {
    fn header(self) -> Header {
        match self {
            Project::Atlas => Header {
                name: "Atlas",
                tile: Tile::Letter("A", 0x3b6fd6),
                open: true,
                stats: true,
                computers: true,
                folder: false,
            },
            Project::Experiments => Header {
                name: "Experiments",
                tile: Tile::Folder,
                open: true,
                stats: false,
                computers: false,
                folder: true,
            },
            Project::AtlasCopy => Header {
                name: "atlas-copy",
                tile: Tile::Letter("A", 0x3b6fd6),
                open: true,
                stats: false,
                computers: false,
                folder: false,
            },
            Project::Website => Header {
                name: "Website",
                tile: Tile::Letter("W", 0x2f8f6a),
                open: false,
                stats: true,
                computers: false,
                folder: false,
            },
        }
    }
}

const APPLE: &str = "titlebar/computers/brand-apple.svg";
const WINDOWS: &str = "titlebar/computers/brand-windows.svg";
const LINUX: &str = "titlebar/computers/brand-linux.svg";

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
        // As large as the sidebar draws it, in a 12px line (project_header.rs).
        .child(div().my(z(-1.0)).child(icon(path, 14.0, ink.dim)))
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
            .text_size(z(11.0))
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
}

struct Session {
    project: Project,
    agent: Agent,
    title: &'static str,
    computer: Option<&'static str>,
    time: &'static str,
    /// Minutes since it last moved, for Recent activity.
    minutes: u32,
    /// Larger is newer, for Created.
    created: u32,
    selected: bool,
    /// Has an unanswered question (Highlight unanswered questions tints it).
    question: bool,
    /// Its agent is working: a spinner in place of its time.
    working: bool,
    /// On a computer that isn't connected: faded.
    offline: bool,
    /// In a second folder that is a copy of its project's repository.
    copy: bool,
    /// How many pull requests and issues it is linked to.
    links: usize,
}

fn session_row(
    index: usize,
    row: &Session,
    indent: f32,
    ink: &Ink,
    state: &PreviewState,
) -> AnyElement {
    let group: SharedString = format!("sidebar-look-preview-row-{index}").into();
    let (path, color, hover_part) = match row.agent {
        Agent::Coordinator => (
            ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH,
            ink.gold,
            Part::AgentIconsOnHover,
        ),
        Agent::Claude => (
            "agent-icons/claude.svg",
            ink.claude,
            Part::AgentIconsOnHover,
        ),
        Agent::Codex => ("agent-icons/codex.svg", ink.codex, Part::AgentIconsOnHover),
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
    let short_ids = state.look(Part::ShortSessionIds);
    let body = h_flex()
        .id(group.clone())
        .group(group.clone())
        .h(z(28.0))
        .pl(z(indent))
        .when(row.offline, |this| this.opacity(0.5))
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
        .when(coordinator, |this| {
            this.child(inline_part(
                state.look(Part::CoordinatorLinks),
                34.0,
                2.0,
                ink,
                label("#486", 11.0, ink.muted),
            ))
        })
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
        .when(short_ids.size > 0.0, |this| {
            this.child(inline_part(
                short_ids,
                52.0,
                0.0,
                ink,
                div()
                    .text_size(z(11.0))
                    .text_color(hsla(ink.muted))
                    .border_1()
                    .border_color(hsla(ink.line))
                    .rounded(z(5.0))
                    .px(z(4.0))
                    .child(format!("G{index:02}k2")),
            ))
        })
        .child(if row.working {
            div()
                .flex_shrink_0()
                .pl(z(2.0))
                .child(icon("titlebar/loader2.svg", 12.0, ink.muted))
                .into_any_element()
        } else {
            inline_part(
                state.look(Part::LastActive),
                24.0,
                2.0,
                ink,
                label(row.time, 12.0, ink.dim),
            )
        });
    // A question row keeps its frame at rest (clear) so lighting it never changes its size.
    if row.question {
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
