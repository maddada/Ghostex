//! What opens from something in an island, as a page does from a link in a chat.

use super::*;
use crate::action::Action;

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
        self.finish_swipe();
        let by = by.and_then(|id| self.lanes.place(id));
        let lane = by.map(|place| place.lane);
        let Some(lane) = lane.or_else(|| self.lanes.current().map(|lane| lane.id)) else {
            let row = Row::new(self.lanes.fresh_id(), true);
            self.open(content, &row);
            return;
        };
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

    /// Whether `content` sits in the column immediately right of `by` in the same lane.
    pub fn is_right_of(&self, content: ContentId, by: ContentId) -> bool {
        let (Some(at), Some(by)) = (self.lanes.place(content), self.lanes.place(by)) else {
            return false;
        };
        if at.lane != by.lane {
            return false;
        }
        let Some(lane) = self.lanes.get(by.lane) else {
            return false;
        };
        matches!(
            (lane.find(at.tile), lane.find(by.tile)),
            (Some(at), Some(by)) if at.col == by.col + 1
        )
    }

    /// Moves an open `content` immediately right of `by`, or focuses it when it is already there.
    /// Does nothing when either is not open. With `go` it gets the focus; without, the view and
    /// focus stay on what they are on.
    pub fn move_beside(&mut self, content: ContentId, by: ContentId, go: bool) {
        self.resize_end();
        self.recall(|l| l.place(content).is_some() || l.place(by).is_some());
        let (Some(from), Some(anchor)) = (self.lanes.place(content), self.lanes.place(by)) else {
            return;
        };
        if content == by || self.is_right_of(content, by) {
            if go {
                self.drag_cancel();
                self.leave_overview();
                self.act(Action::SelectTab(from.tile, from.tab));
            }
            return;
        }
        self.drag_cancel();
        self.finish_swipe();
        let prev_focus = self
            .lanes
            .get(anchor.lane)
            .and_then(|lane| lane.focused())
            .map(|tile| tile.id);
        let source_focus = self
            .lanes
            .get(from.lane)
            .and_then(|lane| lane.focused())
            .map(|tile| tile.id);
        let (width, unfilled) = self
            .lanes
            .get(from.lane)
            .and_then(|lane| {
                let pos = lane.find(from.tile)?;
                let col = lane.columns.get(pos.col)?;
                let tile = col.tiles.get(pos.tile)?;
                (col.tiles.len() == 1 && tile.tabs.len() == 1).then_some((col.width, col.unfilled))
            })
            .unwrap_or((Width::Auto, Width::Auto));
        let Some((mut tile, _)) = self.take(DragSource::Tab(from.tile, from.tab)) else {
            return;
        };
        tile.share = 1.0;
        let tile_id = tile.id;
        let before = self.lanes.at();
        if !go
            && from.lane != anchor.lane
            && self.lanes.current().map(|lane| lane.id) == Some(from.lane)
            && let Some(lane) = self.lanes.get_mut(from.lane)
            && lane.tiles().next().is_none()
        {
            lane.kept = true;
        }
        self.tidy();
        self.stay(before);
        let Some(lane) = self.lanes.get_mut(anchor.lane) else {
            return;
        };
        let Some(anchor_pos) = lane.find(anchor.tile) else {
            return;
        };
        let at = (anchor_pos.col + 1).min(lane.columns.len());
        let mut column = Column::new(vec![tile], width);
        column.unfilled = unfilled;
        lane.columns.insert(at, column);
        if go {
            lane.focus = Focus { col: at, tile: 0 };
        } else if let Some(focus) = prev_focus.and_then(|id| lane.find(id)) {
            lane.focus = focus;
        }
        if from.lane != anchor.lane {
            if let Some(focus) =
                source_focus.and_then(|id| self.lanes.get(from.lane).and_then(|lane| lane.find(id)))
                && let Some(lane) = self.lanes.get_mut(from.lane)
            {
                lane.focus = focus;
            }
            self.tiles.remove(&tile_id);
        }
        if go {
            self.unblur();
            self.leave_overview();
            let index = self.lanes.index(anchor.lane).unwrap_or_default();
            self.go_lane(index as i32);
        }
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

    fn chat(id: u64) -> Content {
        Content {
            id: ContentId(id),
            kind: ContentKind::Chat,
        }
    }

    fn view(id: u64) -> Content {
        Content {
            id: ContentId(id),
            kind: ContentKind::View,
        }
    }

    fn lane_col_ids(scene: &Scene, lane: LaneId) -> Vec<Vec<ContentId>> {
        scene
            .lanes
            .get(lane)
            .unwrap()
            .columns
            .iter()
            .map(|c| {
                c.tiles
                    .iter()
                    .flat_map(|t| t.tabs.iter().map(|tab| tab.content.id))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn move_beside_moves_view_from_left_to_right_and_keeps_width() {
        let mut lane = Lane::new(LaneId(1));
        lane.columns = vec![
            Column::new(vec![Tile::new(&[view(10)], 0, 1.0)], Width::Dragged(0.32)),
            Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[chat(2)], 0, 1.0)], Width::Auto),
        ];
        lane.focus = Focus { col: 1, tile: 0 };
        let mut scene = Scene::new(Lanes::new(vec![lane], Some(LaneId(1)), 1));

        assert!(!scene.is_right_of(ContentId(10), ContentId(2)));
        scene.move_beside(ContentId(10), ContentId(2), true);

        assert!(scene.is_right_of(ContentId(10), ContentId(2)));
        assert_eq!(
            lane_col_ids(&scene, LaneId(1)),
            vec![vec![ContentId(1)], vec![ContentId(2)], vec![ContentId(10)]]
        );
        assert_eq!(
            scene.lanes.get(LaneId(1)).unwrap().columns[2].width,
            Width::Dragged(0.32)
        );
        assert_eq!(
            scene.focused().map(|tile| tile.content().id),
            Some(ContentId(10))
        );
    }

    #[test]
    fn move_beside_without_go_preserves_focus_and_moves_across_lanes() {
        let mut lane1 = Lane::new(LaneId(1));
        lane1.columns = vec![
            Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[chat(2)], 0, 1.0)], Width::Auto),
        ];
        lane1.focus = Focus { col: 0, tile: 0 };

        let mut lane2 = Lane::new(LaneId(2));
        lane2.columns = vec![
            Column::new(vec![Tile::new(&[chat(3)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[view(10)], 0, 1.0)], Width::Auto),
        ];
        lane2.focus = Focus { col: 0, tile: 0 };

        let mut scene = Scene::new(Lanes::new(vec![lane1, lane2], Some(LaneId(2)), 2));

        scene.move_beside(ContentId(10), ContentId(2), false);

        assert!(scene.is_right_of(ContentId(10), ContentId(2)));
        assert_eq!(
            lane_col_ids(&scene, LaneId(1)),
            vec![vec![ContentId(1)], vec![ContentId(2)], vec![ContentId(10)]]
        );
        assert_eq!(lane_col_ids(&scene, LaneId(2)), vec![vec![ContentId(3)]]);
        assert_eq!(scene.lanes.current().map(|l| l.id), Some(LaneId(2)));
        assert_eq!(
            scene
                .lanes
                .get(LaneId(1))
                .unwrap()
                .focused()
                .map(|t| t.content().id),
            Some(ContentId(1))
        );
    }

    #[test]
    fn move_beside_splits_tab_out_of_anchor_tile_and_keeps_tab_already_right() {
        let mut lane = Lane::new(LaneId(1));
        lane.columns = vec![Column::new(
            vec![Tile::new(&[chat(1), view(10)], 0, 1.0)],
            Width::Auto,
        )];
        let mut scene = Scene::new(Lanes::new(vec![lane], Some(LaneId(1)), 1));

        scene.move_beside(ContentId(10), ContentId(1), true);
        assert!(scene.is_right_of(ContentId(10), ContentId(1)));
        assert_eq!(
            lane_col_ids(&scene, LaneId(1)),
            vec![vec![ContentId(1)], vec![ContentId(10)]]
        );

        let tile_before = scene.lanes.place(ContentId(10)).unwrap().tile;
        scene.move_beside(ContentId(10), ContentId(1), true);
        assert_eq!(scene.lanes.place(ContentId(10)).unwrap().tile, tile_before);
    }

    #[test]
    fn move_beside_without_go_keeps_source_stack_focus() {
        let mut lane1 = Lane::new(LaneId(1));
        lane1.columns = vec![Column::new(
            vec![Tile::new(&[chat(3)], 0, 1.0)],
            Width::Auto,
        )];

        let mut lane2 = Lane::new(LaneId(2));
        lane2.columns = vec![Column::new(
            vec![
                Tile::new(&[view(10)], 0, 1.0),
                Tile::new(&[chat(1)], 0, 1.0),
                Tile::new(&[chat(2)], 0, 1.0),
            ],
            Width::Auto,
        )];
        lane2.focus = Focus { col: 0, tile: 1 };

        let mut scene = Scene::new(Lanes::new(vec![lane1, lane2], Some(LaneId(2)), 2));

        scene.move_beside(ContentId(10), ContentId(3), false);

        assert!(scene.is_right_of(ContentId(10), ContentId(3)));
        assert_eq!(
            scene
                .lanes
                .get(LaneId(2))
                .unwrap()
                .focused()
                .map(|t| t.content().id),
            Some(ContentId(1))
        );
        assert_eq!(scene.lanes.current().map(|l| l.id), Some(LaneId(2)));
    }

    #[test]
    fn move_beside_without_go_keeps_the_current_lane_it_empties() {
        let mut lane1 = Lane::new(LaneId(1));
        lane1.columns = vec![Column::new(
            vec![Tile::new(&[chat(1)], 0, 1.0)],
            Width::Auto,
        )];

        let mut lane2 = Lane::new(LaneId(2));
        lane2.columns = vec![Column::new(
            vec![Tile::new(&[view(10)], 0, 1.0)],
            Width::Auto,
        )];

        let mut scene = Scene::new(Lanes::new(vec![lane1, lane2], Some(LaneId(2)), 2));

        scene.move_beside(ContentId(10), ContentId(1), false);

        assert!(scene.is_right_of(ContentId(10), ContentId(1)));
        assert_eq!(scene.lanes.current().map(|l| l.id), Some(LaneId(2)));
        assert!(scene.lanes.get(LaneId(2)).unwrap().columns.is_empty());
    }

    #[test]
    fn move_beside_ends_a_column_resize() {
        let mut lane = Lane::new(LaneId(1));
        lane.columns = vec![
            Column::new(vec![Tile::new(&[view(10)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[chat(2)], 0, 1.0)], Width::Auto),
        ];
        let mut scene = Scene::new(Lanes::new(vec![lane], Some(LaneId(1)), 1));
        scene.resize = Some(Resize::Columns {
            left: 0,
            right: 1,
            x: 0.0,
            a: 100.0,
            b: 100.0,
            room: 200.0,
            fits: true,
            home: 0.0,
            cam: 0.0,
        });
        scene.resized = true;

        scene.move_beside(ContentId(10), ContentId(2), false);

        assert!(!scene.resizing());
        assert!(scene.is_right_of(ContentId(10), ContentId(2)));
    }
}
