//! The live page of every island that shows one. A page is a tab of its project's Browser, which
//! holds its address, title and sign-ins, so today's window has the same page among that project's
//! tabs. Only one of the two windows runs it: the other one loads it again when it is shown there.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use ghostex_islands_core::{Action, ContentId};
use gpui::{AppContext as _, Context, Entity, SharedString, Window};

use super::body::Body;
use super::chats::workspace_project_id;
use super::page_bar::{PageAsked, PageFace, PageWish};
use super::page_history::visit_of;
use super::page_links::Near;
use super::page_pane::{PagePane, Shows};
use super::stage::Face;
use crate::GhostexGpuiApp;
use crate::app::element::cef_surface::CefSurface;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::cef::{self, BrowserPageMetadataEvent as PageEvent, CefBrowser};

/// Which tab of which project's Browser a page is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PageKey {
    /// As the Browser keeps its tabs: a project of another computer is named with it.
    pub(super) project: String,
    pub(super) tab: BrowserTabId,
}

pub(crate) struct IslandPage {
    pane: Entity<PagePane>,
    surface: Option<Entity<CefSurface>>,
    covered: bool,
}

impl IslandPage {
    pub(super) fn pane(&self) -> &Entity<PagePane> {
        &self.pane
    }

    fn show(&self, shown: bool, cx: &mut Context<GhostexGpuiApp>) {
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| surface.set_visible(shown));
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn browser_tabs_of(&self, project: &str) -> Option<&BrowserTabModel> {
        if self.browser_tabs_project_id.as_deref() == Some(project) {
            Some(&self.browser_tabs)
        } else {
            self.parked_browser_tabs_by_project.get(project)
        }
    }

    pub(super) fn browser_tabs_of_mut(&mut self, project: &str) -> Option<&mut BrowserTabModel> {
        if self.browser_tabs_project_id.as_deref() == Some(project) {
            Some(&mut self.browser_tabs)
        } else {
            self.parked_browser_tabs_by_project.get_mut(project)
        }
    }

    /// The page's tab, while it is one: closing the last tab of a project only empties it.
    pub(super) fn island_page_tab(&self, page: &PageKey) -> Option<&BrowserTab> {
        self.browser_tabs_of(&page.project)?
            .tab(page.tab)
            .filter(|tab| tab.state == BrowserTabState::Loaded)
    }

    pub(super) fn island_page_loading(&self, id: ContentId) -> bool {
        let tab = self.islands.contents.page(id);
        let tab = tab.and_then(|page| self.island_page_tab(page));
        tab.is_some_and(|tab| tab.runtime_is_loading)
    }

    pub(crate) fn island_page_surfaces(&self) -> impl Iterator<Item = &Entity<CefSurface>> {
        let pages = self.islands.pages.values();
        pages.filter_map(|page| page.surface.as_ref())
    }

    pub(super) fn close_island_page(&mut self, id: ContentId, cx: &mut Context<Self>) {
        self.close_island_content(id, "page", cx);
    }

    /// Closes its tab, as the tab's x does.
    pub(super) fn close_island_content(
        &mut self,
        id: ContentId,
        source: &'static str,
        cx: &mut Context<Self>,
    ) {
        let stage = self.islands_stage(cx);
        let lanes = &stage.read(cx).scene.lanes;
        let tab = lanes.place(id).and_then(|at| {
            let tab = lanes.tile(at.tile)?.tabs.get(at.tab)?;
            Some(Action::CloseTab(at.tile, tab.id))
        });
        if let Some(close) = tab {
            self.islands_close(close, source, cx);
        }
    }

    /// Those that run, with their project.
    pub(crate) fn running_island_pages(
        &self,
    ) -> impl Iterator<Item = (&str, &BrowserTab, &Entity<CefSurface>)> {
        self.islands.pages.iter().filter_map(|(id, known)| {
            let page = self.islands.contents.page(*id)?;
            let tab = self.island_page_tab(page)?;
            Some((page.project.as_str(), tab, known.surface.as_ref()?))
        })
    }

    pub(super) fn island_page_surface(&self, id: ContentId) -> Option<&Entity<CefSurface>> {
        self.islands.pages.get(&id)?.surface.as_ref()
    }

    /// The strip runs this page, so today's window must not.
    pub(crate) fn island_runs_page(&self, project: Option<&str>, tab: BrowserTabId) -> bool {
        self.islands_on()
            && project.is_some_and(|project| {
                let project = project.to_string();
                let page = PageKey { project, tab };
                self.islands.contents.id_of_page(&page).is_some()
            })
    }

    pub(crate) fn island_surface_of_tab(
        &self,
        project: &str,
        tab: BrowserTabId,
    ) -> Option<&Entity<CefSurface>> {
        let project = project.to_string();
        let id = self
            .islands
            .contents
            .id_of_page(&PageKey { project, tab })?;
        self.island_page_surface(id)
    }

    /// The page the user is on, when it is one of the project's.
    pub(crate) fn island_page_in_front(&self, project: &str) -> Option<BrowserTabId> {
        let page = self.islands.contents.page(self.islands.focused?)?;
        (page.project == project).then_some(page.tab)
    }

    /// Where a page opened from the strip belongs: with the focused chat, terminal or page.
    pub(super) fn island_page_project(&self) -> Option<String> {
        let contents = &self.islands.contents;
        let focused = self.islands.focused.and_then(|id| {
            let page = contents.page(id).map(|page| page.project.clone());
            page.or_else(|| contents.key(id).map(workspace_project_id))
        });
        focused.or_else(|| self.browser_tabs_project_id.clone())
    }

    /// Closing a page's island closes its tab, as closing the tab in today's window does.
    pub(super) fn close_island_page_tab(&mut self, page: &PageKey, cx: &mut Context<Self>) {
        if self.browser_tabs_project_id.as_deref() != Some(&page.project) {
            self.close_parked_browser_tab(&page.project, page.tab, cx);
            return;
        }
        let last = self.browser_tabs.tabs.len() == 1;
        self.drop_browser_tab(page.tab, cx);
        // The Browser goes with its last page, unless today's window was left on it.
        if last && self.active_mode != TitlebarMode::Browser {
            self.open_views
                .retain(|view| *view != TitlebarMode::Browser);
        }
        self.persist_shell_layout_state();
    }

    /// Lets go of the pages no island shows any more.
    pub(super) fn keep_island_pages(&mut self, open: &BTreeSet<ContentId>, cx: &mut Context<Self>) {
        let pages = std::mem::take(&mut self.islands.pages);
        let (kept, closed): (HashMap<_, _>, HashMap<_, _>) =
            pages.into_iter().partition(|(id, _)| open.contains(id));
        self.islands.pages = kept;
        for page in closed.into_values() {
            page.show(false, cx);
        }
    }

    /// Its island stays, and runs it again when it is back in view (`show_island_pages`).
    pub(super) fn sleep_island_page(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let Some(page) = self.islands.pages.get_mut(&id) else {
            return;
        };
        page.show(false, cx);
        page.surface = None;
        page.covered = false;
        page.pane
            .update(cx, |pane, cx| pane.show(Shows::Nothing, cx));
    }

    /// Makes the page `surface` shows once more. False when it is no island's.
    pub(crate) fn open_island_page_again(
        &mut self,
        surface: &Entity<CefSurface>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut pages = self.islands.pages.iter();
        let Some(id) =
            pages.find_map(|(id, page)| (page.surface.as_ref() == Some(surface)).then_some(*id))
        else {
            return false;
        };
        self.sleep_island_page(id, cx);
        self.ensure_island_page(id, true, cx);
        self.show_island_page(id, true, cx);
        true
    }

    /// Runs the pages on screen. Zoomed out it shows those that run already, and starts only the one
    /// that gets the focus: loading all of them at once is too much for what can be seen of them
    /// there, and most of them are out of view again when the window is back in a lane.
    pub(super) fn show_island_pages(
        &mut self,
        shown: &BTreeSet<ContentId>,
        focused: Option<ContentId>,
        zoomed: bool,
        cx: &mut Context<Self>,
    ) {
        for id in shown {
            self.ensure_island_page(*id, !zoomed || focused == Some(*id), cx);
        }
        for id in self.islands.pages.keys().copied().collect::<Vec<_>>() {
            self.show_island_page(id, shown.contains(&id), cx);
        }
    }

    /// What is in the place of a page that runs.
    pub(super) fn island_page_stand_in(&self, id: ContentId) -> Option<Shows> {
        if let Some(cover) = self.island_page_cover(id) {
            return Some(Shows::Covered(cover));
        }
        let tab = self.island_page_tab(self.islands.contents.page(id)?)?;
        let surface = self.island_page_surface(id)?.clone();
        Some(Shows::Crashed(tab.runtime_crash?, surface))
    }

    /// Puts a page that runs on screen or away, and the cover in its place or off it.
    fn show_island_page(&mut self, id: ContentId, shown: bool, cx: &mut Context<Self>) {
        let stand_in = self.island_page_stand_in(id);
        let covered = stand_in.is_some();
        let Some(page) = self.islands.pages.get_mut(&id) else {
            return;
        };
        page.show(shown && !covered, cx);
        let Some(surface) = &page.surface else {
            return;
        };
        let shows = stand_in.unwrap_or_else(|| Shows::Page(surface.clone()));
        page.pane.update(cx, |pane, cx| pane.show(shows, cx));
        if std::mem::replace(&mut page.covered, covered) != covered {
            if self.islands.focused == Some(id) {
                self.islands_hand_over_keyboard();
            }
        }
    }

    /// Runs the pages agents opened that are in no island. Each has the size it would have in today's
    /// window.
    pub(super) fn run_unseen_island_pages(&mut self, cx: &mut Context<Self>) {
        for id in self.islands.unseen.clone() {
            self.run_island_page_out_of_view(id, cx);
        }
    }

    pub(super) fn run_island_page_out_of_view(&mut self, id: ContentId, cx: &mut Context<Self>) {
        if self.island_page_surface(id).is_some() {
            return;
        }
        self.ensure_island_page(id, true, cx);
        if let Some(surface) = self.island_page_surface(id).cloned() {
            surface.update(cx, |surface, _| surface.set_visible(false));
            self.size_background_browser_page(surface, cx);
        }
    }

    /// Makes what could not be made before: Chromium has started, or a computer is connected.
    pub(crate) fn retry_island_pages(&mut self, cx: &mut Context<Self>) {
        self.island_view_pages_due(cx);
        let waits = |page: &IslandPage| page.surface.is_none();
        if self.islands_on() && self.islands.pages.values().any(waits) {
            self.islands_reconcile(cx);
        }
    }

    /// Today's window runs its pages again, and Islands none.
    pub(super) fn rest_island_pages(&mut self, cx: &mut Context<Self>) {
        for page in self.islands.pages.values() {
            page.pane
                .update(cx, |pane, cx| pane.show(Shows::Nothing, cx));
        }
        self.keep_island_pages(&BTreeSet::new(), cx);
        for id in std::mem::take(&mut self.islands.unseen) {
            if let Some(page) = self.islands.contents.page(id).cloned() {
                self.run_browser_page_in_background(&page.project, page.tab, cx);
            }
        }
        if self
            .project_editor_shell
            .is_mode_awake(TitlebarMode::Browser)
        {
            self.ensure_active_browser_surface(cx);
        }
    }

    fn ensure_island_page(&mut self, id: ContentId, run: bool, cx: &mut Context<Self>) {
        let Some(page) = self.islands.contents.page(id).cloned() else {
            return;
        };
        let app = cx.weak_entity();
        let known = self.islands.pages.entry(id).or_insert_with(|| IslandPage {
            pane: cx.new(|_| PagePane::new(app, id)),
            surface: None,
            covered: false,
        });
        if !run || known.surface.is_some() {
            return;
        }
        let pane = known.pane.clone();
        let surface = self.start_island_page(id, &page, cx);
        let cover = self.island_page_cover(id);
        let covered = surface.is_some() && cover.is_some();
        let shows = match (&surface, cover) {
            (Some(_), Some(cover)) => Shows::Covered(cover),
            (Some(surface), None) => Shows::Page(surface.clone()),
            (None, _) => Shows::Starting,
        };
        pane.update(cx, |pane, cx| pane.show(shows, cx));
        let started = surface.is_some();
        let muted = started
            && self
                .browser_tabs_of_mut(&page.project)
                .is_some_and(|tabs| tabs.note_new_page(page.tab));
        if let Some(surface) = surface.as_ref().filter(|_| muted) {
            surface.update(cx, |surface, _| surface.set_muted(true));
        }
        if let Some(known) = self.islands.pages.get_mut(&id) {
            known.surface = surface;
            known.covered = covered;
        }
        if started && self.islands.focused == Some(id) {
            self.islands_hand_over_keyboard();
        }
    }

    /// `None` while something it needs is still on its way (`retry_island_pages`).
    fn start_island_page(
        &mut self,
        id: ContentId,
        page: &PageKey,
        cx: &mut Context<Self>,
    ) -> Option<Entity<CefSurface>> {
        let tab = self.island_page_tab(page)?.clone();
        if cef::gpu_pages_paused() {
            let name = format!("island-page-{}", id.0);
            let background = cef::browser_pane_background();
            return Some(cx.new(|cx| CefSurface::paused(name, background, true, true, cx)));
        }
        if !cef::context_initialized() {
            self.request_cef_runtime(cx);
            return None;
        }
        let profile = self.island_page_profile(page, &tab, cx)?;
        self.rest_page_of_todays_window(page, cx);
        cef::note_flow_page();
        let popups = self.island_page_popups(page, cx);
        let events = self.island_page_events(page, cx);
        let media_access = self.island_page_media_access(page, tab.profile_id, cx);
        let (parent, frame) = (self.parent_ns_view, self.background_page_frame);
        let browser = self
            .cpu_frame_tabs
            .create(Some(tab.notification_target), || {
                CefBrowser::new(
                    parent,
                    &tab.cef_url(),
                    &profile,
                    pane_prepaint_background_color(),
                    true,
                    None,
                    Some(popups),
                    None,
                    Some(events),
                    Some(media_access),
                    None,
                    None,
                    None,
                    None,
                    None,
                    tab.device_view.user_agent(),
                    frame,
                    true,
                )
            });
        let browser = match browser {
            Ok(browser) => Rc::new(browser),
            Err(error) => {
                crate::support_logs::append(
                    crate::support_logs::GpuiSupportLog::CrashReports,
                    "gpui.cefSurface.createFailed",
                    serde_json::json!({ "surface": "island", "error": error }),
                );
                return None;
            }
        };
        let name = format!("island-page-{}", id.0);
        let background = cef::browser_pane_background();
        let surface = cx.new(|cx| CefSurface::from_browser(name, background, true, browser, cx));
        CefSurface::learn_devtools_target_id(&surface, cx);
        self.repair_page_if_blank(&surface, tab.notification_target, cx);
        self.relay_browser_page_notifications(&surface, profile, tab.notification_target, cx);
        Some(surface)
    }

    /// The sign-ins the page is opened with: its Space's, else those it has in today's window.
    fn island_page_profile(
        &mut self,
        page: &PageKey,
        tab: &BrowserTab,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(machine) = tab.remote_machine_id.as_deref() {
            return self.remote_page_profile(machine, tab.profile_id, cx);
        }
        let here = self.browser_tabs_project_id.as_deref() == Some(&page.project);
        let account = if here {
            self.claude_cloud_tab_profile(tab.id, &tab.url)
        } else {
            self.claude_tab_profile_in(&page.project, tab.id)
        };
        let profile = match account {
            Some(account) => account,
            None => self.island_page_sign_ins(page, tab.profile_id, cx)?,
        };
        self.prepare_workspace_browser_context(&profile, cx)
            .then_some(profile)
    }

    /// Two of the same page would be two visits to its site.
    fn rest_page_of_todays_window(&mut self, page: &PageKey, cx: &mut Context<Self>) {
        if self.browser_tabs_project_id.as_deref() == Some(&page.project) {
            self.remove_browser_surface(page.tab, cx);
        } else {
            self.sleep_parked_browser_tab(&page.project, page.tab, cx);
        }
    }

    fn island_page_events(
        &self,
        page: &PageKey,
        cx: &mut Context<Self>,
    ) -> cef::BrowserPageMetadataHandler {
        let app = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        let page = page.clone();
        Rc::new(move |event| {
            let (app, page) = (app.clone(), page.clone());
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = app.update_in(&mut async_cx, |app, window, cx| {
                        app.take_island_page_event(&page, event, window, cx);
                    });
                })
                .detach();
        })
    }

    /// CDXC:Browser 2026-12-26 DECISION:
    /// User, of a link in Flow's browser that wants a new window: "it's openning new pane automatically, it should open new tab and switch to that tab instead please". So a page a page opens is a tab in the same pane, right behind it, in front only where it went in front before; a Cmd or middle click still leaves it in the background. This supersedes the pane beside it. A chat's links: `near_open_browser` in page_links.rs. Pages from views that are no web page still open beside what they came from.
    fn island_page_popups(
        &self,
        page: &PageKey,
        cx: &mut Context<Self>,
    ) -> cef::BrowserPopupOpenHandler {
        let app = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        let page = page.clone();
        Rc::new(move |url, placement| {
            let (app, page) = (app.clone(), page.clone());
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = app.update(&mut async_cx, |app, cx| {
                        // A site of another computer opens its own pages there too.
                        let machine = app
                            .island_page_tab(&page)
                            .and_then(|tab| tab.remote_machine_id.clone());
                        if placement == cef::BrowserPopupPlacement::DefaultBrowser {
                            app.open_link_outside(&url, machine.as_deref(), cx);
                            return;
                        }
                        let by = app.islands.contents.id_of_page(&page);
                        // Only a page the user is on takes them to another.
                        let go = placement == cef::BrowserPopupPlacement::Selected
                            && app.islands.focused == by;
                        let reuse = GpuiBrowserRendererOpenReuse::None;
                        let near = by.map_or(Near::Island(None), Near::Tab);
                        app.islands_open_page_on(machine, page.project, url, reuse, near, go, cx);
                    });
                })
                .detach();
        })
    }

    fn take_island_page_event(
        &mut self,
        page: &PageKey,
        event: PageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.islands.contents.id_of_page(page) else {
            return;
        };
        let tab = page.tab;
        let visit = visit_of(&event);
        let document = matches!(
            event,
            PageEvent::AddressChanged(_)
                | PageEvent::LoadingStateChanged {
                    is_loading: false,
                    ..
                }
        );
        let loaded = matches!(
            event,
            PageEvent::LoadingStateChanged {
                is_loading: false,
                ..
            }
        );
        if loaded && let Some(page) = self.islands.pages.get(&id) {
            page.pane.update(cx, |pane, cx| pane.loaded(cx));
        }
        let tabs = self.browser_tabs_of_mut(&page.project);
        let mut covers = false;
        let changed = match event {
            PageEvent::AddressChanged(url) => {
                if let Some(page) = self.islands.pages.get(&id) {
                    page.pane
                        .update(cx, |pane, cx| pane.address_changed(&url, cx));
                }
                let tabs = self.browser_tabs_of_mut(&page.project);
                let changed = tabs.is_some_and(|tabs| tabs.record_page_address_change(tab, url));
                if changed {
                    self.persist_shell_layout_state();
                }
                changed
            }
            PageEvent::TitleChanged(title) => {
                tabs.is_some_and(|tabs| tabs.record_page_title_change(tab, title))
            }
            PageEvent::FaviconUrlChanged(url) => {
                tabs.is_some_and(|tabs| tabs.record_page_favicon_url_change(tab, url))
            }
            PageEvent::LoadingStateChanged {
                is_loading,
                can_go_back,
                can_go_forward,
            } => tabs.is_some_and(|tabs| {
                covers = is_loading && tabs.tab(tab).is_some_and(|tab| tab.runtime_crash.is_some());
                tabs.record_page_loading_state_change(tab, is_loading, can_go_back, can_go_forward)
            }),
            PageEvent::SoundChanged(sounding) => {
                tabs.is_some_and(|tabs| tabs.record_page_sound(tab, sounding))
            }
            PageEvent::Crashed { out_of_memory } => {
                covers = tabs.is_some_and(|tabs| tabs.record_page_crash(tab, out_of_memory));
                covers
            }
            PageEvent::CloseRequested => {
                self.close_island_page(id, cx);
                false
            }
            PageEvent::CopyToClipboard(item) => {
                gpui_copy_to_clipboard(item, cx);
                false
            }
            PageEvent::CopyFailed(message) => {
                gpui_copy_failed_feedback(message, cx);
                false
            }
            PageEvent::SettingsRequested => {
                self.run_configured_ghostex_hotkey("openSettings", window, cx);
                false
            }
            PageEvent::QuestionStepRequested(action) => {
                self.run_configured_ghostex_hotkey(action, window, cx);
                false
            }
            PageEvent::FindRequested => {
                let wish = PageWish::Find(None);
                self.island_page_asked(&PageAsked { page: id, wish }, cx);
                false
            }
            PageEvent::FindResult {
                match_count,
                active_match_ordinal,
                final_update,
            } => {
                if let Some(page) = self.islands.pages.get(&id) {
                    page.pane.update(cx, |pane, cx| {
                        pane.found(match_count, active_match_ordinal, final_update, cx);
                    });
                }
                false
            }
            PageEvent::ContextMenuRequested(menu) => {
                self.show_island_page_menu(id, menu, window, cx);
                false
            }
            PageEvent::EscapePressed => {
                self.close_island_page_menu(window, cx);
                false
            }
            PageEvent::HistoryRequested => {
                self.show_island_page_history(id, cx);
                false
            }
            PageEvent::AnnotateRequested => {
                self.ask_island_page(id, PageWish::Annotate, cx);
                false
            }
        };
        if let Some(new) = visit {
            self.record_island_page_visit(id, page, new);
        }
        if document {
            self.take_new_island_document(id, cx);
        }
        if covers {
            self.islands_reconcile(cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// Broadcast mode masks what is in it, and covers it or not by where it is from.
    fn take_new_island_document(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let Some(known) = self.islands.pages.get(&id) else {
            return;
        };
        let (covered, surface) = (known.covered, known.surface.clone());
        if let Some(surface) = surface {
            self.mask_new_browser_document(surface.entity_id(), cx);
            if self.island_page_stand_in(id).is_some() != covered {
                self.islands_reconcile(cx);
            }
        }
    }

    /// What the strip says and shows of a page.
    pub(super) fn island_page_face(&self, id: ContentId, page: &PageKey) -> Face {
        let tab = self.island_page_tab(page);
        let title = tab.map(BrowserTab::display_title_ref).unwrap_or_default();
        Face {
            title: SharedString::from(crate::app::screenshot_mode::masked_string(title)),
            icon: None,
            view_icon: None,
            view_rows: Vec::new(),
            terminal: false,
            page: tab.map(|tab| PageFace::of(tab, self.island_page_surface(id).is_some())),
            heard: false,
            dot: None,
            doing: None,
            both: false,
            body: self
                .islands
                .pages
                .get(&id)
                .map(|page| Body::Page(page.pane().clone())),
        }
    }

    /// Who takes the keys while the focused island shows a page; `None` when it shows none.
    pub(super) fn island_page_keyboard_owner(&self) -> Option<ShellKeyboardOwner> {
        let id = self.islands.focused?;
        self.islands.contents.page(id)?;
        let page = self.islands.pages.get(&id)?;
        // One that still has to be made gets the keyboard then (`ensure_island_page`), and one that
        // nobody sees when it is allowed.
        Some(match &page.surface {
            Some(surface) if !page.covered => ShellKeyboardOwner::IslandPage(surface.clone()),
            _ => ShellKeyboardOwner::Nothing,
        })
    }
}
