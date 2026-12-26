//! What the user draws while the pen is up, and the pictures it becomes.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User, after trying a playground: tools "On a strip above the card", "All you draw is one picture, until X", X "Keeps the picture and cleans the screen", "The window, and windows of the same app over it", and "let's please make it default to arrow by default not drawing. also i think drwawing would be rare one so take it out for now, also no need for circle, r is enough". So there is an arrow, a line, a box and an area, no free pen and no circle. The keys are CleanShot's, which the user "really" loves. Supersedes the pen that circled things, one picture each (2026-12-24).

use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::words;
use gpui::{Bounds, Context, Pixels, Point, RenderImage, point, px};
use image::RgbaImage;

use super::app_windows::{self, AppWindow};
use super::card;
use super::flow::render_image;
use super::picture;
use super::said::Said;
use super::state::Talk;
use crate::GhostexGpuiApp;

/// A press that hardly moved is a click, not something drawn.
const LEAST: f32 = 16.0;
const MOST_PICTURES: usize = 12;
const MOST_MARKS: usize = 40;
/// Around something drawn outside the area that was picked.
const BESIDE: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Arrow,
    Line,
    Box,
    /// What the picture shows: dragged, or a click on a window.
    Area,
}

impl Tool {
    pub(super) const ALL: [Self; 4] = [Self::Arrow, Self::Line, Self::Box, Self::Area];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Arrow => "a",
            Self::Line => "l",
            Self::Box => "r",
            Self::Area => "c",
        }
    }

    pub(super) fn of_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.key() == key)
    }
}

/// In points from the corner of its screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    pub(super) tool: Tool,
    pub(super) from: Point<Pixels>,
    pub(super) to: Point<Pixels>,
}

impl Shape {
    /// `straight`: Shift is held, for lines in steps of 45 degrees and true squares.
    pub(super) fn new(tool: Tool, from: Point<Pixels>, to: Point<Pixels>, straight: bool) -> Self {
        let to = if straight {
            straightened(tool, from, to)
        } else {
            to
        };
        Self { tool, from, to }
    }

    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        let (from, to) = (self.from, self.to);
        Bounds::from_corners(
            point(from.x.min(to.x), from.y.min(to.y)),
            point(from.x.max(to.x), from.y.max(to.y)),
        )
    }

    /// Hardly more than a click.
    pub(super) fn small(&self) -> bool {
        let size = self.bounds().size;
        f32::from(size.width + size.height) < LEAST
    }

    /// What it is about: an arrow means what its tip is on.
    fn target(&self) -> Point<Pixels> {
        match self.tool {
            Tool::Arrow => self.to,
            _ => self.bounds().center(),
        }
    }

    /// The middle of its number: at the end the arrow comes from, or the corner of a box.
    pub(super) fn number_at(&self) -> Point<Pixels> {
        if matches!(self.tool, Tool::Box | Tool::Area) {
            return self.bounds().origin;
        }
        let (x, y) = (
            f32::from(self.from.x - self.to.x),
            f32::from(self.from.y - self.to.y),
        );
        let long = x.hypot(y).max(1.0);
        self.from + point(px(x / long * 8.0), px(y / long * 8.0))
    }

    /// Points along it.
    pub(super) fn outline(&self) -> Vec<Point<Pixels>> {
        const STEPS: u32 = 24;
        let along = |from: Point<Pixels>, to: Point<Pixels>| {
            (0..=STEPS).map(move |step| {
                let share = step as f32 / STEPS as f32;
                point(
                    from.x + (to.x - from.x) * share,
                    from.y + (to.y - from.y) * share,
                )
            })
        };
        match self.tool {
            Tool::Arrow | Tool::Line => along(self.from, self.to).collect(),
            Tool::Box | Tool::Area => {
                let (one, other) = (point(self.to.x, self.from.y), point(self.from.x, self.to.y));
                along(self.from, one)
                    .chain(along(one, self.to))
                    .chain(along(self.to, other))
                    .chain(along(other, self.from))
                    .collect()
            }
        }
    }
}

fn straightened(tool: Tool, from: Point<Pixels>, to: Point<Pixels>) -> Point<Pixels> {
    let (x, y) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
    match tool {
        Tool::Arrow | Tool::Line => {
            let step = std::f32::consts::FRAC_PI_4;
            let angle = (y.atan2(x) / step).round() * step;
            let long = x.hypot(y);
            from + point(px(long * angle.cos()), px(long * angle.sin()))
        }
        Tool::Box | Tool::Area => {
            let side = x.abs().max(y.abs());
            from + point(px(side.copysign(x)), px(side.copysign(y)))
        }
    }
}

/// Being drawn.
pub(super) struct Stroke {
    pub(super) screen: usize,
    pub(super) shape: Shape,
    pub(super) began: Instant,
}

/// Something that was drawn: a number, and where in the sentence that was.
pub(super) struct Drawing {
    pub(super) id: u32,
    /// The one the user sees. An area has none (0).
    pub(super) number: u32,
    /// `Picture::id`.
    pub(super) picture: u32,
    pub(super) shape: Shape,
    /// Its number was put into the text that is typed, so that says where it belongs.
    pub(super) typed: bool,
    /// How many words had been said when it was drawn: a guess until `said` tells.
    pub(super) after: usize,
    /// Where in the recording that was: halfway through drawing it, which is when it is spoken of.
    pub(super) at: Duration,
    pub(super) said: Said,
    pub(super) drawn: Instant,
    /// The app and the window it is about, "Chrome — Ghostex website".
    pub(super) window: String,
}

/// A part of one screen with what was drawn on it.
pub(super) struct Picture {
    pub(super) id: u32,
    pub(super) screen: usize,
    /// It is on the screen, and what is drawn next goes on it. X ends that, and so does the mouse.
    pub(super) open: bool,
    /// What the user picked to show, in points from the screen's corner.
    pub(super) area: Option<Bounds<Pixels>>,
    /// The part it shows, in the same points.
    part: Bounds<Pixels>,
    /// The screen it is of, in GPUI's global space, and the windows there were.
    place: Bounds<Pixels>,
    windows: Arc<Vec<AppWindow>>,
    /// The screen, or only `shot_of` of it once nothing more is drawn.
    shot: Arc<RgbaImage>,
    shot_of: Bounds<Pixels>,
    pub(super) preview: Arc<RenderImage>,
}

/// Enough of a picture to make it later, off the main thread.
pub(super) struct Unmade {
    shot: Arc<RgbaImage>,
    shot_of: Bounds<Pixels>,
    part: Bounds<Pixels>,
    marks: Vec<(u32, Shape)>,
}

impl Unmade {
    pub(super) fn make(self) -> RgbaImage {
        picture::cut(&self.shot, self.shot_of, self.part, &self.marks)
    }
}

impl Picture {
    /// What to show for `marks`: the area, or the windows they are about.
    fn shows(&self, marks: &[(u32, Shape)]) -> Bounds<Pixels> {
        let origin = self.place.origin;
        let on_screen = |bounds: Bounds<Pixels>| Bounds::new(bounds.origin + origin, bounds.size);
        let whole = Bounds::new(Point::default(), self.place.size);
        let part = if let Some(area) = self.area {
            // Something that points beside it would be missing.
            marks
                .iter()
                .filter(|(_, shape)| !area.contains(&shape.target()))
                .fold(area, |all, (_, shape)| {
                    all.union(&shape.bounds().dilate(px(BESIDE)))
                })
        } else {
            marks
                .iter()
                .map(|(_, shape)| {
                    let about = shape.target() + origin;
                    let part = app_windows::part(
                        &self.windows,
                        on_screen(shape.bounds()),
                        about,
                        self.place,
                    );
                    Bounds::new(part.origin - origin, part.size)
                })
                .reduce(|all, one| all.union(&one))
                .unwrap_or(whole)
        };
        part.intersect(&whole)
    }

    fn unmade(&self, marks: Vec<(u32, Shape)>) -> Unmade {
        Unmade {
            shot: self.shot.clone(),
            shot_of: self.shot_of,
            part: self.part,
            marks,
        }
    }

    /// Nothing more is drawn on it: the rest of its screen isn't needed.
    fn close(&mut self) {
        if std::mem::replace(&mut self.open, false) {
            self.shot = Arc::new(picture::cut(&self.shot, self.shot_of, self.part, &[]));
            self.shot_of = self.part;
        }
    }
}

impl Talk {
    /// The numbered drawings on a picture.
    pub(super) fn marks(&self, picture: u32) -> Vec<(u32, Shape)> {
        self.drawings
            .iter()
            .filter(|drawing| drawing.picture == picture && drawing.shape.tool != Tool::Area)
            .map(|drawing| (drawing.number, drawing.shape))
            .collect()
    }

    pub(super) fn mark_numbers(&self, picture: u32) -> Vec<u32> {
        let marks = self.marks(picture);
        marks.into_iter().map(|(number, _)| number).collect()
    }

    pub(super) fn unmade_pictures(&self) -> Vec<Unmade> {
        self.pictures
            .iter()
            .map(|picture| picture.unmade(self.marks(picture.id)))
            .collect()
    }

    /// There is something on the screens that X would clear.
    pub(super) fn has_open_picture(&self) -> bool {
        self.pictures.iter().any(|picture| picture.open)
    }

    pub(super) fn close_pictures(&mut self) {
        self.pictures.iter_mut().for_each(Picture::close);
    }

    /// Where each drawing goes in the words, but for those that are in the typed text already.
    /// `after` tells how many words were said before it.
    pub(super) fn pieces(&self, after: impl Fn(&Drawing) -> usize) -> Vec<(String, usize)> {
        self.drawings
            .iter()
            .filter(|drawing| !drawing.typed)
            .filter_map(|drawing| {
                let piece = if drawing.shape.tool == Tool::Area {
                    let of = |picture: &Picture| picture.id == drawing.picture;
                    words::area_piece(self.pictures.iter().position(of)?)
                } else {
                    words::mark_piece(drawing.number)
                };
                Some((piece, after(drawing)))
            })
            .collect()
    }

    /// Makes the small picture on the card anew.
    fn remake(&mut self, picture: u32, scale: f32) {
        let marks = self.marks(picture);
        let Some(picture) = self.pictures.iter_mut().find(|one| one.id == picture) else {
            return;
        };
        picture.part = picture.shows(&marks);
        let small = picture::small(
            &picture.shot,
            picture.shot_of,
            picture.part,
            &marks,
            card::PREVIEW,
            scale,
        );
        picture.preview = render_image(&small);
    }

    /// Drops `drawing`, and its number in what is typed.
    fn drop_drawing(&mut self, id: u32) {
        let Some(at) = self.drawings.iter().position(|drawing| drawing.id == id) else {
            return;
        };
        let drawing = self.drawings.remove(at);
        if drawing.typed {
            let piece = words::mark_piece(drawing.number);
            self.words = words::without_piece(&self.words, &piece);
            // While the user talks the words are made from this.
            if let Some(typed) = &mut self.typed {
                *typed = words::without_piece(typed, &piece);
            }
        }
    }
}

impl GhostexGpuiApp {
    /// A new line, box or area, which goes on the picture that is open on its screen.
    pub(super) fn add_hey_ghostex_drawing(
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
        let Stroke {
            screen,
            mut shape,
            began,
        } = stroke;
        let Some(entry) = talk.screens.get(screen) else {
            return;
        };
        let place = entry.screen.bounds;
        let area = shape.tool == Tool::Area;
        if area && shape.small() {
            // A click takes the window it is on.
            let at = shape.from + place.origin;
            let window = Bounds::new(at, Default::default());
            let part = app_windows::part(&entry.windows, window, at, place);
            shape.from = part.origin - place.origin;
            shape.to = part.bottom_right() - place.origin;
        } else if shape.small() {
            return;
        }
        if !area && talk.drawings.iter().filter(|one| one.number > 0).count() >= MOST_MARKS {
            return;
        }
        let whole = Bounds::new(Point::default(), place.size);
        let window = app_windows::at(&entry.windows, shape.target() + place.origin);
        let window = window.map(|window| window.name.clone()).unwrap_or_default();
        let open = talk
            .pictures
            .iter()
            .position(|picture| picture.open && picture.screen == screen);
        let index = match open {
            Some(index) => index,
            None if talk.pictures.len() >= MOST_PICTURES => return,
            None => {
                talk.pictures.push(Picture {
                    id: talk.next_id,
                    screen,
                    open: true,
                    area: None,
                    part: whole,
                    place,
                    windows: entry.windows.clone(),
                    shot: entry.shot.clone(),
                    shot_of: whole,
                    preview: entry.render.clone(),
                });
                talk.next_id += 1;
                talk.pictures.len() - 1
            }
        };
        let picture = talk.pictures[index].id;
        if area {
            talk.pictures[index].area = Some(shape.bounds().intersect(&whole));
            // Another one takes its place.
            let old = |one: &Drawing| one.picture == picture && one.shape.tool == Tool::Area;
            if let Some(old) = talk.drawings.iter().find(|one| old(one)).map(|one| one.id) {
                talk.drop_drawing(old);
            }
            // It is there to be drawn in.
            talk.tool = Tool::Arrow;
        }
        let last = talk.drawings.iter().map(|drawing| drawing.number).max();
        let number = if area { 0 } else { last.unwrap_or(0) + 1 };
        let halfway = began + ended.saturating_duration_since(began) / 2;
        let typed = talk.types();
        talk.drawings.push(Drawing {
            id: talk.next_id,
            number,
            picture,
            shape,
            typed: typed && !area,
            after: words::count(&talk.words),
            at: halfway.saturating_duration_since(talk.sound_began),
            said: Said::Waiting,
            drawn: ended,
            window,
        });
        talk.next_id += 1;
        talk.remake(picture, scale);
        if typed && !area {
            self.type_hey_ghostex_piece(words::mark_piece(number), cx);
        }
        self.redraw_hey_ghostex(cx);
        self.redraw_hey_ghostex_ink(cx);
    }

    /// X: the screen is clean again, and what is drawn next is another picture.
    pub(super) fn next_hey_ghostex_picture(&mut self, cx: &mut Context<Self>) {
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.close_pictures();
        }
        self.redraw_hey_ghostex_ink(cx);
        self.redraw_hey_ghostex(cx);
    }

    /// Takes back what was drawn last on a picture that is still open.
    pub(super) fn undo_hey_ghostex_drawing(&mut self, cx: &mut Context<Self>) {
        let scale = self.hey_ghostex_scale();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let open = |id: u32| {
            let mut pictures = talk.pictures.iter();
            pictures.any(|picture| picture.id == id && picture.open)
        };
        let last = talk.drawings.iter().rev().find(|one| open(one.picture));
        let Some((id, picture, tool)) = last.map(|one| (one.id, one.picture, one.shape.tool))
        else {
            return;
        };
        talk.drop_drawing(id);
        if tool == Tool::Area
            && let Some(picture) = talk.pictures.iter_mut().find(|one| one.id == picture)
        {
            picture.area = None;
        }
        if talk.drawings.iter().any(|one| one.picture == picture) {
            talk.remake(picture, scale);
        } else {
            talk.pictures.retain(|one| one.id != picture);
        }
        self.redraw_hey_ghostex_ink(cx);
        self.redraw_hey_ghostex(cx);
    }

    /// The × on a small picture.
    pub(super) fn remove_hey_ghostex_picture(&mut self, picture: u32, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let on_it: Vec<u32> = talk
            .drawings
            .iter()
            .filter(|drawing| drawing.picture == picture)
            .map(|drawing| drawing.id)
            .collect();
        on_it.into_iter().for_each(|id| talk.drop_drawing(id));
        talk.pictures.retain(|one| one.id != picture);
        self.redraw_hey_ghostex_ink(cx);
        self.redraw_hey_ghostex(cx);
    }
}
