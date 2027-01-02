//! What was picked in an empty pane and is not there yet: the pane stays and says that it starts,
//! and the chat, the terminal or the card of one that can't start takes its place. It is the picker
//! again when nothing comes.
//!
//! CDXC:Islands 2026-12-28 WHY:
//! The empty pane went away with the click, so on a busy computer only a row in the sidebar showed that anything was coming, and the panes beside it moved twice.

use std::collections::BTreeSet;
use std::time::Duration;

use ghostex_gx_core::{ProjectKey, SessionKey, is_pending_session_id};
use ghostex_islands_core::{ContentId, ContentKind, geom::smoothstep};
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, IntoElement as _, KeyDownEvent,
    ParentElement as _, Styled as _, div, px,
};

use super::chats::{shell_id, workspace_key};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::model::GpuiPreferredAgentInterface;
use crate::app::native_chat::edit_shortcuts::typed_text;
use crate::app::row_open::RowOpen;
use crate::app::view_skeletons::{ViewSkeletonKind, render_view_skeleton};
use crate::app::voice_agent::typing::typing_in_page;

/// How long a pick waits for its row, which comes at once unless Ghostex still finds out where
/// agents can run.
const ROW_COMES_WITHIN: Duration = Duration::from_secs(60);
/// How long one that was made may take to open.
const OPENS_WITHIN: Duration = Duration::from_secs(20);
/// One that is there at once shows no words before.
const SAYS_SO_AFTER: Duration = Duration::from_millis(500);

pub(super) struct Picked {
    pane: ContentId,
    terminal: bool,
    /// The project a chat was asked for in.
    project: Option<ProjectKey>,
    /// The row that stands for it, and then the session.
    row: Option<SessionKey>,
    /// The user closed the pane before there was a row, so the row goes as soon as it comes.
    closed: bool,
    /// It was no empty pane before: a click on the row opened it, and it goes when nothing comes.
    of_row: bool,
    /// What was typed for the chat until now.
    typed: String,
    /// The terminal it takes the place of, which goes on until this one is there
    /// (terminal_computer.rs).
    instead_of: Option<SessionKey>,
    /// The strip it belongs in though its project has another one.
    lane: Option<String>,
}

impl GhostexGpuiApp {
    /// `start` makes what was picked in `pane`. Whether the pane waits for it now.
    pub(super) fn island_waits_for_pick(
        &mut self,
        pane: ContentId,
        terminal: bool,
        start: impl FnOnce(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> bool {
        let project = match terminal {
            true => None,
            false => self.gx_store_flow_chat_project(cx),
        };
        let picked = Picked {
            pane,
            terminal,
            project,
            row: None,
            closed: false,
            of_row: false,
            typed: String::new(),
            instead_of: None,
            lane: None,
        };
        self.island_waits_with(picked, start, cx)
    }

    /// The same for a terminal of `project`, which takes the place of `instead_of` and belongs in
    /// the strip `lane` when that is not its project's. The pane goes when nothing comes.
    pub(super) fn island_waits_for_terminal(
        &mut self,
        pane: ContentId,
        project: &ProjectKey,
        instead_of: Option<SessionKey>,
        lane: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let group = project.to_sidebar_group_id();
        let picked = Picked {
            pane,
            terminal: true,
            project: Some(project.clone()),
            row: None,
            closed: false,
            of_row: true,
            typed: String::new(),
            instead_of,
            lane,
        };
        let start = move |app: &mut Self, cx: &mut Context<Self>| {
            app.gx_store_create_terminal(Some(&group), cx).detach();
        };
        self.island_waits_with(picked, start, cx)
    }

    fn island_waits_with(
        &mut self,
        picked: Picked,
        start: impl FnOnce(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> bool {
        let (pane, terminal) = (picked.pane, picked.terminal);
        self.islands.picked.retain(|picked| picked.pane != pane);
        self.islands.picked.push(picked);
        start(self, cx);
        let Some(picked) = self.picked_in(pane) else {
            // Its card is there already.
            return true;
        };
        if picked.row.is_none() && (terminal || !self.gx_store_flow_chat_asked()) {
            self.islands.picked.retain(|picked| picked.pane != pane);
            return false;
        }
        self.end_pick_without_row(pane, cx);
        cx.notify();
        true
    }

    /// Nothing may ever stand for what was asked for in `pane`.
    fn end_pick_without_row(&self, pane: ContentId, cx: &mut Context<Self>) {
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(ROW_COMES_WITHIN).await;
            let _ = app.update(cx, |app, cx| {
                let waits = app.picked_in(pane).filter(|picked| picked.row.is_none());
                let Some(goes) = waits.map(|picked| picked.of_row) else {
                    return;
                };
                let mut picks = app.islands.picked.iter_mut();
                let before = picks.find(|picked| picked.pane == pane);
                let before = before.and_then(|picked| picked.instead_of.take());
                if let Some(before) = before {
                    app.island_terminal_is_back(before, pane, cx);
                }
                app.islands.picked.retain(|picked| picked.pane != pane);
                if let Some(stage) = app.islands.stage.clone().filter(|_| goes) {
                    stage.update(cx, |stage, cx| stage.remove_contents(&[pane], cx));
                    app.islands_reconcile(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn picked_in(&self, pane: ContentId) -> Option<&Picked> {
        self.islands
            .picked
            .iter()
            .find(|picked| picked.pane == pane)
    }

    /// Whether `pane` waits, and for a terminal.
    pub(super) fn island_waits(&self, pane: ContentId) -> Option<bool> {
        self.picked_in(pane).map(|picked| picked.terminal)
    }

    /// The pane that waits for `row`.
    pub(super) fn island_waiting_for(&self, row: &SessionKey) -> Option<ContentId> {
        let mut picked = self.islands.picked.iter();
        let picked = picked.find(|picked| picked.row.as_ref() == Some(row));
        picked.map(|picked| picked.pane)
    }

    /// The row whose name the waiting pane has.
    pub(super) fn island_waits_for(&self, pane: ContentId) -> Option<&SessionKey> {
        self.picked_in(pane)?.row.as_ref()
    }

    /// A row stands for a new chat or terminal that the user asked for: the one that was picked first
    /// has it now.
    pub(crate) fn islands_pick_has_row(
        &mut self,
        row: &SessionKey,
        terminal: bool,
        cx: &mut Context<Self>,
    ) {
        let project = row.project_key();
        let is_it = |picked: &Picked| {
            let there = picked.project.as_ref().is_none_or(|its| *its == project);
            picked.row.is_none() && picked.terminal == terminal && there
        };
        let picked = &mut self.islands.picked;
        let Some(at) = picked.iter().position(is_it) else {
            return;
        };
        if picked[at].closed {
            picked.remove(at);
            self.gx_store_close_pending_session_from_sidebar(row, cx);
            return;
        }
        picked[at].row = Some(row.clone());
        let lane = picked[at].lane.take();
        if let Some(lane) = lane {
            self.gx_store_row_goes_in_lane(row, lane);
        }
        if self.islands.focused == Some(self.islands.picked[at].pane) {
            self.islands_user_opened(row);
        }
    }

    /// The row is the session `real` now, which opens next. In Classic that is not in the strip, and
    /// a project of another window opens it there.
    pub(crate) fn islands_pick_was_made(
        &mut self,
        row: &SessionKey,
        real: &SessionKey,
        cx: &mut Context<Self>,
    ) {
        self.gx_store_row_in_lane_was_made(row, real, cx);
        let mut picked = self.islands.picked.iter_mut();
        let Some(picked) = picked.find(|picked| picked.row.as_ref() == Some(row)) else {
            return;
        };
        picked.row = Some(real.clone());
        let (pane, before) = (picked.pane, picked.instead_of.take());
        if let Some(before) = before {
            self.island_terminal_moved(before, pane, real.clone(), cx);
        }
        if self.islands.opened.as_ref() == Some(row) {
            self.islands.opened = Some(real.clone());
        }
        if !self.islands_on() {
            self.islands_pick_ended(Some(real), cx);
            return;
        }
        let real = real.clone();
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(OPENS_WITHIN).await;
            let _ = app.update(cx, |app, cx| app.islands_pick_ended(Some(&real), cx));
        })
        .detach();
    }

    /// Nothing comes for `row`: the pane is the picker again. Without a row, for what has
    /// none yet.
    pub(crate) fn islands_pick_ended(&mut self, row: Option<&SessionKey>, cx: &mut Context<Self>) {
        let picked = std::mem::take(&mut self.islands.picked);
        let (mut ended, wait): (Vec<_>, Vec<_>) = picked
            .into_iter()
            .partition(|picked| picked.row.as_ref() == row);
        self.islands.picked = wait;
        if ended.is_empty() {
            return;
        }
        // One that was made has its box elsewhere.
        for picked in &ended {
            let made = picked.row.as_ref();
            if let Some(made) = made.filter(|made| !is_pending_session_id(&made.session_id)) {
                self.box_opens_with(made, &picked.typed);
            }
        }
        // A terminal that was to go for it is in its tab again.
        for picked in &mut ended {
            if let Some(before) = picked.instead_of.take() {
                self.island_terminal_is_back(before, picked.pane, cx);
            }
        }
        let gone = ended.iter().filter(|picked| picked.of_row);
        let gone: Vec<_> = gone.map(|picked| picked.pane).collect();
        if !gone.is_empty()
            && let Some(stage) = self.islands.stage.clone()
        {
            stage.update(cx, |stage, cx| stage.remove_contents(&gone, cx));
            // With nothing open now, a new message box would likely end the same way.
            self.islands_expect_chat();
            self.islands_reconcile(cx);
        }
        cx.notify();
    }

    /// The pane that waits for `session`, whose place it takes now, with what was typed there.
    pub(super) fn island_gives_place(&mut self, session: &SessionKey) -> Option<ContentId> {
        let picked = &mut self.islands.picked;
        let at = picked
            .iter()
            .position(|picked| picked.row.as_ref() == Some(session))?;
        let Picked { pane, typed, .. } = picked.remove(at);
        if self.failed_start(session).is_some() {
            self.failed_start_has_typed(session, typed);
        } else {
            self.box_opens_with(session, &typed);
        }
        self.islands.contents.view(pane).map(|_| pane)
    }

    /// `row` did not start and gets its card: the terminal it was to take the place of is back beside
    /// it.
    pub(super) fn island_pick_failed(&mut self, row: &SessionKey, cx: &mut Context<Self>) {
        let mut picked = self.islands.picked.iter_mut();
        let picked = picked.find(|picked| picked.row.as_ref() == Some(row));
        let before = picked.and_then(|picked| Some((picked.pane, picked.instead_of.take()?)));
        if let Some((pane, before)) = before {
            self.island_terminal_is_back(before, pane, cx);
        }
    }

    /// Whether something was typed for the chat that `row` stands for.
    pub(crate) fn island_typed_for(&self, row: &SessionKey) -> bool {
        let mut picked = self.islands.picked.iter();
        let picked = picked.find(|picked| picked.row.as_ref() == Some(row));
        picked.is_some_and(|picked| !picked.typed.trim().is_empty())
    }

    /// Whether something typed for `chat` waits for its message box, which is not there yet or can't
    /// take it.
    pub(crate) fn island_text_waits_for_box(&self, chat: &SessionKey) -> bool {
        let key = workspace_key(chat);
        let opening = self.session_chat_openings.get(&key);
        let texts = opening.map(|opening| [&opening.starts, &opening.typed]);
        let keys = self.islands.contents.id_of(chat).map(shell_id);
        self.island_typed_for(chat)
            || texts.is_some_and(|texts| texts.iter().any(|text| !text.trim().is_empty()))
            || self.pending_session_chat_composer_insert.contains_key(&key)
            || keys.is_some_and(|keys| self.pending_session_chat_typed_keys.contains_key(&keys))
    }

    /// Keeps what is typed in a pane that waits for a chat. Whether it is one.
    ///
    /// CDXC:Islands 2026-12-28 WHY:
    /// The pane looks like the chat that comes, so people start to write at once, and there is no message box yet to take it.
    pub(super) fn island_types_ahead(&mut self, event: &KeyDownEvent) -> bool {
        let focused = self.islands.focused;
        let mut picked = self.islands.picked.iter_mut();
        let picked = picked.find(|picked| Some(picked.pane) == focused && !picked.terminal);
        let Some(picked) = picked else {
            return false;
        };
        let keystroke = &event.keystroke;
        let keys = keystroke.modifiers;
        // AltGr comes as Ctrl and Alt on Windows: with it a German keyboard types its @.
        let alt_gr = event.prefer_character_input && keys.control && keys.alt;
        let text = match alt_gr {
            true => keystroke.key_char.as_deref(),
            false => typed_text(keystroke),
        };
        if let Some(text) = text.filter(|text| !text.contains(char::is_control)) {
            picked.typed.push_str(text);
            return true;
        }
        let erases = keystroke.key == "backspace" && !keys.modified();
        if erases {
            picked.typed.pop();
        }
        erases
    }

    /// The same for a key pressed where the keyboard is about to leave: while the pane in front
    /// waits for a chat it gets no other plain key either.
    pub(super) fn island_takes_key(&mut self, event: &KeyDownEvent) -> bool {
        let keys = event.keystroke.modifiers;
        let plain = !keys.control && !keys.alt && !keys.platform;
        let mut picked = self.islands.picked.iter();
        let waits =
            picked.any(|picked| Some(picked.pane) == self.islands.focused && !picked.terminal);
        self.island_types_ahead(event) || (plain && waits)
    }

    /// Whether the user is on the pane that waits for `session`, and their keys go there: not while
    /// they type in the sidebar, a popup or a page beside it.
    pub(crate) fn islands_user_waits_for(
        &self,
        session: &SessionKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut picked = self.islands.picked.iter();
        let on_it = self.islands_on()
            && !self.islands_covered()
            && picked.any(|picked| {
                picked.row.as_ref() == Some(session) && self.islands.focused == Some(picked.pane)
            });
        let main = self
            .main_window_handle
            .filter(|_| on_it && !typing_in_page());
        let main = main.filter(|main| cx.active_window() == Some(*main));
        let elsewhere = main.and_then(|main| {
            let asks = main.update(cx, |_, window, cx| {
                self.main_window_text_field_owns_focus(window, cx)
                    || self.native_sidebar_stop_focused(window)
                    || self.in_window_popup_has_keyboard(window, cx)
            });
            asks.ok()
        });
        elsewhere == Some(false)
    }

    /// `session` was made, or has its card, while the user went elsewhere: it is in the pane that
    /// waited, and the strip and the keyboard stay where they are. `false` when none waited.
    pub(crate) fn islands_fill_waiting_pane(
        &mut self,
        session: &SessionKey,
        preferred_interface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let wants = preferred_interface.and_then(GpuiPreferredAgentInterface::from_str);
        let kind = self.island_kind(session, wants);
        let Some(kind) = kind.filter(|_| self.islands_on()) else {
            self.islands_pick_ended(Some(session), cx);
            return false;
        };
        let Some(pane) = self.island_gives_place(session) else {
            return false;
        };
        self.gx_store_note_created_attach(session);
        let content = self.island_opened(session.clone(), kind);
        if kind == ContentKind::Chat && !is_pending_session_id(&session.session_id) {
            self.request_session_chat_launch_draft(shell_id(content.id), cx);
        }
        // The pane may be the one in front while the user types beside the strip.
        self.islands.keys_stay = true;
        self.island_is_now(pane, content, session.clone(), cx);
        self.islands.keys_stay = false;
        true
    }

    /// A click on the row of what is on its way goes to the pane that waits for it, or opens one.
    ///
    /// CDXC:Islands 2026-12-28 WHY:
    /// The row opened as a chat of its own, with a message box. No session was behind it, so it went away once there was one, with everything typed in it.
    pub(super) fn islands_wait_for_row(
        &mut self,
        row: &SessionKey,
        asked: Option<RowOpen>,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.island_waiting_for(row) {
            self.islands_go_to(pane, cx);
            return;
        }
        // Not one that is gone since.
        if self.gx_store.core.presentation().session(row).is_none() {
            return;
        }
        let terminal = self.island_kind(row, None) == Some(ContentKind::Terminal);
        self.islands_wait_in_new_pane(row, terminal, asked, cx);
    }

    /// Opens a pane that waits for `row`, which has no id yet while nothing stands for the chat.
    pub(super) fn islands_wait_in_new_pane(
        &mut self,
        row: &SessionKey,
        terminal: bool,
        asked: Option<RowOpen>,
        cx: &mut Context<Self>,
    ) {
        let has_row = !row.session_id.is_empty();
        match has_row {
            true => self.islands_user_opened(row),
            false => self.islands_opened_group(&row.project_key().to_sidebar_group_id()),
        }
        self.islands_uncover();
        let stage = self.islands_stage(cx);
        let content = self.islands.contents.view_opened(None);
        self.islands.picked.push(Picked {
            pane: content.id,
            terminal,
            project: Some(row.project_key()),
            row: has_row.then(|| row.clone()),
            closed: false,
            of_row: true,
            typed: String::new(),
            instead_of: None,
            lane: None,
        });
        if !has_row {
            self.end_pick_without_row(content.id, cx);
        }
        let (place, order) = self.islands_row_for(row, Some(content.id), cx);
        let over = match asked {
            Some(RowOpen::InPlace) => self.islands_chats_by_use(cx),
            Some(RowOpen::Beside) | None => Vec::new(),
        };
        stage.update(cx, |stage, cx| {
            stage.open_content(content, &place, &order, &over, cx);
            stage.as_wide_as(content.id, Some(ContentKind::Chat), cx);
        });
        self.islands_reconcile(cx);
    }

    /// The pane that waits for a new chat of `project` in which nothing was typed yet: as good as
    /// another one. Not the pane of a copy or of a closed chat on its way back, and none while a pick
    /// has no row, which would take the next one.
    pub(super) fn island_waits_unused(&self, project: &ProjectKey) -> Option<ContentId> {
        let mut picked = self.islands.picked.iter();
        let unused = picked.find(|picked| {
            let its = picked.project.as_ref() == Some(project);
            let new = (picked.row.as_ref())
                .is_some_and(|row| self.gx_store_chat_is_unused(row) == Some(true));
            its && new && !picked.terminal && !picked.closed && picked.typed.is_empty()
        });
        let unused = unused.filter(|_| !self.islands_pick_has_no_row());
        unused.map(|picked| picked.pane)
    }

    /// Whether a chat was asked for in a pane that nothing in the sidebar stands for yet.
    pub(super) fn islands_pick_has_no_row(&self) -> bool {
        let mut picked = self.islands.picked.iter();
        picked.any(|picked| picked.row.is_none() && !picked.terminal && !picked.closed)
    }

    /// Forgets the panes that are gone.
    pub(super) fn islands_keep_picks(&mut self, open: &BTreeSet<ContentId>) {
        self.islands
            .picked
            .retain(|picked| picked.closed || open.contains(&picked.pane));
    }

    pub(super) fn render_island_waiting(&self, pane: ContentId) -> Option<AnyElement> {
        let body = div().size_full().flex().items_center().justify_center();
        Some(if self.island_waits(pane)? {
            let clear = glass_clear(workspace_terminal_placeholder_color());
            let id = ("island-pick-skeleton", pane.0);
            body.child(render_view_skeleton(ViewSkeletonKind::Terminal, id, clear))
                .into_any_element()
        } else {
            body.text_size(px(14.0))
                .text_color(titlebar_text_color().opacity(0.6))
                .child(ghostex_i18n::tr("Starting a chat…").to_string())
                .with_animation(
                    ("island-pick-starts", pane.0),
                    Animation::new(SAYS_SO_AFTER),
                    |words, t| words.opacity(smoothstep(0.5, 1.0, t)),
                )
                .into_any_element()
        })
    }

    /// The user closed `pane`: what it waited for isn't wanted any more, as with its row.
    pub(super) fn island_pick_was_closed(&mut self, pane: ContentId, cx: &mut Context<Self>) {
        let picked = &mut self.islands.picked;
        let Some(at) = picked.iter().position(|picked| picked.pane == pane) else {
            return;
        };
        if picked[at].row.is_none() {
            picked[at].closed = true;
            return;
        }
        let row = picked.remove(at).row;
        if let Some(row) = row.filter(|row| is_pending_session_id(&row.session_id)) {
            self.gx_store_close_pending_session_from_sidebar(&row, cx);
        }
    }
}
