//! "Say hello to Ghostex Flow" preview. Run with `GHOSTEX_NATIVE_MODAL_DEMO=flow-hello` and
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light`. States, joined by commas: `still` (as under Reduce
//! Motion), `new` (what a new user sees), `spaces` (with Spaces on), `step-<n>` (go
//! to a step), `at-<seconds>` (one moment). Something keeps me on Classic sends nothing: it is sent
//! after a second, and with `fails` it fails.
use super::flow_hello_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;
use std::time::Duration;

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
    let fails = states.contains(&"fails");
    let post = ReasonPost {
        send: Rc::new(move |text, cx: &mut App| {
            eprintln!("flow-hello: send {text:?}");
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                match fails {
                    true => Err("Could not reach the feedback service. Check your internet connection and try again.".to_string()),
                    false => Ok(SentReason::Posted {
                        number: 1234,
                        url: "https://example.com/1234".to_string(),
                    }),
                }
            })
        }),
        in_browser: Rc::new(|_, _| "GitHub opened in your browser."),
        open_issue: Rc::new(|url, _| eprintln!("flow-hello: open {url}")),
    };
    let config = FlowHelloModalConfig {
        palette: demo.palette,
        kind: match states.contains(&"new") {
            true => FlowHelloKind::NewUser,
            false => FlowHelloKind::Offer,
        },
        spaces: states.contains(&"spaces"),
        shortcuts: FlowHelloShortcuts::new(|_| None, false),
        motion: !states.contains(&"still") && !cx.reduce_motion(),
        post: Some(post),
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
