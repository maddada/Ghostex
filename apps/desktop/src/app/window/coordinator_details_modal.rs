//! Native GPUI editors for an orchestrator's Goal & Instructions and its Memory, opened from the
//! orchestrator row's context menu. Both edit a local copy and save it with one
//! `/api/updateCoordinator` call (Memory sends the whole list), so Cancel leaves everything as it
//! was. The same window edits the user's Playbook overrides (every coordinator's, on that
//! orchestrator's computer), saved with `/api/setCoordinatorPlaybook`, and its View playbook shows
//! the playbook that coordinator reads, read-only (CDXC:Coordinators 2026-11-08 in
//! window/new_coordinator_playbook.rs; the user asked for it here too, Q1998).
//!
//!
//! CDXC:Coordinators 2026-10-14 DECISION:
//! User (Q76): "the desktop Goal & Instructions and Memory editors must stay open until the save succeeds (like the phone sheet): show a saving state, keep the edits and show the error inline ... close only on success." Save sends the edit with a reply handle and the editor waits on it showing "Saving…"; a rejected save re-enables Save and shows gxserver's message above the buttons. Cancel still closes at once.
//! SEE-ALSO: the user's decision on `coordinator_rows` in packages/gx-core/src/sidebar_menu/session.rs, apps/desktop/src/app/coordinator_details_modal_lifecycle.rs (open, save), apps/desktop/src/app/gx_store/coordinator_actions.rs (the menu rows), apps/mobile/app/src/screens/sessions-screen/CoordinatorDetailsSheet.tsx (the phone's editors).
use super::native_modal_kit::*;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    div, px,
};
use gpui_component::input::{Enter, Escape, InputEvent, InputState, TextareaState};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;
use std::time::Duration;

pub(crate) const COORDINATOR_DETAILS_MODAL_WIDTH: f32 = 560.0;
pub(crate) const COORDINATOR_DETAILS_MODAL_INITIAL_HEIGHT: f32 = 600.0;
/// Wait before showing a loading indicator on a cold open so fast local/prefetched loads never
/// flash a spinner.
const LOADING_INDICATOR_DELAY: Duration = Duration::from_millis(250);

const GOAL_TITLE: &str = "Goal & Instructions";
const MEMORY_TITLE: &str = "Memory";
const OVERRIDES_TITLE: &str = "Playbook overrides";
const FIELD_GOAL: &str = "Goal";
const GOAL_PLACEHOLDER: &str = "One line it works toward, e.g. Ship the new checkout by Friday";
const FIELD_INSTRUCTIONS: &str = "Standing instructions";
const INSTRUCTIONS_PLACEHOLDER: &str = "Rules every thread follows, e.g. Branch from main.";
const ADD_PLACEHOLDER: &str = "A preference, decision or pitfall, in one line";
const CANCEL: &str = "Cancel";
const SAVE: &str = "Save";
const SAVING: &str = "Saving…";
const TRY_AGAIN: &str = "Try again";
const ADD: &str = "Add";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CoordinatorDetailsMode {
    Goal,
    Memory,
    /// The playbook overrides for every coordinator.
    Overrides,
}

/// Fresh coordinator fields delivered quietly by a background refresh.
#[derive(Clone, Debug)]
pub(crate) struct CoordinatorDetailsRefresh {
    pub(crate) title: String,
    pub(crate) goal: String,
    pub(crate) instructions: String,
    pub(crate) notes: Vec<String>,
}

/// Fresh playbook overrides and read-only guide delivered quietly by a background refresh.
#[derive(Clone, Debug)]
pub(crate) struct CoordinatorPlaybookRefresh {
    pub(crate) supported: bool,
    pub(crate) overrides: String,
    pub(crate) old_copies_note: Option<String>,
    pub(crate) guide: Option<Result<String, String>>,
}

/// Handle to an open details modal so an in-flight prefetch or quiet refresh can deliver updates
/// in place without clobbering active user edits.
#[derive(Clone)]
pub(crate) struct CoordinatorDetailsModalHandle {
    pub(crate) view: WeakEntity<GpuiCoordinatorDetailsModalWindow>,
    pub(crate) window: AnyWindowHandle,
}

impl CoordinatorDetailsModalHandle {
    pub(crate) fn apply_details(&self, details: CoordinatorDetailsRefresh, cx: &mut App) -> bool {
        let view = self.view.clone();
        self.window
            .update(cx, |_root, window, cx| {
                view.update(cx, |editor, cx| {
                    editor.apply_details_refresh(details, window, cx)
                })
            })
            .is_ok_and(|delivered| delivered.is_ok())
    }

    pub(crate) fn apply_playbook(
        &self,
        playbook: CoordinatorPlaybookRefresh,
        cx: &mut App,
    ) -> bool {
        let view = self.view.clone();
        self.window
            .update(cx, |_root, window, cx| {
                view.update(cx, |editor, cx| {
                    editor.apply_playbook_refresh(playbook, window, cx)
                })
            })
            .is_ok_and(|delivered| delivered.is_ok())
    }

    pub(crate) fn apply_load_error(&self, message: String, cx: &mut App) -> bool {
        let view = self.view.clone();
        self.window
            .update(cx, |_root, _window, cx| {
                view.update(cx, |editor, cx| editor.apply_load_error(message, cx))
            })
            .is_ok_and(|delivered| delivered.is_ok())
    }
}

/// Where a save's outcome goes: the editor that sent it, in its own window.
pub(crate) struct CoordinatorDetailsSaveReply {
    view: WeakEntity<GpuiCoordinatorDetailsModalWindow>,
    window: AnyWindowHandle,
}

impl CoordinatorDetailsSaveReply {
    /// Hands the outcome to the editor: success closes it, a failure shows the message and keeps
    /// the edits. False when the editor is gone (cancelled meanwhile).
    pub(crate) fn finish(self, result: Result<(), String>, cx: &mut App) -> bool {
        let view = self.view;
        self.window
            .update(cx, |_root, window, cx| {
                view.update(cx, |editor, cx| editor.finish_save(result, window, cx))
            })
            .is_ok_and(|delivered| delivered.is_ok())
    }
}

pub(crate) enum CoordinatorDetailsModalCommand {
    SaveGoal {
        goal: Option<String>,
        instructions: Option<String>,
        reply: CoordinatorDetailsSaveReply,
    },
    SaveMemory {
        notes: Vec<String>,
        reply: CoordinatorDetailsSaveReply,
    },
    SaveOverrides {
        overrides: String,
        reply: CoordinatorDetailsSaveReply,
    },
    RetryLoad,
    Cancel,
}

pub(crate) type CoordinatorDetailsModalHost = Rc<dyn Fn(CoordinatorDetailsModalCommand, &mut App)>;

pub(crate) struct CoordinatorDetailsModalConfig {
    pub(crate) mode: CoordinatorDetailsMode,
    pub(crate) title: String,
    pub(crate) goal: String,
    pub(crate) instructions: String,
    pub(crate) notes: Vec<String>,
    /// The playbook overrides, and the note about old full copies still in use (Overrides mode).
    pub(crate) overrides: String,
    pub(crate) old_copies_note: Option<String>,
    /// Ghostex's part of the playbook the coordinator reads (`/api/readCoordinatorGuide`), or why
    /// it could not be read; `None` while still loading (Overrides mode only).
    pub(crate) guide: Option<Result<String, String>>,
    /// Opens on the read-only playbook page (the menus' View playbook rows), whose Close then
    /// closes the window rather than going back to the editor.
    pub(crate) on_playbook: bool,
    /// True when initial data is already known (cached/prefetched/demo); false on a cold open
    /// while the first read is still in flight.
    pub(crate) loaded: bool,
    /// True once the open-time server read has completed (or in static demos); Save stays
    /// disabled until `fresh_synced` is true so a cached snapshot can never overwrite newer
    /// server edits before refresh reconciles them.
    pub(crate) fresh_synced: bool,
    /// Display name of the remote computer when opening a remote coordinator, for slow-connect
    /// status copy.
    pub(crate) remote_computer_name: Option<String>,
    pub(crate) palette: ModalPalette,
}

pub(crate) struct GpuiCoordinatorDetailsModalWindow {
    host: CoordinatorDetailsModalHost,
    palette: ModalPalette,
    mode: CoordinatorDetailsMode,
    title: String,
    goal_input: Entity<InputState>,
    instructions_input: Entity<TextareaState>,
    overrides_input: Entity<TextareaState>,
    note_input: Entity<InputState>,
    goal: String,
    instructions: String,
    overrides: String,
    /// Last server-synced text values, so programmatic `set_value` refreshes never mark fields
    /// dirty regardless of whether `InputEvent::Change` fires synchronously or deferred.
    last_synced_goal: String,
    last_synced_instructions: String,
    last_synced_overrides: String,
    goal_dirty: bool,
    instructions_dirty: bool,
    overrides_dirty: bool,
    notes_dirty: bool,
    old_copies_note: Option<String>,
    guide: Option<Result<String, String>>,
    /// The read-only playbook page is open (Overrides mode).
    viewing: bool,
    /// The window opened on that page, so leaving it closes the window.
    opened_on_playbook: bool,
    note: String,
    /// Last baseline note list synced from cache or server, used for 3-way reconciliation of
    /// local additions and explicit removals when a refresh arrives.
    baseline_notes: Vec<String>,
    notes: Vec<String>,
    /// Initial data has been loaded (true immediately when opened from cache).
    loaded: bool,
    /// Open-time read has completed against gxserver; required before enabling Save.
    fresh_synced: bool,
    /// Shown only when a cold open stays unloaded past `LOADING_INDICATOR_DELAY`.
    loading_visible: bool,
    /// Monotonic counter invalidating earlier delay timers on retry or completion.
    loading_timer_gen: u64,
    /// Initial load failure while `!loaded`, or unsupported older gxserver notice.
    load_error: Option<String>,
    /// True when the remote gxserver predates playbook overrides.
    overrides_unsupported: bool,
    remote_computer_name: Option<String>,
    /// A save is on its way to gxserver; the editor waits for its answer.
    saving: bool,
    /// Why the last save was refused, shown above the buttons.
    error: Option<String>,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl GpuiCoordinatorDetailsModalWindow {
    pub(crate) fn new(
        config: CoordinatorDetailsModalConfig,
        host: CoordinatorDetailsModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let goal_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(GOAL_PLACEHOLDER)
                .default_value(config.goal.clone())
        });
        let instructions_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(INSTRUCTIONS_PLACEHOLDER)
                .default_value(config.instructions.clone())
        });
        let overrides_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(8, 14)
                .placeholder(super::new_coordinator_modal::OVERRIDES_PLACEHOLDER)
                .default_value(config.overrides.clone())
        });
        let note_input = cx.new(|cx| InputState::new(window, cx).placeholder(ADD_PLACEHOLDER));
        let subscriptions = vec![
            cx.subscribe_in(
                &goal_input,
                window,
                |this: &mut Self, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let next = input.read(cx).value().to_string();
                        if next != this.goal {
                            this.goal = next;
                            if this.goal != this.last_synced_goal {
                                this.goal_dirty = true;
                            }
                            cx.notify();
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &instructions_input,
                window,
                |this: &mut Self, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let next = input.read(cx).value().to_string();
                        if next != this.instructions {
                            this.instructions = next;
                            if this.instructions != this.last_synced_instructions {
                                this.instructions_dirty = true;
                            }
                            cx.notify();
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &overrides_input,
                window,
                |this: &mut Self, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let next = input.read(cx).value().to_string();
                        if next != this.overrides {
                            this.overrides = next;
                            if this.overrides != this.last_synced_overrides {
                                this.overrides_dirty = true;
                            }
                            cx.notify();
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &note_input,
                window,
                |this: &mut Self, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.note = input.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ),
        ];
        match config.mode {
            CoordinatorDetailsMode::Goal => {
                goal_input.update(cx, |input, cx| input.focus(window, cx))
            }
            CoordinatorDetailsMode::Memory => {
                note_input.update(cx, |input, cx| input.focus(window, cx))
            }
            CoordinatorDetailsMode::Overrides => {
                overrides_input.update(cx, |input, cx| input.focus(window, cx))
            }
        }
        let opened_on_playbook =
            config.on_playbook && config.mode == CoordinatorDetailsMode::Overrides;
        let focus_handle = cx.focus_handle();
        if opened_on_playbook {
            focus_handle.focus(window, cx);
        }
        let mut this = Self {
            host,
            palette: config.palette,
            mode: config.mode,
            title: config.title,
            goal_input,
            instructions_input,
            overrides_input,
            note_input,
            last_synced_goal: config.goal.clone(),
            last_synced_instructions: config.instructions.clone(),
            last_synced_overrides: config.overrides.clone(),
            goal: config.goal,
            instructions: config.instructions,
            overrides: config.overrides,
            goal_dirty: false,
            instructions_dirty: false,
            overrides_dirty: false,
            notes_dirty: false,
            old_copies_note: config.old_copies_note,
            guide: config.guide.map(|guide| {
                guide.map(|text| super::new_coordinator_modal::guide_ghostex_part(&text))
            }),
            viewing: opened_on_playbook,
            opened_on_playbook,
            note: String::new(),
            baseline_notes: if config.loaded {
                config.notes.clone()
            } else {
                Vec::new()
            },
            notes: config.notes,
            loaded: config.loaded,
            fresh_synced: config.fresh_synced,
            loading_visible: false,
            loading_timer_gen: 0,
            load_error: None,
            overrides_unsupported: false,
            remote_computer_name: config.remote_computer_name,
            saving: false,
            error: None,
            fit: ModalFit::fixed(),
            focus_handle,
            _subscriptions: subscriptions,
        };
        if !this.loaded {
            this.schedule_loading_indicator(cx);
        }
        this
    }

    fn schedule_loading_indicator(&mut self, cx: &mut Context<Self>) {
        self.loading_timer_gen = self.loading_timer_gen.wrapping_add(1);
        let timer_gen = self.loading_timer_gen;
        self.loading_visible = false;
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(LOADING_INDICATOR_DELAY)
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.loading_timer_gen == timer_gen && !this.loaded && this.load_error.is_none()
                {
                    this.loading_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Quietly merges fresh coordinator details in place without ever clobbering active user
    /// edits, typed drafts, removals, or an in-flight save. Reconciles notes on both cold and
    /// warm refreshes using 3-way set merge against `baseline_notes`.
    pub(crate) fn apply_details_refresh(
        &mut self,
        details: CoordinatorDetailsRefresh,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.loaded = true;
        self.fresh_synced = true;
        self.loading_visible = false;
        self.loading_timer_gen = self.loading_timer_gen.wrapping_add(1);
        self.load_error = None;
        if !details.title.trim().is_empty() {
            self.title = details.title;
        }
        if !self.saving {
            if !self.goal_dirty && self.goal != details.goal {
                self.last_synced_goal = details.goal.clone();
                self.goal = details.goal.clone();
                self.goal_input
                    .update(cx, |input, cx| input.set_value(details.goal, window, cx));
            }
            if !self.instructions_dirty && self.instructions != details.instructions {
                self.last_synced_instructions = details.instructions.clone();
                self.instructions = details.instructions.clone();
                self.instructions_input.update(cx, |input, cx| {
                    input.set_value(details.instructions, window, cx)
                });
            }
            if self.notes_dirty {
                // Reconcile local additions and explicit removals against the previous baseline
                // so neither user edits nor newly added server notes are lost.
                let removed: Vec<String> = self
                    .baseline_notes
                    .iter()
                    .filter(|base| !self.notes.iter().any(|cur| cur.eq_ignore_ascii_case(base)))
                    .cloned()
                    .collect();
                let added: Vec<String> = self
                    .notes
                    .iter()
                    .filter(|cur| {
                        !self
                            .baseline_notes
                            .iter()
                            .any(|base| base.eq_ignore_ascii_case(cur))
                    })
                    .cloned()
                    .collect();
                let mut merged: Vec<String> = details
                    .notes
                    .iter()
                    .filter(|inc| !removed.iter().any(|rem| rem.eq_ignore_ascii_case(inc)))
                    .cloned()
                    .collect();
                for note in added {
                    if !merged
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(&note))
                    {
                        merged.push(note);
                    }
                }
                self.notes = merged;
            } else if self.notes != details.notes {
                self.notes = details.notes.clone();
            }
            self.baseline_notes = details.notes;
        }
        cx.notify();
    }

    /// Quietly merges fresh playbook overrides and read-only guide without clobbering active edits.
    pub(crate) fn apply_playbook_refresh(
        &mut self,
        playbook: CoordinatorPlaybookRefresh,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.loaded = true;
        self.fresh_synced = true;
        self.loading_visible = false;
        self.loading_timer_gen = self.loading_timer_gen.wrapping_add(1);
        if !playbook.supported {
            self.overrides_unsupported = true;
            self.load_error = Some(
                "Update Ghostex on that computer. Its Ghostex is older than playbook overrides."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        self.overrides_unsupported = false;
        self.load_error = None;
        self.old_copies_note = playbook.old_copies_note;
        if let Some(guide) = playbook.guide
            && (guide.is_ok() || !matches!(self.guide, Some(Ok(_))))
        {
            self.guide =
                Some(guide.map(|text| super::new_coordinator_modal::guide_ghostex_part(&text)));
        }
        if !self.saving && !self.overrides_dirty && self.overrides != playbook.overrides {
            self.last_synced_overrides = playbook.overrides.clone();
            self.overrides = playbook.overrides.clone();
            self.overrides_input.update(cx, |input, cx| {
                input.set_value(playbook.overrides, window, cx)
            });
        }
        cx.notify();
    }

    /// Records a load error while the open-time sync has not yet succeeded. When cached data is
    /// already shown, cached content stays visible alongside the error and Retry action so the
    /// user can still read and retry without an unconditional stale overwrite.
    pub(crate) fn apply_load_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.loading_visible = false;
        self.loading_timer_gen = self.loading_timer_gen.wrapping_add(1);
        if !self.fresh_synced {
            self.load_error = Some(message);
            cx.notify();
        }
    }

    fn retry_load(&mut self, cx: &mut Context<Self>) {
        self.load_error = None;
        self.overrides_unsupported = false;
        if !self.loaded {
            self.schedule_loading_indicator(cx);
        }
        cx.notify();
        (self.host)(CoordinatorDetailsModalCommand::RetryLoad, cx);
    }

    fn loading_message(&self) -> String {
        if let Some(computer) = self
            .remote_computer_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            match self.mode {
                CoordinatorDetailsMode::Memory => format!("Loading notes from {computer}…"),
                CoordinatorDetailsMode::Goal => format!("Loading details from {computer}…"),
                CoordinatorDetailsMode::Overrides => format!("Loading playbook from {computer}…"),
            }
        } else {
            match self.mode {
                CoordinatorDetailsMode::Memory => "Loading notes…".to_string(),
                CoordinatorDetailsMode::Goal => "Loading details…".to_string(),
                CoordinatorDetailsMode::Overrides => "Loading playbook…".to_string(),
            }
        }
    }

    fn render_loading_row(&self) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .items_center()
            .gap(px(8.0))
            .py(px(6.0))
            .child(modal_spinner(p.muted))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.muted)
                    .child(self.loading_message()),
            )
            .into_any_element()
    }

    fn close_window_and_send(
        &mut self,
        command: CoordinatorDetailsModalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_window();
        (self.host)(command, cx);
    }

    /// Opens or leaves the read-only playbook page; leaving it puts the cursor back in the
    /// overrides.
    pub(crate) fn set_viewing(
        &mut self,
        viewing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.viewing = viewing;
        self.opened_on_playbook &= viewing;
        if viewing {
            self.focus_handle.focus(window, cx);
        } else {
            self.overrides_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window_and_send(CoordinatorDetailsModalCommand::Cancel, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.loaded || !self.fresh_synced || self.overrides_unsupported {
            return;
        }
        let reply = CoordinatorDetailsSaveReply {
            view: cx.entity().downgrade(),
            window: window.window_handle(),
        };
        let command = match self.mode {
            CoordinatorDetailsMode::Goal => {
                let goal = self.goal_dirty.then(|| self.goal.trim().to_string());
                let instructions = self
                    .instructions_dirty
                    .then(|| self.instructions.trim().to_string());
                if goal.is_none() && instructions.is_none() {
                    self.cancel(window, cx);
                    return;
                }
                CoordinatorDetailsModalCommand::SaveGoal {
                    goal,
                    instructions,
                    reply,
                }
            }
            CoordinatorDetailsMode::Memory => {
                // A note typed but not added yet is saved too, rather than dropped silently.
                self.add_note(window, cx);
                CoordinatorDetailsModalCommand::SaveMemory {
                    notes: self.notes.clone(),
                    reply,
                }
            }
            CoordinatorDetailsMode::Overrides => CoordinatorDetailsModalCommand::SaveOverrides {
                overrides: self.overrides.trim().to_string(),
                reply,
            },
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        (self.host)(command, cx);
    }

    /// The answer to a save: success closes the editor, a refusal keeps it open with the message.
    fn finish_save(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => window.remove_window(),
            Err(message) => {
                self.saving = false;
                self.error = Some(message);
                cx.notify();
            }
        }
    }

    fn add_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.note.split_whitespace().collect::<Vec<_>>().join(" ");
        if note.is_empty() {
            return;
        }
        if !self
            .notes
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&note))
        {
            self.notes.push(note);
            self.notes_dirty = true;
        }
        self.note.clear();
        self.note_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn remove_note(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.notes.len() {
            self.notes.remove(index);
            self.notes_dirty = true;
            cx.notify();
        }
    }

    /// Enter adds the typed note in Memory and saves from the goal; in the instructions it is a
    /// newline, and Cmd/Ctrl+Enter saves from anywhere.
    fn on_enter_action(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewing {
            cx.stop_propagation();
            return;
        }
        let in_instructions = self
            .instructions_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            || self
                .overrides_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        if in_instructions && !action.secondary {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        let in_note = self.note_input.read(cx).focus_handle(cx).is_focused(window);
        if in_note && !action.secondary {
            self.add_note(window, cx);
            return;
        }
        self.save(window, cx);
    }

    fn on_escape_action(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.viewing && !self.opened_on_playbook {
            self.set_viewing(false, window, cx);
            return;
        }
        self.cancel(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewing {
            if event.keystroke.key == "escape" {
                self.on_escape_action(&Escape, window, cx);
            }
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" if !event.is_held => self.save(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_goal_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut body = v_flex().w_full().flex_1().min_h_0().gap(px(16.0));
        if !self.loaded && self.loading_visible {
            body = body.child(self.render_loading_row());
        }
        body.child(
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(modal_section_title(&p, FIELD_GOAL))
                .child(modal_text_input(&p, &self.goal_input, false, window, cx)),
        )
        .child(
            v_flex()
                .w_full()
                .flex_1()
                .min_h_0()
                .gap(px(8.0))
                .child(modal_section_title(&p, FIELD_INSTRUCTIONS))
                .child(modal_text_area(
                    &p,
                    &self.instructions_input,
                    None,
                    false,
                    window,
                    cx,
                ))
                .child(modal_hint(
                    &p,
                    "Every thread it starts from now on gets the goal and these instructions with its task.",
                )),
        )
        .into_any_element()
    }

    fn render_overrides_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut body = v_flex().w_full().gap(px(8.0));
        if !self.loaded && self.loading_visible {
            body = body.child(self.render_loading_row());
        }
        body = body
            .child(modal_text_area(
                &p,
                &self.overrides_input,
                None,
                false,
                window,
                cx,
            ))
            .child(modal_hint(&p, super::new_coordinator_modal::OVERRIDES_HINT));
        if let Some(note) = &self.old_copies_note {
            body = body.child(modal_hint(&p, note.clone()));
        }
        body.into_any_element()
    }

    fn render_memory_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut list = v_flex()
            .id("coordinator-memory-notes")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(6.0));
        if !self.loaded {
            if self.loading_visible {
                list = list.child(self.render_loading_row());
            }
        } else if self.notes.is_empty() {
            list = list.child(modal_hint(
                &p,
                "No notes yet. The coordinator saves the lasting preferences you confirm, and you can add one below.",
            ));
        }
        for (index, note) in self.notes.iter().enumerate() {
            list = list.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(hsla(p.raised))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(20.0))
                            .text_size(px(13.0))
                            .text_color(p.muted)
                            .child(format!("{}.", index + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.5))
                            .text_color(p.foreground)
                            .child(crate::app::screenshot_mode::masked_string(note.clone())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "coordinator-memory-remove-{index}"
                            )))
                            .role(gpui::Role::Button)
                            .aria_label(SharedString::from(format!("Remove note {}", index + 1)))
                            .flex_shrink_0()
                            .size(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |this| this.bg(hsla(p.raised_hover)))
                            .on_press(cx, move |this: &mut Self, _window, cx| {
                                this.remove_note(index, cx)
                            })
                            .child(modal_icon("modals/kit/x.svg", 14.0, p.muted)),
                    ),
            );
        }
        let add = modal_action_button(
            &p,
            "coordinator-memory-add",
            ADD,
            None,
            ModalButtonTone::Neutral,
            self.note.trim().is_empty(),
            |this, window, cx| this.add_note(window, cx),
            cx,
        );
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .gap(px(12.0))
            .child(list)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(modal_text_input(
                        &p,
                        &self.note_input,
                        false,
                        window,
                        cx,
                    )))
                    .child(div().flex_shrink_0().w(px(88.0)).child(add)),
            )
            .child(modal_hint(
                &p,
                "The coordinator passes on the notes a thread needs when it briefs it.",
            ))
            .into_any_element()
    }

    /// The read-only playbook page: Ghostex's part, then the overrides as last saved.
    fn render_playbook_view(&self) -> Vec<AnyElement> {
        let p = self.palette;
        let colors = super::new_coordinator_modal::PlaybookViewColors {
            light: p.light,
            foreground: p.foreground,
            muted: p.muted,
            panel: p.panel,
            hairline: p.hairline,
            destructive: p.destructive,
        };
        let body = if self.guide.is_none() && !self.loaded {
            if self.loading_visible {
                self.render_loading_row()
            } else {
                div().into_any_element()
            }
        } else {
            super::new_coordinator_modal::playbook_view_body(
                colors,
                "coordinator-details-playbook-view",
                self.guide.as_ref(),
                &self.overrides,
            )
        };
        vec![
            modal_header(
                &p,
                super::new_coordinator_modal::PLAYBOOK_VIEW_TITLE,
                Some(super::new_coordinator_modal::PLAYBOOK_VIEW_DESCRIPTION),
            ),
            div()
                .id("coordinator-details-playbook-view-scroll")
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body)
                .into_any_element(),
        ]
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let show_retry = !self.fresh_synced && self.load_error.is_some();
        if self.viewing {
            let back = if self.opened_on_playbook {
                modal_action_button(
                    &p,
                    "coordinator-details-playbook-close",
                    "Close",
                    None,
                    ModalButtonTone::Neutral,
                    false,
                    |this, window, cx| this.cancel(window, cx),
                    cx,
                )
            } else {
                modal_action_button(
                    &p,
                    "coordinator-details-playbook-back",
                    "Back",
                    None,
                    ModalButtonTone::Neutral,
                    false,
                    |this, window, cx| this.set_viewing(false, window, cx),
                    cx,
                )
            };
            let action = if show_retry {
                modal_action_button(
                    &p,
                    "coordinator-details-retry",
                    TRY_AGAIN,
                    None,
                    ModalButtonTone::Primary,
                    false,
                    |this, _window, cx| this.retry_load(cx),
                    cx,
                )
            } else {
                modal_action_button(
                    &p,
                    "coordinator-details-playbook-edit",
                    super::new_coordinator_modal::EDIT_OVERRIDES,
                    None,
                    ModalButtonTone::Primary,
                    !self.loaded || self.overrides_unsupported,
                    |this, window, cx| this.set_viewing(false, window, cx),
                    cx,
                )
            };
            return h_flex()
                .w_full()
                .gap(px(8.0))
                .child(div().flex_1())
                .child(h_flex().w(px(96.0)).child(back))
                .child(h_flex().w(px(140.0)).child(action))
                .into_any_element();
        }
        let cancel = modal_action_button(
            &p,
            "coordinator-details-cancel",
            CANCEL,
            None,
            ModalButtonTone::Neutral,
            false,
            |this, window, cx| this.cancel(window, cx),
            cx,
        );
        let primary = if show_retry {
            modal_action_button(
                &p,
                "coordinator-details-retry",
                TRY_AGAIN,
                None,
                ModalButtonTone::Primary,
                false,
                |this, _window, cx| this.retry_load(cx),
                cx,
            )
        } else {
            modal_action_button(
                &p,
                "coordinator-details-save",
                if self.saving { SAVING } else { SAVE },
                None,
                ModalButtonTone::Primary,
                self.saving || !self.loaded || !self.fresh_synced || self.overrides_unsupported,
                |this, window, cx| this.save(window, cx),
                cx,
            )
        };
        if self.mode != CoordinatorDetailsMode::Overrides
            || (self.loaded && self.guide.is_none())
            || self.overrides_unsupported
        {
            return modal_footer(vec![cancel, primary]);
        }
        // View playbook on the left, Cancel and Save on the right.
        let view = modal_action_button(
            &p,
            "coordinator-details-playbook-view",
            super::new_coordinator_modal::VIEW_PLAYBOOK,
            None,
            ModalButtonTone::Neutral,
            self.saving || !self.loaded,
            |this, window, cx| this.set_viewing(true, window, cx),
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(8.0))
            .child(h_flex().w(px(132.0)).child(view))
            .child(div().flex_1())
            .child(h_flex().w(px(96.0)).child(cancel))
            .child(h_flex().w(px(96.0)).child(primary))
            .into_any_element()
    }
}

impl Render for GpuiCoordinatorDetailsModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let (title, body) = match self.mode {
            CoordinatorDetailsMode::Goal => (GOAL_TITLE, self.render_goal_body(window, cx)),
            CoordinatorDetailsMode::Memory => (MEMORY_TITLE, self.render_memory_body(window, cx)),
            CoordinatorDetailsMode::Overrides => {
                (OVERRIDES_TITLE, self.render_overrides_body(window, cx))
            }
        };
        let description = match self.mode {
            CoordinatorDetailsMode::Goal => format!(
                "What {} works toward, and the rules its threads follow.",
                self.title
            ),
            CoordinatorDetailsMode::Memory => format!(
                "Lasting preferences, decisions and pitfalls {} remembers.",
                self.title
            ),
            CoordinatorDetailsMode::Overrides => {
                super::new_coordinator_modal::OVERRIDES_DESCRIPTION.to_string()
            }
        };
        let mut content = if self.viewing {
            self.render_playbook_view()
        } else {
            vec![modal_header(&p, title, Some(description)), body]
        };
        if let Some(error) = self.error.as_ref().or(self.load_error.as_ref()) {
            content.push(modal_error(&p, error.clone()));
        }
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-coordinator-details-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
        .capture_action(cx.listener(Self::on_enter_action))
        .capture_action(cx.listener(Self::on_escape_action))
    }
}

impl ModalCornerClose for GpuiCoordinatorDetailsModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }
}
