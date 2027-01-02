//! Pages opened while the window shows Islands: from a link in a chat or a terminal, by a page, by an
//! agent (`ghostex browser open`) or new. Each is an island right of what it came from, where
//! today's window goes to its Browser; one a page opened is a tab behind that page, and one from a
//! chat a tab where the strip has a page open.

use ghostex_gx_core::{MachineId, SessionKey};
use ghostex_islands_core::{AutoShowPlace, Content, ContentId, LaneId, Row};
use gpui::{App, Context, Window};

use super::chats::workspace_project_id;
use super::page_bar::{PageAsked, PageWish};
use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::helpers::browser::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::browser_sites::*;
use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::helpers::titlebar::urls_and_sessions::*;
use crate::app::model::browser_tabs::runtime_policy::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::titlebar_mode::*;
use crate::app::workspace_events::link_needs_system_browser;
use crate::cef;

/// Where a page opens.
pub(super) enum Near {
    /// Right of this, or of the focused island when it is not open.
    Island(Option<ContentId>),
    /// In a tab behind this page, which opened it.
    Tab(ContentId),
    /// In a tab behind `page`, opened by `from`: the chat whose link it is, when that is in the
    /// strip.
    Beside {
        page: ContentId,
        from: Option<ContentId>,
    },
    /// In this lane, which may have nothing open yet, with the order of all.
    Lane(Row, Vec<LaneId>),
}

impl GhostexGpuiApp {
    /// Takes a page that today's window would open in its Browser. `false` when this window shows
    /// that one, or nothing says whose project the page is of.
    pub(crate) fn islands_open_link(
        &mut self,
        message: &GpuiSidebarOpenBrowserUrlMessage,
        cx: &mut Context<Self>,
    ) -> bool {
        self.islands_on() && self.islands_take_link(message, Near::Island(None), cx)
    }

    /// The same for a link of a session, which goes beside it, or in its lane when it is not open.
    pub(crate) fn islands_open_session_link(
        &mut self,
        message: &GpuiSidebarOpenBrowserUrlMessage,
        session: &SessionKey,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.islands_on() {
            return false;
        }
        let mut message = message.clone();
        message.project_id = Some(workspace_project_id(session));
        if link_needs_system_browser(&message, session.machine.remote_id()) {
            if let Some(url) = normalize_address(&message.url) {
                let _ = gpui_open_external_http_url(&url);
            }
            return true;
        }
        let near = self.near_session(session, cx);
        self.islands_take_link(&message, near, cx)
    }

    fn near_session(&mut self, session: &SessionKey, cx: &mut Context<Self>) -> Near {
        if let Some(island) = self.islands.contents.id_of(session) {
            return Near::Island(Some(island));
        }
        if self.gx_store.core.presentation().session(session).is_none() {
            return Near::Island(None);
        }
        let (row, order) = self.islands_row_for(session, None, cx);
        Near::Lane(row, order)
    }

    fn islands_take_link(
        &mut self,
        message: &GpuiSidebarOpenBrowserUrlMessage,
        near: Near,
        cx: &mut Context<Self>,
    ) -> bool {
        let project = message.project_id.clone();
        let Some(project) = project.or_else(|| self.island_page_project()) else {
            return false;
        };
        if message.is_new_browser_tab() {
            self.islands_new_page(Some(project), cx);
        } else if let Some(url) = normalize_address(&message.url) {
            let machine = project_machine(&project);
            // One of the site that is open already is used again, wherever it is in the strip.
            let again =
                self.page_to_reuse(&project, machine.as_deref(), &url, message.reuse, &near, cx);
            let near = match again {
                Some(_) => near,
                None => self.near_open_browser(near, cx),
            };
            self.islands_open_page(project, url, message.reuse, near, true, cx);
        }
        true
    }

    /// Where a link of a chat or a terminal opens: behind the page used last in that strip.
    ///
    /// CDXC:Browser 2026-12-28 DECISION:
    /// User picked "As a tab in the open browser pane" for a link in a chat, over opening beside the chat and over a setting; without a page open in that project it is a new pane beside the chat, as before. Supersedes 2026-12-26, when links from chats always opened beside the chat.
    ///
    /// CDXC:Browser 2026-12-28 WHY:
    /// A page that is a tab of the chat's own pane is no place for it: the link would cover the chat it was clicked in.
    fn near_open_browser(&self, near: Near, cx: &App) -> Near {
        let Some(stage) = self.islands.stage.as_ref() else {
            return near;
        };
        let lanes = &stage.read(cx).scene.lanes;
        let by = match &near {
            Near::Island(by) => by.or(self.islands.focused),
            Near::Tab(_) | Near::Beside { .. } => return near,
            Near::Lane(..) => None,
        };
        // Not a link of a view; a page is fine only for an automatic --show.
        let contents = &self.islands.contents;
        let show_page = self.agent_show_press;
        if by.is_some_and(|by| {
            contents.key(by).is_none() && !(show_page && contents.page(by).is_some())
        }) {
            return near;
        }
        let own = by
            .filter(|by| !(show_page && contents.page(*by).is_some()))
            .and_then(|by| lanes.place(by))
            .map(|place| place.tile);
        let lane = self.lane_near(&near, cx).and_then(|lane| lanes.get(lane));
        let open = lane.into_iter().flat_map(|lane| lane.contents());
        let pages = open.map(|content| content.id).filter(|id| {
            let tile = lanes.place(*id).map(|place| place.tile);
            contents.page(*id).is_some() && tile != own
        });
        let used = &self.islands.by_use;
        let last = pages.max_by_key(|id| used.iter().position(|used| used == id));
        last.map_or(near, |page| Near::Beside { page, from: by })
    }

    /// The project a link is of that names none.
    pub(crate) fn islands_link_project(
        &self,
        message: &GpuiSidebarOpenBrowserUrlMessage,
    ) -> Option<String> {
        let named = message.from_quick_header || !self.islands_on();
        (!named).then(|| self.island_page_project()).flatten()
    }

    pub(crate) fn islands_reveal_agent_page(
        &mut self,
        project: &str,
        tab: BrowserTabId,
        agent: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let page = PageKey {
            project: project.to_string(),
            tab,
        };
        let stage = self.islands.stage.clone();
        let Some(stage) =
            stage.filter(|_| self.islands_on() && self.island_page_tab(&page).is_some())
        else {
            return false;
        };
        let current = stage.read(cx).scene.lanes.current().map(|lane| lane.id);
        let mut anchor = None;
        if let Some(chat) = session_of_agent(agent, project)
            .and_then(|session| self.islands.contents.id_of(&session))
        {
            let lane = stage
                .read(cx)
                .scene
                .lanes
                .place(chat)
                .map(|place| place.lane);
            if lane.is_some_and(|lane| Some(lane) != current) {
                return false;
            }
            anchor = lane.map(|_| chat);
        }
        if let Some(id) = self.islands.contents.id_of_page(&page) {
            let lane = stage.read(cx).scene.lanes.place(id).map(|place| place.lane);
            if lane.is_some_and(|lane| Some(lane) != current) {
                return false;
            }
            if lane.is_some() {
                self.islands_uncover();
                stage.update(cx, |stage, cx| stage.focus_content(id, cx));
                self.islands_reconcile(cx);
                cx.notify();
                return true;
            }
        }
        self.islands_uncover();
        let near = self.near_open_browser(Near::Island(anchor), cx);
        self.islands_put_page(page, near, true, cx);
        true
    }

    /// Whether an automatic show of `mode`'s view for `project` leaves the chat on screen: the
    /// chat with the keys and the destination pane fit in view together, or a new pane beside the
    /// chat does. `agent_page` names the page tab an agent asked to show.
    pub(crate) fn islands_auto_show_keeps_chat(
        &self,
        project: &str,
        mode: TitlebarMode,
        agent_page: Option<(BrowserTabId, &str)>,
        window: &Window,
        cx: &App,
    ) -> bool {
        let Some(stage) = self.islands.stage.as_ref().filter(|_| self.islands_on()) else {
            return true;
        };
        let stage = stage.read(cx);
        let lanes = &stage.scene.lanes;
        let Some(lane) = lanes.current() else {
            return true;
        };
        let chat = self.island_chat_with_composer_focus(window, cx);
        let place = match mode {
            TitlebarMode::Browser => {
                if let Some((tab_id, agent)) = agent_page {
                    let page = PageKey {
                        project: project.to_string(),
                        tab: tab_id,
                    };
                    if let Some(id) = self.islands.contents.id_of_page(&page)
                        && let Some(place) = lanes.place(id)
                    {
                        if place.lane != lane.id {
                            AutoShowPlace::OtherLane
                        } else {
                            AutoShowPlace::Pane(id)
                        }
                    } else {
                        let mut anchor = None;
                        if let Some(chat_id) = session_of_agent(agent, project)
                            .and_then(|session| self.islands.contents.id_of(&session))
                        {
                            let lane_id = lanes.place(chat_id).map(|place| place.lane);
                            if lane_id.is_some_and(|lane_id| lane_id != lane.id) {
                                return false;
                            }
                            anchor = lane_id.map(|_| chat_id);
                        }
                        match self.near_open_browser(Near::Island(anchor), cx) {
                            Near::Beside { page, .. } => AutoShowPlace::Pane(page),
                            Near::Island(by) => AutoShowPlace::NewColumn(by),
                            Near::Tab(_) | Near::Lane(..) => AutoShowPlace::OtherLane,
                        }
                    }
                } else {
                    let Some(chat) = chat else {
                        return true;
                    };
                    // A file opened in the Browser reuses the page last used in this lane (as
                    // `near_open_browser` chooses), or opens a new pane beside the chat.
                    let own = lanes.place(chat).map(|place| place.tile);
                    let used = &self.islands.by_use;
                    let last = lane
                        .contents()
                        .filter_map(|content| {
                            let tile = lane.place(content.id)?.0;
                            (self.islands.contents.page(content.id).is_some() && Some(tile) != own)
                                .then_some(content.id)
                        })
                        .max_by_key(|id| used.iter().position(|used| used == id));
                    match last {
                        Some(page) => AutoShowPlace::Pane(page),
                        None => AutoShowPlace::NewColumn(None),
                    }
                }
            }
            TitlebarMode::Manage => {
                let dest = self.view_pane_of(&super::view_pages::ViewScope {
                    project: super::views::keeps_project(mode).then(|| project.to_string()),
                    mode,
                });
                match dest {
                    Some(dest) => AutoShowPlace::Pane(dest),
                    None => {
                        if chat.is_none() {
                            return true;
                        }
                        AutoShowPlace::NewColumn(None)
                    }
                }
            }
            _ => return lane.columns.len() < 2,
        };
        stage.scene.auto_show_keeps_chat(chat, place)
    }

    /// Show, on the notice that an agent opened a page: it opens beside that agent's chat, as the
    /// agent has it now. `false` when there is no such page.
    pub(crate) fn islands_show_agent_page(
        &mut self,
        message: &GpuiSidebarOpenBrowserUrlMessage,
        cx: &mut Context<Self>,
    ) -> bool {
        let project = message.project_id.clone().filter(|_| self.islands_on());
        let Some((project, url)) = project.zip(normalize_address(&message.url)) else {
            return false;
        };
        let site = browser_url_origin_key(&url);
        let pages = self.browser_agent_pages.iter().filter_map(|(agent, page)| {
            let tab = self.browser_tabs_of(&page.0)?.tab(page.1)?;
            let same = page.0 == project && browser_url_origin_key(&tab.url) == site;
            same.then_some((agent, tab))
        });
        let Some((agent, tab)) = pages.max_by_key(|(_, tab)| tab.url == url) else {
            return false;
        };
        let tab = tab.id;
        let near = match session_of_agent(agent, &project) {
            Some(session) => self.near_session(&session, cx),
            None => Near::Island(None),
        };
        self.islands_put_page(PageKey { project, tab }, near, true, cx);
        true
    }

    /// Opens a page for an agent, which the user has not asked to see: it runs and is in no island
    /// (`open_browser_url_in_background`).
    pub(crate) fn islands_open_unseen_page(
        &mut self,
        project: &str,
        url: String,
        reuse: GpuiBrowserRendererOpenReuse,
        agent_tab: Option<BrowserTabId>,
        cx: &mut Context<Self>,
    ) -> Option<BrowserTabId> {
        let machine = project_machine(project);
        let machine = machine.as_deref();
        let tabs = self.browser_tabs_of(project);
        let known = tabs
            .and_then(|tabs| tabs.agent_background_open_reuse_tab(agent_tab, &url, reuse, machine));
        let page_of = |tab| PageKey {
            project: project.to_string(),
            tab,
        };
        if let Some(page) = known.map(page_of) {
            let id = self.islands.contents.id_of_page(&page);
            let seen = id.is_some_and(|id| !self.islands.unseen.contains(&id));
            if !seen {
                let page = self.islands_run_unseen(page, cx);
                let wish = PageWish::Go(url);
                self.island_page_asked(&PageAsked { page, wish }, cx);
                return known;
            }
            // What the user has before them stays as it is.
            if self
                .island_page_tab(&page)
                .is_some_and(|tab| tab.url == url)
            {
                return known;
            }
        }
        let tab = self.add_project_page(project, project_machine(project), url)?;
        self.islands_run_unseen(page_of(tab), cx);
        self.persist_shell_layout_state();
        Some(tab)
    }

    fn islands_run_unseen(&mut self, page: PageKey, cx: &mut Context<Self>) -> ContentId {
        let id = self.islands.contents.page_opened(page).id;
        self.islands.unseen.insert(id);
        self.run_unseen_island_pages(cx);
        id
    }

    /// A new page in a pane of its own, with its address to be typed.
    pub(crate) fn islands_new_page(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        self.islands_new_page_near(project, Near::Island(None), cx);
    }

    pub(super) fn islands_new_page_near(
        &mut self,
        project: Option<String>,
        near: Near,
        cx: &mut Context<Self>,
    ) {
        if gpui_titlebar_mode_hidden_from_settings(TitlebarMode::Browser) {
            return;
        }
        let Some(project) = project.or_else(|| self.island_page_project()) else {
            return;
        };
        let address = self.new_browser_page_url(Some(&project));
        let page = self.islands_open_page(
            project,
            address,
            GpuiBrowserRendererOpenReuse::None,
            near,
            true,
            cx,
        );
        let Some(page) = page else {
            return;
        };
        self.defer_in_main_window(cx, move |app, window, cx| {
            let stage = app.islands_stage(cx);
            stage.update(cx, |stage, cx| {
                stage.edit_address(page.id, true, window, cx)
            });
        });
    }

    /// Goes to a tab of a project's Browser, for a notification its page posted.
    pub(crate) fn islands_show_browser_tab(
        &mut self,
        project: String,
        tab: BrowserTabId,
        cx: &mut Context<Self>,
    ) {
        let near = Near::Island(None);
        self.islands_put_page(PageKey { project, tab }, near, true, cx);
    }

    /// Opens a page. With `go` it gets the focus.
    ///
    /// `reuse` is what it is for today's window, among the pages of that lane: one at the address or,
    /// when the site is enough, on the same site is taken there instead. A tab of the project's
    /// Browser at the address that no island shows is that page too.
    pub(super) fn islands_open_page(
        &mut self,
        project: String,
        url: String,
        reuse: GpuiBrowserRendererOpenReuse,
        near: Near,
        go: bool,
        cx: &mut Context<Self>,
    ) -> Option<Content> {
        let machine = project_machine(&project);
        self.islands_open_page_on(machine, project, url, reuse, near, go, cx)
    }

    /// The same for an address of `machine`, or of this computer.
    ///
    /// CDXC:Browser 2026-12-25 WHY:
    /// A project's Browser also shows sites of other computers (Dev Servers), and localhost is a different site on each. So a site picked in Dev Servers, a new window of a page and a visit from History name their computer; taken from the project, another computer's site opened as this one's localhost. Only a page on the same computer is used again.
    pub(super) fn islands_open_page_on(
        &mut self,
        machine: Option<String>,
        project: String,
        url: String,
        reuse: GpuiBrowserRendererOpenReuse,
        near: Near,
        go: bool,
        cx: &mut Context<Self>,
    ) -> Option<Content> {
        if gpui_titlebar_mode_hidden_from_settings(TitlebarMode::Browser) {
            self.copy_path_for_disabled_project_workarea(&url, "Browser", cx);
            return None;
        }
        let on = machine.as_deref();
        if let Some(page) = self.page_to_reuse(&project, on, &url, reuse, &near, cx) {
            let wish = PageWish::Go(url);
            self.island_page_asked(&PageAsked { page, wish }, cx);
            let page = self.islands.contents.page(page).cloned()?;
            return Some(self.islands_put_page(page, near, go, cx));
        }
        let waiting = self.tab_to_reuse(&project, on, &url, reuse);
        let tab = match waiting {
            Some(tab) => tab,
            None => self.add_project_page(&project, machine, url)?,
        };
        Some(self.islands_put_page(PageKey { project, tab }, near, go, cx))
    }

    /// Opens a site picked in Dev Servers, on `machine` or this computer, in the strip in view.
    /// `false` while the window shows Classic.
    pub(crate) fn islands_open_site(
        &mut self,
        machine: Option<String>,
        site: &RemoteBrowserSite,
        cx: &mut Context<Self>,
    ) -> bool {
        // Without the web runtime a site of this computer opens in the system browser, as in Classic.
        let system_browser =
            machine.is_none() && !crate::app::helpers::web_runtime::web_runtime_available();
        if !self.islands_on() || system_browser {
            return false;
        }
        let strip = self.view_project_id().map(str::to_owned);
        let project = strip.or_else(|| self.island_page_project());
        let Some((project, url)) = project.zip(normalize_address(&site.url)) else {
            return false;
        };
        let reuse = GpuiBrowserRendererOpenReuse::Similar;
        let near = Near::Island(None);
        self.islands_open_page_on(machine, project, url, reuse, near, true, cx);
        self.persist_shell_layout_state();
        true
    }

    pub(super) fn islands_put_page(
        &mut self,
        page: PageKey,
        near: Near,
        go: bool,
        cx: &mut Context<Self>,
    ) -> Content {
        if go {
            self.islands_uncover();
        }
        let stage = self.islands_stage(cx);
        let content = self.islands.contents.page_opened(page);
        if go && self.agent_show_press {
            self.islands.agent_shown_page = Some(content.id);
        }
        let open = stage.read(cx).scene.lanes.place(content.id).is_some();
        match near {
            Near::Island(by) => {
                // A page from a chat in a popup opens where the strip is, and has nothing to do with it.
                let by = by.filter(|by| !self.is_popped_out(*by));
                let by = by.or(self.islands.focused);
                // One that is open already stays with what it was opened from.
                if let Some(by) = by.filter(|_| !open) {
                    self.islands.contents.came_from(content.id, by);
                }
                stage.update(cx, |stage, cx| stage.open_beside(content, by, go, cx));
            }
            Near::Tab(by) => {
                if !open {
                    self.islands.contents.came_from(content.id, by);
                }
                stage.update(cx, |stage, cx| stage.open_tab_behind(content, by, go, cx));
            }
            Near::Beside { page, from } => {
                // Only its place is that page's: it belongs to the chat, for its notes and when it
                // closes. A chat that isn't in the strip can't be named, and the page's own is
                // another one.
                let from = from.filter(|from| !open && !self.is_popped_out(*from));
                if let Some(from) = from {
                    self.islands.contents.came_from(content.id, from);
                }
                stage.update(cx, |stage, cx| stage.open_tab_behind(content, page, go, cx));
            }
            Near::Lane(row, order) => stage.update(cx, |stage, cx| {
                stage.open_content(content, &row, &order, &[], cx)
            }),
        }
        self.islands_reconcile(cx);
        if go && self.islands.focused == Some(content.id) {
            self.islands_focus_moved(cx);
        }
        let lanes = &stage.read(cx).scene.lanes;
        let place = lanes.place(content.id);
        let tile = place.and_then(|place| lanes.tile(place.tile));
        if tile.is_some_and(|tile| tile.content().id != content.id) {
            // A tab in the background loads at once, as a page beside this one does.
            self.run_island_page_out_of_view(content.id, cx);
        }
        content
    }

    fn page_to_reuse(
        &self,
        project: &str,
        machine: Option<&str>,
        url: &str,
        reuse: GpuiBrowserRendererOpenReuse,
        near: &Near,
        cx: &App,
    ) -> Option<ContentId> {
        if reuse == GpuiBrowserRendererOpenReuse::None {
            return None;
        }
        let lane = self.lane_near(near, cx)?;
        let pages = self.pages_of_lane(lane, project, machine, cx);
        let at = |found: &dyn Fn(&str) -> bool| {
            let page = pages.iter().find(|(_, address)| found(address));
            page.map(|(id, _)| *id)
        };
        let exact = at(&|address| address == url);
        if exact.is_some() || reuse == GpuiBrowserRendererOpenReuse::Exact {
            return exact;
        }
        let site = browser_url_origin_key(url)?;
        at(&|address| browser_url_origin_key(address).as_deref() == Some(&site))
    }

    fn lane_near(&self, near: &Near, cx: &App) -> Option<LaneId> {
        let lanes = &self.islands.stage.as_ref()?.read(cx).scene.lanes;
        match near {
            Near::Island(by) => {
                let by = by.or(self.islands.focused).and_then(|by| lanes.place(by));
                by.map_or_else(|| lanes.current().map(|lane| lane.id), |by| Some(by.lane))
            }
            Near::Tab(by) | Near::Beside { page: by, .. } => Some(lanes.place(*by)?.lane),
            Near::Lane(row, _) => Some(row.lane),
        }
    }

    fn pages_of_lane(
        &self,
        lane: LaneId,
        project: &str,
        machine: Option<&str>,
        cx: &App,
    ) -> Vec<(ContentId, String)> {
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        let lane = stage.and_then(|stage| stage.scene.lanes.get(lane));
        let open = lane.into_iter().flat_map(|lane| lane.contents());
        open.filter_map(|content| {
            let page = self.islands.contents.page(content.id)?;
            let tab = self.island_page_tab(page).filter(|tab| {
                page.project == project && tab.remote_machine_id.as_deref() == machine
            })?;
            Some((content.id, tab.url.clone()))
        })
        .collect()
    }

    /// A tab of the project's Browser at the address that is in no island.
    fn tab_to_reuse(
        &self,
        project: &str,
        machine: Option<&str>,
        url: &str,
        reuse: GpuiBrowserRendererOpenReuse,
    ) -> Option<BrowserTabId> {
        if reuse == GpuiBrowserRendererOpenReuse::None {
            return None;
        }
        let tabs = &self.browser_tabs_of(project)?.tabs;
        let tab = tabs.iter().find(|tab| {
            let project = project.to_string();
            let id = self.islands.contents.id_of_page(&PageKey {
                project,
                tab: tab.id,
            });
            tab.state == BrowserTabState::Loaded
                && tab.url == url
                && tab.remote_machine_id.as_deref() == machine
                && id.is_none_or(|id| self.islands.unseen.contains(&id))
        });
        tab.map(|tab| tab.id)
    }

    pub(super) fn add_project_page(
        &mut self,
        project: &str,
        machine: Option<String>,
        url: String,
    ) -> Option<BrowserTabId> {
        let profile = self.browser_profiles.active_profile_id();
        let here = self.browser_tabs_project_id.as_deref() == Some(project);
        if !here {
            self.parked_browser_tabs_by_project
                .entry(project.to_string())
                .or_insert_with(|| BrowserTabModel::shell_address_only_with_profile(profile));
        }
        let tabs = self.browser_tabs_of_mut(project)?;
        // Today's window comes back on the tab it was left with.
        let behind = cef::BrowserPopupPlacement::Background;
        let id = tabs.open_loaded_popup_tab(url, profile, behind)?;
        if let Some(tab) = tabs.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.remote_machine_id = machine;
        }
        if here {
            self.record_open_view_tab(TitlebarMode::Browser);
            self.reveal_new_browser_tab(id);
        } else if let Some(views) = self.project_view_states_by_project.get_mut(project)
            && !views.open_views.contains(&TitlebarMode::Browser)
        {
            views.open_views.push(TitlebarMode::Browser);
        }
        Some(id)
    }
}

fn project_machine(project: &str) -> Option<String> {
    gpui_remote_project_reference_from_project_id(project).map(|project| project.remote_machine_id)
}

/// The session of an agent, `server:project:session`, whose page is one of `project`'s.
fn session_of_agent(agent: &str, project: &str) -> Option<SessionKey> {
    let mut parts = agent.rsplit(':');
    let session_id = parts.next()?.to_string();
    let project_id = parts.next()?.to_string();
    let remote = gpui_remote_project_reference_from_project_id(project);
    Some(SessionKey {
        machine: remote.map_or(MachineId::Local, |remote| {
            MachineId::Remote(remote.remote_machine_id)
        }),
        project_id,
        session_id,
    })
}
