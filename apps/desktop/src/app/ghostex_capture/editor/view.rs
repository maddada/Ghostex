//! The screenshot editor window: a toolbar over the picture, with crop, arrow, text and rectangle
//! tools and a pointer that moves and resizes what was drawn.
//!
//! CDXC:GhostexCapture 2026-09-30 DECISION:
//! User: a very simple editor after capturing: crop with C, arrow with A, text with T, rectangle
//! with R, back to the pointer with V (the pointer moves and resizes arrows and text); Cmd+C copies
//! the picture instead of adding it; the editor is its own window and Enter hands the picture to
//! the floating prompt box (layout B of the mockups).

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, FocusHandle, ImageSource, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, ScrollDelta,
    ScrollEvent, SharedString, WeakEntity, Window, canvas, div, img, point, px, rgb, rgba, size,
};
use image::RgbaImage;

use gpui_component::input::{InputEvent, Textarea, TextareaState};

use super::export::arrow_head;
use super::model::*;
use crate::GhostexGpuiApp;

pub(crate) const TOOLBAR_HEIGHT: f32 = 46.0;
/// Room around the picture, so its sides and the dots on its corners stay easy to reach.
const CANVAS_PAD: f32 = 56.0;
/// The box behind a label with a background (RGBA), drawn the same in the export.
pub(crate) const TEXT_BACKGROUND: u32 = 0x000000b8;
/// How near (in points) a press must be to grab a handle or a mark.
const GRAB_SLOP: f32 = 8.0;
/// How near (in points) a press must be to grab one of the dots on the picture's corners.
const CORNER_DOT_REACH: f32 = 12.0;
/// How far (in points) a corner's dot stays from the window's edge when the picture is zoomed in or
/// moved past it.
const DOT_ROOM: f32 = 10.0;
/// How far (in points) the pointer moves before a pressed handle follows it.
const DRAG_START: f32 = 3.0;

fn to_render_image(image: &RgbaImage) -> Arc<RenderImage> {
    let mut bgra = image.clone();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]))
}

/// Where the picture is drawn in the window, and how many points one picture pixel takes.
#[derive(Clone, Copy, Debug)]
struct Layout {
    origin: Point<Pixels>,
    scale: f32,
    viewport: gpui::Size<Pixels>,
}

impl Layout {
    fn to_window(&self, p: P) -> Point<Pixels> {
        point(
            self.origin.x + px(p.x * self.scale),
            self.origin.y + px(p.y * self.scale),
        )
    }

    /// `area` in window points.
    fn area_in_window(&self, area: &Area) -> Area {
        let a = self.to_window(P::new(area.left, area.top));
        let b = self.to_window(P::new(area.right, area.bottom));
        Area::from_points(window_p(a), window_p(b))
    }

    /// Where the corner dots of the picture or a crop box go, in window points: on its corners, or
    /// at the edge of the visible part while a corner is out of sight.
    fn dots_area(&self, area: &Area) -> Area {
        let real = self.area_in_window(area);
        let (left, top) = (DOT_ROOM, TOOLBAR_HEIGHT + DOT_ROOM);
        let right = (f32::from(self.viewport.width) - DOT_ROOM).max(left);
        let bottom = (f32::from(self.viewport.height) - DOT_ROOM).max(top);
        if real.right < left || real.left > right || real.bottom < top || real.top > bottom {
            return real;
        }
        Area {
            left: real.left.clamp(left, right),
            top: real.top.clamp(top, bottom),
            right: real.right.clamp(left, right),
            bottom: real.bottom.clamp(top, bottom),
        }
    }

    fn to_picture(&self, position: Point<Pixels>) -> P {
        P::new(
            f32::from(position.x - self.origin.x) / self.scale,
            f32::from(position.y - self.origin.y) / self.scale,
        )
    }
}

fn window_p(position: Point<Pixels>) -> P {
    P::new(f32::from(position.x), f32::from(position.y))
}

/// A resize handle under the pointer, and what it resizes.
#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Crop(Handle),
    Picture(Handle),
    Rect(usize, Handle),
}

impl Grab {
    fn handle(self) -> Handle {
        match self {
            Grab::Crop(handle) | Grab::Picture(handle) | Grab::Rect(_, handle) => handle,
        }
    }
}

pub(crate) struct EditorView {
    app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,
    pub(crate) doc: EditorDoc,
    shown: Option<(Arc<RgbaImage>, Arc<RenderImage>)>,
    layout: Layout,
    /// The text field of the label being edited: a real field, so the caret, selection, copy and
    /// paste work as in any text box.
    text_field: Option<TextField>,
    view: ViewState,
    /// Where the pointer was last seen, and the handle under it, for its resize cursor.
    pointer: Option<Point<Pixels>>,
    hovered: Option<Grab>,
    /// Where the button went down, until the pointer has moved far enough to drag a handle.
    pressed_at: Option<Point<Pixels>>,
    /// The commit button's words ("Add to prompt", or the chat box's "Save").
    commit: &'static str,
}

/// Zoom and pan over the picture.
///
/// CDXC:GhostexCapture 2026-09-30 DECISION:
/// User: zoom in and out by scrolling with the mouse or pinching on the trackpad, and pan by
/// holding Space and dragging or with two fingers on the trackpad.
#[derive(Default)]
struct ViewState {
    /// A multiple of the size that fits the window; 1 is fitted.
    zoom: f32,
    pan: Point<Pixels>,
    space_held: bool,
    /// A Space-drag in progress: where the pointer and the pan started.
    panning: Option<(Point<Pixels>, Point<Pixels>)>,
}

const MIN_ZOOM: f32 = 0.2;
const MAX_ZOOM: f32 = 16.0;

struct TextField {
    index: usize,
    input: gpui::Entity<TextareaState>,
    _subscription: gpui::Subscription,
}

impl EditorView {
    /// `reopened`: a picture from the prompt box edited again, which starts on the Pointer with
    /// its corner dots instead of a new crop.
    pub(crate) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        source: EditSource,
        reopened: bool,
        commit: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut doc = EditorDoc::new(source.image, source.px_per_pt);
        doc.opened_marks = source.marks.clone();
        doc.marks = source.marks;
        if reopened {
            doc.tool = Tool::Pointer;
        }
        Self {
            app,
            focus: cx.focus_handle(),
            doc,
            shown: None,
            text_field: None,
            pointer: None,
            hovered: None,
            pressed_at: None,
            commit,
            view: ViewState {
                zoom: 1.0,
                ..Default::default()
            },
            layout: Layout {
                origin: point(px(0.0), px(0.0)),
                scale: 1.0,
                viewport: gpui::size(px(0.0), px(0.0)),
            },
        }
    }

    fn with_app(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>),
    ) {
        if let Some(app) = self.app.upgrade() {
            app.update(cx, f);
        }
    }

    fn render_image(&mut self) -> Arc<RenderImage> {
        match &self.shown {
            Some((image, render)) if Arc::ptr_eq(image, &self.doc.image) => render.clone(),
            _ => {
                let render = to_render_image(&self.doc.image);
                self.shown = Some((self.doc.image.clone(), render.clone()));
                render
            }
        }
    }

    fn compute_layout(&mut self, viewport: gpui::Size<Pixels>) {
        let (width, height) = self.doc.size();
        let available_width = (f32::from(viewport.width) - CANVAS_PAD * 2.0).max(40.0);
        let available_height =
            (f32::from(viewport.height) - TOOLBAR_HEIGHT - CANVAS_PAD * 2.0).max(40.0);
        // Never larger than the screen showed it.
        let natural = 1.0 / self.doc.metrics.px_per_pt;
        let scale = (available_width / width)
            .min(available_height / height)
            .min(natural)
            * self.view.zoom;
        let shown = (width * scale, height * scale);
        self.layout = Layout {
            origin: point(
                px((f32::from(viewport.width) - shown.0) / 2.0),
                px(TOOLBAR_HEIGHT + (f32::from(viewport.height) - TOOLBAR_HEIGHT - shown.1) / 2.0),
            ) + self.view.pan,
            scale,
            viewport,
        };
    }

    /// Zooms by `factor`, keeping the picture point under `anchor` (window space) where it is.
    fn zoom_at(&mut self, anchor: Point<Pixels>, factor: f32, cx: &mut Context<Self>) {
        let zoom = (self.view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if zoom == self.view.zoom {
            return;
        }
        let under = self.layout.to_picture(anchor);
        self.view.zoom = zoom;
        self.compute_layout(self.layout.viewport);
        let moved = self.layout.to_window(under);
        self.view.pan += anchor - moved;
        self.compute_layout(self.layout.viewport);
        cx.notify();
    }

    fn reset_view(&mut self, cx: &mut Context<Self>) {
        self.view.zoom = 1.0;
        self.view.pan = point(px(0.0), px(0.0));
        cx.notify();
    }

    fn scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        match event.delta {
            // A mouse wheel zooms.
            ScrollDelta::Lines(lines) => {
                self.zoom_at(event.position, 1.12_f32.powf(lines.y), cx);
            }
            // Two fingers on a trackpad pan; with Cmd/Ctrl held they zoom, as in browsers.
            ScrollDelta::Pixels(delta) => {
                if event.modifiers.platform || event.modifiers.control {
                    self.zoom_at(event.position, (f32::from(delta.y) / 200.0).exp(), cx);
                } else {
                    self.view.pan += delta;
                    cx.notify();
                }
            }
        }
    }

    /// Where a press may land: inside the picture.
    fn clamp_point(&self, raw: P) -> P {
        let (width, height) = self.doc.size();
        P::new(raw.x.clamp(0.0, width), raw.y.clamp(0.0, height))
    }

    /// The resize handle under `position` (window space), if any.
    fn grab_at(&self, position: Point<Pixels>) -> Option<Grab> {
        let at = window_p(position);
        if at.y < TOOLBAR_HEIGHT {
            return None;
        }
        match self.doc.tool {
            Tool::Crop => {
                let crop = self.doc.crop?;
                corner_at(&self.layout.dots_area(&crop), at, GRAB_SLOP)
                    .or_else(|| side_at(&self.layout.area_in_window(&crop), at, GRAB_SLOP))
                    .map(Grab::Crop)
            }
            Tool::Pointer => {
                let p = self.clamp_point(self.layout.to_picture(position));
                let selected = self.doc.selected;
                match selected.and_then(|index| self.doc.marks.get(index)) {
                    Some(Mark::Rect { area, .. }) => {
                        let area = self.layout.area_in_window(area);
                        if let Some(handle) = corner_at(&area, at, GRAB_SLOP)
                            .or_else(|| side_middle_at(&area, at, GRAB_SLOP))
                        {
                            return selected.map(|index| Grab::Rect(index, handle));
                        }
                    }
                    Some(Mark::Arrow { from, to, .. })
                        if self.near(*from, p) || self.near(*to, p) =>
                    {
                        return None;
                    }
                    _ => {}
                }
                let full = self.doc.full();
                if let Some(corner) = corner_at(&self.layout.dots_area(&full), at, CORNER_DOT_REACH)
                {
                    return Some(Grab::Picture(corner));
                }
                // A mark on the picture's side is picked before the side itself.
                if hit_mark(&self.doc.marks, self.doc.metrics, p, self.slop()).is_some() {
                    return None;
                }
                side_at(&self.layout.area_in_window(&full), at, GRAB_SLOP).map(Grab::Picture)
            }
            _ => None,
        }
    }

    /// From a press at `position` to the handle it grabbed, in picture pixels. `shown` is the box
    /// in window points as its handles are drawn.
    fn grab_offset(&self, position: Point<Pixels>, shown: &Area, handle: Handle) -> P {
        let spot = handle_point(shown, handle);
        let at = window_p(position);
        P::new(
            (spot.x - at.x) / self.layout.scale,
            (spot.y - at.y) / self.layout.scale,
        )
    }

    /// The box whose handles `grab_offset` measures to: a side is where it really is, a corner
    /// where its dot is.
    fn shown_for(&self, area: &Area, handle: Handle) -> Area {
        if handle.x != 0 && handle.y != 0 {
            self.layout.dots_area(area)
        } else {
            self.layout.area_in_window(area)
        }
    }

    /// The resize pointer to show: the dragged handle's, or the hovered one's.
    fn resize_handle(&self) -> Option<Handle> {
        match &self.doc.drag {
            Some(
                Drag::CropHandle { handle, .. }
                | Drag::EdgeCrop { handle, .. }
                | Drag::RectHandle { handle, .. },
            ) => Some(*handle),
            Some(_) => None,
            None => self.hovered.map(Grab::handle),
        }
    }

    fn near(&self, a: P, b: P) -> bool {
        let slop = self.slop();
        (a.x - b.x).abs() <= slop && (a.y - b.y).abs() <= slop
    }

    fn slop(&self) -> f32 {
        GRAB_SLOP / self.layout.scale
    }

    fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.doc.finish_text();
        if tool != Tool::Crop {
            self.doc.crop = None;
        }
        if tool != Tool::Pointer {
            self.doc.selected = None;
        }
        self.doc.tool = tool;
        cx.notify();
    }

    /// Opens or closes the text field to match the label being edited.
    fn sync_text_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.doc.editing_text;
        if self.text_field.as_ref().map(|field| field.index) == editing {
            return;
        }
        if self.text_field.take().is_some() {
            self.focus.focus(window, cx);
        }
        let Some(index) = editing else {
            return;
        };
        let Some(Mark::Text { text, .. }) = self.doc.marks.get(index) else {
            return;
        };
        let value = text.clone();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .auto_grow(1, 12)
                .default_value(value)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value().to_string();
                    if let Some(Mark::Text { text, .. }) = this.doc.marks.get_mut(index) {
                        *text = value;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } => this.finish_text_edit(cx),
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.text_field = Some(TextField {
            index,
            input,
            _subscription: subscription,
        });
    }

    fn finish_text_edit(&mut self, cx: &mut Context<Self>) {
        self.doc.finish_text();
        cx.notify();
    }

    /// CDXC:GhostexCapture 2026-09-30 DECISION:
    /// User: "allow adding a bg behind the text pls with a button": the button turns a dark box
    /// behind the selected label on or off, and new labels follow it.
    fn toggle_text_background(&mut self, cx: &mut Context<Self>) {
        let target = self
            .doc
            .selected
            .and_then(|index| match self.doc.marks.get(index) {
                Some(Mark::Text { background, .. }) => Some((index, !*background)),
                _ => None,
            });
        match target {
            Some((index, on)) => {
                self.doc.checkpoint();
                if let Some(Mark::Text { background, .. }) = self.doc.marks.get_mut(index) {
                    *background = on;
                }
                self.doc.text_background = on;
            }
            None => self.doc.text_background = !self.doc.text_background,
        }
        cx.notify();
    }

    fn set_color(&mut self, color: u32, cx: &mut Context<Self>) {
        self.doc.color = color;
        if let Some(index) = self.doc.selected
            && let Some(mark) = self.doc.marks.get_mut(index)
        {
            match mark {
                Mark::Arrow { color: c, .. }
                | Mark::Rect { color: c, .. }
                | Mark::Text { color: c, .. } => *c = color,
            }
        }
        cx.notify();
    }

    /// The picture as it will be sent: cropped, with the marks drawn in.
    fn finished(&mut self) -> (RgbaImage, bool) {
        self.doc.finish_text();
        let edited = self.doc.marks != self.doc.opened_marks || !self.doc.undo.is_empty();
        (super::export::flatten(&self.doc), edited)
    }

    /// The finished picture and what it is made of, for handing to the prompt from outside the
    /// editor.
    pub(crate) fn take_result(&mut self) -> (RgbaImage, bool, EditSource) {
        let (image, edited) = self.finished();
        (image, edited, self.edit_source())
    }

    fn edit_source(&self) -> EditSource {
        EditSource {
            image: self.doc.image.clone(),
            marks: self.doc.marks.clone(),
            px_per_pt: self.doc.metrics.px_per_pt,
        }
    }

    fn add_to_prompt(&mut self, cx: &mut Context<Self>) {
        let (image, edited, source) = self.take_result();
        self.with_app(cx, move |app, cx| {
            app.ghostex_capture_editor_done(image, edited, source, cx)
        });
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (image, edited) = self.finished();
        self.with_app(cx, move |app, cx| {
            app.ghostex_capture_editor_copy(image, edited, cx)
        });
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.with_app(cx, |app, cx| app.close_ghostex_capture_editor(cx));
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = if cfg!(target_os = "macos") {
            keystroke.modifiers.platform
        } else {
            keystroke.modifiers.control
        };
        let key = keystroke.key.as_str();
        if self.doc.editing_text.is_some() {
            // The text field owns the keys while a label is edited; Esc ends the edit.
            if key == "escape" {
                self.finish_text_edit(cx);
                cx.stop_propagation();
            }
            return;
        }
        if key == "space" {
            self.view.space_held = true;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if command {
            match key {
                "0" => self.reset_view(cx),
                "c" => self.copy(cx),
                "z" => {
                    self.doc.undo();
                    cx.notify();
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        match key {
            "v" => self.set_tool(Tool::Pointer, cx),
            "c" => self.set_tool(Tool::Crop, cx),
            "a" => self.set_tool(Tool::Arrow, cx),
            "t" => self.set_tool(Tool::Text, cx),
            "r" => self.set_tool(Tool::Rect, cx),
            "backspace" | "delete" => {
                if let Some(index) = self.doc.selected.take() {
                    self.doc.checkpoint();
                    self.doc.marks.remove(index);
                    cx.notify();
                }
            }
            "enter" => {
                if self.doc.tool == Tool::Crop {
                    self.doc.apply_crop();
                    self.set_tool(Tool::Pointer, cx);
                } else {
                    self.add_to_prompt(cx);
                }
            }
            "escape" => {
                if self.doc.crop.take().is_some() || self.doc.selected.take().is_some() {
                    cx.notify();
                } else {
                    self.discard(cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn mouse_down(&mut self, position: Point<Pixels>, click_count: usize, cx: &mut Context<Self>) {
        if f32::from(position.y) < TOOLBAR_HEIGHT {
            return;
        }
        if self.view.space_held {
            self.view.panning = Some((position, self.view.pan));
            cx.notify();
            return;
        }
        let p = self.layout.to_picture(position);
        let p = self.clamp_point(p);
        let slop = self.slop();
        self.pressed_at = Some(position);
        match self.doc.tool {
            Tool::Crop => {
                if let Some(crop) = self.doc.crop {
                    if let Some(Grab::Crop(handle)) = self.grab_at(position) {
                        let shown = self.shown_for(&crop, handle);
                        self.doc.drag = Some(Drag::CropHandle {
                            handle,
                            offset: self.grab_offset(position, &shown, handle),
                            start: crop,
                        });
                    } else if crop.contains(p) {
                        self.doc.drag = Some(Drag::CropMove {
                            from: p,
                            start: crop,
                        });
                    } else {
                        self.doc.crop = Some(Area::from_points(p, p));
                        self.doc.drag = Some(Drag::CropNew { from: p });
                    }
                } else {
                    self.doc.crop = Some(Area::from_points(p, p));
                    self.doc.drag = Some(Drag::CropNew { from: p });
                }
            }
            Tool::Arrow | Tool::Rect => {
                self.doc.checkpoint();
                let color = self.doc.color;
                self.doc.marks.push(match self.doc.tool {
                    Tool::Arrow => Mark::Arrow {
                        from: p,
                        to: p,
                        color,
                    },
                    _ => Mark::Rect {
                        area: Area::from_points(p, p),
                        color,
                    },
                });
                let index = self.doc.marks.len() - 1;
                self.doc.selected = Some(index);
                self.doc.drag = Some(Drag::Draw { index, from: p });
            }
            Tool::Text => {
                self.doc.finish_text();
                if let Some(index) = crate::app::ghostex_capture::editor::model::hit_mark(
                    &self.doc.marks,
                    self.doc.metrics,
                    p,
                    slop,
                )
                .filter(|index| matches!(self.doc.marks[*index], Mark::Text { .. }))
                {
                    self.doc.selected = Some(index);
                    self.doc.editing_text = Some(index);
                } else {
                    self.doc.checkpoint();
                    let size = self.doc.metrics.text_size();
                    self.doc.marks.push(Mark::Text {
                        at: P::new(p.x, p.y - size * 0.6),
                        text: String::new(),
                        color: self.doc.color,
                        background: self.doc.text_background,
                    });
                    let index = self.doc.marks.len() - 1;
                    self.doc.selected = Some(index);
                    self.doc.editing_text = Some(index);
                }
            }
            Tool::Pointer => {
                self.doc.finish_text();
                if let Some(index) = self.doc.selected
                    && let Some(Mark::Arrow { from, to, .. }) = self.doc.marks.get(index)
                {
                    let (from, to) = (*from, *to);
                    if self.near(to, p) || self.near(from, p) {
                        self.doc.checkpoint();
                        self.doc.drag = Some(Drag::ArrowEnd {
                            index,
                            head: self.near(to, p),
                        });
                        cx.notify();
                        return;
                    }
                }
                match self.grab_at(position) {
                    Some(Grab::Rect(index, handle)) => {
                        if let Some(Mark::Rect { area, .. }) = self.doc.marks.get(index) {
                            let start = *area;
                            let shown = self.layout.area_in_window(&start);
                            let offset = self.grab_offset(position, &shown, handle);
                            self.doc.checkpoint();
                            self.doc.drag = Some(Drag::RectHandle {
                                index,
                                handle,
                                offset,
                                start,
                            });
                        }
                        cx.notify();
                        return;
                    }
                    Some(Grab::Picture(handle)) => {
                        let full = self.doc.full();
                        let shown = self.shown_for(&full, handle);
                        self.doc.selected = None;
                        self.doc.crop = Some(full);
                        self.doc.drag = Some(Drag::EdgeCrop {
                            handle,
                            offset: self.grab_offset(position, &shown, handle),
                        });
                        cx.notify();
                        return;
                    }
                    Some(Grab::Crop(_)) | None => {}
                }
                match hit_mark(&self.doc.marks, self.doc.metrics, p, slop) {
                    Some(index) => {
                        self.doc.selected = Some(index);
                        if click_count >= 2 && matches!(self.doc.marks[index], Mark::Text { .. }) {
                            self.doc.editing_text = Some(index);
                        } else {
                            self.doc.checkpoint();
                            self.doc.drag = Some(Drag::MoveMark {
                                index,
                                from: p,
                                start: self.doc.marks[index].clone(),
                            });
                        }
                    }
                    None => self.doc.selected = None,
                }
            }
        }
        cx.notify();
    }

    fn mouse_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some((start, pan)) = self.view.panning {
            self.view.pan = pan + (position - start);
            cx.notify();
            return;
        }
        let Some(drag) = self.doc.drag.clone() else {
            return;
        };
        let raw = self.layout.to_picture(position);
        let p = self.clamp_point(raw);
        if let Some(start) = self.pressed_at {
            let moved = position - start;
            let resizing = self.resize_handle().is_some();
            if resizing
                && f32::from(moved.x.abs()) < DRAG_START
                && f32::from(moved.y.abs()) < DRAG_START
            {
                return;
            }
            self.pressed_at = None;
        }
        let pulled = |offset: P| self.clamp_point(P::new(raw.x + offset.x, raw.y + offset.y));
        match drag {
            Drag::CropNew { from } => self.doc.crop = Some(Area::from_points(from, p)),
            Drag::CropHandle {
                handle,
                offset,
                start,
            } => {
                self.doc.crop = Some(drag_handle(&start, handle, pulled(offset)));
            }
            Drag::CropMove { from, start } => {
                let (width, height) = self.doc.size();
                let dx = (p.x - from.x).clamp(-start.left, width - start.right);
                let dy = (p.y - from.y).clamp(-start.top, height - start.bottom);
                self.doc.crop = Some(start.translated(dx, dy));
            }
            Drag::EdgeCrop { handle, offset } => {
                self.doc.crop = Some(drag_handle(&self.doc.full(), handle, pulled(offset)));
            }
            Drag::Draw { index, from } => match self.doc.marks.get_mut(index) {
                Some(Mark::Arrow { to, .. }) => *to = p,
                Some(Mark::Rect { area, .. }) => *area = Area::from_points(from, p),
                _ => {}
            },
            Drag::MoveMark { index, from, start } => {
                let mut moved = start;
                moved.translate(raw.x - from.x, raw.y - from.y);
                if let Some(mark) = self.doc.marks.get_mut(index) {
                    *mark = moved;
                }
            }
            Drag::ArrowEnd { index, head } => {
                if let Some(Mark::Arrow { from, to, .. }) = self.doc.marks.get_mut(index) {
                    if head {
                        *to = p;
                    } else {
                        *from = p;
                    }
                }
            }
            Drag::RectHandle {
                index,
                handle,
                offset,
                start,
            } => {
                let to = pulled(offset);
                if let Some(Mark::Rect { area, .. }) = self.doc.marks.get_mut(index) {
                    *area = drag_handle(&start, handle, to);
                }
            }
        }
        cx.notify();
    }

    fn hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.pointer = Some(position);
        if self.grab_at(position) != self.hovered {
            cx.notify();
        }
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.view.panning.take().is_some() {
            cx.notify();
            return;
        }
        let Some(drag) = self.doc.drag.take() else {
            return;
        };
        let tiny = 3.0 * self.doc.metrics.px_per_pt;
        match drag {
            Drag::EdgeCrop { .. } => {
                self.doc.apply_crop();
                self.doc.crop = None;
            }
            Drag::CropNew { .. } => {
                if self
                    .doc
                    .crop
                    .is_some_and(|crop| crop.width() < tiny || crop.height() < tiny)
                {
                    self.doc.crop = None;
                }
            }
            Drag::Draw { index, .. } => {
                let too_small = match self.doc.marks.get(index) {
                    Some(Mark::Arrow { from, to, .. }) => {
                        (to.x - from.x).abs() < tiny && (to.y - from.y).abs() < tiny
                    }
                    Some(Mark::Rect { area, .. }) => area.width() < tiny || area.height() < tiny,
                    _ => false,
                };
                if too_small {
                    self.doc.marks.remove(index);
                    self.doc.undo.pop();
                    self.doc.selected = None;
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

/// An icon button with a tooltip naming it and its key.
fn icon_button(
    id: &'static str,
    icon: &'static str,
    tooltip: String,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(30.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .border_1()
        .border_color(if active {
            rgba(0xffffff29)
        } else {
            rgba(0x00000000)
        })
        .bg(if active {
            rgb(0x262626)
        } else {
            rgba(0x00000000)
        })
        .text_color(if active { rgb(0xe8e8e8) } else { rgb(0x9a9a9a) })
        .hover(|style| style.bg(rgb(0x202020)).text_color(rgb(0xe8e8e8)))
        .cursor_pointer()
        .tooltip(move |window, cx| {
            crate::app::ghostex_capture::tooltip::solid_tooltip(tooltip.clone(), window, cx)
        })
        .child(gpui::svg().path(icon).size(px(17.0)).text_color(if active {
            rgb(0xe8e8e8)
        } else {
            rgb(0x9a9a9a)
        }))
}

fn text_button(id: &'static str, label: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(rgba(0xffffff14))
        .bg(if primary {
            rgba(0xffffff33)
        } else {
            rgba(0xffffff1a)
        })
        .text_size(px(12.0))
        .font_weight(if primary {
            gpui::FontWeight::MEDIUM
        } else {
            gpui::FontWeight::NORMAL
        })
        .text_color(rgb(0xf4f4f5))
        .cursor_pointer()
        .child(label)
}

/// The Pointer's round dot on a corner of the picture.
fn corner_dot(center: Point<Pixels>) -> AnyElement {
    div()
        .absolute()
        .left(center.x - px(6.0))
        .top(center.y - px(6.0))
        .size(px(12.0))
        .rounded_full()
        .bg(rgb(0xffffff))
        .border_2()
        .border_color(rgb(0x86d3f8))
        .into_any_element()
}

pub(crate) fn resize_cursor(handle: Handle) -> CursorStyle {
    match (handle.x, handle.y) {
        (0, _) => CursorStyle::ResizeUpDown,
        (_, 0) => CursorStyle::ResizeLeftRight,
        (x, y) if x == y => CursorStyle::ResizeUpLeftDownRight,
        _ => CursorStyle::ResizeUpRightDownLeft,
    }
}

fn handle_square(center: Point<Pixels>) -> AnyElement {
    div()
        .absolute()
        .left(center.x - px(4.0))
        .top(center.y - px(4.0))
        .size(px(8.0))
        .rounded(px(2.0))
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0x86d3f8))
        .into_any_element()
}

impl EditorView {
    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let tool = self.doc.tool;
        // CDXC:GhostexCapture 2026-09-30 DECISION:
        // User: icons instead of the tool names, and hovering one says its name and the key that switches to it.
        let tools = [
            (
                "ghostex-capture-tool-pointer",
                "titlebar/pointer.svg",
                "Pointer (V)",
                Tool::Pointer,
            ),
            (
                "ghostex-capture-tool-crop",
                "capture/crop.svg",
                "Crop (C)",
                Tool::Crop,
            ),
            (
                "ghostex-capture-tool-arrow",
                "capture/arrow.svg",
                "Arrow (A)",
                Tool::Arrow,
            ),
            (
                "ghostex-capture-tool-text",
                "capture/text.svg",
                "Text (T)",
                Tool::Text,
            ),
            (
                "ghostex-capture-tool-rect",
                "capture/rectangle.svg",
                "Rectangle (R)",
                Tool::Rect,
            ),
        ];
        let mut bar = div()
            .h(px(TOOLBAR_HEIGHT))
            .flex_none()
            .relative()
            .bg(rgb(0x161616))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(rgba(0xffffff14));
        for (id, icon, tooltip, value) in tools {
            bar = bar.child(
                icon_button(id, icon, tooltip.to_string(), tool == value)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tool(value, cx))),
            );
        }
        bar = bar.child(
            div()
                .w(px(1.0))
                .h(px(20.0))
                .mx(px(4.0))
                .bg(rgba(0xffffff14)),
        );
        for (index, color) in COLORS.iter().copied().enumerate() {
            let active = self.doc.color == color;
            bar = bar.child(
                div()
                    .id(("ghostex-capture-color", index))
                    .size(px(16.0))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(color))
                    .border_2()
                    .border_color(if active {
                        rgb(0xffffff)
                    } else {
                        rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.set_color(color, cx))),
            );
        }
        bar = bar
            .child(
                div()
                    .w(px(1.0))
                    .h(px(20.0))
                    .mx(px(4.0))
                    .bg(rgba(0xffffff14)),
            )
            .child(
                icon_button(
                    "ghostex-capture-text-background",
                    "capture/text-background.svg",
                    "Background behind text".to_string(),
                    self.doc.text_background,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_text_background(cx))),
            )
            .child(
                icon_button(
                    "ghostex-capture-undo",
                    "titlebar/arrow-back-up.svg",
                    format!(
                        "Undo ({})",
                        crate::hotkey_label::terminal_overlay_hotkey_chord_label("cmd+z")
                    ),
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.doc.undo();
                    cx.notify();
                })),
            )
            .child(
                icon_button(
                    "ghostex-capture-copy",
                    "titlebar/copy.svg",
                    format!(
                        "Copy the picture ({})",
                        crate::hotkey_label::terminal_overlay_hotkey_chord_label("cmd+c")
                    ),
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
            )
            // Dragging the empty part of the toolbar moves the window.
            .child(crate::app::render::window_drag_region::window_drag_region(
                div().id("ghostex-capture-editor-drag").flex_1().h_full(),
            ))
            .child(
                text_button("ghostex-capture-discard", "Discard", false)
                    .tooltip(|window, cx| {
                        crate::app::ghostex_capture::tooltip::solid_tooltip(
                            "Discard (Esc)",
                            window,
                            cx,
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
            )
            .child(
                text_button("ghostex-capture-add", self.commit, true)
                    .tooltip({
                        let tip = format!("{} (Enter)", self.commit);
                        move |window, cx| {
                            crate::app::ghostex_capture::tooltip::solid_tooltip(
                                tip.clone(),
                                window,
                                cx,
                            )
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.add_to_prompt(cx))),
            );
        bar.into_any_element()
    }

    /// Arrows, rectangles, the crop shade and the selection, drawn over the picture.
    fn render_overlay(&self) -> AnyElement {
        let layout = self.layout;
        let marks = self.doc.marks.clone();
        let metrics = self.doc.metrics;
        let crop = self.doc.crop;
        let (width, height) = self.doc.size();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let stroke = px(metrics.stroke() * layout.scale);
                for mark in &marks {
                    match mark {
                        Mark::Arrow { from, to, color } => {
                            let (head, shaft_end) =
                                arrow_head((from.x, from.y), (to.x, to.y), metrics.arrow_head());
                            let mut line = gpui::PathBuilder::stroke(stroke);
                            line.move_to(layout.to_window(*from));
                            line.line_to(layout.to_window(P::new(shaft_end.0, shaft_end.1)));
                            if let Ok(path) = line.build() {
                                window.paint_path(path, rgb(*color));
                            }
                            let mut tip = gpui::PathBuilder::fill();
                            let points: Vec<Point<Pixels>> = head
                                .iter()
                                .map(|(x, y)| layout.to_window(P::new(*x, *y)))
                                .collect();
                            tip.add_polygon(&points, true);
                            if let Ok(path) = tip.build() {
                                window.paint_path(path, rgb(*color));
                            }
                        }
                        Mark::Rect { area, color } => {
                            let a = layout.to_window(P::new(area.left, area.top));
                            let b = layout.to_window(P::new(area.right, area.bottom));
                            let mut outline = gpui::PathBuilder::stroke(stroke);
                            outline.add_polygon(&[a, point(b.x, a.y), b, point(a.x, b.y)], true);
                            if let Ok(path) = outline.build() {
                                window.paint_path(path, rgb(*color));
                            }
                        }
                        Mark::Text { .. } => {}
                    }
                }
                if let Some(crop) = crop {
                    let shade = rgba(0x0000008c);
                    let full = Area {
                        left: 0.0,
                        top: 0.0,
                        right: width,
                        bottom: height,
                    };
                    for part in [
                        Area {
                            bottom: crop.top,
                            ..full
                        },
                        Area {
                            top: crop.bottom,
                            ..full
                        },
                        Area {
                            top: crop.top,
                            bottom: crop.bottom,
                            right: crop.left,
                            ..full
                        },
                        Area {
                            top: crop.top,
                            bottom: crop.bottom,
                            left: crop.right,
                            ..full
                        },
                    ] {
                        if part.width() <= 0.0 || part.height() <= 0.0 {
                            continue;
                        }
                        let origin = layout.to_window(P::new(part.left, part.top));
                        window.paint_quad(gpui::fill(
                            Bounds::new(
                                origin,
                                size(
                                    px(part.width() * layout.scale),
                                    px(part.height() * layout.scale),
                                ),
                            ),
                            shade,
                        ));
                    }
                    let a = layout.to_window(P::new(crop.left, crop.top));
                    let b = layout.to_window(P::new(crop.right, crop.bottom));
                    let mut outline = gpui::PathBuilder::stroke(px(1.5));
                    outline.add_polygon(&[a, point(b.x, a.y), b, point(a.x, b.y)], true);
                    if let Ok(path) = outline.build() {
                        window.paint_path(path, rgb(0xffffff));
                    }
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_text_field(window, cx);
        self.compute_layout(window.viewport_size());
        // Here and not only on a move: a crop, a zoom or another tool changes what lies under a
        // pointer that stays still.
        self.hovered = self.pointer.and_then(|pointer| self.grab_at(pointer));
        let layout = self.layout;
        let image = self.render_image();
        let (width, height) = self.doc.size();
        let toolbar = self.render_toolbar(cx);
        let mut stage = div()
            .id("ghostex-capture-editor-stage")
            .absolute()
            .left(px(0.0))
            .top(px(TOOLBAR_HEIGHT))
            .right(px(0.0))
            .bottom(px(0.0))
            .overflow_hidden()
            .bg(rgb(0x121212))
            .cursor(match (self.doc.tool, self.resize_handle()) {
                _ if self.view.panning.is_some() => CursorStyle::ClosedHand,
                _ if self.view.space_held => CursorStyle::OpenHand,
                (_, Some(handle)) => resize_cursor(handle),
                (Tool::Pointer, _) => CursorStyle::Arrow,
                (Tool::Text, _) => CursorStyle::IBeam,
                _ => CursorStyle::Crosshair,
            });
        stage = stage.child(
            img(ImageSource::Render(image))
                .absolute()
                .left(layout.origin.x)
                .top(layout.origin.y - px(TOOLBAR_HEIGHT))
                .w(px(width * layout.scale))
                .h(px(height * layout.scale)),
        );
        let mut root = div()
            .id("ghostex-capture-editor")
            .track_focus(&self.focus)
            .key_context("GhostexCaptureEditor")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key_down(event, cx)))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, cx| {
                if event.keystroke.key == "space" {
                    this.view.space_held = false;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.scrolled(event, cx)))
            .on_pinch(cx.listener(|this, event: &gpui::PinchEvent, _, cx| {
                this.zoom_at(event.position, 1.0 + event.delta, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.mouse_down(event.position, event.click_count, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.mouse_moved(event.position, cx);
                } else {
                    this.hover(event.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.mouse_up(cx);
                    this.hover(event.position, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.mouse_up(cx);
                    this.hover(event.position, cx);
                }),
            )
            .size_full()
            .relative()
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(rgb(0x161616))
            .border_1()
            .border_color(rgb(0x3a3a3a))
            .child(stage)
            .child(self.render_overlay());
        // Text marks are laid out as text so they match the export's font closely.
        for (index, mark) in self.doc.marks.iter().enumerate() {
            let Mark::Text {
                at,
                text,
                color,
                background,
            } = mark
            else {
                continue;
            };
            let position = layout.to_window(*at);
            let size_pt = self.doc.metrics.text_size() * layout.scale;
            let mut label = div()
                .absolute()
                .left(position.x)
                .top(position.y)
                .px(px(size_pt * 0.2))
                .rounded(px(size_pt * 0.22))
                .text_size(px(size_pt))
                .line_height(px(size_pt * 1.25))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(*color))
                .whitespace_nowrap();
            if *background {
                label = label.bg(rgba(TEXT_BACKGROUND));
            }
            let editing = self
                .text_field
                .as_ref()
                .filter(|field| field.index == index);
            let label: AnyElement = match editing {
                Some(field) => {
                    let area = self.doc.metrics.text_area(*at, text);
                    label
                        .id(("ghostex-capture-text-field", index))
                        .min_w(px(area.width() * layout.scale + size_pt * 2.0).max(px(140.0)))
                        .border_1()
                        .border_color(rgb(0x86d3f8))
                        // Clicks in the field place the caret instead of starting a new label.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Textarea::new(&field.input)
                                .appearance(false)
                                .text_size(px(size_pt))
                                .text_color(rgb(*color))
                                .font_weight(gpui::FontWeight::BOLD),
                        )
                        .into_any_element()
                }
                None => {
                    if self.doc.selected == Some(index) {
                        label = label.border_1().border_dashed().border_color(rgb(0x86d3f8));
                    }
                    label
                        .child(SharedString::from(text.clone()))
                        .into_any_element()
                }
            };
            root = root.child(label);
        }
        if self.doc.tool == Tool::Pointer
            && let Some(index) = self.doc.selected
        {
            match self.doc.marks.get(index) {
                Some(Mark::Arrow { from, to, .. }) => {
                    root = root
                        .child(handle_square(layout.to_window(*from)))
                        .child(handle_square(layout.to_window(*to)));
                }
                Some(Mark::Rect { area, .. }) => {
                    for handle in CORNERS {
                        root =
                            root.child(handle_square(layout.to_window(handle_point(area, handle))));
                    }
                }
                _ => {}
            }
        }
        if self.doc.tool == Tool::Crop
            && let Some(crop) = self.doc.crop
        {
            let dots = layout.dots_area(&crop);
            for handle in CORNERS {
                let spot = handle_point(&dots, handle);
                root = root.child(handle_square(point(px(spot.x), px(spot.y))));
            }
        }
        if self.doc.tool == Tool::Pointer {
            let area = self.doc.crop.unwrap_or_else(|| self.doc.full());
            let dots = layout.dots_area(&area);
            for handle in CORNERS {
                let spot = handle_point(&dots, handle);
                root = root.child(corner_dot(point(px(spot.x), px(spot.y))));
            }
        }
        let hint = match (self.doc.tool, self.doc.crop.is_some()) {
            (Tool::Crop, false) => Some("Drag over the picture to crop · Enter to skip cropping"),
            (Tool::Crop, true) => {
                Some("Drag a corner or side to resize · Enter crops · Esc removes the box")
            }
            (Tool::Text, _) if self.doc.editing_text.is_some() => {
                Some("Type the label · Enter to finish · {newline} for a new line")
            }
            _ => None,
        };
        if let Some(hint) = hint {
            let hint = hint.replace(
                "{newline}",
                &crate::hotkey_label::terminal_overlay_hotkey_chord_label("shift+enter"),
            );
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(12.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(9.0))
                            .bg(rgba(0x141414eb))
                            .border_1()
                            .border_color(rgba(0xffffff29))
                            .text_size(px(12.0))
                            .text_color(rgb(0xe8e8e8))
                            .child(hint),
                    ),
            );
        }
        // A text field's right-click menu (window/text_field_menu.rs): this window has no GPUI
        // Kit `Root` to carry it.
        root.child(toolbar)
            .children(crate::app::window::text_field_menu::rootless_layer(window))
    }
}
