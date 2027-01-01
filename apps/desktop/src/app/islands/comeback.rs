//! A closed chat that comes back, by Undo or from the closed ones, is another session from then on.
//! The strip gives it the closed one's place.

use ghostex_gx_core::SessionKey;
use ghostex_gx_core::flow_lanes::FlowList;
use ghostex_islands_core::{ContentId, TileId, Was};
use gpui::Context;

use super::saved;
use crate::GhostexGpuiApp;
use crate::app::gx_store::flow_lanes::{GHOSTEX_AI_STRIP, NO_PROJECT_STRIP};

/// The strip remembers this many places.
const KEPT: usize = 30;

pub(super) struct Closed {
    session: SessionKey,
    id: ContentId,
    was: Was,
    /// The pages opened from it.
    pages: Vec<ContentId>,
    /// The island that had the focus once it was gone.
    then: Option<TileId>,
}

impl GhostexGpuiApp {
    /// Runs `close`, which takes sessions out of the strip that have ended, and notes where they
    /// were. All of them at once, so each knows its place beside the others.
    pub(super) fn islands_remember(
        &mut self,
        ended: &[ContentId],
        cx: &mut Context<Self>,
        close: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        let contents = &self.islands.contents;
        let of = |page: &ContentId, id| contents.from(*page) == Some(id);
        let places = ended.iter().filter_map(|id| {
            let scene = &self.islands.stage.as_ref()?.read(cx).scene;
            Some(Closed {
                session: contents.key(*id)?.clone(),
                id: *id,
                was: scene.was(*id)?,
                pages: contents.ids().into_iter().filter(|p| of(p, *id)).collect(),
                then: None,
            })
        });
        let places = places.collect::<Vec<_>>();
        close(self, cx);
        let then = self.islands_focused_tile(cx);
        let closed = &mut self.islands.closed;
        closed.extend(places.into_iter().map(|place| Closed { then, ..place }));
        let over = closed.len().saturating_sub(KEPT);
        closed.drain(..over);
    }

    fn islands_focused_tile(&self, cx: &gpui::App) -> Option<TileId> {
        let lanes = &self.islands.stage.as_ref()?.read(cx).scene.lanes;
        Some(lanes.current()?.focused()?.id)
    }

    /// `closed` came back as `now`. It is where it was in every window that had it. Returns whether
    /// nothing is left to do here: in Flow an Undo (`undone`) takes nobody to another lane, so the
    /// chat only gets the focus back when it had it and nothing else does since.
    pub(crate) fn islands_chat_is_back(
        &mut self,
        closed: &SessionKey,
        now: &SessionKey,
        undone: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if closed == now {
            return false;
        }
        for app in crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id()) {
            app.update(cx, |app, cx| app.islands_put_back(closed, now, cx));
        }
        let focused = self.islands_put_back(closed, now, cx);
        undone && self.islands_on() && !focused
    }

    /// `session` was deleted and is back by Undo, as the same session: its island goes where it was,
    /// in every window that had it.
    pub(crate) fn islands_undeleted(&mut self, session: &SessionKey, cx: &mut Context<Self>) {
        for app in crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id()) {
            app.update(cx, |app, cx| {
                app.islands_put_back(session, session, cx);
            });
        }
        self.islands_put_back(session, session, cx);
    }

    /// Returns whether it has the focus in a lane.
    fn islands_put_back(
        &mut self,
        closed: &SessionKey,
        now: &SessionKey,
        cx: &mut Context<Self>,
    ) -> bool {
        // Brought back before the strip heard that it was gone.
        if closed == now && self.islands.contents.id_of(now).is_some() {
            return false;
        }
        let Some(stage) = self.islands.stage.clone() else {
            if saved::rename(&mut self.islands.saved, closed, now) {
                self.persist_shell_layout_state();
            }
            return false;
        };
        // Closed while Classic was on, so the strip has not heard of it yet.
        if let Some(id) = self.islands.contents.id_of(closed) {
            self.islands_remember(&[id], cx, |app, cx| {
                stage.update(cx, |stage, cx| stage.remove_contents(&[id], cx));
                app.islands_reconcile(cx);
            });
        }
        self.islands.contents.opener_came_back(closed, now);
        let known = &mut self.islands.closed;
        let at = known.iter().rposition(|known| known.session == *closed);
        let Some(Closed {
            id,
            was,
            pages,
            then,
            ..
        }) = at.map(|at| known.remove(at))
        else {
            return false;
        };
        let lane = self.islands.lanes.flow(was.lane());
        // Classic has no list of the strips. What is not right then follows once Flow has it.
        let list = self.gx_store_flow_list();
        let is_strip = |list: &FlowList, lane: &str| {
            [GHOSTEX_AI_STRIP, NO_PROJECT_STRIP].contains(&lane) || list.lane(lane).is_some()
        };
        let gone = list.is_some_and(|list| lane.is_some_and(|lane| !is_strip(&list, lane)));
        let open = self.islands.contents.id_of(now).is_some();
        if open || (gone && !was.ungrouped()) {
            return false;
        }
        let listed = self.gx_store.core.presentation().session(now).is_some();
        self.take_back_finishing(now);
        let contents = &mut self.islands.contents;
        let content = contents.came_back(now.clone(), was.kind(), listed);
        for page in pages {
            contents.came_from(page, content.id);
        }
        for other in &mut self.islands.closed {
            other.was.renamed(id, content.id);
        }
        let go = was.focused() && (then.is_none() || then == self.islands_focused_tile(cx));
        stage.update(cx, |stage, cx| stage.bring_back(content, &was, go, cx));
        self.islands_reconcile(cx);
        go && !stage.read(cx).scene.in_overview()
    }
}
