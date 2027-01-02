//! What opens from something in an island, as a page does from a link in a chat.

use super::*;
use crate::action::Action;

/// Where an automatically shown page opens, for `Scene::auto_show_keeps_chat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoShowPlace {
    /// A tab in a pane already in the current lane.
    Pane(ContentId),
    /// A new column beside `by`, or the focused island when `None`.
    NewColumn(Option<ContentId>),
    /// A known tab in another lane.
    OtherLane,
}

impl Scene {
    /// Puts `content` right of `by`, or of the island with the focus when that is not open. With
    /// `go` it gets the focus; without, the view and the focus stay on what they are on. One that is
    /// open already stays where it is.
    pub fn open_beside(&mut self, content: Content, by: Option<ContentId>, go: bool) {
        self.recall(|l| {
            let there = |id| l.place(id).is_some();
            there(content.id) || by.is_some_and(there)
        });
        if let Some(place) = self.lanes.place(content.id) {
            if go {
                self.leave_overview();
                self.act(Action::SelectTab(place.tile, place.tab));
            }
            return;
        }
        self.drag_cancel();
        // A held gap knows its two columns by their numbers, and a new one can come between them.
        self.resize_drop();
        self.finish_swipe();
        let by = by.and_then(|id| self.lanes.place(id));
        let lane = by.map(|place| place.lane);
        let Some(lane) = lane.or_else(|| self.lanes.current().map(|lane| lane.id)) else {
            let row = Row::new(self.lanes.fresh_id(), true);
            self.open(content, &row);
            return;
        };
        let stays = (!go).then(|| self.focus_from_edge(lane)).flatten();
        if let Some(lane) = self.lanes.get_mut(lane) {
            let by = by.and_then(|place| lane.find(place.tile));
            let at = (by.unwrap_or(lane.focus).col + 1).min(lane.columns.len());
            let column = Column::new(vec![Tile::new(&[content], 0, 1.0)], Width::Auto);
            lane.columns.insert(at, column);
            if go {
                lane.focus = Focus { col: at, tile: 0 };
            } else if at <= lane.focus.col {
                lane.focus.col += 1;
            }
        }
        if go {
            self.unblur();
            self.leave_overview();
            let at = self.lanes.index(lane).unwrap_or_default();
            self.go_lane(at as i32);
        }
        self.relayout(true);
        // One that opened left of the focus pushed it along, so the strip goes along too.
        if let Some(from) = stays
            && let Some(now) = self.focus_from_edge(lane)
            && let (Some(strip), Some(col)) = (
                self.strips.get(&lane),
                self.lanes.get(lane).map(|lane| lane.focus.col),
            )
        {
            let cam = strip.layout.cam_for(col, strip.cam.target + now - from);
            self.scroll_to(lane, cam);
        }
    }

    /// How far right of the view's left edge the column with the focus of `lane` starts.
    fn focus_from_edge(&self, lane: LaneId) -> Option<f32> {
        let strip = self.strips.get(&lane)?;
        let x = strip.layout.column_x(self.lanes.get(lane)?.focus.col)?;
        Some(x - strip.cam.target)
    }

    /// Scrolls so that `content`, which has just opened from `by`, and `by` are both whole in view,
    /// when there is room for the two. Otherwise the strip stays where it went for `content`.
    pub fn show_with(&mut self, content: ContentId, by: ContentId) {
        let (Some(at), Some(by)) = (self.lanes.place(content), self.lanes.place(by)) else {
            return;
        };
        let Some(lane) = self.lanes.current().filter(|lane| lane.id == at.lane) else {
            return;
        };
        let (Some(at), Some(by)) = (lane.find(at.tile), lane.find(by.tile)) else {
            return;
        };
        let id = lane.id;
        let both = |strip: &LaneAnim| {
            let cam = strip.cam.target;
            strip.layout.cam_for_both(by.col, at.col, cam)
        };
        if let Some(cam) = self.strips.get(&id).and_then(both) {
            self.scroll_to(id, cam);
        }
    }

    /// Whether `content` and `by` can both be whole in view together where the strip rests.
    pub fn fits_with(&self, content: ContentId, by: ContentId) -> bool {
        let (Some(at), Some(by)) = (self.lanes.place(content), self.lanes.place(by)) else {
            return false;
        };
        let Some(lane) = self
            .lanes
            .current()
            .filter(|lane| lane.id == at.lane && lane.id == by.lane)
        else {
            return false;
        };
        let (Some(at), Some(by)) = (lane.find(at.tile), lane.find(by.tile)) else {
            return false;
        };
        at.col != by.col
            && self.strips.get(&lane.id).is_some_and(|strip| {
                strip
                    .layout
                    .cam_for_both(by.col, at.col, strip.cam.target)
                    .is_some()
            })
    }

    /// Whether a new column opened beside `by` (or the focused island when that is not open, as
    /// `open_beside` does) would leave `content` and the new column whole in view together.
    pub fn fits_new_beside(&self, content: ContentId, by: Option<ContentId>) -> bool {
        let Some(lane_id) = self.lanes.current().map(|lane| lane.id) else {
            return false;
        };
        let Some(place) = self
            .lanes
            .place(content)
            .filter(|place| place.lane == lane_id)
        else {
            return false;
        };
        let Some(lane) = self.lanes.get(lane_id) else {
            return false;
        };
        let Some(chat_col) = lane.find(place.tile).map(|focus| focus.col) else {
            return false;
        };
        let by = by
            .and_then(|id| self.lanes.place(id))
            .filter(|place| place.lane == lane_id);
        let at = (by
            .and_then(|place| lane.find(place.tile))
            .map(|focus| focus.col)
            .unwrap_or(lane.focus.col)
            + 1)
        .min(lane.columns.len());
        let mut probe = lane.clone();
        let probe_content = Content {
            id: ContentId(u64::MAX),
            kind: ContentKind::Page,
        };
        probe.columns.insert(
            at,
            Column::new(vec![Tile::new(&[probe_content], 0, 1.0)], Width::Auto),
        );
        let layout = crate::layout::lane_layout(&probe, self.view.size(), None, None);
        let chat_col = if at <= chat_col {
            chat_col + 1
        } else {
            chat_col
        };
        let cam = self
            .strips
            .get(&lane_id)
            .map(|strip| strip.cam.target)
            .unwrap_or(0.0);
        layout.cam_for_both(chat_col, at, cam).is_some()
    }

    /// Whether an automatic show at `place` leaves the chat with the keys whole in view. The rule,
    /// in one place:
    /// - while the user types in `chat`, a page in the current lane comes only when the chat and
    ///   the pane it joins (or the new column beside it) can both be whole in view together;
    /// - a known tab in another lane keeps its notice;
    /// - with no typing chat (`None`) it comes.
    pub fn auto_show_keeps_chat(&self, chat: Option<ContentId>, place: AutoShowPlace) -> bool {
        if matches!(place, AutoShowPlace::OtherLane) {
            return false;
        }
        let Some(chat) = chat else {
            return true;
        };
        match place {
            AutoShowPlace::Pane(dest) => self.fits_with(dest, chat),
            AutoShowPlace::NewColumn(by) => self.fits_new_beside(chat, by),
            AutoShowPlace::OtherLane => false,
        }
    }

    /// Whether `content` can be seen where the strip comes to rest: its tab is in front, and all of
    /// it shows, or as much as the window has room for.
    pub fn in_view(&self, content: ContentId) -> bool {
        let Some(lane) = self.lanes.current() else {
            return false;
        };
        let front = |tile: &&Tile| tile.content().id == content;
        let Some(tile) = lane.tiles().find(front) else {
            return false;
        };
        let Some(strip) = self.strips.get(&lane.id) else {
            return false;
        };
        strip.layout.rect(tile.id).is_some_and(|rect| {
            let from = rect.x.max(strip.cam.target);
            let to = (rect.x + rect.w).min(strip.cam.target + self.view.w);
            to - from > rect.w.min(self.view.w) - 1.0
        })
    }

    fn scroll_to(&mut self, lane: LaneId, cam: f32) {
        let current = self.lanes.current().map(|lane| lane.id) == Some(lane);
        if let Some(strip) = self.strips.get_mut(&lane) {
            // A lane out of sight has no reason to be on its way.
            match current {
                true => strip.cam.to(cam),
                false => strip.cam.follow(cam),
            }
        }
        if let Some(lane) = self.lanes.get_mut(lane) {
            lane.scroll = cam;
        }
    }

    /// Puts `content` in a tab right behind the one of `by`, or beside it when that is in no island.
    /// `go` as in `open_beside`.
    pub fn open_tab_behind(&mut self, content: Content, by: ContentId, go: bool) {
        self.recall(|l| l.place(content.id).is_some() || l.place(by).is_some());
        let open = self.lanes.place(content.id).is_some();
        let Some(place) = self.lanes.place(by).filter(|_| !open) else {
            self.open_beside(content, Some(by), go);
            return;
        };
        self.drag_cancel();
        self.finish_swipe();
        if let Some(tile) = self.lanes.tile_mut(place.tile) {
            tile.push_behind(place.tab, content, go);
        }
        if go {
            self.unblur();
            self.leave_overview();
            self.focus_tile(place.tile);
        }
        self.relayout(true);
    }

    /// Adds `content` as a new active tab inside `tile`, leaving the island in place.
    pub fn open_tab_in(&mut self, tile: TileId, content: Content) {
        self.recall(|l| l.tile(tile).is_some() || l.place(content.id).is_some());
        if let Some(place) = self.lanes.place(content.id) {
            self.leave_overview();
            self.act(Action::SelectTab(place.tile, place.tab));
            return;
        }
        self.drag_cancel();
        self.finish_swipe();
        let Some(existing) = self.lanes.tile_mut(tile) else {
            self.open_beside(content, None, true);
            return;
        };
        existing.push(content);
        self.unblur();
        self.leave_overview();
        self.focus_tile(tile);
        self.relayout(true);
    }

    /// Puts `all` next to each other in their order, around the one of them that is `by` and is open
    /// already: as tabs of its island, or as islands left and right of it. Those open elsewhere move
    /// there. The focus stays on `by`.
    pub fn gather(&mut self, all: &[Content], by: ContentId, tabs: bool) {
        if self.lanes.place(by).is_none() {
            return;
        }
        for content in all.iter().filter(|content| content.id != by) {
            self.remove_content(content.id);
        }
        let Some(place) = self.lanes.place(by) else {
            return;
        };
        let others = all.iter().enumerate().filter(|(_, c)| c.id != by);
        if tabs {
            if let Some(tile) = self.lanes.tile_mut(place.tile) {
                others.for_each(|(i, content)| tile.insert(place.tab + i, *content));
            }
        } else if let Some(lane) = self.lanes.get_mut(place.lane)
            && let Some(at) = lane.find(place.tile)
        {
            for (i, content) in others {
                let column = Column::new(vec![Tile::new(&[*content], 0, 1.0)], Width::Auto);
                lane.columns.insert(at.col + i, column);
            }
            lane.focus = lane.find(place.tile).unwrap_or(at);
        }
        self.relayout(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Rect, Size};

    fn chat(id: u64) -> Content {
        Content {
            id: ContentId(id),
            kind: ContentKind::Chat,
        }
    }

    fn page(id: u64) -> Content {
        Content {
            id: ContentId(id),
            kind: ContentKind::Page,
        }
    }

    fn scene(columns: Vec<Column>, width: f32) -> Scene {
        let lane = Lane {
            id: LaneId(1),
            name: String::new(),
            ungrouped: false,
            kept: false,
            columns,
            focus: Focus::default(),
            scroll: 0.0,
        };
        let lanes = Lanes::new(vec![lane], Some(LaneId(1)), 1);
        let mut scene = Scene::new(lanes);
        scene.set_area(
            Size { w: width, h: 700.0 },
            Rect::new(0.0, 0.0, width, 700.0),
        );
        scene
    }

    #[test]
    fn a_new_page_beside_the_chat_needs_room_for_both() {
        let narrow = scene(
            vec![Column::new(
                vec![Tile::new(&[chat(1)], 0, 1.0)],
                Width::Auto,
            )],
            900.0,
        );
        assert!(!narrow.fits_new_beside(ContentId(1), Some(ContentId(1))));
        let wide = scene(
            vec![Column::new(
                vec![Tile::new(&[chat(1)], 0, 1.0)],
                Width::Auto,
            )],
            1400.0,
        );
        assert!(wide.fits_new_beside(ContentId(1), Some(ContentId(1))));
    }

    #[test]
    fn the_page_near_open_browser_chooses_must_fit_with_the_chat() {
        let scene = scene(
            vec![
                Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
                Column::new(vec![Tile::new(&[page(2)], 0, 1.0)], Width::Auto),
                Column::new(vec![Tile::new(&[page(3)], 0, 1.0)], Width::Auto),
            ],
            1400.0,
        );
        assert!(scene.fits_with(ContentId(2), ContentId(1)));
        assert!(!scene.fits_with(ContentId(3), ContentId(1)));
    }

    #[test]
    fn auto_show_keeps_chat_table() {
        // (stage width, where the page opens, typing in chat -> comes)
        #[derive(Clone, Copy, Debug)]
        enum Opens {
            BesideChat,
            NewColumn,
            KnownFarPane,
            OtherLane,
        }
        let rows = [
            (900.0, Opens::BesideChat, true, false),
            (1400.0, Opens::BesideChat, true, true),
            (900.0, Opens::NewColumn, true, false),
            (1400.0, Opens::NewColumn, true, true),
            (1400.0, Opens::KnownFarPane, true, false),
            (1400.0, Opens::OtherLane, true, false),
            (900.0, Opens::BesideChat, false, true),
            (900.0, Opens::NewColumn, false, true),
            (1400.0, Opens::KnownFarPane, false, true),
            (1400.0, Opens::OtherLane, false, false),
        ];
        for (width, opens, typing, comes) in rows {
            let (scene, place) = match opens {
                Opens::BesideChat => (
                    scene(
                        vec![
                            Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
                            Column::new(vec![Tile::new(&[page(2)], 0, 1.0)], Width::Auto),
                        ],
                        width,
                    ),
                    AutoShowPlace::Pane(ContentId(2)),
                ),
                Opens::NewColumn => (
                    scene(
                        vec![Column::new(
                            vec![Tile::new(&[chat(1)], 0, 1.0)],
                            Width::Auto,
                        )],
                        width,
                    ),
                    AutoShowPlace::NewColumn(Some(ContentId(1))),
                ),
                Opens::KnownFarPane => (
                    scene(
                        vec![
                            Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
                            Column::new(vec![Tile::new(&[page(2)], 0, 1.0)], Width::Auto),
                            Column::new(vec![Tile::new(&[page(3)], 0, 1.0)], Width::Auto),
                        ],
                        width,
                    ),
                    AutoShowPlace::Pane(ContentId(3)),
                ),
                Opens::OtherLane => (
                    scene(
                        vec![Column::new(
                            vec![Tile::new(&[chat(1)], 0, 1.0)],
                            Width::Auto,
                        )],
                        width,
                    ),
                    AutoShowPlace::OtherLane,
                ),
            };
            let chat = typing.then_some(ContentId(1));
            assert_eq!(
                scene.auto_show_keeps_chat(chat, place),
                comes,
                "width={width} opens={opens:?} typing={typing}"
            );
        }
    }
}
