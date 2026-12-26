//! The tabs in the bar of an island that holds several: how wide each of them is, and whether there
//! is room for its title or only for its icon.

use ghostex_islands_core::{Action, DragSource, Tile, TileId};
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, Point, Role, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;

use super::bar::{DOT, RADIUS, SPEAKER, TEXT, button, dot, face_icon, sound, text_width, title};
use super::stage::{CloseAsked, Face, IslandsStage};
use crate::app::helpers::*;

const HEIGHT: f32 = 26.0;
const MOST: f32 = 180.0;
const PAD: f32 = 9.0;
const ICON: f32 = 13.0;
const GAP: f32 = 6.0;
const CLOSE: f32 = 16.0;
/// Narrower, a tab has its icon only.
const WITH_DOT: f32 = ICON + GAP + DOT;
/// Between two tabs.
pub(super) const BETWEEN: f32 = 2.0;
/// About three letters and the "…". A title that is longer and has less room than this is left out.
const LETTERS: f32 = 34.0;

/// Whether a title of this width is worth showing in this room.
pub(super) fn readable(title: f32, room: f32) -> bool {
    room >= title.min(LETTERS)
}

/// A tab without its title.
fn bare(marks: f32) -> f32 {
    2.0 * PAD + ICON + marks
}

/// The room of its dot and its speaker.
fn marks(face: &Face) -> f32 {
    let dot = face.dot.map_or(0.0, |_| GAP + DOT);
    dot + sound(face).map_or(0.0, |_| GAP + SPEAKER)
}

/// How much of `room` each tab's title gets, `None` for one that has to go without. Each tab is the
/// width of its title and the room of its marks. While there is not enough for all, the active one
/// comes first, and long titles give way before short ones.
fn titles(tabs: &[(f32, f32)], active: usize, room: f32) -> Vec<Option<f32>> {
    let between = BETWEEN * tabs.len().saturating_sub(1) as f32;
    let bare_ones: f32 = tabs.iter().map(|(_, marks)| bare(*marks)).sum();
    let mut left = room - between - bare_ones;
    let whole = |i: usize| {
        let (title, marks) = tabs[i];
        title.min(MOST - bare(marks) - GAP)
    };
    let others = (0..tabs.len()).filter(|i| *i != active);
    let mut shown = Vec::new();
    for i in std::iter::once(active).chain(others) {
        let least = GAP + whole(i).min(LETTERS);
        if i < tabs.len() && least <= left {
            left -= least;
            shown.push(i);
        }
    }
    // What is left goes to the titles that are still cut, the shortest first, so none gets more
    // than it can use.
    let mut out = vec![None; tabs.len()];
    left += shown.iter().map(|i| whole(*i).min(LETTERS)).sum::<f32>();
    shown.sort_by(|a, b| whole(*a).total_cmp(&whole(*b)));
    for (n, i) in shown.iter().enumerate() {
        let title = whole(*i).min(left / (shown.len() - n) as f32);
        left -= title;
        out[*i] = Some(title);
    }
    out
}

impl IslandsStage {
    /// The tabs of `tile`, in `room` points.
    pub(super) fn tabs(
        &self,
        tile: &Tile,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let wants = tile.tabs.iter().map(|tab| {
            let face = self.face(tab.content.id);
            face.map_or((0.0, 0.0), |face| {
                (text_width(&face.title, TEXT, window), marks(face))
            })
        });
        let wants = wants.collect::<Vec<_>>();
        // Too many even for their icons: they share what there is.
        let share = (room / tile.tabs.len().max(1) as f32 - BETWEEN).max(0.0);
        let titles = titles(&wants, tile.active, room);
        let tabs = titles.into_iter().zip(wants).enumerate();
        tabs.filter_map(|(i, (title, (whole, _)))| self.tab(tile, i, (title, whole), share, cx))
            .collect()
    }

    /// The tab of `tile` that is drawn there.
    pub(super) fn tab_at(&self, tile: TileId, position: Point<Pixels>) -> Option<usize> {
        let bars = self.bars.borrow();
        let tabs = bars.get(&tile)?.tabs.borrow();
        let (tab, _) = tabs.iter().find(|(_, at)| at.contains(&position))?;
        Some(*tab)
    }

    /// `title` is the room for it, if there is any, and how wide all of it would be.
    ///
    /// CDXC:Workarea 2026-12-26 DECISION:
    /// User: "pls make middle click on a tab always close it". So in every tab row of the app a middle click anywhere on a tab does what its own Close does, also on one too narrow for a close button and on a pinned one, which until then closed from its menu only.
    fn tab(
        &self,
        tile: &Tile,
        i: usize,
        (room, whole): (Option<f32>, f32),
        most: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (island, tab) = (tile.id, tile.tabs.get(i)?);
        let (id, active) = (tab.id, i == tile.active);
        let face = self.face(tab.content.id)?;
        let tip = face.title.clone();
        let dotted = face.dot.is_some();
        let width = room.map_or(bare(marks(face)).min(most), |room| {
            bare(marks(face)) + GAP + room
        });
        // Only an icon wide, it has no place for the button beside what selects it.
        let over = self.hovered_tab == Some(id) && !self.scene.away_from_lane();
        let closes = over && room.is_some();
        // The button takes the dot's place, and the rest of what it needs from the title.
        let end = CLOSE - if dotted { DOT } else { -GAP };
        let room = room.map(|room| if closes { room - end } else { room });
        let room = room.filter(|room| readable(whole, *room));
        let speaker = self.speaker(tab.content.id, face, cx);
        let speaker = speaker.filter(|_| width >= bare(marks(face)));
        let places = self.bars.borrow().get(&island).map(|bar| bar.tabs.clone());
        let tab = div()
            .id(("tab", id.0))
            .role(Role::Tab)
            .aria_label(face.title.clone())
            .aria_selected(active)
            .flex_none()
            .w(px(width))
            .h(px(HEIGHT))
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(GAP))
            .rounded(px(RADIUS))
            .map(|tab| match room.is_some() || closes {
                true => tab.px(px(PAD)),
                false => tab.justify_center(),
            })
            .map(|tab| {
                if active {
                    tab.bg(titlebar_active_segment_color())
                } else {
                    tab.opacity(0.68)
                        .hover(|tab| tab.opacity(1.0).bg(titlebar_button_hover_color()))
                }
            })
            .on_hover(cx.listener(move |stage, over: &bool, _, cx| {
                if *over || stage.hovered_tab == Some(id) {
                    stage.hovered_tab = over.then_some(id);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |stage, event, window, cx| {
                    cx.stop_propagation();
                    stage.grab(DragSource::Tab(island, i), event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |stage, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    stage.show_menu(DragSource::Tab(island, i), event.position, window, cx);
                }),
            )
            .on_prepaint(move |bounds, _, _| {
                if let Some(places) = &places {
                    places.borrow_mut().push((i, bounds));
                }
            })
            .on_aux_click(cx.listener(move |_, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.emit(CloseAsked(Action::CloseTab(island, i)));
                }
            }))
            .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
            .children(face_icon(face, ICON))
            .children(room.map(|_| title(face, TEXT).flex_1()))
            .when(room.is_none() && closes, |tab| tab.child(div().flex_1()))
            .children(face.dot.filter(|_| !closes && width >= WITH_DOT).map(dot))
            .children(speaker)
            .when(closes, |tab| {
                tab.child(
                    button("tab-close", "titlebar/x.svg", 11.0, CLOSE, "Close tab", "").on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(CloseAsked(Action::CloseTab(island, i)));
                        }),
                    ),
                )
            });
        Some(tab.into_any_element())
    }
}
