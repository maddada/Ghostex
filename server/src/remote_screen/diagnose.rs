//! Why a remote screen did not start, or started without control, in the viewer's words, with
//! steps someone (or an agent) on this computer can follow, and a log of those failures.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user asked that a viewer always learns why the
//! screen is not connecting ("i need to approve screen recording etc on my other mac"), that a
//! failure gives "the right instructions or something i can share with my agent to fix", and that
//! connect failures are logged so a Send Bug / Feedback report can fix them. gxserver works the
//! cause out from what its helper wrote (the helper is a separate GPL program, so it reports
//! through its log), and answers one problem per cause: `title`, `steps` and a self-contained
//! `fixSteps` text, with `message` holding title and steps so viewers that predate this still show
//! the right words. Every failed or partial start is appended to `remote-screen-connect.jsonl` in
//! gxserver's logs (no screen contents, passwords or tickets).
//! SEE-ALSO: apps/desktop/src/app/window/remote_screen/window.rs (the desktop viewer), the phone's
//! src/remoteScreen/ (its viewer), server/src/feedback/brief.rs (what a report gathers).

use std::io::Write as _;

use serde_json::{json, Value};

use crate::constants::GXSERVER_VERSION;
use crate::paths::GxserverPaths;

/// The connect log's file name in gxserver's logs folder (`ghostex logs --file <it>`).
pub(crate) const CONNECT_LOG_FILE: &str = "remote-screen-connect.jsonl";
/// The connect log is cut back to its newest lines past this size.
const CONNECT_LOG_MAX_BYTES: u64 = 256 * 1024;
const CONNECT_LOG_KEEP_LINES: usize = 300;

/// Screen & System Audio Recording is off for GhostexScreen: viewers see nothing.
pub(crate) const NEEDS_SCREEN_RECORDING: &str = "remoteScreenNeedsScreenRecording";

/// Accessibility is off for GhostexScreen: viewers watch but can't control (watch.rs takes it off
/// a running stream once it is on).
pub(crate) const NEEDS_ACCESSIBILITY: &str = "remoteScreenNeedsAccessibility";

/// One reason the screen failed, or works only in part.
#[derive(Clone, Debug)]
pub(crate) struct Problem {
    pub(crate) code: &'static str,
    /// The screen cannot be shown at all (otherwise it shows, without something).
    pub(crate) blocking: bool,
    pub(crate) title: String,
    pub(crate) steps: String,
    /// What the helper wrote that led here, with secrets removed.
    pub(crate) details: String,
}

impl Problem {
    pub(crate) fn json(&self) -> Value {
        json!({
            "code": self.code,
            "blocking": self.blocking,
            "title": self.title,
            "steps": self.steps,
            "fixSteps": self.fix_steps(),
        })
    }

    /// `message` for an error answer: what older viewers show as it is.
    pub(crate) fn message(&self) -> String {
        format!("{} {}", self.title, self.steps)
    }

    /// A text the viewer copies and pastes to an agent on this computer, or into a bug report.
    pub(crate) fn fix_steps(&self) -> String {
        let name = crate::connected_computers::this_computer_name();
        let mut text = format!(
            "Ghostex Remote screen problem on {name}\n\n{}\n{}\n\nDetails:\n- Problem: {}\n- Computer: {name} ({}, Ghostex {GXSERVER_VERSION})\n- Screen helper: {}\n",
            self.title,
            self.steps,
            self.code,
            super::gate::platform_label(),
            super::helper::helper_binary()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "not installed".to_string()),
        );
        if !self.details.is_empty() {
            text.push_str(&format!(
                "- What the screen helper said: {}\n",
                self.details
            ));
        }
        if matches!(self.code, NEEDS_SCREEN_RECORDING | NEEDS_ACCESSIBILITY) {
            text.push_str(&missing_from_list_steps());
        }
        text.push_str(&format!(
            "\nFor an agent on {name}: check the steps above, then read `ghostex logs --file remote-screen-helper.log` and `ghostex logs --file {CONNECT_LOG_FILE}`, and `ghostex guide` for Remote screen. Do not approve system permission dialogs for the user; tell them which switch to turn on.\n"
        ));
        text
    }
}

/// What to do when GhostexScreen is not in System Settings' Screen & System Audio Recording list.
///
/// Use the same standalone bundle that requests access and captures the screen (#1840).
fn missing_from_list_steps() -> String {
    let bundle = super::helper::helper_binary()
        .and_then(|binary| {
            binary
                .ancestors()
                .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
                .map(|dir| dir.display().to_string())
        })
        .unwrap_or_else(|| {
            crate::ghostex_cli::rpc::ghostex_data_home()
                .join("remote-screen.noindex/GhostexScreen.app")
                .display()
                .to_string()
        });
    format!(
        "\nIf the switch is already on, select GhostexScreen, click the minus button and drag the new icon from the floating window into the list. To add it manually, click +, press Cmd+Shift+G and paste {bundle}.\n"
    )
}

/// What the helper writes as it asks the desktop to share the screen, and once it may. The desktop
/// shows a dialog in between, unless it remembers an earlier answer.
/// SEE-ALSO: `open_session` in apps/screen-helper/vendor/voxl-server-0.4.0/src/linux/portal.rs.
const SHARING_ASKED: &str = "asking the desktop to share the screen";
const SHARING_ALLOWED: &str = "the desktop allowed screen sharing";

/// Whether this start (its log lines) got as far as the desktop's screen sharing dialog.
pub(crate) fn sharing_dialog_shown(log: &str) -> bool {
    log.contains(SHARING_ASKED)
}

/// Keep Awake's closed-lid mode for Remote screen (`gate::closed_lid_mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ClosedLidMode {
    /// Prevent lid-close sleep is off: a closed Mac sleeps and drops its built-in display.
    #[default]
    Off,
    /// Prevent lid-close sleep is on, but Keep Remote screen available with the lid closed is off.
    NoDisplayHold,
    /// Both are on: Keep Awake keeps a display for Remote screen while it runs.
    On,
}

/// What the steps depend on besides the helper's log: the Mac's version names its privacy rows,
/// and Keep Awake's closed-lid mode decides what a sleeping display needs.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MacContext {
    pub(crate) macos_major: Option<u32>,
    pub(crate) closed_lid: ClosedLidMode,
}

impl MacContext {
    pub(crate) fn of_this_computer(paths: &GxserverPaths) -> Self {
        Self {
            macos_major: super::gate::macos_major(),
            closed_lid: super::gate::closed_lid_mode(paths),
        }
    }
}

/// What a viewer far from a sleeping or closed Mac is told. Ghostex already wakes the display for
/// a person (apps/screen-helper/src/main.rs), so a display still asleep is almost always a closed lid.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: the advice was "connect power, an active external display,
/// keyboard and mouse", Apple's clamshell rule, while Ghostex has its own closed-lid mode that needs
/// none of that; a person in another room was sent after hardware instead of the one switch.
fn sleeping_display_steps(name: &str, closed_lid: ClosedLidMode) -> String {
    match closed_lid {
        ClosedLidMode::Off => format!(
            "Open the lid or wake the display on {name}, then open the screen again; the permissions need no reset. To use {name} with its lid closed next time, turn on Prevent lid-close sleep in Settings > Power & Sleep > Power User Flags on {name} and start Keep Awake before closing the lid."
        ),
        ClosedLidMode::NoDisplayHold => format!(
            "Open the lid or wake the display on {name}, then open the screen again. For the lid closed, also turn on Keep Remote screen available with the lid closed in Settings > Power & Sleep > Power User Flags on {name}."
        ),
        ClosedLidMode::On => format!(
            "Ghostex keeps a display for Remote screen with the lid closed only while Keep Awake runs. On {name}, start Keep Awake, or open the lid, then open the screen again."
        ),
    }
}

/// The problems the helper's own log lines (written since this start) show.
pub(crate) fn from_helper_log(log: &str, mac: MacContext) -> Vec<Problem> {
    let name = crate::connected_computers::this_computer_name();
    let names = ghostex_gx_protocol::remote_screen::macos_privacy_names(mac.macos_major);
    let (screen_row, input_row) = (names.screen_recording, names.accessibility);
    let details = redacted_tail(log);
    let has = |needle: &str| log.contains(needle);
    let mut problems = Vec::new();
    let mut push = |code, blocking, title: String, steps: String| {
        problems.push(Problem {
            code,
            blocking,
            title,
            steps,
            details: details.clone(),
        });
    };
    let no_recording = has("Screen Recording permission is missing") || has("declined TCCs");
    let asleep = log
        .lines()
        .any(|line| line.contains("capture display ") && line.contains(" is asleep"));
    let no_accessibility = has("Accessibility permission is missing");
    if no_recording && no_accessibility {
        // Both are off on a Mac that never allowed it: ask for both in one trip to that computer.
        push(
            NEEDS_SCREEN_RECORDING,
            true,
            format!("{screen_row} is off on {name}."),
            format!("On {name}, open System Settings > Privacy & Security and turn on GhostexScreen under {screen_row}, so you can see the screen and hear it, and under {input_row} so you can control it. Then open the screen again."),
        );
    } else if no_recording {
        push(
            NEEDS_SCREEN_RECORDING,
            true,
            format!("{screen_row} is off on {name}."),
            format!("On {name}, open System Settings > Privacy & Security > {screen_row} and turn on GhostexScreen. It covers the screen and its sound. Then open the screen again."),
        );
    } else if asleep || has("is not available for capture") {
        // CoreGraphics may still list a sleeping panel that ScreenCaptureKit omits.
        push(
            "remoteScreenDisplayUnavailable",
            true,
            if asleep {
                format!("The display on {name} is asleep.")
            } else {
                format!("{name} can't share that display.")
            },
            sleeping_display_steps(&name, mac.closed_lid),
        );
    } else if no_accessibility {
        push(
            NEEDS_ACCESSIBILITY,
            false,
            format!("You can watch {name} but not control it."),
            format!("On {name}, drag GhostexScreen into {input_row} in the floating guide. Reopen it in Ghostex under Settings > Devices > Remote screen > Set up permissions."),
        );
    }
    if has("Neither WAYLAND_DISPLAY nor DISPLAY is set") || has("X connect:") {
        push(
            "remoteScreenNoDesktop",
            true,
            format!("{name} has no desktop to share."),
            format!("Ghostex on {name} can't find a signed-in desktop. Sign in to the desktop on {name}, quit Ghostex there and open it again, then try again."),
        );
    }
    if has("libpipewire") || has("missing PipeWire symbol") {
        push(
            "remoteScreenNeedsPipeWire",
            true,
            format!("{name} is missing PipeWire."),
            format!("Screen sharing on Linux needs PipeWire and the desktop portal. On {name}, install pipewire and xdg-desktop-portal with the portal for its desktop (on Arch with Hyprland: sudo pacman -S pipewire xdg-desktop-portal-hyprland), sign out and back in, then try again."),
        );
    } else if (has(SHARING_ASKED) && !has(SHARING_ALLOWED))
        || has("RemoteDesktop.")
        || has("ScreenCast.")
        || has("no monitor streams")
        || has("PipeWire stream error")
        || has("pw_stream_connect failed")
    {
        push(
            "remoteScreenPortalRefused",
            true,
            format!("{name} didn't allow screen sharing."),
            format!("The desktop on {name} refused or closed its screen sharing dialog. Someone at {name} needs to allow it when it appears. If no dialog appears, install the desktop portal for its desktop (xdg-desktop-portal-hyprland, -gnome or -kde), sign out and back in, then try again."),
        );
    }
    if has("input init failed") {
        push(
            "remoteScreenInputUnavailable",
            false,
            format!("You can watch {name} but not control it."),
            format!("Ghostex on {name} could not take over its mouse and keyboard. Copy the fix steps and give them to an agent on {name}."),
        );
    }
    problems
}

/// A start that failed for a reason the helper's log does not name.
pub(crate) fn unexplained(message: &str) -> Problem {
    let name = crate::connected_computers::this_computer_name();
    Problem {
        code: "remoteScreenFailed",
        blocking: true,
        title: format!("The screen helper on {name} failed."),
        steps: format!("Try opening Remote screen again. If it still fails, copy the fix steps and send them with Send Bug / Feedback on {name}."),
        details: redact(message),
    }
}

/// This computer's Ghostex has no screen helper.
pub(crate) fn helper_missing() -> Problem {
    let name = crate::connected_computers::this_computer_name();
    Problem {
        code: "remoteScreenHelperMissing",
        blocking: true,
        title: format!("{name} can't share its screen yet."),
        steps: format!("This version of Ghostex on {name} doesn't include screen sharing. Update Ghostex on {name} and try again."),
        details: String::new(),
    }
}

/// Appends one failed or partial start to the connect log (`viewer` is the device's chosen name).
pub(crate) fn record(paths: &GxserverPaths, viewer: Option<&str>, problems: &[Problem]) {
    if problems.is_empty() {
        return;
    }
    let entry = json!({
        "time": chrono::Utc::now().to_rfc3339(),
        "viewer": viewer,
        "outcome": if problems.iter().any(|p| p.blocking) { "failed" } else { "partial" },
        "problems": problems.iter().map(|p| json!({
            "code": p.code,
            "blocking": p.blocking,
            "title": p.title,
            "details": p.details,
        })).collect::<Vec<_>>(),
        "platform": super::gate::platform_label(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "gxserverVersion": GXSERVER_VERSION,
        "helperInstalled": super::helper::helper_binary().is_some(),
    });
    let path = paths.logs_dir.join(CONNECT_LOG_FILE);
    let _ = std::fs::create_dir_all(&paths.logs_dir);
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > CONNECT_LOG_MAX_BYTES) {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let keep = &lines[lines.len().saturating_sub(CONNECT_LOG_KEEP_LINES)..];
        let _ = std::fs::write(&path, format!("{}\n", keep.join("\n")));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{entry}");
    }
    eprintln!(
        "[remote-screen] start {}: {}",
        entry["outcome"].as_str().unwrap_or_default(),
        problems
            .iter()
            .map(|p| p.code)
            .collect::<Vec<_>>()
            .join(", ")
    );
}

/// The helper's last warning and error lines, without its sign-in address.
fn redacted_tail(log: &str) -> String {
    let lines: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("ERROR") || line.contains("WARN"))
        .collect();
    let tail = &lines[lines.len().saturating_sub(4)..];
    redact(&tail.join(" | "))
}

/// Drops anything after `token=` or `password` in a line, the only secrets the helper prints.
fn redact(text: &str) -> String {
    text.split(" | ")
        .map(|line| {
            let cut = ["token=", "password"]
                .iter()
                .filter_map(|needle| line.find(needle).map(|at| at + needle.len()))
                .min();
            match cut {
                Some(at) => format!("{} [removed]", &line[..at]),
                None => line.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORDING_OFF: &str = "[t ERROR voxl::mac] Screen Recording permission is missing";
    const INPUT_OFF: &str = "[t WARN  voxl::mac] Accessibility permission is missing";
    const ASLEEP: &str = "[t ERROR voxl] capture display 1 is asleep";

    fn on(macos_major: u32, closed_lid: ClosedLidMode) -> MacContext {
        MacContext {
            macos_major: Some(macos_major),
            closed_lid,
        }
    }

    #[test]
    fn permission_steps_name_the_rows_of_that_macos() {
        let both = from_helper_log(
            &format!("{RECORDING_OFF}\n{INPUT_OFF}"),
            on(27, ClosedLidMode::Off),
        );
        assert!(both[0].steps.contains("Device Control and Data Access"));
        assert!(!both[0].steps.contains("under Accessibility"));
        let input = from_helper_log(INPUT_OFF, on(27, ClosedLidMode::Off));
        assert!(input[0].steps.contains("Device Control and Data Access"));
        let input_26 = from_helper_log(INPUT_OFF, on(26, ClosedLidMode::Off));
        assert!(input_26[0].steps.contains("into Accessibility"));
    }

    #[test]
    fn a_sleeping_display_names_ghostex_closed_lid_mode() {
        let off = &from_helper_log(ASLEEP, on(27, ClosedLidMode::Off))[0];
        assert_eq!(off.code, "remoteScreenDisplayUnavailable");
        assert!(off
            .steps
            .contains("Prevent lid-close sleep in Settings > Power & Sleep > Power User Flags"));
        assert!(!off.steps.contains("keyboard and mouse"));
        let no_display = &from_helper_log(ASLEEP, on(27, ClosedLidMode::NoDisplayHold))[0];
        assert!(no_display
            .steps
            .contains("Keep Remote screen available with the lid closed"));
        let held = &from_helper_log(ASLEEP, on(27, ClosedLidMode::On))[0];
        assert!(held.steps.contains("start Keep Awake"));
        assert!(!held.steps.contains("turn on Prevent lid-close sleep"));
    }
}
