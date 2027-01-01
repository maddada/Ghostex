//! What happens to whole strips: the sidebar's projects changed, another Space was picked, or the user
//! took islands from one strip to another in the overview.

use ghostex_islands_core::{ContentId, Lane, LaneId, Row};
use gpui::{Context, EventEmitter, SharedString};

use super::stage::IslandsStage;

/// The user took these to the strips they are in now, for the app to do in the sidebar too.
pub(crate) struct TakenAway(pub(super) Vec<ContentId>);

impl EventEmitter<TakenAway> for IslandsStage {}

/// What a strip is called on screen.
pub(super) fn lane_name(lane: &Lane) -> SharedString {
    if lane.name.is_empty() {
        return ghostex_i18n::tr("Pages").to_string().into();
    }
    lane.name.clone().into()
}

impl IslandsStage {
    /// The sidebar's projects changed.
    pub(super) fn follow(&mut self, rows: &[Row], stays: bool, cx: &mut Context<Self>) {
        self.catch_up();
        if self.scene.follow_lanes(rows, stays) {
            self.lanes_changed(cx);
        }
    }

    /// Another Space was picked, and `to` is the strip of it to go to.
    pub(super) fn show_space(&mut self, rows: &[Row], to: Option<LaneId>, cx: &mut Context<Self>) {
        self.catch_up();
        self.scene.show_space(rows, to);
        self.lanes_changed(cx);
    }

    fn lanes_changed(&mut self, cx: &mut Context<Self>) {
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// Tells the app what the user took to other strips.
    pub(super) fn taken_away(&mut self, cx: &mut Context<Self>) {
        let moved = self.scene.take_moved();
        if !moved.is_empty() {
            cx.emit(TakenAway(moved));
            self.lanes_changed(cx);
        }
    }
}
