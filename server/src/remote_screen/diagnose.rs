//! Why a remote screen did not start, or started without control, in the viewer's words, with
//! steps someone (or an agent) on this computer can follow, and a log of those failures.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user asked that a viewer always learns why the
//! screen is not connecting ("i need to approve screen recording etc on my other mac"), that a
//! failure gives "the right instructions or something i can share with my agent to fix", and that
//! connect failures are logged so a Send Bug / Feedback report can fix them. gxserver works the
//! cause out from what its helper wrote (the helper is a separate GPL program, so it reports
//! through its log), and answers one problem per cause: `title`, `steps` and a self-contained
//! `fixSteps` text (report.rs), with `message` holding title and steps so viewers that predate this still show
//! the right words. Every failed or partial start is appended to `remote-screen-connect.jsonl` in
//! gxserver's logs (no screen contents, passwords or tickets).
//! SEE-ALSO: apps/desktop/src/app/window/remote_screen/window.rs (the desktop viewer), the phone's
//! src/remoteScreen/ (its viewer), server/src/feedback/brief.rs (what a report gathers).

use std::io::Write as _;

use ghostex_gx_protocol::remote_screen::MacosVersion;
use ghostex_gx_protocol::remote_screen_words as words;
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
    /// What the report suggests in place of `steps`, which talk to the person who sees the card.
    pub(crate) tries: Vec<String>,
    /// The formats the desktop offered its picture in, when none could be read.
    pub(crate) picture_format: Option<String>,
}

impl Problem {
    pub(crate) fn json(&self) -> Value {
        json!({
            "code": self.code,
            "blocking": self.blocking,
            "title": self.title,
            "steps": self.steps,
            "fixSteps": super::report::text(self),
        })
    }

    /// `message` for an error answer: what older viewers show as it is.
    pub(crate) fn message(&self) -> String {
        format!("{}. {}", self.title.trim_end_matches('.'), self.steps)
    }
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
    pub(crate) macos: Option<MacosVersion>,
    pub(crate) closed_lid: ClosedLidMode,
}

impl MacContext {
    pub(crate) fn of_this_computer(paths: &GxserverPaths) -> Self {
        Self {
            macos: super::gate::macos_version(),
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
            "Open the lid or wake the display on {name}, then open the screen again; the permissions need no reset. To use {name} with its lid closed next time, search Settings on {name} for Prevent lid-close sleep, turn it on and start Keep Awake before closing the lid."
        ),
        ClosedLidMode::NoDisplayHold => format!(
            "Open the lid or wake the display on {name}, then open the screen again. For the lid closed, also search Settings on {name} for Keep Remote screen available with the lid closed and turn it on."
        ),
        ClosedLidMode::On => format!(
            "Ghostex keeps a display for Remote screen with the lid closed only while Keep Awake runs. On {name}, start Keep Awake, or open the lid, then open the screen again."
        ),
    }
}

/// The problems the helper's own log lines (written since this start) show.
pub(crate) fn from_helper_log(log: &str, mac: MacContext) -> Vec<Problem> {
    let name = crate::connected_computers::this_computer_name();
    let names = ghostex_gx_protocol::remote_screen::macos_privacy_names(mac.macos);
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
            tries: Vec::new(),
            picture_format: None,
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
            format!("On {name}, drag GhostexScreen into {input_row} in the floating guide. Reopen it in Ghostex there: Settings > System > Permissions, Allow beside Remote screen."),
        );
    }
    if has("Neither WAYLAND_DISPLAY nor DISPLAY is set") || has("X connect:") {
        push(
            "remoteScreenNoDesktop",
            true,
            words::NO_DESKTOP_TITLE.to_string(),
            words::NO_DESKTOP_STEPS.to_string(),
        );
    }
    let format = picture_format(log);
    if format.is_some() {
        push(
            "remoteScreenPictureFormat",
            true,
            words::PICTURE_FORMAT_TITLE.to_string(),
            words::PICTURE_FORMAT_STEPS.to_string(),
        );
    } else if has("libpipewire") || has("missing PipeWire symbol") {
        push(
            "remoteScreenNeedsPipeWire",
            true,
            words::NEEDS_PIPEWIRE_TITLE.to_string(),
            words::NEEDS_PIPEWIRE_STEPS.to_string(),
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
            words::PORTAL_REFUSED_TITLE.to_string(),
            words::PORTAL_REFUSED_STEPS.to_string(),
        );
    }
    if has("input init failed") {
        push(
            "remoteScreenInputUnavailable",
            false,
            words::INPUT_UNAVAILABLE_TITLE.to_string(),
            words::INPUT_UNAVAILABLE_STEPS.to_string(),
        );
    }
    for problem in &mut problems {
        problem.tries = tries(problem.code);
        if problem.code == "remoteScreenPictureFormat" {
            problem.picture_format = format.clone();
        }
    }
    problems
}

/// The formats a desktop offered its picture in when the capture could read none of them.
/// SEE-ALSO: the error in apps/screen-helper/vendor/voxl-server-0.4.0/src/linux/wlroots.rs, and
/// PipeWire's own words when the desktop portal and the capture share no format.
fn picture_format(log: &str) -> Option<String> {
    if let Some((_, rest)) = log.split_once("offered no supported SHM format") {
        let offered = rest
            .lines()
            .next()
            .and_then(|line| line.trim().strip_prefix("(offered: ")?.strip_suffix(')'))
            .filter(|formats| !formats.is_empty());
        return Some(offered.unwrap_or("not reported").to_string());
    }
    log.contains("no more input formats")
        .then(|| "not reported (the desktop portal and Ghostex share no format)".to_string())
}

/// What the report suggests where `steps` leaves out what an agent could use.
fn tries(code: &str) -> Vec<String> {
    match code {
        "remoteScreenPictureFormat" => picture_format_tries(),
        "remoteScreenNeedsPipeWire" => vec![
            words::NEEDS_PIPEWIRE_STEPS.to_string(),
            "On Arch with Hyprland: sudo pacman -S pipewire xdg-desktop-portal-hyprland"
                .to_string(),
        ],
        "remoteScreenPortalRefused" => vec![
            words::PORTAL_REFUSED_STEPS.to_string(),
            "The portals are xdg-desktop-portal-hyprland, xdg-desktop-portal-gnome and xdg-desktop-portal-kde.".to_string(),
        ],
        "remoteScreenInputUnavailable" => failed_tries(),
        _ => Vec::new(),
    }
}

fn picture_format_tries() -> Vec<String> {
    let mut tries = Vec::new();
    #[cfg(target_os = "linux")]
    if super::gate::desktop_label()
        .to_ascii_lowercase()
        .contains("sway")
    {
        tries.push("Start Sway with WLR_RENDERER=vulkan in its environment, then open the screen again. On an NVIDIA card Sway's usual drawing hands over a 24-bit picture; drawing with Vulkan gave one Ghostex can read (seen with Sway 1.12). WLR_RENDERER=pixman works too, but draws without the graphics card.".to_string());
    }
    tries.push(
        "Or sign in to another desktop on that computer, such as Hyprland, GNOME or KDE."
            .to_string(),
    );
    tries.push("Update Ghostex on both computers.".to_string());
    tries
}

fn failed_tries() -> Vec<String> {
    vec![
        "Open the screen again.".to_string(),
        "Update Ghostex on both computers.".to_string(),
        "If it still fails, send this report with Send Bug / Feedback.".to_string(),
    ]
}

/// A start that failed for a reason the helper's log does not name.
pub(crate) fn unexplained(message: &str) -> Problem {
    Problem {
        code: "remoteScreenFailed",
        blocking: true,
        title: words::FAILED_TITLE.to_string(),
        steps: words::FAILED_STEPS.to_string(),
        details: redact(message),
        tries: failed_tries(),
        picture_format: None,
    }
}

/// The helper ended while someone watched: what its log names, else that it stopped.
pub(crate) fn stopped(log: &str, mac: MacContext) -> Problem {
    from_helper_log(log, mac)
        .into_iter()
        .find(|problem| problem.blocking)
        .unwrap_or_else(|| Problem {
            code: "remoteScreenStopped",
            blocking: true,
            title: words::STOPPED_TITLE.to_string(),
            steps: words::STOPPED_STEPS.to_string(),
            details: redact(&last_lines(log)),
            tries: failed_tries(),
            picture_format: None,
        })
}

/// This computer's Ghostex has no screen helper.
pub(crate) fn helper_missing() -> Problem {
    Problem {
        code: "remoteScreenHelperMissing",
        blocking: true,
        title: words::HELPER_MISSING_TITLE.to_string(),
        steps: words::HELPER_MISSING_STEPS.to_string(),
        details: String::new(),
        tries: Vec::new(),
        picture_format: None,
    }
}

/// The screen helper is on its way to this computer (its first use).
pub(crate) fn helper_downloading() -> Problem {
    Problem {
        code: "remoteScreenHelperDownloading",
        blocking: true,
        title: words::HELPER_DOWNLOADING_TITLE.to_string(),
        steps: words::HELPER_DOWNLOADING_STEPS.to_string(),
        details: String::new(),
        tries: Vec::new(),
        picture_format: None,
    }
}

/// The screen helper's download failed; gxserver keeps trying, and the next start tries at once.
pub(crate) fn helper_not_downloaded(failure: &ghostex_first_use::Failure) -> Problem {
    use ghostex_first_use::DownloadFailureReason as Reason;
    Problem {
        code: "remoteScreenHelperNotDownloaded",
        blocking: true,
        title: words::HELPER_NOT_DOWNLOADED_TITLE.to_string(),
        steps: match failure.reason {
            Reason::Offline | Reason::Blocked => words::HELPER_NOT_DOWNLOADED_NETWORK_STEPS,
            Reason::Server | Reason::Checksum | Reason::Other => words::HELPER_NOT_DOWNLOADED_STEPS,
        }
        .to_string(),
        details: format!("{} ({})", failure.detail, failure.reason.code()),
        tries: Vec::new(),
        picture_format: None,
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

/// The helper's own last lines (gxserver's, which may name a viewer, stay out).
pub(crate) fn last_lines(log: &str) -> String {
    let lines: Vec<&str> = log
        .lines()
        .filter(|line| !line.contains(" ghostex] "))
        .collect();
    lines[lines.len().saturating_sub(5)..].join(" | ")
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

    fn on(macos: &str, closed_lid: ClosedLidMode) -> MacContext {
        MacContext {
            macos: MacosVersion::parse(macos),
            closed_lid,
        }
    }

    #[test]
    fn permission_steps_name_the_rows_of_that_macos() {
        let both = from_helper_log(
            &format!("{RECORDING_OFF}\n{INPUT_OFF}"),
            on("27.0", ClosedLidMode::Off),
        );
        assert!(both[0].steps.contains("Device Control and Data Access"));
        assert!(!both[0].steps.contains("under Accessibility"));
        let input = from_helper_log(INPUT_OFF, on("27.0", ClosedLidMode::Off));
        assert!(input[0].steps.contains("Device Control and Data Access"));
        let input = from_helper_log(INPUT_OFF, on("27.3", ClosedLidMode::Off));
        assert!(input[0].steps.contains("System & App Protection Override"));
        let input_26 = from_helper_log(INPUT_OFF, on("26.0", ClosedLidMode::Off));
        assert!(input_26[0].steps.contains("into Accessibility"));
    }

    #[test]
    fn a_sleeping_display_names_ghostex_closed_lid_mode() {
        let off = &from_helper_log(ASLEEP, on("27.0", ClosedLidMode::Off))[0];
        assert_eq!(off.code, "remoteScreenDisplayUnavailable");
        assert!(off
            .steps
            .contains("for Prevent lid-close sleep, turn it on"));
        assert!(!off.steps.contains("keyboard and mouse"));
        let no_display = &from_helper_log(ASLEEP, on("27.0", ClosedLidMode::NoDisplayHold))[0];
        assert!(no_display
            .steps
            .contains("Keep Remote screen available with the lid closed"));
        let held = &from_helper_log(ASLEEP, on("27.0", ClosedLidMode::On))[0];
        assert!(held.steps.contains("start Keep Awake"));
        assert!(!held.steps.contains("Prevent lid-close sleep, turn it on"));
    }
}
