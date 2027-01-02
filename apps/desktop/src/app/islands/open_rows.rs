//! Which rows of the sidebar have a pane in the strips (native_sidebar/open_in_flow.rs), the pane
//! of the row under the pointer, and the row the list goes to with the user.

use std::collections::BTreeSet;

use ghostex_gx_core::flow_lanes::flow_chat_ref;
use ghostex_gx_core::{GroupView, SessionKey, owner_project_group_id, rendered_session_ids};
use ghostex_islands_core::spring::Spring;
use ghostex_islands_core::{ContentId, metrics::RADIUS};
use gpui::{App, Context, Hsla, ParentElement as _, Styled as _, div, px};

use super::element::at;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::gx_store::client_presence::update_open_panes;
use crate::app::helpers::chrome_ink;
use crate::app::native_sidebar::open_in_flow::OpenInFlow;

impl GhostexGpuiApp {
    /// The sidebar's row of a pane: a side chat has none, so its main chat's.
    fn island_row(&self, id: ContentId) -> Option<SessionKey> {
        let key = self.islands.contents.key(id)?;
        let main = self.gx_store_main_chat_of(key);
        let main = main.or_else(|| self.islands.contents.opener(id).cloned());
        Some(main.unwrap_or_else(|| key.clone()))
    }

    /// Tells the sidebar what is open, and the phone's list through gxserver.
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
        let mut panes = BTreeSet::new();
        let popped = self.islands.popped.keys().copied();
        let ids = ids.into_iter().flatten().chain(popped);
        for key in ids.filter_map(|id| self.island_row(id)) {
            if let Some(loaded) = self.gx_store.core.presentation().loaded(&key.machine) {
                panes.insert(flow_chat_ref(
                    &loaded.server_id,
                    &key.project_id,
                    &key.session_id,
                ));
            }
            let row = key.to_sidebar_session_id();
            if !open.rows.insert(row) {
                continue;
            }
            open.projects
                .insert(key.project_key().to_sidebar_group_id());
            self.note_coordinators_above(key, |row| open.above.insert(row));
        }
        self.native_sidebar.open_in_flow = open;
        update_open_panes(panes, cx);
    }

    /// The nearest one first, until `note` says that it knew one already.
    fn note_coordinators_above(&self, mut key: SessionKey, mut note: impl FnMut(String) -> bool) {
        let presentation = self.gx_store.core.presentation();
        while let Some(session_id) = presentation
            .session(&key)
            .and_then(|row| row.coordinator_session_id.clone())
        {
            key = SessionKey { session_id, ..key };
            if !note(key.to_sidebar_session_id()) {
                return;
            }
        }
    }

    /// The user went to another pane or lane: the sidebar's list goes along, once per move, so a
    /// list they scrolled since stays there.
    ///
    /// CDXC:Islands 2027-01-01 DECISION:
    /// User: "when i scroll in flow between different lanes please scroll in the sidebar to show me whats currently the flow lane that im in now but do it smooth matching th escroll spaeed and anmiatino of the flow navigation". The list moves only when the row isn't well in sight, in step with the strip (`Scene::travel`), and never while the user has the list in hand (native_sidebar/scroll.rs). It unfolds nothing: a folded coordinator's row, or the header of a folded project, stands for what is in it.
    pub(crate) fn sidebar_follows_islands(&mut self, cx: &mut Context<Self>) {
        if !self.islands_on() {
            return;
        }
        let Some(here) = self.island_rows_here(cx) else {
            return;
        };
        if self.islands.followed.as_ref() == here.first() {
            return;
        }
        // A chat the list doesn't have yet is followed once it does.
        let Some(row) = self.sidebar_row_for(&here) else {
            return;
        };
        self.islands.followed = here.into_iter().next();
        self.native_sidebar_goes_along(row, cx);
    }

    /// The row of the pane the user is at, or was at last in this lane, and the coordinators above
    /// it, the nearest first. A page has no row, and neither has an empty lane: their project's.
    fn island_rows_here(&self, cx: &App) -> Option<Vec<String>> {
        let stage = self.islands.stage.as_ref()?.read(cx);
        let pane = stage.scene.lanes.current()?.focused();
        let Some(key) = pane.and_then(|tile| self.island_row(tile.content().id)) else {
            let project = self.islands_project_in_view(cx)?;
            return Some(vec![project.to_sidebar_group_id()]);
        };
        let mut rows = vec![key.to_sidebar_session_id()];
        self.note_coordinators_above(key, |row| {
            let new = !rows.contains(&row);
            if new {
                rows.push(row);
            }
            new
        });
        Some(rows)
    }

    /// The first of `rows` that the sidebar's list draws, else the header of what it is folded into.
    fn sidebar_row_for(&self, rows: &[String]) -> Option<String> {
        if let Some(unified) = &self.native_sidebar.unified {
            let has = crate::app::gx_store::unified_sidebar::unified_list_has;
            return rows.iter().find(|row| has(unified, row)).cloned();
        }
        let view = self.gx_store.sidebar_list.view();
        let drawn = |row: &&String| rendered_session_ids(view).any(|id| id == *row);
        if let Some(row) = rows.iter().find(drawn) {
            return Some(row.clone());
        }
        let group = rows.iter().find_map(|row| {
            let copies = view.project_copies(row).unwrap_or_default();
            view.groups.iter().find(|group| {
                let id = &group.core.group_id;
                let mut sessions = group.core.sessions.iter();
                id == row
                    || copies.iter().any(|copy| copy.group_id == *id)
                    || sessions.any(|it| it.row.sidebar_session_id == *row)
            })
        })?;
        // A session group goes with its project.
        let group = group.core.group_id.clone();
        let owner = owner_project_group_id(&group)
            .filter(|owner| view.group(owner).is_some_and(GroupView::is_folded));
        let group = owner.unwrap_or(group);
        let mut folders = view.collections.iter().filter(|folder| folder.collapsed);
        let folder = folders.find(|folder| folder.group_ids.contains(&group));
        Some(folder.map_or_else(|| group.clone(), |folder| folder.collection_id.clone()))
    }

    /// How the strip goes to where the user sent it, `None` when it is there at once, and how much
    /// faster than real time.
    pub(crate) fn islands_travel(&self, cx: &App) -> (Option<Spring>, f32) {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        let Some(stage) = stage else {
            return (None, 1.0);
        };
        let scene = &stage.read(cx).scene;
        let travel = (!scene.reduce_motion).then(|| scene.travel());
        (travel, scene.pace)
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
