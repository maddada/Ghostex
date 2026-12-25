//! Classic's project views (Files, Changes, Browser, Code, Project Board, Automate, extensions)
//! hosted inside movable, multi-tab Flow islands.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q99 A, Q100 B, Q102 "New pane"): "New pane" opens
//! a movable island next to the current chats, starting on the view picker. It was a button at the
//! top of the Flow sidebar until that became Classic's (Q135, native_sidebar/flow/mod.rs), and is a
//! row in an island's menu since. A `+` button in the
//! island's bar adds more views as tabs inside that same island, and tabs drag out to split or drag
//! together to combine just as in the islands GPUI demo.

use std::collections::BTreeSet;

use ghostex_islands_core::{ContentId, TileId};
use gpui::{AnyElement, AppContext as _, Context, SharedString, Window};

use super::body::Body;
use super::stage::Face;
use super::view_pane::ViewPane;
use crate::GhostexGpuiApp;
use crate::app::model::TitlebarMode;

/// Which view tab an island holds. `mode: None` is an empty picker tab waiting for the user to pick
/// a view. `id` distinguishes separate picker or view tabs inside `Contents`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ViewKey {
    pub(super) id: u64,
    pub(super) mode: Option<TitlebarMode>,
}

impl GhostexGpuiApp {
    /// Opens a new movable pane (starting on the view picker) beside the focused island in the
    /// strip in view: "New pane" in the menu of an island's bar.
    pub(crate) fn islands_open_new_pane(&mut self, cx: &mut Context<Self>) {
        if !self.islands_on() {
            return;
        }
        self.islands.inbox = None;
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
        self.islands.inbox = None;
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

    /// The user picked `mode` in the picker of view tab `id`.
    pub(crate) fn island_view_pick_mode(
        &mut self,
        id: ContentId,
        mode: TitlebarMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == TitlebarMode::Agents {
            return;
        }
        if mode.is_project_editor_mode() {
            self.mark_project_editor_mode_awake(mode, cx);
        }
        self.islands.contents.set_view_mode(id, mode);
        if let Some(pane) = self.islands.views.get(&id).cloned() {
            pane.update(cx, |pane, cx| pane.set_mode(Some(mode), cx));
        }
        self.islands_reconcile(cx);
    }

    /// Keeps only the live `ViewPane` entities whose content is still open in the strip.
    pub(super) fn keep_island_views(&mut self, open: &BTreeSet<ContentId>) {
        self.islands.views.retain(|id, _| open.contains(id));
    }

    /// Creates live `ViewPane` entities for view tabs that are on screen.
    pub(super) fn show_island_views(
        &mut self,
        shown: &BTreeSet<ContentId>,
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
                let pane = cx.new(|_| ViewPane::new(app, id, mode));
                self.islands.views.insert(id, pane);
            }
        }
    }

    /// What the strip's bar shows for a view tab.
    pub(super) fn island_view_face(&self, id: ContentId, view: &ViewKey) -> Face {
        let (title, icon) = match view.mode {
            Some(mode) => (
                SharedString::from(mode.tab_label().to_string()),
                mode.tab_icon(),
            ),
            None => (
                SharedString::from(ghostex_i18n::tr("New pane").to_string()),
                "titlebar/layout-board-split.svg",
            ),
        };
        Face {
            title,
            icon: None,
            view_icon: Some(icon),
            terminal: false,
            page: None,
            dot: None,
            both: false,
            body: self.islands.views.get(&id).cloned().map(Body::View),
        }
    }

    /// Renders a Classic view inside an island's `ViewPane`.
    pub(super) fn render_island_view_surface(
        &mut self,
        mode: TitlebarMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if mode.is_project_editor_mode() && !self.project_editor_shell.is_mode_awake(mode) {
            self.mark_project_editor_mode_awake(mode, cx);
        }
        self.render_project_editor_surface(mode, window, cx)
    }
}
