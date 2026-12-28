//! The pen: a picture of every screen, laid over it, to draw on.
//!
//! CDXC:HeyGhostex 2026-12-28 DECISION: User: "I want the actual pre-selected to be the cursor so I can click around while I'm talking and then if I press A I get the arrow". So nothing lies over the screens until a tool is chosen, which takes new pictures of them; the cursor, V and Escape give the mouse back. Supersedes "Pen on right away" (Q2473, 2026-12-24).
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: the user draws on a still picture, not on the live screen: what they
//! point at is exactly what is sent, menus that would close stay open, and no app under it can react.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    BackgroundExecutor, BorderStyle, Bounds, Context, CursorStyle, FocusHandle, Hsla, ImageSource,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels,
    Point, RenderImage, Subscription, WeakEntity, Window, WindowBackgroundAppearance, canvas, div,
    fill, img, outline, point, px, rgb, size,
};
use image::RgbaImage;

use super::app_windows::{self, AppWindow};
use super::card;
use super::drawing::{Shape, Stroke, Tool};
use super::floating::{Floating, Piece, watch_only};
use super::flow::render_image;
use super::front_window;
use super::picture::{ARROW_HEAD, CORNER, INK, NUMBER, NUMBER_TEXT, PEN};
use super::screens;
use super::state::{Stage, Talk};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::editor::export::arrow_head;
use crate::app::ghostex_capture::grab;
use crate::app::ghostex_capture::placement::Screen;
use crate::app::ghostex_capture::platform::{self, LeftOut};

/// How long the desktop needs to take our own windows off the screen (Ghostex Capture's).
const SETTLE: Duration = Duration::from_millis(140);
/// The card is gone from the screen by then, also when the computer is too busy to say so.
const CARD_GOES: Duration = Duration::from_millis(500);
/// What was drawn fades away before the pictures of the screens go.
const INK_FADES: Duration = Duration::from_millis(140);
/// Over what the picture won't show.
const SHADE: f32 = 0.45;

pub(super) struct PenScreen {
    pub(super) screen: Screen,
    pub(super) shot: Arc<RgbaImage>,
    pub(super) render: Arc<RenderImage>,
    /// The windows on every screen when the picture was taken.
    pub(super) windows: Arc<Vec<AppWindow>>,
    window: Option<Floating<PenView>>,
}

/// A screen and its picture, in memory and as GPUI draws it, with the windows there were.
pub(super) struct Shot {
    screen: Screen,
    picture: RgbaImage,
    render: Arc<RenderImage>,
    windows: Arc<Vec<AppWindow>>,
}

/// The pictures of `screens`, taken as if the window `without` weren't there; none when the computer
/// doesn't allow it.
async fn pictures(
    screens: Vec<Screen>,
    scale: f32,
    without: Option<LeftOut>,
    executor: &BackgroundExecutor,
) -> Vec<(Screen, RgbaImage)> {
    if !grab::screen_access(false) {
        return Vec::new();
    }
    let shots = screens.into_iter().map(|screen| {
        executor.spawn(async move {
            let picture = grab::grab_area_without(screen.bounds, scale, without)?;
            Some((screen, picture))
        })
    });
    let shots = futures::future::join_all(shots).await;
    shots.into_iter().flatten().collect()
}

/// What takes its time once the pictures are there.
async fn drawable(
    pictures: Vec<(Screen, RgbaImage)>,
    windows: gpui::Task<Vec<AppWindow>>,
    executor: &BackgroundExecutor,
) -> Vec<Shot> {
    let shots = pictures.into_iter().map(|(screen, picture)| {
        executor.spawn(async move {
            let render = render_image(&picture);
            (screen, picture, render)
        })
    });
    let (windows, shots) = futures::join!(windows, futures::future::join_all(shots));
    let windows = Arc::new(windows);
    shots
        .into_iter()
        .map(|(screen, picture, render)| Shot {
            screen,
            picture,
            render,
            windows: windows.clone(),
        })
        .collect()
}

impl GhostexGpuiApp {
    /// The screens are covered by pictures of themselves to draw on.
    pub(crate) fn hey_ghostex_covers_screens(&self) -> bool {
        let talk = self.hey_ghostex.talk.as_ref();
        talk.is_some_and(|talk| talk.opening_pen || !talk.screens.is_empty())
    }

    /// Takes a picture of every screen and lays it over it.
    ///
    /// CDXC:HeyGhostex 2026-12-28 DECISION: User: "when I start click on the A or to select the arrow it like collapses and shows the card again like at the bottom of the screen. Let's please fix this too". So the card stays where and as it is whatever tool is chosen, and the pictures are taken without it while it shows. Linux can't leave a window out of a picture: there the card is gone for that moment, and back at once in its place, without moving.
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
        let card = self.hey_ghostex.card.native();
        let left_out = card.and_then(platform::leave_out_of_pictures);
        if left_out.is_some() {
            self.redraw_hey_ghostex(cx);
        } else {
            self.hide_hey_ghostex_card(cx);
        }
        let screens = screens::all(scale, cx);
        cx.spawn(async move |this, cx| {
            let began = Instant::now();
            while left_out.is_none()
                && began.elapsed() < CARD_GOES
                && this
                    .update(cx, |app, _| !app.hey_ghostex.card.unseen())
                    .unwrap_or(false)
            {
                let soon = cx.background_executor().timer(Duration::from_millis(10));
                soon.await;
            }
            // macOS is told with the picture itself, so nothing has to happen on the screen first.
            if !cfg!(target_os = "macos") || left_out.is_none() {
                cx.background_executor().timer(SETTLE).await;
            }
            let executor = cx.background_executor().clone();
            let places = screens.clone();
            let windows = executor.spawn(async move { app_windows::read(&places, scale) });
            let shots = pictures(screens, scale, left_out, &executor).await;
            match card {
                Some(card) if left_out.is_some() => platform::back_in_pictures(card),
                // At once: the rest takes as long again.
                _ => {
                    let _ = this.update(cx, |app, cx| app.unhide_hey_ghostex_card(cx));
                }
            }
            let shots = drawable(shots, windows, &executor).await;
            let _ = this.update(cx, |app, cx| app.open_hey_ghostex_screens(shots, cx));
        })
        .detach();
    }

    pub(super) fn open_hey_ghostex_screens(&mut self, shots: Vec<Shot>, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        // The cursor may have been chosen meanwhile.
        let wanted = std::mem::replace(&mut talk.opening_pen, false);
        if !wanted || !matches!(talk.stage, Stage::Talking) {
            return self.show_hey_ghostex_card(cx);
        }
        let places: Vec<Screen> = shots.iter().map(|shot| shot.screen.clone()).collect();
        if places.is_empty() {
            talk.no_pen = true;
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
        let card = self.hey_ghostex.card.native();
        let app = cx.weak_entity();
        let ink = self.hey_ghostex.ink.clone();
        cx.defer(move |cx| {
            for (index, screen) in places.into_iter().enumerate() {
                let (owner, ink) = (app.clone(), ink.clone());
                let window = Floating::open(
                    Piece::Picture,
                    screen.bounds,
                    card,
                    WindowBackgroundAppearance::Opaque,
                    cx,
                    move |window, cx| {
                        let keys = cx.focus_handle();
                        keys.focus(window, cx);
                        cx.new(|cx| PenView {
                            _observe: watch_only(ink, cx),
                            keys,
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
                // Over the pictures, in the place it had.
                app.hey_ghostex.card.raise();
                app.show_hey_ghostex_card(cx);
                app.hey_ghostex_tools_take_keys(cx);
            });
        });
    }

    /// While the user talks, the keys choose a tool.
    ///
    /// CDXC:HeyGhostex 2026-12-26 DECISION: User: "i want while im talking i just hit e for elipse l for line or a for arrow or c for select area (crop) like this so i can select what to capture while im drawing". So the card takes the keyboard after the name, once it is sure, and gives it back as soon as the talk is over.
    ///
    /// CDXC:HeyGhostex 2026-12-28 WHY: with the cursor chosen the user also types in the apps, and a letter meant for a text field must never be a tool. The keys are the tools' only while the card has the keyboard, and then no text field has it: a click into an app takes it there (`hey_ghostex_card_left`). Somebody who is typing when the name is heard keeps it.
    pub(super) fn hey_ghostex_tools_take_keys(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.types() {
            // Behind the windows that just opened.
            return self.give_hey_ghostex_keyboard(cx);
        }
        if !matches!(talk.stage, Stage::Talking) || talk.unchecked {
            return;
        }
        talk.draws = !talk.screens.is_empty();
        if !talk.draws && !self.hey_ghostex.card.keyboard && front_window::typing_now() {
            return;
        }
        self.hey_ghostex.card.keys_for_tools = !self.hey_ghostex.card.keyboard;
        self.give_hey_ghostex_keyboard(cx);
    }

    /// The user talks with the cursor chosen.
    pub(super) fn hey_ghostex_cursor(&self) -> bool {
        self.hey_ghostex.talk.as_ref().is_some_and(|talk| {
            matches!(talk.stage, Stage::Talking)
                && !talk.types()
                && !talk.opening_pen
                && talk.screens.is_empty()
        })
    }

    /// The user clicked into an app: what they type is that app's.
    pub(super) fn hey_ghostex_card_left(&mut self, cx: &mut Context<Self>) {
        let cursor = self.hey_ghostex_cursor();
        let card = &mut self.hey_ghostex.card;
        if cursor && card.keyboard {
            (card.keyboard, card.keys_for_tools) = (false, false);
            self.redraw_hey_ghostex(cx);
        }
    }

    pub(super) fn use_hey_ghostex_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.no_pen || !matches!(talk.stage, Stage::Talking) {
            return;
        }
        talk.tool = tool;
        talk.draws = true;
        let (types, opens) = (talk.types(), talk.screens.is_empty());
        if opens {
            self.hey_ghostex_pen(cx);
        }
        // Not only once the pictures are there: a field that keeps the keys until then says it was
        // clicked when the window gets the keyboard back, and what is meant for a tool is text.
        if types || !opens {
            self.give_hey_ghostex_keyboard(cx);
        }
        self.redraw_hey_ghostex_ink(cx);
    }

    /// The mouse works in the apps again.
    pub(super) fn hey_ghostex_mouse(&mut self, cx: &mut Context<Self>) {
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            (talk.draws, talk.opening_pen) = (false, false);
        }
        self.leave_hey_ghostex_screens(cx);
        // For the next letter, or the text.
        if self.hey_ghostex.card.keyboard || self.hey_ghostex.talk.as_ref().is_some_and(Talk::types)
        {
            self.give_hey_ghostex_keyboard(cx);
        }
    }

    /// Tab, while the user types: the keys go from the text to the tools, and back.
    pub(super) fn switch_hey_ghostex_keys(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut().filter(|talk| talk.types()) else {
            return;
        };
        if talk.draws {
            talk.draws = false;
            self.give_hey_ghostex_keyboard(cx);
        } else {
            let tool = talk.tool;
            self.use_hey_ghostex_tool(tool, cx);
        }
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
        talk.close_pictures();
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

    fn begin_hey_ghostex_stroke(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.stroke = Some(Stroke {
            screen: index,
            shape: Shape::new(talk.tool, at, at, false),
            began: Instant::now(),
        });
        if talk.types() {
            talk.draws = true;
        }
        if self.hey_ghostex.card.keyboard {
            // The press may have taken it.
            self.give_hey_ghostex_keyboard(cx);
        }
        self.redraw_hey_ghostex_ink(cx);
    }

    fn move_hey_ghostex_stroke(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        straight: bool,
        cx: &mut Context<Self>,
    ) {
        let talk = self.hey_ghostex.talk.as_mut();
        let stroke = talk.and_then(|talk| talk.stroke.as_mut());
        let Some(stroke) = stroke.filter(|stroke| stroke.screen == index) else {
            return;
        };
        let shape = Shape::new(stroke.shape.tool, stroke.shape.from, at, straight);
        if stroke.shape != shape {
            stroke.shape = shape;
            self.redraw_hey_ghostex_ink(cx);
        }
    }

    fn end_hey_ghostex_stroke(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex_ink(cx);
        let stroke = self
            .hey_ghostex
            .talk
            .as_mut()
            .and_then(|talk| talk.stroke.take());
        if let Some(stroke) = stroke {
            self.add_hey_ghostex_drawing(stroke, Instant::now(), cx);
        }
    }
}

/// The picture of a screen and what is drawn on it: the shapes, where each number goes, and the area
/// the picture shows.
#[derive(Clone)]
struct Seen {
    picture: Arc<RenderImage>,
    shapes: Vec<Shape>,
    numbers: Vec<(u32, Point<Pixels>)>,
    area: Option<Bounds<Pixels>>,
}

pub(super) struct PenView {
    app: WeakEntity<GhostexGpuiApp>,
    /// A press on it can take the keyboard from the card: the keys do the same here.
    keys: FocusHandle,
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

fn paint_shape(shape: &Shape, origin: Point<Pixels>, ink: Hsla, window: &mut Window) {
    let (from, to) = (shape.from + origin, shape.to + origin);
    let mut line = |to: Point<Pixels>| {
        let mut path = PathBuilder::stroke(px(PEN));
        path.move_to(from);
        path.line_to(to);
        if let Ok(path) = path.build() {
            window.paint_path(path, ink);
        }
    };
    match shape.tool {
        Tool::Arrow => {
            let flat = |at: Point<Pixels>| (f32::from(at.x), f32::from(at.y));
            let place = |at: (f32, f32)| point(px(at.0), px(at.1));
            let (head, end) = arrow_head(flat(from), flat(to), ARROW_HEAD);
            line(place(end));
            let mut path = PathBuilder::fill();
            path.move_to(place(head[0]));
            path.line_to(place(head[1]));
            path.line_to(place(head[2]));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
        }
        Tool::Line => line(to),
        Tool::Box => {
            let bounds = shape.bounds();
            let bounds = Bounds::new(bounds.origin + origin, bounds.size);
            window.paint_quad(
                outline(bounds.dilate(px(PEN / 2.0)), ink, BorderStyle::Solid)
                    .border_widths(px(PEN))
                    .corner_radii(px(CORNER)),
            );
        }
        // Its edge is what isn't shaded.
        Tool::Area => {}
    }
}

/// What was drawn. Everything but `area` is shaded.
fn ink(shapes: Vec<Shape>, area: Option<Bounds<Pixels>>, shown: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            if let Some(area) = area {
                let shade = gpui::black().opacity(SHADE * shown);
                let (wide, high) = (bounds.size.width, bounds.size.height);
                let zero = px(0.0);
                for (at, extent) in [
                    (point(zero, zero), size(wide, area.top())),
                    (point(zero, area.bottom()), size(wide, high - area.bottom())),
                    (point(zero, area.top()), size(area.left(), area.size.height)),
                    (
                        point(area.right(), area.top()),
                        size(wide - area.right(), area.size.height),
                    ),
                ] {
                    window.paint_quad(fill(Bounds::new(at + bounds.origin, extent), shade));
                }
                let edge = Bounds::new(area.origin + bounds.origin, area.size);
                let color = gpui::white().opacity(0.9 * shown);
                window.paint_quad(outline(edge.dilate(px(1.0)), color, BorderStyle::Solid));
            }
            let ink = Hsla::from(rgb(INK)).opacity(shown);
            for shape in &shapes {
                paint_shape(shape, bounds.origin, ink, window);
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
            .track_focus(&self.keys)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                cx.stop_propagation();
                this.with_app(cx, |app, cx| app.hey_ghostex_key(&event.keystroke, cx));
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let at = event.position;
                    this.with_app(cx, |app, cx| app.begin_hey_ghostex_stroke(index, at, cx));
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    let (at, straight) = (event.position, event.modifiers.shift);
                    this.with_app(cx, |app, cx| {
                        app.move_hey_ghostex_stroke(index, at, straight, cx)
                    });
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
            let open = |id: u32| {
                let mut pictures = talk.pictures.iter();
                pictures.any(|one| one.id == id && one.open && one.screen == index)
            };
            let marks: Vec<(u32, Shape)> = talk
                .pictures
                .iter()
                .filter(|picture| open(picture.id))
                .flat_map(|picture| talk.marks(picture.id))
                .collect();
            let mut shapes: Vec<Shape> = marks.iter().map(|(_, shape)| *shape).collect();
            let drawing = talk.stroke.as_ref().filter(|stroke| stroke.screen == index);
            shapes.extend(drawing.map(|stroke| stroke.shape));
            let area = drawing
                .map(|stroke| stroke.shape)
                .filter(|shape| shape.tool == Tool::Area && !shape.small());
            let mut pictures = talk.pictures.iter();
            let area = area.map(|shape| shape.bounds()).or_else(|| {
                let picture = pictures.find(|picture| open(picture.id))?;
                picture.area
            });
            let numbers = marks.into_iter().map(|(number, shape)| {
                let half = px(NUMBER / 2.0);
                let corner = shape.number_at() - point(half, half);
                (number, point(corner.x.max(px(2.0)), corner.y.max(px(2.0))))
            });
            self.seen = Some(Seen {
                picture: entry.render.clone(),
                shapes,
                numbers: numbers.collect(),
                area,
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
            .child(ink(seen.shapes, seen.area, shown))
            .children(seen.numbers.into_iter().map(|(number, corner)| {
                card::badge(&number.to_string(), NUMBER, NUMBER_TEXT)
                    .absolute()
                    .left(corner.x)
                    .top(corner.y)
                    .opacity(shown)
            }))
    }
}
