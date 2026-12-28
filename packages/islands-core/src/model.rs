//! What exists: a lane is a strip of columns, a column a stack of islands, an island one or more
//! tabs.
//!
//! A window has the lanes something is open in. Which lanes there are, what they are called, which
//! chat is in which and their order are the app's to say (`Scene::follow_lanes`), so nothing here knows
//! about projects or coordinators. A chat that is in none of them has a lane of its own.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

/// Columns, islands and tabs only need to be told apart while the app runs, and an island keeps its
/// id when it moves to another lane.
fn fresh() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u64);
    };
}
id!(
    /// Names a lane for good; it says nothing about what is in it.
    LaneId
);
id!(ColumnId);
id!(TileId);
id!(TabId);
id!(
    /// Names what a tab shows. The app hands these out and keeps what they stand for.
    ContentId
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    Chat,
    Terminal,
    Page,
    View,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Content {
    pub id: ContentId,
    pub kind: ContentKind,
}

#[derive(Clone, Copy, Debug)]
pub struct Tab {
    pub id: TabId,
    pub content: Content,
    /// The tab it was opened from, which closing it goes back to.
    pub(crate) from: Option<TabId>,
}

/// One island. More than one tab when islands were merged into it.
#[derive(Clone, Debug)]
pub struct Tile {
    pub id: TileId,
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Share of the column's height.
    pub share: f32,
}

impl Tile {
    pub fn new(contents: &[Content], active: usize, share: f32) -> Self {
        debug_assert!(!contents.is_empty());
        let tabs = contents
            .iter()
            .map(|content| Tab {
                id: TabId(fresh()),
                content: *content,
                from: None,
            })
            .collect();
        Self::of(tabs, active.min(contents.len().saturating_sub(1)), share)
    }

    pub(crate) fn of(tabs: Vec<Tab>, active: usize, share: f32) -> Self {
        Self {
            id: TileId(fresh()),
            tabs,
            active,
            share,
        }
    }

    /// The tab in front.
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len() - 1)]
    }

    pub fn content(&self) -> Content {
        self.tab().content
    }

    /// Adds a tab at the end of this island and makes it active.
    pub(crate) fn push(&mut self, content: Content) -> usize {
        self.tabs.push(Tab {
            id: TabId(fresh()),
            content,
            from: None,
        });
        let index = self.tabs.len() - 1;
        self.active = index;
        index
    }

    /// Adds a tab right behind the one at `by`, in front or not. One that is not goes behind those
    /// `by` has opened there already, so several keep the order they were opened in.
    pub(crate) fn push_behind(&mut self, by: usize, content: Content, front: bool) {
        let from = self.tabs[by].id;
        let mut at = by + 1;
        while !front && self.tabs.get(at).is_some_and(|tab| tab.from == Some(from)) {
            at += 1;
        }
        let tab = Tab {
            id: TabId(fresh()),
            content,
            from: Some(from),
        };
        self.tabs.insert(at, tab);
        if front {
            self.active = at;
        } else if at <= self.active {
            self.active += 1;
        }
    }

    /// Adds a tab before the one at `at`. The one in front stays in front.
    pub(crate) fn insert(&mut self, at: usize, content: Content) {
        let tab = Tab {
            id: TabId(fresh()),
            content,
            from: None,
        };
        self.tabs.insert(at, tab);
        if at <= self.active {
            self.active += 1;
        }
    }

    /// Puts the tab at `index` before the one that is at `to` now, and in front.
    pub(crate) fn reorder(&mut self, index: usize, to: usize) {
        let tab = self.tabs.remove(index);
        self.active = (to - (to > index) as usize).min(self.tabs.len());
        self.tabs.insert(self.active, tab);
    }

    /// Takes a tab out. The one in front goes back to the tab it was opened from, if that is here.
    pub(crate) fn remove(&mut self, index: usize) -> Tab {
        let tab = self.tabs.remove(index);
        let from = tab.from.filter(|_| self.active == index);
        let from = from.and_then(|from| self.tabs.iter().position(|tab| tab.id == from));
        if let Some(from) = from {
            self.active = from;
        } else if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        tab
    }
}

/// How wide a column wants to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Width {
    /// Shares the view while everything fits, one unit of it once it does not.
    Auto,
    /// The whole view, less a slice of each neighbour.
    Fill,
    /// What dragging a gap set in the first betas: a fraction of the view, rounded to half units
    /// once the lane scrolls. Read from windows saved then, and never made any more.
    Custom(f32),
    /// Set by dragging the gap: a fraction of the room, as it is.
    Dragged(f32),
}

impl Width {
    /// The fraction it was dragged to.
    pub fn share(self) -> Option<f32> {
        match self {
            Width::Custom(f) | Width::Dragged(f) => Some(f),
            Width::Auto | Width::Fill => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Column {
    pub id: ColumnId,
    pub tiles: Vec<Tile>,
    pub width: Width,
    /// The width it goes back to when it no longer fills the view.
    pub unfilled: Width,
    /// The share of the view it has while the lane has this many columns, whatever is in it
    /// (`Scene::as_wide_as`).
    pub(crate) held: Option<(f32, usize)>,
}

impl Column {
    pub fn new(tiles: Vec<Tile>, width: Width) -> Self {
        Self {
            id: ColumnId(fresh()),
            tiles,
            width,
            unfilled: Width::Auto,
            held: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Focus {
    pub col: usize,
    pub tile: usize,
}

#[derive(Clone, Debug)]
pub struct Lane {
    pub id: LaneId,
    /// Empty for what is in none of the app's lanes, and for a lane the app has not named yet.
    pub name: String,
    /// One chat that is in none of the app's lanes.
    ///
    /// CDXC:Islands 2026-12-25 DECISION:
    /// The app hasn't said which lane it goes in yet. It comes after the others, and is gone once its chat closes or goes into another lane. The chats without a project are one lane like any other since the user chose "One strip per project" (Q135), which supersedes "Ungrouped, and each chat there has it's own lane until it's dragged into one of the lanes basically".
    pub ungrouped: bool,
    /// The user closed the last of what was open in it, or took it to another lane, and the lane
    /// stays, with nothing in it (the decision is in the app's `islands/empty_project.rs`). One the
    /// app itself emptied, because its only chat belongs to another lane now, goes.
    pub kept: bool,
    pub columns: Vec<Column>,
    pub focus: Focus,
    /// How far the strip is scrolled where it rests. The scene starts here and keeps it.
    pub scroll: f32,
}

impl Lane {
    pub fn new(id: LaneId) -> Self {
        Self {
            id,
            name: String::new(),
            ungrouped: false,
            kept: false,
            columns: Vec::new(),
            focus: Focus::default(),
            scroll: 0.0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// Nothing is open in it, and nothing says that it stays.
    pub(crate) fn is_over(&self) -> bool {
        self.is_empty() && !self.kept
    }

    /// Something was just taken out by the user's hand: with nothing left the lane stays.
    pub(crate) fn keep_if_empty(&mut self) {
        let empty = self.columns.iter().all(|c| c.tiles.is_empty());
        self.kept = empty && !self.ungrouped;
    }

    pub fn focused(&self) -> Option<&Tile> {
        self.columns.get(self.focus.col)?.tiles.get(self.focus.tile)
    }

    pub fn tiles(&self) -> impl Iterator<Item = &Tile> {
        self.columns.iter().flat_map(|c| c.tiles.iter())
    }

    /// Everything open in the lane, in its order, tabs behind others included.
    pub fn contents(&self) -> impl Iterator<Item = Content> {
        self.tiles().flat_map(|t| t.tabs.iter().map(|t| t.content))
    }

    pub fn find(&self, id: TileId) -> Option<Focus> {
        self.columns.iter().enumerate().find_map(|(col, c)| {
            c.tiles
                .iter()
                .position(|t| t.id == id)
                .map(|tile| Focus { col, tile })
        })
    }

    pub fn tile(&self, id: TileId) -> Option<&Tile> {
        self.tiles().find(|t| t.id == id)
    }

    pub(crate) fn tile_mut(&mut self, id: TileId) -> Option<&mut Tile> {
        self.columns
            .iter_mut()
            .flat_map(|c| c.tiles.iter_mut())
            .find(|t| t.id == id)
    }

    /// The island a content is open in, and which of its tabs it is.
    pub fn place(&self, content: ContentId) -> Option<(TileId, usize)> {
        self.tiles().find_map(|t| {
            let tab = t.tabs.iter().position(|x| x.content.id == content)?;
            Some((t.id, tab))
        })
    }

    /// Keeps the focus on something that exists.
    pub fn clamp_focus(&mut self) {
        self.focus.col = self.focus.col.min(self.columns.len().saturating_sub(1));
        let tiles = self
            .columns
            .get(self.focus.col)
            .map_or(0, |c| c.tiles.len());
        self.focus.tile = self.focus.tile.min(tiles.saturating_sub(1));
    }
}

/// Where a content is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub lane: LaneId,
    pub tile: TileId,
    pub tab: usize,
}

/// A window's lanes, top to bottom, and the one in view: the user's lanes, then the ungrouped
/// chats.
#[derive(Clone, Debug)]
pub struct Lanes {
    list: Vec<Lane>,
    /// 0 without any lane.
    at: usize,
    /// Lanes that are not in the strip now, and which lanes don't belong in it: those of the app's
    /// other Spaces, the ones the user hid, and an empty one the app doesn't list now.
    aside: Vec<Lane>,
    pub(crate) away: HashSet<LaneId>,
    /// The order the app wants, with lanes that are not open here in it too.
    order: Vec<LaneId>,
    /// The last id given to a lane.
    last: u64,
}

impl Lanes {
    /// New lanes get ids above `last` and above every lane's here. A number that only grows from
    /// one run of the app to the next, such as the time, keeps an id from ever naming two lanes.
    pub fn new(mut list: Vec<Lane>, in_view: Option<LaneId>, last: u64) -> Self {
        list.retain(|l| !l.is_over());
        list.sort_by_key(|l| l.ungrouped);
        let at = list.iter().position(|l| Some(l.id) == in_view).unwrap_or(0);
        let last = list.iter().map(|l| l.id.0).fold(last, u64::max);
        Self {
            list,
            at,
            aside: Vec::new(),
            away: HashSet::new(),
            order: Vec::new(),
            last,
        }
    }

    /// An id no lane had before.
    pub fn fresh_id(&mut self) -> LaneId {
        self.last += 1;
        LaneId(self.last)
    }

    pub fn list(&self) -> &[Lane] {
        &self.list
    }

    /// Every lane, the ones that are not in the strip last.
    pub fn all(&self) -> impl Iterator<Item = &Lane> {
        self.list.iter().chain(&self.aside)
    }

    pub(crate) fn list_mut(&mut self) -> &mut [Lane] {
        &mut self.list
    }

    /// How many are the user's lanes. The ungrouped chats start at this place.
    pub fn made(&self) -> usize {
        self.list.partition_point(|l| !l.ungrouped)
    }

    /// The place of the one in view.
    pub fn at(&self) -> usize {
        self.at
    }

    pub(crate) fn go(&mut self, at: usize) {
        self.at = at.min(self.list.len().saturating_sub(1));
    }

    pub fn current(&self) -> Option<&Lane> {
        self.list.get(self.at)
    }

    pub(crate) fn current_mut(&mut self) -> Option<&mut Lane> {
        self.list.get_mut(self.at)
    }

    pub fn get(&self, id: LaneId) -> Option<&Lane> {
        self.list.iter().find(|l| l.id == id)
    }

    pub fn get_mut(&mut self, id: LaneId) -> Option<&mut Lane> {
        self.list.iter_mut().find(|l| l.id == id)
    }

    pub fn index(&self, id: LaneId) -> Option<usize> {
        self.list.iter().position(|l| l.id == id)
    }

    /// The user's lanes first, each kind in the app's order, and those it says nothing about last.
    fn rank(&self, lane: &Lane) -> (bool, usize) {
        let known = self.order.iter().position(|id| *id == lane.id);
        (lane.ungrouped, known.unwrap_or(usize::MAX))
    }

    /// Puts a lane in its place. The one in view stays in view.
    pub(crate) fn add(&mut self, lane: Lane) {
        let rank = self.rank(&lane);
        let to = self.list.partition_point(|l| self.rank(l) <= rank);
        if to <= self.at && !self.list.is_empty() {
            self.at += 1;
        }
        self.list.insert(to, lane);
    }

    /// Sorts the lanes. The one in view stays in view.
    pub(crate) fn arrange(&mut self, order: Vec<LaneId>) {
        let in_view = self.current().map(|l| l.id);
        self.order = order;
        let ranks: HashMap<LaneId, _> = self.list.iter().map(|l| (l.id, self.rank(l))).collect();
        self.list.sort_by_key(|l| ranks[&l.id]);
        self.go(in_view.and_then(|id| self.index(id)).unwrap_or(0));
    }

    /// Takes a lane out. The one in view stays in view; when it is the one, the lane that takes its
    /// place comes into view, or the one above it.
    pub(crate) fn remove(&mut self, id: LaneId) {
        let Some(index) = self.index(id) else {
            self.aside.retain(|l| l.id != id);
            return;
        };
        self.list.remove(index);
        if index < self.at {
            self.at -= 1;
        }
        self.go(self.at);
    }

    /// Brings lanes back into the strip. The one in view stays in view.
    pub(crate) fn recall(&mut self, which: impl Fn(&Lane) -> bool) -> bool {
        let aside = std::mem::take(&mut self.aside);
        let (back, aside) = aside.into_iter().partition::<Vec<_>, _>(which);
        self.aside = aside;
        let any = !back.is_empty();
        for lane in back {
            self.add(lane);
        }
        any
    }

    /// Takes the lanes out of the strip that don't belong in it, except `keep`.
    pub(crate) fn part(&mut self, keep: Option<LaneId>) -> bool {
        let goes = |l: &Lane| self.away.contains(&l.id) && Some(l.id) != keep;
        if !self.list.iter().any(goes) {
            return false;
        }
        let in_view = self.current().map(|l| l.id);
        let list = std::mem::take(&mut self.list);
        let (aside, list) = list.into_iter().partition::<Vec<_>, _>(goes);
        self.list = list;
        self.aside.extend(aside);
        self.go(in_view.and_then(|id| self.index(id)).unwrap_or(0));
        true
    }

    /// Changes something in a lane that is not in the strip.
    pub(crate) fn change_aside(&mut self, content: ContentId, new: Option<Content>) -> bool {
        let lane = self.aside.iter_mut();
        let Some((lane, tile, tab)) = lane
            .filter_map(|l| l.place(content).map(|(tile, tab)| (l, tile, tab)))
            .next()
        else {
            return false;
        };
        let Some(tabs) = lane.tile_mut(tile).map(|t| &mut t.tabs) else {
            return false;
        };
        match new {
            Some(new) => tabs[tab].content = new,
            None => {
                tabs.remove(tab);
                for column in &mut lane.columns {
                    column.tiles.retain(|t| !t.tabs.is_empty());
                    for tile in &mut column.tiles {
                        tile.active = tile.active.min(tile.tabs.len() - 1);
                    }
                }
                lane.columns.retain(|c| !c.tiles.is_empty());
                lane.clamp_focus();
                lane.keep_if_empty();
                self.aside.retain(|l| !l.is_over());
            }
        }
        true
    }

    /// The lane an island is in.
    pub fn lane_of(&self, id: TileId) -> Option<&Lane> {
        self.list.iter().find(|l| l.find(id).is_some())
    }

    pub fn tile(&self, id: TileId) -> Option<&Tile> {
        self.list.iter().find_map(|l| l.tile(id))
    }

    pub(crate) fn tile_mut(&mut self, id: TileId) -> Option<&mut Tile> {
        self.list.iter_mut().find_map(|l| l.tile_mut(id))
    }

    /// Everything open in any lane.
    pub fn contents(&self) -> impl Iterator<Item = Content> {
        self.all().flat_map(|l| l.contents())
    }

    /// What each lane's focused island shows.
    pub fn contents_in_front(&self) -> Vec<ContentId> {
        let focused = self.all().filter_map(|l| l.focused());
        focused.map(|tile| tile.content().id).collect()
    }

    /// Where something is in the strip.
    pub fn place(&self, content: ContentId) -> Option<Place> {
        self.list.iter().find_map(|l| {
            let (tile, tab) = l.place(content)?;
            Some(Place {
                lane: l.id,
                tile,
                tab,
            })
        })
    }
}
