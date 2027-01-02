// C1 wave-3 extraction: the gpui Action-derive structs, the actions! macro block, and their scope enums moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use crate::*;

gpui::actions!(
    ghostex_gpui,
    [
        OpenCommandPane,
        PasteIntoFocusedTerminal,
        FindInFocusedTerminal,
        OpenBrowserHistory,
        ReloadFocusedBrowser,
        FindNextInFocusedBrowser,
        FindPreviousInFocusedBrowser,
        ZoomInFocusedSurface,
        ZoomOutFocusedSurface,
        ResetFocusedSurfaceZoom,
        TitlebarDropdownCancel,
        SleepInactiveSessionsFromTitlebar,
        StartGpuiGxserverFromTitlebar,
        StopGpuiGxserverFromTitlebar,
        RestartGpuiGxserverFromTitlebar,
        CloseFocusedSurface,
        CloseFocusedSurfaceMenuOnly,
        ToggleGpuiSidebarCollapsed,
        ToggleViewPanel,
        SleepFocusedSession,
        WakeFocusedSession,
        NewTerminalTab,
        SplitFocusedTerminalRight,
        SplitFocusedTerminalDown,
        NewBrowserTab,
        ToggleAgentsFocusMode,
        MergeAllTabs,
        SwitchAgentsWorkarea,
        SwitchSourceWorkarea,
        SwitchBrowserWorkarea,
        SwitchKanbanWorkarea,
        SwitchManageWorkarea,
        OpenGpuiSettingsModal,
        OpenGpuiExtensionsModal,
        OpenGpuiAccountsModal,
        OpenGpuiHotkeysModal,
        OpenGpuiCommandPaletteModal,
        OpenGpuiPreviousSessionsModal,
        OpenGpuiAgentsHubModal,
        OpenGpuiConfigureAgentsModal,
        OpenGpuiConfigureActionsModal,
        OpenGpuiOpenTargetsModal,
        ConfigureGpuiTitlebarActions,
        StopGpuiKeepAwake,
        OpenGpuiPowerSettingsModal,
        FocusWorkspaceLeft,
        FocusWorkspaceRight,
        FocusWorkspaceUp,
        FocusWorkspaceDown,
        AboutGhostexGpui,
        WhatsNewGpui,
        CheckForGhostexGpuiUpdates,
        HideGhostexGpui,
        HideGhostexGpuiOthers,
        ShowAllGhostexGpuiApps,
        RestartGhostexGpui,
        QuitGhostexGpui,
        QuitAllAgentsGpui,
        QuitGhostexGpuiAndBackgroundServices,
        MinimizeGhostexGpuiWindow,
        ZoomGhostexGpuiWindow,
        NewGhostexGpuiWindow,
        CycleGhostexGpuiWindows,
        GpuiEditMenuCut,
        GpuiEditMenuCopy,
        GpuiEditMenuPaste,
        GpuiEditMenuSelectAll
    ]
);

/// The path menu of a path shown in Ghostex's own UI (app/path_links.rs).
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CopyGpuiPathLink {
    pub(crate) path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RevealGpuiPathLink {
    pub(crate) path: String,
}

/// Window menu: bring one workspace window to the front (app/workspace_windows/).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ActivateGhostexGpuiWindow {
    pub(crate) number: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct NewTerminalTabInPane {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SplitPaneRightWithNewTerminal {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SplitPaneBelowWithNewTerminal {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RotateAgentsPanesForPane {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct AppendFullWidthTerminalRowForPane {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleFocusModeForPane {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct MergeAllTabsForPane {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseAgentsPane {
    pub(crate) pane_id: u64,
}

/// The split-pane grip's Open in a Popup: the pane's session in a window of its own
/// (app/session_popup/).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenAgentsPaneInNewWindow {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SelectAgentsWorkspaceTab {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseAgentsWorkspaceTab {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseAgentsWorkspaceTabsByScope {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
    pub(crate) scope: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SleepAgentsWorkspaceTabsByScope {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
    pub(crate) scope: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RenameAgentsWorkspaceTab {
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct FocusAgentsWorkspaceTab {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ForkAgentsWorkspaceTab {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ReloadAgentsWorkspaceTab {
    pub(crate) pane_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentsWorkspaceTabCloseScope {
    Close,
    CloseLeft,
    CloseOthers,
    CloseRight,
}

impl AgentsWorkspaceTabCloseScope {
    pub(crate) fn from_action_value(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Close),
            1 => Some(Self::CloseLeft),
            2 => Some(Self::CloseOthers),
            3 => Some(Self::CloseRight),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentsWorkspaceTabSleepScope {
    Sleep,
    SleepLeft,
    SleepOthers,
    SleepRight,
}

impl AgentsWorkspaceTabSleepScope {
    pub(crate) fn from_action_value(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Sleep),
            1 => Some(Self::SleepLeft),
            2 => Some(Self::SleepOthers),
            3 => Some(Self::SleepRight),
            _ => None,
        }
    }
}

/// A row of the voice panel's gear menu: `voiceAgentCallMode` (`pushToTalk` or `regular`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SetVoiceAgentCallMode {
    pub(crate) push_to_talk: bool,
}

/// The header headset arrow's "All sessions": starts the all-sessions call, or widens the open one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct VoiceCallAllSessions;

/// A row of the header's Claude cloud menu (render/workarea_header/claude_cloud_button.rs) for the
/// cloud session the work area showed when it opened: `pick` names the row
/// (`claude_cloud_pick_id`), `account_id` the account an account row runs the session on.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ClaudeCloudMenuPicked {
    pub(crate) shell_session_id: u64,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) pick: &'static str,
    pub(crate) account_id: Option<String>,
}

/// A row of the header's box chip menu (render/workarea_header/box_chip.rs) for the Cloud Box the
/// work area's session ran on when the menu opened.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloudBoxMenuPicked {
    pub(crate) shell_session_id: u64,
    pub(crate) box_id: String,
    pub(crate) pick: &'static str,
}

/// The header headset arrow's "This session: <title>": a call about the session the work area
/// showed when the menu opened (raw ids of its computer; `remote_machine` names a connected one).
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct VoiceCallAboutSession {
    pub(crate) remote_machine: Option<String>,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    /// The arrow's "Call <GBot>" on a GBot's chat: a call with that GBot about the chat
    /// (voice_agent/gbot_call.rs).
    pub(crate) gbot: bool,
}

/// A row of the voice panel's speed menu: `voiceAgentSpeed` in hundredths (120 is 1.2×).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SetVoiceAgentSpeed {
    pub(crate) hundredths: u16,
}

/// A row of a voice panel line's right-click menu: puts `text` on the clipboard
/// (voice_agent/panel_copy.rs).
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CopyVoiceAgentText {
    pub(crate) text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SetBrowserDeviceView {
    pub(crate) pane_id: u64,
    pub(crate) device_view: crate::app::model::BrowserDeviceView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SetBrowserPageAppearance {
    pub(crate) appearance: crate::cef::BrowserPageAppearance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct NewBrowserTabInPane {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SplitBrowserPaneRightWithBrowserTab {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SplitBrowserPaneBelowWithBrowserTab {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SelectBrowserTabInPane {
    pub(crate) pane_id: u64,
    pub(crate) tab_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseBrowserTabInPane {
    pub(crate) pane_id: u64,
    pub(crate) tab_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SleepBrowserTabInPane {
    pub(crate) pane_id: u64,
    pub(crate) tab_id: u64,
}

/// Duplicate Tab on a browser tab's right-click menu (browser_closed_tabs.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct DuplicateBrowserTab {
    pub(crate) pane_id: u64,
    pub(crate) tab_id: u64,
}

/// Reopen Tab there; the tab is the one the menu is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ReopenClosedBrowserTab {
    pub(crate) pane_id: u64,
    pub(crate) tab_id: u64,
}

/// Mute Tab and Unmute Tab on a browser tab's right-click menu (browser_tab_sound.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleBrowserTabMuted {
    pub(crate) tab_id: u64,
}

/// Pop Out on a browser tab's right-click menu (side_panel_window/tab_window.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct PopOutBrowserTab {
    pub(crate) tab_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunBrowserFeedbackTool;

/// The Annotate hotkey: Files answers it for an HTML or Markdown file (`native_docs/annotate.rs`),
/// the root for the Browser page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleAnnotate;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleBrowserDevTools {
    pub(crate) pane_id: u64,
}

/// The Browser toolbar ⋯ menu's "Page looks wrong?" row, shown while Windowless web views draws
/// the pages: asks to turn it off and restart (app/windowless_switch_back.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct UseOlderPageDrawing;

/// The Browser toolbar ⋯ menu's History row (titlebar/browser_menu.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenBrowserPaneHistory {
    pub(crate) pane_id: u64,
}

/// The Browser toolbar ⋯ menu's Page Size row: opens the page-size menu under the ⋯ button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ShowBrowserPageSizeMenu {
    pub(crate) pane_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ResetBrowserZoom;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenGpuiWorkspaceInTarget {
    pub(crate) target_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SelectGpuiTitlebarMode {
    pub(crate) mode_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ReloadGpuiTitlebarView {
    pub(crate) mode_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SleepGpuiTitlebarView {
    pub(crate) mode_index: u64,
}

/// The view panel's tab strip. Every row identifies its view by `TitlebarMode::switcher_index`, the
/// same id the older view actions use, so a menu row and a hotkey name the same view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenGpuiViewTab {
    pub(crate) mode_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenNewBrowserTabFromViewMenu;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseGpuiViewTab {
    pub(crate) mode_index: u64,
}

/// Pin or unpin a tab of the view panel's strip. `browser_tab_id` names one of the Browser's pages;
/// without it the row is the view `mode_index` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleGpuiViewStripTabPinned {
    pub(crate) mode_index: u64,
    pub(crate) browser_tab_id: Option<u64>,
}

/// A side chat tab's right-click rows (`app/side_chat_panel/`). `tab_id` is its `SideChatTabId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct BringBackGpuiSideChatTab {
    pub(crate) tab_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct DeleteGpuiSideChatTab {
    pub(crate) tab_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseGpuiSideChatTab {
    pub(crate) tab_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct PopOutGpuiViewTab {
    pub(crate) mode_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleGpuiViewPanelMaximized;

/// `Show in ▸ This Project` and `Show in ▸ This Space`: one override each, ticked when the view is
/// currently shown there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleGpuiViewProjectScope {
    pub(crate) mode_index: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleGpuiViewSpaceScope {
    pub(crate) mode_index: u64,
    pub(crate) space_key: String,
}

/// `Hidden here ▸`: clear the override that hides this view in this project, so it comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ShowGpuiHiddenViewHere {
    pub(crate) mode_index: u64,
}

/// "Choose where it's shown…": Settings, on the Extensions page, with this view's scope editor open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenGpuiViewScopeSettings {
    pub(crate) mode_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarAction {
    pub(crate) action_index: u64,
}

/// A Global Action row of the Start menu, by id: it runs as `runSidebarCommand` with the global
/// scope, in the active project.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarGlobalAction {
    pub(crate) command_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarGitMenuAction {
    pub(crate) row_index: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CopyGpuiTitlebarGitBranch;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenGpuiTitlebarGitCommitScreen;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarGitRemoteSync;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarHelpQuestion {
    pub(crate) question_index: u64,
}

/// A row of the Broadcasting pill's menu: turns Broadcast mode off, and with `stop_automatic` also
/// turns off Turn on Broadcast mode automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct TurnOffGpuiBroadcastMode {
    pub(crate) stop_automatic: bool,
}

/// A row of the top bar's Updates list: Update all, or open Settings > Updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarUpdates {
    pub(crate) update_all: bool,
}

/// An item row of the top bar's Updates list: runs (or retries) that item's update, or opens
/// Settings > Updates when only the page can finish it. The list stays open to show its spinner.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RunGpuiTitlebarUpdateItem {
    pub(crate) id: String,
}

/// The dismiss button of an item in the top bar's Updates list: hides that item at its current
/// version from the notification and its count until a newer one appears (`error` is a failed
/// item's message, so its failure and the button's red clear too).
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct DismissGpuiTitlebarUpdateFailure {
    pub(crate) id: String,
    pub(crate) error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct FocusGpuiTitlebarResourceSession {
    pub(crate) session_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct OpenGpuiTitlebarResourceUrl {
    pub(crate) url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct StartGpuiKeepAwakePeriod {
    pub(crate) duration_minutes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SelectBrowserProfile {
    pub(crate) pane_id: u64,
    pub(crate) profile_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CreateBrowserProfile {
    pub(crate) pane_id: u64,
}

/// A Profile menu's Modify… row: Settings > Browser > Browser Profiles (app/browser_profile_settings.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ModifyBrowserProfiles;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct CloseCommandPaneTabsByScope {
    pub(crate) group_id: u64,
    pub(crate) session_id: u64,
    pub(crate) scope: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct SleepCommandPaneTabsByScope {
    pub(crate) group_id: u64,
    pub(crate) session_id: u64,
    pub(crate) scope: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct RenameCommandPaneTab {
    pub(crate) group_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct DelayedSendCommandPaneTab {
    pub(crate) group_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct ToggleCloseAfterDoneCommandPaneTab {
    pub(crate) group_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct FocusCommandPaneTab {
    pub(crate) group_id: u64,
    pub(crate) session_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandPaneTabCloseScope {
    Close,
    CloseLeft,
    CloseOthers,
    CloseRight,
}

impl CommandPaneTabCloseScope {
    pub(crate) fn action_value(self) -> u8 {
        match self {
            Self::Close => 0,
            Self::CloseLeft => 1,
            Self::CloseOthers => 2,
            Self::CloseRight => 3,
        }
    }

    pub(crate) fn from_action_value(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Close),
            1 => Some(Self::CloseLeft),
            2 => Some(Self::CloseOthers),
            3 => Some(Self::CloseRight),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandPaneTabSleepScope {
    Sleep,
    SleepLeft,
    SleepOthers,
    SleepRight,
}

impl CommandPaneTabSleepScope {
    pub(crate) fn action_value(self) -> u8 {
        match self {
            Self::Sleep => 0,
            Self::SleepLeft => 1,
            Self::SleepOthers => 2,
            Self::SleepRight => 3,
        }
    }

    pub(crate) fn from_action_value(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Sleep),
            1 => Some(Self::SleepLeft),
            2 => Some(Self::SleepOthers),
            3 => Some(Self::SleepRight),
            _ => None,
        }
    }
}

/// The Try again link an extension's web block shows while the browser component's download has
/// failed (app/extensions/web_blocks.rs): the block draws without the app's context, so its press
/// reaches the app as this action (CDXC:CefRuntime 2026-12-03 in app/web_runtime_install.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct TryWebRuntimeDownloadAgain;
