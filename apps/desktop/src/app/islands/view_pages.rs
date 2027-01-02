//! The web pages of the views open in the strip: VS Code, an extension, a website, or the page Files
//! shows an HTML file on. Each is drawn inside its pane, as the strip's own pages are, and runs once
//! for a project however often it is seen.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! Everything about these pages (their addresses, the VS Code server, an extension's bridge, broadcast covers, the cards while they start) is written for the one view Classic has on screen, of the one project it shows. Flow has several at once, of several projects, and a second copy of that code would drift from the first. So the app works for one pane at a time: `in_view_scope` puts the pane's project, view and pages where Classic's are, runs the same code, and puts Classic's back. Nothing outside sees the difference, because it never leaves the call.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};

use ghostex_gx_core::{ProjectKey, project_context_payload};
use ghostex_islands_core::ContentId;
use gpui::{App, Context, Entity, Window};

use super::page_links::Near;
use crate::GhostexGpuiApp;
use crate::app::claude_web::WebPlace;
use crate::app::element::cef_surface::{CefSurface, PageStaysBlank};
use crate::app::helpers::{
    gpui_active_project_id_from_snapshot, gpui_project_snapshot_from_sidebar_contract_value,
};
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::runtime_state::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::titlebar_mode::*;
use crate::cef;

type SlotPages = HashMap<ProjectWorkareaCefSurfaceSlotKey, ProjectWorkareaRuntimeCefSurface>;

/// The view of a pane, and whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ViewScope {
    /// As the window names it. `None` is the project the strip in view is about.
    pub(super) project: Option<String>,
    pub(super) mode: TitlebarMode,
}

/// The picker's: the views of the strip's project.
impl Default for ViewScope {
    fn default() -> Self {
        Self {
            project: None,
            mode: TitlebarMode::Agents,
        }
    }
}

impl ViewScope {
    #[cfg(not(target_os = "macos"))]
    pub(super) fn of(mode: TitlebarMode) -> Self {
        Self {
            project: None,
            mode,
        }
    }

    pub(crate) fn mode(&self) -> TitlebarMode {
        self.mode
    }

    /// Whether the whole view is a web page.
    pub(super) fn is_page(&self) -> bool {
        self.may_have_page() && self.mode != TitlebarMode::Manage
    }

    /// Whether the view is a web page, or has one in it.
    pub(super) fn may_have_page(&self) -> bool {
        matches!(
            self.mode,
            TitlebarMode::Source
                | TitlebarMode::Manage
                | TitlebarMode::Work
                | TitlebarMode::Extension(_)
        )
    }
}

struct Inside {
    scope: ViewScope,
    shown: bool,
}

#[derive(Default)]
pub(crate) struct ViewPages {
    pages: HashMap<String, SlotPages>,
    /// What the projects of the open panes are now.
    pub(super) projects: HashMap<String, GpuiProjectSnapshot>,
    /// The panes that are in the strip of another project than theirs.
    pub(super) away: BTreeSet<ContentId>,
    shown: Vec<ViewScope>,
    /// The panes on screen themselves: Files of every strip is the same view.
    shown_panes: BTreeSet<ContentId>,
    /// Those of them that may start their page: in the overview only the one with the focus.
    start: Vec<ViewScope>,
    /// The pane the app works for right now.
    inside: Option<Inside>,
    /// The view being drawn has its page in it, and whether that is ready to be seen.
    drawn_page: Cell<Option<bool>>,
    pub(super) code_runtimes: Vec<SourceCodeServerRuntimeOwner>,
    /// One of `code_runtimes` is in Classic's place while an answer for it is dealt with.
    pub(super) runtime_aside: bool,
    /// Pending timer deadline and generation for stopping warm-idle local VS Code servers.
    pub(super) warm_code_runtime_expiry_at: Option<std::time::Instant>,
    pub(super) warm_code_runtime_expiry_generation: u64,
    /// How often a page was made again because it stayed blank (`open_blank_view_page_again`).
    blank: HashMap<(String, ProjectWorkareaCefSurfaceSlotKey), u8>,
    due: bool,
    /// The project whose page of an extension Classic shows for every project, with that page's load
    /// mark. It goes back to that project's pane.
    lent: HashMap<
        ProjectWorkareaCefSurfaceSlotKey,
        (String, std::sync::Arc<std::sync::atomic::AtomicBool>),
    >,
}

impl GhostexGpuiApp {
    /// A view draws its page, or its skeleton: over the page until that is `ready`, or in its place.
    pub(crate) fn note_view_page_drawn(&self, ready: bool) {
        self.islands.view_pages.drawn_page.set(Some(ready));
    }

    /// What was noted since it was last asked: nothing for a view with a cover or a setup screen in
    /// the place of its page.
    pub(super) fn take_view_page_drawn(&self) -> Option<bool> {
        self.islands.view_pages.drawn_page.take()
    }

    /// The view of the pane the app works for right now, if it does.
    pub(crate) fn view_scope(&self) -> Option<&ViewScope> {
        let inside = self.islands.view_pages.inside.as_ref()?;
        Some(&inside.scope)
    }

    /// Whether the view on screen is this one, while the app works for a pane.
    pub(crate) fn view_scope_shows(&self, mode: TitlebarMode) -> Option<bool> {
        let inside = self.islands.view_pages.inside.as_ref()?;
        Some(inside.shown && inside.scope.mode == mode)
    }

    /// The project a view of the strip is of; none for one that is the same for all of them.
    pub(super) fn scope_project(&self, scope: &ViewScope) -> String {
        if is_of_every_project(scope.mode) {
            return String::new();
        }
        let follows = || gpui_active_project_id_from_snapshot(self.islands.project.as_ref());
        let project = scope.project.as_deref().or_else(follows);
        project.unwrap_or_default().to_string()
    }

    /// Runs `run` as if the pane's view were the one Classic has on screen. Without a scope, or
    /// inside of one already, it just runs.
    pub(crate) fn in_view_scope<R>(
        &mut self,
        scope: Option<&ViewScope>,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let Some(scope) = scope.filter(|_| self.view_scope().is_none()) else {
            return run(self);
        };
        let project = self.scope_project(scope);
        let snapshot = match &scope.project {
            Some(project) => self.islands.view_pages.projects.get(project).cloned(),
            None => self.islands.project.clone(),
        };
        let pages = &mut self.islands.view_pages;
        pages.inside = Some(Inside {
            scope: scope.clone(),
            shown: pages.shown.contains(scope),
        });
        // Only its own page: the others of the project are in panes that show them at the same time.
        let slot = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(scope.mode);
        let own = slot.zip(pages.pages.get_mut(&project));
        let own = own.and_then(|(slot, pages)| pages.remove_entry(&slot));
        let pages = own.into_iter().collect();
        let pages = std::mem::replace(&mut self.project_workarea_runtime_cef_surfaces, pages);
        let snapshot = std::mem::replace(&mut self.latest_sidebar_project_snapshot, snapshot);
        let workspace = (!project.is_empty()).then(|| project.clone());
        let workspace = std::mem::replace(&mut self.agents_workspace_project_id, workspace);
        let mode = std::mem::replace(&mut self.active_mode, scope.mode);
        let parked = std::mem::take(&mut self.parked_project_workarea_surfaces);
        let windows = std::mem::take(&mut self.code_windows);
        let runtime = (scope.mode == TitlebarMode::Source)
            .then(|| self.put_in_code_runtime(&project))
            .flatten();

        let result = run(self);

        self.put_back_code_runtime(runtime);
        self.code_windows = windows;
        self.parked_project_workarea_surfaces = parked;
        self.active_mode = mode;
        self.agents_workspace_project_id = workspace;
        self.latest_sidebar_project_snapshot = snapshot;
        let pages = std::mem::replace(&mut self.project_workarea_runtime_cef_surfaces, pages);
        let scopes = &mut self.islands.view_pages;
        if !pages.is_empty() {
            scopes.pages.entry(project).or_default().extend(pages);
        }
        scopes.inside = None;
        result
    }

    /// Whether what opens a view has to say first for which project (`in_strip_project`).
    pub(crate) fn wants_strip_project(&self) -> bool {
        self.islands_on() && self.view_scope().is_none()
    }

    /// Runs `run` for the project the strip in view is about, while the strip is on screen. What opens
    /// a view then opens it for that project, never for the one Classic has.
    pub(crate) fn in_strip_project<R>(&mut self, run: impl FnOnce(&mut Self) -> R) -> R {
        if !self.wants_strip_project() {
            return run(self);
        }
        let scope = ViewScope {
            project: None,
            mode: TitlebarMode::Agents,
        };
        self.in_view_scope(Some(&scope), run)
    }

    /// Has the project at hand for a scope (`in_view_scope`). Returns false for one that is not there.
    fn know_project_of_view(&mut self, project: &str) -> bool {
        let store = self.gx_store.core.presentation();
        let key = ProjectKey::parse_workspace_project_id(project);
        let payload = key.and_then(|key| project_context_payload(store, &key));
        let snapshot = payload
            .and_then(|payload| gpui_project_snapshot_from_sidebar_contract_value(&payload).ok());
        // Its computer may be away for a moment; the project is still what it was.
        let projects = &mut self.islands.view_pages.projects;
        if let Some(snapshot) = snapshot {
            projects.insert(project.to_string(), snapshot);
        }
        projects.contains_key(project)
    }

    /// The same for a project that something names. One that is not there is refused: in the strip's
    /// project instead, a file or a command would end up in the wrong one.
    pub(crate) fn in_project_of_strip(
        &mut self,
        project: String,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        if !self.wants_strip_project() {
            return run(self, cx);
        }
        if !self.know_project_of_view(&project) {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Project not available",
                "It was removed, or its computer is not connected.",
                cx,
            );
            return;
        };
        let scope = ViewScope {
            project: Some(project),
            mode: TitlebarMode::Agents,
        };
        self.in_view_scope(Some(&scope), |app| run(app, cx));
    }

    /// `cx.listener` for what a view draws: it runs for the pane the view was drawn for.
    pub(crate) fn view_listener<E: ?Sized>(
        &self,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &E, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let pane = self.view_scope().cloned();
        cx.listener(move |this, event: &E, window, cx| {
            this.in_view_scope(pane.as_ref(), |this| run(this, event, window, cx));
            if pane.is_some() {
                this.island_view_pages_due(cx);
            }
        })
    }

    /// The page of an extension that asks for something, and the project it is of, as a scope: its
    /// pane's in Flow, and its own while it waits in Classic for that pane. Without a scope it is the
    /// one Classic has open. `None` for a page that is gone.
    pub(crate) fn extension_page(
        &self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        loaded: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<(Option<ViewScope>, Entity<CefSurface>)> {
        let asks = |page: &&ProjectWorkareaRuntimeCefSurface| {
            std::sync::Arc::ptr_eq(&page.page_loaded, loaded)
        };
        let live = self.project_workarea_runtime_cef_surfaces.get(&slot);
        if let Some(page) = live.filter(asks) {
            return Some((None, page.surface.clone()));
        }
        let parked = self.parked_project_workarea_surfaces.iter();
        let parked = parked.filter(|parked| parked.slot_key == slot);
        let parked = parked.map(|parked| (parked.project_id.clone(), &parked.owned));
        let panes = self.islands.view_pages.pages.iter();
        let panes =
            panes.filter_map(|(project, pages)| Some((Some(project.clone()), pages.get(&slot)?)));
        let (project, page) = panes.chain(parked).find(|(_, page)| asks(page))?;
        let scope = ViewScope {
            project: project.filter(|project| !project.is_empty()),
            mode: slot.titlebar_mode(),
        };
        let pane = self.view_scope_of_page(slot, loaded);
        Some((Some(pane.unwrap_or(scope)), page.surface.clone()))
    }

    /// Runs `run` for the page of an extension that asks for something. One that is gone gets nothing.
    pub(crate) fn for_extension_page(
        &mut self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        loaded: &std::sync::Arc<std::sync::atomic::AtomicBool>,
        run: impl FnOnce(&mut Self),
    ) {
        let Some((scope, _)) = self.extension_page(slot, loaded) else {
            return;
        };
        if let Some(project) = scope.as_ref().and_then(|scope| scope.project.clone()) {
            self.know_project_of_view(&project);
        }
        self.in_view_scope(scope.as_ref(), run);
    }

    /// An extension's page asks to be closed: with its pane, or alone while it waits for that one in
    /// Classic. Returns false for the page Classic has open.
    pub(crate) fn close_extension_page(
        &mut self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        loaded: &std::sync::Arc<std::sync::atomic::AtomicBool>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((Some(scope), _)) = self.extension_page(slot, loaded) else {
            return false;
        };
        if self.islands_on() {
            self.close_view_pane(&scope, cx);
        } else {
            self.release_parked_project_pages(scope.project.as_deref(), Some(scope.mode));
        }
        true
    }

    /// The pane of the strip that shows this page, known by its own load mark. A page can go from
    /// Classic to the strip and back, so what it asks for finds its pane when it asks.
    pub(crate) fn view_scope_of_page(
        &self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        loaded: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<ViewScope> {
        self.view_scope_where(slot, |page| {
            std::sync::Arc::ptr_eq(&page.page_loaded, loaded)
        })
    }

    pub(super) fn view_scope_where(
        &self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        is_it: impl Fn(&ProjectWorkareaRuntimeCefSurface) -> bool,
    ) -> Option<ViewScope> {
        let pages = &self.islands.view_pages.pages;
        let project = pages.iter().find_map(|(project, pages)| {
            let page = pages.get(&slot)?;
            is_it(page).then_some(project)
        })?;
        let mode = slot.titlebar_mode();
        let scopes = self.view_panes().into_iter().map(|(_, scope)| scope);
        let mut scopes = scopes.filter(|scope| scope.mode == mode);
        scopes.find(|scope| self.scope_project(scope) == *project)
    }

    /// The panes that show, or may show, a web page.
    fn view_panes(&self) -> Vec<(ContentId, ViewScope)> {
        let contents = &self.islands.contents;
        let panes = contents.ids().into_iter().filter_map(|id| {
            let scope = contents.view(id)?.scope()?;
            scope.may_have_page().then_some((id, scope))
        });
        panes.collect()
    }

    /// The open pane of this view, if there is one.
    pub(super) fn view_pane_of(&self, scope: &ViewScope) -> Option<ContentId> {
        let mut panes = self.view_panes().into_iter();
        panes.find_map(|(id, open)| (open == *scope).then_some(id))
    }

    /// Where the pane was drawn that the app works for right now.
    pub(crate) fn area_of_view_pane(&self, cx: &App) -> Option<cef::NewPageFrame> {
        let scope = self.view_scope()?;
        let shown = &self.islands.view_pages.shown_panes;
        let mut panes = self.view_panes().into_iter();
        let (pane, _) = panes.find(|(id, open)| open == scope && shown.contains(id))?;
        self.islands.views.get(&pane)?.read(cx).area()
    }

    pub(super) fn view_pane_on_screen(&self, id: ContentId) -> bool {
        self.islands_on() && self.islands.view_pages.shown_panes.contains(&id)
    }

    /// What a pane's page needs may have changed. Many places say so, often several of them in one
    /// go, so it is looked at once they are done.
    pub(crate) fn island_view_pages_due(&mut self, cx: &mut Context<Self>) {
        // What a pane's own page needs is being looked at already.
        if !self.islands_on()
            || self.view_scope().is_some()
            || std::mem::replace(&mut self.islands.view_pages.due, true)
        {
            return;
        }
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.sync_island_view_pages(cx));
        });
    }

    /// Which panes are on screen. In the overview only `focused` starts its page
    /// (`show_island_pages`).
    pub(super) fn show_island_view_pages(
        &mut self,
        shown: &BTreeSet<ContentId>,
        focused: Option<ContentId>,
        zoomed: bool,
        cx: &mut Context<Self>,
    ) {
        let panes = self.view_panes();
        let scopes = |wanted: &dyn Fn(&ContentId) -> bool| {
            let wanted = panes.iter().filter(|(id, _)| wanted(id));
            wanted
                .map(|(_, scope)| scope.clone())
                .collect::<Vec<ViewScope>>()
        };
        self.islands.view_pages.shown_panes = shown.clone();
        let start = scopes(&|id| shown.contains(id) && (!zoomed || focused == Some(*id)));
        let shown = scopes(&|id| shown.contains(id));
        self.islands.view_pages.start = start;
        self.islands.view_pages.shown = shown;
        self.sync_island_view_pages(cx);
    }

    /// Brings every pane's page in line with what it should show: started, shown, hidden, let go of.
    fn sync_island_view_pages(&mut self, cx: &mut Context<Self>) {
        self.islands.view_pages.due = false;
        if !self.islands_on() || self.view_scope().is_some() {
            return;
        }
        let panes = self.view_panes();
        self.refresh_view_projects(cx);
        self.let_go_of_view_pages(&panes, cx);
        // The list of views offers what the strip's project has.
        self.in_strip_project(|app| app.ensure_custom_project_views(cx));
        let mut done = Vec::new();
        for (_, scope) in &panes {
            if done.contains(&scope) {
                continue;
            }
            done.push(scope);
            let starts = self.islands.view_pages.start.contains(scope);
            if starts {
                if !cef::context_initialized() {
                    self.request_cef_runtime(cx);
                }
                self.project_editor_shell.mark_mode_awake(scope.mode, None);
                self.take_page_from_classic(scope, cx);
            }
            let cpu_frames = self.view_page_takes_cpu_frames(scope);
            self.in_view_scope(Some(scope), |app| {
                if let TitlebarMode::Extension(id) = scope.mode
                    && starts
                {
                    app.start_extension_of_pane(id, cx);
                }
                let ensure = |app: &mut Self, cx: &mut Context<Self>| {
                    app.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx)
                };
                if starts && cpu_frames {
                    cef::create_with_cpu_frames(|| ensure(app, cx));
                } else if starts {
                    ensure(app, cx);
                }
                app.update_project_workarea_runtime_cef_surface_visibility(cx);
            });
        }
        let open = panes.iter().map(|(_, scope)| scope);
        let code = open.filter(|scope| scope.mode == TitlebarMode::Source);
        let code = code.map(|scope| self.scope_project(scope)).collect();
        self.stop_code_runtimes_but_of(code, cx);
        for (id, scope) in panes {
            self.show_view_page_in_pane(id, &scope, cx);
        }
    }

    fn views_away_from_home(&self, cx: &App) -> BTreeSet<ContentId> {
        let Some(stage) = &self.islands.stage else {
            return BTreeSet::new();
        };
        let lanes = &stage.read(cx).scene.lanes;
        let away = |id: &ContentId| {
            let project = self.islands.contents.view(*id)?.project.as_ref()?;
            let project = ProjectKey::parse_workspace_project_id(project)?;
            let strip = lanes.all().find(|lane| lane.place(*id).is_some())?;
            let strip = self.islands.lanes.flow(strip.id)?;
            Some(self.gx_store_flow_lane_of_project(&project)? != strip)
        };
        let ids = self.islands.contents.ids().into_iter();
        ids.filter(|id| away(id) == Some(true)).collect()
    }

    pub(super) fn refresh_view_projects(&mut self, cx: &App) {
        let store = self.gx_store.core.presentation();
        let ids = self.islands.contents.ids();
        let projects = ids.into_iter().filter_map(|id| {
            let project = self.islands.contents.view(id)?.project.clone()?;
            let key = ProjectKey::parse_workspace_project_id(&project)?;
            // Its computer may be away for a moment; the project is still what it was.
            let Some(payload) = project_context_payload(store, &key) else {
                let last = self.islands.view_pages.projects.get(&project)?.clone();
                return Some((project, last));
            };
            let snapshot = gpui_project_snapshot_from_sidebar_contract_value(&payload).ok()?;
            Some((project, snapshot))
        });
        self.islands.view_pages.projects = projects.collect();
        self.islands.view_pages.away = self.views_away_from_home(cx);
    }

    /// Lets go of the pages no open pane shows any more.
    fn let_go_of_view_pages(&mut self, panes: &[(ContentId, ViewScope)], cx: &mut Context<Self>) {
        let held = panes.iter().filter_map(|(_, scope)| {
            let slot = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(scope.mode)?;
            Some((self.scope_project(scope), slot))
        });
        let held = held.collect::<Vec<_>>();
        for (project, pages) in &mut self.islands.view_pages.pages {
            pages.retain(|slot, page| {
                let kept = held.iter().any(|(of, held)| of == project && held == slot);
                if !kept {
                    hide(page, cx);
                }
                kept
            });
        }
        let pages = &mut self.islands.view_pages.pages;
        pages.retain(|_, pages| !pages.is_empty());
    }

    /// Classic has this view of the project open: its page goes on here, and never runs twice. One
    /// that is a child view of the window can't be drawn in a pane, so it closes and loads again.
    fn take_page_from_classic(&mut self, scope: &ViewScope, cx: &mut Context<Self>) {
        let project = self.scope_project(scope);
        let Some(slot) = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(scope.mode) else {
            return;
        };
        let pages = &self.islands.view_pages.pages;
        if pages
            .get(&project)
            .is_some_and(|pages| pages.contains_key(&slot))
        {
            return;
        }
        let classics =
            project.is_empty() || self.agents_workspace_project_id.as_deref() == Some(&project);
        let live = self.project_workarea_runtime_cef_surfaces.get(&slot);
        // One that came from a pane is that project's, whatever project Classic went to since.
        let lent = self.islands.view_pages.lent.get(&slot);
        let lent = lent.filter(|(_, mark)| {
            live.is_some_and(|page| std::sync::Arc::ptr_eq(&page.page_loaded, mark))
        });
        let classics = lent.map_or(classics, |(owner, _)| *owner == project);
        let app_wide = live.is_some_and(|page| page.is_app_wide(slot));
        // The one that waited for this pane comes before the one Classic showed everywhere, which
        // goes along only from the project Classic is in.
        let own = (app_wide || !(classics && live.is_some()))
            .then(|| self.take_parked_page_of(&project, slot))
            .flatten();
        let page = own.or_else(|| {
            let live = &mut self.project_workarea_runtime_cef_surfaces;
            classics.then(|| live.remove(&slot)).flatten()
        });
        let Some(page) = page else {
            return;
        };
        hide(&page, cx);
        if page.surface.read(cx).is_windowless() {
            let pages = self.islands.view_pages.pages.entry(project).or_default();
            pages.insert(slot, page);
            // An extension's page was told of Classic's project, or of another strip's.
            self.in_view_scope(Some(scope), |app| app.send_context_to_extension_views(cx));
        }
    }

    /// Classic is back: the pages of the strip wait for it, or for the strip, where Classic keeps
    /// the ones of a project that was left.
    pub(super) fn hand_view_pages_to_classic(&mut self, cx: &mut Context<Self>) {
        let scopes = &mut self.islands.view_pages;
        scopes.shown.clear();
        scopes.start.clear();
        let pages = std::mem::take(&mut scopes.pages);
        let classics = self.agents_workspace_project_id.clone().unwrap_or_default();
        for (project, pages) in pages {
            for (slot, page) in pages {
                hide(&page, cx);
                if page.runtime_url.project_view_key.is_some() {
                    self.park_custom_project_view(page);
                } else if page.is_app_wide(slot)
                    && (project.is_empty() || project == classics)
                    && !self
                        .project_workarea_runtime_cef_surfaces
                        .contains_key(&slot)
                {
                    let lent = (project.clone(), page.page_loaded.clone());
                    self.islands.view_pages.lent.insert(slot, lent);
                    let live = &mut self.project_workarea_runtime_cef_surfaces;
                    live.insert(slot, page);
                } else {
                    // Classic has one page of an extension for every project, so only its own
                    // project's goes there. The others wait for their panes, with what was typed in
                    // them.
                    self.park_page_from_flow(page, slot, project.clone());
                }
            }
        }
        for view in self.islands.views.values() {
            view.update(cx, |view, cx| view.set_page(None, cx));
        }
        self.send_context_to_extension_views(cx);
    }

    pub(super) fn view_page(&self, scope: &ViewScope) -> Option<&ProjectWorkareaRuntimeCefSurface> {
        let slot = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(scope.mode)?;
        let pages = &self.islands.view_pages.pages;
        pages.get(&self.scope_project(scope))?.get(&slot)
    }

    fn show_view_page_in_pane(&mut self, id: ContentId, scope: &ViewScope, cx: &mut Context<Self>) {
        let Some(pane) = self.islands.views.get(&id).cloned() else {
            return;
        };
        let page = self.view_page(scope).map(|page| page.surface.clone());
        let surface = page.clone();
        let shown = self.islands.view_pages.shown.contains(scope);
        let new = pane.update(cx, |pane, cx| {
            // What stands in for a page that is not there changes as it starts.
            if shown {
                cx.notify();
            }
            pane.set_page(page, cx)
        });
        if let Some(surface) = surface.filter(|_| new) {
            let scope = scope.clone();
            cx.subscribe(&surface, move |app, surface, _: &PageStaysBlank, cx| {
                app.open_blank_view_page_again(&scope, &surface, cx);
            })
            .detach();
        }
        if new && self.islands.focused == Some(id) {
            self.islands_hand_over_keyboard();
        }
    }

    /// The page on screen never drew, and holds nothing the user would lose: it is made again, the
    /// second time with CPU frames, as a tab of the Browser is (app/browser_blank_page.rs). Mostly
    /// only its frame clock never started, which a new page does not repeat.
    fn open_blank_view_page_again(
        &mut self,
        scope: &ViewScope,
        surface: &Entity<CefSurface>,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(scope.mode) else {
            return;
        };
        let project = self.scope_project(scope);
        let scopes = &mut self.islands.view_pages;
        let tries = scopes.blank.entry((project, slot)).or_default();
        if *tries >= 2 {
            return;
        }
        *tries += 1;
        eprintln!("Ghostex: a page of a pane stayed blank; opening it again");
        let blank = surface.clone();
        self.sleep_view_pages(|_, page, _| *page == blank, cx);
        self.island_view_pages_due(cx);
    }

    fn view_page_takes_cpu_frames(&self, scope: &ViewScope) -> bool {
        let slot = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(scope.mode);
        let page = slot.map(|slot| (self.scope_project(scope), slot));
        let tries = page.and_then(|page| self.islands.view_pages.blank.get(&page));
        tries.is_some_and(|tries| *tries >= 2)
    }

    /// The page in it asked to close.
    pub(crate) fn close_view_pane(&mut self, scope: &ViewScope, cx: &mut Context<Self>) {
        if let (Some(id), Some(stage)) = (self.view_pane_of(scope), self.islands.stage.clone()) {
            stage.update(cx, |stage, cx| stage.remove_contents(&[id], cx));
            self.islands_reconcile(cx);
        }
    }

    /// Who takes the keys while the focused island shows a view with a page of its own.
    pub(super) fn island_view_keyboard_owner(&self) -> Option<ShellKeyboardOwner> {
        let view = self.islands.contents.view(self.islands.focused?)?;
        // Files keeps its keys: the page is only part of it.
        let scope = view
            .scope()
            .filter(|scope| scope.mode != TitlebarMode::Manage)?;
        if self.view_field_covers_page(&scope) {
            return Some(ShellKeyboardOwner::GpuiViewPanelSurface);
        }
        let page = self.view_page(&scope)?;
        Some(ShellKeyboardOwner::IslandPage(page.surface.clone()))
    }

    /// A website's address card or a drawing's rename field is in the page's place.
    fn view_field_covers_page(&self, scope: &ViewScope) -> bool {
        let TitlebarMode::Extension(id) = scope.mode else {
            return false;
        };
        let project = self.scope_project(scope);
        self.project_views.website_editor(id, &project).is_some()
            || (scope.mode.is_canvas() && self.canvas.dialog_of(&project).is_some())
    }

    /// Runs `run` for every open pane of an extension, a website or a view of the user's own.
    pub(crate) fn for_each_extension_pane(&mut self, mut run: impl FnMut(&mut Self, ExtensionId)) {
        for (_, scope) in self.view_panes() {
            if let TitlebarMode::Extension(id) = scope.mode {
                self.in_view_scope(Some(&scope), |app| run(app, id));
            }
        }
    }

    /// Files is in a pane on screen. The pane draws only when something in it changed, not with every
    /// frame of the window, so Files not having been drawn in one says nothing.
    pub(crate) fn files_pane_on_screen(&self) -> bool {
        let mut shown = self.islands.view_pages.shown.iter();
        self.islands_on() && shown.any(|scope| scope.mode == TitlebarMode::Manage)
    }

    /// A pane on screen shows this view of the project.
    pub(crate) fn pane_shows_extension(&self, id: ExtensionId, project: &str) -> bool {
        let mode = TitlebarMode::Extension(id);
        let mut shown = self.islands.view_pages.shown.iter();
        shown.any(|scope| scope.mode == mode && self.scope_project(scope) == project)
    }

    /// An open pane, on screen or not, is this view of the project.
    pub(crate) fn pane_holds_extension(&self, id: ExtensionId, project: &str) -> bool {
        let mode = TitlebarMode::Extension(id);
        let mut panes = self.view_panes().into_iter();
        self.islands_on()
            && panes.any(|(_, scope)| scope.mode == mode && self.scope_project(&scope) == project)
    }

    /// An open pane keeps this project's views going.
    pub(crate) fn pane_is_of_project(&self, project: &str) -> bool {
        self.islands_on() && self.islands.view_pages.projects.contains_key(project)
    }

    /// The pane of the Work view, which there is one of.
    pub(crate) fn work_pane(&self) -> Option<ViewScope> {
        let mut panes = self.view_panes().into_iter().map(|(_, scope)| scope);
        panes.find(|scope| scope.mode == TitlebarMode::Work)
    }

    /// A link or a new window of a page in a pane opens beside it.
    pub(crate) fn island_view_opens_page(
        &mut self,
        project: String,
        mode: TitlebarMode,
        url: String,
        placement: cef::BrowserPopupPlacement,
        cx: &mut Context<Self>,
    ) {
        let scope = |project| ViewScope { project, mode };
        let by = self
            .view_pane_of(&scope(Some(project.clone())))
            .or_else(|| self.view_pane_of(&scope(None)));
        // Only a page the user is on takes them to another.
        let go = placement == cef::BrowserPopupPlacement::Selected && self.islands.focused == by;
        let reuse = GpuiBrowserRendererOpenReuse::None;
        self.islands_open_page(project, url, reuse, Near::Island(by), go, cx);
    }

    pub(crate) fn island_view_page_at(
        &self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        url: &ProjectWorkareaRealRuntimeUrl,
    ) -> Option<&ProjectWorkareaRuntimeCefSurface> {
        let mut pages = self.islands.view_pages.pages.values();
        pages.find_map(|pages| {
            pages
                .get(&slot)
                .filter(|page| page.matches_runtime_url(url))
        })
    }

    /// Those that follow Ghostex's own light or dark look.
    pub(crate) fn themed_island_view_surfaces(
        &self,
        themed: impl Fn(&ProjectWorkareaCefSurfaceSlotKey) -> bool,
    ) -> Vec<Entity<CefSurface>> {
        let pages = self.islands.view_pages.pages.values().flatten();
        let pages = pages.filter(|(slot, _)| themed(slot));
        pages.map(|(_, page)| page.surface.clone()).collect()
    }

    /// Closes the pages that `due` picks. Their panes stay, and load them again when they are back
    /// in view. Returns whether there were any.
    pub(super) fn sleep_view_pages(
        &mut self,
        due: impl Fn(ProjectWorkareaCefSurfaceSlotKey, &Entity<CefSurface>, &App) -> bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut slept = false;
        for pages in self.islands.view_pages.pages.values_mut() {
            pages.retain(|slot, page| {
                let sleeps = due(*slot, &page.surface, cx);
                if sleeps {
                    hide(page, cx);
                }
                slept |= sleeps;
                !sleeps
            });
        }
        if slept {
            self.stop_code_runtimes_but_of(Vec::new(), cx);
            for (id, scope) in self.view_panes() {
                self.show_view_page_in_pane(id, &scope, cx);
            }
        }
        slept
    }

    /// The projects whose VS Code runs in a pane, or shows in one.
    pub(super) fn projects_with_code_pages(&self) -> Vec<String> {
        let scopes = &self.islands.view_pages;
        let slot = ProjectWorkareaCefSurfaceSlotKey::Source;
        let run = scopes
            .pages
            .iter()
            .filter(|(_, pages)| pages.contains_key(&slot));
        let shown = scopes.shown.iter();
        let shown = shown.filter(|scope| scope.mode == TitlebarMode::Source);
        let shown = shown.map(|scope| self.scope_project(scope));
        run.map(|(project, _)| project.clone())
            .chain(shown)
            .collect()
    }

    /// The editor these pages were served by is gone.
    pub(super) fn close_code_pages_of(
        &mut self,
        machine: &CodeMachine,
        cx: &mut Context<Self>,
    ) -> bool {
        let slot = ProjectWorkareaCefSurfaceSlotKey::Source;
        let mut closed = false;
        for (project, pages) in &mut self.islands.view_pages.pages {
            if CodeMachine::of_project(project) != *machine {
                continue;
            }
            if let Some(page) = pages.remove(&slot) {
                hide(&page, cx);
                closed = true;
            }
        }
        closed
    }
}

/// Work lists the tickets of every project, and Claude, Grok and the like know nothing of projects.
pub(super) fn is_of_every_project(mode: TitlebarMode) -> bool {
    mode == TitlebarMode::Work || WebPlace::from_mode(mode).is_some()
}

fn hide(page: &ProjectWorkareaRuntimeCefSurface, cx: &mut Context<GhostexGpuiApp>) {
    page.surface
        .update(cx, |surface, _| surface.set_visible(false));
}
