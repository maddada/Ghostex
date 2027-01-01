//! The strip's side of a session's own window (app/session_popup/): a chat or terminal popped out
//! leaves its lane and goes on in the popup, drawn from the same live view it had as an island, and
//! is an island of its lane again once the popup lets go of it. The strip has nothing else to do
//! with popups: no lane, Space or zoom of it reaches them.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User (Q40 to Q42, the page flow-small-windows), picking Classic's Popout for small extra windows in Flow: "it's a window outside ghostex main window sir so unrelated to lanes in general", and of what may go in one: "No changes from how it was before for now please I'll think more about this later". So Flow has the popups Classic has, with chats and terminals in them: they stay as they are while the lane, the Space or the zoom changes, islands close, or the window goes from Classic to Flow and back.
//!
//! CDXC:Islands 2026-12-24 WHY:
//! A popup draws one view of a session, and never one an island draws too: a chat in two windows would take its menus along to whichever drew it last, and a terminal has one size. Classic has a card in the pane meanwhile. The strip has no pane to keep, so the island goes, and the sidebar's row brings the popup to the front.

use std::collections::BTreeSet;
use std::rc::Rc;

use ghostex_gx_core::SessionKey;
use ghostex_islands_core::{Content, ContentId, ContentKind, Was};
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div};

use super::chats::{content_id, shell_id};
use crate::GhostexGpuiApp;
use crate::app::model::TerminalSessionId;

/// A session of the strip while a popup shows it.
pub(super) struct PoppedOut {
    pub(super) kind: ContentKind,
    /// Where its island was; `None` for one that had none.
    was: Option<Was>,
}

impl GhostexGpuiApp {
    pub(super) fn is_popped_out(&self, id: ContentId) -> bool {
        self.islands.popped.contains_key(&id)
    }

    /// The id of the view a popup has of `key` from the strip.
    pub(crate) fn popped_out_shell_session(&self, key: &SessionKey) -> Option<TerminalSessionId> {
        let id = self.islands.contents.id_of(key)?;
        self.is_popped_out(id).then(|| shell_id(id))
    }

    /// Those a popup draws from the strip's views now: not behind another of its tabs, and in
    /// Classic not the ones it draws from their tab there.
    pub(super) fn popped_out_on_screen(&self) -> BTreeSet<ContentId> {
        if self.islands.popped.is_empty() {
            return BTreeSet::new();
        }
        let popups = self.session_popups.iter();
        popups
            .flat_map(|popup| popup.visible_keys())
            .filter_map(|key| content_id(self.session_popup_shell_session(&key)?))
            .filter(|id| self.is_popped_out(*id))
            .collect()
    }

    /// The popups' tabs changed, or the window shows Flow now: what they hold leaves the strip, and
    /// what they let go of is back in it.
    pub(crate) fn islands_follow_popups(&mut self, cx: &mut Context<Self>) {
        let held = self.session_popups.iter();
        let held = held
            .flat_map(|popup| popup.keys_in_order())
            .collect::<Vec<_>>();
        let popped = self.islands.popped.keys().copied();
        let back = popped.filter(|id| {
            let session = self.islands.contents.key(*id);
            session.is_none_or(|session| !held.contains(session))
        });
        let back = back.collect::<Vec<_>>();
        let out = match self.islands_on() {
            true => held.iter().filter(|key| self.pops_out_now(key)).cloned(),
            false => return self.popups_let_go(&back, cx),
        };
        let out = out.collect::<Vec<_>>();
        for session in out {
            self.pop_out_of_strip(session, cx);
        }
        self.popups_let_go(&back, cx);
    }

    /// Whether a popup holds this session and has no view of it from the strip yet, which can be
    /// made. One whose computer has not said what it is waits until it has.
    pub(super) fn pops_out_now(&self, key: &SessionKey) -> bool {
        self.popped_out_shell_session(key).is_none()
            && self
                .gx_store
                .core
                .presentation()
                .loaded(&key.machine)
                .is_some()
            && self.island_kind(key, None).is_some()
    }

    fn pop_out_of_strip(&mut self, session: SessionKey, cx: &mut Context<Self>) {
        let stage = self.islands_stage(cx);
        let open = self.islands.contents.id_of(&session);
        let open = open.and_then(|id| self.island_content(id, cx));
        let kind = open.map(|content| content.kind);
        let Some(kind) = kind.or_else(|| self.island_kind(&session, None)) else {
            return;
        };
        let Content { id, .. } = self.island_opened(session, kind);
        let was = stage.read(cx).scene.was(id);
        self.islands.popped.insert(id, PoppedOut { kind, was });
        self.island_terminal_slides_with(id, Rc::default(), cx);
        stage.update(cx, |stage, cx| stage.remove_contents(&[id], cx));
    }

    /// Each is an island where it was, or in its lane when it was none. The view and the focus stay.
    fn popups_let_go(&mut self, back: &[ContentId], cx: &mut Context<Self>) {
        for id in back {
            let Some(PoppedOut { kind, was }) = self.islands.popped.remove(id) else {
                continue;
            };
            let Some(session) = self.islands.contents.key(*id).cloned() else {
                continue;
            };
            let stage = self.islands_stage(cx);
            let busy = stage.read(cx).busy.clone();
            self.island_terminal_slides_with(*id, busy, cx);
            let content = Content { id: *id, kind };
            if let Some(was) = was {
                stage.update(cx, |stage, cx| stage.bring_back(content, &was, false, cx));
                continue;
            }
            let (row, _) = self.islands_row_for(&session, Some(*id), cx);
            stage.update(cx, |stage, cx| {
                let lane = stage.scene.lanes.get(row.lane);
                let by = lane.and_then(|lane| Some(lane.contents().last()?.id));
                stage.open_beside(content, by, false, cx);
            });
        }
        if !back.is_empty() {
            // Its lane may be another one by now.
            self.islands_follow_lanes(cx);
        }
        self.islands_reconcile(cx);
    }

    /// Its session ended: the popup's tab goes with it.
    pub(super) fn popped_out_ended(&mut self, id: ContentId, cx: &mut Context<Self>) {
        if self.islands.popped.remove(&id).is_none() {
            return;
        }
        if let Some(session) = self.islands.contents.key(id) {
            let row = session.to_sidebar_session_id();
            self.close_session_popup(&row, cx);
        }
    }

    /// The Popout hotkey and its row in Quick Access.
    pub(super) fn islands_pop_out_focused(&mut self, cx: &mut Context<Self>) {
        let Some(focused) = self.islands.focused else {
            return;
        };
        if self.islands.contents.page(focused).is_some() {
            self.say_pages_stay_in_the_window(cx);
            return;
        }
        self.islands_pop_out(focused, cx);
    }

    pub(super) fn islands_pop_out(&mut self, id: ContentId, cx: &mut Context<Self>) {
        if let Some(session) = self.islands.contents.key(id).cloned() {
            self.open_session_popup(session, cx);
        }
    }

    /// What a popup draws of `shell`, and whether that is its chat. `None` before it is made.
    pub(crate) fn render_popped_out(
        &self,
        shell: TerminalSessionId,
        cx: &gpui::App,
    ) -> Option<(AnyElement, bool)> {
        let id = content_id(shell)?;
        if self.island_shows_chat(shell, cx) {
            let chat = self.island_chat_view_for_shell_session(shell)?;
            chat.read(cx).glide.leaves_its_card();
            let chat = Self::cached_native_chat(chat).into_any_element();
            return Some((div().size_full().child(chat).into_any_element(), true));
        }
        let pane = self.island_terminal_pane(id)?;
        Some((div().size_full().child(pane).into_any_element(), false))
    }

    /// What it draws was made or replaced when this is another one.
    pub(crate) fn popped_out_view_id(&self, shell: TerminalSessionId) -> Option<gpui::EntityId> {
        Some(self.island_terminal_pane(content_id(shell)?)?.entity_id())
    }

    /// Where the keyboard goes for its terminal, once that is live.
    pub(crate) fn popped_out_terminal_focus(
        &self,
        shell: TerminalSessionId,
        cx: &gpui::App,
    ) -> Option<gpui::FocusHandle> {
        let pane = self.island_terminal_pane(content_id(shell)?)?;
        pane.read(cx).keyboard(cx)
    }

    /// Whether the strip's view of `key` works while a popup shows it, and rests while Classic's
    /// tab is what the popup shows. The project Classic is on decides that.
    pub(crate) fn popped_out_in_step(&self, key: &SessionKey) -> bool {
        let Some(id) = self.islands.contents.id_of(key) else {
            return true;
        };
        !self.is_popped_out(id)
            || self.popped_out_on_screen().contains(&id) == self.island_works(id)
    }

    pub(super) fn island_works(&self, id: ContentId) -> bool {
        self.islands.chats.get(&id).is_some_and(|chat| chat.shown())
            || self.island_terminal_shown(id)
    }
}
