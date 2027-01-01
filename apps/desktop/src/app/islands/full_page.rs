//! What takes Classic's work area over (claude_web/takeover.rs), and every other way to a view
//! that comes from outside the strip: the app's own pages (Agents Hub, All Automations, Usage,
//! Storage, the Library) are in the strip's place like the Inbox (inbox.rs), and a web page (Claude,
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

/// The scope of the pane that shows `mode` for this project.
fn view_scope_of(mode: TitlebarMode, project_id: &str) -> ViewScope {
    let project = super::views::keeps_project(mode).then(|| project_id.to_string());
    ViewScope { project, mode }
}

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
                let switches = page.is_library()
                    && (self.islands_full_page()).is_some_and(TakeoverPage::is_library);
                self.islands_uncover();
                // Made anew, for what it shows is of now. Classic's own stays as it is there.
                if !switches {
                    self.forget_takeover_page(page);
                }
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
            TakeoverPage::Library | TakeoverPage::MediaGen => self.library_takeover = None,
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
            Some(TakeoverPage::Library | TakeoverPage::MediaGen) => {
                Some(self.library_takeover.as_ref()?.read(cx).focus.clone())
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
            page @ (TakeoverPage::Library | TakeoverPage::MediaGen) => {
                self.render_library_page(page == TakeoverPage::MediaGen, window, cx)
            }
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

    /// `islands_show_view` for a view that the chat `by` asked for: one that isn't open yet opens
    /// right of it, with both in view when there is room. One that is open stays where the user put
    /// it, and the strip goes there.
    pub(crate) fn islands_show_view_beside(
        &mut self,
        mode: TitlebarMode,
        project: String,
        by: ContentId,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.gx_air_keeps_out(cx) {
            return false;
        }
        self.islands_show_view_of(mode, Some(project), Some(by), cx);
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
                        let stage = self.islands_stage(cx);
                        stage.update(cx, |stage, cx| stage.focus_content(open, cx));
                        self.islands_reconcile(cx);
                        self.islands_hand_over_keyboard();
                    }
                    None => _ = self.islands_open_view(mode, project, by, true, cx),
                }
            }
        }
    }

    /// Opens the view as a pane beside `by`, else beside the focused island, and goes there with
    /// `go`.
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
        let from = by.or(focused);
        if let Some(from) = from {
            self.islands.contents.came_from(content.id, from);
        }
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| match by.filter(|_| go) {
            Some(by) => stage.open_with(content, by, cx),
            None => stage.open_beside(content, from, go, cx),
        });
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

    /// The pane of this session of the project, while it is in a strip and not in a window of its
    /// own.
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
        let lanes = &self.islands.stage.as_ref()?.read(cx).scene.lanes;
        (!self.is_popped_out(id) && lanes.place(id).is_some()).then_some(id)
    }

    /// Opens the view in the strip of its project, on screen or not, while the user stays where they
    /// are: right of `by`, else beside the pane they are in, else beside the first one of the project.
    /// One that is open already is left alone, wherever it is. Returns whether it opened now, `None`
    /// when nothing of the project is open.
    pub(crate) fn islands_open_view_unshown(
        &mut self,
        mode: TitlebarMode,
        project_id: &str,
        by: Option<ContentId>,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self
            .view_pane_of(&view_scope_of(mode, project_id))
            .is_some()
        {
            return Some(false);
        }
        let contents = &self.islands.contents;
        let of_project = |id: &ContentId| {
            let key = contents.key(*id);
            key.is_some_and(|key| key.project_key().to_workspace_project_id() == project_id)
        };
        let in_strip = |id: &ContentId| {
            let stage = self.islands.stage.as_ref();
            stage.is_some_and(|stage| stage.read(cx).scene.lanes.place(*id).is_some())
        };
        let ids = contents.ids();
        let mut of_project = ids.into_iter().filter(of_project).collect::<Vec<_>>();
        // One in a window of its own has no place in the strip.
        of_project.sort_by_key(|id| !in_strip(id));
        let here = self.view_project_id() == Some(project_id);
        let focused = self.islands.focused.filter(|id| here && in_strip(id));
        let by = by.or(focused).or_else(|| of_project.first().copied())?;
        self.islands_open_view(mode, Some(project_id.to_string()), Some(by), false, cx);
        Some(true)
    }

    /// Whether the user can see the pane of this view, now or once the strip is at rest: one that is
    /// partly past the edge doesn't count.
    pub(crate) fn islands_view_on_screen(
        &self,
        mode: TitlebarMode,
        project_id: &str,
        cx: &gpui::App,
    ) -> bool {
        let pane = self.view_pane_of(&view_scope_of(mode, project_id));
        let stage = self.islands.stage.as_ref();
        self.islands_on()
            && !self.islands_covered()
            && pane
                .zip(stage)
                .is_some_and(|(pane, stage)| stage.read(cx).scene.in_view(pane))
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
