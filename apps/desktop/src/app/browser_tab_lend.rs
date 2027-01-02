//! Lend to Agent: the Browser toolbar's button hands the tab on screen to one running session on
//! this computer, the row under the toolbar says which agent is using it, and Take back ends it.
//!
//! The app is the only place a lend exists (it owns the tabs): `listBrowserPages` adds the lent tab
//! for that agent alone (browser_agent_pages.rs), which is what lets its browser tools and its
//! session token reach the tab; gxserver tells the agent the page id and, on Take back, ends its open
//! sockets to the tab (server/src/browser_tab_lends.rs). Runtime only, like the pages it names: a
//! restart of the app ends every lend.
//!
//! CDXC:Browser 2026-12-08 DECISION:
//! User (W400, picked "Lend this tab to an agent"): a Lend to Agent button in the browser bar picks a session; that agent drives this exact tab, with the user's logins, and the tab says which agent is using it until the user takes it back. One tab per agent and one agent per tab: lending a tab to another agent, or another tab to the same agent, takes the earlier lend back first.
//! SEE-ALSO: server/src/browser_tab_lends.rs (telling the agent, ending its sockets), server/src/server/cef_devtools_scope.rs (`project_page_ids`), server/src/ghostex_cli/browser_mcp/agent_pages.rs (a lent page is the one the tools drive).

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;
use serde_json::json;

use crate::app::browser_agent_pages::AgentBrowserPage;
use crate::app::consts::*;
use crate::app::context_menu::GpuiContextMenu;
use crate::app::core::*;
use crate::app::helpers::agents_hub::workspace_tab_visuals::*;
use crate::app::helpers::browser::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::sidebar::env_and_bridge::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::app_modal_kind::*;
use crate::app::model::browser_tabs::types::*;

/// The most sessions the Lend to Agent menu lists.
const LEND_MENU_SESSIONS: usize = 15;

/// One Browser tab the user lent to an agent session.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BrowserTabLend {
    /// The project whose Browser holds the tab.
    pub(crate) project_id: String,
    pub(crate) tab_id: BrowserTabId,
    /// The agent session, as `server:project:session`.
    pub(crate) agent_ref: String,
    /// The session's name when it was lent, for the row under the toolbar.
    pub(crate) agent_title: String,
    /// The agent's icon key (`gpui_sidebar_agent_icon`).
    pub(crate) agent_icon: Option<&'static str>,
}

/// A session the menu offers: a running coordinator or main session of the tab's project.
#[derive(Clone, Debug)]
struct LendCandidate {
    agent_ref: String,
    title: String,
    agent_icon: Option<&'static str>,
}

impl GhostexGpuiApp {
    /// The lend of `tab_id` in `project_id`'s Browser, if it is lent.
    pub(crate) fn browser_tab_lend(
        &self,
        project_id: &str,
        tab_id: BrowserTabId,
    ) -> Option<&BrowserTabLend> {
        self.browser_tab_lends
            .iter()
            .find(|lend| lend.project_id == project_id && lend.tab_id == tab_id)
    }

    /// The tab lent to `agent_ref`, as `listBrowserPages` lists it, while that tab still exists.
    pub(crate) fn lent_browser_page_for_agent(
        &self,
        agent_ref: &str,
        cx: &gpui::App,
    ) -> Option<(String, AgentBrowserPage)> {
        let lend = self
            .browser_tab_lends
            .iter()
            .find(|lend| lend.agent_ref == agent_ref)?;
        let page = self.browser_tab_page(&lend.project_id, lend.tab_id, cx)?;
        Some((lend.project_id.clone(), page))
    }

    /// The tab on screen in `pane_id` and its project, when that is a Browser tab of a project.
    fn browser_pane_tab(&self, pane_id: BrowserPaneId) -> Option<(String, BrowserTabId)> {
        let project_id = self.browser_tabs_project_id.clone()?;
        let tab = self.browser_tabs.active_tab_for_pane(pane_id)?;
        Some((project_id, tab.id))
    }

    /// The DevTools page of the tab on screen in `pane_id`, `None` while it has no page.
    fn browser_pane_target_id(&self, pane_id: BrowserPaneId, cx: &gpui::App) -> Option<String> {
        self.browser_surface_for_pane(pane_id)
            .and_then(|surface| surface.read(cx).devtools_target_id().map(str::to_string))
    }

    /// Whether the Lend to Agent button can lend the tab in `pane_id`: it has a page.
    pub(crate) fn browser_pane_can_lend(&self, pane_id: BrowserPaneId, cx: &gpui::App) -> bool {
        self.browser_pane_tab(pane_id).is_some()
            && self.browser_pane_target_id(pane_id, cx).is_some()
    }

    /// The running coordinator and main sessions of the tab's own project on this computer, the
    /// most recently active first: never a coordinator's thread or a lead's worker.
    ///
    /// CDXC:Browser 2026-12-09 DECISION:
    /// User (W114, on PR #1470): "please only show the name of coordinator or main sessions of the same project the tab is part of. dont show worker sessions also." Supersedes the 2026-12-08 list of every running session on this computer.
    fn browser_lend_candidates(&self, project_id: &str) -> Vec<LendCandidate> {
        let home = crate::app::gx_chat::session_directory::home_server();
        if home.is_empty() {
            return Vec::new();
        }
        let prefix = format!("{home}:");
        // A worker: a coordinator's thread (also one whose coordinator is on another computer) or
        // a session reporting to a lead. A coordinator that is also a thread stays.
        let workers: std::collections::HashSet<String> = self
            .gx_store
            .core
            .presentation()
            .loaded(&ghostex_gx_core::MachineId::Local)
            .map(|loaded| {
                loaded
                    .server_sessions()
                    .filter(|session| {
                        session.project_id == project_id
                            && session.coordinator_role.as_deref() != Some("coordinator")
                            && (session.coordinator_role.as_deref() == Some("thread")
                                || session.started_by_coordinator
                                || session.lead_session_id.is_some())
                    })
                    .map(|session| session.session_id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let (_, sessions) = crate::app::gx_chat::session_directory::current();
        let mut candidates: Vec<(String, LendCandidate)> = sessions
            .iter()
            .filter(|session| {
                session.global_ref.starts_with(&prefix)
                    && session.project_id == project_id
                    && !workers.contains(&session.session_id)
                    && !session.offline
                    && session.lifecycle_state == "running"
            })
            .map(|session| {
                (
                    session.active_at.clone(),
                    LendCandidate {
                        agent_ref: session.global_ref.clone(),
                        title: if session.title.trim().is_empty() {
                            session.agent_name.clone()
                        } else {
                            session.title.clone()
                        },
                        agent_icon: if session.coordinator {
                            Some(COORDINATOR_AGENT_ICON)
                        } else {
                            gpui_sidebar_agent_icon(Some(session.agent_id.as_str()))
                        },
                    },
                )
            })
            .collect();
        candidates.sort_by(|(left_at, _), (right_at, _)| right_at.cmp(left_at));
        candidates
            .into_iter()
            .map(|(_, candidate)| candidate)
            .take(LEND_MENU_SESSIONS)
            .collect()
    }

    /// The Lend to Agent menu: the project's running coordinator and main sessions, the one using
    /// this tab ticked.
    pub(crate) fn show_browser_lend_menu(
        &mut self,
        pane_id: BrowserPaneId,
        trigger_bounds: gpui::Bounds<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((project_id, tab_id)) = self.browser_pane_tab(pane_id) else {
            return;
        };
        let current = self
            .browser_tab_lend(&project_id, tab_id)
            .map(|lend| lend.agent_ref.clone());
        let candidates = self.browser_lend_candidates(&project_id);
        let app = cx.entity().downgrade();
        let mut menu = GpuiContextMenu::new();
        if candidates.is_empty() {
            menu = menu.menu_with_callback("No running agents in this project", true, |_, _| {});
        }
        for candidate in candidates {
            let checked = current.as_deref() == Some(candidate.agent_ref.as_str());
            let icon = candidate.agent_icon.and_then(workspace_tab_agent_icon_path);
            let app = app.clone();
            let chosen = candidate.clone();
            menu = menu.menu_with_icon_check_callback(
                candidate.title.clone(),
                icon,
                checked,
                move |_, cx| {
                    let chosen = chosen.clone();
                    let _ = app.update(cx, |this, cx| {
                        this.lend_browser_pane_tab(pane_id, chosen, cx);
                    });
                },
            );
        }
        // CDXC:Boosts 2026-12-09 DECISION:
        // User (Q998, picked "Add a Use your own Chrome… row to the Lend to Agent menu"): "dont show the command there. just open settings to opencode browse in settings please". The row opens Settings > Browser Use at OpenCode Browse, which says whether it is set up and types its commands into a terminal (tabs/integrations/open_code_browse.rs).
        let app = app.clone();
        menu = menu.separator().menu_with_callback(
            "Use your own Chrome…",
            false,
            move |window, cx| {
                let _ = app.update(cx, |this, cx| {
                    this.open_gpui_settings_open_code_browse(Some(window), cx);
                });
            },
        );
        menu.toggle_below(trigger_bounds, window, cx);
    }

    /// Settings > Browser Use, scrolled to OpenCode Browse (the Lend to Agent menu's last row).
    fn open_gpui_settings_open_code_browse(
        &mut self,
        window: Option<&mut gpui::Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = json!({
            "initialTab": "browserUse",
            "initialSection": "openCodeBrowse",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    /// Lends the tab on screen in `pane_id` to `candidate` and tells the agent.
    fn lend_browser_pane_tab(
        &mut self,
        pane_id: BrowserPaneId,
        candidate: LendCandidate,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((project_id, tab_id)) = self.browser_pane_tab(pane_id) else {
            return;
        };
        let Some(page_id) = self.browser_pane_target_id(pane_id, cx) else {
            return;
        };
        if self
            .browser_tab_lend(&project_id, tab_id)
            .is_some_and(|lend| lend.agent_ref == candidate.agent_ref)
        {
            return;
        }
        // One agent per tab, one tab per agent.
        let earlier: Vec<BrowserTabLend> = self
            .browser_tab_lends
            .iter()
            .filter(|lend| {
                (lend.project_id == project_id && lend.tab_id == tab_id)
                    || lend.agent_ref == candidate.agent_ref
            })
            .cloned()
            .collect();
        for lend in earlier {
            self.take_back_browser_tab(&lend.project_id, lend.tab_id, cx);
        }
        let (url, title) = self
            .browser_tabs
            .active_tab_for_pane(pane_id)
            .map(|tab| (tab.url.clone(), tab.display_title()))
            .unwrap_or_default();
        let lend = BrowserTabLend {
            project_id,
            tab_id,
            agent_ref: candidate.agent_ref.clone(),
            agent_title: candidate.title.clone(),
            agent_icon: candidate.agent_icon,
        };
        self.browser_tab_lends.push(lend.clone());
        cx.notify();
        let params = json!({
            "agentSessionRef": candidate.agent_ref,
            "pageId": page_id,
            "title": title,
            "url": url,
        });
        cx.spawn(async move |this, cx| {
            let answer = crate::app::gx_store::gx_rpc(None, "/api/lendBrowserTab", params).await;
            if let Err(error) = answer {
                // The agent was never told: the lend is undone, so the tab never sits lent to an
                // agent that doesn't know it.
                let _ = this.update(cx, |this, cx| {
                    this.browser_tab_lends.retain(|kept| *kept != lend);
                    this.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Tab not lent",
                        &format!(
                            "{} could not be told about this tab: {error}",
                            lend.agent_title
                        ),
                        cx,
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Takes the lent tab back: the agent's tools stop reaching it and its open sockets to it end.
    pub(crate) fn take_back_browser_tab(
        &mut self,
        project_id: &str,
        tab_id: BrowserTabId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(index) = self
            .browser_tab_lends
            .iter()
            .position(|lend| lend.project_id == project_id && lend.tab_id == tab_id)
        else {
            return;
        };
        let lend = self.browser_tab_lends.remove(index);
        let page = self.browser_tab_page(project_id, tab_id, cx);
        cx.notify();
        let Some(page_id) = page.as_ref().and_then(|page| page.target_id.clone()) else {
            // No page left to reach: nothing of the agent's can still be open on it.
            return;
        };
        let params = json!({
            "agentSessionRef": lend.agent_ref,
            "pageId": page_id,
            "url": page.map(|page| page.url).unwrap_or_default(),
        });
        cx.spawn(async move |_, _| {
            let _ = crate::app::gx_store::gx_rpc(None, "/api/takeBackBrowserTab", params).await;
        })
        .detach();
    }

    /// The row under the toolbar of a lent tab: which agent is using it, and Take back.
    pub(crate) fn render_browser_lend_bar(
        &self,
        leaf: &BrowserLeaf,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let project_id = self.browser_tabs_project_id.clone()?;
        let tab_id = leaf.tab_group.active_tab_id()?;
        let lend = self.browser_tab_lend(&project_id, tab_id)?;
        let element_id_suffix = format!("{}-{}", leaf.pane_id.0, tab_id.0);
        let icon = lend
            .agent_icon
            .and_then(workspace_tab_agent_icon_path)
            .unwrap_or(BROWSER_ICON_LEND);
        let message = format!("{} is using this tab", lend.agent_title);
        Some(
            h_flex()
                .id(format!("ghostex-gpui-browser-lend-bar-{element_id_suffix}"))
                .flex_shrink_0()
                .w_full()
                .h(px(BROWSER_MEDIA_PERMISSION_BAR_HEIGHT))
                .items_center()
                .gap(px(8.0))
                .px(px(BROWSER_TOOLBAR_HORIZONTAL_PADDING))
                .bg(browser_toolbar_background())
                .border_b_1()
                .border_color(chrome_color(0x252525, 0xd4d4d4))
                .child(titlebar_svg_icon(
                    icon,
                    15.0,
                    browser_toolbar_button_icon_color(),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.5))
                        .text_color(chrome_ink().opacity(0.88))
                        .child(message),
                )
                .child(crate::app::media_permission_bar::page_bar_button(
                    format!("ghostex-gpui-browser-lend-take-back-{element_id_suffix}"),
                    "Take back",
                    false,
                    move |this, _window, cx| {
                        this.take_back_browser_tab(&project_id, tab_id, cx);
                    },
                    cx,
                ))
                .into_any_element(),
        )
    }
}
