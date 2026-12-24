//! What one frame looks like.

use super::*;

/// One island on screen.
#[derive(Clone, Debug)]
pub struct IslandFrame {
    pub tile: TileId,
    pub lane: LaneId,
    /// The whole island.
    pub rect: Rect,
    /// What to draw of it: `rect`, less what slid out at the left. Draw the island's surface,
    /// border and round corners on this, and its content at `rect`'s position clipped to this, so
    /// a slice at the left edge is still a round island.
    pub visible: Rect,
    /// Lay the content out at this size, centred in `rect` for a chat and at its top left corner
    /// otherwise, and draw it at `scale`.
    pub content: Size,
    /// 1 at rest, less when zoomed out.
    pub scale: f32,
    pub opacity: f32,
    /// 0 to 1, animated: how much of the focus look it has.
    pub focus: f32,
    /// 0 to 1: how much a slice of an off screen island is dimmed.
    pub dim: f32,
    /// Fully in view once settled. A click on an island that is not only slides it into view.
    pub whole: bool,
    /// A closed island fading out. Its tabs come from `Frame::closed`; it takes no input.
    pub closing: bool,
}

/// The card under the pointer while an island or a tab is dragged.
#[derive(Clone, Copy, Debug)]
pub struct GhostFrame {
    pub rect: Rect,
    pub content: Content,
    /// Other tabs that come along.
    pub more: usize,
    /// It would land somewhere if let go now.
    pub lands: bool,
    pub lift: f32,
}

/// One lane on screen.
#[derive(Clone, Copy, Debug)]
pub struct RowFrame {
    pub lane: LaneId,
    /// All of its strip, as wide as its islands.
    pub rect: Rect,
    /// The band above it when zoomed out: a lane's name, or over the first ungrouped chat what
    /// those are.
    pub label: Option<Rect>,
    pub ungrouped: bool,
    /// It is the one in view, or the one zooming in goes to.
    pub active: bool,
    /// Nothing is open in it.
    pub empty: bool,
}

/// What a dragged thing would make if let go now, other than a place in a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Making {
    /// A lane of the user's with it in it.
    Lane,
    /// Ungrouped chats.
    Ungrouped,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// 0 is one lane, 1 all of them.
    pub overview: f32,
    /// The lanes on screen, top to bottom.
    pub rows: Vec<RowFrame>,
    /// Where the button for one more lane goes, when zoomed out.
    pub new_lane: Option<Rect>,
    /// The lane that just came into view, and the opacity of its name.
    pub arrived: Option<(LaneId, f32)>,

    /// Back to front.
    pub islands: Vec<IslandFrame>,
    pub closed: Vec<Tile>,
    /// The opening for the dragged thing, and its opacity.
    pub slot: Option<(Rect, f32)>,
    /// The island a dragged thing would join as a tab.
    pub merge: Option<Rect>,
    pub ghost: Option<GhostFrame>,
    pub making: Option<Making>,
}

impl Scene {
    pub(crate) fn layout_of(&self, lane: LaneId) -> Option<&LaneLayout> {
        self.strips.get(&lane).map(|s| &s.layout)
    }

    pub fn frame(&self) -> Frame {
        let z = self.zoomed();
        let mut out = Frame {
            overview: z,
            ..Default::default()
        };
        let lifted = self.drag.as_ref().and_then(|d| d.lifted_tile());
        let made = self.lanes.made();
        for (l, lane) in self.lanes.list().iter().enumerate() {
            let Some(strip) = self.strips.get(&lane.id) else {
                continue;
            };
            let map = self.lane_map(lane.id);
            let total = lerp(strip.layout.total, strip.layout.spread_total(), z);
            let rect = map.rect(Rect::new(0.0, 0.0, total, self.view.h));
            // Only what is on the stage is worth anything.
            let gone = rect.bottom() <= 0.0 || rect.y - OVERVIEW_LABEL * z >= self.stage.h;
            if gone || self.left_out(l, lane.id) {
                continue;
            }
            let active = l == self.lanes.at();
            out.rows.push(RowFrame {
                lane: lane.id,
                rect,
                label: (l <= made).then(|| {
                    Rect::new(
                        rect.x,
                        rect.y - OVERVIEW_LABEL,
                        rect.w.min(self.view.w - OVERVIEW_PAD * 2.0),
                        OVERVIEW_LABEL,
                    )
                }),
                ungrouped: lane.ungrouped,
                active,
                empty: lane.columns.is_empty(),
            });
            for (col, column) in lane.columns.iter().enumerate() {
                let whole =
                    z < 0.5 && active && strip.layout.whole(col, strip.cam.target, self.view.w);
                for tile in &column.tiles {
                    let Some(anim) = self.tiles.get(&tile.id) else {
                        continue;
                    };
                    let mut rect = map.rect(anim.spread(OVERVIEW_GAP * z));
                    let mut opacity = anim.opacity.value;
                    if let Some((r, o)) = self.lifted_look(tile.id, rect) {
                        (rect, opacity) = (r, o);
                    }
                    if opacity <= 0.0 {
                        continue;
                    }
                    if let Some(f) = self.island(tile.id, lane.id, anim, rect, map.scale, whole) {
                        out.islands.push(IslandFrame {
                            opacity: opacity.clamp(0.0, 1.0),
                            ..f
                        });
                    }
                }
            }
            if let Some(mut slot) = strip.layout.slot {
                slot.x += strip.layout.nth(slot.x) as f32 * OVERVIEW_GAP * z;
                let lift = self.drag.as_ref().map_or(0.0, |d| d.lift.value);
                out.slot = Some((map.rect(slot), lift.clamp(0.0, 1.0)));
            }
        }
        for c in &self.closing {
            let map = if self.lanes.get(c.lane).is_some() {
                self.lane_map(c.lane)
            } else {
                c.map
            };
            let rect = map.rect(c.anim.spread(OVERVIEW_GAP * z));
            if let Some(f) = self.island(c.tile.id, c.lane, &c.anim, rect, map.scale, true) {
                out.islands.push(IslandFrame { closing: true, ..f });
                out.closed.push(c.tile.clone());
            }
        }
        if z > 0.0 {
            out.new_lane = Some(self.new_lane_button());
        }
        out.arrived = self
            .arrived
            .as_ref()
            .map(|a| (a.lane, a.opacity.value.clamp(0.0, 1.0) * (1.0 - z)))
            .filter(|a| a.1 > 0.0);
        // The focused island is drawn last, so its border is never under a neighbour's; one that
        // was picked up is drawn first, so the others close ranks over it.
        let order = |i: &IslandFrame| match self.tiles.get(&i.tile) {
            _ if lifted == Some(i.tile) => -1.0,
            Some(anim) => anim.focus.target,
            None => 0.0,
        };
        out.islands.sort_by(|a, b| order(a).total_cmp(&order(b)));
        if let Some(drag) = self.drag.as_ref().filter(|d| d.active) {
            out.ghost = self.ghost(drag);
            match drag.drop {
                Some(DropAt::Lane(_, crate::layout::Drop::Tabs { tile })) => {
                    let into = out.islands.iter().find(|i| i.tile == tile);
                    out.merge = into.map(|i| i.visible);
                }
                Some(DropAt::NewLane) => out.making = Some(Making::Lane),
                Some(DropAt::Ungrouped) => out.making = Some(Making::Ungrouped),
                _ => {}
            }
        }
        out
    }

    fn island(
        &self,
        tile: TileId,
        lane: LaneId,
        anim: &TileAnim,
        rect: Rect,
        scale: f32,
        whole: bool,
    ) -> Option<IslandFrame> {
        let stage = Rect::new(0.0, 0.0, self.stage.w, self.stage.h);
        if !rect.intersects(&stage) || rect.right() <= self.view.x + 1.0 {
            return None;
        }
        let left = rect.x.max(self.view.x);
        let shown = (rect.right().min(self.stage.w) - left) / rect.w.max(1.0);
        Some(IslandFrame {
            tile,
            lane,
            rect,
            visible: Rect::new(left, rect.y, rect.right() - left, rect.h),
            content: anim.held,
            scale,
            opacity: anim.opacity.value.clamp(0.0, 1.0),
            focus: anim.focus.value.clamp(0.0, 1.0),
            dim: (1.0 - smoothstep(0.12, 0.96, shown)) * (1.0 - self.zoomed()),
            whole,
            closing: false,
        })
    }
}
