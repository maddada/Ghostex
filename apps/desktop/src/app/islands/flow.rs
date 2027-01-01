//! Each strip is a project of the sidebar, or a chat on a line of its own there, or the chats without
//! a project (gx_store/flow_lanes.rs). The window keeps which of them have something open, where and
//! how wide; their names, chats, order and Spaces come from there. A chat taken to another strip is
//! shown under that project in the sidebar first, and then every window and computer follows, this
//! one too.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q135, "One strip per project"): "for each project you have in sidebar that's 1 project in flow mode and u can open sessions and view panes and close them in the flow mode main area". So a strip can't be made, named, merged or deleted. The sidebar's No project and Ghostex AI are one strip each like any project, where every chat of theirs had one of its own before.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ghostex_gx_core::flow_lanes::FlowList;
use ghostex_gx_core::{OpenedLast, ProjectKey, SessionKey};
use ghostex_islands_core::{Action, ContentId, LaneId, Lanes, Row};
use gpui::{App, Context, Entity};

use super::lanes::lane_name;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::gx_store::flow_lanes::{GHOSTEX_AI_STRIP, NO_PROJECT_STRIP};
use crate::app::gx_store::space_switch_restores;

/// How long an empty Space is there before it gets its message box.
const BOX_DELAY: Duration = Duration::from_millis(300);

/// Which project of the sidebar each strip is.
#[derive(Default)]
pub(super) struct LaneBook {
    flow: HashMap<LaneId, String>,
    ids: HashMap<String, LaneId>,
    /// The projects of the lanes, as the sidebar last had them (empty_project.rs).
    pub(super) of: HashMap<LaneId, Vec<ProjectKey>>,
    /// The lanes gone to, the last one last.
    visited: Vec<LaneId>,
    /// The empty message box was put up since the strip had something open.
    boxed: bool,
    /// The unused chats that are all there is of their strip: a message box, which nobody opened.
    pub(super) message_boxes: HashSet<ContentId>,
    /// A chat goes to another lane by the user's hand in the sidebar, and the view stays.
    stays: bool,
    /// The window came back from Classic, where another Space may have been picked since, and the
    /// lanes are not read yet.
    pub(super) back: bool,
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

    /// The strip is another lane of the sidebar from now on.
    pub(super) fn is_now(&mut self, lane: LaneId, flow: &str) {
        self.ids.retain(|_, id| *id != lane);
        self.is(lane, flow);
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
        let Some((stage, list)) = self.islands.stage.clone().zip(self.gx_store_flow_list()) else {
            return;
        };
        self.empty_projects_follow(&stage, cx);
        let rows = self.islands_rows(&stage, &list, cx);
        if std::mem::take(&mut self.islands.lanes.back) && space_switch_restores() {
            let focused = stage.read(cx).scene.focused().map(|t| t.content().id);
            let there = |row: &Row| focused.is_some_and(|id| row.contents.contains(&id));
            if rows.iter().any(|row| row.away && there(row)) {
                self.islands_show_space(cx);
                return;
            }
        }
        let stays = std::mem::take(&mut self.islands.lanes.stays);
        stage.update(cx, |stage, cx| stage.follow(&rows, stays, cx));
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

    /// The strips of the sidebar with what of each is open here.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// Hiding a project or its Group takes it off the sidebar's list only. The strips were made from that list, so a hidden project had none: its open strip lost Start, Open, Commit, Files and Changes, and a chat of it opened later stood in a strip without a name. Classic keeps the tabs of a hidden project, so the strip of one stays too for as long as something in it is open (gx-core `FlowView`).
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User: "my lanes inside the shortpoint profile" (2026-12-23). The strip has the projects of the picked Space, in the sidebar's order, so up and down, the overview and the lane keys stay in it. Chats without a project are in the strip at Home only, as the page they approved with Home said ("In other Spaces you no longer swipe into loose chats"); until then they were in every Space. User, 2026-12-29: "The window goes along" (workspace.rs), so a swipe to a project of another workspace that is open here takes the window to that workspace. What is open here of another workspace is therefore in the strip too, and what the user came from stays while they only go along the strip.
    fn islands_rows(
        &mut self,
        stage: &Entity<IslandsStage>,
        list: &FlowList,
        cx: &mut Context<Self>,
    ) -> Vec<Row> {
        let mut open: HashMap<String, Vec<ContentId>> = HashMap::new();
        for id in self.islands.contents.ids() {
            let Some(session) = self.islands.contents.key(id) else {
                continue;
            };
            if self.is_popped_out(id) {
                continue;
            }
            // Only a side chat has an opener here, its main chat, whose lane it is in. One made a
            // moment ago is in no list that says so.
            let session = self.islands.contents.opener(id).unwrap_or(session);
            // When nobody can say yet, it stays where it is.
            if let Some(lane) = self.gx_store_flow_lane_of(session) {
                open.entry(lane).or_default().push(id);
            }
        }
        let scope = self.gx_store_flow_scope().clone();
        let settings = &self.gx_store.sidebar_list.last_inputs.settings;
        let ai_everywhere = settings.chief_show_on_all_spaces;
        // First in the sidebar too.
        let shown = self.gx_store_home_shown();
        let home = [
            (
                GHOSTEX_AI_STRIP,
                "Ghostex AI",
                shown.ghostex_ai || ai_everywhere && !scope.is_active_projects(),
            ),
            (
                NO_PROJECT_STRIP,
                ghostex_gx_core::CHATS_NAME,
                shown.no_project,
            ),
        ];
        // The chats without a project are those of one workspace too, and in another one their strip
        // stands where it stood, like a project's.
        let no_project = self.gx_store_no_project();
        let elsewhere = |id: &str| {
            let chats = open.get(id).into_iter().flatten();
            let chats = chats.filter_map(|id| self.islands.contents.key(*id));
            let mut projects: Vec<ProjectKey> = chats.map(SessionKey::project_key).collect();
            if projects.is_empty() {
                projects.extend(no_project.clone().filter(|_| id == NO_PROJECT_STRIP));
            }
            let away = |project: &ProjectKey| self.foreign_workspace_of_project(project).is_some();
            !projects.is_empty() && projects.iter().all(away)
        };
        let home = home.into_iter().filter(|(id, ..)| !elsewhere(id));
        let home = home.map(|(id, name, here)| {
            let name = ghostex_i18n::tr(name).to_string();
            (id, name, here)
        });
        let home = home.collect::<Vec<_>>();
        let projects = list.lanes().map(|lane| {
            (
                lane.id.as_str(),
                lane.name.clone(),
                scope.holds(list, &lane.id),
            )
        });
        let strips = home.into_iter().chain(projects);
        let book = &mut self.islands.lanes;
        let mut rows = stage.update(cx, |stage, _| {
            let strip = &mut stage.scene.lanes;
            let rows = strips.map(|(lane, name, here)| Row {
                away: !here,
                name,
                contents: open.remove(lane).unwrap_or_default(),
                ..Row::new(book.id_of(lane, strip), false)
            });
            rows.collect::<Vec<_>>()
        });
        self.put_pages_in_rows(&mut rows, &stage.read(cx).scene.lanes);
        for row in rows.iter_mut().filter(|row| row.ungrouped) {
            row.away = !scope.has_home();
        }
        rows
    }

    /// What the window is called in Flow: the project of the strip in view. `None` in Classic, which
    /// goes by its own.
    pub(crate) fn islands_window_name(&self, cx: &App) -> Option<String> {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on())?;
        let lane = stage.read(cx).scene.lanes.current();
        Some(lane.map(lane_name).unwrap_or_default().to_string())
    }

    /// The sessions the strip has, popped out ones too.
    pub(crate) fn islands_open_sessions(&self) -> impl Iterator<Item = &SessionKey> {
        let contents = &self.islands.contents;
        contents.ids().into_iter().filter_map(|id| contents.key(id))
    }

    /// Whether `draft` is a pane of the project in view, on screen or not, a tab behind another there,
    /// or in a popup. The pane that waits for it counts too, and so does every project while the
    /// overview shows them all.
    pub(crate) fn islands_show_draft(&self, draft: &SessionKey, cx: &App) -> bool {
        let pane = self.island_waiting_for(draft);
        let Some(pane) = pane.or_else(|| self.islands.contents.id_of(draft)) else {
            return false;
        };
        if self.is_popped_out(pane) {
            return true;
        }
        let Some(stage) = &self.islands.stage else {
            return false;
        };
        let scene = &stage.read(cx).scene;
        let in_view = scene.lanes.current().map(|lane| lane.id);
        let of = scene.lanes.place(pane).map(|place| place.lane);
        of.is_some() && (of == in_view || scene.in_overview())
    }

    /// Goes to the strip of the project `group` is in the sidebar, as it was left. Returns whether
    /// there was anything to do: something of it is open, and another strip is in view.
    ///
    /// CDXC:Islands 2026-12-30 DECISION:
    /// User: "clicking on a project always takes u to it's flow lane showing it as it was when u left it and u can click again to expand or u can click the chevron to just expand from beginning", for everyone, with a "toggle in settings to revert behavior" (Q4037: `sidebarProjectClickOpens`, native_sidebar/header_click.rs). Supersedes 2026-12-27, "just like it works in classic", under which a click only folded and unfolded the project's list; that is what the setting off gives back.
    pub(crate) fn islands_go_to_project(&mut self, group: &str, cx: &mut Context<Self>) -> bool {
        let project = ProjectKey::parse_sidebar_group_id(group).filter(|_| self.islands_on());
        let lane = project.and_then(|project| self.gx_store_flow_lane_of_project(&project));
        lane.is_some_and(|lane| self.islands_go_to_strip(&lane, cx))
    }

    /// Whether the strip in view is that of the project `group` is in the sidebar.
    pub(crate) fn islands_project_strip_in_view(&self, group: &str, cx: &App) -> bool {
        let in_view = || {
            let project = ProjectKey::parse_sidebar_group_id(group)?;
            let lane = self.gx_store_flow_lane_of_project(&project)?;
            let stage = self.islands.stage.as_ref()?.read(cx);
            let current = stage.scene.lanes.current()?.id;
            Some(self.islands.lanes.flow(current) == Some(lane.as_str()))
        };
        in_view().unwrap_or(false)
    }

    fn islands_go_to_strip(&mut self, lane: &str, cx: &mut Context<Self>) -> bool {
        let Some((stage, lane)) = self
            .islands
            .stage
            .clone()
            .zip(self.islands.lanes.lane(lane))
        else {
            return false;
        };
        let lanes = &stage.read(cx).scene.lanes;
        let in_view = lanes.current().is_some_and(|current| current.id == lane);
        let at = lanes.list().iter().position(|open| open.id == lane);
        let Some(at) = at.filter(|_| !in_view || self.islands_covered()) else {
            return false;
        };
        self.islands_act(Action::Lane(at), cx);
        true
    }

    /// The session of the focused island.
    pub(crate) fn islands_focused_session(&self) -> Option<&SessionKey> {
        let focused = self.islands.focused.filter(|_| self.islands_on())?;
        self.islands.contents.key(focused)
    }

    /// What the sidebar's list keeps for the user being there.
    pub(crate) fn islands_opened_last(&self) -> OpenedLast {
        match self.islands_on() {
            true => OpenedLast::Flow {
                session: self.islands.opened.clone(),
                group: self.islands.opened_group.clone(),
            },
            false => OpenedLast::OnScreen,
        }
    }

    /// The user opens `session` or starts it.
    pub(super) fn islands_user_opened(&mut self, session: &SessionKey) {
        let row = self.gx_store_main_chat_of(session);
        self.islands.opened = Some(row.unwrap_or_else(|| session.clone()));
        self.islands.opened_group = None;
    }

    /// The user unfolds or goes to a project in the sidebar: it is not only swiped past any more.
    pub(crate) fn islands_opened_group(&mut self, group: &str) {
        if self.islands_on() {
            self.islands.opened_group = Some(group.to_string());
        }
    }

    /// The same for the project of the strip in view, whose header the user clicked.
    pub(crate) fn islands_open_project_in_view(&mut self, cx: &mut Context<Self>) {
        if let Some(project) = self.islands_project_in_view(cx) {
            self.islands_opened_group(&project.to_sidebar_group_id());
            self.gx_store_update_sidebar_list(cx);
        }
    }

    /// Whether a swipe, the wheel or a key along the strips brought the focus to `session`, and not
    /// the user opening it.
    pub(crate) fn islands_only_went_to(&self, session: &SessionKey) -> bool {
        self.islands_on() && self.islands.opened.as_ref() != Some(session)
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
            let rows = self.islands_rows(&stage, list, cx);
            order.extend(rows.iter().map(|row| row.lane));
            let open = |row: &Row| id.is_some_and(|id| row.contents.contains(&id));
            if let Some(row) = rows.into_iter().find(open) {
                return (row, order);
            }
        }
        // A session the list doesn't have yet.
        let lane = self.gx_store_flow_lane_of(session);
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

    /// The user took chats to other strips, so they are shown under those projects everywhere.
    pub(super) fn islands_moved(&mut self, moved: &[ContentId], cx: &mut Context<Self>) {
        self.pages_were_moved(moved, cx);
        let Some((stage, list)) = self.islands.stage.clone().zip(self.gx_store_flow_list()) else {
            return;
        };
        let mut to: Vec<(String, Vec<String>)> = Vec::new();
        let mut beside = None;
        for id in moved {
            let lanes = &stage.read(cx).scene.lanes;
            let lane = lanes.place(*id).map(|place| place.lane);
            let lane = lane.and_then(|lane| self.islands.lanes.flow(lane));
            let session = self.islands.contents.key(*id);
            let place = session.and_then(|session| self.gx_store_flow_place(session));
            let (Some(lane), Some(session), Some(place)) = (lane, session, place) else {
                continue;
            };
            // Nothing goes in or out of Ghostex AI or a GBot, as in the sidebar.
            let project = Some(lane).filter(|lane| *lane != NO_PROJECT_STRIP);
            if [lane, &place.lane].contains(&GHOSTEX_AI_STRIP)
                || place.lane == lane
                || !list.takes_chat(&place.chat, project)
            {
                continue;
            }
            beside = Some(session.to_sidebar_session_id());
            match to.iter_mut().find(|(known, _)| known == lane) {
                Some((_, chats)) => chats.push(place.chat.clone()),
                None => to.push((lane.to_string(), vec![place.chat.clone()])),
            }
        }
        let edits = to.iter().map(|(lane, chats)| {
            let lane = Some(lane.as_str()).filter(|lane| *lane != NO_PROJECT_STRIP);
            list.put_chats(chats, lane)
        });
        let edits = edits.collect::<Vec<_>>();
        self.islands_stay_while(cx, |app, cx| match edits.is_empty() {
            // The sidebar knows nothing of pages, and what can't be there goes back.
            true => app.islands_follow_lanes(cx),
            // The pages that go along with a chat still have to.
            false => app.gx_store_edit_flow_lanes_with_undo(edits, beside, cx),
        });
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
        let from = current.and_then(|id| open.iter().position(|known| *known == id));
        let count = open.len();
        if count == 0 {
            return;
        }
        let (from, steps) = match from {
            Some(from) => (from, 1..count),
            // In an empty strip: between the chats of those above it and of those below.
            None if lane.is_some_and(|lane| lane.is_empty()) => {
                let above = scene.lanes.list()[..scene.lanes.at()].iter();
                let above = above.flat_map(|lane| lane.contents()).count();
                let from = if reverse { above } else { above + count };
                (from - !reverse as usize, 1..count + 1)
            }
            None => return,
        };
        let next = steps
            .map(|step| match reverse {
                true => open[(from + count - step) % count],
                false => open[(from + step) % count],
            })
            .find(|id| {
                let session = self.islands.contents.key(*id);
                session.is_some_and(|session| !skip(self, session))
            });
        if let Some(next) = next {
            self.islands_uncover();
            stage.update(cx, |stage, cx| stage.focus_content(next, cx));
        }
    }

    /// Another Space was picked: the strip has its lanes now, and goes to the one used last, also when that
    /// is an empty project. At Home that is a chat without a lane. Without any it is an empty message
    /// box.
    pub(crate) fn islands_show_space(&mut self, cx: &mut Context<Self>) {
        let Some((stage, list)) = self.islands.stage.clone().zip(self.gx_store_flow_list()) else {
            return;
        };
        let rows = self.islands_rows(&stage, &list, cx);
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
            stage.update(cx, |stage, cx| {
                stage.scene.end_walk();
                stage.follow(&rows, false, cx);
            });
            self.islands_strip_is_here(cx);
            return;
        }
        // Not a new chat for every Space that is only passed on the way to another.
        self.islands.lanes.boxed = true;
        stage.update(cx, |stage, cx| stage.show_space(&rows, to, cx));
        self.islands_strip_is_here(cx);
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

    /// Without any strip the window is an empty message box.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q17): a new person sees just a message box. Since 2026-12-28 a project whose last pane was closed stays, empty (empty_project.rs), so this is for a window or Space nothing was opened in yet.
    /// WHY: it waits for the first setup, which opens a chat with the agent picked there. A box made behind it is one with the agent from before the pick, and stays in the sidebar as a second empty chat.
    pub(crate) fn islands_put_message_box(&mut self, cx: &mut Context<Self>) {
        // The box would take the Inbox's place; it comes once the strip is back.
        if self.islands_covered() {
            return;
        }
        let empty = self.islands.stage.as_ref().filter(|_| self.islands_on());
        let empty = empty.is_some_and(|stage| stage.read(cx).scene.lanes.list().is_empty());
        if !empty {
            self.islands.lanes.boxed = false;
        } else if !self.islands.lanes.boxed
            && self.gx_store_flow_chat_can_start()
            && self.gx_store_newest_start().is_none()
            && !self.in_first_setup()
        {
            self.islands.lanes.boxed = true;
            // A new chat of a Space without projects is at Home, so going to look at one would lead
            // straight there.
            let scope = self.gx_store_flow_scope();
            let list = self.gx_store_flow_list();
            let any = scope.has_home() || list.is_some_and(|list| !scope.is_empty(&list));
            // Nor does it take the window to another workspace, whose chats without a project it
            // would be among.
            let project = self.gx_store_flow_project_to_start_in();
            // Nor among the panes of a project the Space doesn't have: Home of a workspace without
            // such chats got a new one there with every click.
            let here = |project: &ProjectKey| {
                self.foreign_workspace_of_project(project).is_none()
                    && self.gx_store_flow_space_shows(project)
            };
            if any && project.as_ref().is_none_or(here) {
                self.gx_store_start_flow_chat_for(false, cx);
            }
        }
    }

    /// What was just started (by the setup, or picked in an empty pane) is on its way, so the empty
    /// strip needs no message box.
    pub(crate) fn islands_expect_chat(&mut self) {
        self.islands.lanes.boxed = true;
    }

    /// With nothing open: whether its message box is on the way. The first chat of an agent takes
    /// a few seconds, in which gxserver looks at the agent's hooks.
    pub(super) fn islands_chat_comes(&self) -> bool {
        !self.islands.lanes.boxed || self.gx_store_flow_chat_comes()
    }
}
