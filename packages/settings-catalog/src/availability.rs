//! Where a Settings row exists and what a setting defaults to on one platform. The desktop's native
//! Settings and its search, `ghostex settings` (gxserver) and the generated Help files all ask here, so a
//! row that does nothing on a platform disappears from every surface at once.
//!
//! CDXC:Theming 2026-10-16 DECISION:
//! User: "please let me adjust the app's blur and strength of transparency in windows when transparency is enabled". On Windows, while "What shows behind the glass" is Desktop and windows, Blur is shown again as Blur on Windows (`windowGlassWindowsBlur`: Acrylic, Plain blur or Off), because Windows draws that blur and has no radius to set; the Blur slider (`windowGlassBlurRadius`, and Settings > Terminal's Background blur) stays hidden there and still shows for Wallpaper only, Custom image and Live, where it blurs the picture. Blur on Windows exists on Windows only. Supersedes the 2026-10-04 "not appear on windows because it's not changeable" hiding of Blur for Desktop and windows; the macOS-only Menu blur slider stays hidden on Windows and Linux everywhere it is listed.
//! SEE-ALSO: apps/desktop/src/app/helpers/window_glass.rs (`WINDOW_GLASS_WINDOWS_BLUR`), apps/desktop/src/app/window/settings_modal/store.rs, apps/desktop/src/app/window/settings_modal/tabs/theme/transparency.rs, server/src/ghostex_cli/settings.rs.
//!
//! CDXC:Theming 2026-10-10 DECISION:
//! User: "please disable transparency by default on windows to make the app faster by default for users" (2026-10-04), then "turn blur off by default for windows in the setup" (2026-10-10). Enable transparency (`windowGlass`) defaults to Never (`opaque`) on Windows, in Settings and in the first-run setup's transparency switch, which starts off; macOS and Linux keep Dark only. A saved choice always wins.
//! SEE-ALSO: apps/desktop/src/app/helpers/window_glass.rs (`refresh_window_glass`), apps/desktop/src/app/window/onboarding/model.rs (the setup's starting value).

use crate::json::J;
use crate::Platform;

/// A row that exists on some platforms only, or that is hidden on one platform while another setting has
/// a given value.
struct RowAvailability {
    key: &'static str,
    /// Platforms with the row; empty means all of them.
    only_on: &'static [Platform],
    /// `(platform, key, value)`: hidden on `platform` while setting `key` holds `value`.
    hidden_while: Option<(Platform, &'static str, &'static str)>,
}

const ROWS: &[RowAvailability] = &[
    RowAvailability {
        key: "windowGlassBlurRadius",
        only_on: &[],
        hidden_while: Some((Platform::Windows, "windowGlassSource", "desktopAndWindows")),
    },
    RowAvailability {
        key: "windowGlassBlurRadiusLight",
        only_on: &[],
        hidden_while: Some((Platform::Windows, "windowGlassSource", "desktopAndWindows")),
    },
    RowAvailability {
        key: "windowGlassWindowsBlur",
        only_on: &[Platform::Windows],
        hidden_while: None,
    },
    RowAvailability {
        key: "windowGlassMenuBlurRadius",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "windowGlassMenuBlurRadiusLight",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    // CDXC:AppModal 2026-11-10 DECISION in apps/desktop/src/app/window/round_close_button.rs: User: "show this setting only on mac". Windows and Linux keep their close buttons on the right, so there is nothing to switch there.
    RowAvailability {
        key: "closeButtonsOnRight",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    // CDXC:ManagedTools 2026-10-14 DECISION: User: "SpaceO is macOS-only for now"; its Integrations rows leave Settings, its search and the Help files on Windows and Linux.
    RowAvailability {
        key: "spaceo",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "computerUsePermissions",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    // Remote screen can show one window alone only on a Mac (server/src/remote_screen/windows.rs).
    RowAvailability {
        key: "remoteScreenNotificationTarget",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    // CDXC:VoiceMode 2026-10-21 SEE-ALSO: Read aloud has no system voice on Linux (the DECISION is in general/chat.rs), so its Voice row is left out there and the note takes its place.
    // CDXC:VoiceMode 2026-10-22 WHY: Windows is treated like Linux until its speaker exists (WinRT `SpeechSynthesizer`, spec section 8.2; apps/desktop/src/app/read_aloud/mod.rs tells its chats Read aloud is unavailable): a Voice row there would pick a voice nothing speaks with. Add Windows back to `readAloudVoice` and drop it from the note when that speaker lands.
    RowAvailability {
        key: "readAloudVoice",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "readAloudUnavailable",
        only_on: &[Platform::Windows, Platform::Linux],
        hidden_while: None,
    },
    // CDXC:CloudBoxes 2026-11-02 WHY: Cloud Boxes is on everywhere now (D11), but agentbox, its Advanced "More providers" part, runs on macOS and Linux only; on Windows only the agentbox row stays, saying to use Ghostex inside WSL.
    RowAvailability {
        key: "agentboxSetUpForMe",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxWhatIsABox",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxProviders",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxRemoteDocker",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxClaudeSignIn",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxCodexSignIn",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxDefaultLocation",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxBoxes",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxStartThread",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxWebApp",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    RowAvailability {
        key: "agentboxBilling",
        only_on: AGENTBOX_PLATFORMS,
        hidden_while: None,
    },
    // CDXC:HelperNames 2026-11-21: Settings > Permissions' "Ghostex in permission prompts" explains the names macOS and Windows show for Ghostex's helpers; Linux asks nothing of them.
    RowAvailability {
        key: "helperNames",
        only_on: &[Platform::MacOs, Platform::Windows],
        hidden_while: None,
    },
    // CDXC:KeepAwake 2026-12-08 DECISION: Keep Awake left Experimental (Q829) so every Mac user
    // sees Power in Settings > Power & Sleep; caffeinate and the lid-sleep helper exist on macOS
    // only, so these rows stay hidden on Windows and Linux. Always keep this computer awake and
    // Keep the screen from locking (2026-12-19) work on all three.
    RowAvailability {
        key: "hideKeepAwakeTitlebarControl",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeDefaultDurationMinutes",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeAllowDisplaySleep",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakePreventLidSleep",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeRemoteDisplay",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeActivation",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeDeactivation",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeActivateOnLaunch",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeActivateOnExternalDisplay",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeWhileWorkingSessions",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeBatteryThresholdPercent",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeDeactivateOnLowPowerMode",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
    RowAvailability {
        key: "keepAwakeDeactivateOnUserSwitch",
        only_on: &[Platform::MacOs],
        hidden_while: None,
    },
];

const AGENTBOX_PLATFORMS: &[Platform] = &[Platform::MacOs, Platform::Linux];

/// CDXC:AgentProviders 2026-12-01 DECISION:
/// User: "lets hide the private profile thing for now". Antigravity's Private profile switch (with the Profile account row and its code box under it) leaves Settings > Agents, Settings search, `ghostex settings` and the Help files on every platform. Its code stays; taking the key out of this list brings it all back. While hidden, gxserver reads the switch as off (server/src/acp/antigravity_profile.rs `turned_on`), so someone who had turned it on isn't left on it with no switch: new Native chats use the computer's own Antigravity, and chats already in the profile still resume there.
/// SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/panel.rs (where the rows are drawn), server/src/acp/antigravity_profile.rs.
const NOT_OFFERED: &[&str] = &["antigravityPrivateProfile"];

/// Whether the row of setting `key` is offered at all; a row in [`NOT_OFFERED`] is hidden on every
/// platform.
pub fn offered(key: &str) -> bool {
    !NOT_OFFERED.contains(&key)
}

/// A default that differs from `DEFAULT_GHOSTEX_SETTINGS` on one platform.
const PLATFORM_DEFAULTS: &[(Platform, &str, J)] = &[
    (Platform::Windows, "windowGlass", J::Str("opaque")),
    // Windows and Linux have no Command key to hold.
    (
        Platform::Windows,
        crate::swipe_keys::SPACES_KEY,
        J::Str("ctrl+alt+shift"),
    ),
    (
        Platform::Linux,
        crate::swipe_keys::SPACES_KEY,
        J::Str("ctrl+alt+shift"),
    ),
];

/// The platform as a customer writes it.
pub fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::MacOs => "macOS",
        Platform::Windows => "Windows",
        Platform::Linux => "Linux",
    }
}

/// The default of `key` on `platform` when it differs from the shared default.
pub fn platform_default(platform: Platform, key: &str) -> Option<&'static J> {
    PLATFORM_DEFAULTS
        .iter()
        .find(|(owner, name, _)| *owner == platform && *name == key)
        .map(|(_, _, value)| value)
}

/// The default of `key` on `platform`: its platform default, else the shared one.
pub fn default_value_on(platform: Platform, key: &str) -> Option<&'static J> {
    platform_default(platform, key).or_else(|| crate::default_value(key))
}

/// Every platform default of `key` that differs from the shared one, for the generated files.
pub fn platform_defaults(key: &str) -> Vec<(Platform, &'static J)> {
    PLATFORM_DEFAULTS
        .iter()
        .filter(|(_, name, _)| *name == key)
        .map(|(platform, _, value)| (*platform, value))
        .collect()
}

/// Whether the row of setting `key` is left out on `platform`. `read` gives the saved value of another
/// setting as text; a setting it does not know falls back to the platform's default.
pub fn row_hidden(platform: Platform, key: &str, read: impl Fn(&str) -> Option<String>) -> bool {
    if !offered(key) || crate::built_in_extensions::key_unavailable_on(platform, key) {
        return true;
    }
    let Some(row) = ROWS.iter().find(|row| row.key == key) else {
        return false;
    };
    if !row.only_on.is_empty() && !row.only_on.contains(&platform) {
        return true;
    }
    row.hidden_while
        .is_some_and(|(owner, other_key, hidden_value)| {
            owner == platform
                && read(other_key)
                    .or_else(|| {
                        default_value_on(platform, other_key)
                            .and_then(J::as_str)
                            .map(str::to_string)
                    })
                    .as_deref()
                    == Some(hidden_value)
        })
}

/// Every row key [`row_hidden`] leaves out on `platform` for the current values.
pub fn hidden_row_keys(
    platform: Platform,
    read: impl Fn(&str) -> Option<String>,
) -> Vec<&'static str> {
    ROWS.iter()
        .map(|row| row.key)
        .chain(NOT_OFFERED.iter().copied())
        .filter(|key| row_hidden(platform, key, &read))
        .collect()
}

/// One sentence for the generated files when a row is not available everywhere.
pub fn availability_note(key: &str) -> Option<String> {
    if let Some(id) = crate::built_in_extensions::feature_switched_by(key) {
        if let Some(note) = crate::built_in_extensions::availability_note(id) {
            return Some(note);
        }
    }
    let row = ROWS.iter().find(|row| row.key == key)?;
    if !row.only_on.is_empty() {
        let names: Vec<&str> = row.only_on.iter().map(|p| platform_name(*p)).collect();
        return Some(format!("Only on {}.", names.join(" and ")));
    }
    let (platform, _, _) = row.hidden_while?;
    Some(format!(
        "Not shown on {} while the window is Fully transparent.",
        platform_name(platform)
    ))
}
