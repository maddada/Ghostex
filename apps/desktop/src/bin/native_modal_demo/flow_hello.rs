//! "Say hello to Ghostex Flow" preview. Run with `GHOSTEX_NATIVE_MODAL_DEMO=flow-hello` and
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light`. States, joined by commas: `still` (as under Reduce
//! Motion), `new` (what a new user sees), `spaces` (with Spaces on), `step-<n>` (go
//! to a step), `at-<seconds>` (one moment).
use super::flow_hello_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: FlowHelloHost = Rc::new(|command, cx: &mut App| {
        eprintln!(
            "flow-hello: {}",
            match command {
                FlowHelloCommand::Flow => "flow",
                FlowHelloCommand::Close => "close",
            }
        );
        cx.quit();
    });
    let states: Vec<&str> = demo.state.split(',').map(str::trim).collect();
    let held = states
        .iter()
        .find_map(|state| state.strip_prefix("at-")?.parse::<f32>().ok());
    let config = FlowHelloModalConfig {
        palette: demo.palette,
        kind: match states.contains(&"new") {
            true => FlowHelloKind::NewUser,
            false => FlowHelloKind::Offer,
        },
        spaces: states.contains(&"spaces"),
        motion: !states.contains(&"still") && !cx.reduce_motion(),
    };
    let (_, view) = super::open_modal_window(
        FLOW_HELLO_MODAL_WIDTH,
        FLOW_HELLO_MODAL_INITIAL_HEIGHT,
        move |window, cx| cx.new(|cx| GpuiFlowHelloModalWindow::new(config, host, window, cx)),
        cx,
    );
    let step = states
        .iter()
        .find_map(|state| state.strip_prefix("step-")?.parse::<usize>().ok());
    if let Some(step) = step {
        view.update(cx, |view, cx| view.go_to(step, cx));
    }
    if let Some(seconds) = held {
        view.update(cx, |view, cx| view.hold_at(seconds, cx));
    }
}
