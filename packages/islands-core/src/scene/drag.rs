//! Dragging islands and tabs, and dragging the gaps between islands.

use super::*;
use crate::layout::{Drop, Room};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragSource {
    /// An island, by its bar.
    Tile(TileId),
    /// One tab out of an island.
    Tab(TileId, usize),
}

pub(crate) struct Drag {
    /// `None` is a session of the sidebar that is not open here yet.
    source: Option<DragSource>,
    /// The one lane a row of the sidebar can land in. Who drags it draws its card.
    only: Option<LaneId>,
    /// What is under the pointer takes the row itself, so it lands nowhere.
    aside: bool,
    /// How far the strip went along when it was lifted, for its way back.
    shift: f32,
    start: Point,
    pos: Point,
    /// The pointer moved far enough to mean it.
    pub(crate) active: bool,
    /// Where it would land.
    pub(crate) drop: Option<(LaneId, Drop)>,
    pub(crate) lift: Spring,
}

/// Where the bar of an island shows one of its tabs, from the island's left edge.
#[derive(Clone, Copy, Debug)]
pub struct TabSpot {
    pub index: usize,
    pub left: f32,
    pub right: f32,
}

/// How low a gap can be dragged: a chat's title, its Inbox's bar and the text field of its box
/// (apps/desktop/src/app/native_chat/low_pane.rs).
const LEAST_HEIGHT: f32 = 176.0;

impl Drag {
    pub(crate) fn lifted_tile(&self) -> Option<TileId> {
        match self.source {
            Some(DragSource::Tile(id)) if self.active => Some(id),
            _ => None,
        }
    }

    /// The island it is, or is a tab of.
    pub(crate) fn tile(&self) -> Option<TileId> {
        self.source.map(|source| {
            let (DragSource::Tile(id) | DragSource::Tab(id, _)) = source;
            id
        })
    }
}

/// Dragging the gap between two columns, or between two islands of a stack.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Resize {
    Columns {
        left: usize,
        right: usize,
        x: f32,
        a: f32,
        b: f32,
        room: f32,
        fits: bool,
        /// Where the strip was, and where it is for the gap to stay under the pointer.
        home: f32,
        cam: f32,
    },
    Stack {
        col: usize,
        above: usize,
        y: f32,
        a: f32,
        b: f32,
        shares: f32,
    },
}

impl Resize {
    /// Where it holds a strip that scrolls.
    pub(crate) fn cam(self) -> Option<f32> {
        match self {
            Resize::Columns {
                fits: false, cam, ..
            } => Some(cam),
            _ => None,
        }
    }
}

const GHOST: Size = Size { w: 268.0, h: 46.0 };
/// How much of the card is left of the pointer.
const CARD_LEFT: f32 = 34.0;
const START_DISTANCE: f32 = 5.0;
/// Let go this near a width Ghostex would pick, an island gets that one.
const NEARLY: f32 = 14.0;

impl Scene {
    /// Call on mouse down over something draggable. Nothing shows until the pointer moves a
    /// little, so a click stays a click.
    pub fn drag_begin(&mut self, source: DragSource, pos: Point) {
        self.pick_up(Some(source), None, pos);
    }

    fn pick_up(&mut self, source: Option<DragSource>, only: Option<LaneId>, pos: Point) {
        let source = source.map(|source| match source {
            DragSource::Tab(id, _) if self.lanes.tile(id).is_some_and(|t| t.tabs.len() == 1) => {
                DragSource::Tile(id)
            }
            s => s,
        });
        self.drag = Some(Drag {
            source,
            only,
            aside: false,
            shift: 0.0,
            start: pos,
            pos,
            active: false,
            drop: None,
            lift: Spring::unit(0.0, FADE),
        });
    }

    /// A session's row of the sidebar is over the stage: `open` is what it is here, if it is open.
    /// It lands in `lane` only, which is its project's, and nowhere while it is `aside`. Returns
    /// whether it would land here.
    pub fn carry(
        &mut self,
        open: Option<ContentId>,
        lane: LaneId,
        pos: Point,
        aside: bool,
    ) -> bool {
        let place = open.and_then(|id| self.lanes.place(id));
        // Something else can open it while it is held: from then on it is what stands here.
        let known = |d: &Drag| d.only.is_some() && (d.source.is_some() || place.is_none());
        if !self.drag.as_ref().is_some_and(known) {
            self.drag_cancel();
            self.finish_pinch();
            self.stop_coasting();
            let source = place.map(|place| DragSource::Tab(place.tile, place.tab));
            self.pick_up(source, Some(lane), pos);
            if let Some(d) = &mut self.drag {
                d.active = true;
                d.lift.to(1.0);
            }
            let lifted = self.drag.as_ref().and_then(|d| d.lifted_tile());
            let shift = self.gap_out_of_sight(lifted);
            self.shift_strip(lane, shift);
            if let Some(d) = &mut self.drag {
                d.shift = shift;
            }
        }
        if let Some(d) = &mut self.drag {
            d.aside = aside;
        }
        self.drag_move(pos);
        self.drag.as_ref().is_some_and(|d| d.drop.is_some())
    }

    /// How much further left the islands in view rest once `lifted` is out of the lane in view, when
    /// it begins left of what is seen. Nobody sees that gap close, so nothing may move for it.
    fn gap_out_of_sight(&self, lifted: Option<TileId>) -> f32 {
        let gap = || {
            let (id, lane) = (lifted?, self.lanes.current()?);
            let strip = self.strips.get(&lane.id)?;
            let col = lane.find(id)?.col;
            if self.in_overview() || strip.layout.rect(id)?.x >= strip.cam.target - 1.0 {
                return None;
            }
            let next = lane.columns[col + 1..]
                .iter()
                .find_map(|c| c.tiles.first())?;
            let rests = lane_layout(lane, self.view.size(), None, lifted);
            Some(rests.rect(next.id)?.x - strip.layout.rect(next.id)?.x)
        };
        gap().unwrap_or(0.0)
    }

    /// Moves a strip and all that is in it alike, so that nothing is seen to move.
    fn shift_strip(&mut self, lane: LaneId, by: f32) {
        let (Some(lane), Some(strip)) = (self.lanes.get_mut(lane), self.strips.get_mut(&lane))
        else {
            return;
        };
        strip.cam.value += by;
        strip.cam.target += by;
        lane.scroll = strip.cam.target;
        for tile in lane.tiles() {
            if let Some(anim) = self.tiles.get_mut(&tile.id) {
                anim.x.value += by;
            }
        }
    }

    /// What the island at `pos` shows, and where that island rests: without the opening for a row
    /// of the sidebar, and without the island of `open`, which the row lifts out.
    pub fn front_at(&self, open: Option<ContentId>, pos: Point) -> Option<(ContentId, Rect)> {
        if self.in_overview() || !self.in_reach(pos) {
            return None;
        }
        let lane = self.lanes.current()?;
        let lifted = open.and_then(|id| self.lanes.place(id)).map(|p| p.tile);
        let lifted = lifted.filter(|id| self.lanes.tile(*id).is_some_and(|t| t.tabs.len() == 1));
        let rests = lane_layout(lane, self.view.size(), None, lifted);
        let map = self.lane_map(lane.id);
        let mut p = map.local(pos);
        let mut shift = 0.0;
        if !self.carrying() {
            shift = self.gap_out_of_sight(lifted);
            p.x += shift;
        }
        let mut tiles = lane.columns.iter().flat_map(|column| &column.tiles);
        tiles.find_map(|tile| {
            let rect = rests.rect(tile.id).filter(|rect| rect.contains(p))?;
            let seen = Rect::new(rect.x - shift, rect.y, rect.w, rect.h);
            Some((tile.tabs.get(tile.active)?.content.id, map.rect(seen)))
        })
    }

    /// Whether what is being dragged is a row of the sidebar.
    pub fn carrying(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.only.is_some())
    }

    /// Let go of the row: `content` lands where it is over. Returns whether it did.
    pub fn carry_end(&mut self, content: Content, pos: Point) -> bool {
        let Some((lane, aside)) = self.drag.as_ref().and_then(|d| Some((d.only?, d.aside))) else {
            return false;
        };
        self.carry(Some(content.id), lane, pos, aside);
        self.drag
            .take()
            .is_some_and(|d| self.let_go(d, Some(content)))
    }

    /// Whether what is being dragged would become a tab of the island it is over.
    pub fn lands_as_tab(&self) -> bool {
        let drop = self.drag.as_ref().and_then(|d| d.drop);
        matches!(drop, Some((_, Drop::Tabs { .. })))
    }

    /// Where the bars show their tabs. Only who draws them knows, so it says so before each move of a
    /// drag and while the strip slides under it.
    pub fn set_tab_spots(&mut self, spots: HashMap<TileId, Vec<TabSpot>>) {
        self.tab_spots = spots;
    }

    /// The island whose bar marks where what is dragged would land among its tabs, and the tab it
    /// would land before. Nothing is marked where letting go leaves the tabs as they are.
    pub fn tab_mark(&self) -> Option<(TileId, usize)> {
        let d = self.drag.as_ref().filter(|d| d.active)?;
        let Some((_, Drop::Tabs { tile, index })) = d.drop else {
            return None;
        };
        let index = index?;
        let stays = matches!(d.source, Some(DragSource::Tab(own, at))
            if own == tile && (at..=at + 1).contains(&index));
        (!stays).then_some((tile, index))
    }

    /// CDXC:Islands 2026-12-28 DECISION:
    /// A user could not put a pane's tabs in another order, and the user picked the fix: a tab lands where it is let go, in its own pane and in another one, with the usual mark of where. Until then its own pane refused it, and another one always put it last.
    ///
    /// The tab of `tile` that something let go of at `x` in its bar lands before. `None` beside the
    /// tabs of an island it is not from.
    fn spot_at(&self, tile: &Tile, x: f32, own: bool) -> Option<usize> {
        /// The bar's edge before its first tab.
        const NEAR: f32 = 12.0;
        let spots = self.tab_spots.get(&tile.id)?;
        let (first, last) = (spots.first()?, spots.last()?);
        if x > last.right {
            return own.then_some(tile.tabs.len());
        }
        if x < first.left - NEAR && !own {
            return None;
        }
        let before = |spot: &&TabSpot| x <= (spot.left + spot.right) / 2.0;
        let next = spots.iter().find(before).map(|spot| spot.index);
        Some(next.unwrap_or(last.index + 1).min(tile.tabs.len()))
    }

    /// Whether something is being dragged right now (and a mouse up should not count as a click).
    pub fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.active)
    }

    pub fn drag_move(&mut self, pos: Point) {
        let Some(d) = &mut self.drag else { return };
        d.pos = pos;
        if !d.active {
            if (pos.x - d.start.x).hypot(pos.y - d.start.y) < START_DISTANCE {
                return;
            }
            d.active = true;
            d.lift.to(1.0);
        }
        let drop = self.drop_at(pos);
        if let Some(d) = &mut self.drag {
            d.drop = drop;
        }
        self.relayout(true);
    }

    pub fn drag_cancel(&mut self) {
        if let Some(d) = self.drag.take().filter(|d| d.active) {
            self.put_back(&d);
            self.relayout(true);
        }
    }

    /// How the island being dragged looks: it shrinks and fades into the card under the pointer.
    pub(crate) fn lifted_look(&self, id: TileId, rect: Rect) -> Option<(Rect, f32)> {
        let d = self.drag.as_ref().filter(|d| d.lifted_tile() == Some(id))?;
        Some(look_of(d, rect))
    }

    /// Where the dragged island is seen now, to start its way home or to its new place.
    fn lifted_rect(&self, d: &Drag) -> Option<Rect> {
        let id = d.lifted_tile()?;
        let lane = self.lanes.lane_of(id)?.id;
        let room = OVERVIEW_GAP * self.zoomed();
        let rect = self.tiles.get(&id)?.spread(room);
        Some(look_of(d, self.lane_map(lane).rect(rect)).0)
    }

    /// Let go where nothing lands: the island flies home from under the pointer.
    fn put_back(&mut self, d: &Drag) {
        if let Some(lane) = d.only {
            self.shift_strip(lane, -d.shift);
        }
        if let Some(id) = d.lifted_tile()
            && let Some(rect) = self.lifted_rect(d)
            && let Some(lane) = self.lanes.lane_of(id).map(|l| l.id)
        {
            self.grow_from(id, lane, rect);
        }
    }

    /// Starts an island's way to its place in a lane at a rect of the stage.
    pub(crate) fn grow_from(&mut self, id: TileId, lane: LaneId, from: Rect) {
        let map = self.lane_map(lane);
        let at = map.local(pt(from.x, from.y));
        let rect = Rect::new(at.x, at.y, from.w / map.scale, from.h / map.scale);
        let mut a = TileAnim::at(rect, 0.6);
        a.opacity.to(1.0);
        self.tiles.insert(id, a);
    }

    /// Returns whether this was a drag; when not, treat the mouse up as a click.
    pub fn drag_end(&mut self, pos: Point) -> bool {
        self.drag_move(pos);
        let Some(d) = self.drag.take() else {
            return false;
        };
        if !d.active {
            return false;
        }
        self.let_go(d, None);
        true
    }

    /// Returns whether it landed. `new` is what it is when it was not open.
    fn let_go(&mut self, d: Drag, new: Option<Content>) -> bool {
        let from = self.lifted_rect(&d).unwrap_or(ghost_rect(&d));
        let lands = d.drop.is_some();
        match (d.drop, d.source, new) {
            (Some((to, drop)), Some(source), _) => self.land(source, to, drop, from),
            (Some((to, drop)), None, Some(new)) => {
                self.set_down(Tile::new(&[new], 0, 1.0), None, to, drop, from);
            }
            _ => self.put_back(&d),
        }
        self.relayout(true);
        lands
    }

    pub(crate) fn ghost(&self, d: &Drag) -> Option<GhostFrame> {
        let (content, more) = match d.source.filter(|_| d.only.is_none())? {
            DragSource::Tile(id) => {
                let tile = self.lanes.tile(id)?;
                (tile.content(), tile.tabs.len() - 1)
            }
            DragSource::Tab(id, i) => (self.lanes.tile(id)?.tabs.get(i)?.content, 0),
        };
        Some(GhostFrame {
            rect: ghost_rect(d),
            content,
            more,
            lands: d.drop.is_some(),
            lift: d.lift.value.clamp(0.0, 1.0),
        })
    }

    /// Whether something dragged here can land. Over the sidebar and outside the window it lands
    /// nowhere, so letting go there puts it back. The islands' bars are at the window's top, so a
    /// pointer that only slips out past an edge still counts.
    pub fn in_reach(&self, pos: Point) -> bool {
        const SLIP: f32 = HEADER_H;
        pos.x >= self.view.x - 4.0
            && pos.x <= self.stage.w + SLIP
            && (-SLIP..=self.stage.h + SLIP).contains(&pos.y)
    }

    /// CDXC:Islands 2026-12-28 DECISION:
    /// At the right side of an island the others make room as soon as the card touches the edge, not when the pointer gets there: the card hangs to the right of the pointer, so it was over the edge 0.18 s earlier. The user chose this on a page with both shown, knowing that the middle, where a drop makes a tab, gets narrower for it. The bars were not on that page, so there the pointer still decides.
    fn drop_at(&self, pos: Point) -> Option<(LaneId, Drop)> {
        if !self.in_reach(pos) || self.drag.as_ref().is_some_and(|d| d.aside) {
            return None;
        }
        let over = self.in_overview();
        let only = self.drag.as_ref().and_then(|d| d.only);
        let l = if over {
            // The lane under the pointer; its name counts as part of it.
            self.lanes.get(self.lane_at(pos)?)?
        } else {
            // Beside an ungrouped chat there are only the pages opened from it.
            let own = self.drag.as_ref().and_then(Drag::tile);
            let own = |l: &Lane| only == Some(l.id) || own.is_some_and(|id| l.tile(id).is_some());
            self.lanes.current().filter(|l| !l.ungrouped || own(l))?
        };
        if only.is_some_and(|only| only != l.id) {
            return None;
        }
        let at = |drop| Some((l.id, drop));
        let skip = self.drag.as_ref().and_then(|d| d.lifted_tile());
        // Hit testing uses the row without the opening, so the opening never moves things from
        // under the pointer and back.
        let base = lane_layout(l, self.view.size(), None, skip);
        let p = self.lane_map(l.id).local(pos);
        let own_tab = match self.drag.as_ref().and_then(|d| d.source) {
            Some(DragSource::Tab(id, _)) => Some(id),
            _ => None,
        };
        // The sidebar draws the card of its own rows, and in the overview islands are small.
        let by_card = !over && !self.carrying();
        let apart = if over { OVERVIEW_GAP } else { 0.0 };
        let columns: Vec<(usize, f32, f32)> = base
            .columns
            .iter()
            .enumerate()
            .map(|(n, c)| (c.0, c.1 + n as f32 * apart, c.2))
            .collect();
        let Some(&(last, lx, lw)) = columns.last() else {
            return at(Drop::Column { index: 0 });
        };
        if p.x >= lx + lw {
            return at(Drop::Column { index: last + 1 });
        }
        for &(index, x, w) in &columns {
            if p.x < x {
                return at(Drop::Column { index });
            }
            if p.x > x + w {
                continue;
            }
            let rel = (p.x - x) / w;
            let side = (110.0 / w).min(0.24);
            // The topmost bar goes on above its island: in a maximized window that is the screen's edge.
            let in_bar = |r: Rect| p.y < r.y + self.header && (p.y >= r.y || r.y < 1.0);
            let tiles = &l.columns[index].tiles;
            // The bar a tab is from only changes their order, all along it, so that never makes a pane
            // by accident. On another island's tabs it lands where it is let go, up to the first one,
            // which is in the island's corner.
            let barred = |t: &&Tile| base.rect(t.id).is_some_and(in_bar);
            if let Some(t) = tiles.iter().find(barred).filter(|_| !over) {
                let own = own_tab == Some(t.id);
                if let Some(index) = self.spot_at(t, p.x - x, own) {
                    let index = Some(index);
                    return at(Drop::Tabs { tile: t.id, index });
                }
            }
            // Beside its tabs a bar takes them for as much of its width as before.
            let on_bar = tiles.iter().filter_map(|t| base.rect(t.id)).any(in_bar);
            let right = match by_card && !on_bar {
                true => ((GHOST.w - CARD_LEFT) / w).min(0.4),
                false => side,
            };
            if rel < side {
                return at(Drop::Column { index });
            }
            if rel > 1.0 - right {
                return at(Drop::Column { index: index + 1 });
            }
            for (i, t) in tiles.iter().enumerate() {
                let Some(r) = base.rect(t.id) else { continue };
                if p.y >= r.bottom() && i + 1 < tiles.len() {
                    continue;
                }
                let y = ((p.y - r.y) / r.h).clamp(0.0, 1.0);
                let barred = p.y - r.y < self.header;
                if barred || (0.32..0.68).contains(&y) {
                    let marks = barred && !over && self.tab_spots.contains_key(&t.id);
                    let index = marks.then_some(t.tabs.len());
                    return (own_tab != Some(t.id))
                        .then_some(Drop::Tabs { tile: t.id, index })
                        .and_then(at);
                }
                return at(Drop::Stack {
                    col: index,
                    index: if y < 0.5 { i } else { i + 1 },
                });
            }
        }
        None
    }

    fn land(&mut self, source: DragSource, to: LaneId, drop: Drop, from_rect: Rect) {
        let (DragSource::Tile(was) | DragSource::Tab(was, _)) = source;
        if let (DragSource::Tab(_, from), Drop::Tabs { tile, index }) = (source, drop)
            && tile == was
        {
            if let (Some(t), Some(index)) = (self.lanes.tile_mut(tile), index) {
                t.reorder(from, index);
                self.focus_tile(tile);
            }
            return;
        }
        let home = self.lanes.lane_of(was).map(|l| l.id);
        let away = home.is_some_and(|home| home != to);
        if away {
            self.note_left(&self.contents_of(source));
        }
        // Take it from where it is; its column stays, empty, so indices still mean the same.
        let Some((tile, from)) = self.take(source) else {
            return;
        };
        if away {
            self.moved.extend(tile.tabs.iter().map(|t| t.content.id));
            if let Some(home) = home.and_then(|home| self.lanes.get_mut(home)) {
                home.keep_if_empty();
            }
        }
        let from = from.filter(|f| f.0 == to).map(|f| f.1);
        self.set_down(tile, from, to, drop, from_rect);
    }

    /// `from` is where the island was in this lane.
    fn set_down(
        &mut self,
        tile: Tile,
        from: Option<Focus>,
        to: LaneId,
        drop: Drop,
        from_rect: Rect,
    ) {
        let id = tile.id;
        let Some(lane) = self.lanes.get_mut(to) else {
            return;
        };
        match drop {
            Drop::Column { index } => {
                let column = Column::new(vec![Tile { share: 1.0, ..tile }], Width::Auto);
                let index = index.min(lane.columns.len());
                lane.columns.insert(index, column);
            }
            Drop::Stack { col, index } => {
                let shift = from.is_some_and(|f| f.col == col && f.tile < index) as usize;
                let tiles = &mut lane.columns[col].tiles;
                let mean = if tiles.is_empty() {
                    1.0
                } else {
                    tiles.iter().map(|t| t.share).sum::<f32>() / tiles.len() as f32
                };
                let index = (index - shift).min(tiles.len());
                tiles.insert(
                    index,
                    Tile {
                        share: mean,
                        ..tile
                    },
                );
            }
            Drop::Tabs { tile: into, index } => {
                if let Some(t) = lane.tile_mut(into) {
                    let at = index.unwrap_or(t.tabs.len()).min(t.tabs.len());
                    t.active = at + tile.active;
                    t.tabs.splice(at..at, tile.tabs);
                }
            }
        }
        self.tidy();
        let focus_on = match drop {
            Drop::Tabs { tile, .. } => tile,
            _ => id,
        };
        self.focus_tile(focus_on);
        if !matches!(drop, Drop::Tabs { .. }) {
            self.grow_from(id, to, from_rect);
        }
    }

    /// Takes an island, or one tab out of it as an island of its own, out of its lane. Also says
    /// where the whole island was; the column it leaves stays, empty, until `tidy`.
    pub(crate) fn take(&mut self, source: DragSource) -> Option<(Tile, Option<(LaneId, Focus)>)> {
        let (DragSource::Tile(id) | DragSource::Tab(id, _)) = source;
        let at = self.lanes.lane_of(id)?.id;
        let lane = self.lanes.get_mut(at)?;
        let f = lane.find(id)?;
        let tiles = &mut lane.columns[f.col].tiles;
        let index = match source {
            DragSource::Tab(_, index) if tiles[f.tile].tabs.len() > 1 => index,
            _ => return Some((tiles.remove(f.tile), Some((at, f)))),
        };
        let tile = &mut tiles[f.tile];
        if index >= tile.tabs.len() {
            return None;
        }
        let tab = tile.remove(index);
        Some((Tile::of(vec![tab], 0, 1.0), None))
    }

    /// Near the strip's left and right edge a drag slides the strip along.
    pub(crate) fn autoscroll(&mut self, dt: f32) -> bool {
        let Some(pos) = self
            .drag
            .as_ref()
            .filter(|d| d.active && !d.aside)
            .map(|d| d.pos)
        else {
            return false;
        };
        // Among the tabs of its own island it is on its way nowhere else.
        let sorts = |d: &Drag| matches!(d.drop, Some((_, Drop::Tabs { tile, .. })) if d.tile() == Some(tile));
        if self.drag.as_ref().is_some_and(sorts) {
            return false;
        }
        let view = self.view;
        let Some(lane) = self.lanes.current().map(|l| l.id) else {
            return false;
        };
        let max = self.layout_of(lane).map_or(0.0, |l| l.max_cam);
        if self.in_overview() || max == 0.0 || !self.in_reach(pos) {
            return false;
        }
        let edge = 64.0;
        let push = if pos.x < view.x + edge {
            -(view.x + edge - pos.x) / edge
        } else if pos.x > view.right() - edge {
            (pos.x - view.right() + edge) / edge
        } else {
            return false;
        };
        let Some(cam) = self.strips.get_mut(&lane).map(|s| &mut s.cam) else {
            return false;
        };
        if !(0.0..=max).contains(&cam.value) {
            // Still on its way back into a strip that just got shorter.
            return false;
        }
        let next = (cam.value + push.clamp(-1.0, 1.0) * 1100.0 * dt).clamp(0.0, max);
        if next == cam.value {
            return false;
        }
        cam.snap(next);
        let drop = self.drop_at(pos);
        if let Some(d) = &mut self.drag {
            d.drop = drop;
        }
        self.relayout(true);
        true
    }

    pub fn resizing(&self) -> bool {
        self.resize.is_some()
    }

    pub fn resize_begin(&mut self, edge: Edge, pos: Point) {
        self.resized = false;
        self.gap_blurred = false;
        let Some(lane) = self.lanes.current() else {
            return;
        };
        let Some(layout) = self.layout_of(lane.id) else {
            return;
        };
        let cam = self.strips.get(&lane.id).map_or(0.0, |s| s.cam.target);
        let before = lane
            .columns
            .iter()
            .flat_map(|c| c.tiles.iter().map(|t| (t.id, c.width, t.share)))
            .collect();
        self.resize = match edge {
            Edge::Columns { left, right } => {
                let width = |i| layout.columns.iter().find(|c| c.0 == i).map(|c| c.2);
                let (Some(a), Some(b)) = (width(left), width(right)) else {
                    return;
                };
                let room = self.view.w - GAP * (layout.columns.len() as f32 - 1.0);
                Some(Resize::Columns {
                    left,
                    right,
                    x: pos.x,
                    a,
                    b,
                    room,
                    fits: layout.fits,
                    home: cam,
                    cam,
                })
            }
            Edge::Stack { col, above } => {
                let tiles = &lane.columns[col].tiles;
                let h = |i: usize| tiles.get(i).and_then(|t| layout.rect(t.id)).map(|r| r.h);
                let (Some(a), Some(b)) = (h(above), h(above + 1)) else {
                    return;
                };
                let shares = tiles[above].share + tiles[above + 1].share;
                Some(Resize::Stack {
                    col,
                    above,
                    y: pos.y,
                    a,
                    b,
                    shares,
                })
            }
        };
        self.resize_before = before;
    }

    /// CDXC:Islands 2026-12-24 DECISION:
    /// The user, on a lane that scrolls: "when i grab between that chat and the one on the left and drag then it's not resizing the one i'm focused on to make it bigger, it's jst making the one on the left smaller". So the two islands beside a gap trade width whether or not the lane scrolls and whichever has the focus.
    pub fn resize_move(&mut self, pos: Point) {
        let limits = Room::of(self.view.w);
        let Some(r) = self.resize else { return };
        let by = match r {
            Resize::Columns { x, .. } => pos.x - x,
            Resize::Stack { y, .. } => pos.y - y,
        };
        self.resized |= by.abs() > 2.0;
        if !self.resized {
            return;
        }
        let Some(lane) = self.lanes.current_mut() else {
            return;
        };
        let columns = &mut lane.columns;
        let there = match r {
            Resize::Columns { left, right, .. } => left.max(right) < columns.len(),
            Resize::Stack { col, above, .. } => columns
                .get(col)
                .is_some_and(|column| above + 1 < column.tiles.len()),
        };
        if !there {
            return;
        }
        // Columns that fill the view exactly share it (`lane_layout`). They keep what they got, or
        // these two would change what the others get.
        if let Resize::Columns { room, fits, .. } = r
            && let Some(strip) = self.strips.get(&lane.id)
            && strip.layout.total <= self.view.w + 0.5
        {
            for &(index, _, width) in &strip.layout.columns {
                let share = if fits {
                    width / room
                } else {
                    limits.share(width)
                };
                columns[index].width = Width::Dragged(share);
            }
        }
        match r {
            Resize::Columns {
                left,
                right,
                a,
                b,
                room,
                fits,
                home,
                ..
            } => {
                if fits {
                    let least = 300.0_f32.min((a + b) * 0.4);
                    let na = (a + by).clamp(least, a + b - least);
                    columns[left].width = Width::Dragged(na / room);
                    columns[right].width = Width::Dragged((a + b - na) / room);
                } else {
                    // One that is as narrow or as wide as it gets stays so while the other goes on,
                    // and the strip slides along with the gap.
                    let (a_min, a_max) = (limits.least.min(a), limits.most.max(a));
                    let (b_min, b_max) = (limits.least.min(b), limits.most.max(b));
                    let by = by.clamp(-(a - a_min).max(b_max - b), (a_max - a).max(b - b_min));
                    let na = (a + by).clamp(a_min, a_max);
                    let nb = (b - by).clamp(b_min, b_max);
                    columns[left].width = Width::Dragged(limits.share(na));
                    columns[right].width = Width::Dragged(limits.share(nb));
                    if let Some(Resize::Columns { cam, .. }) = &mut self.resize {
                        *cam = home + na - a - by;
                    }
                }
            }
            Resize::Stack {
                col,
                above,
                a,
                b,
                shares,
                ..
            } => {
                let least = LEAST_HEIGHT.min((a + b) * 0.4);
                let na = (a + by).clamp(least, a + b - least);
                let tiles = &mut columns[col].tiles;
                tiles[above].share = shares * na / (a + b);
                tiles[above + 1].share = shares * (1.0 - na / (a + b));
            }
        }
        self.relayout(false);
    }

    /// Letting go of a gap. One that never moved was a click on the ground.
    pub fn resize_end(&mut self) {
        let Some(resize) = self.resize.take() else {
            return;
        };
        if !self.resized {
            self.gap_blurred = self.focused().is_some();
            self.blur();
            return;
        }
        if let Resize::Columns {
            left,
            right,
            fits: false,
            ..
        } = resize
        {
            self.settle_gap(left, right);
        }
        self.relayout(true);
    }

    /// Ends a gap drag whose pointer is no longer holding it because something opened: a moved
    /// gap settles where it is, one that never moved is dropped without blurring, so the opener
    /// decides where the focus goes.
    pub(crate) fn resize_drop(&mut self) {
        if self.resized {
            self.resize_end();
        } else {
            self.resize = None;
        }
    }

    /// The last bit of a gap's way in a lane that scrolls, where it was let go.
    fn settle_gap(&mut self, left: usize, right: usize) {
        let limits = Room::of(self.view.w);
        let Some(lane) = self.lanes.current_mut() else {
            return;
        };
        let Some(layout) = self.strips.get(&lane.id).map(|s| &s.layout) else {
            return;
        };
        let at = |i| layout.columns.iter().find(|c| c.0 == i);
        let (Some(&(_, xa, a)), Some(&(_, _, b))) = (at(left), at(right)) else {
            return;
        };
        let fine = |w: f32| w >= limits.least - 0.1 && w <= limits.most + 0.1;
        let steps = [limits.to_step(a), -limits.to_step(b)];
        let near = |d: &f32| d.abs() < NEARLY && fine(a + d) && fine(b - d);
        let by = steps.into_iter().find(near).unwrap_or(0.0);
        let (was, mut a, mut b) = (a + b, a + by, b - by);
        // At one of the lane's ends the strip can't move on, so there these two make room for a
        // slice of the next island, or leave none of it in view.
        for &(index, x, w) in &layout.columns {
            let longer = a + b - was;
            let shows = match index {
                _ if index == left => xa + a - layout.max_cam - longer,
                _ if index == right => self.view.w - xa - a - GAP,
                _ if index < left => x + w - layout.max_cam - longer,
                _ => self.view.w - x - longer,
            };
            if !(-GAP + 0.1..PEEK - 0.1).contains(&shows) {
                continue;
            }
            let (come, go) = (PEEK - shows, shows + GAP);
            let options = match index {
                _ if index == left => [(come, -come), (-go, go)],
                _ if index == right => [(-come, come), (go, -go)],
                _ if index < left => [(-come, 0.0), (go, 0.0)],
                _ => [(0.0, -come), (0.0, go)],
            };
            if let Some((da, db)) = options
                .into_iter()
                .find(|(da, db)| fine(a + da) && fine(b + db))
            {
                (a, b) = (a + da, b + db);
            }
        }
        lane.columns[left].width = Width::Dragged(limits.share(a));
        lane.columns[right].width = Width::Dragged(limits.share(b));
    }

    /// Everything back to the widths and heights from before the gap was taken. Returns whether it
    /// had moved.
    pub fn resize_cancel(&mut self) -> bool {
        let Some(resize) = self.resize.take().filter(|_| self.resized) else {
            return false;
        };
        if let Resize::Columns { home, .. } = resize
            && let Some(lane) = self.lanes.current()
            && let Some(strip) = self.strips.get_mut(&lane.id)
        {
            strip.cam.target = home;
        }
        for (id, width, share) in std::mem::take(&mut self.resize_before) {
            if let Some(lane) = self.lanes.current_mut()
                && let Some(at) = lane.find(id)
            {
                let column = &mut lane.columns[at.col];
                column.width = width;
                column.tiles[at.tile].share = share;
            }
        }
        self.relayout(true);
        true
    }

    /// Double click on a gap: back to the widths Ghostex picks.
    ///
    /// CDXC:Islands 2026-12-24 DECISION:
    /// The user agreed ("Do it") that double-clicking a gap keeps the focus where it was. Its first click is one on the ground, which takes the focus, so the second gives it back.
    pub fn resize_reset(&mut self, edge: Edge) {
        self.resize = None;
        if std::mem::take(&mut self.gap_blurred) {
            self.unblur();
        }
        let Some(lane) = self.lanes.current_mut() else {
            return;
        };
        let columns = &mut lane.columns;
        match edge {
            Edge::Columns { left, right } => {
                for i in [left, right] {
                    if let Some(c) = columns.get_mut(i) {
                        c.width = Width::Auto;
                    }
                }
            }
            Edge::Stack { col, .. } => {
                if let Some(c) = columns.get_mut(col) {
                    c.tiles.iter_mut().for_each(|t| t.share = 1.0);
                }
            }
        }
        self.relayout(true);
    }
}

/// Just under the pointer, so what is dropped on stays in sight.
fn ghost_rect(d: &Drag) -> Rect {
    Rect::new(d.pos.x - CARD_LEFT, d.pos.y + 10.0, GHOST.w, GHOST.h)
}

fn look_of(d: &Drag, rect: Rect) -> (Rect, f32) {
    let (g, t) = (ghost_rect(d), d.lift.value.clamp(0.0, 1.0));
    let r = Rect::new(
        lerp(rect.x, g.x, t),
        lerp(rect.y, g.y, t),
        lerp(rect.w, g.w, t),
        lerp(rect.h, g.h, t),
    );
    (r, 1.0 - t)
}
