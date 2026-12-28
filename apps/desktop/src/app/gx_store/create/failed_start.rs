//! A chat or a terminal that could not be made: its row stays in the sidebar with the reason, and a
//! card stands where it was to open, until the user tries again or closes it. Neither exists on
//! gxserver, so what is known of it is kept here, and in a file for the next start of Ghostex.
//!
//! SEE-ALSO: start.rs (what was asked for), packages/gx-core/src/start_failure.rs (the words and the user's decision),
//! apps/desktop/src/app/start_failure_panes.rs (its tab in Classic),
//! apps/desktop/src/app/islands/start_failed.rs (its pane in Flow),
//! apps/desktop/src/app/native_chat/start_failure_card.rs (the card).

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ghostex_gx_core::protocol::{PresentationSession, SessionKind};
use ghostex_gx_core::{
    CloseConfirmation, Event, Intent, PENDING_SESSION_KEPT, SessionKey, StartFailureWords,
    build_pending_presentation_session,
};
use gpui::{Context, Entity, FocusHandle, Subscription};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::super::host::now_ms;
use super::claim::{CreateHost, PendingCreate};
use super::start::{Landed, Start, StartProblem, StartWhat};
use crate::GhostexGpuiApp;
use crate::app::model::TerminalSessionId;
use crate::app::native_chat::start_failure_card::{StartFailureCard, StartFailurePane};
use crate::shared_settings;

/// Typing is saved when it rests this long.
const TYPING_PAUSE: Duration = Duration::from_millis(500);

pub(crate) struct FailedStart {
    pub(super) key: SessionKey,
    pub(super) start: Start,
    pub(super) words: StartFailureWords,
    pub(in crate::app::gx_store) trying: bool,
    pane: StartFailurePane,
    /// The tab that was put up for it, of a project that is not shown (`hand_over_staged_tabs`).
    staged: Option<TerminalSessionId>,
    /// The number of its tab in its project, from Try again on: that project may be off the screen
    /// when the start is through.
    tab: Option<TerminalSessionId>,
    /// Its message box stays under the card, in Classic.
    boxed: bool,
    /// What is typed in the message box that was there before the chat was, in Classic.
    typed: String,
    /// Only a picture or a file is in there.
    attached: bool,
    _box: Option<Subscription>,
}

impl FailedStart {
    pub(crate) fn key(&self) -> &SessionKey {
        &self.key
    }

    pub(crate) fn card(&self) -> &Entity<StartFailureCard> {
        &self.pane.card
    }

    pub(crate) fn pane(&self) -> &StartFailurePane {
        &self.pane
    }

    pub(crate) fn focus(&self) -> &FocusHandle {
        &self.pane.focus
    }

    pub(crate) fn staged_tab(&self) -> Option<TerminalSessionId> {
        self.staged
    }

    pub(crate) fn is_boxed(&self) -> bool {
        self.boxed
    }

    pub(crate) fn is_terminal(&self) -> bool {
        matches!(self.start.what, StartWhat::Terminal { .. })
    }

    pub(crate) fn title(&self) -> &str {
        &self.start.title
    }

    /// All that the chat was to open with, and what is typed in its message box, which only Classic
    /// shows.
    fn all_text(&self) -> Option<String> {
        let typed = Some(self.typed.trim_end()).filter(|typed| !typed.trim().is_empty());
        let texts: Vec<&str> = self.start.handed().into_iter().chain(typed).collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }

    /// Something of the user's that only this holds.
    fn unsent(&self) -> bool {
        self.attached || !self.typed.trim().is_empty() || self.start.handed().is_some()
    }
}

/// One of them in the file.
#[derive(Serialize, Deserialize)]
struct Saved {
    session_id: String,
    start: Start,
    title: String,
    sentence: String,
    details: Option<String>,
    typed: String,
}

fn saved_in() -> std::path::PathBuf {
    let state = &shared_settings::ghostex_storage_paths().state_dir;
    state.join("failed-starts.json")
}

/// As they are in the file: one that this version can't read stays there for the one that wrote it.
fn read_saved() -> Vec<Value> {
    let Ok(bytes) = std::fs::read(saved_in()) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        log::warn!("the chats that did not start could not be read: {error}");
        Vec::new()
    })
}

impl CreateHost {
    pub(in crate::app::gx_store) fn has_failed_start(&self, key: &SessionKey) -> bool {
        self.failed_starts.iter().any(|failed| failed.key == *key)
    }
}

impl GhostexGpuiApp {
    pub(crate) fn failed_start(&self, key: &SessionKey) -> Option<&FailedStart> {
        let mut failed = self.gx_store.create.failed_starts.iter();
        failed.find(|failed| failed.key == *key)
    }

    pub(crate) fn failed_starts(&self) -> impl Iterator<Item = &FailedStart> {
        self.gx_store.create.failed_starts.iter()
    }

    /// It did not start. `pending` is the row that stood for it. The row of its card, if it has one.
    pub(crate) fn gx_store_start_failed(
        &mut self,
        pending: Option<SessionKey>,
        start: Start,
        problem: StartProblem,
        cx: &mut Context<Self>,
    ) -> Option<SessionKey> {
        let asked = start.asked.clone();
        let asked = asked.unwrap_or_else(|| self.gx_store_asked_from());
        let asked = self.gx_store_asked_for_row(pending.as_ref(), asked);
        let creates = &mut self.gx_store.create.pending_creates;
        let at = creates
            .iter()
            .position(|create| Some(&create.key) == pending.as_ref());
        if at.is_some_and(|at| creates.remove(at).cancelled_by_user) {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            return None;
        }
        let words = self.start_words(&start, &problem);
        let known = pending.as_ref().and_then(|pending| {
            let mut failed = self.gx_store.create.failed_starts.iter();
            failed.position(|failed| failed.key == *pending)
        });
        if let Some(known) = known {
            let failed = &mut self.gx_store.create.failed_starts[known];
            failed.trying = false;
            failed.words = words.clone();
            let (key, card) = (failed.key.clone(), failed.card().clone());
            card.update(cx, |card, cx| card.say(Some(words), cx));
            self.stand_failed_row(&key, cx);
            self.save_failed_starts();
            return Some(key);
        }
        // It opens in front as long as the user waits for it (asked_from.rs). Without a row the
        // project says which tab waits.
        let place = pending.clone().unwrap_or_else(|| SessionKey {
            machine: start.project.machine.clone(),
            project_id: start.project.project_id.clone(),
            session_id: String::new(),
        });
        let awaited = self.gx_store_still_where_asked(&asked, &place)
            || self.islands_user_waits_for(&place, cx);
        let key = pending.or_else(|| self.gx_store_stage_start(&start, awaited, cx));
        let Some(key) = key else {
            // There is no such project any more, and so no place for a card.
            self.gx_store_create_toast("warning", &words.title, Some(&words.sentence), cx);
            return None;
        };
        self.gx_store
            .create
            .pending_creates
            .retain(|create| create.key != key);
        let staged = self.take_agent_launch_placeholder(&key);
        self.put_up_failed_start(key.clone(), start, words, staged, cx);
        self.stand_failed_row(&key, cx);
        if self.islands_on() {
            // Classic may have put its box up before the window went over to Flow.
            self.hand_over_staged_tabs();
            self.islands_show_failed_start(&key, awaited, cx);
        } else {
            self.islands_pick_ended(Some(&key), cx);
            self.show_failed_start_tab(&key, awaited, cx);
        }
        self.watch_box_of_failed_start(&key, cx);
        self.failed_start_shows_its_text(&key, cx);
        self.save_failed_starts();
        cx.notify();
        Some(key)
    }

    /// The card says what waits with it that no message box shows.
    fn failed_start_shows_its_text(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let in_flow = self.islands_on();
        let Some(failed) = self.failed_start(key) else {
            return;
        };
        let waits = match in_flow || !failed.boxed {
            true => failed.all_text(),
            false => failed.start.handed().map(str::to_string),
        };
        let card = failed.card().clone();
        card.update(cx, |card, cx| card.show_waiting_text(waits, cx));
    }

    /// The window went over to Classic or to Flow, where only Classic has the message boxes.
    pub(crate) fn failed_starts_change_layout(&mut self, cx: &mut Context<Self>) {
        let failed = self.gx_store.create.failed_starts.iter();
        let keys: Vec<SessionKey> = failed.map(|failed| failed.key.clone()).collect();
        for key in keys {
            if !self.islands_on() {
                self.failed_start_keeps_its_box(&key, cx);
            }
            self.failed_start_shows_its_text(&key, cx);
        }
        if self.islands_on() {
            return;
        }
        // The one in front in Flow may have no tab yet.
        let front = self.gx_store.session_in_front().cloned();
        if let Some(front) = front.filter(|key| self.failed_start(key).is_some()) {
            self.show_failed_start_tab(&front, true, cx);
        }
    }

    /// Its tab has just come to the front, so its row is the selected one.
    pub(crate) fn failed_start_is_in_front(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let intent = Intent::FocusSession {
            session: key.clone(),
            visible: None,
        };
        self.gx_store_focus_intent(intent, cx);
    }

    fn put_up_failed_start(
        &mut self,
        key: SessionKey,
        start: Start,
        words: StartFailureWords,
        staged: Option<TerminalSessionId>,
        cx: &mut Context<Self>,
    ) {
        let app = cx.weak_entity();
        let (again, close) = (key.clone(), key.clone());
        let its = app.clone();
        let try_again = Rc::new(move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = its.update(cx, |app, cx| app.try_start_again(&again, cx));
        });
        let close = Rc::new(move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| app.close_failed_start(&close, cx));
        });
        let pane = StartFailurePane::new(words.clone(), try_again, close, cx);
        let ids = &mut self.gx_store.create.failed_starts_saved;
        ids.insert(key.session_id.clone());
        let failed = FailedStart {
            key,
            start,
            words,
            trying: false,
            pane,
            staged,
            tab: None,
            boxed: false,
            typed: String::new(),
            attached: false,
            _box: None,
        };
        let key = failed.key.clone();
        self.gx_store.create.failed_starts.push(failed);
        self.failed_start_shows_its_text(&key, cx);
    }

    fn row_of_failed_start(failed: &FailedStart) -> PresentationSession {
        let start = &failed.start;
        let mut row = build_pending_presentation_session(
            &start.project.project_id,
            &failed.key.session_id,
            if failed.is_terminal() {
                SessionKind::Terminal
            } else {
                SessionKind::Agent
            },
            &start.title,
            !failed.is_terminal(),
            start.agent_id.as_deref(),
            start.agent_icon.as_deref(),
            start.agent_name.as_deref(),
            now_ms(),
        );
        // The sidebar's red dot and what it says (`session_failed` in gx-core).
        row.send_failure = (!failed.trying).then(|| failed.words.title.clone());
        row
    }

    fn stand_failed_row(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(row) = self.failed_start(key).map(Self::row_of_failed_start) else {
            return;
        };
        self.gx_store.refresh_row_focus_cache();
        self.put_pending_row(key, row, PENDING_SESSION_KEPT, cx);
    }

    fn put_pending_row(
        &mut self,
        key: &SessionKey,
        mut row: PresentationSession,
        expires_at_ms: u64,
        cx: &mut Context<Self>,
    ) {
        // It keeps its place in the list.
        if let Some(now) = self.gx_store.core.presentation().session(key) {
            row.sort_key = now.sort_key.clone();
            row.created_at = now.created_at.clone();
        }
        let output = self.gx_store.core.handle(
            Event::Intent(Intent::StagePendingSession {
                session: key.clone(),
                row: Box::new(row),
                expires_at_ms,
                focus: false,
            }),
            now_ms(),
        );
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
    }

    /// Puts the rows of failed starts back that are missing, once their project is there: after a
    /// start of Ghostex, or when their computer is connected again. One whose project is gone goes.
    pub(crate) fn stand_failed_rows(&mut self, cx: &mut Context<Self>) {
        if self.gx_store.create.failed_starts.is_empty() {
            return;
        }
        let presentation = self.gx_store.core.presentation();
        let (mut missing, mut gone) = (Vec::new(), Vec::new());
        for failed in &self.gx_store.create.failed_starts {
            let key = &failed.key;
            if presentation.project(&key.project_key()).is_none() {
                if presentation.loaded_live(&key.machine).is_some() {
                    gone.push(key.clone());
                }
            } else if presentation.session(key).is_none() {
                missing.push(key.clone());
            }
        }
        for key in missing {
            self.stand_failed_row(&key, cx);
        }
        for key in gone {
            self.forget_failed_start(&key, cx);
        }
    }

    /// The same by the id of its row, for the answer to a question that came up on the way.
    pub(super) fn gx_store_try_row_again(&mut self, row: &str, cx: &mut Context<Self>) {
        let mut failed = self.gx_store.create.failed_starts.iter();
        let key = failed.find(|failed| failed.key.session_id == row);
        if let Some(key) = key.map(|failed| failed.key.clone()) {
            self.try_start_again(&key, cx);
        }
    }

    pub(crate) fn try_start_again(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let tab = self.shown_tab_of_failed_start(key);
        let Some(failed) = self.failed_start_mut(key) else {
            return;
        };
        if std::mem::replace(&mut failed.trying, true) {
            return;
        }
        failed.tab = tab.or(failed.tab);
        let (start, card) = (failed.start.clone(), failed.card().clone());
        card.update(cx, |card, cx| card.say(None, cx));
        self.stand_failed_row(key, cx);
        // It goes on in the place of its card, with what is typed under it.
        let asked = self.gx_store_asked_from().in_its_place();
        let selected = self.gx_store.core.pending_focus() == Some(key);
        self.gx_store.create.pending_creates.push(PendingCreate {
            key: key.clone(),
            cancelled_by_user: false,
            expires_at_ms: PENDING_SESSION_KEPT,
            asked,
            selected,
        });
        self.gx_store_start_again(start, key.clone(), cx);
    }

    /// Close on the card, on its tab or its pane, or on its row. Text that is only here is asked
    /// about first.
    pub(crate) fn close_failed_start(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(failed) = self.failed_start(key) else {
            return;
        };
        if !failed.unsent() {
            self.drop_failed_start(key, cx);
            return;
        }
        let question = CloseConfirmation {
            title: "Close this chat?".to_string(),
            message: "It didn't start, so what you wrote in it was not sent and will be lost."
                .to_string(),
            confirm_label: "Close".to_string(),
        };
        let key = key.clone();
        let close = Box::new(move |app: &mut Self, cx: &mut Context<Self>| {
            app.drop_failed_start(&key, cx);
        });
        self.gx_store_confirm_in_app(question, close, cx);
    }

    fn drop_failed_start(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let creates = &mut self.gx_store.create.pending_creates;
        let on_its_way = creates.iter_mut().find(|create| create.key == *key);
        match on_its_way {
            // What comes of it is closed as it comes (`gx_store_finish_pending_create`).
            Some(create) => {
                create.cancelled_by_user = true;
                self.forget_failed_start(key, cx);
                self.gx_store_remove_pending_row(key, cx);
            }
            None => {
                self.forget_failed_start(key, cx);
                self.gx_store_cancel_pending_session(Some(key), cx);
            }
        }
    }

    /// Its pane or tab goes, and what is known of it. Its row is the caller's.
    pub(super) fn forget_failed_start(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let failed = &mut self.gx_store.create.failed_starts;
        let Some(at) = failed.iter().position(|failed| failed.key == *key) else {
            return;
        };
        failed.remove(at);
        self.islands_failed_start_ended(key, cx);
        self.close_failed_start_tab(key, cx);
        self.save_failed_starts();
        cx.notify();
    }

    /// It started after all: `real` goes on in the place of the card. `None` when `pending` is no
    /// failed start.
    pub(super) fn failed_start_was_made(
        &mut self,
        pending: &SessionKey,
        real: &SessionKey,
        cx: &mut Context<Self>,
    ) -> Option<Landed> {
        let failed = &mut self.gx_store.create.failed_starts;
        let at = failed.iter().position(|failed| failed.key == *pending)?;
        let failed = failed.remove(at);
        let (tab, typed) = (failed.staged.or(failed.tab), failed.typed.clone());
        // The row is one that waits for its session again, and not one that stays.
        let row = Self::row_of_failed_start(&FailedStart {
            trying: true,
            ..failed
        });
        self.put_pending_row(pending, row, super::claim::pending_row_expires(), cx);
        let in_front = if self.islands_on() {
            // Its box is Classic's, which goes with its tab.
            self.box_opens_with(real, &typed);
            self.islands_failed_start_was_made(pending, real, cx)
        } else {
            self.failed_start_tab_was_made(pending, real, tab, &typed, cx)
        };
        self.save_failed_starts();
        Some(if in_front {
            Landed::InFront
        } else {
            Landed::Behind
        })
    }

    /// What was typed for `made` goes into its message box once that is there.
    pub(crate) fn box_opens_with(&mut self, made: &SessionKey, typed: &str) {
        if !typed.trim().is_empty() {
            let chat = crate::app::islands::workspace_key(made);
            self.session_chats_typed_ahead.insert(chat.clone());
            self.hold_for_chat_composer_of(chat, typed);
        }
    }

    /// What was typed for it before it failed waits with it.
    pub(crate) fn failed_start_has_typed(&mut self, key: &SessionKey, typed: String) {
        if let Some(failed) = self.failed_start_mut(key) {
            failed.typed.push_str(&typed);
        }
    }

    /// A click on its row, or whatever else opens it. `false` when `key` is none.
    pub(crate) fn open_failed_start(&mut self, key: &SessionKey, cx: &mut Context<Self>) -> bool {
        if self.failed_start(key).is_none() {
            return false;
        }
        if self.islands_on() {
            self.islands_show_failed_start(key, true, cx);
        } else {
            self.show_failed_start_tab(key, true, cx);
        }
        true
    }

    pub(crate) fn failed_start_has_its_tab(&mut self, key: &SessionKey) {
        if let Some(failed) = self.failed_start_mut(key) {
            failed.staged = None;
        }
    }

    /// Its first tab is gone, and the message box with it: the card shows what was typed there.
    pub(crate) fn failed_start_has_a_new_tab(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        if let Some(failed) = self.failed_start_mut(key) {
            failed.boxed = false;
            failed._box = None;
        }
        self.failed_start_shows_its_text(key, cx);
    }

    pub(crate) fn failed_start_has_its_box(&mut self, key: &SessionKey) {
        if let Some(failed) = self.failed_start_mut(key) {
            failed.boxed = true;
        }
    }

    fn failed_start_mut(&mut self, key: &SessionKey) -> Option<&mut FailedStart> {
        let mut failed = self.gx_store.create.failed_starts.iter_mut();
        failed.find(|failed| failed.key == *key)
    }

    /// Whether something is in the message box that was put up for `start`.
    pub(super) fn typed_for_start(
        &self,
        pending: Option<&SessionKey>,
        start: &Start,
        cx: &gpui::App,
    ) -> bool {
        if let Some(failed) = pending.and_then(|pending| self.failed_start(pending)) {
            return failed.unsent();
        }
        if pending.is_some_and(|pending| self.island_typed_for(pending)) {
            return true;
        }
        let chat = self.box_of_launch(pending, &start.project);
        chat.is_some_and(|chat| !chat.read(cx).is_untouched_draft())
    }

    /// Keeps what is typed in the message box of a chat that did not start.
    fn watch_box_of_failed_start(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(chat) = self.box_of_failed_start(key) else {
            return;
        };
        let its = key.clone();
        let watch = cx.observe(&chat, move |app, chat, cx| {
            let chat = chat.read(cx);
            let (typed, more) = (chat.draft.clone(), chat.holds_something_unsent());
            app.note_typed_in_failed_start(&its, typed, more, cx);
        });
        let chat = chat.read(cx);
        let (typed, more) = (chat.draft.clone(), chat.holds_something_unsent());
        if let Some(failed) = self.failed_start_mut(key) {
            failed._box = Some(watch);
            failed.attached = more && typed.trim().is_empty();
            failed.typed = typed;
        }
    }

    fn note_typed_in_failed_start(
        &mut self,
        key: &SessionKey,
        typed: String,
        more: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(failed) = self.failed_start_mut(key) else {
            return;
        };
        failed.attached = more && typed.trim().is_empty();
        if failed.typed != typed {
            failed.typed = typed;
            let pause = cx.background_executor().timer(TYPING_PAUSE);
            self.gx_store.create.failed_starts_due = Some(cx.spawn(async move |app, cx| {
                pause.await;
                let _ = app.update(cx, |app, _| app.save_failed_starts());
            }));
        }
    }

    /// Every window has its own, and they share the file.
    fn save_failed_starts(&mut self) {
        let create = &mut self.gx_store.create;
        create.failed_starts_due = None;
        let mut saved = read_saved();
        saved.retain(|saved| {
            let id = saved["session_id"].as_str();
            id.is_none_or(|id| !create.failed_starts_saved.contains(id))
        });
        let ours = create.failed_starts.iter().map(|failed| Saved {
            session_id: failed.key.session_id.clone(),
            start: failed.start.clone(),
            title: failed.words.title.clone(),
            sentence: failed.words.sentence.clone(),
            details: failed.words.details.clone(),
            typed: failed.typed.clone(),
        });
        saved.extend(ours.filter_map(|failed| serde_json::to_value(failed).ok()));
        let path = saved_in();
        let written = if saved.is_empty() {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            serde_json::to_vec(&saved)
                .map_err(std::io::Error::other)
                .and_then(|bytes| ghostex_paths::durable_file::write_durably(&path, &bytes))
        };
        if let Err(error) = written {
            log::warn!("the chats that did not start could not be saved: {error}");
        }
    }

    /// The ones that stood there when Ghostex was quit. Text that was in a message box is what the
    /// chat's box opens with once it starts, after what it was to open with anyway.
    pub(crate) fn restore_failed_starts(&mut self, cx: &mut Context<Self>) {
        // The first window takes them all.
        static RESTORED: AtomicBool = AtomicBool::new(false);
        if RESTORED.swap(true, Ordering::Relaxed) {
            return;
        }
        for saved in read_saved() {
            let saved: Saved = match serde_json::from_value(saved) {
                Ok(saved) => saved,
                Err(error) => {
                    log::warn!("a chat that did not start could not be read: {error}");
                    continue;
                }
            };
            let mut start = saved.start;
            if let StartWhat::Agent {
                first_input_draft, ..
            } = &mut start.what
                && !saved.typed.trim().is_empty()
            {
                *first_input_draft = Some(match first_input_draft.take() {
                    Some(handed) if !handed.trim().is_empty() => {
                        format!("{handed}\n\n{}", saved.typed)
                    }
                    _ => saved.typed,
                });
            }
            let project = &start.project;
            let key = SessionKey {
                machine: project.machine.clone(),
                project_id: project.project_id.clone(),
                session_id: saved.session_id,
            };
            let words = StartFailureWords {
                title: saved.title,
                sentence: saved.sentence,
                details: saved.details,
            };
            self.put_up_failed_start(key, start, words, None, cx);
        }
    }
}
