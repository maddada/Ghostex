//! "Everything else" (`everythingElse/setting/<settings key>`): every setting a settings export may
//! carry that no other Sync switch covers, minus what belongs to one computer.
//!
//! CDXC:SettingsSync 2026-12-28 DECISION:
//! User (Live page Q3318, Q3319, after "i believe we currently sync settings up to main pc and share with all other machines"): about 250 settings had no Sync switch, so they were set by hand on every computer. A new switch, Everything else, shares them and is "on for everyone who has a main computer". The coordinator, for the user, the same day: a computer keeps a copy of its own settings first and can go back with one click; computers whose settings differ are never overwritten silently (own_report.rs); and what belongs to one computer (paths, screens, permissions, hardware, sign-ins, tokens, Autopilot's own choices, power and startup) never travels.
//!
//! A new setting joins by itself when a settings export carries it. One that names a program, a
//! folder, a screen, a permission or anything else of a single computer goes in
//! [`STAYS_ON_EACH_COMPUTER`] in the same change that adds it.

use std::sync::OnceLock;

use ghostex_settings_catalog::availability::{platform_defaults, row_hidden};
use ghostex_settings_catalog::Platform;

use super::{category_setting_keys, SYNC_CATEGORIES};

pub const EVERYTHING_ELSE_CATEGORY: &str = "everythingElse";
pub const EVERYTHING_ELSE_SWITCH: &str = "syncEverythingElse";

/// Settings an export carries (the user moves a file on purpose) that never sync by themselves,
/// because they are about the computer they are set on.
pub const STAYS_ON_EACH_COMPUTER: &[&str] = &[
    // A folder of that computer.
    "agentsFolder",
    // What agents may do there.
    "agentPermissionLevel",
    "agentAcceptAllEnabled",
    "agentApprovePlanExit",
    "agentCheckDeletesWithSupervisor",
    "approvalsRequirePresence",
    "chatStatusLineCommandEnabled",
    "claudeInChrome",
    "agentHooksAutoInstall",
    "useAgentHooks",
    "gbotsChiefAddsOnItsOwn",
    // Freefall moves that computer's mouse and sees its screen and apps.
    "freefallAllowDrive",
    "freefallCustomModel",
    "freefallDecider",
    "freefallInputMode",
    "freefallLiveModel",
    "freefallModel",
    "freefallStartIn",
    "freefallTargetApp",
    // Power, sleep, starting up and what is kept in memory.
    "autoSleepAgentIdleMinutes",
    "autoSleepBrowserIdleMinutes",
    "autoSleepCodeEditorIdleMinutes",
    "autoSleepFavoriteAgentSessions",
    "autoSleepGitEditorIdleMinutes",
    "autoSleepProjectEditorIdleMinutes",
    "autoSleepRequireAgentResumeCommand",
    "codexSharedByNativeChats",
    "connectorsStartWhenUsed",
    "connectorsStartWithEveryChat",
    "coordinatorContinueWorkersAfterRestart",
    "hideKeepAwakeTitlebarControl",
    "keepAwakeActivateOnExternalDisplay",
    "keepAwakeActivateOnLaunch",
    "keepAwakeAllowDisplaySleep",
    "keepAwakeAlways",
    "keepAwakeBatteryThresholdPercent",
    "keepAwakeDeactivateOnLowPowerMode",
    "keepAwakeDeactivateOnUserSwitch",
    "keepAwakeDefaultDurationMinutes",
    "keepAwakePreventLidSleep",
    "keepAwakeRemoteDisplay",
    "keepAwakeScreenUnlocked",
    "keepAwakeWhileWorkingSessions",
    "keepViewsLoaded",
    "openAppAtLogin",
    "projectSwitchKeepAliveMinutes",
    "resumeSessionsAfterRestart",
    "startServerAtLogin",
    // Its disk: these delete folders and warn about its own space.
    "cleanUpMergedThreads",
    "computerLoadWarningsEnabled",
    "storageBuildOutputIdleDays",
    "storageClearAgentTemp",
    "storageClearBuildOutput",
    "storageLowSpaceWarning",
    "storageRemoveTestCopies",
    "storageWorktreeIdleDays",
    // Cloud Boxes it started: what they may cost and when they are deleted.
    "agentboxDefaultLocation",
    "cloudBoxesDeleteStoppedAfterDays",
    "cloudBoxesIdleStopMinutes",
    "cloudBoxesMonthlyCapUsd",
    // Its screen, graphics, mouse, trackpad and voices.
    "closeButtonsOnRight",
    "commandsPanelDefaultHeightPx",
    "ghostexCaptureEnabled",
    "readAloudVoice",
    "remoteScreenNotificationTarget",
    "remoteScreenQuality",
    "remoteScreenReverseMouseScroll",
    "remoteScreenReverseTrackpadScroll",
    "terminalMouseScrollMultiplierDiscrete",
    "terminalMouseScrollMultiplierPrecision",
    "terminalScrollbackLimitMb",
    "windowGlassMenuBlurRadius",
    "windowGlassMenuBlurRadiusLight",
    "windowGlassWindowsBlur",
    "windowlessWebViews",
    // How wide things are, which depends on how large its screen is.
    "sessionChatCustomTranscriptWidthEnabled",
    "sessionChatTranscriptWidthPercent",
    "terminalPaneHorizontalPaddingPx",
    "terminalPaneVerticalPaddingPx",
    "terminalViewWidthMode",
    "terminalViewWidthPercent",
    "terminalWidthApplyToCommandPaneTerminals",
    "workspacePaneGap",
    // Programs, commands, folders and network of that computer, and a service whose key it holds.
    "codeServerLinkVscodeUserConfig",
    "codeServerUseVscodeInsidersUserConfig",
    "customDefaultEditorCommand",
    "customSessionTitleGenerationCommand",
    "defaultEditorCommand",
    "downloadProxy",
    "downloadProxyUrl",
    "globalWorktreeCommand",
    "promptEditorBackend",
    "voiceAgentProvider",
    "windowsTerminalBackend",
    // Its own updates and what it writes to its logs.
    "debuggingMode",
    "updatesCheckAgents",
    "updatesCheckExtensions",
    "updatesCheckGhostex",
    "updatesCheckTools",
];

/// A setting that isn't the same on every system: a row only some systems have (elsewhere its value
/// is a default nobody chose or can see, which would replace a real choice), or one whose default
/// differs.
fn differs_between_systems(key: &str) -> bool {
    !platform_defaults(key).is_empty()
        || [Platform::MacOs, Platform::Windows, Platform::Linux]
            .into_iter()
            .any(|platform| row_hidden(platform, key, |_| None))
}

/// The settings keys of [`EVERYTHING_ELSE_CATEGORY`].
pub(super) fn everything_else_keys() -> &'static [&'static str] {
    static KEYS: OnceLock<Vec<&'static str>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let covered: std::collections::BTreeSet<&str> = SYNC_CATEGORIES
            .iter()
            .map(|category| category.prefix)
            .chain([super::ALWAYS_CATEGORY])
            .filter(|prefix| *prefix != EVERYTHING_ELSE_CATEGORY)
            .flat_map(category_setting_keys)
            .collect();
        crate::settings_transfer::transfer_settings()
            .iter()
            .map(|setting| setting.key.as_str())
            .filter(|key| {
                !covered.contains(key)
                    && !STAYS_ON_EACH_COMPUTER.contains(key)
                    && !differs_between_systems(key)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nobody sees a permission or a power setting arrive from another computer, so this list is
    /// held here: what an agent may do, what deletes files and what starts by itself stays put.
    #[test]
    fn what_belongs_to_one_computer_never_travels() {
        let keys = everything_else_keys();
        for stays in [
            "agentPermissionLevel",
            "agentAcceptAllEnabled",
            "approvalsRequirePresence",
            "trustProjectFoldersAutomatically",
            "nativeNeverStopApprovals",
            "freefallAllowDrive",
            "homeSecretFolders",
            "startServerAtLogin",
            "cleanUpMergedThreads",
            "globalWorktreesFolder",
            "dictateMicrophone",
            "interfaceScalePercent",
            "windowsTerminalBackend",
            EVERYTHING_ELSE_SWITCH,
        ] {
            assert!(!keys.contains(&stays), "{stays} must stay on its computer");
        }
        for travels in ["markedHandovers", "chatCopyOnSelect", "language"] {
            assert!(keys.contains(&travels), "{travels} is shared");
        }
        for key in STAYS_ON_EACH_COMPUTER {
            assert!(
                ghostex_settings_catalog::default_value(key).is_some(),
                "{key} is no longer a setting"
            );
        }
        // Each setting syncs under one switch only.
        for category in SYNC_CATEGORIES {
            if category.prefix != EVERYTHING_ELSE_CATEGORY {
                for key in category_setting_keys(category.prefix) {
                    assert!(!keys.contains(&key), "{key} is under two switches");
                }
            }
        }
    }
}
