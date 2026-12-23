//! Setting up dictation with Hex. States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): `intro` (default),
//! `intro-other` (another computer), `working`, `working-model`, `offline`, `unfinished`,
//! `unfinished-model`, `failed`, `failed-details`, `unverified`, `disk`, `part`, `parts`,
//! `part-command`, `unsupported`, `microphone`, `microphone-off`, `try`, `try-recording`,
//! `try-transcribing`, `try-note`, `ready`, `ready-skipped`.
//! No setup runs here: a press only prints what the app would be asked to do.
use super::hex_setup_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

const APP: u64 = 151_335_264;
const MODEL: u64 = 731_357_568;

fn progress(app: u64, model: u64) -> HexSetupProgress {
    use HexSetupPart::{Done, Running, Waiting};
    let app_done = app >= APP;
    HexSetupProgress {
        app: HexSetupDownload {
            part: if app_done { Done } else { Running },
            bytes: app.min(APP),
            total: APP,
        },
        check: if app_done { Done } else { Waiting },
        model: HexSetupDownload {
            part: if app_done { Running } else { Waiting },
            bytes: model,
            total: MODEL,
        },
    }
}

fn failed(code: &str, message: &str, detail: Option<&str>) -> HexSetupStep {
    HexSetupStep::Failed(HexSetupFailure {
        code: code.to_string(),
        message: message.to_string(),
        detail: detail.map(str::to_string),
        ..HexSetupFailure::default()
    })
}

fn missing(parts: &[&str], command: Option<&str>) -> HexSetupStep {
    HexSetupStep::Failed(HexSetupFailure {
        code: "missingParts".to_string(),
        parts: parts.iter().map(|part| part.to_string()).collect(),
        command: command.map(str::to_string),
        ..HexSetupFailure::default()
    })
}

fn trying(state: HexSetupTry, level: f32, heard: &str, note: Option<&str>) -> HexSetupStep {
    HexSetupStep::Try {
        state,
        level,
        heard: heard.to_string(),
        note: note.map(str::to_string),
    }
}

fn step(state: &str) -> HexSetupStep {
    let ready = |words: Option<&str>| HexSetupStep::Ready {
        words: words.map(str::to_string),
        hotkey: Some("hold Ctrl+Alt+Space".to_string()),
    };
    match state {
        "working" => HexSetupStep::Working(progress(64_000_000, 0)),
        "working-model" => HexSetupStep::Working(progress(APP, 361_000_000)),
        "offline" => HexSetupStep::Offline(progress(APP, 361_000_000)),
        "unfinished" => HexSetupStep::Unfinished {
            progress: progress(64_000_000, 0),
            saved: true,
        },
        "unfinished-model" => HexSetupStep::Unfinished {
            progress: progress(APP, 361_000_000),
            saved: true,
        },
        "failed" | "failed-details" => failed(
            "install",
            "It was downloaded, but this computer didn't let it be installed. Try again.",
            Some(
                "cp: cannot create regular file '/home/me/.local/share/hex/versions/3.9.1/hex': Permission denied",
            ),
        ),
        "unverified" => failed(
            "unverified",
            "The download didn't match what Hex's maker published, so it was deleted. Nothing was installed.",
            None,
        ),
        "disk" => failed(
            "disk",
            "Hex needs 1.2 GB and this computer has 640 MB left. Free some space, then try again.",
            None,
        ),
        "part" => missing(&["libxkbcommon"], None),
        "parts" => missing(&["libxkbcommon", "PipeWire", "wl-clipboard"], None),
        "part-command" => missing(
            &["libxkbcommon"],
            Some("sudo pacman -S --needed libxkbcommon"),
        ),
        "unsupported" => failed("unsupported", "Hex needs macOS 15 or newer.", None),
        "microphone" => HexSetupStep::Microphone,
        "microphone-off" => HexSetupStep::MicrophoneOff {
            sentence:
                "Turn on Ghostex in System Settings, then come back. This dialog notices by itself."
                    .to_string(),
            settings: Some("Open System Settings"),
        },
        "try" => trying(HexSetupTry::Idle, 0.0, "", None),
        "try-recording" => trying(HexSetupTry::Recording, 0.6, "Hello Ghostex, this is", None),
        "try-transcribing" => trying(
            HexSetupTry::Transcribing,
            0.0,
            "Hello Ghostex, this is my",
            None,
        ),
        "try-note" => trying(
            HexSetupTry::Idle,
            0.0,
            "",
            Some("No words were heard. Check that the right microphone is on, then try again."),
        ),
        "ready" => ready(Some("Hello Ghostex, this is my first dictation.")),
        "ready-skipped" => ready(None),
        _ => HexSetupStep::Intro {
            bytes: Some(APP + MODEL),
            asks_microphone: state != "intro-other",
        },
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: HexSetupHost = Rc::new(|command, _cx| eprintln!("hex-setup: {command:?}"));
    let content = HexSetupContent {
        step: step(&demo.state),
        computer: (demo.state == "intro-other").then(|| "Studio PC".to_string()),
    };
    let palette = demo.palette;
    let details = demo.state == "failed-details";
    let _ = super::open_modal_window(
        HEX_SETUP_MODAL_WIDTH,
        HEX_SETUP_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                let mut dialog = GpuiHexSetupModalWindow::new(content, palette, host, window, cx);
                if details {
                    dialog.show_details(cx);
                }
                dialog
            })
        },
        cx,
    );
}
