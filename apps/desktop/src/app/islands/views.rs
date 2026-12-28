//! Classic's project views (Files, Changes, Browser, Code, Project Board, Automate, extensions)
//! hosted inside movable, multi-tab Flow islands.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q99 A, Q100 B, Q102 "New pane"): "New pane" opens
//! a movable island next to the current chats, starting on the view picker. It is a button in the
//! bar of every pane (new_pane_menu.rs). A `+` button in the
//! island's bar adds an empty tab for more inside that same island (`adds_tabs` in bar.rs), and tabs drag out to split or drag
//! together to combine just as in the islands GPUI demo.

use std::collections::BTreeSet;
use std::rc::Rc;

use ghostex_islands_core::{ContentId, TileId};
use gpui::{AnyElement, App, AppContext as _, Context, SharedString, Window};

use super::body::Body;
use super::page_links::Near;
use super::stage::Face;
use super::view_pages::{ViewScope, is_of_every_project};
use super::view_pane::ViewPane;
use crate::GhostexGpuiApp;
use crate::app::claude_web::WebPlace;
use crate::app::helpers::HeaderSlot;
use crate::app::model::TitlebarMode;
use crate::app::render::view_picker::ViewPickerCards;
use crate::app::workarea::extension_views::forget_failed_extension_start;

/// Which view tab an island holds. `mode: None` is an empty picker tab waiting for the user to pick
/// a view. `id` distinguishes separate picker or view tabs inside `Contents`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ViewKey {
    pub(super) id: u64,
    pub(super) mode: Option<TitlebarMode>,
    /// The project it was opened for, as the window names it, for a view that keeps it.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// VS Code, extensions and websites hold what the user does in them (an open file, a search, a sign-in), so they stay with the folder they were opened for when the pane is dragged to another strip or the user goes to a worktree's chat beside it. Files, Changes, Board and Automate have nothing to lose and follow the strip (`view_project_snapshot`).
    pub(super) project: Option<String>,
}

impl ViewKey {
    pub(super) fn scope(&self) -> Option<ViewScope> {
        Some(ViewScope {
            project: self.project.clone(),
            mode: self.mode?,
        })
    }
}

/// Whether a view stays with the project it was opened for.
pub(super) fn keeps_project(mode: TitlebarMode) -> bool {
    matches!(mode, TitlebarMode::Source | TitlebarMode::Extension(_)) && !is_of_every_project(mode)
}

impl GhostexGpuiApp {
    /// Opens a new movable pane (starting on the view picker) beside the focused island in the
    /// strip in view: New pane (new_pane_menu.rs) and its hotkey.
    pub(crate) fn islands_open_new_pane(&mut self, cx: &mut Context<Self>) {
        if !self.islands_on() {
            return;
        }
        self.islands_uncover();
        let stage = self.islands_stage(cx);
        let content = self.islands.contents.view_opened(None);
        let by = self.islands.focused.filter(|by| !self.is_popped_out(*by));
        if let Some(by) = by {
            self.islands.contents.came_from(content.id, by);
        }
        stage.update(cx, |stage, cx| stage.open_beside(content, by, true, cx));
        self.islands_reconcile(cx);
    }

    /// Adds a new view picker tab inside an existing island (`+` button in the island's bar).
    pub(super) fn islands_add_view_tab(&mut self, tile: TileId, cx: &mut Context<Self>) {
        if !self.islands_on() {
            return;
        }
        self.islands_uncover();
        let stage = self.islands_stage(cx);
        let content = self.islands.contents.view_opened(None);
        let by = stage
            .read(cx)
            .scene
            .lanes
            .tile(tile)
            .map(|t| t.content().id);
        if let Some(by) = by {
            self.islands.contents.came_from(content.id, by);
        }
        stage.update(cx, |stage, cx| stage.open_tab_in(tile, content, cx));
        self.islands_reconcile(cx);
    }

    /// New tab, by its key: an empty tab in the pane the user is in where that one has the +, else a
    /// new web page in a pane of its own.
    ///
    /// CDXC:Hotkeys 2026-12-28 DECISION:
    /// User: "when we do cmd + tab pls just open empty pane tab so he can open something else not just browser" (they meant Cmd+T, which the question was about). In a pane with only chats, and with nothing open, it opens a web page in a new pane as before.
    pub(super) fn islands_new_tab(&mut self, cx: &mut Context<Self>) {
        let covered = self.islands_covered();
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        let tile = stage
            .filter(|stage| !covered && !stage.scene.in_overview())
            .and_then(|stage| {
                let tile = stage.scene.lanes.current()?.focused()?;
                stage.adds_tabs(tile).then_some(tile.id)
            });
        match tile {
            Some(tile) => self.islands_add_view_tab(tile, cx),
            None => self.islands_new_page(None, cx),
        }
    }

    /// The user picked `mode` in the picker of view tab `id`.
    pub(crate) fn island_view_pick_mode(
        &mut self,
        id: ContentId,
        mode: TitlebarMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // In Flow every chat, website and terminal is a pane or a tab of its own, not a view with
        // tabs: a new one comes where the picker was.
        let asked = self.gx_store_asked_from();
        let stage = self.islands_stage(cx);
        let waits = match mode {
            TitlebarMode::Agents => {
                self.island_waits_for_pick(id, false, Self::gx_store_start_flow_chat, cx)
            }
            TitlebarMode::Browser => {
                let project = self.view_project_id().map(str::to_string);
                // Among other tabs the page is one of them too.
                let lanes = &stage.read(cx).scene.lanes;
                let tile = lanes.place(id).and_then(|place| lanes.tile(place.tile));
                let near = match tile.is_some_and(|tile| tile.tabs.len() > 1) {
                    true => Near::Tab(id),
                    false => Near::Island(None),
                };
                self.islands_new_page_near(project, near, cx);
                false
            }
            TitlebarMode::Terminal => {
                self.island_waits_for_pick(id, true, Self::islands_new_terminal, cx)
            }
            _ => return self.island_view_picked(id, mode, None, cx),
        };
        if waits {
            self.islands_reconcile(cx);
            return;
        }
        // A chat or a terminal comes once gxserver has answered. Where the picker was all there is,
        // the strip is empty until then and would put a message box of its own beside it.
        if mode != TitlebarMode::Browser {
            self.islands_expect_chat();
        }
        stage.update(cx, |stage, cx| stage.remove_contents(&[id], cx));
        self.islands_reconcile(cx);
        self.gx_store_pane_made_room(&asked);
    }

    pub(super) fn island_view_picked(
        &mut self,
        id: ContentId,
        mode: TitlebarMode,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if mode == TitlebarMode::Agents {
            return;
        }
        if mode.is_project_editor_mode() {
            self.mark_project_editor_mode_awake(mode, cx);
        }
        let project = project.or_else(|| self.view_project_id().map(str::to_string));
        let project = project.filter(|_| keeps_project(mode));
        if project.is_some() || is_of_every_project(mode) {
            let scope = ViewScope {
                project: project.clone(),
                mode,
            };
            if let Some(open) = self.view_pane_of(&scope) {
                self.island_view_is_open(id, open, cx);
                return;
            }
        }
        self.islands.contents.set_view(id, mode, project);
        if let TitlebarMode::Extension(extension) = mode {
            forget_failed_extension_start(extension);
        }
        if let Some(pane) = self.islands.views.get(&id).cloned() {
            pane.update(cx, |pane, cx| pane.set_mode(Some(mode), cx));
        }
        self.islands_reconcile(cx);
    }

    /// The view picked in `picker` is open already, as `open`: there is one of it for a project, so
    /// the user goes there, and the picker closes.
    fn island_view_is_open(&mut self, picker: ContentId, open: ContentId, cx: &mut Context<Self>) {
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| {
            stage.remove_contents(&[picker], cx);
            stage.focus_content(open, cx);
        });
        self.islands_reconcile(cx);
    }

    /// The pane the user is in, when it is an empty one. One that waits for what was picked in it shows
    /// no cards.
    pub(super) fn focused_island_picker(&self) -> Option<ContentId> {
        let focused = self.islands.focused?;
        let view = self.islands.contents.view(focused)?;
        let empty = view.mode.is_none() && self.island_waits(focused).is_none();
        empty.then_some(focused)
    }

    /// The cards of an empty pane.
    pub(crate) fn island_view_cards(
        &self,
        pane: ContentId,
        cx: &App,
    ) -> Option<Rc<ViewPickerCards>> {
        self.islands.views.get(&pane)?.read(cx).cards()
    }

    /// Keeps only the live `ViewPane` entities whose content is still open in the strip.
    pub(super) fn keep_island_views(&mut self, open: &BTreeSet<ContentId>) {
        self.islands.views.retain(|id, _| open.contains(id));
        self.islands_keep_picks(open);
    }

    /// Creates live `ViewPane` entities for view tabs that are on screen.
    pub(super) fn show_island_views(
        &mut self,
        shown: &BTreeSet<ContentId>,
        focused: Option<ContentId>,
        zoomed: bool,
        cx: &mut Context<Self>,
    ) {
        let app = cx.entity().downgrade();
        for &id in shown {
            let mode = self.islands.contents.view(id).and_then(|view| view.mode);
            if let Some(mode) = mode.filter(|mode| mode.is_project_editor_mode()) {
                if !self.project_editor_shell.is_mode_awake(mode) {
                    self.mark_project_editor_mode_awake(mode, cx);
                }
            }
            if let Some(pane) = self.islands.views.get(&id).cloned() {
                pane.update(cx, |pane, cx| pane.set_mode(mode, cx));
            } else {
                let app = app.clone();
                let pane = cx.new(|cx| ViewPane::new(app, id, mode, cx));
                self.islands.views.insert(id, pane);
            }
        }
        self.show_island_view_pages(shown, focused, zoomed, cx);
    }

    /// Whether a text box, or something else that takes keys, of the focused view has the keyboard.
    pub(crate) fn island_view_holds_keyboard(&self, window: &Window, cx: &App) -> bool {
        let focused = self.islands.focused.filter(|_| self.islands_on());
        let pane = focused.and_then(|id| self.islands.views.get(&id));
        pane.is_some_and(|pane| pane.read(cx).holds_keyboard(window, cx))
    }

    /// The view's name, and the project's when it is not the one of the strip it is in.
    fn island_view_title(&self, id: ContentId, view: &ViewKey, mode: TitlebarMode) -> SharedString {
        let label = match (&view.project, mode.is_canvas()) {
            (Some(project), true) => self.canvas_tab_label_of(project),
            _ => mode.tab_label().to_string(),
        };
        let projects = &self.islands.view_pages.projects;
        let project = view
            .project
            .as_ref()
            .and_then(|project| projects.get(project));
        match project.filter(|_| self.islands.view_pages.away.contains(&id)) {
            Some(project) => format!("{label} · {}", project.display_name).into(),
            None => label.into(),
        }
    }

    /// What the strip's bar shows for a view tab.
    pub(super) fn island_view_face(&self, id: ContentId, view: &ViewKey) -> Face {
        let (title, icon) = match view.mode {
            Some(mode) => (self.island_view_title(id, view, mode), mode.tab_icon()),
            None => (
                SharedString::from(ghostex_i18n::tr("New tab").to_string()),
                HeaderSlot::NewPane.icon(),
            ),
        };
        Face {
            title,
            icon: None,
            view_icon: Some(icon),
            view_rows: view
                .scope()
                .map_or_else(Vec::new, |scope| self.view_rows(&scope)),
            terminal: false,
            page: None,
            heard: false,
            dot: None,
            doing: None,
            both: false,
            body: self.islands.views.get(&id).cloned().map(Body::View),
        }
    }

    /// Renders a Classic view inside an island's `ViewPane`. Nothing when it is not open any more.
    pub(super) fn render_island_view_surface(
        &mut self,
        id: ContentId,
        mode: TitlebarMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scope = self.islands.contents.view(id)?.scope()?;
        if mode.is_project_editor_mode() && !self.project_editor_shell.is_mode_awake(mode) {
            self.mark_project_editor_mode_awake(mode, cx);
        }
        match WebPlace::from_mode(mode) {
            // A login renamed away or removed in Settings moves the page to another.
            Some(WebPlace::Grok) => self.sync_grok_web_page_if_moved(cx),
            // The address bar's text field needs the window to be made.
            Some(WebPlace::Link) => self.ensure_custom_link_address_input(window, cx),
            _ => {}
        }
        let scope = scope.may_have_page().then_some(scope);
        Some(self.in_view_scope(scope.as_ref(), |app| {
            app.render_project_editor_surface(mode, window, cx)
        }))
    }
}
