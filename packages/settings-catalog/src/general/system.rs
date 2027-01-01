use crate::data::*;
use crate::json::opt;
use crate::rows::{option, row, section, Section};

/// CDXC:ComputerStartup 2026-11-06 DECISION: User: "add a button to enable starting gxserver on start up + be able to launch the app itself on start up + continue sessions that were running when the pc shut down or lost power. all of these cascading in a nice intuitive way please". One section, on General since 2026-12-28 (CDXC:Settings in layout.rs): the server switch, and under it the two switches that only work while it is on.
pub(crate) fn computer_startup() -> Section {
    section(
        "computerStartup",
        "When your computer starts",
        vec![
            row(
                "startServerAtLogin",
                "Start Ghostex's server when you log in",
                "Runs Ghostex's server in the background from the moment you log in, so your other computers, your phone and coordinators keep working while the app is closed.",
            ),
            row(
                "openAppAtLogin",
                "Also open the Ghostex app",
                "Opens the Ghostex window after the server starts at login. Needs Start Ghostex's server when you log in.",
            ),
            row(
                "resumeSessionsAfterRestart",
                "Resume sessions after a restart or power loss",
                "Continues the agent sessions that were running when the computer shut down, restarted or lost power, each in its own chat. Sessions you closed, slept or that had already ended stay as they were. Needs Start Ghostex's server when you log in.",
            ),
        ],
    )
}

/// CDXC:MemoryGuard 2026-11-14 DECISION in server/src/memory_guard/mod.rs: on by default ("i want this on by default too"), its notification switch shown only while it is on.
pub(crate) fn memory_guard() -> Section {
    section(
        "memoryGuard",
        "Memory",
        vec![
            row(
                "memoryGuardEnabled",
                "Stop sessions that run the computer out of memory",
                "When this computer is about to run out of memory, Ghostex stops the build, test run or dev server an agent started that uses the most, restarts an agent that grew too big, and as a last step stops the session so you can resume it. Apps outside Ghostex are never touched.",
            ),
            row(
                "memoryGuardNotify",
                "Notify me when it steps in",
                "A notification on this computer and your phone whenever Ghostex stops or restarts something to free memory. Needs Stop sessions that run the computer out of memory.",
            ),
        ],
    )
}

pub(crate) fn auto_sleep() -> Section {
    section(
        "autoSleep",
        "Auto Sleep",
        vec![
            // CDXC:Settings 2026-10-29 DECISION (cleanup Q17): one Views auto sleep after row sets the four
            // per-view times; the per-view rows stay under Show Advanced.
            row("autoSleepViews", "Views auto sleep after", "When inactive VS Code, Git, Project and Browser panes sleep, or Off. Sets the four per-view times: VS Code, Git and Project below, and Browser sleeps after on Settings > Browser.")
            .num_options(AUTO_SLEEP_IDLE_MINUTE_OPTIONS),
            row(
                "autoSleepCodeEditorIdleMinutes",
                "VS Code sleeps after",
                "Choose when inactive VS Code panes sleep, or turn Auto Sleep off. Off also keeps Code awake when more than three views are open.",
            )
            .num_options(AUTO_SLEEP_IDLE_MINUTE_OPTIONS),
            row(
                "autoSleepGitEditorIdleMinutes",
                "Git sleeps after",
                "Choose when inactive Git panes sleep, or turn Auto Sleep off.",
            )
            .num_options(AUTO_SLEEP_IDLE_MINUTE_OPTIONS),
            row(
                "autoSleepProjectEditorIdleMinutes",
                "Project sleeps after",
                "Choose when inactive Project panes sleep, or turn Auto Sleep off. Off also keeps Files and other project views awake when more than three views are open.",
            )
            .num_options(AUTO_SLEEP_IDLE_MINUTE_OPTIONS),
            row(
                "keepViewsLoaded",
                "Keep views loaded",
                "Keep the side panel views you open loaded when you switch projects or workspaces, without the three-view limit or the previous project's time limit. Auto Sleep and Sleep still apply. Uses more memory.",
            ),
            // CDXC:Settings 2026-11-11 DECISION in apps/desktop settings_modal/model.rs (`RailTier`, Q2511): moved here from Sidebar & Sessions; it is a sleep timer for the project you left.
            row(
                "projectSwitchKeepAliveMinutes",
                "Keep the last project running for",
                "After you switch to another project or Space, keep the terminals, chats, and view that were open in the previous project running for this many minutes so switching back is instant. 0 releases them right away. Keep views loaded (Auto Sleep) keeps every side panel view until its Auto Sleep time instead.",
            ),
            row(
                "autoSleepAgentIdleMinutes",
                "Terminal-based agents sleep after",
                "Choose when idle Terminal-based agent chats sleep, or turn Auto Sleep off. Native chats don't use this: Ghostex stops their idle agents by itself and starts them again when you send a message.",
            )
            .num_options(AUTO_SLEEP_IDLE_MINUTE_OPTIONS),
            row(
                "autoSleepRequireAgentResumeCommand",
                "Only sleep Terminal-based agents that can be resumed",
                "Only auto-sleep Terminal-based agent chats Ghostex can wake with a resume command.",
            ),
            row(
                "autoSleepFavoriteAgentSessions",
                "Sleep favourite Terminal-based chats too",
                "Allow favorite Terminal-based agent chats to auto-sleep.",
            ),
        ],
    )
}

pub(crate) fn power() -> Section {
    section(
        "power",
        "Power",
        vec![
            row(
                "keepAwakeAlways",
                "Always keep this computer awake",
                "It does not go to sleep by itself while Ghostex is open, even with no session running, so your phone and other computers can always reach it. The screen still turns off and locks as usual, and closing a laptop's lid still puts it to sleep.",
            ),
            row(
                "keepAwakeScreenUnlocked",
                "Keep the screen from locking",
                "The screen stays on and does not lock by itself while Ghostex is open, so anyone who walks up to this computer can use it. You can still lock it yourself.",
            ),
            row(
                "keepAwakeWhileWorkingSessions",
                "Keep awake for working sessions",
                "Keep the computer awake while sessions are working and for 20 minutes after.",
            ),
            row(
                "keepAwakeAllowDisplaySleep",
                "Let the display sleep while Keep Awake is on",
                "Keep the computer awake but allow the display to turn off.",
            ),
            row(
                "keepAwakeDefaultDurationMinutes",
                "Keep Awake lasts",
                "Choose the duration Keep Awake uses by default.",
            )
            .num_options(KEEP_AWAKE_DURATION_OPTIONS),
            row(
                "hideKeepAwakeTitlebarControl",
                "Hide Keep Awake from the sidebar menu",
                "Hide the Keep Awake entry from the sidebar menu.",
            ),
            row(
                "keepAwakePreventLidSleep",
                "Prevent lid-close sleep",
                "Optional. When Keep Awake is on, Ghostex can install a small privileged helper once so closing the lid stays awake only for that active keep-awake session.",
            ),
            row("keepAwakeRemoteDisplay", "Keep Remote screen available with the lid closed", "With Prevent lid-close sleep and Remote screen on, Keep Awake asks macOS to keep a display awake. This uses more battery and can delay automatic locking."),
            // CDXC:KeepAwake 2026-12-08 DECISION: Keep awake for working sessions is its own
            // everyday switch above; Turn on automatically holds On launch and External display
            // under Power User Flags, and Turn off automatically holds the three deactivation chips.
            row("keepAwakeActivation", "Turn on automatically", "When Keep Awake turns itself on: when Ghostex launches or when an external display is connected."),
            row("keepAwakeDeactivation", "Turn off automatically", "When Keep Awake turns itself off: in Low Power Mode, when this user session is no longer active, or below a battery level."),
            row(
                "keepAwakeActivateOnLaunch",
                "Activate on launch",
                "Start preventing sleep when Ghostex launches.",
            ),
            row(
                "keepAwakeActivateOnExternalDisplay",
                "Activate on external display",
                "Start preventing sleep when an external display is connected.",
            ),
            row(
                "keepAwakeBatteryThresholdPercent",
                "Battery threshold",
                "Stop preventing sleep below this battery level, or turn the rule off.",
            )
            .options(&[opt("Off", "0")])
            .option_list((0..17).map(|index| {
                let percent = 10 + index * 5;
                option(format!("{percent}%"), percent.to_string())
            })),
            row(
                "keepAwakeDeactivateOnLowPowerMode",
                "Deactivate in Low Power Mode",
                "Stop preventing sleep when Low Power Mode is enabled.",
            ),
            row(
                "keepAwakeDeactivateOnUserSwitch",
                "Deactivate on user switch",
                "Stop preventing sleep when this user session is no longer active.",
            ),
        ],
    )
}

pub(crate) fn sleeping_sessions() -> Section {
    section(
        "sleepingSessions",
        "Sleeping Sessions",
        vec![
            row("wakeSleepingSessionsOnSelect", "Selecting a sleeping session", "Wakes it: a sleeping session wakes as soon as you select it. Shows Resume: it opens with a Resume button instead, so switching sessions does not wake it by accident.",
            ),
        ],
    )
}
