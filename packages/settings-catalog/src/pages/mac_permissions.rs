use crate::rows::{row, section, Page, Section};

/// Settings > macOS Permissions: everything macOS has to allow before Ghostex can do it, named by
/// what it is for. The titles are the page's own (`MacPermissionId::title` in
/// packages/gx-protocol/src/mac_permissions.rs, where the user's decisions are); the desktop's
/// tabs/mac_permissions.rs tests that the two agree.
pub(crate) fn page() -> Page {
    Page {
        id: "macPermissions",
        title: "macOS Permissions",
        sections: vec![
            screen_and_apps(),
            voice_and_alerts(),
            files_and_startup(),
            asks_later(),
        ],
    }
}

fn screen_and_apps() -> Section {
    section(
        "screenAndApps",
        "Screen and apps",
        vec![
            row("macPermissionScreenshots", "Screenshots", "Lets Capture, and agents that look at this screen, take pictures of it. macOS lists it as Ghostex under Screen & System Audio Recording. Press Allow and follow the window beside System Settings."),
            row("macPermissionRemoteScreen", "Remote screen", "Lets you see and use this Mac from your other devices. macOS lists it as GhostexScreen, apart from Ghostex. Shown while Remote screen is on."),
            row("macPermissionComputerUse", "Computer Use", "Lets agents see, click and type in your apps. macOS lists it as Cua Driver. Shown once Fast Computer Use is installed."),
            row("macPermissionSpaceo", "SpaceO", "Lets agents use apps on a screen of their own. macOS lists it as spaceo. Shown once SpaceO is installed."),
            row("macPermissionFreefall", "Freefall", "Lets Freefall see your screen, click and type when you ask it to. macOS lists it as Ghostex. Shown while Freefall is on in Extensions."),
        ],
    )
}

fn voice_and_alerts() -> Section {
    section(
        "voiceAndAlerts",
        "Voice and alerts",
        vec![
            row(
                "macPermissionMicrophone",
                "Microphone",
                "Lets Dictation and Voice Agent hear you.",
            ),
            row(
                "macPermissionNotifications",
                "Notifications",
                "Lets Ghostex tell you when an agent finishes or needs you.",
            ),
        ],
    )
}

fn files_and_startup() -> Section {
    section(
        "filesAndStartup",
        "Files and startup",
        vec![
            row("macPermissionFolders", "All your folders", "Optional. Lets agents open any folder without macOS asking each time (Full Disk Access). It includes Mail and Messages."),
            row("macPermissionStartWithMac", "Start with this Mac", "Lets your agents come back by themselves after a restart. macOS lists it under Login Items & Extensions."),
        ],
    )
}

fn asks_later() -> Section {
    section(
        "asksLater",
        "macOS asks for these when they come up",
        vec![row("macPermissionsAskedLater", "Camera, Bluetooth, Local Network, Automation and App Management", "macOS asks for these by itself the first time a web page, your phone, a script or an agent needs one.")],
    )
}
