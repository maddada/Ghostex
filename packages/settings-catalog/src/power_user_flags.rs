//! Power User Flags: the Settings rows that only people on Experience › Advanced see. Each page
//! that has some keeps them together in a collapsed "Power User Flags" section at its bottom (the
//! desktop's fold row, `settings_modal/fields/advanced.rs`); the rows never move to another page.
//! The section is hidden unless the saved Experience level is Advanced, or one of that page's
//! flags whose row this platform shows differs from its default, so nobody loses a setting they
//! changed. Settings search finds a flag only while its page's section shows, except the
//! `FOUND_BY_SEARCH` ones. The desktop,
//! `ghostex settings` and the Help files read these tables; the phone keeps its own Settings >
//! Advanced page.
//!
//! CDXC:Settings 2026-12-05 DECISION:
//! User, Q565, asked whether a changed flag should still open its page's section on Chill and
//! Regular: "Keep the rule". Only a flag whose row this platform shows counts (`page_shown`): on
//! Linux the Theme page stayed open over the macOS-only menu blur rows, which nobody there can see
//! or change. Supersedes the date of the 2026-11-27 decision below and keeps its words.
//! The 2026-11-27 decision:
//! User: "ok i changed my mind, i don't want advanced flag like this as a new page.. i think let's
//! just hide settings from the advanced area of each page we currently have unless the user has
//! "Advanced" mode enabled. my picks above is everything that should be set to that basically but
//! no moving stuff. call it "Power User Flags" not advanced settings". The picks are the rows of
//! the Advanced Flags research page the user ticked, each kept on the page it lives on today. Rows
//! of the old Advanced folds that were not picked show with the page's other rows. What turns it
//! on: picking Advanced in Settings > Experience (picking Chill or Regular turns it off), saved as
//! `experienceLevel`. People who already changed a flag: "that page's Power User Flags section
//! still shows". Coordinators: "let's not add coordinator tab please keep all coordinator stuff in
//! the coordinator page", so no coordinator row moved off that page; since 2026-12-12 (Q1111),
//! per-project coordinator guards moved into the Customize coordinator modal on Settings >
//! Coordinators instead of a separate Power User Flags section. Phone: desktop first, with JS-only
//! parity in Coordinators settings.
//! This supersedes the Advanced fold of CDXC:Settings 2026-10-29 (data/sections.rs).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/search.rs (`RowTier`), store.rs
//! (`power_user_flags_shown`), tabs/general/experience/page.rs (saving the level).

use crate::availability;
use crate::default_agent::{DEFAULT_AGENT_SETTING_KEY, PROMPT_AGENT_SETTING_KEY};
use crate::experience::{Preset, AREAS};
use crate::json::ToJson;
use crate::Platform;
use serde_json::{Map, Value};

/// The section's title on every page.
pub const SECTION_TITLE: &str = "Power User Flags";

/// The Experience level the user last picked for the whole app (`chill`, `regular` or
/// `advanced`); empty until they pick one. Advanced shows every page's Power User Flags.
pub const LEVEL_KEY: &str = "experienceLevel";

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
            "terminalBackgroundImage",
            "terminalBackgroundImageOpacity",
            "terminalBackgroundOpacity",
        ],
    },
    PageFlags {
        page: "textFonts",
        keys: &[
            "terminalBoldUsesHeavierFont",
            "sessionChatTextStrengthPercent",
            "sessionChatMutedThinking",
            "terminalFontWeight",
            "terminalLineHeight",
            "terminalLetterSpacing",
        ],
    },
    PageFlags {
        page: "sizeZoom",
        keys: &["sidebarDefaultWidthPx", "commandsPanelDefaultHeightPx"],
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
            "commandsPanelSide",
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
            "ghosttySettingsActions",
            "terminalViewWidthMode",
            "terminalViewWidthPercent",
            "terminalWidthApplyToCommandPaneTerminals",
            "terminalPaneHorizontalPaddingPx",
            "terminalPaneVerticalPaddingPx",
            "terminalCursorStyleBlink",
            "clickToWakeSleepingSessions",
            "showQuickModelPickerInTerminal",
            "showSessionIdInTerminalPanes",
            "commandsPanelAutoMinimize",
            "commandsPanelAutoMinimizeDelaySeconds",
            "promptEditorBackend",
            "terminalScrollbackLimitMb",
            "terminalCopyOnSelect",
            "terminalConfirmCloseSurface",
            "terminalClipboardTrimTrailingSpaces",
            "terminalClipboardPasteProtection",
            "terminalPastePreviewableImages",
            "terminalMouseHideWhileTyping",
            "terminalScrollbar",
            "terminalMouseScrollMultiplierPrecision",
            "terminalMouseScrollMultiplierDiscrete",
            "terminalScrollToBottomWhenTyping",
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

/// Whether the saved Experience level (`value(LEVEL_KEY)`) is Advanced.
pub fn level_is_advanced(value: &dyn Fn(&str) -> Value) -> bool {
    value(LEVEL_KEY).as_str() == Some("advanced")
}

// CDXC:Settings 2026-12-21 DECISION: Q2195, Queue while working stays hidden outside
// Advanced, even when it or another Chat flag has changed. Keep the saved choice in effect.
const ADVANCED_ONLY: &str = "chatQueueWhileWorking";

/// Whether page `page` shows its Power User Flags section: on Advanced, or while one of its flags
/// differs from its default (`is_modified`) and its row exists on `platform` (`read` gives another
/// setting's saved value as text, for rows another setting hides; `availability::row_hidden`).
/// The prompts' agent counts as changed only while it differs from the Default agent it goes along
/// with (default_agent.rs), so picking a default never opens the section.
pub fn page_shown(
    page: &str,
    advanced: bool,
    platform: Platform,
    is_modified: &dyn Fn(&str) -> bool,
    read: &dyn Fn(&str) -> Option<String>,
) -> bool {
    advanced
        || keys_of(page).iter().any(|key| {
            *key != ADVANCED_ONLY
                && is_modified(key)
                && !availability::row_hidden(platform, key, read)
                && !(*key == PROMPT_AGENT_SETTING_KEY
                    && read(PROMPT_AGENT_SETTING_KEY) == read(DEFAULT_AGENT_SETTING_KEY))
        })
}

/// Flags Settings search finds even while their page's section is hidden.
///
/// CDXC:Settings 2026-12-22 DECISION:
/// User, on a second Mac left on Regular with nothing changed: "we have toggle to move buttons to the right side on mac os but i don't see it on my mac14 pls fix dont know why". Searching Settings shows Close buttons at every Experience level, with a line saying where its page is listed. It stays a Power User Flag and Window & Layout stays out of the page list on Chill and Regular (Q1459 in the desktop's settings_modal/rail.rs); this narrows the 2026-11-27 rule for this one row only.
const FOUND_BY_SEARCH: &[&str] = &["closeButtonsOnRight"];

/// Whether Settings search finds flag `key` while its page's section is hidden.
pub fn found_by_search(key: &str) -> bool {
    FOUND_BY_SEARCH.contains(&key)
}

/// The flags of every page whose section is hidden: the pages leave them out, and so does Settings
/// search except for the [`found_by_search`] ones.
pub fn hidden_keys(
    advanced: bool,
    platform: Platform,
    is_modified: &dyn Fn(&str) -> bool,
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<&'static str> {
    if advanced {
        return Vec::new();
    }
    PAGES
        .iter()
        .flat_map(|flags| {
            let hidden = !page_shown(flags.page, false, platform, is_modified, read);
            flags
                .keys
                .iter()
                .copied()
                .filter(move |key| hidden || *key == ADVANCED_ONLY)
        })
        .collect()
}

/// Puts the level back to Regular, the first-run level, for someone the 2026-11-27 start-up step
/// set to Advanced only because their Experience settings were never touched: the level is still
/// Advanced and every setting an Experience area sets still holds its default (the defaults are
/// Advanced's values). Only the level changes; the area settings and every other setting stay.
/// Returns whether it changed `settings`.
///
/// CDXC:Settings 2026-12-05 DECISION:
/// The 2026-11-27 step ("Migrate them") saved Advanced for everyone whose areas matched Advanced,
/// which included everyone who had never opened Experience, so they saw every page's Power User
/// Flags. User, Q564: "A. Fix both": the step is gone, and the desktop runs this once, behind its
/// own marker file, only where the old step's marker says it saved Advanced
/// (`restore_untouched_level_once` in apps/desktop/src/shared_settings/experience_level.rs). Someone
/// who picked Advanced on purpose but never changed an area's switch cannot be told apart and goes
/// to Regular too; clicking the Advanced card brings the flags back. Supersedes CDXC:Settings
/// 2026-11-27 "Migrate them".
pub fn restore_untouched_level(settings: &mut Map<String, Value>) -> bool {
    if settings.get(LEVEL_KEY).and_then(Value::as_str) != Some(Preset::Advanced.id()) {
        return false;
    }
    let untouched = AREAS.iter().flat_map(|area| area.keys()).all(|key| {
        let default = crate::default_value(key).map(|value| value.to_json().to_value());
        settings
            .get(key)
            .is_none_or(|value| Some(value) == default.as_ref())
    });
    if !untouched {
        return false;
    }
    settings.insert(
        LEVEL_KEY.to_string(),
        Value::String(crate::experience::FIRST_RUN_PRESET.id().to_string()),
    );
    true
}
