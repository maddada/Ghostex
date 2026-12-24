//! Whose browser sign-ins a page opens with when its Space has a choice (Ghostex Flow, Accounts and
//! connectors): the Space's own, or those of a browser profile the user made. In Flow a page is in
//! the Space of its lane (islands/page_sign_ins.rs); in Classic, which has no lanes, in its
//! project's, which this computer's gxserver works out. Nothing here changes a page while Flow is
//! off in Settings or while its Space has no choice.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! Only pages on the Default profile follow their Space, as only those follow the workspace (CDXC:Browser 2026-10-09 in app/workspace_browser.rs): a profile someone picked for a page stays. A page has the sign-ins it started with until it starts again, so the first answer after the app opened, which the restored pages don't wait for, starts the ones again that turn out to have others.

use std::collections::HashMap;

use ghostex_gx_core::flow_lanes::{FlowBrowser, FlowHeld};
use ghostex_gx_core::{ChangeSummary, ProjectKey};
use serde_json::{Value, json};

use super::rpc::gx_rpc;
use crate::GhostexGpuiApp;
use crate::app::model::{BrowserProfileId, BrowserTabId};

#[derive(Default)]
pub(crate) struct FlowSignInsHost {
    /// By project of this computer, only those whose Space has a choice; `None` until read.
    projects: Option<HashMap<String, FlowBrowser>>,
    asked: bool,
    /// Someone here picked others for a Space, so the pages that run start again with them.
    picked: bool,
}

impl GhostexGpuiApp {
    /// The CEF profile a page of `project` opens with because of its Space, when it has a choice.
    pub(crate) fn space_page_profile_of_project(&self, project: &str) -> Option<String> {
        let projects = self.gx_store.flow_sign_ins.projects.as_ref()?;
        let project = ProjectKey::parse_workspace_project_id(project.trim())
            .filter(|project| project.machine.is_local())?;
        self.space_page_profile(projects.get(&project.project_id)?)
    }

    /// The same for a page in `lane`. `None` too for a lane outside every Space.
    pub(crate) fn space_page_profile_of_lane(&self, lane: &str) -> Option<String> {
        self.space_page_profile(&self.gx_store_flow_holds_of(lane)?.browser)
    }

    fn space_page_profile(&self, sign_ins: &FlowBrowser) -> Option<String> {
        match sign_ins {
            FlowBrowser::Shared => None,
            FlowBrowser::Own(space) => Some(own_profile(space)),
            FlowBrowser::Profile(held) => {
                let profile = BrowserProfileId(held.id.parse().ok()?);
                // Made on another computer, or deleted since.
                let known = self.browser_profiles.contains_profile(profile);
                known.then(|| profile.cef_profile_string())
            }
        }
    }

    /// What the sign-ins of a project's pages are called, when they are its Space's choice.
    pub(crate) fn space_sign_ins_name(&self, project: &str) -> Option<String> {
        self.space_page_profile_of_project(project)?;
        let project = ProjectKey::parse_workspace_project_id(project.trim())?;
        match self
            .gx_store
            .flow_sign_ins
            .projects
            .as_ref()?
            .get(&project.project_id)?
        {
            FlowBrowser::Own(space) => {
                let spaces = self.gx_store_flow_spaces().into_iter();
                let mut named = spaces.filter(|tile| tile.space.id == *space);
                Some(
                    named
                        .next()
                        .map_or_else(|| "its Space".to_string(), |tile| tile.space.name),
                )
            }
            FlowBrowser::Profile(held) => {
                let profile = BrowserProfileId(held.id.parse().ok()?);
                Some(self.browser_profiles.label(profile))
            }
            FlowBrowser::Shared => None,
        }
    }

    /// Reads them once Flow is on in Settings, and again when a project may be in another Space.
    pub(super) fn gx_store_follow_sign_ins(
        &mut self,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.islands_offered() {
            self.gx_store.flow_sign_ins = FlowSignInsHost::default();
            return;
        }
        let host = &self.gx_store.flow_sign_ins;
        let some = host.projects.as_ref().is_some_and(|all| !all.is_empty());
        if !host.asked || (some && changes.side_state.any()) {
            self.gx_store_read_sign_ins(cx);
        }
    }

    /// Flow's own window reads them with its lanes (flow_lanes.rs).
    pub(super) fn gx_store_read_sign_ins(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.islands_offered() {
            return;
        }
        self.gx_store.flow_sign_ins.asked = true;
        cx.spawn(async move |this, cx| {
            if let Ok(answer) = gx_rpc(None, "/api/readFlowLanes", json!({})).await {
                let _ = this.update(cx, |this, cx| this.gx_store_sign_ins_read(&answer, cx));
            }
        })
        .detach();
    }

    pub(super) fn gx_store_sign_ins_read(&mut self, answer: &Value, cx: &mut gpui::Context<Self>) {
        let Some(projects) = answer.get("signIns").and_then(Value::as_object) else {
            return;
        };
        let projects = projects
            .iter()
            .filter_map(|(project, value)| Some((project.clone(), sign_ins_from(value)?)))
            .collect();
        let first = self.gx_store.flow_sign_ins.projects.is_none();
        let picked = std::mem::take(&mut self.gx_store.flow_sign_ins.picked);
        let all: Vec<String> = match first || picked {
            true => {
                let here = self.browser_tabs_project_id.clone().into_iter();
                let parked = self.parked_browser_tabs_by_project.keys().cloned();
                here.chain(parked).collect()
            }
            false => Vec::new(),
        };
        let profiles = |this: &Self| -> Vec<Option<String>> {
            let profile = |project: &String| this.space_page_profile_of_project(project);
            all.iter().map(profile).collect()
        };
        let before = profiles(self);
        self.gx_store.flow_sign_ins.projects = Some(projects);
        let after = profiles(self);
        let changed = all
            .iter()
            .zip(before.into_iter().zip(after))
            .filter(|(_, (before, after))| before != after)
            .map(|(project, _)| project.clone())
            .collect::<Vec<_>>();
        self.restart_browser_pages_of(&changed, cx);
    }

    /// The sign-ins of `space` were just picked here: its pages open with them now.
    pub(crate) fn gx_store_sign_ins_picked(&mut self, space: &str, cx: &mut gpui::Context<Self>) {
        self.gx_store.flow_sign_ins.picked = true;
        self.restart_island_pages_of(space, cx);
    }

    /// Starts the pages on the Default profile again that today's window runs of these projects, so
    /// they open with the sign-ins they have now.
    pub(crate) fn restart_browser_pages_of(
        &mut self,
        projects: &[String],
        cx: &mut gpui::Context<Self>,
    ) {
        let default = BrowserProfileId::default_profile();
        for project in projects {
            let Some(tabs) = self.browser_tabs_of(project) else {
                continue;
            };
            let follows = tabs
                .tabs
                .iter()
                .filter(|tab| tab.profile_id == default && tab.remote_machine_id.is_none());
            let follows: Vec<BrowserTabId> = follows.map(|tab| tab.id).collect();
            if self.browser_tabs_project_id.as_deref() == Some(project) {
                for tab in follows {
                    self.remove_browser_surface(tab, cx);
                }
                self.sync_active_browser_tab_surface(cx);
            } else {
                for tab in follows {
                    self.sleep_parked_browser_tab(project, tab, cx);
                }
            }
        }
    }
}

/// A profile of the disk-backed kind workspaces have, under a name no workspace gets.
fn own_profile(space: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = hex::encode(Sha256::digest(space.as_bytes()));
    format!("workspace-space-{}", &digest[..24])
}

fn sign_ins_from(value: &Value) -> Option<FlowBrowser> {
    if let Some(space) = value.get("own").and_then(Value::as_str) {
        return Some(FlowBrowser::Own(space.to_string()));
    }
    let profile = value.get("profile")?;
    let held: FlowHeld = serde_json::from_value(profile.clone()).ok()?;
    Some(FlowBrowser::Profile(held))
}
