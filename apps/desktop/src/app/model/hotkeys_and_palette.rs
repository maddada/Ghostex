// C1 wave-3 re-cluster: focused-pane and command-palette hotkey action resolution, moved verbatim out of the
// types1.rs..types6.rs chunk split (docs/2026-08-22/repo-restructure/SPLITS.md
// C1) into this descriptively named module per its FOLLOW-UPS.md note (pure
// move, no logic changes).

use crate::app::hotkeys::*;
use crate::app::model::command_pane::state::*;
use crate::app::model::command_pane_ids::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::titlebar_mode::*;
use crate::app::model::workspace::defaults::*;
use crate::app::model::workspace_tree::*;

pub(crate) fn focused_command_pane_create_split_hotkey_source(
    shell_focus: ShellFocusTarget,
    command_pane: &CommandPaneModel,
) -> Option<(CommandPaneGroupId, CommandSessionId)> {
    /*
    CDXC:FocusMode 2026-06-26-06:47:
    Cmd+T/Cmd+D command-placeholder creation is a native responder path only while the Commands panel is visibly expanded. Require expanded command-pane focus plus a live focused source session before allocating command tabs or splits, so stale/collapsed command focus no-ops instead of creating hidden command sessions; clicked command-panel creation keeps its explicit hidden-open route.
    */
    if shell_focus != ShellFocusTarget::CommandPane || !command_pane.focused_group_dock_visible() {
        return None;
    }

    let (group_id, session_id) = command_pane.focused_group_active_session_id()?;
    command_pane
        .session(session_id)
        .is_some()
        .then_some((group_id, session_id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiCommandPaneFocusedSessionHotkeyAction {
    Rename,
    DelayedSend,
    CloseAfterDone,
    Sleep,
    Wake,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiFocusedPaneHotkeyAction {
    CreateSession,
    OpenCommandsPanel,
    OpenBrowserPane,
    SplitSessionRight,
    SplitRight,
    SplitDown,
    MergeAllTabs,
    RotatePanesClockwise,
    RuntimeNoOp(GpuiFocusedPaneRuntimeAction),
    CommandSession(GpuiCommandPaneFocusedSessionHotkeyAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiFocusedPaneRuntimeAction {
    ForkSession,
    ReloadSession,
    PopOutPane,
    GenerateSessionTitle,
    PinSession,
    SnoozeSession,
    ParkSession,
    CopySessionLink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiCommandPaletteTabCycleHotkeyAction {
    Previous,
    Next,
}

impl GpuiCommandPaletteTabCycleHotkeyAction {
    pub(crate) fn reverse(self) -> bool {
        matches!(self, Self::Previous)
    }
}

pub(crate) fn gpui_command_palette_tab_cycle_hotkey_action(
    action_id: &str,
) -> Option<GpuiCommandPaletteTabCycleHotkeyAction> {
    /*
    CDXC:CommandPalette 2026-09-19 WHY:
    Previous/Next Tab in Pane (`focusPreviousPaneTab`/`focusNextPaneTab`) are the only ids that map to `cycle_focused_tab(reverse)`, so command, Agents, and Browser focus cycle their pane tabs from both the hotkey and the palette row. `focusPreviousSession`/`focusNextSession` walk sidebar rows instead (`gpui_sidebar_session_walk_hotkey_reverse`).
    */
    match action_id {
        "focusPreviousPaneTab" => Some(GpuiCommandPaletteTabCycleHotkeyAction::Previous),
        "focusNextPaneTab" => Some(GpuiCommandPaletteTabCycleHotkeyAction::Next),
        _ => None,
    }
}

/// Whether the action is Previous Session (`Some(true)`) or Next Session (`Some(false)`).
///
/// CDXC:Hotkeys 2026-09-19 DECISION:
/// User: holding the previous or next session hotkey must fly through sessions.
/// These two walk the rendered sidebar rows in Rust, from the native sidebar's own snapshot (gx_store/session_walk.rs), and repeat while held (helpers/os_cli/keyboard_router.rs). This supersedes their delegation to SidebarApp as `nativeHotkey` messages (2026-06-26-23:20), which cost one round trip through the sidebar runtime per step.
pub(crate) fn gpui_sidebar_session_walk_hotkey_reverse(action_id: &str) -> Option<bool> {
    match action_id {
        "focusPreviousSession" => Some(true),
        "focusNextSession" => Some(false),
        _ => None,
    }
}

/// The slot number, 1 to 9, of a session slot hotkey.
pub(crate) fn gpui_command_palette_session_slot_hotkey_number(action_id: &str) -> Option<u8> {
    /*
    CDXC:CommandPalette 2026-09-21 WHY:
    Numbered `focusSessionSlot1` through `focusSessionSlot9` are rendered-sidebar row commands, not Rust tab-cycle commands, and single presses. The store resolves the Nth drawn row itself (gx_store/sidebar_session_slot.rs) and nothing is delegated: the `nativeHotkey` message used to reach the sidebar page, whose rendered row order resolved the slot, and that page is deleted. Previous/Next Session left this list for `gpui_sidebar_session_walk_hotkey_reverse`. Supersedes the 2026-09-19 note that SidebarApp always resolved them.
    */
    let slot = match action_id {
        "focusSessionSlot1" => 1,
        "focusSessionSlot2" => 2,
        "focusSessionSlot3" => 3,
        "focusSessionSlot4" => 4,
        "focusSessionSlot5" => 5,
        "focusSessionSlot6" => 6,
        "focusSessionSlot7" => 7,
        "focusSessionSlot8" => 8,
        "focusSessionSlot9" => 9,
        _ => return None,
    };
    Some(slot)
}

pub(crate) fn gpui_command_palette_project_slot_hotkey_number(action_id: &str) -> Option<u8> {
    /*
    CDXC:Hotkeys 2026-09-21 WHY:
    Project slot hotkeys are rendered-sidebar project commands. The store owns the rendered project order and performs `jumpToProject1` through `jumpToProject9` itself (gx_store/sidebar_slot_jump.rs); nothing is delegated, because the `gpuiProjectSlotHotkey` message reached the deleted sidebar page. Supersedes the 2026-06-26-23:42 note that Rust did not own that order.
    */
    match action_id {
        "jumpToProject1" => Some(1),
        "jumpToProject2" => Some(2),
        "jumpToProject3" => Some(3),
        "jumpToProject4" => Some(4),
        "jumpToProject5" => Some(5),
        "jumpToProject6" => Some(6),
        "jumpToProject7" => Some(7),
        "jumpToProject8" => Some(8),
        "jumpToProject9" => Some(9),
        _ => None,
    }
}

/// The position, 1 to 9, of a Go to Workspace hotkey (`gx_store_go_to_workspace` in gx_store/workspaces.rs).
pub(crate) fn gpui_workspace_slot_hotkey_number(action_id: &str) -> Option<usize> {
    let slot = action_id.strip_prefix("goToWorkspace")?;
    if slot.len() != 1 {
        return None;
    }
    slot.parse::<usize>()
        .ok()
        .filter(|slot| (1..=9).contains(slot))
}

/// The position, 1 to 9, of a Go to Space hotkey (`go_to_native_space` in native_sidebar/space_gesture.rs).
pub(crate) fn gpui_space_slot_hotkey_number(action_id: &str) -> Option<usize> {
    let slot = action_id.strip_prefix("goToSpace")?;
    if slot.len() != 1 {
        return None;
    }
    slot.parse::<usize>()
        .ok()
        .filter(|slot| (1..=9).contains(slot))
}

pub(crate) fn gpui_command_pane_focused_session_hotkey_action(
    action_id: &str,
) -> Option<GpuiCommandPaneFocusedSessionHotkeyAction> {
    /*
    CDXC:FocusMode 2026-06-25-15:01:
    GPUI handles command-pane focused Close After Done, Sleep, Wake, and Close action ids from the shared command-palette hotkey bridge. Other hotkey ids must continue to use their existing modal or shell handlers instead of being swallowed by command-pane lifecycle code.

    Delayed Send is a real focused-session action in GPUI. Route it through the
    command-session branch so the command palette and configured hotkey open
    the existing timer modal for the exact focused command terminal.
    */
    match action_id {
        "renameActiveSession" => Some(GpuiCommandPaneFocusedSessionHotkeyAction::Rename),
        "delayedSend" => Some(GpuiCommandPaneFocusedSessionHotkeyAction::DelayedSend),
        "closeAfterDone" => Some(GpuiCommandPaneFocusedSessionHotkeyAction::CloseAfterDone),
        "sleepFocusedSession" => Some(GpuiCommandPaneFocusedSessionHotkeyAction::Sleep),
        "wakeFocusedSession" => Some(GpuiCommandPaneFocusedSessionHotkeyAction::Wake),
        "closeFocusedSession" => Some(GpuiCommandPaneFocusedSessionHotkeyAction::Close),
        _ => None,
    }
}

pub(crate) fn gpui_focused_pane_hotkey_action(
    action_id: &str,
) -> Option<GpuiFocusedPaneHotkeyAction> {
    /*
    CDXC:CommandPalette 2026-06-25-17:32:
    The shared command palette posts focused-pane commands through `runGhostexHotkeyAction`. GPUI must route supported pane actions through the same shell helpers as direct keybindings so command-pane focus can split commands, non-command focus can open Browser, and Agents-only merge can no-op exactly like the native focused-pane dispatcher without fabricating fork/reload/pop-out runtime behavior.

    CDXC:CommandPalette 2026-06-27-05:30:
    Native focused-pane Fork, Reload, and Pop Out actions still enter the focused-pane dispatcher, then command terminals consume them through the command-panel titlebar branch's default no-op because command sessions do not own those runtime semantics. GPUI should consume those ids explicitly as runtime no-ops so they cannot fall through to modal/sidebar fallback routes, while still not inventing fake command clone, reload, or pop-out behavior.

    CDXC:CommandPalette 2026-06-26-06:47:
    `openBrowserPane` remains a recognized focused-pane command-palette id, but command-terminal focus decides at execution time whether it no-ops through the native command-panel titlebar branch instead of creating a Browser tab.

    CDXC:FocusMode 2026-06-26-06:56:
    `rotatePanesClockwise` must enter the GPUI focused-pane bridge instead of falling through to modal routing. Command-pane, Browser, and project-editor focus no-op by policy; active Agents-pane focus is the only admitted execution target once the WorkspaceModel pure rotation helper is available.

    CDXC:CommandPalette 2026-06-26-07:15:
    `openCommandsPanel` is the shared command-palette, sidebar-header, and F12
    route for the Commands panel. Hidden panels open and focus; a visible pane
    that is not already focused becomes active; the same hotkey minimizes an
    already-focused pane.

    CDXC:CommandPalette 2026-06-26-07:24:
    `createSession` from the command palette must reuse the focused Cmd+T hotkey helper. That preserves command-pane visible-source gating and Agents-pane placeholder targeting instead of adding a separate fallback that could create a session in the wrong surface.
    */
    match action_id {
        "createSession" => Some(GpuiFocusedPaneHotkeyAction::CreateSession),
        "openCommandsPanel" | "openCommandsPanelSecondKey" => {
            Some(GpuiFocusedPaneHotkeyAction::OpenCommandsPanel)
        }
        "openBrowserPane" => Some(GpuiFocusedPaneHotkeyAction::OpenBrowserPane),
        "splitSessionRight" => Some(GpuiFocusedPaneHotkeyAction::SplitSessionRight),
        "splitMore" => Some(GpuiFocusedPaneHotkeyAction::SplitRight),
        "splitMoreDown" => Some(GpuiFocusedPaneHotkeyAction::SplitDown),
        "mergeAllTabs" => Some(GpuiFocusedPaneHotkeyAction::MergeAllTabs),
        "rotatePanesClockwise" => Some(GpuiFocusedPaneHotkeyAction::RotatePanesClockwise),
        "forkSession" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::ForkSession,
        )),
        "reloadSession" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::ReloadSession,
        )),
        "popOutPane" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::PopOutPane,
        )),
        "generateSessionTitle" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::GenerateSessionTitle,
        )),
        "pinFocusedSession" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::PinSession,
        )),
        "snoozeFocusedSession" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::SnoozeSession,
        )),
        "parkFocusedSession" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::ParkSession,
        )),
        "copyFocusedSessionLink" => Some(GpuiFocusedPaneHotkeyAction::RuntimeNoOp(
            GpuiFocusedPaneRuntimeAction::CopySessionLink,
        )),
        _ => gpui_command_pane_focused_session_hotkey_action(action_id)
            .map(GpuiFocusedPaneHotkeyAction::CommandSession),
    }
}

pub(crate) fn gpui_command_palette_switch_workarea_hotkey_mode(
    action_id: &str,
) -> Option<TitlebarMode> {
    /*
    CDXC:CommandPalette 2026-06-26-07:24:
    Shared command-palette workarea rows post ordinary hotkey ids through `runGhostexHotkeyAction`. GPUI translates these direct built-in switch ids to titlebar modes, keeping the legacy GitHub id mapped to Browser, then executes through the shared titlebar availability and focus route.
    */
    match action_id {
        "switchAgentsView" => Some(TitlebarMode::Agents),
        "switchSourceView" => Some(TitlebarMode::Source),
        "switchGitHubView" => Some(TitlebarMode::Browser),
        "switchKanbanView" => Some(TitlebarMode::Kanban),
        "switchManageView" => Some(TitlebarMode::Manage),
        "switchAutomateView" => Some(TitlebarMode::Automate),
        "switchChangesView" => Some(TitlebarMode::Changes),
        "switchTerminalView" => Some(TitlebarMode::Terminal),
        _ => None,
    }
}

pub(crate) fn gpui_source_workarea_allowed_configured_hotkey_action_id(action_id: &str) -> bool {
    gpui_workarea_switch_hotkey_action_id(action_id)
        || matches!(
            action_id,
            "deferNotificationAndJumpNext"
                | "focusLeft"
                | "focusRight"
                | "jumpToLatestUnreadNotification"
                | "navigateHistoryBack"
                | "navigateHistoryForward"
                | "openCommandsPanel"
                | "openCommandsPanelSecondKey"
                | "openNotifications"
                | "toggleViewPanel"
        )
}

pub(crate) fn gpui_command_palette_action_slot_index(action_id: &str) -> Option<usize> {
    /*
    CDXC:CommandPalette 2026-06-26-10:04:
    Shared Start Action 1-5 command-palette rows post positional `runActionSlot*` ids. Keep this mapper exact and zero-based so GPUI reuses the configured titlebar Actions list order without parsing or transporting private action payload data.
    */
    match action_id {
        "runActionSlot1" => Some(0),
        "runActionSlot2" => Some(1),
        "runActionSlot3" => Some(2),
        "runActionSlot4" => Some(3),
        "runActionSlot5" => Some(4),
        _ => None,
    }
}

pub(crate) fn gpui_command_palette_adjacent_group_focus_direction(
    action_id: &str,
) -> Option<WorkspaceFocusDirection> {
    /*
    CDXC:CommandPalette 2026-06-26-10:04:
    Shared adjacent-group focus rows post `focusPreviousGroup` and `focusNextGroup`, which are render-order commands rather than spatial arrows. Map only those exact ids to the existing previous/next workspace traversal so GPUI mirrors native focusAdjacentGroup without inventing numbered group slots, project jumps, or runtime fallbacks.
    */
    match action_id {
        "focusPreviousGroup" => Some(WorkspaceFocusDirection::Left),
        "focusNextGroup" => Some(WorkspaceFocusDirection::Right),
        _ => None,
    }
}

pub(crate) fn gpui_command_palette_adjacent_group_focus_source_allowed(
    shell_focus: ShellFocusTarget,
) -> bool {
    /*
    CDXC:CommandPalette 2026-06-26-10:04:
    Adjacent-group focus is scoped to the command/Agents render-order model. Browser and project-editor focus do not enter this route, because doing so would turn a shared command-palette row into a cross-workarea project jump.
    */
    matches!(
        shell_focus,
        ShellFocusTarget::AgentsPane(_) | ShellFocusTarget::CommandPane
    )
}

pub(crate) fn gpui_focused_pane_rotate_agents_hotkey_target(
    active_mode: TitlebarMode,
    shell_focus: ShellFocusTarget,
) -> Option<WorkspacePaneId> {
    /*
    CDXC:FocusMode 2026-06-26-06:56:
    Native focused-pane rotation runs only for the active workspace pane group. GPUI must preserve command-terminal default-return behavior and keep Browser/project-editor focus inert, so only `active_mode == Agents` plus `ShellFocusTarget::AgentsPane(_)` may reach the future workspace rotation mutation.
    */
    let _ = active_mode;
    match shell_focus {
        ShellFocusTarget::AgentsPane(pane_id) => Some(pane_id),
        ShellFocusTarget::CommandPane
        | ShellFocusTarget::BrowserSurface
        | ShellFocusTarget::BrowserPane(_)
        | ShellFocusTarget::ProjectEditorSurface(_) => None,
    }
}

pub(crate) fn apply_rotate_agents_panes_hotkey_model(
    active_mode: TitlebarMode,
    shell_focus: ShellFocusTarget,
    agents_workspace: &mut WorkspaceModel,
) -> Option<WorkspacePaneId> {
    /*
    CDXC:FocusMode 2026-06-26-06:56:
    The focused-pane rotate hotkey is a thin app-route over the pure Agents workspace rotation model. Keep command/Browser/project-editor focus as no-ops before mutating the workspace, and return the post-rotation focused pane so the app shell can restore focus and clear runtime-only drag/metrics state.
    */
    let _pane_id = gpui_focused_pane_rotate_agents_hotkey_target(active_mode, shell_focus)?;
    if !agents_workspace.rotate_panes_clockwise() {
        return None;
    }
    Some(agents_workspace.focused_pane)
}
