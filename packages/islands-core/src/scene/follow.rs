//! The app's lanes and the strip's. Which chats are in a lane, what it is called and where it comes
//! can change anywhere: in the sidebar, on another computer, by an agent. The strip follows with the
//! view and the focus on what they were on.

use std::collections::HashSet;

use super::*;

/// One of the app's lanes, and what of it is open here.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub lane: LaneId,
    /// A chat that is in none of the user's lanes.
    pub ungrouped: bool,
    /// A lane of another Space than the picked one, or one the user hid. The strip leaves it out
    /// unless it is in view or the user came from it.
    pub away: bool,
    pub name: String,
    pub contents: Vec<ContentId>,
    /// What of it goes along with something else of it, as a page does with its chat, and with what.
    /// It comes right of that when it is taken here.
    pub along: Vec<(ContentId, ContentId)>,
}

impl Row {
    pub fn new(lane: LaneId, ungrouped: bool) -> Self {
        Self {
            lane,
            ungrouped,
            away: false,
            name: String::new(),
            contents: Vec::new(),
            along: Vec::new(),
        }
    }

    pub(crate) fn empty(&self) -> Lane {
        Lane {
            name: self.name.clone(),
            ungrouped: self.ungrouped,
            ..Lane::new(self.lane)
        }
    }

    fn goes_with(&self, id: ContentId) -> Option<ContentId> {
        let along = self.along.iter().find(|(it, _)| *it == id);
        along.map(|(_, with)| *with)
    }

    /// The column for something that goes along with another in `lane`: right of that one and of
    /// what came with it before.
    fn place_along(&self, id: ContentId, lane: &Lane) -> Option<usize> {
        let with = self.goes_with(id)?;
        let at = lane.find(lane.place(with)?.0)?.col + 1;
        let same = |tile: &Tile| self.goes_with(tile.content().id) == Some(with);
        let columns = lane.columns[at..].iter();
        let before = columns.take_while(|c| !c.tiles.is_empty() && c.tiles.iter().all(same));
        Some(at + before.count())
    }
}

/// What goes to another lane in one piece, so islands that were stacked or tabs together stay so.
enum Piece {
    Column(usize),
    Tile(TileId),
    Tab(TileId, ContentId),
}

/// The one lane all of these belong to.
fn together<'a>(
    contents: &mut dyn Iterator<Item = ContentId>,
    homes: &HashMap<ContentId, &'a Row>,
) -> Option<&'a Row> {
    let mut rows = contents.map(|id| homes.get(&id).copied());
    let row = rows.next()??;
    let same = |other: Option<&Row>| other.is_some_and(|other| other.lane == row.lane);
    rows.all(same).then_some(row)
}

impl Scene {
    /// Puts everything open where `rows` has it, and the lanes in their order, without the ones that
    /// are away. What no row has stays where it is. The view goes along with what has the focus,
    /// or with `stays`, when the user took something away by hand, it doesn't, and a lane that gave
    /// away all it had stays too. Returns whether anything changed.
    pub fn follow_lanes(&mut self, rows: &[Row], stays: bool) -> bool {
        let before = self.ids();
        let in_view = self.lanes.current().is_some();
        let moved = self.put_in_rows(rows, stays);
        let in_view = self.lanes.current().filter(|_| in_view).map(|l| l.id);
        self.leave_out(in_view);
        if moved || self.ids() != before {
            // Nothing of a lane that only comes or goes with its Space shows, except zoomed out.
            self.relayout(moved || self.overview.value != 0.0);
            return true;
        }
        false
    }

    /// The view went from this lane to one of another workspace, and has to find the way back.
    pub fn keep_way_back(&mut self, lane: LaneId) {
        self.lanes.walk_from(lane);
    }

    /// A Space was picked, and the strip stays where it is.
    pub fn end_walk(&mut self) {
        self.lanes.end_walk();
    }

    /// The same when another Space was picked: the strip goes to `to`, or to nothing when the lane
    /// in view is not one of its own.
    pub fn show_space(&mut self, rows: &[Row], to: Option<LaneId>) {
        self.drag_cancel();
        self.resize_drop();
        self.finish_swipe();
        self.put_in_rows(rows, false);
        self.lanes.end_walk();
        let current = self.lanes.current().map(|l| l.id);
        let to = to.filter(|id| self.lanes.index(*id).is_some());
        let own = |id: &LaneId| !self.lanes.away.contains(id) && !self.lanes.elsewhere.contains(id);
        let to = to.or(current.filter(own));
        let at = to.and_then(|id| self.lanes.index(id));
        self.lanes.go(at.unwrap_or(0));
        self.lanes.part(to);
        self.jump = None;
        self.lane_pos.snap(self.lanes.at() as f32);
        self.unfocused = false;
        if to != current && !self.in_overview() {
            self.arrive();
        }
        self.relayout(true);
        for (rank, lane) in self.lanes.list().iter().enumerate() {
            if let Some(strip) = self.strips.get_mut(&lane.id) {
                strip.rank.snap(rank as f32);
            }
        }
    }

    /// The lane in view was away, and is not in view any more: the strip goes on without it. For
    /// when nothing moves.
    pub fn leave_others(&mut self) -> bool {
        if self.in_overview() || self.overview.value != 0.0 {
            return false;
        }
        let gone = self.leave_out(self.lanes.current().map(|l| l.id));
        if gone {
            self.relayout(false);
        }
        gone
    }

    /// Brings lanes of other Spaces back into the strip.
    pub(crate) fn recall(&mut self, which: impl Fn(&Lane) -> bool) {
        self.resize_drop();
        let before = self.lanes.at();
        if self.lanes.recall(which) {
            self.stay(before);
            self.relayout(false);
        }
    }

    pub(crate) fn leave_out(&mut self, keep: Option<LaneId>) -> bool {
        let before = self.lanes.at();
        let gone = self.lanes.part(keep);
        self.stay(before);
        gone
    }

    fn put_in_rows(&mut self, rows: &[Row], stays: bool) -> bool {
        let before = self.lanes.at();
        let in_view = self.lanes.current().map(|lane| lane.id);
        if self.lanes.recall(|_| true) {
            self.stay(before);
        }
        let listed: HashSet<LaneId> = rows.iter().map(|r| r.lane).collect();
        // Of a workspace the window doesn't show, the strip keeps what it had of it while it did,
        // and the one that was in view, whose Space may not have been the picked one.
        self.lanes.away.retain(|lane| !listed.contains(lane));
        let elsewhere = self.ids().into_iter().filter(|id| !listed.contains(id));
        self.lanes.elsewhere = elsewhere.collect();
        if !self.lanes.walked_here() {
            self.lanes.end_walk();
        }
        if let Some(in_view) = in_view.filter(|lane| !listed.contains(lane)) {
            self.keep_way_back(in_view);
        }
        let away = rows.iter().filter(|r| r.away).map(|r| r.lane);
        self.lanes.away.extend(away);
        // The app doesn't list it now, as before a computer it is on is there.
        let unlisted = |l: &&Lane| l.is_empty() && !listed.contains(&l.id);
        let unlisted = self.lanes.list().iter().filter(unlisted).map(|l| l.id);
        self.lanes.away.extend(unlisted.collect::<Vec<_>>());
        let order: Vec<LaneId> = rows.iter().map(|row| row.lane).collect();
        if self.follows(rows, &order) {
            self.lanes.arrange(&order);
            return false;
        }
        self.drag_cancel();
        self.resize_drop();
        self.finish_swipe();
        let focused = self.lanes.current().and_then(|l| l.focused());
        let focused = focused.map(|t| t.content().id);
        let homes: HashMap<ContentId, &Row> = rows
            .iter()
            .flat_map(|row| row.contents.iter().map(move |content| (*content, row)))
            .collect();
        let gives = |lane: &LaneId| stays && listed.contains(lane);
        for lane in self.ids().into_iter().filter(|lane| !gives(lane)) {
            self.rename_whole(lane, &homes);
        }
        let in_view = self.lanes.current().map(|l| l.id);
        // All of them first, so each knows its place beside the others that go.
        let away = |lane: &Lane| {
            let lane_id = lane.id;
            let ids = lane.contents().map(|c| c.id).collect::<Vec<_>>();
            let goes = |id: &ContentId| homes.get(id).is_some_and(|row| row.lane != lane_id);
            ids.into_iter().filter(goes).collect::<Vec<_>>()
        };
        let away = self.lanes.list().iter().flat_map(away).collect::<Vec<_>>();
        self.note_left(&away);
        for lane in self.ids() {
            for (piece, row) in self.strays(lane, &homes) {
                self.send(lane, piece, row);
            }
        }
        for lane in self.ids().into_iter().filter(gives) {
            if let Some(lane) = self.lanes.get_mut(lane) {
                lane.keep_if_empty();
            }
        }
        for row in rows {
            if let Some(lane) = self.lanes.get_mut(row.lane) {
                lane.name.clone_from(&row.name);
                lane.ungrouped = row.ungrouped;
            }
        }
        self.tidy();
        self.arrange(&order);
        self.look_at(in_view.filter(|_| stays), focused);
        true
    }

    fn ids(&self) -> Vec<LaneId> {
        self.lanes.list().iter().map(|l| l.id).collect()
    }

    fn follows(&self, rows: &[Row], order: &[LaneId]) -> bool {
        let there = |content: &ContentId, lane: LaneId| {
            let place = self.lanes.place(*content);
            place.is_none_or(|place| place.lane == lane)
        };
        let mut named = rows
            .iter()
            .filter_map(|row| Some((row, self.lanes.get(row.lane)?)));
        let order = self.lanes.whole_order(order);
        let place = |l: &Lane| order.iter().position(|id| *id == l.id);
        let places: Vec<_> = self.lanes.list().iter().filter_map(place).collect();
        rows.iter()
            .all(|row| row.contents.iter().all(|c| there(c, row.lane)))
            && named.all(|(row, lane)| lane.name == row.name && lane.ungrouped == row.ungrouped)
            && places.is_sorted()
    }

    /// Everything in a lane belongs to one that has nothing open: this one is that one from now on.
    fn rename_whole(&mut self, lane: LaneId, homes: &HashMap<ContentId, &Row>) {
        let open = self.lanes.get(lane).into_iter().flat_map(|l| l.contents());
        let Some(row) = together(&mut open.map(|c| c.id), homes) else {
            return;
        };
        let to = row.lane;
        if to == lane || self.lanes.get(to).is_some() {
            return;
        }
        if let Some(known) = self.lanes.get_mut(lane) {
            known.id = to;
            known.ungrouped = row.ungrouped;
        }
        if let Some(strip) = self.strips.remove(&lane) {
            self.strips.insert(to, strip);
        }
        for closing in self.closing.iter_mut().filter(|c| c.lane == lane) {
            closing.lane = to;
        }
        if let Some(arrived) = self.arrived.as_mut().filter(|a| a.lane == lane) {
            arrived.lane = to;
        }
    }

    /// What of a lane belongs somewhere else.
    fn strays<'a>(
        &self,
        lane: LaneId,
        homes: &HashMap<ContentId, &'a Row>,
    ) -> Vec<(Piece, &'a Row)> {
        let away = |contents: &mut dyn Iterator<Item = ContentId>| {
            together(contents, homes).filter(|row| row.lane != lane)
        };
        let of = |tile: &Tile| tile.tabs.iter().map(|t| t.content.id).collect::<Vec<_>>();
        let mut out = Vec::new();
        let columns = self.lanes.get(lane).map_or(&[][..], |l| &l.columns);
        for (index, column) in columns.iter().enumerate() {
            if let Some(row) = away(&mut column.tiles.iter().flat_map(of)) {
                out.push((Piece::Column(index), row));
                continue;
            }
            for tile in &column.tiles {
                if let Some(row) = away(&mut of(tile).into_iter()) {
                    out.push((Piece::Tile(tile.id), row));
                    continue;
                }
                for content in of(tile) {
                    if let Some(row) = away(&mut [content].into_iter()) {
                        out.push((Piece::Tab(tile.id, content), row));
                    }
                }
            }
        }
        out
    }

    /// Takes a piece out of `from` and puts it where it stood in its own lane before, or at the end.
    /// The columns it leaves stay, empty, until `tidy`.
    fn send(&mut self, from: LaneId, piece: Piece, row: &Row) {
        let Some(lane) = self.lanes.get(from) else {
            return;
        };
        let (what, width) = match piece {
            Piece::Column(index) => {
                let column = &lane.columns[index];
                let tiles = column.tiles.iter().map(|t| DragSource::Tile(t.id));
                (tiles.collect(), column.width)
            }
            Piece::Tile(id) => (vec![DragSource::Tile(id)], Width::Auto),
            Piece::Tab(id, content) => {
                let tabs = lane.tile(id).map(|t| &t.tabs);
                let tab = tabs.and_then(|tabs| tabs.iter().position(|t| t.content.id == content));
                let Some(tab) = tab else { return };
                (vec![DragSource::Tab(id, tab)], Width::Auto)
            }
        };
        // In the overview it flies over; otherwise it goes from where it was and is there.
        let over = self.in_overview();
        let seen: HashMap<TileId, Rect> = if over {
            let frame = self.frame();
            frame.islands.iter().map(|i| (i.tile, i.rect)).collect()
        } else {
            HashMap::new()
        };
        let alone = what.len() == 1;
        let mut tiles = Vec::new();
        for source in what {
            let (DragSource::Tile(id) | DragSource::Tab(id, _)) = source;
            if !over && matches!(source, DragSource::Tile(_)) {
                self.fade_out(id);
            }
            let Some((mut tile, _)) = self.take(source) else {
                continue;
            };
            if alone {
                tile.share = 1.0;
            }
            self.tiles.remove(&tile.id);
            tiles.push((seen.get(&id).copied(), tile));
        }
        if self.lanes.get(row.lane).is_none() {
            self.add_lane(row.empty());
        }
        let starts: Vec<_> = tiles.iter().map(|(seen, t)| (*seen, t.id)).collect();
        let tiles = tiles.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
        if let Some(back) = self.put_where_it_was(&tiles, row.lane) {
            for (island, from) in back {
                let seen = starts.iter().find(|(_, id)| *id == from);
                if let Some(seen) = seen.and_then(|(seen, _)| *seen) {
                    self.relayout(true);
                    self.grow_from(island, row.lane, seen);
                }
            }
            return;
        }
        let Some(lane) = self.lanes.get_mut(row.lane) else {
            return;
        };
        let content = tiles.first().map(|tile| tile.content().id);
        let at = content.and_then(|id| row.place_along(id, lane));
        let at = at.unwrap_or(lane.columns.len());
        lane.columns.insert(at, Column::new(tiles, width));
        if at <= lane.focus.col && lane.columns.len() > 1 {
            lane.focus.col += 1;
        }
        for (seen, id) in starts {
            if let Some(seen) = seen {
                self.relayout(true);
                self.grow_from(id, row.lane, seen);
            }
        }
    }

    /// The view is on `lane`, also when what had the focus there left it. Without one, or when
    /// nothing else was in it, it goes along with what has the focus.
    fn look_at(&mut self, lane: Option<LaneId>, focused: Option<ContentId>) {
        let before = self.lanes.at();
        let focused = focused.and_then(|id| self.lanes.place(id));
        let lane = lane.filter(|id| self.lanes.get(*id).is_some());
        let Some(lane) = lane.or(focused.map(|place| place.lane)) else {
            return;
        };
        self.lanes.go(self.lanes.index(lane).unwrap_or(before));
        self.stay(before);
        if let Some(place) = focused.filter(|place| place.lane == lane)
            && let Some(lane) = self.lanes.get_mut(lane)
        {
            if let Some(focus) = lane.find(place.tile) {
                lane.focus = focus;
            }
            if let Some(tile) = lane.tile_mut(place.tile) {
                tile.active = place.tab;
            }
        }
    }

    /// Puts the lanes in the app's order, which can name lanes that have nothing open yet.
    pub fn arrange(&mut self, order: &[LaneId]) {
        let before = self.lanes.at();
        self.lanes.arrange(order);
        self.stay(before);
    }

    pub(crate) fn add_lane(&mut self, lane: Lane) {
        let before = self.lanes.at();
        self.lanes.add(lane);
        self.stay(before);
    }

    /// The lanes around the one in view changed; it was at `before`. Nothing of that shows at rest,
    /// and zoomed out they go to their new places in sight.
    pub(super) fn stay(&mut self, before: usize) {
        if self.overview.value != 0.0 {
            return;
        }
        let at = self.lanes.at();
        if at != before {
            let by = at as f32 - before as f32;
            self.lane_pos.value += by;
            self.lane_pos.target += by;
            self.jump = None;
        }
        for (rank, lane) in self.lanes.list().iter().enumerate() {
            if let Some(strip) = self.strips.get_mut(&lane.id) {
                strip.rank.snap(rank as f32);
            }
        }
    }

    /// What the user took to another lane here since the last call, for the app to do the same.
    pub fn take_moved(&mut self) -> Vec<ContentId> {
        let mut seen = HashSet::new();
        let moved = std::mem::take(&mut self.moved);
        moved.into_iter().filter(|id| seen.insert(*id)).collect()
    }
}
