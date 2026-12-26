//! The pen: a picture of every screen, laid over it, to draw on.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User picked "Pen on right away" (Q2473): the name puts the pen
//! in the user's hand; the arrow button gives the mouse back, the pen button takes a new picture.
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: the user draws on a still picture, not on the live screen: what they
//! circle is exactly what is sent, menus that would close stay open, and no app under it can react.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    BackgroundExecutor, Bounds, Context, CursorStyle, Hsla, ImageSource, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, RenderImage,
    Subscription, WeakEntity, Window, WindowBackgroundAppearance, canvas, div, img, point, px, rgb,
};
use image::RgbaImage;

use super::app_windows::{self, AppWindow};
use super::card;
use super::floating::{Floating, watch_only};
use super::flow::render_image;
use super::picture::{self, INK, PEN};
use super::said::Said;
use super::screens;
use super::state::{Circle, Stage, Stroke};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::placement::Screen;
use crate::app::ghostex_capture::{grab, platform};

/// How long the desktop needs to take our own windows off the screen (Ghostex Capture's).
const SETTLE: Duration = Duration::from_millis(140);
/// The card is gone from the screen by then, also when the computer is too busy to say so.
const CARD_GOES: Duration = Duration::from_millis(500);
/// What was drawn fades away before the pictures of the screens go.
const INK_FADES: Duration = Duration::from_millis(140);
/// A press that hardly moved is a click, not a circle.
const LEAST_STROKE: f32 = 24.0;
/// A second stroke this near the last circle belongs to it,
const NEAR: f32 = 14.0;
/// when it is drawn this soon after.
const JOINS: Duration = Duration::from_millis(2500);
const MOST_CIRCLES: usize = 12;

pub(super) struct PenScreen {
    pub(super) screen: Screen,
    pub(super) shot: Arc<RgbaImage>,
    render: Arc<RenderImage>,
    /// The windows on every screen when the picture was taken.
    windows: Arc<Vec<AppWindow>>,
    window: Option<Floating<PenView>>,
}

/// A screen and its picture, in memory and as GPUI draws it, with the windows there were.
pub(super) struct Shot {
    screen: Screen,
    picture: RgbaImage,
    render: Arc<RenderImage>,
    windows: Arc<Vec<AppWindow>>,
}

/// The pictures of `screens`; none when the computer doesn't allow it.
pub(super) async fn pictures(
    screens: Vec<Screen>,
    scale: f32,
    executor: &BackgroundExecutor,
) -> Vec<Shot> {
    if !grab::screen_access(false) {
        return Vec::new();
    }
    let places = screens.clone();
    let windows = executor.spawn(async move { app_windows::read(&places, scale) });
    let shots = screens.into_iter().map(|screen| {
        executor.spawn(async move {
            let picture = grab::grab_area(screen.bounds, scale)?;
            let render = render_image(&picture);
            Some((screen, picture, render))
        })
    });
    let (windows, shots) = futures::join!(windows, futures::future::join_all(shots));
    let windows = Arc::new(windows);
    shots
        .into_iter()
        .flatten()
        .map(|(screen, picture, render)| Shot {
            screen,
            picture,
            render,
            windows: windows.clone(),
        })
        .collect()
}

impl GhostexGpuiApp {
    /// Takes a picture of every screen and lays it over it.
    pub(super) fn hey_ghostex_pen(&mut self, cx: &mut Context<Self>) {
        let scale = self.hey_ghostex_scale();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.opening_pen || !talk.screens.is_empty() || !matches!(talk.stage, Stage::Talking) {
            return;
        }
        talk.opening_pen = true;
        // The card doesn't belong in the picture.
        self.hide_hey_ghostex_card(cx);
        let screens = screens::all(scale, cx);
        cx.spawn(async move |this, cx| {
            let began = Instant::now();
            while began.elapsed() < CARD_GOES
                && this
                    .update(cx, |app, _| !app.hey_ghostex.card.unseen())
                    .unwrap_or(false)
            {
                let soon = cx.background_executor().timer(Duration::from_millis(10));
                soon.await;
            }
            cx.background_executor().timer(SETTLE).await;
            let shots = pictures(screens, scale, cx.background_executor()).await;
            let _ = this.update(cx, |app, cx| app.open_hey_ghostex_screens(shots, cx));
        })
        .detach();
    }

    pub(super) fn open_hey_ghostex_screens(&mut self, shots: Vec<Shot>, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.opening_pen = false;
        if !matches!(talk.stage, Stage::Talking) {
            self.unhide_hey_ghostex_card(cx);
            return self.show_hey_ghostex_card(cx);
        }
        let places: Vec<Screen> = shots.iter().map(|shot| shot.screen.clone()).collect();
        if places.is_empty() {
            talk.no_pen = true;
            self.hey_ghostex.early = None;
            self.unhide_hey_ghostex_card(cx);
            return self.show_hey_ghostex_card(cx);
        }
        talk.pen_round += 1;
        talk.screens = shots
            .into_iter()
            .map(|shot| PenScreen {
                screen: shot.screen,
                shot: Arc::new(shot.picture),
                render: shot.render,
                windows: shot.windows,
                window: None,
            })
            .collect();
        let round = talk.pen_round;
        let app = cx.weak_entity();
        let ink = self.hey_ghostex.ink.clone();
        self.hey_ghostex_pen_opens();
        cx.defer(move |cx| {
            for (index, screen) in places.into_iter().enumerate() {
                let (owner, ink) = (app.clone(), ink.clone());
                let window = Floating::open(
                    screen.bounds,
                    WindowBackgroundAppearance::Opaque,
                    cx,
                    move |_, cx| {
                        cx.new(|cx| PenView {
                            _observe: watch_only(ink, cx),
                            app: owner.clone(),
                            index,
                            seen: None,
                            goes: None,
                        })
                    },
                );
                let Some(window) = window else {
                    continue;
                };
                platform::cover_screen(window.native, screen.bounds);
                let Some(app) = app.upgrade() else {
                    return window.close(cx);
                };
                app.update(cx, |app, cx| {
                    // Ended while the windows opened.
                    let still = app
                        .hey_ghostex
                        .talk
                        .as_mut()
                        .filter(|talk| talk.pen_round == round);
                    match still.and_then(|talk| talk.screens.get_mut(index)) {
                        Some(entry) => entry.window = Some(window),
                        None => window.close(cx),
                    }
                    app.redraw_hey_ghostex_ink(cx);
                });
            }
            let _ = app.update(cx, |app, cx| {
                app.follow_hey_ghostex_early(cx);
                // Over the pictures, in the place it had.
                app.unhide_hey_ghostex_card(cx);
                app.hey_ghostex.card.raise();
                app.show_hey_ghostex_card(cx);
            });
        });
    }

    /// The arrow button: the mouse works in the apps again.
    pub(super) fn hey_ghostex_mouse(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.early = None;
        self.leave_hey_ghostex_screens(cx);
    }

    /// The user is done drawing: only the card stays.
    pub(super) fn leave_hey_ghostex_screens(&mut self, cx: &mut Context<Self>) {
        self.close_hey_ghostex_screens(cx);
        self.show_hey_ghostex_card(cx);
    }

    pub(super) fn close_hey_ghostex_screens(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.stroke = None;
        let windows: Vec<_> = talk
            .screens
            .drain(..)
            .filter_map(|entry| entry.window)
            .collect();
        if windows.is_empty() {
            return;
        }
        self.redraw_hey_ghostex_ink(cx);
        let fades = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            INK_FADES
        };
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(fades).await;
            cx.update(|cx| windows.into_iter().for_each(|window| window.close(cx)));
        })
        .detach();
    }

    fn hey_ghostex_stroke(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        begin: bool,
        cx: &mut Context<Self>,
    ) {
        if begin {
            self.end_hey_ghostex_early(index, at, cx);
        }
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        match &mut talk.stroke {
            Some(stroke) if !begin => {
                if stroke.screen == index && stroke.points.last() != Some(&at) {
                    stroke.points.push(at);
                }
            }
            stroke if begin => {
                *stroke = Some(Stroke {
                    screen: index,
                    points: vec![at],
                    began: Instant::now(),
                });
            }
            _ => return,
        }
        self.redraw_hey_ghostex_ink(cx);
    }

    fn end_hey_ghostex_stroke(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex_ink(cx);
        let stroke = self
            .hey_ghostex
            .talk
            .as_mut()
            .and_then(|talk| talk.stroke.take());
        if let Some(stroke) = stroke {
            self.add_hey_ghostex_circle(stroke, Instant::now(), cx);
        }
    }

    pub(super) fn add_hey_ghostex_circle(
        &mut self,
        stroke: Stroke,
        ended: Instant,
        cx: &mut Context<Self>,
    ) {
        let scale = self.hey_ghostex_scale();
        self.redraw_hey_ghostex_ink(cx);
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let index = stroke.screen;
        let Some(entry) = talk.screens.get(index) else {
            return;
        };
        let mut after = ghostex_hey_ghostex::words::count(&talk.words);
        let halfway = stroke.began + ended.saturating_duration_since(stroke.began) / 2;
        let mut at = halfway.saturating_duration_since(talk.sound_began);
        let mut said = Said::Waiting;
        let mut strokes = vec![stroke.points];
        let Some(drawn) = picture::around(&strokes) else {
            return;
        };
        if f32::from(drawn.size.width + drawn.size.height) <= LEAST_STROKE {
            return;
        }
        // A circle drawn in two strokes, or an arrow added to one.
        let round = talk.pen_round;
        let joins = talk.circles.last().is_some_and(|last| {
            (last.round, last.screen) == (round, index)
                && stroke.began.saturating_duration_since(last.drawn) < JOINS
                && picture::around(&last.strokes)
                    .is_some_and(|last| last.dilate(px(NEAR)).intersects(&drawn))
        });
        let number = if joins {
            let mut last = talk.circles.pop().expect("a circle to join");
            last.strokes.append(&mut strokes);
            strokes = last.strokes;
            // It belongs to the word it was begun at.
            (after, at, said) = (last.after, last.at, last.said);
            last.number
        } else if talk.circles.len() >= MOST_CIRCLES {
            return;
        } else {
            talk.circles.last().map_or(1, |last| last.number + 1)
        };
        let screen = entry.screen.bounds;
        let size = screen.size;
        let Some(circle) = picture::around(&strokes) else {
            return;
        };
        let circle = Bounds::new(circle.origin + screen.origin, circle.size);
        let window = app_windows::at(&entry.windows, circle.center());
        let window = window.map(|window| window.name.clone());
        let part = app_windows::part(&entry.windows, circle, screen);
        let part = Bounds::new(part.origin - screen.origin, part.size);
        let Some(preview) = picture::preview(&entry.shot, size, &strokes, card::PREVIEW, scale)
        else {
            return;
        };
        let cut = picture::cut(&entry.shot, size, &strokes, part);
        talk.circles.push(Circle {
            number,
            round,
            screen: index,
            strokes,
            after,
            at,
            said,
            drawn: ended,
            window: window.unwrap_or_default(),
            picture: Arc::new(cut),
            preview: render_image(&preview),
        });
    }
}

/// The picture of a screen and what is drawn on it: the lines, and where each number goes.
#[derive(Clone)]
struct Seen {
    picture: Arc<RenderImage>,
    strokes: Vec<Vec<Point<Pixels>>>,
    numbers: Vec<(u32, Point<Pixels>)>,
}

pub(super) struct PenView {
    app: WeakEntity<GhostexGpuiApp>,
    index: usize,
    /// What it showed last, and since when that fades away.
    seen: Option<Seen>,
    goes: Option<Instant>,
    _observe: Subscription,
}

impl PenView {
    fn with_app(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>),
    ) {
        if let Some(app) = self.app.upgrade() {
            app.update(cx, f);
        }
    }
}

fn picture_of(render: Arc<RenderImage>, viewport: gpui::Size<Pixels>) -> impl IntoElement {
    img(ImageSource::Render(render))
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .w(viewport.width)
        .h(viewport.height)
}

/// The strokes, as the pen leaves them.
fn ink(strokes: Vec<Vec<Point<Pixels>>>, shown: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            for points in &strokes {
                let mut path = PathBuilder::stroke(px(PEN));
                let mut points = points.iter().map(|at| *at + bounds.origin);
                let Some(first) = points.next() else {
                    continue;
                };
                path.move_to(first);
                for at in points {
                    path.line_to(at);
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, Hsla::from(rgb(INK)).opacity(shown));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

impl Render for PenView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let index = self.index;
        let root = div()
            .id(("hey-ghostex-screen", index))
            .size_full()
            .relative()
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let at = event.position;
                    this.with_app(cx, |app, cx| app.hey_ghostex_stroke(index, at, true, cx));
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    let at = event.position;
                    this.with_app(cx, |app, cx| app.hey_ghostex_stroke(index, at, false, cx));
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.with_app(cx, |app, cx| app.end_hey_ghostex_stroke(cx));
                }),
            );
        let Some(owner) = self.app.upgrade() else {
            return root;
        };
        let app = owner.read(cx);
        let talk = app.hey_ghostex.talk.as_ref();
        let entry = talk.and_then(|talk| Some((talk, talk.screens.get(index)?)));
        // Only the picture that opened this window: the next pen has windows of its own.
        let entry = entry.filter(|(_, entry)| {
            let seen = self.seen.as_ref();
            self.goes.is_none() && seen.is_none_or(|seen| Arc::ptr_eq(&seen.picture, &entry.render))
        });
        let shown = if let Some((talk, entry)) = entry {
            let here = talk
                .circles
                .iter()
                .filter(|circle| circle.round == talk.pen_round && circle.screen == index);
            let mut strokes: Vec<_> = here
                .clone()
                .flat_map(|circle| circle.strokes.clone())
                .collect();
            let drawing = talk.stroke.as_ref().filter(|stroke| stroke.screen == index);
            strokes.extend(drawing.map(|stroke| stroke.points.clone()));
            if let Some(early) = &app.hey_ghostex.early {
                strokes.extend(early.ink(entry.screen.bounds));
            }
            let numbers = here.filter_map(|circle| {
                let corner = picture::around(&circle.strokes)?.origin - point(px(9.0), px(9.0));
                let corner = point(corner.x.max(px(2.0)), corner.y.max(px(2.0)));
                Some((circle.number, corner))
            });
            self.seen = Some(Seen {
                picture: entry.render.clone(),
                strokes,
                numbers: numbers.collect(),
            });
            1.0
        } else {
            let goes = *self.goes.get_or_insert_with(Instant::now);
            let gone = goes.elapsed().as_secs_f32() / INK_FADES.as_secs_f32();
            if gone < 1.0 {
                window.request_animation_frame();
            }
            (1.0 - gone).max(0.0)
        };
        let Some(seen) = self.seen.clone() else {
            return root;
        };
        root.child(picture_of(seen.picture, window.viewport_size()))
            .child(ink(seen.strokes, shown))
            .children(seen.numbers.into_iter().map(|(number, corner)| {
                card::badge(number, 22.0, 13.0)
                    .absolute()
                    .left(corner.x)
                    .top(corner.y)
                    .opacity(shown)
            }))
    }
}
