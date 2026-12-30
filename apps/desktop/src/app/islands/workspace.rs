//! The window's workspace goes along with the strip: whoever swipes, or walks with the keys, to a
//! project of another workspace that is open here has that workspace in the sidebar from then on.
//!
//! CDXC:Islands 2026-12-29 DECISION:
//! User, on a swipe to a project of another workspace that is open here, picked "The window goes along": it goes through and stays, and the sidebar changes with it, as after a click on the workspace's button. Before, it came to rest there and went back by itself.
//! WHY: the strip had that project because it is open in this window, and the rule that a window never shows a project outside its workspace (workspace_windows/workspace_landing.rs) took the window back. The rule still holds, for the window changes its workspace now. The opposite swipe has to lead back, so what the user came from stays in the strip while they only go along it. The decision of 2026-12-24 (flow.rs `islands_rows`) stands between the Spaces of one workspace. Nothing else changes the workspace: a Space with nothing open is an empty strip.

use ghostex_gx_core::{HOME_SPACE_ID, OTHER_SPACE_ID, ProjectKey};
use ghostex_islands_core::{ContentId, Lane, LaneId};
use gpui::{App, Context};

use crate::GhostexGpuiApp;
use crate::app::gx_store::flow_lanes::{GHOSTEX_AI_STRIP, NO_PROJECT_STRIP};

impl GhostexGpuiApp {
    fn islands_strip_in_view(&self, cx: &App) -> Option<LaneId> {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on())?;
        let scene = &stage.read(cx).scene;
        let lane = scene.lanes.current().filter(|_| !scene.in_overview())?;
        Some(lane.id)
    }

    /// The strip the window opens at is where it is, not where someone went.
    pub(super) fn islands_note_first_strip(&mut self, cx: &App) {
        if self.islands.rested_at.is_none() {
            self.islands_strip_is_here(cx);
        }
    }

    /// The strip in view is there for the workspace the window shows, as after a Space was picked.
    /// Only going along the strip by hand takes the window to another one.
    pub(super) fn islands_strip_is_here(&mut self, cx: &App) {
        self.islands.rested_at = self.islands_strip_in_view(cx);
    }

    pub(crate) fn islands_went_to_another_strip(&self, cx: &App) -> bool {
        let here = self.islands_strip_in_view(cx);
        here.is_some() && here != self.islands.rested_at
    }

    /// The strip came to rest and is drawn there. Where that is a project of another workspace, or
    /// that one's chats without a project, the window shows that workspace, with the Space they are in.
    pub(crate) fn islands_take_workspace_along(&mut self, cx: &mut Context<Self>) {
        if !self.islands_went_to_another_strip(cx) {
            return;
        }
        let here = self.islands_strip_in_view(cx);
        let before = std::mem::replace(&mut self.islands.rested_at, here);
        let Some((here, workspace)) =
            here.and_then(|here| Some((here, self.workspace_to_go_to(here, cx)?)))
        else {
            return;
        };
        let (mut project, mut chat) = (None, None);
        if let Some(lane) = before.and_then(|before| self.strip_of(before, cx)) {
            project = self.projects_of_strip(lane).into_iter().next();
            // With a page in front it is the chat the user was in before.
            let contents = Self::contents_of_strip(lane);
            let last = self.islands.last_chats.get(&lane.id).map(|(chat, _)| *chat);
            let last = last.filter(|chat| contents.contains(chat));
            let first = contents.first().copied().into_iter().chain(last);
            let ids = first.chain(contents.iter().copied());
            let mut chats = ids.filter_map(|id| self.islands.contents.key(id));
            chat = chats.next().cloned();
        }
        if let Some((stage, before)) = self.islands.stage.clone().zip(before) {
            stage.update(cx, |stage, _| stage.scene.keep_way_back(before));
        }
        self.window_workspace_goes_along(&workspace, project.as_ref(), chat.as_ref(), cx);
        self.show_space_of_strip(here, cx);
        self.islands_follow_project(cx);
        // A page or a view has no row to select, and neither has a strip nothing has the focus in.
        self.islands_sidebar_shows_whose_page(cx);
        self.settle_routed_window_workspace(cx);
    }

    /// The window shows another workspace and has no chat to open there: the strip goes to what is
    /// open of it, or is empty.
    pub(crate) fn islands_land(&mut self, cx: &mut Context<Self>) {
        if self.islands_on() {
            self.islands_show_space(cx);
        }
    }

    /// The user picked a Space and the strip stays where it is: only what they came from leaves it.
    pub(crate) fn islands_end_walk(&mut self, cx: &mut Context<Self>) {
        if let Some(stage) = &self.islands.stage {
            stage.update(cx, |stage, _| stage.scene.end_walk());
        }
        self.islands_follow_lanes(cx);
    }

    /// The workspace of a strip when the window shows another one.
    fn workspace_to_go_to(&self, strip: LaneId, cx: &App) -> Option<String> {
        let flow = self.islands.lanes.flow(strip)?;
        let mut projects = self
            .projects_of_strip(self.strip_of(strip, cx)?)
            .into_iter();
        // The loose chats of several workspaces share one strip, and the one in front counts.
        if at_home(flow) {
            return self.foreign_workspace_of_project(&projects.next()?);
        }
        // The sidebar has only the projects of the workspace it shows, and those are at home here.
        if self.gx_store_flow_list()?.lane(flow).is_some() {
            return None;
        }
        projects.find_map(|project| self.foreign_workspace_of_project(&project))
    }

    /// Picks the Space that lists `strip`, unless the picked one does: Home for the chats without a
    /// project, Other for a project that is in none.
    fn show_space_of_strip(&mut self, strip: LaneId, cx: &mut Context<Self>) {
        let Some(strip) = self.islands.lanes.flow(strip) else {
            return;
        };
        let loose = at_home(strip);
        let scope = self.gx_store_flow_scope();
        let list = self.gx_store_flow_list();
        let listed = match loose {
            true => scope.has_home(),
            false => list.is_some_and(|list| scope.holds(&list, strip)),
        };
        if listed {
            return;
        }
        // A project of another computer can be in a Space that only that one has.
        let spaces = &self.gx_store.sidebar_list.view().spaces;
        let space = self.gx_store_flow_space_of(strip).map(|space| space.id);
        let space = space.filter(|id| spaces.iter().any(|space| space.id == *id));
        let space = space.as_deref().unwrap_or(match loose {
            true => HOME_SPACE_ID,
            false => OTHER_SPACE_ID,
        });
        self.gx_store_return_to_workspace_space(Some(space), cx);
    }

    fn strip_of<'a>(&self, strip: LaneId, cx: &'a App) -> Option<&'a Lane> {
        let stage = self.islands.stage.as_ref()?.read(cx);
        stage.scene.lanes.all().find(|lane| lane.id == strip)
    }

    /// What is open in a strip, the focused one first.
    fn contents_of_strip(lane: &Lane) -> Vec<ContentId> {
        let focused = lane.focused().map(|tile| tile.content().id);
        let mut open: Vec<ContentId> = lane.contents().map(|content| content.id).collect();
        open.sort_by_key(|id| Some(*id) != focused);
        open
    }

    /// The projects a strip is about, that of the focused pane first: the window has to be in that one's
    /// workspace, also for a chat brought here from another project's strip. What the sidebar last
    /// said comes after what is open (empty_project.rs).
    fn projects_of_strip(&self, lane: &Lane) -> Vec<ProjectKey> {
        let contents = Self::contents_of_strip(lane).into_iter();
        let open = contents.filter_map(|id| self.project_of_content(id));
        let of = self.islands.lanes.of.get(&lane.id).into_iter().flatten();
        let mut projects: Vec<ProjectKey> = open.chain(of.cloned()).collect();
        if projects.is_empty() && self.islands.lanes.flow(lane.id) == Some(NO_PROJECT_STRIP) {
            projects.extend(self.gx_store_no_project());
        }
        projects
    }

    /// Whether a strip is about a project of another workspace.
    pub(super) fn strip_is_elsewhere(&self, lane: &Lane) -> bool {
        let mut projects = self.projects_of_strip(lane).into_iter();
        projects.any(|project| self.foreign_workspace_of_project(&project).is_some())
    }

    fn project_of_content(&self, id: ContentId) -> Option<ProjectKey> {
        let contents = &self.islands.contents;
        // A side chat is where its main chat is.
        if let Some(session) = contents.opener(id).or_else(|| contents.key(id)) {
            return Some(session.project_key());
        }
        let page = contents.page(id).map(|page| page.project.as_str());
        let of_view = || contents.view(id)?.project.as_deref();
        ProjectKey::parse_workspace_project_id(page.or_else(of_view)?)
    }
}

/// The chats without a project and Ghostex AI, which stand at Home.
fn at_home(strip: &str) -> bool {
    [NO_PROJECT_STRIP, GHOSTEX_AI_STRIP].contains(&strip)
}
