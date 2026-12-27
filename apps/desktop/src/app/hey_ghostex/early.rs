//! Arrows drawn before the pen is there.
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: the pen waits for Hex to check the name, which takes seconds while
//! Hex loads its model after a start, and for its windows to open. Whoever says the name and draws at
//! once drew on nothing, and that was lost. So a thread follows the mouse while somebody
//! speaks, and forgets it again unless they say the name. What was drawn since then becomes an arrow
//! on the pictures, which are taken when the name is heard. The app under the mouse gets that press
//! too: nothing can lie over it before the name is certain.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use gpui::{Context, Pixels, Point, point, px};

use super::drawing::{Shape, Stroke, Tool};
use super::state::Stage;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::{grab, platform};

const EVERY: Duration = Duration::from_millis(8);
/// How often the strokes are taken over while the pen's windows come up.
const TAKE: Duration = Duration::from_millis(16);
/// The pen's windows get every press this long after they were opened.
const UP_AFTER: Duration = Duration::from_millis(1000);
/// The pen and this thread see the same press this near each other.
const SAME_PRESS: f32 = 60.0;

/// As the system tells it, and from [`Early::on_screen`] on in GPUI's global space.
struct Drawn {
    points: Vec<Point<Pixels>>,
    began: Instant,
    ended: Option<Instant>,
}

pub(crate) struct Early {
    strokes: Arc<Mutex<Vec<Drawn>>>,
    stop: Arc<AtomicBool>,
    /// The listener starts before a window tells it.
    pub(super) scale: f32,
    /// When the pen's windows began to open.
    opened: Option<Instant>,
}

fn lock(strokes: &Mutex<Vec<Drawn>>) -> MutexGuard<'_, Vec<Drawn>> {
    strokes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Early {
    /// `None` where this computer gives no pictures to draw on.
    pub(super) fn watch() -> Option<Self> {
        if !grab::screen_access(false) {
            return None;
        }
        let strokes: Arc<Mutex<Vec<Drawn>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        std::thread::Builder::new()
            .name("ghostex-hey-ghostex-pen".into())
            .spawn({
                let (strokes, stop) = (strokes.clone(), stop.clone());
                move || follow(&strokes, &stop)
            })
            .ok()?;
        Some(Self {
            strokes,
            stop,
            scale: 1.0,
            opened: None,
        })
    }

    /// What was begun before the name isn't meant for it.
    pub(super) fn keep_since(&self, name: Instant) {
        lock(&self.strokes).retain(|stroke| stroke.began >= name);
    }

    fn on_screen(&self, stroke: &Drawn) -> Drawn {
        // A Mac tells it in GPUI's space already.
        let by = if cfg!(target_os = "macos") {
            1.0
        } else {
            self.scale
        };
        Drawn {
            points: stroke
                .points
                .iter()
                .map(|at| point(at.x / by, at.y / by))
                .collect(),
            ..*stroke
        }
    }
}

impl Drop for Early {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn follow(strokes: &Mutex<Vec<Drawn>>, stop: &AtomicBool) {
    // A press that is held already is about something else.
    let mut drawing = platform::pen_pointer(1.0).is_some_and(|(_, pressed)| pressed);
    while !stop.load(Ordering::Relaxed) {
        let Some((at, pressed)) = platform::pen_pointer(1.0) else {
            return;
        };
        let now = Instant::now();
        let mut strokes = lock(strokes);
        if pressed && !drawing {
            strokes.push(Drawn {
                points: vec![at],
                began: now,
                ended: None,
            });
        } else if let Some(stroke) = strokes.last_mut().filter(|stroke| stroke.ended.is_none()) {
            if !pressed {
                stroke.ended = Some(now);
            } else if stroke.points.last() != Some(&at) {
                stroke.points.push(at);
            }
        }
        drawing = pressed;
        drop(strokes);
        std::thread::sleep(EVERY);
    }
}

impl GhostexGpuiApp {
    /// The pen's windows are about to open.
    pub(super) fn hey_ghostex_pen_opens(&mut self) {
        if let Some(early) = self.hey_ghostex.early.as_mut() {
            early.opened = Some(Instant::now());
        }
    }

    /// They are open: takes over what was drawn, until every press is sure to reach them.
    pub(super) fn follow_hey_ghostex_early(&mut self, cx: &mut Context<Self>) {
        if self.hey_ghostex.early.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let more = this.update(cx, |app, cx| app.take_hey_ghostex_early(cx));
                if !more.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(TAKE).await;
            }
        })
        .detach();
    }

    /// Answers whether there may be more.
    fn take_hey_ghostex_early(&mut self, cx: &mut Context<Self>) -> bool {
        let talking =
            self.hey_ghostex.talk.as_ref().is_some_and(|talk| {
                matches!(talk.stage, Stage::Talking) && !talk.screens.is_empty()
            });
        let Some(early) = self.hey_ghostex.early.as_ref().filter(|_| talking) else {
            return false;
        };
        let Some(opened) = early.opened else {
            return false;
        };
        let mut strokes = lock(&early.strokes);
        let drawing = strokes.last().is_some_and(|stroke| stroke.ended.is_none());
        let up = opened.elapsed() >= UP_AFTER && !drawing;
        // One that began since may be the pen's own.
        let ready = strokes
            .iter()
            .take_while(|stroke| stroke.ended.is_some() && (up || stroke.began < opened))
            .count();
        let ready: Vec<Drawn> = strokes
            .drain(..ready)
            .map(|stroke| early.on_screen(&stroke))
            .collect();
        drop(strokes);
        if up {
            self.hey_ghostex.early = None;
        }
        if drawing || !ready.is_empty() {
            self.redraw_hey_ghostex_ink(cx);
        }
        for stroke in ready {
            self.add_hey_ghostex_early(stroke, cx);
        }
        !up
    }

    /// The pen has a press at `at` on screen `index`, so its windows are up. The thread saw that
    /// press too: only what was drawn before it is taken over.
    pub(super) fn end_hey_ghostex_early(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(early) = self.hey_ghostex.early.take() else {
            return;
        };
        let origin = self
            .hey_ghostex
            .talk
            .as_ref()
            .and_then(|talk| talk.screens.get(index))
            .map(|entry| entry.screen.bounds.origin);
        let (Some(origin), Some(opened)) = (origin, early.opened) else {
            return;
        };
        let press = at + origin;
        let mut strokes: Vec<Drawn> = lock(&early.strokes)
            .iter()
            .map(|stroke| early.on_screen(stroke))
            .collect();
        let near = |stroke: &Drawn| {
            let from = stroke.points[0];
            (from.x - press.x).abs() <= px(SAME_PRESS) && (from.y - press.y).abs() <= px(SAME_PRESS)
        };
        if let Some(same) = strokes
            .iter()
            .position(|stroke| stroke.began >= opened && near(stroke))
        {
            strokes.truncate(same);
        }
        for stroke in strokes {
            self.add_hey_ghostex_early(stroke, cx);
        }
    }

    fn add_hey_ghostex_early(&mut self, drawn: Drawn, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_ref() else {
            return;
        };
        let Some(screen) = talk
            .screens
            .iter()
            .position(|entry| entry.screen.bounds.contains(&drawn.points[0]))
        else {
            return;
        };
        let origin = talk.screens[screen].screen.bounds.origin;
        let on_it = |at: Point<Pixels>| at - origin;
        let Some(last) = drawn.points.last() else {
            return;
        };
        let stroke = Stroke {
            screen,
            // The tool there is before one can be chosen.
            shape: Shape::new(Tool::Arrow, on_it(drawn.points[0]), on_it(*last), false),
            began: drawn.began,
        };
        let ended = drawn.ended.unwrap_or_else(Instant::now);
        self.add_hey_ghostex_drawing(stroke, ended, cx);
    }
}

impl Early {
    /// What isn't on a picture yet and was drawn on the screen with these bounds.
    pub(super) fn shapes(&self, screen: gpui::Bounds<Pixels>) -> Vec<Shape> {
        lock(&self.strokes)
            .iter()
            .map(|stroke| self.on_screen(stroke))
            .filter(|stroke| screen.contains(&stroke.points[0]))
            .filter_map(|stroke| {
                let (first, last) = (stroke.points.first()?, stroke.points.last()?);
                let (first, last) = (*first - screen.origin, *last - screen.origin);
                Some(Shape::new(Tool::Arrow, first, last, false))
            })
            .collect()
    }
}
