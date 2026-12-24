//! `hey-ghostex-setup`: the dialog that turns Hey Ghostex on. States: `hex`, `microphone`, `say`
//! (default), `say-one`, `say-hint`, `fails`, `screen`, `ready`.

use super::hey_ghostex_setup_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: HeyGhostexSetupHost =
        Rc::new(|command, _cx| eprintln!("hey-ghostex-setup: {command:?}"));
    let say = |heard, hint| HeyGhostexSetupStep::Say { heard, of: 3, hint };
    let step = match demo.state.as_str() {
        "hex" => HeyGhostexSetupStep::NeedsHex,
        "microphone" => HeyGhostexSetupStep::MicrophoneOff {
            sentence:
                "Turn on Ghostex in System Settings, then come back. This dialog notices by itself."
                    .to_string(),
            settings: Some("Open System Settings"),
        },
        "say-one" => say(1, None),
        "say-hint" => say(1, Some("I can't hear it yet. Say it a little louder, close to MacBook Pro Microphone.".to_string())),
        "fails" => HeyGhostexSetupStep::MicrophoneFails {
            sentence: "MacBook Pro Microphone sends only silence. Unmute it or choose another one, then turn this on again.".to_string(),
        },
        "screen" => HeyGhostexSetupStep::Screen,
        "ready" => HeyGhostexSetupStep::Ready,
        _ => say(0, None),
    };
    let palette = demo.palette;
    let _ = super::open_modal_window(
        HEY_GHOSTEX_SETUP_MODAL_WIDTH,
        HEY_GHOSTEX_SETUP_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| GpuiHeyGhostexSetupModalWindow::new(step, palette, host, window, cx))
        },
        cx,
    );
}
