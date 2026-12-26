//! Start, Open and Commit in the bar of the pane the user is in: the three of Classic's header
//! (render/workarea_header/action_buttons.rs), as icons.
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User, about a row for them over the strip: "i dont like that we're bringing back the strip at the top there please live page about what we can do to keep flow pane's height full like we have now", and on that page they picked "In the bar of the pane you are in". So they sit left of fill, the three dots and close, on that pane only, and nothing takes height from the panes. They keep their menus and hotkeys.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! Classic's pins don't count here: those choose between its header and its ⋯ menu, which Flow doesn't have.

use ghostex_gx_core::ProjectKey;
use ghostex_islands_core::{ContentId, Tile};
use gpui::{AnyElement, App, Context, Window};

use super::stage::IslandsStage;
use crate::GhostexGpuiApp;

/// One of them with the space before it, as `render_workarea_header_split_button` lays it out
/// without its label.
const BUTTON: f32 = 62.0;
/// Between them and the pane's own buttons.
pub(super) const BEFORE_OWN: f32 = 4.0;

/// How wide `count` of them are in the bar.
pub(super) fn width(count: usize) -> f32 {
    match count {
        0 => 0.0,
        count => count as f32 * BUTTON + BEFORE_OWN,
    }
}

impl IslandsStage {
    /// Whether the bar of `tile` has them, when there is room.
    pub(super) fn has_project_buttons(&self, tile: &Tile, cx: &App) -> bool {
        let focused = self.scene.lanes.current().and_then(|lane| lane.focused());
        let app = self.app.upgrade();
        focused.is_some_and(|focused| focused.id == tile.id)
            && app.is_some_and(|app| app.read(cx).island_acts_on_project(tile.content().id))
    }

    /// As many of them as `room` has space for. Commit is the last to go.
    pub(super) fn project_buttons(
        &self,
        tile: &Tile,
        room: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.has_project_buttons(tile, cx) {
            return Vec::new();
        }
        let buttons = self.app.update(cx, |app, cx| {
            app.render_project_buttons(true, |_| true, window, cx)
        });
        let mut buttons = buttons.unwrap_or_default();
        while width(buttons.len()) > room.max(0.0) {
            buttons.remove(0);
        }
        buttons
    }
}

impl GhostexGpuiApp {
    /// Whether Start, Open and Commit would work in the project that this pane is of.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// They work in the strip's project (`view_project_snapshot`). A chat or web page brought here from another project's strip, and VS Code opened for another folder, keep their own, so on those Commit would commit something else than what the pane shows. The strips without a project have no folder to run, open or commit anything in.
    pub(super) fn island_acts_on_project(&self, pane: ContentId) -> bool {
        let Some(id) = self.view_project_id() else {
            return false;
        };
        let Some(project) = ProjectKey::parse_workspace_project_id(id) else {
            return false;
        };
        if !self.gx_store_is_project(&project) {
            return false;
        }
        let contents = &self.islands.contents;
        if let Some(session) = contents.key(pane) {
            return session.project_key() == project;
        }
        if let Some(page) = contents.page(pane) {
            return page.project == id;
        }
        let own = contents.view(pane).and_then(|view| view.project.as_deref());
        own.is_none_or(|own| own == id)
    }
}
