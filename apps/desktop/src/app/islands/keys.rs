//! The keyboard while Islands is on. The keys for moving between panes, tabs and splits do the same
//! between islands, and those that act on a pane of today's window do nothing while it is out of
//! sight. Everything else (the chats' and terminals' keys, the sidebar's, Quick Access, Settings) works as always.
//!
//! These run before the app's own handlers (render/root_actions.rs).

use ghostex_islands_core::{Action, ContentId};
use gpui::{
    AnyWindowHandle, App, Context, Div, InteractiveElement as _, KeyDownEvent, Keystroke, Window,
};
use gpui_component::Root;

use super::page_bar::PageWish;
use crate::GhostexGpuiApp;
use crate::app::actions::*;
use crate::app::element::page_keys::page_has_key_first;
use crate::app::hotkeys::RunConfiguredGhostexHotkey;
use crate::app::model::GpuiFocusedSurfaceZoomCommand;
use crate::app::page_find_bar::PageFindCommand;

/// Command is the key the strip's own shortcuts start with, and Ctrl anywhere else.
const MAC_KEYS: bool = cfg!(target_os = "macos");

/// What a configured hotkey does in the strip; `None` for one that has nothing to do there.
fn hotkey(id: &str) -> Option<Option<Action>> {
    Some(match id {
        "focusLeft" => Some(Action::FocusLeft),
        "focusRight" => Some(Action::FocusRight),
        "focusUp" => Some(Action::FocusUp),
        "focusDown" => Some(Action::FocusDown),
        "focusPreviousPaneTab" => Some(Action::PrevTab),
        "focusNextPaneTab" => Some(Action::NextTab),
        "toggleAgentsFocusMode" => Some(Action::ToggleFill),
        "closeFocusedSurface" => Some(Action::Close),
        // The chord of the strip's own Merge everywhere but on a Mac.
        "mergeAllTabs" if !MAC_KEYS => Some(Action::Merge),
        "mergeAllTabs"
        | "rotatePanesClockwise"
        | "focusPreviousGroup"
        | "focusNextGroup"
        | "sleepFocusedSession"
        | "sleepFocusedSessionSecondKey"
        | "closeFocusedSession"
        | "expandViewPanel"
        | "expandViewPanelFully" => None,
        _ => return None,
    })
}

/// What it does to the page that has the focus.
fn on_a_page(id: &str) -> Option<PageWish> {
    Some(match id {
        "navigateHistoryBack" => PageWish::Back,
        "navigateHistoryForward" => PageWish::Forward,
        "reloadBrowserPage" => PageWish::Reload,
        "openBrowserHistory" => PageWish::History,
        "toggleAnnotate" => PageWish::Annotate,
        "findInFocusedView" => PageWish::Find(None),
        "findNextInBrowser" => PageWish::Find(Some(PageFindCommand::Next)),
        "findPreviousInBrowser" => PageWish::Find(Some(PageFindCommand::Previous)),
        "zoomInFocusedView" => PageWish::Zoom(GpuiFocusedSurfaceZoomCommand::In),
        "zoomOutFocusedView" => PageWish::Zoom(GpuiFocusedSurfaceZoomCommand::Out),
        "resetFocusedViewZoom" => PageWish::Zoom(GpuiFocusedSurfaceZoomCommand::Reset),
        _ => return None,
    })
}

/// With Command and Option held on a Mac, Ctrl and Alt anywhere else.
fn with_command_and_option(key: &str, shift: bool) -> Option<Action> {
    Some(match (key, shift) {
        ("left", true) => Action::MoveLeft,
        ("right", true) => Action::MoveRight,
        ("up", true) => Action::MoveUp,
        ("down", true) => Action::MoveDown,
        ("enter", false) => Action::ToggleFill,
        ("m", false) => Action::Merge,
        ("o", false) if MAC_KEYS => Action::ToggleOverview,
        _ => return None,
    })
}

/// The overview's own keys, as a tooltip names them.
pub(crate) fn overview_chord_label() -> String {
    let keys = if MAC_KEYS { "cmd+alt+o" } else { "alt+shift+o" };
    crate::hotkey_label::terminal_overlay_hotkey_chord_label(keys)
}

/// With Alt and Shift held, on Windows and Linux.
///
/// CDXC:Islands 2026-12-27 WHY:
/// Ctrl+Alt+O pops a pane out there, so the overview has its O here. Alt+Shift+arrows stay a text field's, which selects words with them. Ctrl+Alt+1 to 9 are the Spaces' there (CDXC:Spaces in hotkey_definitions.rs), and Jump to Project 1 to 9 goes to the strips.
fn with_alt_and_shift(key: &str) -> Option<Action> {
    Some(match key {
        "o" => Action::ToggleOverview,
        _ => return None,
    })
}

/// With no other key held, in the overview.
fn in_overview(key: &str) -> Option<Action> {
    Some(match key {
        "left" => Action::FocusLeft,
        "right" => Action::FocusRight,
        "up" => Action::FocusUp,
        "down" => Action::FocusDown,
        "enter" | "escape" => Action::ToggleOverview,
        _ => return None,
    })
}

fn on<A: gpui::Action>(
    root: Div,
    cx: &mut Context<GhostexGpuiApp>,
    run: impl Fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>) + 'static,
) -> Div {
    root.capture_action(cx.listener(move |this, _: &A, _, cx| {
        run(this, cx);
        cx.stop_propagation();
    }))
}

/// The key of the hotkey `id`, for a page that has the focus. Anything else gets it as ever.
fn on_page<A: gpui::Action>(root: Div, cx: &mut Context<GhostexGpuiApp>, id: &'static str) -> Div {
    root.capture_action(cx.listener(move |this, _: &A, _, cx| {
        let asked = on_a_page(id).and_then(|wish| this.ask_focused_island_page(wish, cx));
        if asked.is_some() {
            cx.stop_propagation();
        }
    }))
}

/// A key that comes while two fingers hold or move the strip belongs to the island the strip would
/// stop at if they left now: the one with the keyboard can be out of sight. So does one that comes
/// right as they leave, before the app has heard where the strip is going. That island gets the
/// keyboard here, and the key is sent again once it has it. Returns whether that is so. A letter for
/// an input method (Japanese, Chinese, Korean) never comes by here: macOS hands it over first.
pub(crate) fn key_goes_where_a_swipe_stops(
    key: &Keystroke,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let only_held = ["shift", "control", "alt", "platform", "function"];
    if only_held.contains(&key.key.as_str()) {
        return false;
    }
    let root = window.root::<Root>().flatten();
    let app = root.and_then(|root| root.read(cx).view().clone().downcast().ok());
    app.is_some_and(|app: gpui::Entity<GhostexGpuiApp>| {
        app.update(cx, |app, cx| {
            // A text field, a menu and the like keep their keys.
            let elsewhere = app.islands_covered()
                || app.main_window_text_field_owns_focus(window, cx)
                || app.native_sidebar_stop_focused(window)
                || app.in_window_popup_has_keyboard(window, cx);
            let on = app.islands_on() && !elsewhere;
            let stage = app.islands.stage.clone().filter(|_| on);
            let stops_at = stage.and_then(|stage| {
                stage.update(cx, |stage, cx| stage.focus_where_it_stops(window, cx))
            });
            let news = stops_at.is_some() && stops_at != app.islands.focused;
            if news {
                app.islands_reconcile(cx);
                app.drain_pending_keyboard_handoff(window, cx);
            }
            news
        })
    })
}

/// Whether the strip's own modifiers are held: Command and Option (Ctrl and Alt off a Mac), or Alt
/// and Shift alone.
fn strip_modifiers(event: &KeyDownEvent, cx: &App) -> (bool, bool) {
    let keys = event.keystroke.modifiers;
    let command = keys.secondary(cx);
    let others = keys.function
        || if MAC_KEYS {
            keys.control
        } else {
            keys.platform
        };
    // AltGr comes as Ctrl and Alt on Windows, and what it types goes to the text: AltGr+M is a µ
    // on a German keyboard.
    let with_option_too = command && keys.alt && !others && !event.prefer_character_input;
    let with_shift_only = !MAC_KEYS && keys.alt && keys.shift && !command && !others;
    (with_option_too, with_shift_only)
}

/// The overview's key in a window of its own over `strip_window`, which never hears it (the enlarged
/// message box). Returns whether it was that key and Flow is on there.
pub(crate) fn overview_key_over_the_strip(
    event: &KeyDownEvent,
    strip_window: AnyWindowHandle,
    cx: &mut App,
) -> bool {
    let key = event.keystroke.key.as_str();
    let action = match strip_modifiers(event, cx) {
        (true, _) => with_command_and_option(key, event.keystroke.modifiers.shift),
        (_, true) => with_alt_and_shift(key),
        _ => None,
    };
    if action != Some(Action::ToggleOverview) {
        return false;
    }
    let app = strip_window.update(cx, |_, window, cx| {
        let root = window.root::<Root>().flatten()?;
        let app = root.read(cx).view().clone();
        app.downcast::<GhostexGpuiApp>().ok()
    });
    let Some(app) = app.ok().flatten().filter(|app| app.read(cx).islands_on()) else {
        return false;
    };
    // The overview takes that window down, and it is in use until the key is done with.
    cx.defer(move |cx| app.update(cx, |app, cx| app.islands_act(Action::ToggleOverview, cx)));
    true
}

impl GhostexGpuiApp {
    pub(super) fn islands_act(&mut self, action: Action, cx: &mut Context<Self>) {
        // From the Inbox a key that names a place goes there; any other only brings the strip back,
        // for nobody sees what it would do there. So does the overview's while it is behind it.
        let behind = self.islands_in_overview(cx);
        let there = match action {
            Action::Lane(_) => true,
            Action::ToggleOverview => !behind,
            _ => false,
        };
        if self.islands_leave_full_page(cx) && !there {
            return;
        }
        let stage = self.islands_stage(cx);
        if action == Action::Close {
            // Named, so it is still this one after a question.
            let focused = stage.read(cx).scene.lanes.current();
            let focused = focused.and_then(|lane| lane.focused());
            if let Some((tile, tab)) = focused.map(|tile| (tile.id, tile.tab().id)) {
                self.islands_close(Action::CloseTab(tile, tab), "tabShortcut", cx);
            }
            return;
        }
        stage.update(cx, |stage, cx| stage.act(action, cx));
    }

    /// A new terminal opens beside the focused island, in its lane (`gx_store_flow_chat_made`), so a
    /// split is the same thing.
    pub(super) fn islands_new_terminal(&mut self, cx: &mut Context<Self>) {
        let group = self.new_terminal_group(cx);
        self.gx_store_create_terminal(group.as_deref(), cx).detach();
    }

    /// The key of Classic's Commands pane: the terminal of this strip that was used last, or a new
    /// one.
    pub(super) fn islands_terminal(&mut self, cx: &mut Context<Self>) {
        match self.strip_terminals(cx).first() {
            Some(last) => self.islands_go_to(*last, cx),
            None => self.islands_new_terminal(cx),
        }
    }

    /// The terminals of the strip in view, the newest first.
    pub(super) fn strip_terminals(&mut self, cx: &mut Context<Self>) -> Vec<ContentId> {
        let stage = self.islands_stage(cx);
        let lanes = &stage.read(cx).scene.lanes;
        let open = lanes.current().into_iter().flat_map(|lane| lane.contents());
        let open =
            open.filter(|content| content.kind == ghostex_islands_core::ContentKind::Terminal);
        // One that has no chat: an agent's terminal is not for commands.
        let open = open.filter(|content| {
            let session = self.islands.contents.key(content.id);
            session.is_some_and(|session| self.session_chat_agent(session).is_none())
        });
        let mut open = open.map(|content| content.id).collect::<Vec<_>>();
        open.sort_by(|one, other| other.cmp(one));
        open
    }

    pub(super) fn islands_go_to(&mut self, content: ContentId, cx: &mut Context<Self>) {
        self.islands_uncover();
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| stage.focus_content(content, cx));
        self.islands_reconcile(cx);
        self.islands_hand_over_keyboard();
    }

    pub(crate) fn with_islands_keys(&self, root: Div, cx: &mut Context<Self>) -> Div {
        if !self.islands_on() {
            return root;
        }
        let act = |action: Action| {
            move |this: &mut Self, cx: &mut Context<Self>| this.islands_act(action, cx)
        };
        let nothing = |_: &mut Self, _: &mut Context<Self>| {};
        let root = on::<FocusWorkspaceLeft>(root, cx, act(Action::FocusLeft));
        let root = on::<FocusWorkspaceRight>(root, cx, act(Action::FocusRight));
        let root = on::<FocusWorkspaceUp>(root, cx, act(Action::FocusUp));
        let root = on::<FocusWorkspaceDown>(root, cx, act(Action::FocusDown));
        let root = on::<ToggleAgentsFocusMode>(root, cx, act(Action::ToggleFill));
        let root = on::<CloseFocusedSurface>(root, cx, act(Action::Close));
        let root = on::<CloseFocusedSurfaceMenuOnly>(root, cx, act(Action::Close));
        let root = on::<NewTerminalTab>(root, cx, Self::islands_new_terminal);
        let root = on::<SplitFocusedTerminalRight>(root, cx, Self::islands_new_terminal);
        let root = on::<SplitFocusedTerminalDown>(root, cx, Self::islands_new_terminal);
        let root = on::<NewBrowserTab>(root, cx, Self::islands_new_tab);
        let root = on::<OpenCommandPane>(root, cx, Self::islands_terminal);
        let root = on::<MergeAllTabs>(root, cx, |this, cx| {
            this.islands_run_hotkey("mergeAllTabs", cx);
        });
        let root = on::<SleepFocusedSession>(root, cx, nothing);
        let root = on::<WakeFocusedSession>(root, cx, |this, cx| {
            this.wake_focused_island_terminal(cx);
        });
        let root = on_page::<ReloadFocusedBrowser>(root, cx, "reloadBrowserPage");
        let root = on_page::<OpenBrowserHistory>(root, cx, "openBrowserHistory");
        let root = on_page::<ToggleAnnotate>(root, cx, "toggleAnnotate");
        let root = on_page::<FindInFocusedTerminal>(root, cx, "findInFocusedView");
        let root = on_page::<FindNextInFocusedBrowser>(root, cx, "findNextInBrowser");
        let root = on_page::<FindPreviousInFocusedBrowser>(root, cx, "findPreviousInBrowser");
        let root = on_page::<ZoomInFocusedSurface>(root, cx, "zoomInFocusedView");
        let root = on_page::<ZoomOutFocusedSurface>(root, cx, "zoomOutFocusedView");
        let root = on_page::<ResetFocusedSurfaceZoom>(root, cx, "resetFocusedViewZoom");
        root.capture_action(
            cx.listener(|this, run: &RunConfiguredGhostexHotkey, _, cx| {
                if this.islands_run_hotkey(&run.action_id, cx) {
                    cx.stop_propagation();
                }
            }),
        )
    }

    /// What a hotkey of Settings, or its row in Quick Access, does in the strip. `false` for one that
    /// has nothing to do with it and does what it always does.
    pub(crate) fn islands_run_hotkey(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if !self.islands_on() {
            return false;
        }
        if let Some(wish) = on_a_page(id)
            && self.ask_focused_island_page(wish, cx).is_some()
        {
            return true;
        }
        if !MAC_KEYS && let Some(Ok(lane)) = id.strip_prefix("jumpToProject").map(str::parse) {
            self.islands_go_to_lane(lane, cx);
            return true;
        }
        match (hotkey(id), id) {
            (Some(action), _) => {
                if let Some(action) = action {
                    self.islands_act(action, cx);
                }
            }
            (None, "createSession" | "splitMore" | "splitMoreDown" | "splitSessionRight") => {
                self.islands_new_terminal(cx);
            }
            (None, "openBrowserPane") => self.islands_new_tab(cx),
            (None, "openCommandsPanel" | "openCommandsPanelSecondKey") => {
                self.islands_terminal(cx);
            }
            (None, "popOutPane") => self.islands_pop_out_focused(cx),
            (None, "wakeFocusedSession") => {
                self.wake_focused_island_terminal(cx);
            }
            // There is no page to do it to.
            (None, "reloadBrowserPage" | "openBrowserHistory") => {}
            (None, "focusLastTerminal") => self.focus_last_island_terminal(cx),
            _ => return false,
        }
        true
    }

    /// Project 1 to 9 as the sidebar lists them. One with something open comes into view as it was
    /// left; any other opens as Classic's key for it does.
    fn islands_go_to_lane(&mut self, number: usize, cx: &mut Context<Self>) {
        let groups = &self.gx_store.sidebar_list.view().groups;
        let group = number.checked_sub(1).and_then(|at| groups.get(at));
        let group = group.map(|group| group.core.group_id.clone());
        if group.is_some_and(|group| self.islands_go_to_project(&group, cx)) {
            return;
        }
        if let Ok(number) = u8::try_from(number) {
            self.gx_store_run_project_slot_hotkey(number, cx);
        }
    }

    /// The strip's own keys, which today's window has no hotkey for. Returns whether it was one.
    pub(crate) fn islands_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let strip = self.islands_strip();
        if strip.is_some_and(|stage| stage.read(cx).escape_used) {
            return true;
        }
        if !self.islands_on()
            || self.islands_field_focused(window, cx)
            || page_has_key_first(window, cx)
        {
            return false;
        }
        let keys = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        // A menu, a field of the sidebar's and the like keep their keys.
        let free = window
            .focused(cx)
            .is_none_or(|focused| focused == self.root_action_focus_handle);
        let stage = self.islands_stage(cx);
        let overview = stage.read(cx).scene.in_overview();
        let command = keys.secondary(cx);
        let with_command = command && keys.number_of_modifiers() == 1;
        if key == "l" && with_command {
            return self.edit_focused_island_address(window, cx);
        }
        // Without a text field its Undo is no action, so render/root_actions.rs never hears of it.
        // Ctrl+Z is a terminal's own.
        if key == "z" && with_command && (MAC_KEYS || free) {
            return self.run_sidebar_undo(None, cx);
        }
        let (with_option_too, with_shift_only) = strip_modifiers(event, cx);
        let of_the_strip = with_option_too || with_shift_only && with_alt_and_shift(key).is_some();
        if MAC_KEYS
            && with_option_too
            && !keys.shift
            && let Ok(lane @ 1..=9) = key.parse()
        {
            self.islands_go_to_lane(lane, cx);
            return true;
        }
        // It has keys of its own, and its fields.
        if self.islands_full_page().is_some() && !of_the_strip {
            return false;
        }
        if self.islands_inbox().is_some() && !of_the_strip {
            let leaves = free && key == "escape" && !keys.modified();
            return leaves && self.islands_leave_inbox(cx);
        }
        // An empty pane has its cards for the arrows, Enter, Delete and their own keys.
        if free
            && !overview
            && !keys.modified()
            && let Some(pane) = self.focused_island_picker()
            && self.view_picker_key(Some(pane.0), key, window, cx)
        {
            return true;
        }
        // The keyboard's menu key, or Shift+F10 where no text field or program has the keys.
        let menu_key = key == "menu" && !keys.modified();
        let menu_key = menu_key || free && key == "f10" && keys.shift && !command && !keys.alt;
        if menu_key && !overview {
            // The app has this key in hand, and the menu asks it what there is to open.
            let stage = stage.clone();
            window.defer(cx, move |window, cx| {
                stage.update(cx, |stage, cx| stage.new_pane_menu_by_key(window, cx));
            });
            return true;
        }
        if free
            && !overview
            && !keys.modified()
            && stage.update(cx, |stage, cx| stage.empty_project_key(key, cx))
        {
            return true;
        }
        let action = if with_option_too {
            with_command_and_option(key, keys.shift)
        } else if with_shift_only {
            with_alt_and_shift(key)
        } else if free && overview && !keys.modified() {
            in_overview(key)
        } else {
            None
        };
        if let Some(action) = action {
            self.islands_act(action, cx);
            return true;
        }
        // From the key press that opened the pane on, which the window follows a frame later. Until
        // then Enter would send what stands in the chat from before.
        let moves_next = self.keyboard_moves_next();
        let takes = match moves_next {
            true if overview => false,
            true => {
                self.island_takes_key(event)
                    || self.island_keeps_key(event, window, cx)
                    || self.waking_terminal_keeps_key(event, window, cx)
            }
            false => {
                free && !overview
                    && (self.island_types_ahead(event)
                        || self.waking_terminal_keeps_key(event, window, cx))
            }
        };
        if takes {
            return true;
        }
        // Typing goes to the island that last had the focus.
        let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
        if free
            && !overview
            && !keys.platform
            && !keys.control
            && !typed.is_empty()
            && !typed.contains(char::is_control)
        {
            if stage.update(cx, |stage, cx| stage.unblur(cx)) {
                self.islands_reconcile(cx);
            }
            if !self.wake_focused_island_terminal(cx) {
                return false;
            }
            // It may be the first letter of a command, which would be another one without it.
            self.waking_terminal_keeps_key(event, window, cx);
            return true;
        }
        false
    }
}
