//! What the user does to whole lanes in the strip: making, naming and deleting them, and taking
//! islands from one to another. All of it starts in the overview or in an island's right-click menu
//! (`menu`); the app does it to the sidebar's lanes (`flow`).

use std::collections::HashSet;

use ghostex_islands_core::{ContentId, Destination, DragSource, Lane, LaneId, Row, Tile};
use gpui::{AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};

use super::stage::{IslandsStage, KeyboardLeft};

/// What the user did to lanes here, for the app to do to the sidebar's.
pub(crate) enum LaneAsked {
    New(LaneId, String),
    Rename(LaneId, String),
    Delete(LaneId),
    /// It was gone into and has nothing open.
    Open(LaneId),
    /// These were taken to the lanes they are in now.
    Moved(Vec<ContentId>),
}

impl EventEmitter<LaneAsked> for IslandsStage {}

/// What the strip knows of the sidebar's lanes beside those open in it.
#[derive(Default)]
pub(super) struct Known {
    /// Those an island can go to, by name.
    pub(super) lanes: Vec<(LaneId, SharedString)>,
    /// Those that can be deleted: the others stand for a project.
    pub(super) made: HashSet<LaneId>,
}

/// A lane's name while it is typed.
pub(super) struct Naming {
    pub(super) lane: LaneId,
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
}

/// What a lane is called on screen.
pub(super) fn lane_name(lane: &Lane) -> SharedString {
    if lane.name.is_empty() {
        return ghostex_i18n::tr("New lane").to_string().into();
    }
    lane.name.clone().into()
}

impl IslandsStage {
    /// The sidebar's lanes changed.
    pub(super) fn follow(
        &mut self,
        rows: &[Row],
        known: Known,
        stays: bool,
        cx: &mut Context<Self>,
    ) {
        self.known = known;
        self.catch_up();
        if self.scene.follow_lanes(rows, stays) {
            let gone = |naming: &Naming| self.scene.lanes.get(naming.lane).is_none();
            if self.naming.as_ref().is_some_and(gone) {
                self.end_naming(false, cx);
            }
            self.lanes_changed(cx);
        }
    }

    /// Another Space was picked, and `to` is the lane of it to go to.
    pub(super) fn show_space(
        &mut self,
        rows: &[Row],
        known: Known,
        to: Option<LaneId>,
        cx: &mut Context<Self>,
    ) {
        self.known = known;
        self.end_naming(true, cx);
        self.catch_up();
        self.scene.show_space(rows, to);
        self.lanes_changed(cx);
    }

    /// One more lane, with its name to be typed. That is done in the overview, so it opens.
    pub(super) fn new_lane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.catch_up();
        self.end_naming(true, cx);
        self.zoom_out();
        let lane = self.scene.new_lane();
        self.lanes_changed(cx);
        self.name_lane(lane, window, cx);
    }

    fn zoom_out(&mut self) {
        if !self.scene.in_overview() {
            self.scene.act(ghostex_islands_core::Action::ToggleOverview);
        }
    }

    fn lanes_changed(&mut self, cx: &mut Context<Self>) {
        self.note_change();
        self.nudge(cx);
        self.announce(cx);
    }

    /// Opens the field for a lane's name in the overview, with the name it has selected.
    pub(super) fn name_lane(&mut self, lane: LaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(named) = self.scene.lanes.get(lane).filter(|lane| !lane.ungrouped) else {
            return;
        };
        let name = named.name.clone();
        let placeholder = ghostex_i18n::tr("What are you working on?").to_string();
        self.end_naming(true, cx);
        self.zoom_out();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(name.clone())
        });
        let subscription =
            cx.subscribe_in(&input, window, |stage, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    stage.end_naming(true, cx);
                }
            });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..name.len(), cx);
        });
        self.naming = Some(Naming {
            lane,
            input,
            _subscription: subscription,
        });
        self.nudge(cx);
        self.announce(cx);
    }

    /// Closes the field. A name that is blank or not saved leaves the lane as it was, and one that
    /// was new goes again.
    pub(super) fn end_naming(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(naming) = self.naming.take() else {
            return;
        };
        let name = naming.input.read(cx).value().trim().to_string();
        if save {
            self.rename_lane(naming.lane, &name, cx);
        }
        let nameless = |lane: &Lane| lane.name.is_empty();
        let new = self.scene.lanes.get(naming.lane).is_some_and(nameless);
        if new && self.scene.drop_waiting(|lane| lane == naming.lane) {
            self.lanes_changed(cx);
        }
        cx.emit(KeyboardLeft);
        cx.notify();
    }

    pub(super) fn rename_lane(&mut self, lane: LaneId, name: &str, cx: &mut Context<Self>) -> bool {
        let other = |lane: &&mut Lane| !lane.ungrouped && !name.is_empty() && lane.name != name;
        let Some(named) = self.scene.lanes.get_mut(lane).filter(other) else {
            return false;
        };
        let new = named.name.is_empty();
        // The sidebar says the same in a moment.
        named.name = name.to_string();
        cx.emit(match new {
            true => LaneAsked::New(lane, name.to_string()),
            false => LaneAsked::Rename(lane, name.to_string()),
        });
        self.lanes_changed(cx);
        true
    }

    pub(super) fn can_delete_lane(&self, lane: LaneId) -> bool {
        self.known.made.contains(&lane)
    }

    /// Its chats go back to the lanes of their projects.
    pub(super) fn delete_lane(&mut self, lane: LaneId, cx: &mut Context<Self>) -> bool {
        let can = self.can_delete_lane(lane);
        if can {
            self.scene.drop_waiting(|waiting| waiting == lane);
            cx.emit(LaneAsked::Delete(lane));
            self.lanes_changed(cx);
        }
        can
    }

    /// Takes an island or one of its tabs elsewhere. A new lane for it wants a name, so the
    /// overview opens with it.
    pub(super) fn move_to(
        &mut self,
        what: DragSource,
        to: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.catch_up();
        if to == Destination::NewLane {
            self.zoom_out();
        }
        let moved = self.scene.move_to(what, to);
        if moved {
            self.taken_away(window, cx);
        }
        moved
    }

    /// Takes what the user dragged in the sidebar to one of its lanes.
    pub(super) fn take_to_lane(&mut self, id: ContentId, lane: LaneId, cx: &mut Context<Self>) {
        self.catch_up();
        let Some(at) = self.scene.lanes.place(id) else {
            return;
        };
        let alone = |tile: &Tile| tile.tabs.len() == 1;
        let what = match self.scene.lanes.tile(at.tile).is_some_and(alone) {
            true => DragSource::Tile(at.tile),
            false => DragSource::Tab(at.tile, at.tab),
        };
        if self.scene.move_to(what, Destination::Lane(lane)) {
            cx.emit(LaneAsked::Moved(self.scene.take_moved()));
            self.lanes_changed(cx);
        }
    }

    /// Tells the app what the user took to other lanes. One made for it is called after the first
    /// chat until the user types its name.
    pub(super) fn taken_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let moved = self.scene.take_moved();
        let Some(first) = moved.first() else {
            return;
        };
        let place = self.scene.lanes.place(*first);
        let title = self.face(*first).map(|face| face.title.to_string());
        let known = &self.known.lanes;
        let lane = place.and_then(|place| self.scene.lanes.get_mut(place.lane));
        let new = lane
            // One of the sidebar's that had nothing open gets its name from there.
            .filter(|lane| known.iter().all(|(known, _)| *known != lane.id))
            .filter(|lane| !lane.ungrouped && lane.name.is_empty())
            .map(|lane| {
                let title = title.unwrap_or_default().trim().to_string();
                lane.name = match title.is_empty() {
                    true => lane_name(lane).to_string(),
                    false => title,
                };
                lane.id
            });
        cx.emit(LaneAsked::Moved(moved));
        self.lanes_changed(cx);
        if let Some(lane) = new {
            self.name_lane(lane, window, cx);
        }
    }

    /// Out of the overview, the lanes made there that got nothing are gone, but for the one gone
    /// into: something opens in it.
    pub(super) fn leave_waiting_lanes(&mut self, cx: &mut Context<Self>) {
        if self.scene.in_overview() {
            return;
        }
        let current = self.scene.lanes.current().filter(|lane| lane.waits);
        let current = current.map(|lane| lane.id);
        if self.scene.drop_waiting(|lane| Some(lane) != current) {
            self.note_change();
        }
        if let Some(lane) = current.filter(|_| self.opening != current) {
            cx.emit(LaneAsked::Open(lane));
        }
        self.opening = current;
    }
}
