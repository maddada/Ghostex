//! Measuring only (W1292), never merged: drags something at the rate of a real mouse, from a thread
//! of its own, and notes for every picture which place of the pointer it was drawn with and when it
//! was handed over and shown. How far the dragged thing is behind the pointer follows from that:
//! where the pointer was when the picture came on screen, less where it was drawn.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, Window, point, px,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Deserialize)]
pub(super) struct Pull {
    /// Where the button goes down.
    x: f32,
    y: f32,
    /// The far end of the way, from where it goes back and forth.
    to_x: f32,
    to_y: f32,
    /// Points a second.
    speed: f32,
    ms: f32,
    /// Events a second, as the mouse sends them.
    #[serde(default = "rate")]
    rate: f32,
    /// Windows and macOS hand over only the newest of the moves that wait; X11 and Wayland all.
    #[serde(default = "merges")]
    merge: bool,
    /// Lets go where it began, so that nothing has moved afterwards.
    #[serde(default = "yes")]
    home: bool,
    /// Goes there once and stays.
    #[serde(default)]
    stay: bool,
    /// Real events come from outside; this only writes down.
    #[serde(default)]
    listen: bool,
}

fn rate() -> f32 {
    500.0
}

fn merges() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

fn yes() -> bool {
    true
}

impl Pull {
    /// How far along its way the pointer is after `t` seconds, in points, and where that is.
    fn at(&self, t: f32) -> (f32, f32) {
        let (dx, dy) = (self.to_x - self.x, self.to_y - self.y);
        let long = dx.hypot(dy).max(1.0);
        let gone = match self.stay {
            true => (self.speed * t).min(long),
            false => (self.speed * t) % (2.0 * long),
        };
        let along = if gone > long { 2.0 * long - gone } else { gone };
        (self.x + dx * along / long, self.y + dy * along / long)
    }
}

struct Heard {
    /// When the mouse sent it, when it was handled, and how long that took, in ms.
    sent: f64,
    began: f64,
    took: f64,
    at: (f32, f32),
}

fn ms(from: Duration) -> f64 {
    from.as_secs_f64() * 1000.0
}

fn moved(at: (f32, f32), pressed: bool) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: point(px(at.0), px(at.1)),
        pressed_button: pressed.then_some(MouseButton::Left),
        modifiers: Modifiers::default(),
    })
}

fn send(window: AnyWindowHandle, event: PlatformInput, cx: &mut AsyncApp) -> anyhow::Result<()> {
    window.update(cx, |_, window, cx| {
        window.dispatch_event(event, cx);
    })
}

/// Where the islands, the opening and the ghost are in every picture.
struct Places {
    stage: gpui::Entity<super::stage::IslandsStage>,
    start: Instant,
    seen: RefCell<Vec<Value>>,
}

impl Places {
    fn note(&self, cx: &App) {
        let frame = self.stage.read(cx).scene.frame();
        let of = |r: ghostex_islands_core::Rect| json!([r.x, r.y, r.w, r.h]);
        self.seen.borrow_mut().push(json!({
            "ms": ms(self.start.elapsed()),
            "islands": frame.islands.iter().map(|i| json!([format!("{:?}", i.tile), of(i.rect), i.opacity])).collect::<Vec<_>>(),
            "slot": frame.slot.map(|(r, shown)| json!([of(r), shown])),
            "merge": frame.merge.map(of),
            "ghost": frame.ghost.map(|g| of(g.rect)),
        }));
    }
}

/// Keeps asking for the numbers of each picture, which only costs a callback at its start.
fn count(
    stats: Rc<RefCell<Vec<Value>>>,
    on: Rc<std::cell::Cell<bool>>,
    places: Rc<Places>,
    window: &mut Window,
    cx: &App,
) {
    places.note(cx);
    let layout = window.layout_stats();
    window.reset_layout_stats();
    stats.borrow_mut().push(json!([
        ms(layout.build_time),
        ms(layout.prepaint_time),
        ms(layout.paint_time),
        ms(layout.compute_layout_time),
        ms(layout.shape_time),
        layout.nodes_created + layout.nodes_reused,
        layout.views_built,
    ]));
    if on.get() {
        window.on_next_frame(move |window, cx: &mut App| count(stats, on, places, window, cx));
    }
}

pub(super) async fn run(
    plan: &Pull,
    stage: gpui::Entity<super::stage::IslandsStage>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> anyhow::Result<Value> {
    let from = (plan.x, plan.y);
    if !plan.listen {
        send(window, moved(from, false), cx)?;
        pause(120.0, cx).await;
        send(
            window,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(from.0), px(from.1)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        )?;
        pause(40.0, cx).await;
    }

    let refresh = window.update(cx, |_, window, cx| window.refresh_interval(cx))?;
    let stats = Rc::new(RefCell::new(Vec::new()));
    let counting = Rc::new(std::cell::Cell::new(true));
    let places = Rc::new(Places {
        stage,
        start: Instant::now(),
        seen: RefCell::default(),
    });
    window.update(cx, |_, window, _| {
        window.reset_layout_stats();
        let (stats, counting, places) = (stats.clone(), counting.clone(), places.clone());
        window.on_next_frame(move |window, cx: &mut App| {
            count(stats, counting, places, window, cx)
        });
    })?;

    gpui::measure::views();
    gpui::measure::start();
    let start = places.start;
    let clock = clock();
    let (sender, mut moves) = unbounded::<(Instant, (f32, f32))>();
    let hand = plan.clone();
    if plan.listen {
        drop(sender);
        pause(plan.ms, cx).await;
    } else {
        std::thread::Builder::new()
            .name("pull-hand".into())
            .spawn(move || {
                let step = Duration::from_secs_f32(1.0 / hand.rate.max(20.0));
                let mut due = start;
                while start.elapsed().as_secs_f32() * 1000.0 < hand.ms {
                    due += step;
                    if let Some(wait) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                    let now = Instant::now();
                    let at = hand.at((now - start).as_secs_f32());
                    if sender.unbounded_send((now, at)).is_err() {
                        return;
                    }
                }
            })?;
    }

    let mut heard: Vec<Heard> = Vec::with_capacity(4000);
    while let Some((mut sent, mut at)) = moves.next().await {
        while plan.merge
            && let Ok((later, there)) = moves.try_recv()
        {
            (sent, at) = (later, there);
        }
        let began = Instant::now();
        send(window, moved(at, true), cx)?;
        heard.push(Heard {
            sent: ms(sent - start),
            began: ms(began - start),
            took: ms(began.elapsed()),
            at,
        });
    }
    counting.set(false);
    if !plan.listen {
        let end = if plan.home {
            from
        } else {
            plan.at(plan.ms / 1000.0)
        };
        send(window, moved(end, true), cx)?;
        pause(120.0, cx).await;
        send(
            window,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(end.0), px(end.1)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        )?;
        pause(120.0, cx).await;
    }

    let own = window.window_id().as_u64();
    let since = |at: Instant| match at.checked_duration_since(start) {
        Some(after) => ms(after),
        None => -ms(start - at),
    };
    let pictures = gpui::measure::stop()
        .into_iter()
        .filter(|picture| picture.window == own)
        .map(|picture| {
            json!({
                "asked": since(picture.began),
                "drawn": since(picture.drawn),
                "handed": since(picture.handed),
                "shown": picture.shown.map(since),
                "due": picture.due.map(since),
                "at": [picture.pointer.0, picture.pointer.1],
            })
        });
    let answer = json!({
        "refresh": refresh.map(ms),
        "pictures": pictures.collect::<Vec<_>>(),
        "heard": heard.iter().map(|h| json!([h.sent, h.began, h.took, h.at.0, h.at.1])).collect::<Vec<_>>(),
        "stats": stats.borrow().clone(),
        "note": gpui::measure::note(),
        "clock": clock,
        "places": places.seen.borrow().clone(),
        "views": gpui::measure::views(),
    });
    Ok(answer)
}

/// The computer's clock at the start in ms, which the X server's own notes of when a picture was
/// shown go by.
#[cfg(target_os = "linux")]
fn clock() -> Option<f64> {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    (read == 0).then(|| now.tv_sec as f64 * 1000.0 + now.tv_nsec as f64 / 1e6)
}

#[cfg(not(target_os = "linux"))]
fn clock() -> Option<f64> {
    None
}

async fn pause(ms: f32, cx: &mut AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_secs_f32(ms / 1000.0))
        .await;
}
