//! Which of the two windows this one shows, and the switch between them.

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use ghostex_gx_core::sidebar_rail::{RAIL_CLASSIC_ITEM, RAIL_FLOW_ITEM, rail_kept, rail_layout};
use ghostex_gx_core::{ProjectKey, SessionKey};
use ghostex_islands_core::{ContentId, LaneId, TileId};
use ghostex_settings_catalog::built_in_extensions::ISLANDS;
use ghostex_settings_catalog::flow;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Task, Window, div,
};
use serde_json::Value;

use super::bar_buttons::AskedSlot;
use super::chats::{IslandChat, shell_id};
use super::comeback::Closed;
use super::empty_project::EmptyProjectAsked;
use super::flow::LaneBook;
use super::lanes::TakenAway;
use super::page_bar::PageAsked;
use super::pages::IslandPage;
use super::popouts::PoppedOut;
use super::saved::{self, Contents};
use super::stage::{
    AddTabAsked, CameToRest, CloseAsked, IslandsStage, KeyboardLeft, OtherViewAsked, Place,
    PopOutAsked, SlideEnded, StageChanged,
};
use super::terminals::IslandTerminal;
use super::view_menu::ViewAsked;
use super::view_pages::ViewPages;
use super::view_pane::ViewPane;
use crate::GhostexGpuiApp;
use crate::app::helpers::GpuiTerminalRuntimeOscState;
use crate::app::model::{
    AgentsTerminalRuntimeSessionId, GpuiPreferredAgentInterface, GpuiProjectSnapshot,
    GpuiViewPaneLayoutKind, PendingKeyboardHandoff, ShellFocusTarget, TerminalSessionId,
    TitlebarMode,
};
use crate::app::native_inbox::InboxPage;
use crate::app::native_sidebar::drag::SidebarDrag;
use crate::app::session_popup::SessionPopupId;
use crate::app::titlebar::open_targets_and_window_controls::built_in_extension_enabled;
use crate::app::window::toast::{GpuiAppToast, GpuiAppToastLevel};
use crate::cef;

/// How long the notice that says where Classic is stays.
const WAY_BACK_SHOWN_MS: u64 = 12_000;
/// That notice's id.
const WAY_BACK_TOAST: &str = "flow-way-back";

pub(crate) struct Islands {
    /// Islands is on in Settings, on a computer that has it.
    available: bool,
    /// This window shows Islands instead of today's window.
    on: bool,
    /// It would, but the app ended twice with a page in it.
    pub(super) kept_out: bool,
    /// The strip as it is saved. Its sessions and widths are the stage's once that is open.
    pub(super) saved: Value,
    pub(super) stage: Option<Entity<IslandsStage>>,
    pub(super) contents: Contents,
    pub(super) lanes: LaneBook,
    pub(super) chats: HashMap<ContentId, IslandChat>,
    pub(super) terminals: HashMap<ContentId, IslandTerminal>,
    pub(super) pages: HashMap<ContentId, IslandPage>,
    pub(super) views: HashMap<ContentId, Entity<ViewPane>>,
    pub(super) view_pages: ViewPages,
    /// The page of the app in the strip's place. The Inbox has `inbox`.
    pub(super) full_page: Option<crate::app::claude_web::TakeoverPage>,
    /// The last run of each terminal of Start.
    pub(super) starts: HashMap<ContentId, String>,
    /// The chats and terminals that are in a popup instead of a lane.
    pub(super) popped: HashMap<ContentId, PoppedOut>,
    /// Pages agents opened, which run in no island until the user asks to see them.
    pub(super) unseen: BTreeSet<ContentId>,
    /// What the programs in the terminals said of themselves (progress, a search), as
    /// `agents_terminal_osc_states` keeps it for the tabs.
    pub(super) terminal_osc_states:
        HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState>,
    /// Runs when a terminal out of sight may be let go of.
    pub(super) terminals_due: Option<Task<()>>,
    /// Where the sessions were that ended, the last one last.
    pub(super) closed: Vec<Closed>,
    /// The Inbox while it is in the strip's place.
    pub(super) inbox: Option<Entity<InboxPage>>,
    /// Where it is (`islands_ground_cards`).
    pub(super) inbox_ground: crate::app::element::GroundCards,
    /// The focused session, as the rest of the app was last told.
    pub(super) focused: Option<ContentId>,
    /// The session the user opened last (a click, a search, a new one), as its row in the sidebar;
    /// one they only swiped to is not.
    ///
    /// CDXC:Islands 2026-12-28 DECISION:
    /// User: "when i swipe around in flow mode we shouldn't expand/collapse based on me swiping to a particular project's lane please". Going along the strips (a swipe, the wheel, a key) opens and folds nothing in the sidebar: no project, session group or coordinator's threads. Only the highlight follows, on the folded header where the row isn't drawn; a project that the list would leave out (an old one with the Active projects star, a hidden empty one) comes in as that one line and goes again. What the user opens themselves still shows where it is.
    pub(super) opened: Option<SessionKey>,
    /// The project they unfolded or went to in the sidebar since, by its group id there.
    pub(super) opened_group: Option<String>,
    /// Where the user was when the sidebar's list last went along with them (open_rows.rs).
    pub(super) followed: Option<String>,
    /// A swipe is on its way to this chat, which is read once the strip stands there.
    pub(super) seen_at_rest: Option<SessionKey>,
    /// The last island that had the focus: it is nobody's while the overview has the keyboard.
    pub(super) last_focused: Option<ContentId>,
    /// The chats that left the strip and are kept out of sight.
    pub(super) finishing: super::finishing::FinishingChats,
    /// The strip the window last came to rest at.
    pub(super) rested_at: Option<LaneId>,
    /// The islands in the order they had the focus, the last one last.
    pub(super) by_use: Vec<ContentId>,
    /// The panes that wait for what was picked in them.
    pub(super) picked: Vec<super::picked::Picked>,
    /// The popped-out window New session was pressed in, and when (new_chat.rs).
    pub(super) left_popup: Option<(SessionPopupId, Instant)>,
    /// The focus moves without the keyboard, which the user has somewhere else.
    pub(crate) keys_stay: bool,
    /// A page an agent's `--show` opened in Flow, whose start must not take the keyboard.
    pub(crate) agent_shown_page: Option<ContentId>,
    /// The chat or terminal each lane had the focus on last, of those that count for its strip
    /// (`islands_counts_for`), and its project, which is still known once it is closed.
    pub(super) last_chats: HashMap<LaneId, (ContentId, ProjectKey)>,
    /// The agent of each project the user was with last, in whichever strip it is.
    pub(super) last_agents: HashMap<ProjectKey, ContentId>,
    /// Where words from the strip on screen go (words.rs).
    pub(super) chat_in_front: Option<ContentId>,
    /// What the views show (`view_project_snapshot`); `None` while Classic shows.
    pub(super) project: Option<GpuiProjectSnapshot>,
    pub(super) asked_slot: Option<AskedSlot>,
    /// Whose menu of New pane was opened last.
    pub(super) new_pane_menu: Option<Option<TileId>>,
    /// Classic came back and the keyboard is still with what the strip last drew.
    keyboard_left_behind: bool,
    /// The new chats that were still unused when Ghostex quit, until the strip is there.
    unused_at_quit: Vec<(SessionKey, Vec<String>)>,
}

/// Off on every system it isn't ready on (`READY_ON` in packages/settings-catalog/src/flow.rs).
fn islands_available() -> bool {
    !cfg!(ghostex_web) && built_in_extension_enabled(ISLANDS)
}

impl Islands {
    /// From the window's saved layout. A window left in Islands comes back in today's window when
    /// Islands was turned off since; the strip stays saved. One that was saved and never showed
    /// them (`null`) stays in today's window. A new one opens in them with `opens_windows`
    /// (packages/settings-catalog/src/flow.rs).
    pub(crate) fn restored(saved: Option<&Value>, opens_windows: bool) -> Self {
        let available = islands_available();
        let was_on = available && saved.map_or(opens_windows, saved::was_on);
        let mut saved = saved.cloned().unwrap_or_default();
        #[cfg(not(ghostex_web))]
        crate::app::gx_store::linked_drafts::open_chats_on_saved_computers(&mut saved);
        let kept_out = was_on && cef::flow_pages_gave_up();
        let on = was_on && !kept_out;
        let unused = saved::take_unused(&mut saved);
        Self {
            available,
            on,
            kept_out,
            saved,
            stage: None,
            contents: Contents::default(),
            lanes: LaneBook::default(),
            chats: HashMap::new(),
            terminals: HashMap::new(),
            pages: HashMap::new(),
            views: HashMap::new(),
            view_pages: ViewPages::default(),
            full_page: None,
            starts: HashMap::new(),
            popped: HashMap::new(),
            unseen: BTreeSet::new(),
            terminal_osc_states: HashMap::new(),
            terminals_due: None,
            closed: Vec::new(),
            inbox: None,
            inbox_ground: Default::default(),
            focused: None,
            opened: None,
            opened_group: None,
            followed: None,
            last_focused: None,
            seen_at_rest: None,
            finishing: Default::default(),
            rested_at: None,
            by_use: Vec::new(),
            picked: Vec::new(),
            left_popup: None,
            keys_stay: false,
            agent_shown_page: None,
            last_chats: HashMap::new(),
            last_agents: HashMap::new(),
            chat_in_front: None,
            project: None,
            asked_slot: None,
            new_pane_menu: None,
            keyboard_left_behind: false,
            // While Classic shows nothing watches them, and Flow may be opened weeks later.
            unused_at_quit: if on { unused } else { Vec::new() },
        }
    }

    /// Which of the window's two layouts is on screen: in Flow no view is open beside the chats,
    /// whichever one (`mode`) Classic was left with.
    pub(crate) fn view_pane_layout_kind(&self, mode: TitlebarMode) -> GpuiViewPaneLayoutKind {
        match self.on {
            true => GpuiViewPaneLayoutKind::Agents,
            false => GpuiViewPaneLayoutKind::for_mode(mode),
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn islands_on(&self) -> bool {
        self.islands.on
    }

    /// The rail offers the switch in a workspace window while Islands is on in Settings.
    pub(crate) fn islands_offered(&self) -> bool {
        self.islands.available && !self.is_side_panel_instance()
    }

    /// Islands in the window's saved layout; `null` in a window that never used it. One that opened
    /// in them and has no strip to save yet still says so.
    pub(crate) fn islands_saved_json(&self) -> Value {
        match &self.islands.saved {
            Value::Null if self.islands.on => serde_json::json!({ "on": true }),
            saved => saved.clone(),
        }
    }

    /// Ghostex quits, and what is saved now is the strip of the next start.
    pub(crate) fn islands_name_unused_drafts(&mut self, cx: &App) {
        if self.islands_on() {
            let unused = self.gx_store_unused_drafts(cx);
            saved::name_unused(&mut self.islands.saved, &unused);
        }
    }

    pub(crate) fn set_islands_on(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.islands.on || (on && !self.islands_offered()) {
            return;
        }
        self.capture_view_pane_layout();
        // The Inbox of the layout that goes keeps its place, but not a browser view on screen.
        for inbox in [self.inbox_takeover.clone(), self.islands.inbox.clone()] {
            if let Some(inbox) = inbox {
                inbox.update(cx, |page, cx| page.off_screen(cx));
            }
        }
        self.islands.on = on;
        self.navigation_history_layout_changed();
        self.islands_sidebar(cx);
        if on {
            // The strip has the keyboard now, not the view or page today's window left it with.
            self.set_shell_focus(ShellFocusTarget::AgentsPane(
                self.agents_workspace.focused_pane,
            ));
            #[cfg(not(target_os = "macos"))]
            if self.islands.stage.is_some() {
                self.read_island_pictures(cx);
            }
            let stage = self.islands_stage(cx);
            self.islands.lanes.back = true;
            if stage.read(cx).scene.lanes.all().next().is_none() {
                self.islands_start_with_classics_chat(cx);
            }
            self.session_popup_settle(cx);
            self.islands_reconcile(cx);
            if let Some(session) = self.islands_focused_session().cloned() {
                self.gx_store_space_stays_for(&session);
            }
            self.show_whats_new_once(cx);
        } else {
            self.islands_rest(cx);
            #[cfg(not(target_os = "macos"))]
            self.forget_island_pictures(cx);
            self.islands_reconcile(cx);
            self.islands_follow_project(cx);
            self.return_to_todays_window(cx);
            self.session_popup_settle(cx);
            self.islands.keyboard_left_behind = true;
        }
        // Every page, terminal and chat of today's window asks whether it is on screen
        // (`agents_workspace_visible`, `view_page_on_screen`), and the answer just changed.
        self.reconcile_agents_pane_surfaces(cx);
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        // What waited for the islands to stand still shows, and the strips start or stop.
        self.gx_store_flow_after_slide(cx);
        self.failed_starts_change_layout(cx);
        self.gx_store_unified_sidebar_changed(&Default::default(), cx);
        cx.notify();
    }

    /// A page that takes the whole window in Classic (Agents Hub, Claude) hides the sidebar there.
    /// Flow shows it, for the lanes, and it is hidden again on the way back to the page.
    fn islands_sidebar(&mut self, cx: &mut Context<Self>) {
        self.apply_view_pane_state(cx);
        let page = self.claude_takeover.as_ref();
        let Some(page) = page.filter(|page| !page.view().keeps_sidebar()) else {
            return;
        };
        let shown = self.islands.on && page.sidebar_before();
        if self.sidebar_collapsed == shown {
            self.toggle_gpui_sidebar_collapsed(cx);
        }
    }

    /// Whether a click on Flow's button on the rail shows Classic: in Flow, for whoever has Classic.
    /// A new user, who starts without it, stays in Flow.
    pub(crate) fn flow_button_goes_to_classic(&self) -> bool {
        self.islands.on && !crate::app::sidebar_rail::rail_item_off(RAIL_CLASSIC_ITEM)
    }

    /// The user picked Classic or Flow on the rail: this window shows it, and new windows open in it.
    pub(crate) fn choose_window_kind(&mut self, flow: bool, cx: &mut Context<Self>) {
        self.set_islands_on(flow, cx);
        if self.islands.on != flow {
            return;
        }
        if !flow {
            self.remove_gpui_app_toast(WAY_BACK_TOAST, cx);
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let settings = settings.object();
        let mut patch = serde_json::Map::new();
        if flow::opens_windows(settings) != flow {
            patch.insert(flow::OPENS_WINDOWS_KEY.to_string(), Value::Bool(flow));
        }
        // Classic's icon leaves the rail with Classic, so say once how to get back.
        let classic_off = crate::app::sidebar_rail::rail_item_off(RAIL_CLASSIC_ITEM);
        let layout = rail_layout(settings);
        let flow_in_view = layout.contains(RAIL_FLOW_ITEM)
            && rail_kept(settings, &layout).contains(RAIL_FLOW_ITEM);
        let classic_out_of_sight = classic_off || !layout.contains(RAIL_CLASSIC_ITEM);
        let shown = settings.get(flow::WAY_BACK_SHOWN_KEY) == Some(&Value::Bool(true));
        if flow && classic_out_of_sight && !shown {
            patch.insert(flow::WAY_BACK_SHOWN_KEY.to_string(), Value::Bool(true));
            let way_back = if classic_off {
                "To go back to Classic, turn off Ghostex Flow in Settings > Flow."
            } else if flow_in_view {
                "To go back to Classic, click the Flow button on the rail."
            } else {
                "To go back, open the three dots on the rail and pick Classic. If you don't see them, click the rail's arrow first."
            };
            self.say_where_classic_is(way_back, cx);
        }
        self.save_flow_settings(patch, cx);
    }

    /// Turns Flow on for this install and shows it in every window: for someone who used Ghostex
    /// before and says yes to Flow. A new install starts that way by itself
    /// (packages/settings-catalog/src/flow.rs). Nothing happens on a computer without Flow.
    pub(crate) fn turn_flow_on_for_install(&mut self, cx: &mut Context<Self>) {
        let platform = ghostex_settings_catalog::Platform::current();
        if !ghostex_settings_catalog::built_in_extensions::available_on(ISLANDS, platform) {
            return;
        }
        let mut patch = serde_json::Map::new();
        flow::turn_on_for_install(&mut patch);
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        flow::keep_classic_in_reach(settings.object(), &mut patch);
        // Said to them even if another computer of theirs heard it already.
        patch.insert(flow::WAY_BACK_SHOWN_KEY.to_string(), Value::Bool(false));
        self.save_flow_settings(patch, cx);
        let show = |app: &mut Self, cx: &mut Context<Self>| {
            app.islands_settings_changed(cx);
            // Gx Air is a window of its own kind, with its own sidebar.
            if !app.gx_air_on() {
                app.set_islands_on(true, cx);
            }
        };
        show(self, cx);
        self.update_other_workspace_windows(cx, show);
    }

    fn save_flow_settings(
        &mut self,
        patch: serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        if patch.is_empty() {
            return;
        }
        self.handle_gpui_app_modal_update_settings_patch_message(
            &serde_json::json!({ "patch": patch, "source": "rail:windowKind" }),
            cx,
        );
    }

    fn say_where_classic_is(&mut self, way_back: &'static str, cx: &mut Context<Self>) {
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: WAY_BACK_TOAST.to_string(),
                level: GpuiAppToastLevel::Info,
                title: ghostex_i18n::tr("You are in Flow").to_string(),
                description: Some(ghostex_i18n::tr(way_back).to_string()),
                copy_text: None,
                action: None,
                loading: false,
                persistent: false,
                duration_ms: WAY_BACK_SHOWN_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// The user asked for today's window for this (a page's menu).
    pub(crate) fn leave_islands_for_todays_window(&mut self, cx: &mut Context<Self>) {
        self.set_islands_on(false, cx);
    }

    /// The settings were read again: Islands may have been turned on or off.
    pub(crate) fn islands_settings_changed(&mut self, cx: &mut Context<Self>) {
        let available = islands_available();
        if self.islands.available == available {
            return;
        }
        self.islands.available = available;
        if !available {
            self.set_islands_on(false, cx);
        }
        cx.notify();
    }

    fn classics_open_session(&self) -> Option<TerminalSessionId> {
        let pane = self.agents_workspace.focused_pane;
        self.agents_workspace.active_session_in_pane(pane)
    }

    /// Without any strip, the first time for one, the first strip starts with the chat or terminal
    /// that is open in Classic, as it shows there. Who has none open gets the empty message box.
    fn islands_start_with_classics_chat(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.classics_open_session() else {
            return;
        };
        let wants = match self.agents_chat_mode_sessions.contains(&shell) {
            true => GpuiPreferredAgentInterface::Chat,
            false => GpuiPreferredAgentInterface::Terminal,
        };
        let session = self.workspace_terminal_session_key(shell);
        let session = session.filter(|key| self.island_kind(key, Some(wants)).is_some());
        // One in a popup stays there, and opening it would only bring that window forward.
        let session = session.filter(|key| self.session_popups.containing(key).is_none());
        if let Some(session) = session {
            self.islands_open(session, Some(wants), false, cx);
        }
    }

    /// The chat or terminal of the strip used last; one in a popup stays there.
    fn strips_last_session(&self) -> Option<SessionKey> {
        let last = self.islands.last_focused?;
        let session = self.islands.contents.key(last)?;
        let popped = self.session_popups.containing(session).is_some();
        (!popped).then(|| session.clone())
    }

    /// The chat or terminal the user is in, and how the strip shows it: beside a page or view the one
    /// they were in last there, and with none in that strip the one used last anywhere. `None` in
    /// Classic.
    pub(crate) fn islands_session_in_use(
        &self,
        cx: &gpui::App,
    ) -> Option<(SessionKey, GpuiPreferredAgentInterface)> {
        let contents = &self.islands.contents;
        let in_front = || contents.key(self.islands.chat_in_front?).cloned();
        let session = self
            .islands_focused_session()
            .cloned()
            .or_else(in_front)
            .or_else(|| self.strips_last_session())?;
        let shell = self.island_shell_session(&session)?;
        let shown = match self.island_shows_chat(shell, cx) {
            true => GpuiPreferredAgentInterface::Chat,
            false => GpuiPreferredAgentInterface::Terminal,
        };
        Some((session, shown))
    }

    /// Today's window comes back with the session it was left on selected, so what follows the
    /// selection does not move it to the chat that was focused in the strip. With none open, as for
    /// someone who started in Flow, it opens the chat the strip was used in last.
    fn return_to_todays_window(&mut self, cx: &mut Context<Self>) {
        let shell = self.classics_open_session();
        let session = shell.and_then(|shell| self.workspace_terminal_session_key(shell));
        if let Some(session) = session {
            self.gx_store_space_stays_for(&session);
            self.gx_store_select_opened_session(&session, cx);
        } else if let Some(session) = self.strips_last_session() {
            // Classic has a side chat beside its main chat, never in its place.
            let session = self.gx_store_main_chat_of(&session).unwrap_or(session);
            self.gx_store_space_stays_for(&session);
            self.gx_store_focus_session_row(
                &session.to_sidebar_session_id(),
                crate::app::gx_store::RowFocusOptions::default(),
                cx,
            );
        } else if let Some(project) = self.agents_workspace_project_id.clone() {
            self.gx_store_focus_project(&project, cx);
        }
        self.gx_store_publish_workspace_focus(cx);
        self.focus_default_surface_for_active_mode(cx);
    }

    /// A chat or page the strip no longer draws keeps its focus handle, and with the keyboard there
    /// no hotkey works (CDXC:FocusRouting 2026-10-10 in keyboard_owner.rs). Classic hands it to
    /// what it focuses, but that can be a page or chat that sleeps.
    pub(crate) fn islands_release_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.islands.left_popup = None;
        }
        if !std::mem::take(&mut self.islands.keyboard_left_behind) {
            return;
        }
        self.park_keyboard_on_root_for_loading_chat(window, cx);
        if self.pending_keyboard_handoff.is_none() {
            self.request_keyboard_handoff_for_shell_focus(cx);
        }
    }

    /// The strip, opened from the saved layout the first time it is asked for.
    pub(super) fn islands_stage(&mut self, cx: &mut Context<Self>) -> Entity<IslandsStage> {
        if let Some(stage) = &self.islands.stage {
            return stage.clone();
        }
        let Islands {
            saved,
            contents,
            lanes,
            ..
        } = &mut self.islands;
        let lanes = saved::lanes_from(saved, contents, lanes);
        let app = cx.weak_entity();
        let stage = cx.new(|_| IslandsStage::new(app, lanes));
        cx.subscribe(&stage, |this, _, _: &StageChanged, cx| {
            this.islands_reconcile(cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, _: &KeyboardLeft, cx| {
            this.islands_hand_over_keyboard();
            cx.notify();
        })
        .detach();
        cx.subscribe(&stage, |this, _, _: &SlideEnded, cx| {
            this.gx_store_flow_slide_ended(cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, _: &CameToRest, cx| {
            this.flush_asked_of_chats_on_screen(cx);
            this.islands_see_at_rest(cx);
            this.islands_take_workspace_along(cx);
            if this.islands.asked_slot.is_some() {
                // Drawing the strip runs it.
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&stage, |this, _, close: &CloseAsked, cx| {
            this.islands_close(close.0, "tabCloseButton", cx);
        })
        .detach();
        // A chat's bar has a speaker while one of its sounds plays.
        let sounds = crate::app::sound_player::SoundStage::global(cx);
        let mut playing = None;
        cx.observe(&sounds, move |_, sounds, cx| {
            let now = sounds.read(cx).playing_key().cloned();
            if now != playing {
                playing = now;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&stage, |this, _, asked: &PageAsked, cx| {
            this.island_page_asked(asked, cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, other: &OtherViewAsked, cx| {
            this.handoff_agents_session_chat_mode(shell_id(other.0), cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, asked: &ViewAsked, cx| {
            this.island_view_asked(asked.clone(), cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, asked: &PopOutAsked, cx| {
            this.islands_pop_out(asked.0, cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, taken: &TakenAway, cx| {
            this.islands_moved(&taken.0, cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, asked: &EmptyProjectAsked, cx| {
            this.empty_project_asked(asked, cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, asked: &AddTabAsked, cx| {
            this.islands_add_view_tab(asked.0, cx);
        })
        .detach();
        self.islands.stage = Some(stage.clone());
        for (draft, held_as) in std::mem::take(&mut self.islands.unused_at_quit) {
            self.gx_store_unused_draft_came_back(draft, held_as);
        }
        // The lanes may have changed since the window was saved.
        self.islands_follow_lanes(cx);
        #[cfg(not(target_os = "macos"))]
        self.read_island_pictures(cx);
        stage
    }

    /// The keyboard goes to the focused chat, terminal or page, or to nothing in particular when none is.
    /// Edit Space keeps it until it closes, also when its pick starts that page again.
    pub(crate) fn islands_hand_over_keyboard(&mut self) {
        if self.flow_space_holds_open() || self.islands.keys_stay {
            return;
        }
        if self
            .islands
            .agent_shown_page
            .is_some_and(|id| self.islands.focused == Some(id))
        {
            return;
        }
        self.request_keyboard_handoff(PendingKeyboardHandoff {
            target: self.shell_focus,
            session_id: None,
            command_session_id: None,
        });
    }

    /// Whether a page's address or what to find in a page is being typed.
    pub(crate) fn islands_field_focused(&self, window: &Window, cx: &App) -> bool {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        stage.is_some_and(|stage| {
            let stage = stage.read(cx);
            let mut pages = self.islands.pages.values();
            stage.address_focused(window, cx)
                || pages.any(|page| page.pane().read(cx).find_focused(window, cx))
        })
    }

    pub(crate) fn islands_stage_if_drawn(&self) -> Option<Entity<super::stage::IslandsStage>> {
        self.islands.stage.clone()
    }

    /// The strip in the work area's place. `left` is where it rests from the sidebar's edge.
    pub(crate) fn render_islands(
        &mut self,
        left: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let notch = self.work_area_card_notch();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let (caption, window_buttons) = (
            self.islands_caption_width(window),
            self.render_islands_caption(window, cx),
        );
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let (caption, window_buttons) = (0.0, None::<AnyElement>);
        if let Some(inbox) = self.render_islands_inbox(left, notch, caption, window, cx) {
            let place = div().relative().size_full();
            return place
                .child(inbox)
                .children(window_buttons)
                .into_any_element();
        }
        let first = self.islands.stage.is_none();
        let stage = self.islands_stage(cx);
        self.sync_session_details_chats(cx);
        if self.islands.asked_slot.is_some() && stage.read(cx).at_rest() {
            cx.defer_in(window, |app, window, cx| {
                app.run_asked_island_slot(window, cx)
            });
        }
        let pointed_at = self.island_pointed_at();
        stage.update(cx, |stage, cx| stage.point_at(pointed_at, cx));
        let place = Place {
            left,
            margin: crate::app::helpers::WORK_AREA_FRAME_MARGIN,
            to_come: self.work_area_edge_to_come(left),
            lights: notch.map(|notch| (left + notch.width, notch.height)),
            caption,
        };
        let open_menu_trigger = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.trigger.clone());
        // What an island says and shows comes from the app, which is notified when it changed.
        if first
            || window.view_was_notified(cx.entity_id())
            || stage.read(cx).place != place
            || stage.read(cx).open_menu_trigger != open_menu_trigger
        {
            let news = self.islands_news(cx);
            let faces = self.island_faces(cx);
            // What a project offers is asked for the strip's.
            let views = self.in_view_scope(Some(&Default::default()), |app| app.pinned_views());
            let chat_comes = self.islands_chat_comes();
            let empty = self.empty_projects(&stage, cx);
            stage.update(cx, |stage, cx| {
                stage.show_empty(empty, cx);
                stage.chat_comes = chat_comes;
                stage.open_menu_trigger = open_menu_trigger;
                stage.show(faces, views, place);
            });
            window.render_view_this_frame(stage.entity_id());
            let news = (first || !news.is_empty()).then_some(news);
            if news.is_some() || !self.islands.terminals.is_empty() {
                let app = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| match news {
                        Some(news) => app.islands_take_news(news, cx),
                        None => app.sync_island_terminals(cx),
                    });
                });
            }
        }
        // The toasts find the strip's chats through it, also in a frame that reuses it.
        let drawn =
            crate::app::window::toast::drawn_marker(stage.entity_id(), gpui::Point::default());
        let stage = gpui::AnyView::from(stage);
        // An island's menu is drawn here, from the stage's own area (`show_menu`).
        let menu = self.render_native_region_menu(window, cx);
        div()
            .relative()
            .size_full()
            .on_drag_move::<SidebarDrag>(cx.listener(Self::row_moved))
            .child(stage.cached(gpui::StyleRefinement::default().size_full()))
            .child(drawn)
            .children(window_buttons)
            .children(menu)
            .into_any_element()
    }
}
