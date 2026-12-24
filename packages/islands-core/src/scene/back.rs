//! Something that was closed comes back where it was: in its lane, as a tab of its island, in its
//! stack or as a column between the ones it stood between. What it came from can have changed since,
//! so its place is by what was around it.

use super::*;

/// So many places in other lanes are remembered.
const LEFT: usize = 60;

/// Where something was open.
#[derive(Clone, Debug)]
pub struct Was {
    /// Its lane then.
    lane: Lane,
    content: Content,
    at: Focus,
    tab: usize,
    /// Its lane was in view, with the focus on it.
    focused: bool,
}

impl Was {
    pub fn lane(&self) -> LaneId {
        self.lane.id
    }

    pub fn ungrouped(&self) -> bool {
        self.lane.ungrouped
    }

    pub fn kind(&self) -> ContentKind {
        self.content.kind
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Something beside it came back too, as `new`.
    pub fn renamed(&mut self, old: ContentId, new: ContentId) {
        let tiles = self.lane.columns.iter_mut().flat_map(|c| &mut c.tiles);
        for tab in tiles.flat_map(|t| &mut t.tabs) {
            if tab.content.id == old {
                tab.content.id = new;
            }
        }
    }

    /// Its lane had the focus on it, in view or not.
    fn had_focus(&self) -> bool {
        self.lane.focus == self.at && self.tile().active == self.tab
    }

    fn column(&self) -> &Column {
        &self.lane.columns[self.at.col]
    }

    fn tile(&self) -> &Tile {
        &self.column().tiles[self.at.tile]
    }
}

fn contents(tiles: &[Tile]) -> impl Iterator<Item = ContentId> {
    tiles
        .iter()
        .flat_map(|t| t.tabs.iter().map(|t| t.content.id))
}

impl Scene {
    pub fn was(&self, content: ContentId) -> Option<Was> {
        let (lane, (tile, tab)) = self
            .lanes
            .all()
            .find_map(|l| Some((l, l.place(content)?)))?;
        let at = lane.find(tile)?;
        let shown = lane.columns[at.col].tiles[at.tile].active == tab;
        let in_view = self.lanes.current().is_some_and(|l| l.id == lane.id);
        Some(Was {
            content: lane.tile(tile)?.tabs[tab].content,
            focused: in_view && lane.focus == at && shown,
            lane: lane.clone(),
            at,
            tab,
        })
    }

    /// Opens `content` where that was. With `go` it gets the focus, wherever the view is; without,
    /// the view and the focus in it stay.
    pub fn bring_back(&mut self, content: Content, was: &Was, go: bool) {
        self.drag_cancel();
        self.finish_swipe();
        let id = was.lane.id;
        self.recall(|l| l.id == id);
        if self.lanes.get(id).is_none() {
            self.add_lane(Lane {
                columns: Vec::new(),
                focus: Focus::default(),
                ..was.lane.clone()
            });
            self.relayout(true);
        }
        let in_view = self.lanes.current().map(|l| l.id);
        let Some(lane) = self.lanes.get_mut(id) else {
            return;
        };
        // A lane out of sight has the focus where it had it.
        let focus = go || (was.had_focus() && in_view != Some(id));
        settle(lane, content, was, focus);
        lane.waits = false;
        if go {
            self.unfocused = false;
            let at = self.lanes.index(id).unwrap_or_default();
            self.go_lane(at as i32);
        }
        self.leave_out(self.lanes.current().map(|l| l.id));
        self.relayout(true);
    }

    /// These go to other lanes. Each gets its place here back when the app's lanes have it here again.
    ///
    /// CDXC:Islands 2026-12-24 DECISION:
    /// User (Q64, the page "What is wrong in Flow"), on a moved chat that Undo brought back as the last one of its lane: put it back where it was. The app's lanes don't say that a change is an Undo, which can come from another window, the CLI or another computer, so every return goes to the old place.
    pub(crate) fn note_left(&mut self, gone: &[ContentId]) {
        let places: Vec<Was> = gone.iter().filter_map(|id| self.was(*id)).collect();
        for was in places {
            self.take_left(was.content.id, was.lane.id);
            self.left.push(was);
        }
        let over = self.left.len().saturating_sub(LEFT);
        self.left.drain(..over);
    }

    fn take_left(&mut self, content: ContentId, lane: LaneId) -> Option<Was> {
        let that = |was: &Was| was.content.id == content && was.lane.id == lane;
        let at = self.left.iter().position(that)?;
        Some(self.left.remove(at))
    }

    /// Puts `tiles` where all of them stood in `lane` before, and returns the islands that are new
    /// there, each with the one of `tiles` it came from. `None` when one was never there.
    pub(crate) fn put_where_it_was(
        &mut self,
        tiles: &[Tile],
        lane: LaneId,
    ) -> Option<Vec<(TileId, TileId)>> {
        let known = |id| {
            let mut left = self.left.iter();
            left.any(|was| was.content.id == id && was.lane.id == lane)
        };
        if !contents(tiles).all(known) {
            return None;
        }
        let in_view = self.lanes.current().is_some_and(|l| l.id == lane);
        let mut new = Vec::new();
        for tile in tiles {
            for tab in &tile.tabs {
                let was = self.take_left(tab.content.id, lane)?;
                let to = self.lanes.get_mut(lane)?;
                let island = settle(to, tab.content, &was, was.had_focus() && !in_view);
                if to.tile(island).is_some_and(|t| t.tabs.len() == 1) {
                    new.push((island, tile.id));
                }
            }
        }
        Some(new)
    }
}

/// Puts `content` where that was. The lane's focus stays on what has it, or with `focus` goes there.
fn settle(lane: &mut Lane, content: Content, was: &Was, focus: bool) -> TileId {
    let before = lane.focused().map(|t| t.id);
    let new = insert(lane, content, was);
    let focus = if focus { Some(new) } else { before };
    if let Some(focus) = focus.and_then(|id| lane.find(id)) {
        lane.focus = focus;
    }
    new
}

/// Returns the island it is in.
fn insert(lane: &mut Lane, content: Content, was: &Was) -> TileId {
    // The island one of these is in now.
    let now = |lane: &Lane, one: ContentId| lane.place(one).map(|(tile, _)| tile);

    // A tab, while anything of its island is open here.
    let tabs = &was.tile().tabs;
    let others = tabs.iter().map(|t| t.content.id);
    let host = others.filter_map(|one| now(lane, one)).next();
    if let Some(host) = host.and_then(|host| lane.tile_mut(host)) {
        let there = |one: &Tab| {
            host.tabs
                .iter()
                .position(|t| t.content.id == one.content.id)
        };
        let at = tabs[..was.tab].iter().filter_map(there).max();
        let at = at.map_or(0, |at| at + 1);
        let tab = Tile::new(&[content], 0, 1.0).tabs.remove(0);
        host.tabs.insert(at, tab);
        if was.tile().active == was.tab {
            host.active = at;
        } else if host.active >= at {
            host.active += 1;
        }
        return host.id;
    }

    // In its stack, while anything of that is.
    let tiles = &was.column().tiles;
    let col = |lane: &Lane, one| Some(lane.find(now(lane, one)?)?.col);
    let stack = contents(tiles).filter_map(|one| col(lane, one)).next();
    if let Some(stack) = stack {
        let row = |one| {
            let at = lane.find(now(lane, one)?)?;
            (at.col == stack).then_some(at.tile + 1)
        };
        let at = contents(&tiles[..was.at.tile]).filter_map(row).max();
        let tile = Tile::new(&[content], 0, was.tile().share);
        let new = tile.id;
        lane.columns[stack].tiles.insert(at.unwrap_or(0), tile);
        return new;
    }

    // Right of what is left of what it stood right of.
    let left = was.lane.columns[..was.at.col].iter();
    let left = left.flat_map(|c| contents(&c.tiles));
    let at = left.filter_map(|one| Some(col(lane, one)? + 1)).max();
    let tile = Tile::new(&[content], 0, was.tile().share);
    let new = tile.id;
    let column = Column::new(vec![tile], was.column().width);
    lane.columns.insert(at.unwrap_or(0), column);
    new
}
