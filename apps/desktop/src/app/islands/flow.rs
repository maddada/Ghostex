//! The strip's lanes are the lanes of the sidebar (gx_store/flow_lanes.rs). The window keeps which
//! of them have something open, where and how wide; their names, chats, order and Spaces come from
//! there. What the user does to lanes in the strip goes there first, and then every window and
//! computer follows, this one too.

use std::collections::HashMap;
use std::time::Duration;

use ghostex_gx_core::SessionKey;
use ghostex_gx_core::flow_lanes::{FlowEdit, FlowList, FlowMark, flow_chat_ref, made_lane_id};
use ghostex_islands_core::{ContentId, LaneId, Lanes, Row};
use gpui::{App, Context, Entity};

use super::lanes::{Known, LaneAsked, lane_name};
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::gx_store::space_switch_restores;
use crate::app::native_sidebar::flow::{lane_row_id, ungrouped_row_id};

/// How long an empty Space is there before it gets its message box.
const BOX_DELAY: Duration = Duration::from_millis(300);

/// Which lane of the sidebar each lane of the strip is.
#[derive(Default)]
pub(super) struct LaneBook {
    flow: HashMap<LaneId, String>,
    ids: HashMap<String, LaneId>,
    /// Lanes of an earlier beta, which the window kept for itself, until the sidebar has them.
    pub(super) old: Vec<OldLane>,
    /// The lanes gone to, the last one last.
    visited: Vec<LaneId>,
    /// The empty message box was put up since the strip had something open.
    boxed: bool,
    /// A chat goes to another lane by the user's hand in the sidebar, and the view stays.
    stays: bool,
    /// The window came back from Classic, where another Space may have been picked since, and the
    /// lanes are not read yet.
    pub(super) back: bool,
}

/// CDXC:Islands 2026-12-23 WHY:
/// The first beta builds kept lanes in the window's saved layout, made and named there. Each is made once as a lane of the sidebar with its chats in it, under an id worked out from its old one, so a second try makes no second lane.
#[derive(Clone)]
pub(super) struct OldLane {
    pub(super) id: LaneId,
    pub(super) name: String,
    pub(super) chats: Vec<SessionKey>,
    /// The sidebar has the lane; only `chats` are still to go in it.
    pub(super) made: bool,
}

impl LaneBook {
    pub(super) fn flow(&self, lane: LaneId) -> Option<&str> {
        self.flow.get(&lane).map(String::as_str)
    }

    /// The strip's id for a lane of the sidebar that had something open once.
    pub(super) fn lane(&self, flow: &str) -> Option<LaneId> {
        self.ids.get(flow).copied()
    }

    pub(super) fn is(&mut self, lane: LaneId, flow: &str) {
        self.flow.insert(lane, flow.to_string());
        self.ids.insert(flow.to_string(), lane);
    }

    /// The strip's id for a lane of the sidebar, a new one when it has none yet.
    pub(super) fn id_of(&mut self, flow: &str, lanes: &mut Lanes) -> LaneId {
        if let Some(id) = self.ids.get(flow) {
            return *id;
        }
        let id = lanes.fresh_id();
        self.is(id, flow);
        id
    }
}

impl GhostexGpuiApp {
    /// Whether islands move over the screen now, so other work can wait.
    pub(crate) fn islands_sliding(&self, cx: &App) -> bool {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        stage.is_some_and(|stage| stage.read(cx).under_way)
    }

    /// Whether an island may still be drawn away from its place. Never while Classic shows, whose
    /// panes do not slide.
    pub(crate) fn islands_on_their_way(&self, cx: &App) -> bool {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        stage.is_some_and(|stage| !stage.read(cx).at_rest())
    }

    /// The lanes of the sidebar changed, or the picked Space did: the strip follows.
    pub(crate) fn islands_follow_lanes(&mut self, cx: &mut Context<Self>) {
        self.islands_name_lanes(cx);
        let Some((stage, list)) = self.islands.stage.clone().zip(self.gx_store_flow_list()) else {
            return;
        };
        if let Some(edits) = self.islands_old_lanes(&list) {
            // The changed list comes back here.
            self.gx_store_edit_flow_lanes(edits, cx);
            return;
        }
        let (rows, known) = self.islands_rows(&stage, &list, cx);
        if std::mem::take(&mut self.islands.lanes.back) && space_switch_restores() {
            let focused = stage.read(cx).scene.focused().map(|t| t.content().id);
            let there = |row: &Row| focused.is_some_and(|id| row.contents.contains(&id));
            if rows.iter().any(|row| row.away && there(row)) {
                self.islands_show_space(cx);
                return;
            }
        }
        let stays = std::mem::take(&mut self.islands.lanes.stays);
        stage.update(cx, |stage, cx| stage.follow(&rows, known, stays, cx));
        self.islands_put_message_box(cx);
    }

    /// Runs `take`, which takes chats to other lanes. The view stays where it is, as when the user
    /// does that in the strip, also when the lane in view was theirs.
    pub(crate) fn islands_stay_while(
        &mut self,
        cx: &mut Context<Self>,
        take: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        self.islands.lanes.stays = true;
        take(self, cx);
        // While islands slide the strip follows once they have stopped.
        self.islands.lanes.stays &= self.islands_sliding(cx);
    }

    /// The sidebar's lanes with what of each is open here, and every ungrouped chat that is.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User: "my lanes inside the shortpoint profile" (2026-12-23). The strip has the lanes of the picked Space, in the sidebar's order, so up and down, the overview and the lane keys stay in it. Chats and pages without a lane are in the strip at Home only, as the page they approved with Home said ("In other Spaces you no longer swipe into loose chats"); until then they were in every Space.
    fn islands_rows(
        &mut self,
        stage: &Entity<IslandsStage>,
        list: &FlowList,
        cx: &mut Context<Self>,
    ) -> (Vec<Row>, Known) {
        let mut lanes: HashMap<String, Vec<ContentId>> = HashMap::new();
        let mut loose: HashMap<String, ContentId> = HashMap::new();
        for id in self.islands.contents.ids() {
            let Some(session) = self.islands.contents.key(id) else {
                continue;
            };
            if self.is_popped_out(id) {
                continue;
            }
            match self.gx_store_flow_lane_of(session) {
                Some(Some(lane)) => lanes.entry(lane).or_default().push(id),
                Some(None) => {
                    if let Some(place) = self.gx_store_flow_place(session) {
                        loose.insert(place.chat.clone(), id);
                    }
                }
                // Nobody can say yet, so it stays where it is.
                None => {}
            }
        }
        let mut known = Known::default();
        let scope = self.gx_store_flow_scope().clone();
        let book = &mut self.islands.lanes;
        let rows = stage.update(cx, |stage, _| {
            let strip = &mut stage.scene.lanes;
            let mut rows = Vec::new();
            for lane in list.lanes() {
                let id = book.id_of(&lane.id, strip);
                if lane.made && !lane.own {
                    known.made.insert(id);
                }
                let here = scope.has(list, &lane.id);
                if here {
                    known.lanes.push((id, lane.name.clone().into()));
                }
                rows.push(Row {
                    away: !here,
                    name: lane.name.clone(),
                    contents: lanes.remove(&lane.id).unwrap_or_default(),
                    ..Row::new(id, false)
                });
            }
            let home = list.flow_chats().chain(&list.ghostex_ai);
            for chat in home.chain(&list.recent).chain(&list.more) {
                let Some(id) = loose.remove(&chat.id) else {
                    continue;
                };
                let own = strip.place(id).map(|place| place.lane);
                let own = own.filter(|lane| strip.get(*lane).is_some_and(|lane| lane.ungrouped));
                let own = own.filter(|lane| rows.iter().all(|row: &Row| row.lane != *lane));
                rows.push(Row {
                    contents: vec![id],
                    ..Row::new(own.unwrap_or_else(|| strip.fresh_id()), true)
                });
            }
            rows
        });
        let mut rows = rows;
        self.put_pages_in_rows(&mut rows, &stage.read(cx).scene.lanes);
        for row in rows.iter_mut().filter(|row| row.ungrouped) {
            row.away = !scope.has_home();
        }
        (rows, known)
    }

    /// What the window is called in Flow: the lane in view, or for an ungrouped chat or page its own
    /// title. `None` in Classic, which goes by its project.
    pub(crate) fn islands_window_name(&self, cx: &App) -> Option<String> {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on())?;
        let stage = stage.read(cx);
        let name = stage.scene.lanes.current().and_then(|lane| {
            if !lane.ungrouped {
                return Some(lane_name(lane));
            }
            Some(stage.face(lane.focused()?.content().id)?.title.clone())
        });
        Some(name.unwrap_or_default().to_string())
    }

    /// The session of the focused island.
    pub(crate) fn islands_focused_session(&self) -> Option<&SessionKey> {
        let focused = self.islands.focused.filter(|_| self.islands_on())?;
        self.islands.contents.key(focused)
    }

    /// Where the sidebar says the user is while the focused island shows a web page, which is no
    /// chat; `None` on a chat or a terminal. It stays there while the overview has the keyboard, as
    /// a chat's does.
    pub(crate) fn islands_flow_mark(&self, cx: &App) -> Option<FlowMark> {
        let focused = self.islands.last_focused.filter(|_| self.islands_on())?;
        if self.islands.contents.key(focused).is_some() {
            return None;
        }
        if self.islands_lone_pages().iter().any(|page| page.focused) {
            return Some(FlowMark::Page);
        }
        let lanes = &self.islands.stage.as_ref()?.read(cx).scene.lanes;
        let lane = lanes.get(lanes.place(focused)?.lane)?;
        if let Some(flow) = self.islands.lanes.flow(lane.id) {
            return Some(FlowMark::Lane(flow.to_string()));
        }
        let mut chats = lane.contents();
        let chat = chats.find_map(|content| self.islands.contents.key(content.id));
        chat.map(|chat| FlowMark::Chat(chat.to_sidebar_session_id()))
    }

    /// The lane a session opens in, when it is not open yet, and the lanes' order with that one.
    pub(super) fn islands_row_for(
        &mut self,
        session: &SessionKey,
        id: Option<ContentId>,
        cx: &mut Context<Self>,
    ) -> (Row, Vec<LaneId>) {
        let stage = self.islands_stage(cx);
        let list = self.gx_store_flow_list();
        let mut order = Vec::new();
        if let Some(list) = &list {
            let (rows, _) = self.islands_rows(&stage, list, cx);
            order.extend(rows.iter().map(|row| row.lane));
            let open = |row: &Row| id.is_some_and(|id| row.contents.contains(&id));
            if let Some(row) = rows.into_iter().find(open) {
                return (row, order);
            }
        }
        // A session the list doesn't have yet.
        let lane = self.gx_store_flow_lane_of(session).flatten();
        let book = &mut self.islands.lanes;
        let row = stage.update(cx, |stage, _| {
            let strip = &mut stage.scene.lanes;
            let name = |lane: &str| Some(list.as_ref()?.lane(lane)?.name.clone());
            let id = match &lane {
                Some(lane) => book.id_of(lane, strip),
                None => strip.fresh_id(),
            };
            Row {
                name: lane.as_deref().and_then(name).unwrap_or_default(),
                ..Row::new(id, lane.is_none())
            }
        });
        (row, order)
    }

    /// The user did something to a lane in the strip.
    pub(super) fn islands_lane_asked(&mut self, asked: &LaneAsked, cx: &mut Context<Self>) {
        match asked {
            LaneAsked::New(lane, name) => {
                let (id, edit) = self.flow_new_lane_edit(name);
                self.islands.lanes.is(*lane, &id);
                self.gx_store_edit_flow_lanes_with_undo(vec![edit], Some(lane_row_id(&id)), cx);
            }
            LaneAsked::Rename(lane, name) => {
                if let Some(id) = self.islands.lanes.flow(*lane).map(str::to_string) {
                    self.finish_flow_lane_name(&id, Some(name.clone()), cx);
                }
            }
            LaneAsked::Delete(lane) => {
                if let Some(id) = self.islands.lanes.flow(*lane).map(str::to_string) {
                    let beside = Some(lane_row_id(&id));
                    let edit = FlowEdit::Delete { lane: id };
                    self.gx_store_edit_flow_lanes_with_undo(vec![edit], beside, cx);
                }
            }
            LaneAsked::Open(lane) => {
                if let Some(id) = self.islands.lanes.flow(*lane).map(str::to_string) {
                    let _ = self.go_to_flow_lane(&id, cx);
                }
            }
            LaneAsked::Moved(moved) => self.islands_moved(moved, cx),
        }
    }

    /// The user took chats to other lanes in the strip, so they are in those lanes everywhere.
    fn islands_moved(&mut self, moved: &[ContentId], cx: &mut Context<Self>) {
        self.pages_were_moved(moved, cx);
        let Some((stage, list)) = self.islands.stage.clone().zip(self.gx_store_flow_list()) else {
            return;
        };
        let mut to: Vec<(LaneId, bool, String, Vec<ContentId>)> = Vec::new();
        for id in moved {
            let session = self.islands.contents.key(*id);
            let place = session.and_then(|session| self.gx_store_flow_place(session));
            if place.is_some_and(|place| list.is_flow_chat(&place.chat)) {
                // The chat with Flow is in no lane, and goes back.
                continue;
            }
            let lanes = &stage.read(cx).scene.lanes;
            let place = lanes.place(*id);
            let Some(lane) = place.and_then(|place| lanes.get(place.lane)) else {
                continue;
            };
            match to
                .iter_mut()
                .find(|(known, loose, ..)| *known == lane.id || (*loose && lane.ungrouped))
            {
                Some((.., chats)) => chats.push(*id),
                None => to.push((lane.id, lane.ungrouped, lane.name.clone(), vec![*id])),
            }
        }
        let mut edits = Vec::new();
        let mut beside = None;
        for (lane, ungrouped, name, contents) in to {
            let flow = match self.islands.lanes.flow(lane) {
                _ if ungrouped => None,
                Some(flow) => Some(flow.to_string()),
                None => {
                    let (flow, edit) = self.flow_new_lane_edit(&name);
                    self.islands.lanes.is(lane, &flow);
                    edits.push(edit);
                    Some(flow)
                }
            };
            let mut chats = Vec::new();
            for id in contents {
                let Some(session) = self.islands.contents.key(id).cloned() else {
                    continue;
                };
                // A chat with nothing in it yet is saved where it is once something is typed.
                if !self.gx_store_flow_new_chat_goes(&session, flow.as_deref(), cx)
                    && let Some(place) = self.gx_store_flow_place(&session)
                {
                    chats.push(place.chat.clone());
                }
            }
            if !chats.is_empty() {
                edits.push(list.put_chats(&chats, flow.as_deref()));
            }
            beside = Some(flow.map_or_else(ungrouped_row_id, |flow| lane_row_id(&flow)));
        }
        self.islands_stay_while(cx, |app, cx| match edits.is_empty() {
            // The sidebar knows nothing of pages. A lane that had nothing open gets its name and place.
            true => app.islands_follow_lanes(cx),
            // The pages that go along with a chat still have to.
            false => app.gx_store_edit_flow_lanes_with_undo(edits, beside, cx),
        });
    }

    /// Makes the lanes an earlier beta kept in the window, with their chats. Those of a computer
    /// that isn't connected yet follow once it is.
    fn islands_old_lanes(&mut self, list: &FlowList) -> Option<Vec<FlowEdit>> {
        let old = std::mem::take(&mut self.islands.lanes.old);
        let mut edits = Vec::new();
        // Each new lane comes first in its Space.
        for mut lane in old.into_iter().rev() {
            let id = made_lane_id(&format!("beta-{}", lane.id.0));
            let there = list.lane(&id).is_some();
            if lane.made && !there {
                continue;
            }
            self.islands.lanes.is(lane.id, &id);
            let presentation = self.gx_store.core.presentation();
            let (known, later): (Vec<_>, Vec<_>) = lane
                .chats
                .into_iter()
                .partition(|session| presentation.loaded(&session.machine).is_some());
            let places = known.iter().filter_map(|session| {
                let server = &presentation.loaded(&session.machine)?.server_id;
                let place = self.gx_store_flow_place(session);
                Some((
                    flow_chat_ref(server, &session.project_id, &session.session_id),
                    place.and_then(|place| place.lane.clone()),
                ))
            });
            let places = places.collect::<Vec<_>>();
            if !there {
                let home = places.iter().find_map(|(_, lane)| lane.as_deref());
                edits.push(FlowEdit::New {
                    lane: Some(id.clone()),
                    name: Some(lane.name.clone()),
                    space: home.and_then(|home| self.gx_store_flow_space_of(home)),
                });
            }
            let chats = places.into_iter().map(|(chat, _)| chat);
            let chats = chats.collect::<Vec<_>>();
            if !chats.is_empty() {
                edits.push(list.put_chats(&chats, Some(&id)));
            }
            if !later.is_empty() {
                (lane.made, lane.chats) = (true, later);
                self.islands.lanes.old.insert(0, lane);
            }
        }
        (!edits.is_empty()).then_some(edits)
    }

    /// Notes which lane is in view, for going back to it with its Space.
    pub(super) fn islands_note_visit(&mut self, cx: &App) {
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        let Some(stage) = stage.filter(|stage| !stage.scene.in_overview()) else {
            return;
        };
        let Some(lane) = stage.scene.lanes.current().filter(|lane| !lane.ungrouped) else {
            return;
        };
        let visited = &mut self.islands.lanes.visited;
        if visited.last() != Some(&lane.id) {
            visited.retain(|known| *known != lane.id);
            visited.push(lane.id);
        }
    }

    /// Goes to the chat after or before the focused one, in the order of the lanes and the islands in
    /// them, wrapping at the ends. Only through what is open here, so holding the key opens nothing.
    ///
    /// CDXC:Islands 2026-12-24 DECISION:
    /// User (Q65, the page "What is wrong in Flow"): in Flow, Ctrl+Tab goes through the open chats across all lanes of the Space, also now that the sidebar is the one Classic has, where it goes through the list.
    pub(crate) fn islands_walk_chats(
        &mut self,
        reverse: bool,
        skip: impl Fn(&Self, &SessionKey) -> bool,
        cx: &mut Context<Self>,
    ) {
        let Some(stage) = self.islands.stage.clone() else {
            return;
        };
        let scene = &stage.read(cx).scene;
        let open = scene.lanes.list().iter().flat_map(|lane| lane.contents());
        let open: Vec<ContentId> = open.map(|content| content.id).collect();
        let lane = scene.lanes.current();
        let current = lane.and_then(|lane| lane.focused()).map(|t| t.content().id);
        let Some(from) = current.and_then(|id| open.iter().position(|known| *known == id)) else {
            return;
        };
        let count = open.len();
        let next = (1..count)
            .map(|step| match reverse {
                true => open[(from + count - step) % count],
                false => open[(from + step) % count],
            })
            .find(|id| {
                let session = self.islands.contents.key(*id);
                session.is_some_and(|session| !skip(self, session))
            });
        if let Some(next) = next {
            self.islands.inbox = None;
            stage.update(cx, |stage, cx| stage.focus_content(next, cx));
        }
    }

    /// Another Space was picked: the strip has its lanes now, and goes to the one used last that has
    /// something open. At Home that is a chat without a lane. With nothing open it is an empty message
    /// box.
    pub(crate) fn islands_show_space(&mut self, cx: &mut Context<Self>) {
        let Some((stage, list)) = self.islands.stage.clone().zip(self.gx_store_flow_list()) else {
            return;
        };
        let (rows, known) = self.islands_rows(&stage, &list, cx);
        let lanes = &stage.read(cx).scene.lanes;
        let open: Vec<LaneId> = lanes.all().map(|lane| lane.id).collect();
        let there = |row: &&Row| !row.away && open.contains(&row.lane);
        let there: Vec<&Row> = rows.iter().filter(there).collect();
        let has = |id: &LaneId| there.iter().any(|row| row.lane == *id && !row.ungrouped);
        let visited = self.islands.lanes.visited.iter().rev().copied();
        let current = lanes.current().map(|lane| lane.id);
        // The lane in view may have brought its Space with it.
        let to = current.filter(|id| has(id));
        let to = to.or_else(|| visited.into_iter().find(|id| has(id)));
        let to = to.or_else(|| Some(there.iter().find(|row| !row.ungrouped)?.lane));
        let to = to.or_else(|| current.filter(|id| there.iter().any(|row| row.lane == *id)));
        let to = to.or_else(|| Some(there.first()?.lane));
        if to.is_some() && to == current {
            stage.update(cx, |stage, cx| stage.follow(&rows, known, false, cx));
            return;
        }
        // Not a new chat for every Space that is only passed on the way to another.
        self.islands.lanes.boxed = true;
        stage.update(cx, |stage, cx| stage.show_space(&rows, known, to, cx));
        self.islands_reconcile(cx);
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(BOX_DELAY).await;
            let _ = app.update(cx, |app, cx| {
                app.islands.lanes.boxed = false;
                app.islands_put_message_box(cx);
            });
        })
        .detach();
    }

    /// With nothing open the window is an empty message box.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q17): a new person sees just a message box.
    pub(crate) fn islands_put_message_box(&mut self, cx: &mut Context<Self>) {
        // The box would take the Inbox's place; it comes once the strip is back.
        if self.islands_inbox().is_some() {
            return;
        }
        let empty = self.islands.stage.as_ref().filter(|_| self.islands_on());
        let empty = empty.is_some_and(|stage| stage.read(cx).scene.lanes.list().is_empty());
        if !empty {
            self.islands.lanes.boxed = false;
        } else if !self.islands.lanes.boxed && self.gx_store_flow_chat_can_start() {
            self.islands.lanes.boxed = true;
            // A new chat of a Space without lanes is at Home, so going to look at one would lead
            // straight there.
            let scope = self.gx_store_flow_scope();
            let list = self.gx_store_flow_list();
            if scope.has_home() || list.is_some_and(|list| !scope.is_empty(&list)) {
                self.gx_store_start_flow_chat_beside_open(cx);
            }
        }
    }

    /// With nothing open: whether its message box is on the way. The first chat of an agent takes
    /// a few seconds, in which gxserver looks at the agent's hooks.
    pub(super) fn islands_chat_comes(&self) -> bool {
        !self.islands.lanes.boxed || self.gx_store_flow_chat_comes()
    }
}
