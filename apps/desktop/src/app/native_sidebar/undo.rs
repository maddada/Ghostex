//! Undo for chat list actions on the desktop: the last Pin, Unpin, Park, Unpark, Snooze,
//! Unsnooze or Close shows a short notice with Undo, and Cmd+Z runs it while the notice shows and
//! no text field takes the key.
//!
//! CDXC:Sidebar 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5428; "Build now" on 3 Dec): "Unpin, park, snooze or archive
//! shows a short Undo, also on Cmd+Z outside text fields." The notice is the app's own toast, the
//! one the Inbox's Undo uses (options page Q5881, user's pick: "toast"), shown for 5 seconds beside
//! the row the action was on (CDXC:AppModal 2026-12-22 in window/toast/placement.rs). The reverse
//! of each action is worked out in gx-core (sidebar_actions/undo.rs).
//!
//! CDXC:Sidebar 2026-12-03 WHY:
//! - One gesture can be several actions: Park with a tag is a tag then a park, a multi-selection's
//!   Park is one park per row. Actions that arrive within `MERGE_WINDOW` of each other are one
//!   Undo, so the notice says "Parked 3 chats" and Undo puts all three back.
//! - Running an Undo posts ordinary sidebar messages through the same dispatcher, which must not
//!   record them as a new action to undo (`replaying`).
//! - The chat box keeps the keyboard while the user works in the list (a right-click menu, a row
//!   click), so a Cmd+Z that waited for no text field to have focus would almost never arrive. The
//!   root takes Undo in its capture phase instead (render/root.rs): while the notice shows and
//!   nothing has been typed since the action, Cmd+Z undoes the list action; once a key is typed
//!   (`sidebar_undo_note_key`), or once the notice's time is over, Cmd+Z is the text field's own Undo again,
//!   so it never undoes something the user no longer sees or eats an edit they just made.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_gx_core::{SessionKey, SidebarUndoStep, plan_sidebar_undo, sidebar_undo_title};
use serde_json::{Value, json};

use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast, UndoClock,
};

/// How long the notice and Cmd+Z stay.
const UNDO_SHOWN_MS: u64 = 5_000;
/// Actions this close together are one Undo.
const MERGE_WINDOW: Duration = Duration::from_millis(600);
/// One notice at a time: a new action replaces the last one's notice.
const TOAST_ID: &str = "sidebar-undo";

struct PendingUndo {
    id: u64,
    steps: Vec<SidebarUndoStep>,
    /// A change to Ghostex Flow's lanes, which gxserver takes back (gx_store/flow_lanes.rs).
    lanes: Option<String>,
    /// Its notice has words of its own, so no later action joins it.
    alone: bool,
    last_at: Instant,
    /// The notice's time, which is Cmd+Z's too; none is left before it shows.
    clock: UndoClock,
    /// A key was typed since the action: Cmd+Z belongs to the text again.
    typed: bool,
}

#[derive(Default)]
struct UndoState {
    next_id: u64,
    pending: Option<PendingUndo>,
    replaying: bool,
}

thread_local! {
    static STATE: RefCell<UndoState> = RefCell::new(UndoState::default());
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

impl crate::GhostexGpuiApp {
    /// The reverse of `command`, read from the drawn row before the action runs. `None` while an
    /// Undo is being run, and for anything that is not a list action.
    pub(crate) fn sidebar_undo_before(&self, command: &Value) -> Option<SidebarUndoStep> {
        if STATE.with(|state| state.borrow().replaying) {
            return None;
        }
        let message = command.get("message").unwrap_or(command);
        let view = self.gx_store_view_for_row(message["sessionId"].as_str());
        plan_sidebar_undo(view, command, now_ms())
    }

    /// Remembers an action that went ahead, and shows (or updates) the notice.
    pub(crate) fn sidebar_undo_record(
        &mut self,
        step: SidebarUndoStep,
        cx: &mut gpui::Context<Self>,
    ) {
        // A Close of a chat that can't be brought back (a draft, a Quick Automation) has no Undo.
        if let Some(session) = &step.reopen
            && !ghostex_gx_core::session_is_restorable_on_close(&self.gx_store.core, session)
        {
            return;
        }
        // The toast sits beside the row of the last action it undoes.
        let row = step.sidebar_session_id.clone();
        let Some((id, title)) = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let merges = state
                .pending
                .as_ref()
                .is_some_and(|pending| !pending.alone && pending.last_at.elapsed() < MERGE_WINDOW);
            if !merges {
                state.next_id += 1;
                let id = state.next_id;
                state.pending = Some(PendingUndo {
                    id,
                    steps: Vec::new(),
                    lanes: None,
                    alone: false,
                    last_at: Instant::now(),
                    clock: UndoClock::default(),
                    typed: false,
                });
            }
            let pending = state.pending.as_mut()?;
            pending.steps.push(step);
            pending.last_at = Instant::now();
            // A tag on its own shows nothing until the Park or Snooze it rides with arrives.
            let title = sidebar_undo_title(&pending.steps)?;
            Some((pending.id, title))
        }) else {
            return;
        };
        self.show_sidebar_undo(id, title, None, Some(row), cx);
    }

    /// Takes the "Closed" notice back when that Close did not happen. A notice that stands for more
    /// than this one session keeps the rest.
    pub(crate) fn sidebar_undo_drop_close(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let left = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let pending = state.pending.as_mut()?;
            let steps = pending.steps.len();
            pending
                .steps
                .retain(|step| step.reopen.as_ref() != Some(session));
            if pending.steps.len() == steps {
                return None;
            }
            // Only a notice still on screen gets its words again.
            let shown = !pending.clock.left().is_zero();
            let title = sidebar_undo_title(&pending.steps).filter(|_| shown);
            let row = pending.steps.last().map(|s| s.sidebar_session_id.clone());
            let id = pending.id;
            if pending.steps.is_empty() {
                state.pending = None;
            }
            Some((id, title, row))
        });
        match left {
            Some((id, Some(title), row)) => self.show_sidebar_undo(id, title, None, row, cx),
            Some((_, None, _)) => self.remove_gpui_app_toast(TOAST_ID, cx),
            None => {}
        }
    }

    /// The notice for one drop, or a change to Ghostex Flow's lanes: `text` says what changed,
    /// `stays` which chats could not go, and `lanes` is what gxserver knows a change of places by.
    pub(crate) fn selection_undo_record(
        &mut self,
        steps: Vec<SidebarUndoStep>,
        lanes: Option<String>,
        text: String,
        stays: Option<String>,
        row: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.record_one_undo(steps, lanes, text, stays, row, cx);
    }

    /// Runs actions that have one Undo together, recorded by the caller.
    pub(crate) fn without_sidebar_undo(&mut self, run: impl FnOnce(&mut Self)) {
        let before = STATE.with(|state| std::mem::replace(&mut state.borrow_mut().replaying, true));
        run(self);
        STATE.with(|state| state.borrow_mut().replaying = before);
    }

    /// The notice for a chat that went to another project (move_to_project.rs): `back` is the
    /// message that takes it back, and `row` its row there.
    pub(crate) fn moved_chat_undo_record(
        &mut self,
        back: Value,
        text: String,
        row: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let step = SidebarUndoStep {
            sidebar_session_id: row.clone(),
            title: String::new(),
            verb: None,
            reverse: vec![back],
            reopen: None,
        };
        self.record_one_undo(vec![step], None, text, None, Some(row), cx);
    }

    /// One action with a notice of its own words.
    fn record_one_undo(
        &mut self,
        steps: Vec<SidebarUndoStep>,
        lanes: Option<String>,
        text: String,
        stays: Option<String>,
        row: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.next_id += 1;
            let id = state.next_id;
            state.pending = Some(PendingUndo {
                id,
                steps,
                lanes,
                alone: true,
                last_at: Instant::now(),
                clock: UndoClock::default(),
                typed: false,
            });
            id
        });
        self.show_sidebar_undo(id, text, stays, row, cx);
    }

    /// Shows the sidebar Undo toast above the bottom of the sidebar (or beside the rail when the
    /// sidebar is hidden; CDXC:AppModal 2026-12-30 DECISION, Q3862 A).
    fn show_sidebar_undo(
        &mut self,
        id: u64,
        title: String,
        description: Option<String>,
        _row: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let clock = STATE.with(|state| {
            let state = state.borrow();
            let pending = state.pending.as_ref().filter(|pending| pending.id == id);
            pending.map(|pending| pending.clock.clone())
        });
        let clock = clock.unwrap_or_default();
        let app = cx.weak_entity();
        let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| app.run_sidebar_undo(Some(id), cx));
        });
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: TOAST_ID.to_string(),
                level: GpuiAppToastLevel::Success,
                title,
                description,
                copy_text: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: gpui::WeakEntity::new_invalid(),
                    command: json!({ "sidebarUndo": id }),
                    label: None,
                    run: Some(run),
                    clock,
                }))),
                loading: false,
                persistent: false,
                duration_ms: UNDO_SHOWN_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// A key went down anywhere in the window: one that types (no Cmd or Ctrl held) hands Cmd+Z
    /// back to the text field until the next list action.
    pub(crate) fn sidebar_undo_note_key(&self, event: &gpui::KeyDownEvent) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform || modifiers.control {
            return;
        }
        super::delete_chat::note_typed();
        STATE.with(|state| {
            if let Some(pending) = state.borrow_mut().pending.as_mut() {
                pending.typed = true;
            }
        });
    }

    /// Runs the Undo `id` names (the notice's button), or with `None` the one still showing
    /// (Cmd+Z). False when there is none.
    pub(crate) fn run_sidebar_undo(
        &mut self,
        id: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // Cmd+Z takes back what came last, a deleted chat (delete_chat.rs) or a list action.
        if id.is_none()
            && let Some(deleted_at) = super::delete_chat::undo_shown_at()
            && STATE.with(|state| {
                let state = state.borrow();
                let listed = (state.pending.as_ref())
                    .filter(|pending| !pending.typed && !pending.clock.left().is_zero());
                listed.is_none_or(|pending| pending.last_at < deleted_at)
            })
        {
            self.undo_deleted_chats(cx);
            return true;
        }
        let pending = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let live = state.pending.as_ref().is_some_and(|pending| {
                id.map_or_else(
                    || !pending.typed && !pending.clock.left().is_zero(),
                    |id| pending.id == id,
                )
            });
            match live {
                true => state.pending.take(),
                false => None,
            }
        });
        let Some(pending) = pending else {
            return false;
        };
        if let Some(change) = &pending.lanes {
            self.gx_store_undo_chat_place(change, cx);
        }
        STATE.with(|state| state.borrow_mut().replaying = true);
        for step in pending.steps.iter().rev() {
            for message in &step.reverse {
                self.dispatch_native_sidebar_command(message.clone(), cx);
            }
            if let Some(session) = &step.reopen {
                self.undo_session_close(session, cx);
            }
        }
        STATE.with(|state| state.borrow_mut().replaying = false);
        self.remove_gpui_app_toast(TOAST_ID, cx);
        true
    }
}
