//! An island's bar: which chat, terminal or page it shows and how that is doing, its tabs when it holds several, and
//! on hover the buttons that fill the window with it or close it. The one the user is in has Start, Open and Commit
//! too (`bar_project`), and there all of them always show.

use ghostex_islands_core::{Action, ContentId, ContentKind, DragSource, Tile, TileId, Width};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Hsla, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseDownEvent, ParentElement as _, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;

use super::bar_project;
use super::page_bar::{OUTSIDE, PageAsked, PageFace, PageWish, page_controls_least};
use super::stage::{AddTabAsked, CloseAsked, Face, Favicon, IslandsStage};
use super::tabs::{BETWEEN, readable};
use crate::app::consts::{TITLEBAR_ICON_DOTS, TITLEBAR_ICON_TERMINAL};
use crate::app::helpers::*;
use crate::app::model::TabSound;
use crate::app::native_sidebar::menus::{MenuOwner, record_menu_owner};

pub(super) const TEXT: f32 = 13.5;
const BUTTON: f32 = 26.0;
pub(super) const DOT: f32 = 8.0;
const ICON: f32 = 15.4;
/// Between an island's icon, title, dot and speaker.
const ICON_GAP: f32 = 9.0;
const SMALL_TEXT: f32 = 12.0;
const SMALL_ICON: f32 = 12.0;
const SMALL_GAP: f32 = 5.0;
pub(super) const RADIUS: f32 = 6.0;
/// Between its parts, and right of its buttons.
const GAP: f32 = 2.0;
const END: f32 = 6.0;
/// How much of the bar a page's title has at least.
const LEAST: f32 = 0.2;
/// What a chat's title or an island's tabs keep beside Start, Open and Commit, and the tabs beside
/// a page's Annotate.
const NAME_LEAST: f32 = 120.0;
const BAR_GROUP: &str = "island-bar";

/// CDXC:Islands 2026-12-25 DECISION:
/// User: "what i wanted to show in these 3 dots at the top is the stuff related to the pane itself only (i saw these appear when i right clicked on the pane basically)" and "the 3 dots at the top need to come after the maximise/tile button there (from the left)". So every island with something to offer has them, between fill and close, and they open the very menu a right-click on the bar does (`menu_items` in menu.rs). Supersedes 2026-12-24, when a chat's opened the chat's own menu.
pub(super) fn menu_trigger(id: TileId) -> String {
    format!("island-menu:{}", id.0)
}

#[derive(Clone, PartialEq)]
enum Icon {
    Drawn(&'static str, Hsla),
    Site(Favicon),
}

/// A tab's title, icon, dot and speaker.
type TabLook = (SharedString, Option<Icon>, Option<Hsla>, Option<TabSound>);

/// All that a bar's looks depend on, to tell when a picture of it is out of date.
#[derive(PartialEq)]
pub(super) struct BarLook {
    tabs: Vec<Option<TabLook>>,
    page: Option<PageFace>,
    active: usize,
    /// It has Start, Open and Commit.
    project: bool,
    /// The theme's.
    ink: Hsla,
}

/// The agent's, a view's, a terminal's for one that runs none, or a page's own.
fn icon(face: &Face) -> Option<Icon> {
    if let Some(page) = &face.page {
        return Some(Icon::Site(page.favicon.clone()));
    }
    if let Some(path) = face.view_icon {
        return Some(Icon::Drawn(path, titlebar_icon_color()));
    }
    match face.icon {
        Some(agent) => Some(Icon::Drawn(
            workspace_tab_agent_icon_path(agent)?,
            chrome_agent_icon_color(agent).into(),
        )),
        None => face
            .terminal
            .then(|| Icon::Drawn(TITLEBAR_ICON_TERMINAL, titlebar_icon_color())),
    }
}

pub(super) fn face_icon(face: &Face, size: f32) -> Option<AnyElement> {
    let icon = match icon(face)? {
        Icon::Drawn(path, color) => titlebar_svg_icon(path, size, color).into_any_element(),
        Icon::Site(Favicon { image, fetch }) => {
            browser_favicon_element(size, image.as_ref(), fetch.as_ref())
        }
    };
    Some(div().flex_none().child(icon).into_any_element())
}

/// What a page's speaker says, while it has one.
pub(super) fn sound(face: &Face) -> Option<TabSound> {
    face.page.as_ref()?.sound
}

pub(super) fn dot(color: Hsla) -> Div {
    div().flex_none().size(px(DOT)).rounded_full().bg(color)
}

/// A line's width, a little more than drawn so that it is not cut in a box this wide.
pub(super) fn text_width(text: &SharedString, size: f32, window: &Window) -> f32 {
    let run = window.text_style().to_run(text.len());
    let line = window.text_system();
    let line = line.shape_line(text.clone(), px(size), &[run], None);
    line.width.as_f32().ceil() + 1.0
}

pub(super) fn title(face: &Face, size: f32) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(size))
        .text_color(titlebar_text_color())
        .child(face.title.clone())
}

pub(super) fn button(
    id: &'static str,
    icon: &'static str,
    size: f32,
    side: f32,
    label: &'static str,
    keys: &'static str,
) -> Stateful<Div> {
    still_button(id, icon, size, side, label, keys)
        .hover(|this| this.bg(titlebar_button_hover_color()))
}

/// The same one that does not answer the pointer, for when there is nothing to press it for.
pub(super) fn still_button(
    id: &'static str,
    icon: &'static str,
    size: f32,
    side: f32,
    label: &'static str,
    keys: &'static str,
) -> Stateful<Div> {
    let label = ghostex_i18n::tr(label).to_string();
    let tip = if keys.is_empty() {
        label.clone()
    } else {
        format!(
            "{label} ({})",
            crate::hotkey_label::terminal_overlay_hotkey_chord_label(keys)
        )
    };
    button_that_says(id, icon, size, side, label.into(), tip.into())
}

/// The same with a tooltip that is not its name and a fixed key.
pub(super) fn button_that_says(
    id: &'static str,
    icon: &'static str,
    size: f32,
    side: f32,
    label: SharedString,
    tip: SharedString,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .size(px(side))
        .rounded(px(RADIUS))
        .flex()
        .items_center()
        .justify_center()
        // Pressing a button is not picking up the island.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
        .child(titlebar_svg_icon(icon, size, titlebar_icon_color()))
}

/// The speaker of a page, and the button it is.
const SPEAKER_ICON: f32 = 12.0;
pub(super) const SPEAKER: f32 = 16.0;

impl IslandsStage {
    /// The speaker of a page that is heard or muted, which mutes it and back.
    pub(super) fn speaker(
        &self,
        page: ContentId,
        face: &Face,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (id, label) = match sound(face)? {
            TabSound::Playing => ("mute", "Mute tab"),
            TabSound::Muted => ("unmute", "Unmute tab"),
        };
        let speaker = button(id, sound(face)?.icon(), SPEAKER_ICON, SPEAKER, label, "");
        Some(speaker.on_click(cx.listener(move |_, _, _, cx| {
            let wish = PageWish::ToggleMuted;
            cx.emit(PageAsked { page, wish });
        })))
    }

    /// Fills `bar`, which is where the bar goes, `width` wide.
    pub(super) fn bar(
        &self,
        bar: Div,
        width: f32,
        tile: &Tile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = tile.id;
        let lane = self.scene.lanes.lane_of(id);
        let column = lane.and_then(|lane| lane.columns.get(lane.find(id)?.col));
        let filled = column.is_some_and(|column| column.width == Width::Fill);
        // Alone in its lane it has the window already.
        let fills = lane.is_some_and(|lane| lane.columns.len() > 1);
        let (icon, label) = if filled {
            ("titlebar/layout-columns.svg", "Share the window")
        } else {
            ("titlebar/maximize.svg", "Fill the window")
        };
        let content = tile.content().id;
        let has_menu = self.menu_items(DragSource::Tile(id)).is_some();
        let page = self.face(content).and_then(|face| face.page.as_ref());
        let has_view = tile
            .tabs
            .iter()
            .any(|tab| tab.content.kind == ContentKind::View);
        let alone = tile.tabs.len() == 1;
        let start = if alone { 14.0 } else { 8.0 };
        let button_count = 1 + usize::from(fills) + usize::from(has_menu);
        let own_buttons = button_count as f32 * BUTTON + (button_count - 1) as f32 * GAP;
        let add_tab_room = if has_view { BUTTON + GAP } else { 0.0 };
        let menu_open =
            has_menu && self.open_menu_trigger.as_deref() == Some(menu_trigger(id).as_str());
        let room = width - 2.0 - start - END;
        // In a narrow bar a page's address gets shorter first, then Start, Open and Commit go, then
        // the default browser's button, then its title, and Annotate, which has its shortcut too,
        // goes last.
        let heard = page.is_some_and(|page| page.sound.is_some());
        let marks = ICON + if heard { ICON_GAP + SPEAKER } else { 0.0 };
        let free = room - own_buttons - GAP - add_tab_room;
        let name = match (page, alone) {
            (Some(_), true) => page_controls_least(true) + GAP + room * LEAST,
            (Some(_), false) => page_controls_least(true) + GAP + NAME_LEAST,
            (None, _) => NAME_LEAST,
        };
        let spare = free - name;
        let outside = page.is_some_and(|page| page.web) && spare >= OUTSIDE;
        // Its menu has it then.
        let mut with_button = self.outside_buttons.borrow_mut();
        match outside {
            true => with_button.insert(id),
            false => with_button.remove(&id),
        };
        drop(with_button);
        let outside_room = if outside { OUTSIDE } else { 0.0 };
        let project = self.project_buttons(tile, spare - outside_room, window, cx);
        let buttons = own_buttons + bar_project::width(project.len());
        let controls = page_controls_least(true) + outside_room;
        let beside = room - add_tab_room - buttons - 2.0 * GAP - controls;
        let annotate = beside >= if alone { marks } else { NAME_LEAST };
        let what_least = beside.min(room * LEAST).max(marks);
        let add_tab_btn = has_view.then(|| {
            button("add-tab", "titlebar/plus.svg", 13.5, BUTTON, "Add tab", "").on_click(
                cx.listener(move |_, _, _, cx| {
                    cx.emit(AddTabAsked(id));
                }),
            )
        });
        let what = div()
            .min_w_0()
            .h_full()
            // A page's address is in the middle of the bar, or beside the tabs.
            .map(|what| match page {
                Some(_) if !alone => what,
                Some(_) => what.flex_1().min_w(px(what_least)),
                None => what.flex_1(),
            })
            .flex()
            .items_center()
            .map(|what| {
                if alone {
                    let Some(face) = self.face(content) else {
                        return what;
                    };
                    let shows = page.is_none_or(|page| {
                        // It has the space left of a page's buttons and address, which are in the
                        // middle, and a fifth of the bar at least.
                        let controls = self.page_controls_width(content, page, annotate, window)
                            + outside_room;
                        let side = (room - controls) / 2.0 - GAP;
                        let side = side.min(room - controls - buttons - 2.0 * GAP);
                        let title = side.max(what_least) - ICON - ICON_GAP;
                        readable(text_width(&face.title, TEXT, window), title)
                    });
                    what.gap(px(ICON_GAP))
                        .children(face_icon(face, ICON))
                        .when(shows, |what| what.child(title(face, TEXT)))
                        .children(face.dot.map(dot))
                        .children(self.speaker(content, face, cx))
                        .children(add_tab_btn)
                } else {
                    let page =
                        page.map_or(0.0, |_| page_controls_least(annotate) + outside_room + GAP);
                    let room = (room - buttons - GAP - page - add_tab_room).max(0.0);
                    what.gap(px(BETWEEN))
                        .children(self.tabs(tile, room, window, cx))
                        .children(add_tab_btn)
                }
            });
        bar.id("bar")
            .group(BAR_GROUP)
            .flex()
            .items_center()
            .pl(px(start))
            .pr(px(END))
            .gap(px(GAP))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |stage, event, window, cx| {
                    cx.stop_propagation();
                    stage.grab(DragSource::Tile(id), event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |stage, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    stage.show_menu(DragSource::Tile(id), event.position, window, cx);
                }),
            )
            .child(what)
            .children(page.map(|page| {
                let controls = self.page_controls(id, content, page, annotate, outside, cx);
                let middle = div().min_w_0().flex().justify_center().child(controls);
                middle.when(!alone, |middle| middle.flex_1())
            }))
            .child(
                div()
                    .map(|buttons| {
                        if page.is_some() && alone {
                            buttons.flex_1().justify_end()
                        } else {
                            buttons.flex_none()
                        }
                    })
                    .flex()
                    .items_center()
                    .gap(px(GAP))
                    // Hidden ones would leave a hole between Commit and the bar's end.
                    .when(!menu_open && project.is_empty(), |buttons| {
                        buttons
                            .opacity(0.0)
                            .group_hover(BAR_GROUP, |buttons| buttons.opacity(1.0))
                    })
                    .when(!project.is_empty(), |buttons| {
                        let project = div().flex().items_center().children(project);
                        buttons.child(project.mr(px(bar_project::BEFORE_OWN - GAP)))
                    })
                    .when(fills, |buttons| {
                        let fill = button("fill", icon, 15.0, BUTTON, label, "cmd+alt+enter");
                        buttons.child(fill.on_click(cx.listener(move |stage, _, _, cx| {
                            stage.act(Action::FocusTile(id), cx);
                            stage.act(Action::ToggleFill, cx);
                        })))
                    })
                    .when(has_menu, |buttons| {
                        let button_owner = MenuOwner::default();
                        let anchor = button_owner.clone();
                        let more = button("more", TITLEBAR_ICON_DOTS, 15.0, BUTTON, "More", "")
                            .when(menu_open, |more| more.bg(titlebar_button_hover_color()))
                            .on_click(cx.listener(move |stage, event: &ClickEvent, window, cx| {
                                stage.show_button_menu(id, anchor.get(), event, window, cx);
                            }))
                            .on_prepaint(record_menu_owner(&button_owner));
                        buttons.child(more)
                    })
                    .child(
                        button("close", "titlebar/x.svg", 15.0, BUTTON, "Close", "cmd+w").on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.emit(CloseAsked(Action::CloseTile(id)));
                            }),
                        ),
                    ),
            )
    }

    /// What the bar would show now.
    pub(super) fn bar_look(&self, tile: &Tile, cx: &App) -> BarLook {
        let faces = tile.tabs.iter().map(|tab| self.face(tab.content.id));
        let face = self.face(tile.content().id);
        BarLook {
            page: face.and_then(|face| face.page.clone()),
            tabs: faces
                .map(|face| {
                    face.map(|face| (face.title.clone(), icon(face), face.dot, sound(face)))
                })
                .collect(),
            active: tile.active,
            project: self.has_project_buttons(tile, cx),
            ink: titlebar_text_color(),
        }
    }

    /// The same in the overview: which chat it is and how that is doing, at a size that can be read
    /// however small the island is, and nothing to press.
    pub(super) fn small_bar(&self, bar: Div, width: f32, tile: &Tile, window: &Window) -> Div {
        const PAD: f32 = 8.0;
        let bar = bar
            .flex()
            .items_center()
            .px(px(PAD))
            .gap(px(SMALL_GAP))
            .overflow_hidden();
        let active = tile.content().id;
        let Some(face) = self.face(active) else {
            return bar;
        };
        // How the tabs behind it are doing, each colour once.
        let mut behind = Vec::<Hsla>::new();
        let others = tile.tabs.iter().filter(|tab| tab.content.id != active);
        for color in others.filter_map(|tab| self.face(tab.content.id)?.dot) {
            if !behind.contains(&color) {
                behind.push(color);
            }
        }
        // How it is doing comes first, then how many there are, and its title has the rest.
        let mut room = width - 2.0 * PAD - SMALL_ICON;
        let mut fits = |part: f32| {
            let fits = part + SMALL_GAP <= room + PAD * 0.5;
            if fits {
                room -= part + SMALL_GAP;
            }
            fits
        };
        let own = face.dot.filter(|_| fits(DOT));
        let heard = sound(face).filter(|_| fits(SPEAKER_ICON));
        behind.retain(|_| fits(DOT));
        let more = tile.tabs.len() - 1;
        let more = (more > 0).then(|| SharedString::from(format!("+{more}")));
        let more = more.filter(|more| fits(text_width(more, SMALL_TEXT, window)));
        let whole = text_width(&face.title, SMALL_TEXT, window);
        let shows = readable(whole, room - SMALL_GAP);
        bar.children(face_icon(face, SMALL_ICON))
            .when(shows, |bar| bar.child(title(face, SMALL_TEXT)))
            .children(own.map(dot))
            .children(
                heard.map(|sound| {
                    titlebar_svg_icon(sound.icon(), SPEAKER_ICON, titlebar_icon_color())
                }),
            )
            .children(more.map(|more| {
                div()
                    .flex_none()
                    .text_size(px(SMALL_TEXT))
                    .text_color(titlebar_text_color())
                    .child(more)
            }))
            .children(behind.into_iter().map(dot))
    }
}
