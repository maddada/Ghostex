//! Measuring only (W1273), never committed: scrolls in step with the screen's refresh and notes
//! every frame: when it came, how long the main thread was busy with it and with what.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use futures::channel::oneshot;
use gpui::{
    App, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    ScrollDelta, ScrollEvent, TouchPhase, Window, point, px,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Deserialize)]
pub(super) struct Scroll {
    x: f32,
    y: f32,
    /// `steady`: `speed` points a second. `fling`: starts at `speed` and coasts. `wheel`: a notch of
    /// `lines` lines every `every` ms. `bar`: the pointer pulls the scroll bar `speed` points a
    /// second. `idle`: nothing moves.
    kind: String,
    #[serde(default)]
    speed: f32,
    #[serde(default)]
    lines: f32,
    #[serde(default)]
    every: f32,
    ms: f32,
    /// Turns round after so many ms.
    #[serde(default)]
    turn: f32,
    /// Notes what the main thread is doing too.
    #[serde(default)]
    sample: bool,
}

#[derive(Default, Clone)]
struct Frame {
    at: f64,
    busy: f64,
    build: f64,
    prepaint: f64,
    paint: f64,
    layout: f64,
    shape: f64,
    lines: u64,
    nodes: u64,
    views: u64,
}

struct Recorder {
    plan: Scroll,
    start: Instant,
    last: Instant,
    notches: u32,
    speed: f32,
    pulled: f32,
    frames: Vec<Frame>,
    done: Option<oneshot::Sender<()>>,
}

fn ms(from: std::time::Duration) -> f64 {
    from.as_secs_f64() * 1000.0
}

pub(super) fn start(
    plan: Scroll,
    window: &mut Window,
    _: &mut App,
) -> (oneshot::Receiver<()>, impl Fn() -> Value + use<>) {
    let (done, wait) = oneshot::channel();
    let now = Instant::now();
    let speed = plan.speed;
    let sample = plan.sample && cfg!(unix);
    #[cfg(unix)]
    if sample {
        super::control_sample::start();
    }
    let recorder = Rc::new(RefCell::new(Recorder {
        plan,
        start: now,
        last: now,
        notches: 0,
        speed,
        pulled: 0.0,
        frames: Vec::with_capacity(2000),
        done: Some(done),
    }));
    window.reset_layout_stats();
    let own = recorder.clone();
    window.on_next_frame(move |window, cx| step(own, true, window, cx));
    let result = move || {
        let recorder = recorder.borrow();
        let frames = recorder.frames.iter().map(|f| {
            json!([
                f.at, f.busy, f.build, f.prepaint, f.paint, f.layout, f.shape, f.lines, f.nodes,
                f.views
            ])
        });
        let mut answer = json!({ "frames": frames.collect::<Vec<_>>() });
        #[cfg(unix)]
        if sample {
            answer["began"] = json!(super::control_sample::clock(recorder.start));
            answer["sampled"] = super::control_sample::stop();
        }
        answer
    };
    (wait, result)
}

fn step(recorder: Rc<RefCell<Recorder>>, first: bool, window: &mut Window, cx: &mut App) {
    let now = Instant::now();
    let stats = window.layout_stats();
    window.reset_layout_stats();
    let (events, over, index) = {
        let mut r = recorder.borrow_mut();
        if first {
            r.start = now;
            r.last = now;
        }
        // What the frame before cost is known now.
        if let Some(frame) = r.frames.last_mut() {
            frame.build = ms(stats.build_time);
            frame.prepaint = ms(stats.prepaint_time);
            frame.paint = ms(stats.paint_time);
            frame.layout = ms(stats.compute_layout_time);
            frame.shape = ms(stats.shape_time);
            frame.lines = stats.lines_shaped;
            frame.nodes = stats.nodes_created + stats.nodes_reused;
            frame.views = stats.views_built;
        }
        let elapsed = ms(now - r.start) as f32;
        let gone = (now - r.last).as_secs_f32();
        r.last = now;
        let at = point(px(r.plan.x), px(r.plan.y));
        let way = if r.plan.turn > 0.0 && (elapsed / r.plan.turn) as u32 % 2 == 1 {
            -1.0
        } else {
            1.0
        };
        let scroll = |delta| {
            PlatformInput::Scroll(ScrollEvent {
                position: at,
                delta,
                touch_phase: TouchPhase::Moved,
                ..Default::default()
            })
        };
        let moved = |y: f32, pressed: bool| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(at.x, at.y + px(y)),
                pressed_button: pressed.then_some(MouseButton::Left),
                modifiers: Modifiers::default(),
            })
        };
        let mut events = Vec::new();
        let kind = r.plan.kind.clone();
        let over = elapsed >= r.plan.ms;
        if first {
            events.push(moved(0.0, false));
            if kind == "bar" {
                events.push(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }));
            }
        }
        match kind.as_str() {
            _ if over => {
                if kind == "bar" {
                    events.push(PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: point(at.x, at.y + px(r.pulled)),
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }));
                }
            }
            "steady" => {
                let by = -r.plan.speed * gone * way;
                if by != 0.0 {
                    events.push(scroll(ScrollDelta::Pixels(point(px(0.0), px(by)))));
                }
            }
            "fling" => {
                let by = -r.speed * gone;
                r.speed *= 0.975f32.powf(gone / 0.00833);
                if by.abs() > 0.05 {
                    events.push(scroll(ScrollDelta::Pixels(point(px(0.0), px(by)))));
                }
            }
            "wheel" => {
                let due = (elapsed / r.plan.every) as u32 + 1;
                while r.notches < due {
                    r.notches += 1;
                    events.push(scroll(ScrollDelta::Lines(point(0.0, -r.plan.lines * way))));
                }
            }
            "bar" => {
                r.pulled += r.plan.speed * gone * way;
                let pulled = r.pulled;
                events.push(moved(pulled, true));
            }
            _ => {}
        }
        let at = ms(now - r.start);
        r.frames.push(Frame {
            at,
            ..Default::default()
        });
        (events, over, r.frames.len() - 1)
    };
    for event in events {
        window.dispatch_event(event, cx);
    }
    // The next task of the main thread runs once this frame is drawn and handed over.
    let own = recorder.clone();
    cx.spawn(async move |_| {
        if let Some(frame) = own.borrow_mut().frames.get_mut(index) {
            frame.busy = ms(now.elapsed());
        }
    })
    .detach();
    if over {
        if let Some(done) = recorder.borrow_mut().done.take() {
            let _ = done.send(());
        }
        return;
    }
    window.on_next_frame(move |window, cx| step(recorder, false, window, cx));
}
