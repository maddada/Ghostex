//! Power User Flags: the rarely needed Settings rows. Each page that has some keeps them together in
//! a collapsed "Power User Flags" section at its bottom (the desktop's fold row,
//! `settings_modal/fields/advanced.rs`), for everyone; the rows never move to another page, and
//! Settings search finds them all. The desktop, `ghostex settings` and the Help files read these
//! tables; the phone keeps its own Settings > Advanced page.
//!
//! CDXC:Settings 2026-12-27 DECISION:
//! User: "remove chill regular advanced please and just focus on optimizing advanced", then the
//! page's "Power User Flags: a closed fold at the end of each page". The section no longer waits
//! for a level: every page that has flags shows its closed fold, Window & Layout is always listed,
//! and Queue while working is an ordinary flag. Supersedes the parts of 2026-11-27, 2026-12-05
//! (Q565), 2026-12-12 (Q1459), 2026-12-21 (Q2195) and 2026-12-22 that hid flags outside Advanced.
//! What stays of 2026-11-27: "call it "Power User Flags" not advanced settings", and "no moving
//! stuff": the picks are the rows of the research page the user ticked, each on the page it lives
//! on. Coordinators: "let's not add coordinator tab please keep all coordinator stuff in the
//! coordinator page"; since 2026-12-12 (Q1111) per-project coordinator guards sit in the Customize
//! coordinator modal on Settings > Coordinators.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/search.rs (`RowTier`), store.rs
//! (`power_user_flags_shown`).

use crate::availability;
use crate::Platform;

/// The section's title on every page but Terminal ([`fold_title`]).
pub const SECTION_TITLE: &str = "Power User Flags";
/// The title of Terminal's fold and the small line under it.
///
/// CDXC:Settings 2026-12-27 DECISION in general/terminal.rs (`terminal`): the terminal's look is one fold for everyone, so on that page the section is named after what is in it.
pub const TERMINAL_FOLD_TITLE: &str = "Customize the terminal";
pub const TERMINAL_FOLD_NOTE: &str = "Colors, background, scrolling, copy and paste, shaders";
/// The same line where there are no shaders (they are macOS only).
pub const TERMINAL_FOLD_NOTE_WITHOUT_SHADERS: &str =
    "Colors, background, scrolling, copy and paste";

/// The title of page `page`'s fold.
pub fn fold_title(page: &str) -> &'static str {
    match page {
        "terminal" => TERMINAL_FOLD_TITLE,
        _ => SECTION_TITLE,
    }
}

/// The small line under page `page`'s fold title, for a page whose fold has one.
pub fn fold_note(page: &str, platform: Platform) -> Option<&'static str> {
    match (page, platform) {
        ("terminal", Platform::MacOs) => Some(TERMINAL_FOLD_NOTE),
        ("terminal", _) => Some(TERMINAL_FOLD_NOTE_WITHOUT_SHADERS),
        _ => None,
    }
}

/// One Settings page's flags. `page` is the page's tab id (`SettingsTabId::id` on the desktop).
#[derive(Clone, Copy, Debug)]
pub struct PageFlags {
    pub page: &'static str,
    pub keys: &'static [&'static str],
}

/// Every page's Power User Flags, in rail order.
///
/// CDXC:Settings 2026-12-10 DECISION:
/// User: "also we need to move a lot of stuff under power user flags so the area above is simpler pls". The rows they ticked on the picker page (Q1150-Q1163: Chat box buttons and looks, Sidebar card details and extras, parking details, terminal font tuning, window chrome knobs, Agents' quick-task, compaction and Ghostex AI rows, and the rest below) joined their pages' flags; Accounts and Remote stay as they were.
pub const PAGES: &[PageFlags] = &[
    PageFlags {
        page: "theme",
        keys: &[
            "windowGlassMenuBlurRadius",
            "windowGlassMenuBlurRadiusLight",
            "themeRoles",
        ],
    },
    PageFlags {
        page: "textFonts",
        keys: &["sessionChatTextStrengthPercent", "sessionChatMutedThinking"],
    },
    PageFlags {
        page: "sizeZoom",
        keys: &["sidebarDefaultWidthPx"],
    },
    PageFlags {
        page: "windowLayout",
        keys: &[
            "workspacePaneGap",
            "sidebarCollapseAnimationDurationMs",
            "closeSidePanelWithLastTab",
            "keepPageOpenWhenOpenedOutside",
            "closeButtonsOnRight",
            "scrollbars",
            "panelAnimationSpeed",
            "showActivePaneOutline",
            "workspaceActivePaneBorderColor",
            "workspaceActivePaneBorderColorLight",
        ],
    },
    PageFlags {
        page: "chat",
        keys: &[
            "workItemTopics",
            "chatSendOnPick",
            "chatAnswersWaitForIdle",
            "chatQueueWhileWorking",
            "chatInboxReplyArrow",
            "markedHandoversStyle",
            "markedHandoversEmoji",
            "markedHandoversHeadingStrength",
            "newChatTipsReset",
            "chatPageOpenTarget",
        ],
    },
    PageFlags {
        page: "chatBox",
        keys: &[
            "chatBranchChangedCard",
            "chatComposerMatchesTranscriptWidth",
            "chatStatusLineFontSize",
            "sessionChatConfirmEscapeInterrupt",
            "chatTabQueues",
            "chatAutoList",
            "chatComposerTerminalButton",
            "chatComposerMaximize",
            "chatComposerContextRing",
        ],
    },
    PageFlags {
        page: "chatTranscript",
        keys: &[
            "chatCopyOnSelect",
            "sessionChatCustomTranscriptWidthEnabled",
            "sessionChatTranscriptWidthPercent",
            "chatMessageLayout",
            "chatUserMessageStyle",
            "chatMessageSpacing",
            "chatVariedWorkingWords",
            "chatQuietViewCalm",
            "chatTypeToReply",
            "sessionChatFileEditPreviews",
            "chatAgentReplyBubble",
            "chatShowMessageSender",
        ],
    },
    PageFlags {
        page: "sidebarLook",
        keys: &[
            "highlightPendingQuestions",
            "showUntrackedProjectDiffWhenNoTrackedChanges",
            "hideComputerIconUntilHover",
            "markComputerYouAreOn",
            "sidebarMergeRepositoryCopies",
            "sidebarHideDisconnectedMachines",
            "allowSubprojectSessionGroups",
            "showSidebarSessionTooltips",
            "sidebarTooltipDelayMs",
            "dimSleepingSessions",
            "dimInactiveProjects",
            "sessionsBoldCoordinatorTitle",
            "showCoordinatorLinks",
            "unifiedWorkingSection",
            "groupWorkingSessions",
            "sidebarShowNewSessionButton",
            "sidebarHeaderNewSessionAlwaysShown",
            "showProjectIcons",
            "hideSessionAgentIconUntilHover",
            "hideLastActiveTimeOnSessionCards",
            "hideProjectHeaderDiffStats",
            "showProjectEditorDiffFileCount",
            "sidebarSessionLinks",
            "sidebarActiveProjects",
            "sidebarSpaceTint",
        ],
    },
    PageFlags {
        page: "sidebar",
        keys: &[
            "sidebarVisibilityMemory",
            "worktreeSessionsInProject",
            "pinnedSessionOrder",
            "createSessionOnSidebarDoubleClick",
            "closeEmptySessionsOnNew",
            "confirmSessionClose",
            "renameSessionOnDoubleClick",
            "sidebarSpaceFollowActiveSession",
            "sessionCardHoverButtons",
            "unifiedSessionCardHoverButtons",
            "titleSessionsByBranch",
            "showSessionCardHoverButtonsInContextMenu",
            "wakeSleepingSessionsOnSelect",
            "sleepSessionWhenParking",
            "autoParkWhenPullRequestMerges",
            "showTagMenuWhenParking",
            "unparkAfterSendingMessage",
            "sidebarSpaceSwitchBehavior",
        ],
    },
    PageFlags {
        page: crate::pages::FLOW_PAGE,
        keys: &[crate::pages::FLOW_BACK_FORWARD],
    },
    PageFlags {
        page: "terminal",
        keys: &[
            "terminalColorScheme",
            "terminalGhosttyTheme",
            "terminalGhosttyLightTheme",
            "terminalBackgroundMode",
            "terminalBackgroundModeLight",
            "workspaceBackgroundColor",
            "workspaceBackgroundColorLight",
            "terminalBackgroundOpacity",
            "terminalBackgroundImage",
            "terminalBackgroundImageOpacity",
            "terminalShadersEnabled",
            "terminalFontWeight",
            "terminalBoldUsesHeavierFont",
            "terminalLineHeight",
            "terminalLetterSpacing",
            "terminalCursorStyleBlink",
            "terminalViewWidthMode",
            "terminalViewWidthPercent",
            "terminalWidthApplyToCommandPaneTerminals",
            "terminalPaneHorizontalPaddingPx",
            "terminalPaneVerticalPaddingPx",
            "terminalScrollbackLimitMb",
            "terminalCopyOnSelect",
            "terminalConfirmCloseSurface",
            "terminalClipboardTrimTrailingSpaces",
            "terminalClipboardPasteProtection",
            "terminalPastePreviewableImages",
            "terminalMouseHideWhileTyping",
            "terminalScrollbar",
            "clickToWakeSleepingSessions",
            "showQuickModelPickerInTerminal",
            "showSessionIdInTerminalPanes",
            "promptEditorBackend",
            "terminalMouseScrollMultiplierPrecision",
            "terminalMouseScrollMultiplierDiscrete",
            "terminalScrollToBottomWhenTyping",
            "commandsPanelSide",
            "commandsPanelDefaultHeightPx",
            "commandsPanelAutoMinimize",
            "commandsPanelAutoMinimizeDelaySeconds",
            "ghosttySettingsActions",
        ],
    },
    PageFlags {
        page: "notifications",
        keys: &[
            "resetExpirySystemNotifications",
            "actionCompletionSound",
            "copySound",
            "showNotificationOnTerminalBell",
            "showAppIconUnreadBadge",
            "finishedWorkBorderColor",
            "workerNotifications",
        ],
    },
    PageFlags {
        page: "tools",
        keys: &[
            "changesHideTestFiles",
            "docsOpenFilesAsTabs",
            "codeServerLinkVscodeUserConfig",
            "codeServerUseVscodeInsidersUserConfig",
            "codeServerNewWindowsAsTabs",
            "terminalDevServerIgnoredPortRules",
            "videoFileOpenTarget",
            "audioFileOpenTarget",
            "fileChangesOpenTarget",
            "terminalDevServerDetectionEnabled",
        ],
    },
    PageFlags {
        page: "browser",
        keys: &[
            "reloadBrowserTabsOnStartup",
            "autoSleepBrowserIdleMinutes",
            "browserPagesInViewRow",
            "webRuntime",
        ],
    },
    PageFlags {
        page: "system",
        keys: &[
            "autoSleepCodeEditorIdleMinutes",
            "autoSleepGitEditorIdleMinutes",
            "autoSleepProjectEditorIdleMinutes",
            "keepViewsLoaded",
            "projectSwitchKeepAliveMinutes",
            "autoSleepRequireAgentResumeCommand",
            "autoSleepFavoriteAgentSessions",
            "hideKeepAwakeTitlebarControl",
            "keepAwakePreventLidSleep",
            "keepAwakeRemoteDisplay",
            "keepAwakeActivation",
            "keepAwakeDeactivation",
            "keepAwakeActivateOnLaunch",
            "keepAwakeActivateOnExternalDisplay",
            "keepAwakeBatteryThresholdPercent",
            "keepAwakeDeactivateOnLowPowerMode",
            "keepAwakeDeactivateOnUserSwitch",
            "memoryGuardNotify",
            "keepAwakeAllowDisplaySleep",
            "autoSleepViews",
        ],
    },
    PageFlags {
        page: "hotkeys",
        keys: &[
            "expandCollapsedProjectsOnJump",
            "sidebarSessionCycleSkipsSleeping",
        ],
    },
    PageFlags {
        page: "agents",
        keys: &[
            "claudeOneHourPromptCache",
            "chatStatusLineCommandEnabled",
            "chatStatusLineCommand",
            "piMessagesWhileWorking",
            "agentGhostexNote",
            "sessionDetailsClaudeTaskTools",
            "agentHooksAutoInstall",
            "readAgentLiveStatus",
            "useAgentHooks",
            "defaultPromptAgent",
            "defaultPromptAgentId",
            "newSessionAgentScope",
            "compactWorkersBeforeReturn",
            "leanCodexWorkers",
            "agentResumeHooks",
            "antigravityIdleCompaction",
            "antigravityIdleCompactAbove",
            "opencodeIdleCompaction",
            "opencodeIdleCompactAbove",
            "grokIdleCompaction",
            "grokIdleCompactAbove",
            "chiefShowOnAllSpaces",
            "homeSecretFolders",
            "gbotsChiefAddsOnItsOwn",
            "claudePromptSuggestions",
            "claudeInChrome",
        ],
    },
    PageFlags {
        page: "backgroundModel",
        keys: &["customTitleCommand", "customSessionTitleGenerationCommand"],
    },
    PageFlags {
        page: "accounts",
        keys: &[
            "claudeAutoRedeemResetsAtLimit",
            "codexAutoRedeemResetsAtLimit",
        ],
    },
    PageFlags {
        page: "remote",
        keys: &[
            "easyConnectRelay",
            "servedPorts",
            "allowedClientKeys",
            "pairingAddress",
            "binary",
            "gxserver",
            "rawStatus",
        ],
    },
    PageFlags {
        page: "debugging",
        keys: &["debuggingMode", "diagnosticLogging"],
    },
];

/// Whether `key` is a Power User Flag on any page.
pub fn is_flag(key: &str) -> bool {
    PAGES.iter().any(|page| page.keys.contains(&key))
}

/// The page whose Power User Flags hold `key`.
pub fn page_of(key: &str) -> Option<&'static str> {
    PAGES
        .iter()
        .find(|page| page.keys.contains(&key))
        .map(|page| page.page)
}

/// Page `page`'s flags (empty for a page with none).
pub fn keys_of(page: &str) -> &'static [&'static str] {
    PAGES
        .iter()
        .find(|flags| flags.page == page)
        .map_or(&[], |flags| flags.keys)
}

/// Whether page `page` shows its Power User Flags section: one of its flags' rows exists on
/// `platform` (`read` gives another setting's saved value as text, for rows another setting hides;
/// `availability::row_hidden`).
pub fn page_shown(page: &str, platform: Platform, read: &dyn Fn(&str) -> Option<String>) -> bool {
    keys_of(page)
        .iter()
        .any(|key| !availability::row_hidden(platform, key, read))
}
