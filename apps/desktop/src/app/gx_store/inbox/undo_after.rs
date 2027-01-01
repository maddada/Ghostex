//! Undo of the last answer once the reader has left the Inbox, for as long as it can be taken back.
//!
//! CDXC:Inbox 2026-12-29 DECISION:
//! User: Undo "is very important to me". A reply given in the Inbox stands in its chat at once
//! (on_record.rs), so the reader often goes there while it can still be taken back, and Catch up's
//! own notice stayed behind on the page. The app's toast offers Undo from then on. Undo of
//! something written opens its item again, with the words in the box.
//! SEE-ALSO: the phone's src/inbox/runStore.ts (`offerUndo`).

use std::rc::Rc;

use gpui::{App, Context, WeakEntity};
use serde_json::json;
use web_time::Instant;

use super::InboxHost;
use crate::GhostexGpuiApp;
use crate::app::native_inbox::InboxPage;
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast, UndoClock,
};

const TOAST_ID: &str = "inbox-answer-undo";
const SHORTEST_MS: u64 = 500;

/// The Inbox page was made: it says itself what can be taken back, until it goes.
pub(crate) fn watch_inbox_page(app: WeakEntity<GhostexGpuiApp>, cx: &mut Context<InboxPage>) {
    let shown = app.clone();
    cx.defer(move |cx| {
        let _ = shown.update(cx, |app, cx| app.remove_gpui_app_toast(TOAST_ID, cx));
    });
    cx.on_release(move |_, cx| {
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.offer_undo_after_inbox(cx));
        });
    })
    .detach();
}

impl InboxHost {
    /// The newest press that has not gone out yet: its name, its words and how long is left.
    fn still_waits(&self) -> Option<(String, String, u64)> {
        let held = self.held.last()?;
        let left = held.until.checked_duration_since(Instant::now())?;
        let left = left.as_millis() as u64;
        (left >= SHORTEST_MS).then(|| (held.id.clone(), held.words.clone(), left))
    }
}

impl GhostexGpuiApp {
    fn offer_undo_after_inbox(&mut self, cx: &mut Context<Self>) {
        let Some((id, words, duration_ms)) = self.gx_store.inbox.still_waits() else {
            return;
        };
        let (title, subject) = words.split_once('\n').unwrap_or((&words, ""));
        let app = cx.weak_entity();
        let sent = id.clone();
        let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
            let _ = app.update(cx, |app, cx| app.undo_after_inbox(&sent, cx));
        });
        let toast = GpuiAppToast {
            id: TOAST_ID.to_string(),
            level: GpuiAppToastLevel::Success,
            title: title.to_string(),
            description: Some(subject.to_string()).filter(|subject| !subject.is_empty()),
            copy_text: None,
            action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: WeakEntity::new_invalid(),
                command: json!({ "undoInboxAnswer": id }),
                label: None,
                clock: UndoClock::on_time(),
                run: Some(run),
            }))),
            loading: false,
            persistent: false,
            duration_ms,
            epoch: 0,
        };
        self.upsert_gpui_app_toast(toast, cx);
    }

    fn undo_after_inbox(&mut self, id: &str, cx: &mut Context<Self>) {
        let held = &self.gx_store.inbox.held;
        let Some(held) = held.iter().find(|held| held.id == id) else {
            return;
        };
        let written = match (&held.reply, held.answers.as_slice()) {
            (Some(reply), [(_, item)]) => Some((item.clone(), reply.write)),
            _ => None,
        };
        // A run the reader left takes its own step back too.
        let last = (self.inbox_run())
            .and_then(|run| run.undoable()?.sent.clone())
            .is_some_and(|sent| sent == id);
        match last {
            true => self.inbox_run_undo(cx),
            false => self.gx_store_undo_inbox_answers(id, cx),
        }
        let Some((item, write)) = written else {
            return;
        };
        self.show_inbox_page(cx);
        let list = self.gx_store.inbox.list();
        let project = list.projects.iter().find(|project| {
            project.machine == item.session.machine && project.project_id == item.session.project_id
        });
        if let Some(project) = project {
            let key = format!(
                "{}:{}:{}",
                project.key(),
                item.session.session_id,
                item.item
            );
            self.write_in_inbox_run(&key, write, cx);
        }
    }
}
