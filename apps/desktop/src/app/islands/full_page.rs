//! What takes Classic's work area over (claude_web/takeover.rs), and every other way to a view
//! that comes from outside the strip: the app's own pages (Agents Hub, All Automations, Usage,
//! Storage, Media Gen) are in the strip's place like the Inbox (inbox.rs), and a web page (Claude,
//! Grok, Codex, Hermes, a link of the sidebar) is a pane of the strip.

use std::path::PathBuf;
use std::time::Duration;

use ghostex_gx_core::ProjectKey;
use ghostex_islands_core::ContentId;
use gpui::{AnyElement, Context, FocusHandle, Focusable as _, IntoElement as _, Window};

use super::view_pages::ViewScope;
use crate::GhostexGpuiApp;
use crate::app::claude_web::{TakeoverPage, WebPlace};
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;

/// How long a folder that was just opened may take to be a project of the sidebar.
const FOLDER_LOOKS: usize = 50;
const FOLDER_LOOK_EVERY: Duration = Duration::from_millis(100);

impl GhostexGpuiApp {
    /// The app's own page in the strip's place, while the window shows the strip.
    pub(crate) fn islands_full_page(&self) -> Option<TakeoverPage> {
        self.islands.full_page.filter(|_| self.islands_on())
    }

    /// Whether the Inbox or another page of the app is in the strip's place.
    pub(crate) fn islands_covered(&self) -> bool {
        self.islands_inbox().is_some() || self.islands_full_page().is_some()
    }

    /// Something opened in the strip, so it is what the window shows.
    pub(super) fn islands_uncover(&mut self) {
        self.islands.inbox = None;
        self.islands.full_page = None;
    }

    pub(crate) fn islands_show_takeover(
        &mut self,
        page: TakeoverPage,
        cx: &mut Context<Self>,
    ) -> bool {
        match page {
            TakeoverPage::Web(place) => return self.islands_show_view(place.mode(), cx),
            TakeoverPage::Inbox => self.islands_show_inbox(cx),
            _ if self.islands_full_page() == Some(page) => {}
            _ => {
                self.islands_uncover();
                // Made anew, for what it shows is of now. Classic's own stays as it is there.
                self.forget_takeover_page(page);
                self.islands.full_page = Some(page);
                self.islands_reconcile(cx);
                self.islands_hand_over_keyboard();
            }
        }
        cx.notify();
        true
    }

    fn forget_takeover_page(&mut self, page: TakeoverPage) {
        match page {
            TakeoverPage::AgentsHub => self.agents_hub_takeover = None,
            TakeoverPage::Usage => self.usage_takeover = None,
            TakeoverPage::Storage => self.storage_takeover = None,
            TakeoverPage::MediaGen => self.media_gen_takeover = None,
            TakeoverPage::Achievements => self.achievements_takeover = None,
            TakeoverPage::LivePages => self.live_pages_takeover = None,
            TakeoverPage::AllAutomations | TakeoverPage::Inbox | TakeoverPage::Web(_) => {}
        }
    }

    /// Back to the strip. Returns whether a page was in its place.
    pub(crate) fn islands_leave_full_page(&mut self, cx: &mut Context<Self>) -> bool {
        if self.islands_leave_inbox(cx) {
            return true;
        }
        let Some(page) = self.islands_full_page() else {
            return false;
        };
        self.islands.full_page = None;
        self.forget_takeover_page(page);
        self.islands_reconcile(cx);
        self.islands_hand_over_keyboard();
        cx.notify();
        true
    }

    /// What has the keyboard while a page is in the strip's place.
    pub(crate) fn islands_cover_focus(&self, cx: &gpui::App) -> Option<FocusHandle> {
        match self.islands_full_page() {
            None => self.islands_inbox_focus(cx),
            Some(TakeoverPage::AgentsHub) => {
                Some(self.agents_hub_takeover.as_ref()?.focus_handle(cx))
            }
            Some(TakeoverPage::Usage) => Some(self.usage_takeover.as_ref()?.focus_handle(cx)),
            Some(TakeoverPage::Storage) => {
                Some(self.storage_takeover.as_ref()?.read(cx).focus.clone())
            }
            Some(TakeoverPage::MediaGen) => {
                Some(self.media_gen_takeover.as_ref()?.read(cx).focus.clone())
            }
            Some(TakeoverPage::Achievements) => {
                Some(self.achievements_takeover.as_ref()?.read(cx).focus.clone())
            }
            Some(TakeoverPage::LivePages) => {
                Some(self.live_pages_takeover.as_ref()?.read(cx).focus.clone())
            }
            Some(_) => None,
        }
    }

    pub(super) fn render_islands_full_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = match self.islands_full_page()? {
            TakeoverPage::AgentsHub => self.agents_hub_takeover_view(window, cx).into_any_element(),
            TakeoverPage::AllAutomations => {
                self.render_native_automate_all_projects_surface(window, cx)
            }
            TakeoverPage::Usage => self.usage_takeover_view(window, cx).into_any_element(),
            TakeoverPage::Storage => self.render_storage_page(window, cx),
            TakeoverPage::MediaGen => self.media_gen_takeover_view(window, cx).into_any_element(),
            TakeoverPage::Achievements => self
                .achievements_takeover_view(window, cx)
                .into_any_element(),
            TakeoverPage::LivePages => self.live_pages_takeover_view(window, cx).into_any_element(),
            TakeoverPage::Inbox | TakeoverPage::Web(_) => return None,
        };
        Some(page)
    }

    /// Goes to the pane of this view, or opens one beside the focused island: for the project the
    /// app works for (`in_strip_project`), else the one in view. Returns whether it has the view.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// Every view opened in Classic's side panel, also from Flow. So Commit left Flow, and showed the changes of the project selected in Classic instead of the one it was pressed for. Whatever opens a view in Classic ends here while Flow is on screen (`activate_mode`).
    pub(crate) fn islands_show_view(&mut self, mode: TitlebarMode, cx: &mut Context<Self>) -> bool {
        if self.wants_strip_project() {
            return self.in_strip_project(|app| app.islands_show_view(mode, cx));
        }
        if !self.titlebar_mode_available(mode) {
            return false;
        }
        // The strip changes once the app is done working for this project.
        let project = self.view_scope().and_then(|scope| scope.project.clone());
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.islands_show_view_of(mode, project, None, cx);
                cx.notify();
            });
        });
        true
    }

    /// Opens or focuses `mode` right of `by` (when given), else beside the focused island.
    pub(crate) fn islands_show_view_beside(
        &mut self,
        mode: TitlebarMode,
        project: Option<String>,
        by: Option<ContentId>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.gx_air_keeps_out(cx) {
            return false;
        }
        self.islands_show_view_of(mode, project, by, cx);
        cx.notify();
        true
    }

    fn islands_show_view_of(
        &mut self,
        mode: TitlebarMode,
        project: Option<String>,
        by: Option<ContentId>,
        cx: &mut Context<Self>,
    ) {
        match mode {
            TitlebarMode::Agents => {}
            TitlebarMode::Browser => self.islands_new_page(None, cx),
            TitlebarMode::Terminal => self.islands_terminal(cx),
            TitlebarMode::SideChat => {
                let side_chat = self.current_side_chat_tab().and_then(|tab| tab.key());
                if let Some(side_chat) = side_chat {
                    self.islands_open_side_chat(side_chat, None, cx);
                }
            }
            _ => {
                let open = self.islands_view_in_strip(mode, project.as_deref(), cx);
                match open {
                    Some(open) => {
                        self.islands_uncover();
                        if let Some(by) = by {
                            self.islands.contents.came_from(open, by);
                        }
                        let stage = self.islands_stage(cx);
                        stage.update(cx, |stage, cx| match by {
                            Some(by) => stage.move_beside(open, by, true, cx),
                            None => stage.focus_content(open, cx),
                        });
                        self.islands_reconcile(cx);
                        self.islands_hand_over_keyboard();
                    }
                    None => _ = self.islands_open_view(mode, project, by, true, cx),
                }
            }
        }
    }

    /// Opens the view as a pane beside `by`, or beside the focused island when `by` is `None`.
    fn islands_open_view(
        &mut self,
        mode: TitlebarMode,
        project: Option<String>,
        by: Option<ContentId>,
        go: bool,
        cx: &mut Context<Self>,
    ) -> ContentId {
        if go {
            self.islands_uncover();
        }
        if mode.is_project_editor_mode() {
            self.mark_project_editor_mode_awake(mode, cx);
        }
        let project = project.or_else(|| self.view_project_id().map(str::to_string));
        let project = project.filter(|_| super::views::keeps_project(mode));
        let content = self.islands.contents.view_opened(Some(mode));
        self.islands.contents.set_view(content.id, mode, project);
        let focused = self.islands.focused.filter(|by| !self.is_popped_out(*by));
        let by = by.or(focused);
        if let Some(by) = by {
            self.islands.contents.came_from(content.id, by);
        }
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| stage.open_beside(content, by, go, cx));
        self.islands_reconcile(cx);
        content.id
    }

    /// Goes to the strip of the project, before a view of it opens there. Classic is told of the
    /// project instead and opens the view once it is there.
    pub(crate) fn islands_go_to_project_of_view(
        &mut self,
        project_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = ProjectKey::parse_workspace_project_id(project_id) {
            self.islands_focus_project(&project, cx);
        }
    }

    pub(crate) fn islands_open_view_of(
        &mut self,
        mode: TitlebarMode,
        project_id: String,
        cx: &mut Context<Self>,
    ) {
        self.islands_go_to_project_of_view(&project_id, cx);
        self.in_project_of_strip(project_id, cx, |app, cx| {
            app.islands_show_view(mode, cx);
        });
    }

    /// Opens VS Code of the project and runs `run` with its server, which has started by then.
    pub(crate) fn islands_with_code_of<R>(
        &mut self,
        project_id: String,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> R {
        self.islands_open_view_of(TitlebarMode::Source, project_id.clone(), cx);
        let scope = ViewScope {
            project: Some(project_id),
            mode: TitlebarMode::Source,
        };
        self.in_view_scope(Some(&scope), |app| {
            app.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
            run(app, cx)
        })
    }

    /// Opens VS Code for the project of a folder, which may have been added a moment ago.
    pub(crate) fn islands_open_code_of_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |app, cx| {
            for _ in 0..FOLDER_LOOKS {
                let found = app.update(cx, |app, cx| {
                    let folders = app.gx_store_local_project_folders();
                    let project = folders.into_iter().find(|(_, path)| *path == folder);
                    let Some((project, _)) = project else {
                        return false;
                    };
                    app.islands_open_view_of(TitlebarMode::Source, project, cx);
                    true
                });
                if !matches!(found, Ok(false)) {
                    return;
                }
                cx.background_executor().timer(FOLDER_LOOK_EVERY).await;
            }
        })
        .detach();
    }

    /// The open, unpopped island of `(project_id, session_id)` in the strip, if it is there.
    pub(crate) fn island_of_session(
        &self,
        project_id: &str,
        session_id: &str,
        cx: &gpui::App,
    ) -> Option<ContentId> {
        let project = ProjectKey::parse_workspace_project_id(project_id)?;
        let session = ghostex_gx_core::SessionKey {
            machine: project.machine,
            project_id: project.project_id,
            session_id: session_id.to_string(),
        };
        let id = self.islands.contents.id_of(&session)?;
        if self.is_popped_out(id) {
            return None;
        }
        let stage = self.islands.stage.as_ref()?.read(cx);
        stage
            .scene
            .lanes
            .all()
            .any(|lane| lane.place(id).is_some())
            .then_some(id)
    }

    /// Opens the view in the strip of its project, on screen or not, while the user stays where they
    /// are. Returns false when nothing of the project is open.
    pub(crate) fn islands_open_view_unshown(
        &mut self,
        mode: TitlebarMode,
        project_id: &str,
        by: Option<ContentId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let project = super::views::keeps_project(mode).then(|| project_id.to_string());
        let scope = ViewScope { project, mode };
        if let Some(open) = self.view_pane_of(&scope) {
            if let Some(by) = by {
                self.islands.contents.came_from(open, by);
                let stage = self.islands_stage(cx);
                stage.update(cx, |stage, cx| stage.move_beside(open, by, false, cx));
                self.islands_reconcile(cx);
            }
            return true;
        }
        let by = by.or_else(|| {
            let contents = &self.islands.contents;
            let of_project = |id: &ContentId| {
                let key = contents.key(*id);
                key.is_some_and(|key| key.project_key().to_workspace_project_id() == project_id)
            };
            contents.ids().into_iter().find(of_project)
        });
        let Some(by) = by else {
            return false;
        };
        self.islands_open_view(mode, Some(project_id.to_string()), Some(by), false, cx);
        true
    }

    /// Whether the pane of this view is on screen (and right of `by`, when one is named).
    pub(crate) fn islands_view_on_screen(
        &self,
        mode: TitlebarMode,
        project_id: &str,
        by: Option<ContentId>,
        cx: &gpui::App,
    ) -> bool {
        let project = super::views::keeps_project(mode).then(|| project_id.to_string());
        let scope = ViewScope { project, mode };
        if !self.view_pane_shown(&scope) {
            return false;
        }
        let Some(by) = by else {
            return true;
        };
        let Some(open) = self.view_pane_of(&scope) else {
            return false;
        };
        self.islands
            .stage
            .as_ref()
            .is_some_and(|stage| stage.read(cx).scene.is_right_of(open, by))
    }

    /// The open pane of the view: anywhere for one that stays with its project, else in this strip.
    fn islands_view_in_strip(
        &mut self,
        mode: TitlebarMode,
        project: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<ContentId> {
        if super::views::keeps_project(mode) || super::view_pages::is_of_every_project(mode) {
            let project = super::views::keeps_project(mode)
                .then(|| project.or(self.view_project_id()).map(str::to_string))
                .flatten();
            return self.view_pane_of(&ViewScope { project, mode });
        }
        let stage = self.islands_stage(cx);
        let lanes = &stage.read(cx).scene.lanes;
        let mut open = lanes.current()?.contents().map(|content| content.id);
        open.find(|id| {
            let view = self.islands.contents.view(*id);
            view.is_some_and(|view| view.mode == Some(mode))
        })
    }

    /// Runs `run` for the pane that shows this web page, or as it is when none does.
    pub(crate) fn in_web_place<R>(
        &mut self,
        place: WebPlace,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> R {
        let scope = self.web_place_scope(place);
        let result = self.in_view_scope(scope.as_ref(), |app| run(app, cx));
        self.island_view_pages_due(cx);
        result
    }

    fn web_place_scope(&self, place: WebPlace) -> Option<ViewScope> {
        let scope = ViewScope {
            project: None,
            mode: place.mode(),
        };
        let open = self.islands_on() && self.view_pane_of(&scope).is_some();
        open.then_some(scope)
    }

    /// Whether the page is open: as a pane, or in Classic's work area.
    pub(crate) fn web_place_open(&self, place: WebPlace) -> bool {
        match self.islands_on() {
            true => self.web_place_scope(place).is_some(),
            false => self.web_place_on() == Some(place),
        }
    }

    pub(crate) fn web_place_page(
        &self,
        place: WebPlace,
    ) -> Option<&ProjectWorkareaRuntimeCefSurface> {
        let slot = ProjectWorkareaCefSurfaceSlotKey::Extension(place.view_id());
        let scope = self
            .web_place_scope(place)
            .filter(|_| self.view_scope().is_none());
        match scope {
            Some(scope) => self.view_page(&scope),
            None => self.project_workarea_runtime_cef_surfaces.get(&slot),
        }
    }

    pub(crate) fn close_web_place(&mut self, place: WebPlace, cx: &mut Context<Self>) {
        match self.islands_on() {
            false => _ = self.turn_claude_off(cx),
            true => {
                let app = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| {
                        if let Some(scope) = app.web_place_scope(place) {
                            app.close_view_pane(&scope, cx);
                        }
                    });
                });
            }
        }
    }
}
