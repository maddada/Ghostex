//! The live terminal of every island that shows one: attached when it first comes on screen, let go
//! a while after it was last seen, as a tab of today's window is, and attached again when it is
//! back. Everything else that has to do with a terminal (paste, links, search, attachments, the
//! prompt editor) is today's window's own code, which finds it by the id the island's session has
//! there (`shell_id`).

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_gx_core::protocol::LifecycleState;
use ghostex_gx_core::{MachineId, SessionKey};
use ghostex_islands_core::ContentId;
use gpui::{App, AppContext as _, Context, Entity, Focusable as _, Task, Window};

use super::Islands;
use super::chats::{content_id, shell_id, workspace_key};
use super::stage::IslandsStage;
use super::terminal_pane::{Search, Shows, TerminalPane};
use super::typed_early::TypedEarly;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::GpuiGxserverRpcError;
use crate::app::helpers::manage_docs::terminal_host_shims::*;
use crate::app::helpers::os_cli::folder_stats_and_zmx::*;
use crate::app::helpers::project::attach_terminal::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::cloud_box_attach::*;
use crate::app::helpers::remote::ssh_process::*;
use crate::app::helpers::remote::types::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::launch_payload::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::runtime_state::*;
use crate::app::native_chat::start_failure_card::StartFailurePane;
use crate::app::terminal_sync::gpui_engine_terminal_sync::gpui_terminal_engine_config;
use crate::app::terminal_sync::{GpuiTerminalViewerOwner, GpuiTerminalViewerRecipe};
use crate::prelude::*;
use crate::shared_settings;
use crate::terminal_element;
use crate::terminal_gpui_engine::{self, GpuiEngineTerminalRecord};

/// How soon to look again at a terminal that could not be let go yet.
const BUSY_WAIT: Duration = Duration::from_secs(2);
/// The overview draws one new card a frame.
const PICTURED_BY: Duration = Duration::from_millis(100);

pub(crate) struct IslandTerminal {
    pane: Entity<TerminalPane>,
    state: Attachment,
    /// How to attach, once known.
    recipe: Option<GpuiTerminalViewerRecipe>,
    /// Typed into the first terminal attached to a session that was made for this.
    first_input: Option<String>,
    /// Its session's own zmx name, on this computer.
    zmx_name: Option<String>,
    remote: bool,
    /// What the ssh in `recipe` reads its password with.
    askpass: Option<GpuiRemoteAskpassScript>,
    shown: bool,
    /// When it was last on screen.
    seen: Instant,
    /// Its computer's list has its session.
    listed: bool,
    asleep: bool,
    /// It was asked back from sleep.
    intent: GpuiLocalWorkspaceAttachIntent,
    /// Made here a moment ago and not seen running yet. Until its program runs its row says that it
    /// sleeps, and one that sleeps gets no keyboard.
    starting: bool,
    /// The card that says why it has `Ended`, when it could not be attached.
    pub(super) refused: Option<StartFailurePane>,
    pub(super) typed_early: TypedEarly,
}

enum Attachment {
    Idle,
    /// The session's computer is asked how to.
    Asking(#[expect(dead_code, reason = "dropped to stop waiting")] Task<()>),
    Live(GpuiEngineTerminalRecord),
    /// The process is over, or there was no way to it. Only the user tries again.
    Ended,
}

/// What a session's computer answered.
struct Way {
    command: String,
    working_directory: Option<String>,
    env_vars: Vec<(String, String)>,
    first_input: Option<String>,
    zmx_name: Option<String>,
    askpass: Option<GpuiRemoteAskpassScript>,
}

impl From<GpuiLocalWorkspaceAttachTerminalPlan> for Way {
    fn from(plan: GpuiLocalWorkspaceAttachTerminalPlan) -> Self {
        let made_now = plan.persistence_session_created == Some(true)
            && plan.startup_text_disposition.as_deref() == Some("queueAfterTerminalReady");
        Self {
            command: plan.attach_command,
            working_directory: plan.working_directory,
            env_vars: Vec::new(),
            first_input: plan.startup_text.filter(|_| made_now),
            zmx_name: plan.zmx_name,
            askpass: None,
        }
    }
}

impl From<GpuiRemoteAttachTerminalPlan> for Way {
    fn from(plan: GpuiRemoteAttachTerminalPlan) -> Self {
        Self {
            command: plan.terminal_command,
            working_directory: None,
            env_vars: gpui_remote_ssh_terminal_environment(plan.askpass.as_ref()),
            first_input: None,
            zmx_name: None,
            askpass: plan.askpass,
        }
    }
}

impl IslandTerminal {
    pub(super) fn record(&self) -> Option<&GpuiEngineTerminalRecord> {
        match &self.state {
            Attachment::Live(record) => Some(record),
            _ => None,
        }
    }

    fn is_zmx_client(&self) -> bool {
        self.remote || self.zmx_name.is_some()
    }

    fn sleeps(&self) -> bool {
        self.asleep && self.intent == GpuiLocalWorkspaceAttachIntent::Attach
    }

    /// Nothing is attached, and what was known about attaching is not good any more.
    fn forget(&mut self, state: Attachment) {
        self.state = state;
        self.refused = None;
        self.recipe = None;
        self.first_input = None;
    }
}

impl Islands {
    pub(crate) fn terminal_records_mut(
        &mut self,
    ) -> impl Iterator<Item = &mut GpuiEngineTerminalRecord> {
        let terminals = self.terminals.values_mut();
        terminals.filter_map(|terminal| match &mut terminal.state {
            Attachment::Live(record) => Some(record),
            _ => None,
        })
    }

    pub(crate) fn terminal_osc_states(
        &self,
    ) -> &HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState> {
        &self.terminal_osc_states
    }

    pub(crate) fn terminal_osc_states_mut(
        &mut self,
    ) -> &mut HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState> {
        &mut self.terminal_osc_states
    }

    pub(crate) fn terminals_and_osc_states(
        &mut self,
    ) -> (
        impl Iterator<Item = &GpuiEngineTerminalRecord>,
        &mut HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState>,
    ) {
        let records = self.terminals.values().filter_map(IslandTerminal::record);
        (records, &mut self.terminal_osc_states)
    }
}

/// An island's terminal never changes its runtime id: a new one only gets a new view.
fn runtime_id(shell: TerminalSessionId) -> AgentsTerminalRuntimeSessionId {
    AgentsTerminalRuntimeSessionId(shell.0)
}

impl GhostexGpuiApp {
    fn island_terminal(&self, shell: TerminalSessionId) -> Option<&IslandTerminal> {
        self.islands.terminals.get(&content_id(shell)?)
    }

    pub(super) fn island_terminal_mut(
        &mut self,
        shell: TerminalSessionId,
    ) -> Option<&mut IslandTerminal> {
        self.islands.terminals.get_mut(&content_id(shell)?)
    }

    pub(crate) fn island_terminal_record(
        &self,
        shell: TerminalSessionId,
    ) -> Option<&GpuiEngineTerminalRecord> {
        self.island_terminal(shell)?.record()
    }

    pub(crate) fn island_terminal_records(
        &self,
    ) -> impl Iterator<Item = &GpuiEngineTerminalRecord> {
        let terminals = self.islands.terminals.values();
        terminals.filter_map(IslandTerminal::record)
    }

    pub(crate) fn island_terminal_osc_states_mut(
        &mut self,
    ) -> &mut HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState> {
        &mut self.islands.terminal_osc_states
    }

    pub(crate) fn island_terminal_is_zmx_client(&self, shell: TerminalSessionId) -> bool {
        self.island_terminal(shell)
            .is_some_and(IslandTerminal::is_zmx_client)
    }

    /// Its session runs in this computer's own zmx (wmx on Windows).
    pub(crate) fn island_terminal_is_on_local_zmx(&self, shell: TerminalSessionId) -> bool {
        self.island_terminal(shell)
            .is_some_and(|terminal| !terminal.remote && terminal.zmx_name.is_some())
    }

    pub(crate) fn remember_island_terminal_recipe(
        &mut self,
        shell: TerminalSessionId,
        recipe: GpuiTerminalViewerRecipe,
    ) {
        if let Some(terminal) = self.island_terminal_mut(shell) {
            terminal.recipe = Some(recipe);
        }
    }

    /// Attaches a terminal that was let go while it was out of sight, before it is on screen again.
    pub(super) fn attach_island_terminal_again(
        &mut self,
        shell: TerminalSessionId,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.island_terminal_mut(shell) else {
            return;
        };
        let let_go = matches!(terminal.state, Attachment::Idle) && terminal.recipe.is_some();
        if let_go && !terminal.sleeps() {
            terminal.seen = Instant::now();
            if let Some(id) = content_id(shell) {
                self.start_island_terminal(id, cx);
            }
        }
    }

    /// The focused island's session while it shows its terminal.
    pub(crate) fn focused_island_terminal(&self) -> Option<TerminalSessionId> {
        let shell = self.islands_focused_shell_session()?;
        self.island_terminal(shell).map(|_| shell)
    }

    /// The focused island's terminal got the keyboard on the way and has not been drawn since, so
    /// what is typed reaches the window's root instead.
    pub(crate) fn island_terminal_hears_no_letters(&self, cx: &App) -> bool {
        self.focused_island_terminal()
            .and_then(|shell| self.island_terminal(shell))
            .is_some_and(|terminal| !terminal.pane.read(cx).painted_focused())
    }

    pub(crate) fn islands_keyboard_owner(&self) -> ShellKeyboardOwner {
        if self.islands_covered() {
            return ShellKeyboardOwner::GpuiViewPanelSurface;
        }
        if let Some(owner) = self.island_page_keyboard_owner() {
            return owner;
        }
        if let Some(owner) = self.island_view_keyboard_owner() {
            return owner;
        }
        if let Some(card) = self.island_start_failure_focus() {
            return ShellKeyboardOwner::StartFailure(card);
        }
        let Some(shell) = self.islands_focused_shell_session() else {
            return ShellKeyboardOwner::Nothing;
        };
        let Some(terminal) = self.island_terminal(shell) else {
            return ShellKeyboardOwner::ChatComposer(shell);
        };
        match &terminal.state {
            Attachment::Live(record) => ShellKeyboardOwner::EngineTerminal {
                target: GpuiEngineTerminalEventTarget::Agents(shell),
                view: record.view.clone(),
                session_id: Some(shell),
            },
            Attachment::Idle if terminal.sleeps() => ShellKeyboardOwner::Nothing,
            Attachment::Idle | Attachment::Asking(_) => ShellKeyboardOwner::TerminalMounting,
            Attachment::Ended => ShellKeyboardOwner::Nothing,
        }
    }

    /// The open search field of an island's terminal has the keyboard.
    pub(crate) fn island_search_field_focused(
        &self,
        target: GpuiEngineTerminalEventTarget,
        window: &Window,
        cx: &App,
    ) -> bool {
        let GpuiEngineTerminalEventTarget::Agents(shell) = target else {
            return false;
        };
        self.is_island_shell_session(shell)
            && self
                .terminal_search_inputs
                .get(&runtime_id(shell))
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// The search of an island's terminal was closed: the keyboard goes back into that terminal.
    /// Returns whether it was one.
    pub(crate) fn focus_island_terminal_of_search(
        &mut self,
        runtime: AgentsTerminalRuntimeSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shell = TerminalSessionId(runtime.0);
        let Some(record) = self.island_terminal_record(shell) else {
            return false;
        };
        let view = record.view.clone();
        let target = GpuiEngineTerminalEventTarget::Agents(shell);
        self.focus_gpui_engine_terminal_view(target, &view, window, cx);
        true
    }

    /// The keyboard goes back into the terminal that had it last, if an island still shows it.
    pub(super) fn focus_last_island_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(GpuiEngineTerminalEventTarget::Agents(shell)) = self.last_keyboard_terminal else {
            return;
        };
        if self.island_terminal(shell).is_none() {
            return;
        }
        let Some(id) = content_id(shell) else {
            return;
        };
        self.islands_uncover();
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| stage.focus_content(id, cx));
        self.islands_reconcile(cx);
        self.islands_hand_over_keyboard();
        cx.notify();
    }

    /// The pointer went down in an island's terminal.
    pub(super) fn press_island_terminal(
        &mut self,
        shell: TerminalSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.island_terminal(shell) else {
            return;
        };
        let Some(record) = terminal.record() else {
            return;
        };
        let (view, zmx_name) = (record.view.clone(), terminal.zmx_name.clone());
        if content_id(shell).is_some_and(|id| self.is_popped_out(id)) {
            // The keyboard of its popup, and not the main window's.
            window.focus(&view.focus_handle(cx), cx);
            // Or the popup's root takes it as the press reaches it.
            window.prevent_default();
        } else {
            let target = GpuiEngineTerminalEventTarget::Agents(shell);
            self.focus_gpui_engine_terminal_view(target, &view, window, cx);
        }
        // As a press in today's window does; only a size that is shown may be passed on.
        if !view.read(cx).zmx_visible_announce_pending() {
            let (cols, rows) = view.read(cx).model().size();
            gpui_spawn_zmx_refresh_if_stale_process(
                zmx_name,
                Some((rows, cols)),
                "islandTerminalMouseDown",
            );
        }
    }

    /// Whether the focused island shows a terminal that sleeps, which a key wakes.
    pub(super) fn wake_focused_island_terminal(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(shell) = self.focused_island_terminal() else {
            return false;
        };
        if !self
            .island_terminal(shell)
            .is_some_and(IslandTerminal::sleeps)
        {
            return false;
        }
        self.wake_island_terminal(shell, cx);
        true
    }

    pub(super) fn wake_island_terminal(
        &mut self,
        shell: TerminalSessionId,
        cx: &mut Context<Self>,
    ) {
        self.wake_island_terminal_with_intent(shell, GpuiLocalWorkspaceAttachIntent::Wake, cx);
    }

    pub(super) fn wake_island_terminal_with_intent(
        &mut self,
        shell: TerminalSessionId,
        intent: GpuiLocalWorkspaceAttachIntent,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.island_terminal_mut(shell) else {
            return;
        };
        if matches!(terminal.state, Attachment::Live(_)) {
            return;
        }
        terminal.intent = intent;
        self.remount_island_terminal(shell, cx);
    }

    /// Retry on the card of a terminal that is gone. A session that still runs is only attached to.
    pub(super) fn retry_island_terminal(
        &mut self,
        shell: TerminalSessionId,
        cx: &mut Context<Self>,
    ) {
        if let Some(terminal) = self.island_terminal_mut(shell) {
            terminal.intent = if terminal.asleep {
                GpuiLocalWorkspaceAttachIntent::Wake
            } else {
                GpuiLocalWorkspaceAttachIntent::Attach
            };
            self.remount_island_terminal(shell, cx);
        }
    }

    /// Attaches anew, as after a Full Reload, which starts the session anew.
    pub(super) fn remount_island_terminal(
        &mut self,
        shell: TerminalSessionId,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.island_terminal_mut(shell) else {
            return;
        };
        terminal.forget(Attachment::Idle);
        self.sync_island_terminals(cx);
        if self.focused_island_terminal() == Some(shell) {
            self.islands_hand_over_keyboard();
        }
        cx.notify();
    }

    /// Lets go of the terminals whose island closed or shows the chat now.
    pub(super) fn keep_island_terminals(
        &mut self,
        open: &BTreeSet<ContentId>,
        cx: &mut Context<Self>,
    ) {
        let gone = self.islands.terminals.keys().copied();
        let gone = gone.filter(|id| !open.contains(id)).collect::<Vec<_>>();
        for id in gone {
            let Some(terminal) = self.islands.terminals.remove(&id) else {
                continue;
            };
            self.forget_island_terminal_sayings(id);
            let zmx_client = terminal.is_zmx_client();
            if let Attachment::Live(record) = terminal.state {
                // Dropping it ends its process: right for one that is the terminal itself, while a
                // zmx client is told to leave its session as it is.
                if zmx_client && Self::terminal_viewer_can_begin_retiring(&record, cx) {
                    self.retire_gpui_terminal_viewer(viewer(id), record, cx);
                }
            }
        }
    }

    /// What its program said of itself, and the search in it, go with a terminal.
    fn forget_island_terminal_sayings(&mut self, id: ContentId) {
        let runtime = runtime_id(shell_id(id));
        self.islands.terminal_osc_states.remove(&runtime);
        self.terminal_search_inputs.remove(&runtime);
    }

    pub(super) fn ensure_island_terminal(&mut self, id: ContentId, cx: &mut Context<Self>) {
        if self.islands.terminals.contains_key(&id) || self.island_is_failed_start(id) {
            return;
        }
        let Some(session) = self.islands.contents.key(id).cloned() else {
            return;
        };
        // What is typed in a terminal no message box knows of: this chat never closes by itself.
        self.gx_store_untrack_untouched_draft(&session);
        let remote = !session.machine.is_local();
        let starting = match workspace_key(&session) {
            GpuiWorkspaceTerminalSessionKey::Local(key) => self.gx_store_is_created_attach(&key),
            GpuiWorkspaceTerminalSessionKey::Remote(_) => false,
        };
        let app = cx.weak_entity();
        let busy = match self.is_popped_out(id) {
            true => Rc::default(),
            false => self.islands_stage(cx).read(cx).busy.clone(),
        };
        let terminal = IslandTerminal {
            pane: cx.new(|_| TerminalPane::new(app, shell_id(id), busy)),
            state: Attachment::Idle,
            recipe: None,
            first_input: None,
            zmx_name: None,
            remote,
            askpass: None,
            shown: false,
            seen: Instant::now(),
            listed: false,
            asleep: false,
            intent: GpuiLocalWorkspaceAttachIntent::Attach,
            starting,
            refused: None,
            typed_early: TypedEarly::default(),
        };
        self.islands.terminals.insert(id, terminal);
    }

    /// What says that a terminal keeps its size for now: the strip for its own, nothing for one in
    /// a popup.
    pub(super) fn island_terminal_slides_with(
        &mut self,
        id: ContentId,
        busy: Rc<Cell<bool>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(terminal) = self.islands.terminals.get(&id) {
            terminal
                .pane
                .update(cx, |pane, cx| pane.slide_with(busy, cx));
        }
    }

    pub(super) fn island_terminal_shown(&self, id: ContentId) -> bool {
        let terminal = self.islands.terminals.get(&id);
        terminal.is_some_and(|terminal| terminal.shown)
    }

    pub(super) fn show_island_terminals(
        &mut self,
        shown: &BTreeSet<ContentId>,
        cx: &mut Context<Self>,
    ) {
        for id in shown {
            self.ensure_island_terminal(*id, cx);
        }
        for (id, terminal) in &mut self.islands.terminals {
            let shown = shown.contains(id);
            if terminal.shown == shown {
                continue;
            }
            terminal.shown = shown;
            terminal.seen = Instant::now();
            terminal
                .pane
                .update(cx, |pane, cx| pane.set_on_screen(shown, cx));
        }
        self.sync_island_terminals(cx);
    }

    pub(super) fn island_terminal_keys_on_screen(&self) -> impl Iterator<Item = SessionKey> {
        let shown = self.islands.terminals.iter();
        let shown = shown.filter(|(id, terminal)| {
            terminal.shown && (self.islands_on() || self.is_popped_out(**id))
        });
        shown.filter_map(|(id, _)| self.islands.contents.key(*id).cloned())
    }

    /// The settings were read again, or the window's looks changed.
    pub(crate) fn notify_island_terminals(&self, cx: &mut Context<Self>) {
        for terminal in self.islands.terminals.values() {
            terminal.pane.update(cx, |_, cx| cx.notify());
        }
    }

    pub(super) fn island_terminal_pane(&self, id: ContentId) -> Option<Entity<TerminalPane>> {
        let terminal = self.islands.terminals.get(&id)?;
        Some(terminal.pane.clone())
    }

    /// Brings every terminal of the strip in line with its session and with what is on screen.
    pub(super) fn sync_island_terminals(&mut self, cx: &mut Context<Self>) {
        // A window closing beside another one detaches its terminals; that is not their sessions
        // ending.
        if self.workspace_window_closing || self.islands.terminals.is_empty() {
            return;
        }
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        let overview = stage.is_none_or(|stage| stage.scene.in_overview());
        let mut ids = stage.map(IslandsStage::nearest_first).unwrap_or_default();
        let terminals = &self.islands.terminals;
        ids.retain(|id| terminals.contains_key(id));
        let rest = terminals.keys().filter(|id| !ids.contains(id));
        ids.extend(rest.copied().collect::<Vec<_>>());
        let mut due = None::<Duration>;
        for id in ids {
            let overview = overview && !self.is_popped_out(id);
            self.follow_island_session(id, cx);
            if self.island_terminal_wants_attaching(id) {
                if !overview {
                    self.attach_island_terminal(id, cx);
                } else if let Some(wait) = self.attach_island_terminal_in_turn(id, cx) {
                    due = Some(due.map_or(wait, |due| due.min(wait)));
                }
            }
            if let Some(wait) = self.let_go_of_unseen_island_terminal(id, cx) {
                due = Some(due.map_or(wait, |due| due.min(wait)));
            }
            self.show_island_terminal_state(id, overview, cx);
        }
        self.islands.terminals_due = due.map(|wait| {
            let timer = cx.background_executor().timer(wait);
            cx.spawn(async move |app, cx| {
                timer.await;
                let _ = app.update(cx, |app, cx| app.sync_island_terminals(cx));
            })
        });
    }

    /// Its session fell asleep, woke, or its process ended.
    fn follow_island_session(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let shell = shell_id(id);
        let Some(session) = self.islands.contents.key(id) else {
            return;
        };
        let row = self.gx_store.core.presentation().session(session);
        let row = row.as_deref();
        let listed = row.is_some();
        let asleep = row.is_some_and(|row| row.lifecycle_state == LifecycleState::Sleeping);
        let naming = row.is_some_and(|row| row.is_generating_first_prompt_title);
        // Both put it to sleep and wake it again by themselves.
        let restarting = self.gx_store.reloading_sessions.contains(session)
            || self.agents_session_switching_host_mode(shell);
        let Some(terminal) = self.islands.terminals.get_mut(&id) else {
            return;
        };
        terminal.listed = listed;
        terminal.starting &= asleep || !matches!(terminal.state, Attachment::Live(_));
        let asleep = asleep && !terminal.starting;
        terminal.asleep = asleep;
        // Until its computer was asked, what the list says may be the wish and not the fact.
        if !matches!(terminal.state, Attachment::Idle | Attachment::Asking(_)) && !asleep {
            terminal.intent = GpuiLocalWorkspaceAttachIntent::Attach;
        }
        let ended = terminal
            .record()
            .is_some_and(|record| record.view.read(cx).exit_status().is_some());
        let was_live = terminal.record().is_some();
        if terminal.sleeps() {
            // Its zmx is over, so what is attached is dead or dying.
            if !matches!(terminal.state, Attachment::Idle) || terminal.recipe.is_some() {
                terminal.forget(Attachment::Idle);
            }
        } else if ended {
            terminal.forget(if restarting {
                Attachment::Idle
            } else {
                Attachment::Ended
            });
        }
        if let Some(record) = terminal.record() {
            let view = record.view.clone();
            view.update(cx, |view, cx| view.set_input_suppressed(naming, cx));
        } else if was_live {
            self.forget_island_terminal_sayings(id);
            if self.islands.focused == Some(id) {
                self.islands_hand_over_keyboard();
            }
            cx.notify();
        }
        // The answer to a paste question only finds the terminal it was asked for.
        let unanswered = self.islands.terminals.get(&id).is_some_and(|terminal| {
            terminal.record().is_none() && terminal.typed_early.waits_for_answer()
        });
        if unanswered {
            self.lose_what_came_early(id, cx);
        }
    }

    fn island_terminal_wants_attaching(&self, id: ContentId) -> bool {
        let Some(terminal) = self.islands.terminals.get(&id) else {
            return false;
        };
        let session = self.islands.contents.key(id);
        terminal.shown
            && matches!(terminal.state, Attachment::Idle)
            && !terminal.sleeps()
            // One that is not may sleep, or be on a computer that is not connected yet.
            && (terminal.listed || self.islands.contents.awaited(id))
            && !session.is_none_or(|session| self.gx_store.reloading_sessions.contains(session))
            && !self.agents_session_switching_host_mode(shell_id(id))
    }

    /// The overview may want many at once, so there one waits for the one before it, and for its
    /// first picture, which says how big it is. Returns when to look again.
    fn attach_island_terminal_in_turn(
        &mut self,
        id: ContentId,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        let mut terminals = self.islands.terminals.values();
        if terminals.any(|terminal| matches!(terminal.state, Attachment::Asking(_))) {
            return None;
        }
        let terminal = self.islands.terminals.get(&id)?;
        if terminal.pane.read(cx).room().is_none() {
            return Some(PICTURED_BY);
        }
        self.attach_island_terminal(id, cx);
        None
    }

    fn attach_island_terminal(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let known = self.islands.terminals.get(&id);
        if known.is_some_and(|terminal| terminal.recipe.is_some()) {
            self.start_island_terminal(id, cx);
            return;
        }
        let Some(session) = self.islands.contents.key(id).cloned() else {
            return;
        };
        let intent = known.map_or(GpuiLocalWorkspaceAttachIntent::Attach, |terminal| {
            terminal.intent
        });
        // A computer that is not connected yet: it is asked once it is.
        let Some(asking) = self.ask_way_to_terminal(&session, intent, cx) else {
            return;
        };
        let task = cx.spawn(async move |app, cx| {
            let way = asking.await;
            let _ = app.update(cx, |app, cx| app.island_terminal_answered(id, way, cx));
        });
        if let Some(terminal) = self.islands.terminals.get_mut(&id) {
            terminal.state = Attachment::Asking(task);
        }
    }

    fn ask_way_to_terminal(
        &self,
        session: &SessionKey,
        intent: GpuiLocalWorkspaceAttachIntent,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<Way, GpuiGxserverRpcError>>> {
        let executor = cx.background_executor();
        let MachineId::Remote(machine_id) = &session.machine else {
            let key = GpuiLocalWorkspaceSessionKey {
                project_id: session.project_id.clone(),
                session_id: session.session_id.clone(),
            };
            return Some(executor.spawn(async move {
                gpui_prepare_local_workspace_attach_terminal_plan_waiting_for_gxserver(&key, intent)
                    .map(Way::from)
            }));
        };
        let target = self.gpui_remote_gxserver_request_target(machine_id)?;
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let config = gpui_remote_attach_machine_config(settings.object(), machine_id);
        let reference = GpuiRemoteAttachSessionReference {
            remote_machine_id: machine_id.clone(),
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
        };
        Some(executor.spawn(async move {
            let config = config.ok_or_else(|| "its connection details are missing".to_string())?;
            gpui_prepare_remote_attach_terminal_plan(&config, &target, &reference, intent, true)
                .map(Way::from)
                .map_err(GpuiGxserverRpcError::from)
        }))
    }

    fn island_terminal_answered(
        &mut self,
        id: ContentId,
        way: Result<Way, GpuiGxserverRpcError>,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.islands.terminals.get_mut(&id) else {
            return;
        };
        match way {
            Ok(way) => {
                terminal.state = Attachment::Idle;
                terminal.first_input = way.first_input;
                terminal.zmx_name = way.zmx_name;
                terminal.askpass = way.askpass;
                terminal.recipe = Some(GpuiTerminalViewerRecipe {
                    runtime_session_id: runtime_id(shell_id(id)),
                    working_directory: way.working_directory,
                    command: Some(way.command),
                    env_vars: way.env_vars,
                    wait_after_command: false,
                    grid: None,
                });
            }
            Err(error) => {
                log::warn!(
                    "an island's terminal could not be attached: {}",
                    error.message
                );
                terminal.intent = GpuiLocalWorkspaceAttachIntent::Attach;
                terminal.starting = false;
                terminal.forget(Attachment::Ended);
                self.lose_what_came_early(id, cx);
                self.island_terminal_refused(id, &error, cx);
            }
        }
        self.sync_island_terminals(cx);
        cx.notify();
    }

    fn start_island_terminal(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let shell = shell_id(id);
        let Some(terminal) = self.islands.terminals.get_mut(&id) else {
            return;
        };
        let Some(recipe) = terminal.recipe.clone() else {
            return;
        };
        // `early_paste_was_read` comes back here.
        if terminal.typed_early.waits_for_clipboard() {
            return;
        }
        let first_input = terminal.first_input.take();
        let room = terminal.pane.read(cx).room();
        let settings =
            shared_settings::shared_sidebar_settings_snapshot().gpui_terminal_engine_settings();
        // Attached at the size it will be shown at, so the agent in it draws once.
        let grid = room.and_then(|room| {
            terminal_gpui_engine::register_gpui_terminal_engine_fonts(cx);
            let config = gpui_terminal_engine_config(&settings)?;
            let font = terminal_gpui_engine::gpui_engine_terminal_font_config(&config);
            Some(terminal_element::terminal_grid_in(
                &font,
                room,
                cx.text_system(),
            ))
        });
        let grid = grid
            .or(recipe.grid)
            .or(self.agents_terminal_last_shown_grid);
        let launch = AgentsTerminalExplicitLaunchPayload {
            working_directory: recipe.working_directory,
            command: recipe.command,
            env_vars: recipe.env_vars,
            initial_input: first_input,
            wait_after_command: recipe.wait_after_command,
        };
        let record = launch.validate_launch_strings().ok().and_then(|()| {
            self.spawn_gpui_engine_terminal_record(
                GpuiEngineTerminalEventTarget::Agents(shell),
                recipe.runtime_session_id,
                launch.working_directory,
                launch.command,
                launch.env_vars,
                launch.initial_input,
                launch.wait_after_command,
                grid,
                &settings,
                cx,
            )
        });
        // Kept for the tabs of today's window.
        self.agents_terminal_spawn_failures.remove(&shell);
        let Some(terminal) = self.islands.terminals.get_mut(&id) else {
            return;
        };
        match record {
            Some(record) => {
                terminal.state = Attachment::Live(record);
                self.type_what_came_early(id, cx);
            }
            None => {
                terminal.starting = false;
                terminal.forget(Attachment::Ended);
                self.lose_what_came_early(id, cx);
                let error = GpuiGxserverRpcError::from("Its process did not start.".to_string());
                self.island_terminal_refused(id, &error, cx);
            }
        }
        cx.notify();
    }

    /// Lets go of a terminal that has been out of sight for as long as a project switch keeps one.
    /// Returns when to look again at one that has not, or that something still needs.
    fn let_go_of_unseen_island_terminal(
        &mut self,
        id: ContentId,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        let terminal = self.islands.terminals.get(&id)?;
        let record = terminal.record()?;
        if terminal.shown || !terminal.is_zmx_client() || terminal.recipe.is_none() {
            return None;
        }
        // Then every terminal stays attached, to hear its bell. On Windows they always do: coming
        // back would take a PowerShell start (`agents_terminal_viewer_may_wait`).
        if cfg!(windows) || self.terminal_bell_notifications_enabled() {
            return None;
        }
        let keep = self.project_switch_keep_alive().unwrap_or_default();
        let left = keep.saturating_sub(terminal.seen.elapsed());
        if !left.is_zero() {
            return Some(left);
        }
        if record.viewer_is_pinned()
            || terminal.typed_early.waits_for_answer()
            || record.view.read(cx).model().has_pending_input()
            || self.agents_terminal_viewer_has_pending_work(shell_id(id))
            || self
                .retiring_gpui_terminal_viewers
                .contains_key(&viewer(id))
            || !Self::terminal_viewer_can_begin_retiring(record, cx)
        {
            return Some(BUSY_WAIT);
        }
        let grid = record.view.read(cx).shown_grid();
        self.agents_terminal_last_shown_grid = grid.or(self.agents_terminal_last_shown_grid);
        let terminal = self.islands.terminals.get_mut(&id)?;
        if let Some(recipe) = &mut terminal.recipe {
            recipe.grid = grid.or(recipe.grid);
        }
        let state = std::mem::replace(&mut terminal.state, Attachment::Idle);
        if let Attachment::Live(record) = state {
            self.retire_gpui_terminal_viewer(viewer(id), record, cx);
        }
        None
    }

    fn show_island_terminal_state(&self, id: ContentId, overview: bool, cx: &mut Context<Self>) {
        let Some(terminal) = self.islands.terminals.get(&id) else {
            return;
        };
        let runtime = runtime_id(shell_id(id));
        let shows = match &terminal.state {
            Attachment::Live(record) => Shows::Live(record.view.clone()),
            Attachment::Ended => match &terminal.refused {
                Some(refused) => Shows::Refused(refused.card.clone()),
                None => Shows::Gone,
            },
            Attachment::Idle if terminal.sleeps() => {
                let session = self.islands.contents.key(id);
                Shows::Asleep(session.map_or_else(String::new, |key| self.island_title(key)))
            }
            // Its card says that it loads.
            Attachment::Idle | Attachment::Asking(_) if overview => Shows::Nothing,
            Attachment::Idle if !terminal.shown => Shows::Nothing,
            Attachment::Idle | Attachment::Asking(_) => Shows::Starting,
        };
        let search = self.islands.terminal_osc_states.get(&runtime);
        let search = search
            .and_then(|state| state.search.clone())
            .filter(|_| matches!(shows, Shows::Live(_)))
            .map(|state| Search {
                state,
                input: self.terminal_search_inputs.get(&runtime).cloned(),
            });
        let claims = terminal.is_zmx_client();
        terminal
            .pane
            .update(cx, |pane, cx| pane.show(shows, claims, search, cx));
    }
}

/// How a viewer that is on its way out is known (`retiring_gpui_terminal_viewers`).
fn viewer(id: ContentId) -> GpuiTerminalViewerOwner {
    let shell = shell_id(id);
    let target = GpuiEngineTerminalEventTarget::Agents(shell);
    GhostexGpuiApp::terminal_viewer_owner(None, target, runtime_id(shell))
}
