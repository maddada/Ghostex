//! Catch up through the Inbox of every project, kept beside the lists it runs over: the page
//! (app/native_inbox/run/) draws it, and it goes on where it was when the reader left the page for
//! a chat. gx-core `inbox_run.rs` has its rules.

use std::rc::Rc;

use ghostex_gx_core::{
    InboxMark, InboxRun, InboxRunEntry, InboxRunKind, InboxRunPhase, InboxStepId,
};
use serde_json::Value;
use web_time::{Duration, Instant};

use super::{InboxAnswer, InboxItemRef, PageAsk, RETRY_FIRST, UnsentReply, undo_for};
use crate::GhostexGpuiApp;

/// How long a run waits for a reader who left it for a chat.
const RESUMES_WITHIN: Duration = Duration::from_secs(30 * 60);

pub(crate) struct OpenRun {
    /// Shared with the page while it draws.
    run: Rc<InboxRun>,
    used: Instant,
    /// The item whose box opens as soon as it is on screen.
    write: Option<(String, InboxWrite)>,
    /// The page an Undo brought back. Its browser still says that it was sent.
    page_back: Option<String>,
    /// The item whose card shows its text for agents, picked in its ⋯ menu.
    for_agents: Option<String>,
    /// The one notice that was opened from its row, by key: it floats over the list, and the run is
    /// over with it.
    notice: Option<String>,
}

/// What a row's menu writes to the agent with, or an Undo gives back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum InboxWrite {
    Reply,
    /// The answers that were ticked, with nothing written beside them.
    Ticks,
    /// The words that go with a suggestion into the queue (Comment + queue).
    Comment,
    /// The "Ask for changes" box under its Live page.
    Change,
}

impl OpenRun {
    pub(super) fn run(&self) -> &InboxRun {
        &self.run
    }

    pub(super) fn change(&mut self) -> &mut InboxRun {
        Rc::make_mut(&mut self.run)
    }

    /// The notice it floats was answered here or somewhere else.
    pub(super) fn is_over(&self) -> bool {
        self.notice.as_ref().is_some_and(|key| {
            self.run.answered_elsewhere() || self.run.current().is_none_or(|on| on.0 != *key)
        })
    }
}

impl GhostexGpuiApp {
    pub(crate) fn inbox_run(&self) -> Option<Rc<InboxRun>> {
        self.gx_store
            .inbox
            .run
            .as_ref()
            .map(|open| open.run.clone())
    }

    /// Whether the run is one notice opened from its row, drawn floating over the list.
    pub(crate) fn inbox_run_floats(&self) -> bool {
        (self.gx_store.inbox.run.as_ref()).is_some_and(|open| open.notice.is_some())
    }

    /// Reopens a specific Inbox item after a restart ONLY if it is still open in the live Inbox
    /// list (answered, dismissed, or snoozed items return `false` and nothing pops up).
    #[cfg(not(ghostex_web))]
    pub(crate) fn restore_inbox_run_item(
        &mut self,
        item_key: &str,
        kind: InboxRunKind,
        within: Option<String>,
        floats: bool,
        for_agents: bool,
        write: Option<InboxWrite>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let id = InboxStepId(item_key.to_string());
        let list = self.gx_store.inbox.list();
        let run = if floats {
            let finished = InboxRun::over(&list, InboxRunKind::Finished, None);
            if finished.opens(&id) {
                finished
            } else {
                InboxRun::new(&list)
            }
        } else {
            let scoped = InboxRun::over(&list, kind, within);
            if scoped.opens(&id) {
                scoped
            } else {
                InboxRun::over(&list, kind, None)
            }
        };
        if !run.opens(&id) {
            return false;
        }
        self.hold_inbox_run(run);
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.change().open(id.clone());
            if floats {
                open.notice = Some(id.0.clone());
            }
            if for_agents {
                open.for_agents = Some(id.0.clone());
            }
            if let Some(write) = write {
                open.write = Some((id.0.clone(), write));
            }
        }
        cx.notify();
        true
    }

    /// The ▶ on the sidebar's Inbox row: the page, with Catch up open on it, or the one through what
    /// finished when nothing else is left.
    pub(crate) fn open_inbox_catch_up(&mut self, cx: &mut gpui::Context<Self>) {
        let list = self.gx_store.inbox.list();
        let kind = match (list.to_catch_up(), list.finished()) {
            (0, 0) if self.inbox_run().is_none() => {
                self.dispatch_gpui_app_modal_toast("info", "You're all caught up", "", cx);
                return;
            }
            (0, 1..) => InboxRunKind::Finished,
            _ => InboxRunKind::Main,
        };
        self.show_inbox_page(cx);
        self.start_inbox_run(kind, None, cx);
    }

    /// Catch up on the page, of the one project `within` or all of them. A run that is already going
    /// on stays as it is.
    pub(crate) fn start_inbox_run(
        &mut self,
        kind: InboxRunKind,
        within: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        self.cancel_pending_open_reading_restore();
        self.let_go_of_old_inbox_run();
        let going = !self.inbox_run_floats()
            && self
                .inbox_run()
                .is_some_and(|run| run.phase != InboxRunPhase::End);
        if !going {
            let run = InboxRun::over(&self.gx_store.inbox.list(), kind, within);
            if run.is_empty() {
                return;
            }
            self.hold_inbox_run(run);
        }
        cx.notify();
    }

    /// A row pressed in the Inbox: its item beside the list, and Catch up goes on from it. A notice
    /// opens alone, floating over the list (CDXC:Inbox 2026-12-26 in gx-chat-core `notice_rows.rs`).
    pub(crate) fn open_in_inbox_run(&mut self, id: InboxStepId, cx: &mut gpui::Context<Self>) {
        #[cfg(not(ghostex_web))]
        self.cancel_pending_open_reading_restore();
        self.let_go_of_old_inbox_run();
        if self.inbox_run_floats() {
            self.gx_store.inbox.run = None;
        }
        let alone = self.inbox_run().is_none();
        if alone {
            let list = self.gx_store.inbox.list();
            let finished = InboxRun::over(&list, InboxRunKind::Finished, None);
            let run = match finished.entry(&id.0) {
                Some(_) => finished,
                None => InboxRun::new(&list),
            };
            // An answer that was not sent, or a row that just left the list.
            if !run.opens(&id) {
                return;
            }
            let floats = run
                .entry(&id.0)
                .is_some_and(|entry| crate::app::native_inbox::is_notice(&entry.row));
            self.hold_inbox_run(run);
            if let Some(open) = &mut self.gx_store.inbox.run {
                open.change().open(id.clone());
                open.notice = floats.then(|| id.0.clone());
            }
        }
        self.with_inbox_run(|run| run.open(id), cx);
    }

    /// Opens the item `key` in Catch up with the box to write in.
    pub(crate) fn write_in_inbox_run(
        &mut self,
        key: &str,
        write: InboxWrite,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_in_inbox_run(InboxStepId(key.to_string()), cx);
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.write = Some((key.to_string(), write));
        }
    }

    /// Whether the item `key` shows its links and numbers (`forAgents`) on its card.
    pub(crate) fn inbox_run_for_agents(&self, key: &str) -> bool {
        self.gx_store
            .inbox
            .run
            .as_ref()
            .is_some_and(|open| open.for_agents.as_deref() == Some(key))
    }

    /// For agents in an item's ⋯ menu: shows or hides them, opening the item when it was picked in
    /// the list.
    pub(crate) fn toggle_inbox_run_for_agents(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        let shown = self.inbox_run_for_agents(key);
        let id = InboxStepId(key.to_string());
        let on_screen = self
            .inbox_run()
            .is_some_and(|run| run.current() == Some(&id));
        if !on_screen {
            self.open_in_inbox_run(id, cx);
        }
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.for_agents = (!shown || !on_screen).then(|| key.to_string());
        }
        cx.notify();
    }

    /// The reply to `on` that nobody got (or the comment, as `write` says), for its box and ticks.
    pub(crate) fn take_unsent_inbox_reply(
        &mut self,
        on: &InboxStepId,
        write: InboxWrite,
    ) -> Option<UnsentReply> {
        let at = self.unsent_inbox_reply(on)?;
        let comments = self.gx_store.inbox.unsent[at].1.write == InboxWrite::Comment;
        if comments != (write == InboxWrite::Comment) {
            return None;
        }
        Some(self.gx_store.inbox.unsent.remove(at).1)
    }

    fn unsent_inbox_reply(&self, on: &InboxStepId) -> Option<usize> {
        let run = self.inbox_run()?;
        let entry = run.entry(&on.0)?;
        let session = run.session(entry)?;
        (self.gx_store.inbox.unsent.iter())
            .position(|(item, _)| item.session == session && entry.row["id"] == item.item.as_str())
    }

    pub(crate) fn take_inbox_write(&mut self) -> Option<(String, InboxWrite)> {
        self.gx_store.inbox.run.as_mut()?.write.take()
    }

    pub(crate) fn take_inbox_page_back(&mut self) -> Option<String> {
        self.gx_store.inbox.run.as_mut()?.page_back.take()
    }

    fn hold_inbox_run(&mut self, run: InboxRun) {
        self.gx_store.inbox.run = Some(OpenRun {
            run: Rc::new(run),
            used: Instant::now(),
            write: None,
            page_back: None,
            for_agents: None,
            notice: None,
        });
    }

    pub(crate) fn stop_inbox_run(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(not(ghostex_web))]
        self.cancel_pending_open_reading_restore();
        self.gx_store.inbox.run = None;
        // What was sent last can still be taken back, from the app's own toast now.
        #[cfg(not(ghostex_web))]
        crate::app::pending_actions::show_undo(cx);
        cx.notify();
    }

    /// The page is shown again: a run that ended or was left long ago is over, and one whose item
    /// was answered in its chat meanwhile goes on to the next.
    pub(crate) fn come_back_to_inbox_run(&mut self) {
        self.gx_store.inbox.forget_old_held();
        self.let_go_of_old_inbox_run();
        if (self.inbox_run()).is_some_and(|run| run.phase == InboxRunPhase::End) {
            self.gx_store.inbox.run = None;
        }
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.used = Instant::now();
            if open.run.answered_elsewhere() {
                open.change().advance();
            }
        }
    }

    fn let_go_of_old_inbox_run(&mut self) {
        let old = |open: &OpenRun| open.used.elapsed() > RESUMES_WITHIN;
        if self.gx_store.inbox.run.as_ref().is_some_and(old) {
            self.gx_store.inbox.run = None;
        }
    }

    pub(crate) fn with_inbox_run(
        &mut self,
        change: impl FnOnce(&mut InboxRun),
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.used = Instant::now();
            change(open.change());
            self.let_go_of_answered_notice();
            cx.notify();
        }
    }

    /// The floating card goes with its notice.
    pub(super) fn let_go_of_answered_notice(&mut self) {
        if (self.gx_store.inbox.run.as_ref()).is_some_and(OpenRun::is_over) {
            self.gx_store.inbox.run = None;
        }
    }

    /// Skip: the item stays in the Inbox and the run goes on.
    pub(crate) fn inbox_run_later(&mut self, on: &InboxStepId, cx: &mut gpui::Context<Self>) {
        self.inbox_run_send(
            on,
            InboxMark::Later,
            ghostex_i18n::tr("Skipped"),
            Vec::new(),
            true,
            cx,
        );
    }

    pub(crate) fn inbox_run_skip(&mut self, project: &str, cx: &mut gpui::Context<Self>) {
        self.with_inbox_run(|run| run.skip(project), cx);
    }

    /// Runs `command` for the item `on` and goes on.
    pub(crate) fn inbox_run_answer(
        &mut self,
        on: &InboxStepId,
        mark: InboxMark,
        label: &str,
        command: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let answers = vec![(on.0.clone(), command)];
        self.inbox_run_send(on, mark, label, answers, true, cx);
    }

    /// An answer that goes on in its chat, which opens now: there is no Undo to wait out.
    pub(crate) fn inbox_run_answer_in_chat(
        &mut self,
        on: &InboxStepId,
        label: &str,
        command: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = self
            .inbox_run()
            .and_then(|run| run.session(run.entry(&on.0)?));
        let answers = vec![(on.0.clone(), command)];
        self.inbox_run_send(on, InboxMark::Answered, label, answers, false, cx);
        if let Some(session) = session {
            self.open_inbox_chat(&session, None, cx);
        }
    }

    /// A suggestion's Add to Chat: `pill` goes into the box of its chat, which opens. Nothing is sent,
    /// and the suggestion keeps waiting here.
    pub(crate) fn inbox_run_add_to_chat(
        &mut self,
        on: &InboxStepId,
        pill: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = self
            .inbox_run()
            .and_then(|run| run.session(run.entry(&on.0)?));
        if let Some(session) = session {
            self.add_to_native_panel_coordinator_draft(&session, pill, cx);
            self.open_inbox_chat(&session, None, cx);
        }
    }

    /// Seen, for a finished item.
    pub(crate) fn inbox_run_read(
        &mut self,
        on: &InboxStepId,
        label: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let read = (self.inbox_run())
            .and_then(|run| Some(run.taken()?.row["read"].clone()))
            .unwrap_or_default();
        self.inbox_run_answer(on, InboxMark::Read, label, read, cx);
    }

    /// Clear all of the Catch up through what finished: all of it is seen, behind one Undo.
    pub(crate) fn inbox_run_clear(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(run) = self.inbox_run() else { return };
        let read = |entry: &InboxRunEntry| (entry.key.clone(), entry.row["read"].clone());
        let answers: Vec<_> = run.clearable().into_iter().map(read).collect();
        let answers = inbox_run_answers(&run, answers);
        if answers.is_empty() {
            return;
        }
        let sent = uuid::Uuid::new_v4().to_string();
        self.with_inbox_run(|run| run.clear("Read", Some(sent.clone())), cx);
        self.send_for_inbox_run(sent, answers, cx);
    }

    /// The secret request `key` was saved or declined from here.
    pub(crate) fn inbox_run_secret_settled(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        self.with_inbox_run(|run| run.secret_settled(key), cx);
    }

    fn inbox_run_send(
        &mut self,
        on: &InboxStepId,
        mark: InboxMark,
        label: &str,
        commands: Vec<(String, Value)>,
        undo: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(run) = self.inbox_run().filter(|run| run.current() == Some(on)) else {
            return;
        };
        let answers = inbox_run_answers(&run, commands);
        if mark != InboxMark::Later && answers.is_empty() {
            return;
        }
        if let [answer] = answers.as_slice()
            && self.gx_store_inbox_signs_in(&answer.item, &answer.command, cx)
        {
            return;
        }
        // It counts as it is given.
        let undo = undo
            && !undo_for(&answers).is_zero()
            && !answers
                .iter()
                .any(|answer| super::approvals::is_approval(&answer.command));
        // A floating notice has no list of what was done: its Undo is the list's own.
        let floats = self.inbox_run_floats();
        let alone = (floats && undo)
            .then(|| run.taken())
            .flatten()
            .map(|entry| super::done_words(label, entry.row["title"].as_str().unwrap_or_default()));
        let sent = (!answers.is_empty()).then(|| uuid::Uuid::new_v4().to_string());
        self.with_inbox_run(
            |run| {
                run.take(mark, label, sent.clone());
                if let Some(sent) = sent.as_ref().filter(|_| !undo) {
                    run.undo_over(sent, false);
                }
            },
            cx,
        );
        if let Some(sent) = sent {
            if floats {
                self.gx_store_send_inbox_answers(sent.clone(), answers, alone, cx);
            } else {
                self.send_for_inbox_run(sent.clone(), answers, cx);
            }
            if matches!(mark, InboxMark::Snoozed | InboxMark::NotNeeded) {
                let held = &mut self.gx_store.inbox.held;
                if let Some(held) = held.iter_mut().find(|held| held.id == sent) {
                    held.way_back = Some("restoresClosed");
                }
            }
        }
    }

    fn send_for_inbox_run(
        &mut self,
        sent: String,
        answers: Vec<InboxAnswer>,
        cx: &mut gpui::Context<Self>,
    ) {
        let words = (self.inbox_run())
            .and_then(|run| run.undoable().cloned())
            .filter(|done| done.sent.as_ref() == Some(&sent))
            .map(|done| super::done_words(&done.what, &done.title));
        if words.is_some() {
            self.watch_inbox_run_undo(sent.clone(), undo_for(&answers), cx);
        }
        self.gx_store_send_inbox_answers(sent, answers, words, cx);
    }

    /// Notes when what was sent as `sent` has waited out its Undo.
    fn watch_inbox_run_undo(
        &mut self,
        sent: String,
        wait: web_time::Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |app, cx| {
                let host = &mut app.gx_store.inbox;
                let restores = (host.held.iter())
                    .find(|held| held.id == sent)
                    .is_some_and(|held| host.restores(held));
                if let Some(open) = &mut host.run {
                    open.change().undo_over(&sent, restores);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The time the Undo of the last thing done in `run` has, when it runs out.
    pub(crate) fn inbox_run_undo_clock(
        &self,
        run: &InboxRun,
        cx: &gpui::App,
    ) -> Option<crate::app::window::toast::UndoClock> {
        let sent = run.undoable()?.sent.as_deref()?;
        #[cfg(not(ghostex_web))]
        if let Some(page_id) = InboxRun::page_waits(sent) {
            return crate::app::pending_actions::undo_clock(page_id, cx);
        }
        let _ = cx;
        self.gx_store.inbox.undo_clock(sent)
    }

    /// Takes the last thing back, with what was sent for it.
    pub(crate) fn inbox_run_undo(&mut self, cx: &mut gpui::Context<Self>) {
        let mut sent = None;
        self.with_inbox_run(|run| sent = run.undo(), cx);
        let Some(sent) = sent else { return };
        #[cfg(not(ghostex_web))]
        if let Some(page_id) = InboxRun::page_waits(&sent) {
            let page_id = page_id.to_string();
            if let Some(open) = &mut self.gx_store.inbox.run {
                open.page_back = Some(page_id.clone());
            }
            let app = cx.weak_entity();
            // It tells this app that the page is back.
            cx.defer(move |cx| {
                crate::app::pending_actions::undo_page(&page_id, None, false, cx);
                let _ = app.update(cx, |app, _| app.inbox_run_undo_landed());
            });
            return;
        }
        match InboxRun::puts_back(&sent) {
            Some(page_id) => self.inbox_run_put_back(page_id, cx),
            None => {
                self.gx_store_undo_inbox_answers(&sent, cx);
                // A reply is in its box again, as it was written, and what was ticked is ticked.
                let on = self.inbox_run().and_then(|run| run.current().cloned());
                let write = on.and_then(|on| {
                    let at = self.unsent_inbox_reply(&on)?;
                    Some((on.0, self.gx_store.inbox.unsent[at].1.write))
                });
                if let (Some(write), Some(open)) = (write, &mut self.gx_store.inbox.run) {
                    open.write = Some(write);
                }
            }
        }
    }

    /// The answers to a page of the open run were taken back: Catch up's own notice says it, with its
    /// Undo, since the app's would stand over the page (CDXC:Coordinators 2026-12-26 in gx-chat-core
    /// `inbox_catch_up/looking.rs`). `false` when no Catch up is open or it lacks the page.
    pub(crate) fn inbox_run_page_taken_back(&mut self, page_id: &str) -> bool {
        use ghostex_gx_chat_core::extras::page_menu::{NOT_TOLD, TAKEN_BACK};
        (self.gx_store.inbox.run.as_mut())
            .is_some_and(|open| open.change().page_taken_back(page_id, TAKEN_BACK, NOT_TOLD))
    }

    fn inbox_run_put_back(&mut self, page_id: &str, cx: &mut gpui::Context<Self>) {
        let Some(run) = self.inbox_run() else { return };
        let Some(entry) = run.page_entry(page_id) else {
            return;
        };
        let Some(machine) = run.session(entry).map(|session| session.machine.clone()) else {
            return;
        };
        let Some(remote) = self.gx_store_inbox_route(&machine) else {
            return;
        };
        let change = crate::app::native_inbox::PageAnswerChange {
            page_id: page_id.to_string(),
            machine,
            remote,
            put_back: true,
            in_inbox: true,
            run_item: Some((entry.key.clone(), InboxMark::Answered)),
        };
        self.change_page_answer(change, |_, _| {}, cx);
    }

    /// Whether the done entry can be open again: what was only seen, snoozed or dismissed, where
    /// its computer can take that back. An answer or an approval has reached its agent.
    pub(crate) fn inbox_run_can_restore(&self, run: &InboxRun, entry: &InboxRunEntry) -> bool {
        let field = match entry.mark {
            Some(InboxMark::Later) => return true,
            Some(InboxMark::Read) => "restores",
            Some(InboxMark::Snoozed | InboxMark::NotNeeded) => "restoresClosed",
            // An answered page: Take back answer. One whose words still wait has the notice's Undo.
            Some(InboxMark::Answered) if entry.row["pageMenu"].is_object() => "takesBack",
            _ => return false,
        };
        let Some(session) = run.session(entry) else {
            return false;
        };
        let host = &self.gx_store.inbox;
        (host.lists.get(&session.machine)).is_some_and(|list| list[field] == true)
    }

    /// Restore on a done item (CDXC:Coordinators 2026-12-26, W1073, in gx-chat-core
    /// `inbox_catch_up/looking.rs`).
    pub(crate) fn inbox_run_restore(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        let Some(run) = self.inbox_run() else { return };
        let Some(entry) = run.entry(key) else { return };
        let (Some(mark), Some(session)) = (entry.mark, run.session(entry)) else {
            return;
        };
        if !self.inbox_run_can_restore(&run, entry) {
            return;
        }
        let item = InboxItemRef {
            session,
            item: entry.row["id"].as_str().unwrap_or_default().to_string(),
        };
        let mut sends = false;
        let page = (mark == InboxMark::Answered)
            .then(|| entry.row["pageMenu"]["id"].as_str().map(str::to_string))
            .flatten();
        self.with_inbox_run(|run| sends = run.restore(key), cx);
        if let Some(page_id) = page {
            let Some(remote) = self.gx_store_inbox_route(&item.session.machine) else {
                self.inbox_run_restore_failed(key, mark);
                return;
            };
            let change = crate::app::native_inbox::PageAnswerChange {
                page_id,
                machine: item.session.machine.clone(),
                remote,
                put_back: false,
                in_inbox: true,
                run_item: Some((key.to_string(), mark)),
            };
            self.change_page_answer(change, |_, _| {}, cx);
            return;
        }
        if sends {
            self.gx_store_restore_inbox_item(item, key.to_string(), mark, cx);
        }
    }

    /// The answer to a page was taken back or put back at gxserver: the list follows, and Catch up's
    /// own item when it was pressed there.
    pub(crate) fn gx_store_page_answer_changed(
        &mut self,
        change: &crate::app::native_inbox::PageAnswerChange,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some((key, mark)) = &change.run_item {
            if change.put_back {
                self.inbox_run_restore_failed(key, *mark);
            } else {
                self.inbox_run_undo_landed();
            }
        }
        self.gx_store_read_inbox(change.machine.clone(), RETRY_FIRST, true, cx);
        cx.notify();
    }

    pub(crate) fn inbox_run_restore_failed(&mut self, key: &str, mark: InboxMark) {
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.change().restore_failed(key, mark);
        }
    }

    pub(super) fn inbox_run_undo_landed(&mut self) {
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.change().undo_landed();
        }
    }

    /// A page whose answer was taken back was sent again as it was: its agent was told nothing, and
    /// the user hears that in place of "Sent".
    pub(crate) fn page_answers_unchanged(
        &mut self,
        page_id: &str,
        title: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(open) = &mut self.gx_store.inbox.run {
            open.change().page_unchanged(page_id);
        }
        let what = if title.is_empty() {
            "This page".to_string()
        } else {
            format!("\"{title}\"")
        };
        let message = format!("Nothing was sent. {what} has the same answers as before.");
        self.dispatch_gpui_app_modal_toast("info", "Nothing changed", &message, cx);
        cx.notify();
    }

    /// A Live page was sent, asked to be changed, or could not be.
    pub(super) fn inbox_run_page_asked(&mut self, page_id: &str, ask: PageAsk) {
        if let Some(open) = &mut self.gx_store.inbox.run {
            if ask == PageAsk::NotSent {
                open.change().page_not_sent(page_id);
            } else {
                open.change().page_sent(page_id, ask == PageAsk::Waits);
            }
        }
    }
}

/// What is sent for the entries of `run` named in `commands`, by key.
fn inbox_run_answers(run: &InboxRun, commands: Vec<(String, Value)>) -> Vec<InboxAnswer> {
    commands
        .into_iter()
        .filter(|(_, command)| command.is_object())
        .filter_map(|(key, command)| {
            let entry = run.entry(&key)?;
            Some(InboxAnswer {
                item: InboxItemRef {
                    session: run.session(entry)?,
                    item: entry.row["id"].as_str()?.to_string(),
                },
                offer: entry.row["offer"].as_str().unwrap_or_default().to_string(),
                command,
            })
        })
        .collect()
}
