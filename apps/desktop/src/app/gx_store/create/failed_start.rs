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

    /// The text that the chat was to open with.
    fn handed(&self) -> Option<&str> {
        let handed = match &self.start.what {
            // Its old draft still has it.
            StartWhat::Agent {
                first_input_draft,
                draft_move: None,
                ..
            } => first_input_draft.as_deref(),
            _ => None,
        };
        handed.filter(|text| !text.trim().is_empty())
    }

    /// Something of the user's that only this holds.
    fn unsent(&self) -> bool {
        self.attached || !self.typed.trim().is_empty() || self.handed().is_some()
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

fn read_saved() -> Vec<Saved> {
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

    /// It did not start. `pending` is the row that stood for it.
    pub(crate) fn gx_store_start_failed(
        &mut self,
        pending: Option<SessionKey>,
        start: Start,
        problem: StartProblem,
        cx: &mut Context<Self>,
    ) {
        let asked = start.asked.clone();
        let asked = asked.unwrap_or_else(|| self.gx_store_asked_from());
        let asked = self.gx_store_asked_for_row(pending.as_ref(), asked);
        let creates = &mut self.gx_store.create.pending_creates;
        let at = creates
            .iter()
            .position(|create| Some(&create.key) == pending.as_ref());
        if at.is_some_and(|at| creates.remove(at).cancelled_by_user) {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            return;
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
            return;
        }
        // It opens in front as long as the user waits for it (asked_from.rs). Without a row the
        // project says which tab waits.
        let place = pending.clone().unwrap_or_else(|| SessionKey {
            machine: start.project.machine.clone(),
            project_id: start.project.project_id.clone(),
            session_id: String::new(),
        });
        let awaited = self.gx_store_still_where_asked(&asked, &place);
        let key = pending.or_else(|| self.gx_store_stage_start(&start, awaited, cx));
        let Some(key) = key else {
            // There is no such project any more, and so no place for a card.
            self.gx_store_create_toast("warning", &words.title, Some(&words.sentence), cx);
            return;
        };
        self.gx_store
            .create
            .pending_creates
            .retain(|create| create.key != key);
        let staged = self.take_agent_launch_placeholder(&start);
        self.put_up_failed_start(key.clone(), start, words, staged, cx);
        self.stand_failed_row(&key, cx);
        if self.islands_on() {
            self.islands_show_failed_start(&key, awaited, cx);
        } else {
            self.show_failed_start_tab(&key, awaited, cx);
        }
        self.watch_box_of_failed_start(&key, cx);
        self.save_failed_starts();
        cx.notify();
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
            boxed: false,
            typed: String::new(),
            attached: false,
            _box: None,
        };
        let waits = failed.handed().map(str::to_string);
        failed
            .card()
            .update(cx, |card, cx| card.show_waiting_text(waits, cx));
        self.gx_store.create.failed_starts.push(failed);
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

    pub(crate) fn try_start_again(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(failed) = self.failed_start_mut(key) else {
            return;
        };
        if std::mem::replace(&mut failed.trying, true) {
            return;
        }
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
        // The row is one that waits for its session again, and not one that stays.
        let row = Self::row_of_failed_start(&FailedStart {
            trying: true,
            ..failed
        });
        self.put_pending_row(pending, row, super::claim::pending_row_expires(), cx);
        let in_front = if self.islands_on() {
            self.islands_failed_start_was_made(pending, real, cx)
        } else {
            self.failed_start_tab_was_made(pending, real, cx)
        };
        self.save_failed_starts();
        Some(if in_front {
            Landed::InFront
        } else {
            Landed::Behind
        })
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

    pub(crate) fn failed_start_has_its_box(&mut self, key: &SessionKey) {
        if let Some(failed) = self.failed_start_mut(key) {
            failed.boxed = true;
        }
    }

    fn failed_start_mut(&mut self, key: &SessionKey) -> Option<&mut FailedStart> {
        let mut failed = self.gx_store.create.failed_starts.iter_mut();
        failed.find(|failed| failed.key == *key)
    }

    /// The text of the user's that waits with it.
    pub(super) fn typed_in_failed_start(&self, key: &SessionKey) -> Option<String> {
        let typed = &self.failed_start(key)?.typed;
        Some(typed.clone()).filter(|typed| !typed.trim().is_empty())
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
        let chat = self.box_of_launch(&start.project);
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
        saved.retain(|saved| !create.failed_starts_saved.contains(&saved.session_id));
        saved.extend(create.failed_starts.iter().map(|failed| Saved {
            session_id: failed.key.session_id.clone(),
            start: failed.start.clone(),
            title: failed.words.title.clone(),
            sentence: failed.words.sentence.clone(),
            details: failed.words.details.clone(),
            typed: failed.typed.clone(),
        }));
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
    /// chat's box opens with once it starts.
    pub(crate) fn restore_failed_starts(&mut self, cx: &mut Context<Self>) {
        // The first window takes them all.
        static RESTORED: AtomicBool = AtomicBool::new(false);
        if RESTORED.swap(true, Ordering::Relaxed) {
            return;
        }
        for saved in read_saved() {
            let mut start = saved.start;
            if let StartWhat::Agent {
                first_input_draft, ..
            } = &mut start.what
                && !saved.typed.trim().is_empty()
            {
                *first_input_draft = Some(saved.typed);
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
