//! The tabs in the bar of an island that holds several, or one that is not a chat (`adds_tabs`).

use ghostex_islands_core::metrics::{HEADER_H, RADIUS as ISLAND_RADIUS};
use ghostex_islands_core::{Action, DragSource, Hit, Phase, TabId, TabSpot, Tile, TileId};
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, prelude::FluentBuilder as _,
    px,
};
use gpui_component::ElementExt as _;

use super::bar::{SPEAKER, TEXT, button, dot, sound, tab_icon, text_width, title};
use super::middle::Middle;
use super::stage::{CloseAsked, IslandsStage, on_stage};
use super::terminal_computer::button_room;
use crate::app::consts::WORKAREA_VIEW_TAB_GAP;
use crate::app::helpers::*;
use crate::app::render::view_tab_strip::view_strip_drop_line;

/// The second click of a double-click on a close button. The next tab's button is under the pointer
/// by then, and a double-click closes one tab, not two.
pub(super) fn second_of_two(event: &ClickEvent) -> bool {
    event.click_count() % 2 == 0
}

const HEIGHT: f32 = 26.0;
/// From the island's edge to its tabs, above them and left of the first.
///
/// CDXC:Islands 2026-12-27 DECISION:
/// User, of the first tab in a pane's rounded corner: "the corner of th etab seems like doesn't match the roundness of the outline around the pane pls fix". The tab is as far from the pane's left edge as from its top, and its radius is the pane's less that gap, so the two curves run parallel.
pub(super) const FROM_EDGE: f32 = (HEADER_H - HEIGHT) / 2.0;
/// The pane keeps its radius at every zoom, so far from its edge a tab would have none.
const LEAST_RADIUS: f32 = 6.0;
const PAD: f32 = 9.0;
/// Right of the close button, as much as above it.
const END: f32 = (HEIGHT - CLOSE) / 2.0;
const ICON: f32 = 13.0;
const GAP: f32 = 6.0;
/// The place of the dot, and of the close button instead of it under the pointer.
const CLOSE: f32 = 16.0;
/// The least of a tab: its icon.
pub(super) const LEAST: f32 = 2.0 * PAD + ICON;
/// Between two tabs.
pub(super) const BETWEEN: f32 = WORKAREA_VIEW_TAB_GAP;
/// About three letters and the "…". A title that is longer and has less room than this is left out.
const LETTERS: f32 = 34.0;
const TAB_GROUP: &str = "island-tab";

/// Whether a title of this width is worth showing in this room.
pub(super) fn readable(title: f32, room: f32) -> bool {
    room >= title.min(LETTERS)
}

impl IslandsStage {
    /// The tabs of `tile`, in `room` points of 100% zoom, as `bar` has them: all the same width (CDXC:Workarea 2026-12-27 DECISION
    /// on `WORKAREA_VIEW_TAB_WIDTH`), and scrolling sideways once they can't get narrower.
    pub(super) fn tabs(
        &self,
        tile: &Tile,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.scale;
        let count = tile.tabs.len();
        let (strip, scroll) = {
            let mut bars = self.bars.borrow_mut();
            let drawn = bars.entry(tile.id).or_default();
            let shown = tile.tabs.get(tile.active).map(|tab| tab.id);
            let before = drawn.revealed;
            // It scrolls to a tab by the width it had in the frame before, so a new width takes
            // another frame to show the tab whole, and a strip that was never laid out has none.
            // Its edges snap to whole pixels, so while the pane slides it measures a pixel more or
            // less, which is no new width: tabs scrolled by hand would jump back.
            let laid = drawn.scroll.bounds().size.width;
            let laid = before
                .map(|(.., before)| before)
                .filter(|before| (*before - laid).abs() < px(1.5))
                .unwrap_or(laid);
            drawn.revealed = shown.map(|id| (id, tile.active, room, laid));
            if before != drawn.revealed {
                window.request_animation_frame();
            }
            drawn.strip.begin(count);
            // After the mouse closed a tab they stay where they are.
            let held = drawn.strip.held_width().is_some();
            let same = before.map(|(id, ..)| id) == shown;
            // Nor when only the room changed after the active one was scrolled out of view: a pane
            // that is no longer the focused one shows other buttons, and its tabs would jump back.
            let place = before.map(|(id, index, ..)| (id, index));
            if place != shown.map(|id| (id, tile.active)) {
                drawn.scrolled_away = false;
            }
            if before != drawn.revealed && !(held && same) && !drawn.scrolled_away {
                drawn.scroll.scroll_to_item(tile.active);
            }
            (drawn.strip.clone(), drawn.scroll.clone())
        };
        let width = strip.held_width();
        // One is never wider than the room for all, or the + would be over its end.
        let width = width.unwrap_or_else(|| even_tab_width(room, count).min(room.max(LEAST)));
        strip.drew(width);
        let tabs = (0..count).filter_map(|i| self.tab(tile, i, width, window, cx));
        let tabs = tabs.collect::<Vec<_>>();
        let mark = self.scene.tab_mark().filter(|(into, _)| *into == tile.id);
        div()
            .id("tabs")
            .when(cfg!(target_os = "windows"), |tabs| tabs.occlude())
            .flex_none()
            .max_w(px(room * scale))
            .h_full()
            .flex()
            .items_center()
            .gap(px(BETWEEN * scale))
            .overflow_x_scroll()
            .track_scroll(&scroll)
            .on_hover(cx.listener(move |_, over: &bool, _, cx| {
                if !over && strip.left() {
                    cx.notify();
                }
            }))
            .children(tabs)
            .children(mark.map(|(_, index)| self.drop_line(index, count, width)))
            .into_any_element()
    }

    /// A swipe or the wheel over a bar whose tabs don't all fit moves the tabs. Returns whether it
    /// was for them.
    pub(super) fn scroll_tabs(
        &mut self,
        position: Point<Pixels>,
        (dx, dy): (f32, f32),
        phase: Phase,
        cx: &mut Context<Self>,
    ) -> bool {
        // What coasts goes where the fingers did.
        if phase == Phase::Momentum && !self.tabs_scrolled {
            return false;
        }
        let under = self.tabs_under(position);
        self.tabs_scrolled = under.is_some();
        let Some((tile, scroll)) = under else {
            return false;
        };
        let by = if dx.abs() > dy.abs() { dx } else { dy };
        let at = scroll.offset();
        let x = (at.x + px(by)).clamp(-scroll.max_offset().x, px(0.0));
        if x != at.x {
            scroll.set_offset(point(x, at.y));
            if let Some(bar) = self.bars.borrow_mut().get_mut(&tile) {
                let active = self.scene.lanes.tile(tile).map_or(0, |tile| tile.active);
                let view = scroll.bounds();
                bar.scrolled_away = scroll.bounds_for_item(active).is_some_and(|tab| {
                    tab.left() + x < view.left() - px(1.0)
                        || tab.right() + x > view.right() + px(1.0)
                });
            }
            cx.notify();
        }
        true
    }

    fn tabs_under(&self, position: Point<Pixels>) -> Option<(TileId, gpui::ScrollHandle)> {
        if self.scene.swiping() || self.scene.in_overview() {
            return None;
        }
        let Hit::Island {
            tile,
            bar: true,
            whole: true,
        } = self.scene.hit(on_stage(position, self.origin))
        else {
            return None;
        };
        let bars = self.bars.borrow();
        let scroll = &bars.get(&tile)?.scroll;
        let island = self.scene.lanes.tile(tile)?;
        let tabs = island.tabs.len() > 1 || self.adds_tabs(island);
        (tabs && scroll.max_offset().x > px(0.0) && scroll.bounds().contains(&position))
            .then(|| (tile, scroll.clone()))
    }

    /// Tells the scene where the tabs are, for what is dragged over them.
    pub(super) fn note_tab_spots(&mut self) {
        let bars = self.bars.borrow();
        let spots = bars.iter().filter_map(|(id, bar)| {
            let tile = self.scene.lanes.tile(*id)?;
            let from = bar.place.get()?.left();
            let tabs = bar.tabs.borrow();
            let spot = |(id, at): &(TabId, Bounds<Pixels>)| {
                let index = tile.tabs.iter().position(|tab| tab.id == *id)?;
                // Those that are scrolled away have no width.
                (at.size.width > px(0.0)).then(|| TabSpot {
                    index,
                    left: (at.left() - from).as_f32(),
                    right: (at.right() - from).as_f32(),
                })
            };
            let spots = tabs.iter().filter_map(spot).collect::<Vec<_>>();
            (!spots.is_empty()).then_some((*id, spots))
        });
        let spots = spots.collect();
        drop(bars);
        self.scene.set_tab_spots(spots);
    }

    /// The line where a dragged tab would land, as Classic draws it (CDXC:Workarea 2026-09-21
    /// DECISION on `view_strip_drop_line`): before tab `index`, or behind the last one.
    fn drop_line(&self, index: usize, count: usize, width: f32) -> Div {
        let at_scale = |length: f32| px(length * self.scale);
        let mut x = at_scale(index as f32 * (width + BETWEEN));
        if index >= count {
            // It has no gap there, and past the strip's end it would be cut off.
            x += px(WORKAREA_VIEW_TAB_GAP - 1.0) - at_scale(BETWEEN);
        }
        div()
            .absolute()
            .left(x)
            .top(at_scale(FROM_EDGE))
            .h(at_scale(HEIGHT))
            .child(view_strip_drop_line(index == 0))
    }

    /// The tab of `tile` that is drawn there.
    pub(super) fn tab_at(&self, tile: TileId, position: Point<Pixels>) -> Option<TabId> {
        let bars = self.bars.borrow();
        let tabs = bars.get(&tile)?.tabs.borrow();
        let (tab, _) = tabs.iter().find(|(_, at)| at.contains(&position))?;
        Some(*tab)
    }

    /// CDXC:Workarea 2026-12-26 DECISION:
    /// User: "pls make middle click on a tab always close it". So in every tab row of the app a middle click anywhere on a tab does what its own Close does, also on one too narrow for a close button and on a pinned one, which until then closed from its menu only.
    fn tab(
        &self,
        tile: &Tile,
        i: usize,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scale = self.scale;
        let at_scale = |length: f32| px(length * scale);
        let (island, tab) = (tile.id, tile.tabs.get(i)?);
        let (id, active, last) = (tab.id, i == tile.active, i + 1 == tile.tabs.len());
        let face = self.face(tab.content.id)?;
        // The pane's own X closes a tab on its own.
        let alone = tile.tabs.len() == 1;
        let closes = !alone && !self.scene.away_from_lane();
        let end_room = match alone && face.dot.is_none() {
            true => 0.0,
            false => GAP + CLOSE,
        };
        let heard = sound(face).map_or(0.0, |_| GAP + SPEAKER);
        // The list of computers opens from the tab in front.
        let picks = face
            .computer
            .as_ref()
            .filter(|computer| computer.picks && active && !self.scene.away_from_lane());
        let button = picks.map_or(0.0, |_| button_room(width, ICON));
        let room = width - PAD - ICON - button - GAP - heard - end_room - END;
        let whole = text_width(&face.title, TEXT, window);
        let cut = (whole > room).then(|| face.title.clone());
        let speaker = self.speaker(tab.content.id, face, cx);
        let middle = Middle::new(scale, window);
        let words = middle.line(TEXT * scale, window);
        let (places, strip) = {
            let bars = self.bars.borrow();
            let bar = bars.get(&island)?;
            (bar.tabs.clone(), bar.strip.clone())
        };
        let by_middle = strip.clone();
        // The dot and the close button have one place, which is there without them too, so nothing
        // moves when one of them comes or goes.
        let end = div()
            .relative()
            .flex_none()
            .size(at_scale(CLOSE))
            .flex()
            .items_center()
            .justify_center()
            .children(face.dot.map(|color| {
                dot(color, scale).when(closes, |dot| {
                    dot.group_hover(TAB_GROUP, |dot| dot.opacity(0.0))
                })
            }))
            .when(closes, |end| {
                let close = button(
                    "tab-close",
                    "titlebar/x.svg",
                    (11.0, CLOSE),
                    scale,
                    "Close tab",
                    "",
                )
                .on_click(cx.listener(move |stage, event: &ClickEvent, _, cx| {
                    if second_of_two(event) {
                        return;
                    }
                    stage.click_closed = true;
                    strip.closing(last);
                    cx.emit(CloseAsked(Action::CloseTab(island, id)));
                }));
                end.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .opacity(0.0)
                        .group_hover(TAB_GROUP, |close| close.opacity(1.0))
                        .child(close),
                )
            });
        let tab = div()
            .id(("tab", id.0))
            .group(TAB_GROUP)
            .role(Role::Tab)
            .aria_label(face.title.clone())
            .aria_selected(active)
            .relative()
            .flex_none()
            .w(at_scale(width))
            .h(at_scale(HEIGHT))
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(at_scale(GAP))
            .pl(at_scale(PAD))
            .pr(at_scale(END))
            .rounded(px((ISLAND_RADIUS - FROM_EDGE * scale).max(LEAST_RADIUS)))
            .map(|tab| {
                if active {
                    tab.bg(titlebar_active_segment_color())
                } else {
                    tab.opacity(0.68)
                        .hover(|tab| tab.opacity(1.0).bg(titlebar_button_hover_color()))
                }
            })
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
            .on_prepaint(move |bounds, window, _| {
                // Only what is in sight of one that is partly scrolled away.
                let seen = bounds.intersect(&window.content_mask().bounds);
                places.borrow_mut().push((id, seen));
            })
            .on_aux_click(cx.listener(move |_, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    window.prevent_default();
                    cx.stop_propagation();
                    by_middle.closing(last);
                    cx.emit(CloseAsked(Action::CloseTab(island, id)));
                }
            }))
            .when_some(cut, |tab, whole| {
                tab.tooltip(move |window, cx| titlebar_tooltip(whole.clone(), window, cx))
            })
            .child(match picks {
                Some(computer) => self.computer_button(island, tab.content.id, computer, width, cx),
                None => tab_icon(face, middle.icon(ICON * scale)),
            })
            .child(match readable(whole, room) {
                true => words.of(title(face, TEXT * scale)).flex_1(),
                false => div().flex_1(),
            })
            .children(speaker)
            .when(end_room > 0.0, |tab| tab.child(end));
        Some(tab.into_any_element())
    }
}
