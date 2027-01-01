//! Whose sign-ins a page in the strip opens with: those of its lane's Space when that has a choice
//! (gx_store/flow_sign_ins.rs), otherwise the ones it has in today's window.

use ghostex_islands_core::ContentId;
use gpui::{App, Context};

use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::model::BrowserProfileId;

/// Where a page is, as far as its sign-ins go.
enum PagePlace {
    Lane(String),
    /// In a lane the sidebar has not, or in none: no Space.
    Loose,
    /// An agent opened it, and no island shows it yet.
    Unseen,
}

impl GhostexGpuiApp {
    /// `None` until the lanes are read: a page keeps the sign-ins it starts with.
    pub(super) fn island_page_sign_ins(
        &self,
        page: &PageKey,
        profile: BrowserProfileId,
        cx: &App,
    ) -> Option<String> {
        self.gx_store_flow_list()?;
        let here = self.browser_tabs_project_id.as_deref() == Some(&page.project);
        if profile == BrowserProfileId::default_profile() {
            let space = match self.place_of_page(page, cx) {
                PagePlace::Lane(lane) => self.sign_ins_of_strip(&lane),
                PagePlace::Loose => None,
                PagePlace::Unseen => self.space_page_profile_of_project(&page.project),
            };
            if space.is_some() {
                return space;
            }
        }
        Some(if here {
            self.browser_project_workspace_profile(profile)
        } else {
            self.parked_project_workspace_profile(&page.project, profile)
        })
    }

    /// gxserver says which sign-ins the pages of a project of this computer have: they may be the
    /// ones they had in a lane (server/src/flow_lanes/kept_spaces.rs).
    fn sign_ins_of_strip(&self, strip: &str) -> Option<String> {
        let list = self.gx_store_flow_list()?;
        let project = list.lane(strip).filter(|lane| !lane.own);
        let project = project.and_then(|lane| self.gx_store_flow_lane_project(lane));
        match project.filter(|project| project.machine.is_local()) {
            Some(project) => self.space_page_profile_of_project(&project.to_workspace_project_id()),
            None => self.space_page_profile_of_lane(strip),
        }
    }

    fn place_of_page(&self, page: &PageKey, cx: &App) -> PagePlace {
        let stage = self.islands.stage.as_ref();
        let place = self.islands.contents.id_of_page(page).and_then(|id| {
            let lanes = &stage?.read(cx).scene.lanes;
            Some(lanes.place(id)?.lane)
        });
        let Some(lane) = place else {
            return PagePlace::Unseen;
        };
        let lane = self.islands.lanes.flow(lane);
        let list = self.gx_store_flow_list();
        match lane.filter(|lane| list.is_some_and(|list| list.lane(lane).is_some())) {
            Some(lane) => PagePlace::Lane(lane.to_string()),
            None => PagePlace::Loose,
        }
    }

    /// Starts the pages on the Default profile again that run in a lane of `space`, so they open
    /// with the sign-ins just picked for it.
    pub(crate) fn restart_island_pages_of(&mut self, space: &str, cx: &mut Context<Self>) {
        let of_space = |id: &ContentId| {
            let page = self.islands.contents.page(*id)?;
            let tab = self.island_page_tab(page)?;
            let follows = tab.remote_machine_id.is_none()
                && tab.profile_id == BrowserProfileId::default_profile();
            let PagePlace::Lane(lane) = self.place_of_page(page, cx) else {
                return None;
            };
            self.gx_store_flow_holds_of(&lane)?;
            let its = self.gx_store_flow_space_of(&lane)?;
            (follows && its.id == space).then_some(*id)
        };
        let pages: Vec<ContentId> = self.islands.pages.keys().filter_map(of_space).collect();
        for id in pages {
            self.sleep_island_page(id, cx);
        }
        self.islands_reconcile(cx);
    }
}
