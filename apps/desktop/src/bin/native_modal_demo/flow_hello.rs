//! "Say hello to Ghostex Flow" preview. Run with `GHOSTEX_NATIVE_MODAL_DEMO=flow-hello` and
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light`. States, joined by commas: `still` (as under Reduce
//! Motion), `switched` (the words for someone who is in Flow already), `at-<seconds>` (one moment).
use super::flow_hello_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: FlowHelloHost = Rc::new(|command, cx: &mut App| {
        eprintln!(
            "flow-hello: {}",
            match command {
                FlowHelloCommand::Flow => "flow",
                FlowHelloCommand::Classic => "classic",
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
        kind: match states.contains(&"switched") {
            true => FlowHelloKind::Switched,
            false => FlowHelloKind::Offer,
        },
        picture: match states.contains(&"pair") {
            true => FlowHelloPicture::Pair,
            false => FlowHelloPicture::OpensOut,
        },
        motion: !states.contains(&"still") && !cx.reduce_motion(),
    };
    let (window, view) = super::open_modal_window(
        FLOW_HELLO_MODAL_WIDTH,
        FLOW_HELLO_MODAL_INITIAL_HEIGHT,
        move |window, cx| cx.new(|cx| GpuiFlowHelloModalWindow::new(config, host, window, cx)),
        cx,
    );
    if let Some(seconds) = held {
        view.update(cx, |view, cx| view.hold_at(seconds, cx));
    }
    film(window, view, cx);
}

/// TEST ONLY, not for the branch: every frame of FLOW_FILM_SECONDS as a picture in FLOW_FILM.
#[cfg(not(feature = "modal-demo-snapshot"))]
fn film<T: 'static>(_: T, _: gpui::Entity<GpuiFlowHelloModalWindow>, _: &mut App) {}

#[cfg(feature = "modal-demo-snapshot")]
fn film(
    window: gpui::WindowHandle<gpui_component::Root>,
    view: gpui::Entity<GpuiFlowHelloModalWindow>,
    cx: &mut App,
) {
    let Ok(dir) = std::env::var("FLOW_FILM") else {
        return;
    };
    let number = |name: &str, or: f32| {
        std::env::var(name)
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(or)
    };
    let (seconds, fps) = (
        number("FLOW_FILM_SECONDS", 12.4),
        number("FLOW_FILM_FPS", 60.0),
    );
    let from = number("FLOW_FILM_FROM", 0.0);
    cx.spawn(async move |cx| {
        for _ in 0..4 {
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.bounds_changed(cx);
                window.draw(cx).clear(cx);
            });
            cx.background_executor()
                .timer(std::time::Duration::from_millis(200))
                .await;
        }
        for index in 0..(seconds * fps).round() as u32 {
            let _ = cx.update(|cx| {
                view.update(cx, |view, cx| view.hold_at(from + index as f32 / fps, cx))
            });
            let _ = cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                match window.render_to_image() {
                    Ok(image) => image.save(format!("{dir}/{index:05}.png")).unwrap(),
                    Err(error) => eprintln!("frame {index}: {error}"),
                }
            });
        }
        let _ = cx.update(|_| {
            std::fs::write(
                std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT").unwrap(),
                "done",
            )
        });
    })
    .detach();
}
