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
    App, BackgroundExecutor, Bounds, Context, CursorStyle, ImageSource, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, RenderImage,
    Subscription, WeakEntity, Window, WindowBackgroundAppearance, canvas, div, img, point, px, rgb,
};
use image::RgbaImage;

use super::card;
use super::floating::{Floating, watch};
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
/// The card's own window is drawn by then.
const CARD_OPENS: Duration = Duration::from_millis(160);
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
    /// The card is on this one.
    pub(super) card: bool,
    window: Option<Floating<PenView>>,
}

/// A screen and its picture, in memory and as GPUI draws it.
pub(super) type Shot = (Screen, RgbaImage, Arc<RenderImage>);

/// The pictures of `screens`; none when the computer doesn't allow it.
pub(super) async fn pictures(
    screens: Vec<Screen>,
    scale: f32,
    executor: &BackgroundExecutor,
) -> Vec<Shot> {
    if !grab::screen_access(false) {
        return Vec::new();
    }
    let shots = screens.into_iter().map(|screen| {
        executor.spawn(async move {
            let shot = grab::grab_area(screen.bounds, scale)?;
            let render = render_image(&shot);
            Some((screen, shot, render))
        })
    });
    let shots = futures::future::join_all(shots).await;
    shots.into_iter().flatten().collect()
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
        talk.window.close(cx);
        let screens = screens::all(scale, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let shots = pictures(screens, scale, cx.background_executor()).await;
            let _ = this.update(cx, |app, cx| app.open_hey_ghostex_screens(shots, cx));
        })
        .detach();
    }

    pub(super) fn open_hey_ghostex_screens(&mut self, shots: Vec<Shot>, cx: &mut Context<Self>) {
        let scale = self.hey_ghostex_scale();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.opening_pen = false;
        if !matches!(talk.stage, Stage::Talking) {
            return;
        }
        let places: Vec<Screen> = shots.iter().map(|(screen, ..)| screen.clone()).collect();
        if places.is_empty() {
            talk.no_pen = true;
            self.hey_ghostex.early = None;
            self.show_hey_ghostex_card(cx);
            return;
        }
        let card = screens::with_pointer(&places, scale);
        talk.pen_round += 1;
        talk.screens = shots
            .into_iter()
            .enumerate()
            .map(|(index, (screen, shot, render))| PenScreen {
                screen,
                shot: Arc::new(shot),
                render,
                card: index == card,
                window: None,
            })
            .collect();
        let round = talk.pen_round;
        let app = cx.weak_entity();
        self.hey_ghostex_pen_opens();
        cx.defer(move |cx| {
            for (index, screen) in places.into_iter().enumerate() {
                let owner = app.clone();
                let window = Floating::open(
                    screen.bounds,
                    WindowBackgroundAppearance::Opaque,
                    cx,
                    move |_, cx| {
                        cx.new(|cx| PenView {
                            _observe: watch(&owner, cx),
                            app: owner.clone(),
                            index,
                            last: None,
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
                    app.redraw_hey_ghostex(cx);
                });
            }
            let _ = app.update(cx, |app, cx| app.follow_hey_ghostex_early(cx));
        });
    }

    /// The arrow button: the mouse works in the apps again.
    pub(super) fn hey_ghostex_mouse(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.early = None;
        self.leave_hey_ghostex_screens(cx);
    }

    /// The card moves from the pictures of the screens into a window of its own. The pictures stay
    /// until that window is there, so the card never blinks.
    pub(super) fn leave_hey_ghostex_screens(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.stroke = None;
        let windows: Vec<_> = talk
            .screens
            .drain(..)
            .filter_map(|entry| entry.window)
            .collect();
        self.show_hey_ghostex_card(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CARD_OPENS).await;
            let _ = this.update(cx, |app, cx| {
                windows.into_iter().for_each(|window| window.close(cx));
                // Change was clicked in one of them, and it takes the keyboard along.
                app.keep_hey_ghostex_keyboard(cx);
            });
        })
        .detach();
    }

    pub(super) fn close_hey_ghostex_screens(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.stroke = None;
        for window in talk.screens.drain(..).filter_map(|entry| entry.window) {
            window.close(cx);
        }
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
        self.redraw_hey_ghostex(cx);
    }

    fn end_hey_ghostex_stroke(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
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
        self.redraw_hey_ghostex(cx);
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
        let size = entry.screen.bounds.size;
        let (Some(cut), Some(preview)) = (
            picture::cut(&entry.shot, size, &strokes),
            picture::preview(&entry.shot, size, &strokes, card::PREVIEW, scale),
        ) else {
            return;
        };
        talk.circles.push(Circle {
            number,
            round,
            screen: index,
            strokes,
            after,
            at,
            said,
            drawn: ended,
            picture: Arc::new(cut),
            preview: render_image(&preview),
        });
    }
}

pub(super) struct PenView {
    app: WeakEntity<GhostexGpuiApp>,
    index: usize,
    /// What it showed last, and whether the card was on it.
    last: Option<(Arc<RenderImage>, bool)>,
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

impl PenView {
    /// Tells how high the card is, for the window that shows it after the pictures are gone.
    fn card_height(&self) -> impl IntoElement {
        let owner = self.app.clone();
        canvas(
            move |bounds: Bounds<Pixels>, _, cx: &mut App| {
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |app, _| {
                        if let Some(talk) = app.hey_ghostex.talk.as_mut() {
                            talk.card_height = Some(bounds.size.height.ceil());
                        }
                    });
                });
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0()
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

/// The card where its own window will show it.
fn card_at(app: &GhostexGpuiApp, owner: &WeakEntity<GhostexGpuiApp>, cx: &App) -> gpui::Div {
    div()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(card::FROM_BOTTOM))
        .flex()
        .justify_center()
        .children(card::card(app, owner, cx))
}

/// The strokes, as the pen leaves them.
fn ink(strokes: Vec<Vec<Point<Pixels>>>) -> impl IntoElement {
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
                    window.paint_path(path, rgb(INK));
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
        let Some((talk, entry)) = app
            .hey_ghostex
            .talk
            .as_ref()
            .and_then(|talk| Some((talk, talk.screens.get(index)?)))
        else {
            // The card's own window is opening over it.
            let viewport = window.viewport_size();
            return root.when_some(self.last.clone(), |root, (render, card)| {
                root.child(picture_of(render, viewport))
                    .when(card, |root| root.child(card_at(app, &self.app, cx)))
            });
        };
        self.last = Some((entry.render.clone(), entry.card));
        let here: Vec<&Circle> = talk
            .circles
            .iter()
            .filter(|circle| circle.round == talk.pen_round && circle.screen == index)
            .collect();
        let mut strokes: Vec<Vec<Point<Pixels>>> = here
            .iter()
            .flat_map(|circle| circle.strokes.clone())
            .collect();
        let drawing = talk.stroke.as_ref().filter(|stroke| stroke.screen == index);
        strokes.extend(drawing.map(|stroke| stroke.points.clone()));
        if let Some(early) = &app.hey_ghostex.early {
            strokes.extend(early.ink(entry.screen.bounds));
        }
        let viewport = window.viewport_size();
        root.child(picture_of(entry.render.clone(), viewport))
            .child(ink(strokes))
            .children(here.iter().filter_map(|circle| {
                let corner = picture::around(&circle.strokes)?.origin - point(px(9.0), px(9.0));
                Some(
                    card::badge(circle.number, 22.0, 13.0)
                        .absolute()
                        .left(corner.x.max(px(2.0)))
                        .top(corner.y.max(px(2.0))),
                )
            }))
            // Out of the way while something is drawn, so a circle can go under it.
            .when(entry.card && talk.stroke.is_none(), |root| {
                root.child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .right(px(0.0))
                        .bottom(px(card::FROM_BOTTOM))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .relative()
                                .children(card::card(app, &self.app, cx))
                                .child(self.card_height()),
                        ),
                )
            })
    }
}
