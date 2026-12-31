//! Which rows of the sidebar have a pane in the strips (native_sidebar/open_in_flow.rs), and the
//! pane of the row under the pointer.

use std::collections::HashSet;

use ghostex_gx_core::SessionKey;
use ghostex_islands_core::{ContentId, metrics::RADIUS};
use gpui::{App, Context, Hsla, ParentElement as _, Styled as _, div, px};

use super::element::at;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::native_sidebar::open_in_flow::OpenInFlow;

impl GhostexGpuiApp {
    /// The sidebar's row of a pane: a side chat has none, so its main chat's.
    fn island_row(&self, id: ContentId) -> Option<SessionKey> {
        let key = self.islands.contents.key(id)?;
        let main = self.gx_store_main_chat_of(key);
        let main = main.or_else(|| self.islands.contents.opener(id).cloned());
        Some(main.unwrap_or_else(|| key.clone()))
    }

    /// Tells the sidebar what is open, in the order of the panes.
    pub(super) fn islands_tell_open_rows(&mut self, cx: &App) {
        let mut open = OpenInFlow::default();
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        let ids = stage.map(|stage| {
            let lanes = &stage.read(cx).scene.lanes;
            lanes
                .contents()
                .map(|content| content.id)
                .collect::<Vec<_>>()
        });
        let popped = self.islands.popped.keys().copied();
        let ids = ids.into_iter().flatten().chain(popped);
        for key in ids.filter_map(|id| self.island_row(id)) {
            let row = key.to_sidebar_session_id();
            if open.rows.contains(&row) {
                continue;
            }
            open.rows.push(row);
            open.projects
                .insert(key.project_key().to_sidebar_group_id());
            self.note_coordinators_above(key, &mut open.above);
        }
        self.native_sidebar.open_in_flow = open;
    }

    fn note_coordinators_above(&self, mut key: SessionKey, above: &mut HashSet<String>) {
        let presentation = self.gx_store.core.presentation();
        while let Some(session_id) = presentation
            .session(&key)
            .and_then(|row| row.coordinator_session_id.clone())
        {
            key = SessionKey { session_id, ..key };
            if !above.insert(key.to_sidebar_session_id()) {
                return;
            }
        }
    }

    /// The pane of the row under the pointer, for the strip to show which one it is.
    pub(super) fn island_pointed_at(&self) -> Option<ContentId> {
        let row = self.native_sidebar.hovered_session.as_deref()?;
        let ids = self.islands.contents.ids().into_iter();
        let mut of_row = ids.filter(|id| {
            self.island_row(*id)
                .is_some_and(|key| key.to_sidebar_session_id() == row)
        });
        of_row.next()
    }
}

impl IslandsStage {
    pub(super) fn point_at(&mut self, pane: Option<ContentId>, cx: &mut Context<Self>) {
        if self.pointed_at != pane {
            self.pointed_at = pane;
            cx.notify();
        }
    }

    /// The line round the pane whose row the pointer rests on. It takes no clicks.
    pub(super) fn pointed_ring(&self) -> Option<gpui::Div> {
        let pane = self.pointed_at?;
        let frame = self.scene.frame();
        let island = frame.islands.iter().find(|island| {
            let tile = self.scene.lanes.tile(island.tile);
            tile.is_some_and(|tile| tile.tabs.iter().any(|tab| tab.content.id == pane))
        })?;
        let ink = Hsla::from(chrome_ink());
        let ring = div()
            .size_full()
            .rounded(px(RADIUS))
            .border(px(2.0))
            .border_color(ink.opacity(0.55));
        Some(at(island.visible).child(ring))
    }
}
