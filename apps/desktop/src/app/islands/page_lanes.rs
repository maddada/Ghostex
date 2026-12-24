//! Which lane a page is in. The sidebar's lanes know nothing of pages, so a page is where it was
//! opened, and goes along when that chat or terminal gets into another lane: dragged there in the
//! sidebar or in the strip, or because its lane was merged into another. The strip never has a lane
//! by name that the sidebar doesn't list because pages are left in it.

use ghostex_islands_core::{ContentId, Lane, Lanes, Row};
use gpui::App;

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Adds the pages to the lanes the open sessions are in, and the lanes that hold only pages.
    pub(super) fn put_pages_in_rows(&self, rows: &mut Vec<Row>, strip: &Lanes) {
        for lane in strip.all() {
            self.put_pages_of_lane(lane, rows);
        }
    }

    fn put_pages_of_lane(&self, lane: &Lane, rows: &mut Vec<Row>) {
        let contents = &self.islands.contents;
        let row_of = |id: ContentId| rows.iter().position(|row| row.contents.contains(&id));
        let mut along = Vec::new();
        let mut left = Vec::new();
        let mut stays = false;
        for id in lane.contents().map(|content| content.id) {
            if contents.page(id).is_none() && contents.view(id).is_none() {
                // Nobody can say yet where this session goes, so its lane stays as it is.
                stays |= row_of(id).is_none();
                continue;
            }
            let with = contents.goes_with(id);
            match with.and_then(|with| Some((row_of(with)?, with))) {
                Some((row, with)) => along.push((row, id, with)),
                None => left.push(id),
            }
        }
        stays |= rows.iter().any(|row| row.lane == lane.id);
        for (row, id, with) in along {
            rows[row].contents.push(id);
            rows[row].along.push((id, with));
        }
        if left.is_empty() || stays {
            return;
        }
        // Its chats went to the lane it was merged into. One that was deleted, or whose project or
        // computer is away, leaves its pages ungrouped until it is back.
        let flow = self.islands.lanes.flow(lane.id);
        let now = flow.and_then(|flow| self.gx_store_flow_lane_now(flow));
        let now = now.and_then(|flow| self.islands.lanes.lane(&flow));
        match rows.iter_mut().find(|row| Some(row.lane) == now) {
            Some(row) => row.contents.extend(left),
            None => rows.push(Row {
                contents: left,
                ..Row::new(lane.id, true)
            }),
        }
    }

    /// The user took these to other lanes in the strip. A page that is no longer with its chat was
    /// put where it is on purpose, and stays there from now on.
    pub(super) fn pages_were_moved(&mut self, moved: &[ContentId], cx: &App) {
        let Some(stage) = self.islands.stage.clone() else {
            return;
        };
        let lanes = &stage.read(cx).scene.lanes;
        let lane = |id: ContentId| lanes.place(id).map(|place| place.lane);
        for id in moved {
            let with = self.islands.contents.goes_with(*id);
            if with.is_some_and(|with| lane(with) != lane(*id)) {
                self.islands.contents.let_go(*id);
            }
        }
    }
}
