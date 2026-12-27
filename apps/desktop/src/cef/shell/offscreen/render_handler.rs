//! What a windowless page shares between Chromium's callbacks and the element that draws it
//! (`OffscreenView`), and the render handler that answers Chromium from it. Every windowless page
//! has one: the app's pages (`CefBrowser`) and chat extension slots (`OffscreenBrowser`).
//!
//! CDXC:Browser 2026-12-09 WHY:
//! CEF calls these on its UI thread, which is the app's main thread on every OS (the external pump on Linux and Windows, CEF's own loop inside the app's run loop on macOS), but possibly inside a gpui update, so they only record what Chromium said and wake the element (`FrameSlot::wake`); the element reads it when it paints. Sizes cross in DIPs (GPUI's logical pixels) with the window's scale as the device scale factor, fractional scales included, so a page is as sharp as the GPUI text beside it.
use super::*;
use cef::{
    AcceleratedPaintInfo, DragData, DragOperationsMask, ImplRenderHandler, PaintElementType, Rect,
    RenderHandler, ScreenInfo, WrapRenderHandler, wrap_render_handler,
};

/// The size Chromium lays a page out at, and where it is on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ViewGeometry {
    /// DIPs (GPUI logical pixels).
    width: i32,
    height: i32,
    /// The window's scale (device pixels per DIP).
    scale: f32,
    /// The page's top-left corner on screen, in DIPs, for `screen_point`.
    screen_x: i32,
    screen_y: i32,
}

/// The text input state Chromium reports, for the input method's candidate window.
#[derive(Clone, Debug, Default)]
pub struct OffscreenImeState {
    /// Document UTF-16 range of the active composition, when Chromium reported one.
    pub composition_range: Option<std::ops::Range<usize>>,
    /// Each composed character's box (indexed from `composition_range.start`), in DIPs inside the
    /// page.
    pub character_bounds: Vec<Rect>,
    /// Document UTF-16 selection range and whether it is reversed, from `on_text_selection_changed`.
    pub selection_range: Option<(std::ops::Range<usize>, bool)>,
    /// The caret or selection box when nothing is being composed, in DIPs inside the page.
    pub selection_bounds: Option<Rect>,
    /// The caret as the page itself says (page_caret.rs), in DIPs inside the page.
    pub caret: Option<Rect>,
}

/// A drag the page started (`start_dragging`), which the element runs over the page itself.
pub struct OffscreenDrag {
    pub data: DragData,
    pub allowed: DragOperationsMask,
    /// The drag entered the page as its own drop target.
    pub entered: bool,
    /// The operation Chromium last said the drop would do (`update_drag_cursor`).
    pub operation: DragOperationsMask,
}

/// One windowless page's shared state. See the module comment.
pub struct OffscreenView {
    geometry: Mutex<ViewGeometry>,
    frames: Arc<FrameSlot>,
    cursor: Mutex<gpui::CursorStyle>,
    /// The text of the page's own tooltip under the pointer (`title="…"`).
    tooltip: Mutex<Option<String>>,
    ime: Mutex<OffscreenImeState>,
    ime_bounds_changed: AtomicBool,
    caret: PageCaret,
    drag: Mutex<Option<OffscreenDrag>>,
    rate: PageFrameRate,
    display: Mutex<Option<HostDisplay>>,
    /// The page was made to hand over GPU frames (`accelerated_paint`).
    gpu_frames: AtomicBool,
}

/// The window and the monitor it is on, in screen DIPs, for `screen_info` and `root_screen_rect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostDisplay {
    pub window: (i32, i32, i32, i32),
    pub screen: (i32, i32, i32, i32),
    pub work_area: (i32, i32, i32, i32),
}

fn rect_eq(a: &Rect, b: &Rect) -> bool {
    a.x == b.x && a.y == b.y && a.width == b.width && a.height == b.height
}

fn opt_rect_eq(a: Option<&Rect>, b: Option<&Rect>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => rect_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn rects_eq(a: &[Rect], b: &[Rect]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| rect_eq(a, b))
}

fn cef_rect((x, y, width, height): (i32, i32, i32, i32)) -> Rect {
    Rect {
        x,
        y,
        width: width.max(1),
        height: height.max(1),
    }
}

impl OffscreenView {
    /// `driven`: see `PageFrameRate`.
    pub fn new(width: i32, height: i32, scale: f32, driven: bool) -> Arc<Self> {
        Arc::new(Self {
            geometry: Mutex::new(ViewGeometry {
                width: width.max(1),
                height: height.max(1),
                scale: if scale > 0.0 { scale } else { 1.0 },
                screen_x: 0,
                screen_y: 0,
            }),
            frames: Arc::default(),
            cursor: Mutex::new(gpui::CursorStyle::Arrow),
            tooltip: Mutex::new(None),
            ime: Mutex::default(),
            ime_bounds_changed: AtomicBool::new(false),
            caret: PageCaret::default(),
            drag: Mutex::new(None),
            rate: PageFrameRate::new(driven),
            display: Mutex::new(None),
            gpu_frames: AtomicBool::new(false),
        })
    }

    /// Records the window and monitor the page is shown on; returns whether they changed (the
    /// caller then tells Chromium: `notify_screen_info_changed`).
    pub fn set_display(&self, display: HostDisplay) -> bool {
        let mut current = self
            .display
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if *current == Some(display) {
            return false;
        }
        *current = Some(display);
        true
    }

    fn display(&self) -> Option<HostDisplay> {
        *self
            .display
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn geometry(&self) -> ViewGeometry {
        *self
            .geometry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn frames(&self) -> &Arc<FrameSlot> {
        &self.frames
    }

    /// The page's frame rate (`frame_rate.rs`).
    pub fn frame_rate(&self) -> &PageFrameRate {
        &self.rate
    }

    /// The page's size in DIPs and the device scale it draws at.
    pub fn size(&self) -> (i32, i32, f32) {
        let geometry = self.geometry();
        (geometry.width, geometry.height, geometry.scale)
    }

    /// The page's top-left corner on screen, in DIPs (for `WheelInputEvent::screen_x/y`).
    pub fn screen_origin(&self) -> (i32, i32) {
        let geometry = self.geometry();
        (geometry.screen_x, geometry.screen_y)
    }

    /// Records a new size (DIPs), scale and screen position; returns whether the size and whether
    /// the scale changed (the caller tells Chromium: `was_resized`, `notify_screen_info_changed`).
    pub fn set_geometry(
        &self,
        width: i32,
        height: i32,
        scale: f32,
        screen: (i32, i32),
    ) -> (bool, bool) {
        let mut geometry = self
            .geometry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let resized = geometry.width != width.max(1) || geometry.height != height.max(1);
        let rescaled = (geometry.scale - scale).abs() > f32::EPSILON;
        *geometry = ViewGeometry {
            width: width.max(1),
            height: height.max(1),
            scale,
            screen_x: screen.0,
            screen_y: screen.1,
        };
        (resized, rescaled)
    }

    pub fn cursor(&self) -> gpui::CursorStyle {
        *self
            .cursor
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The page asked for `cursor` over it (`on_cursor_change`).
    pub fn set_cursor(&self, cursor: gpui::CursorStyle) {
        let changed = {
            let mut current = self
                .cursor
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            std::mem::replace(&mut *current, cursor) != cursor
        };
        if changed {
            self.frames.wake();
        }
    }

    /// The page's own tooltip under the pointer, if it has one.
    pub fn tooltip(&self) -> Option<String> {
        self.tooltip
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// The page wants `text` as the tooltip under the pointer (`on_tooltip`); empty for none.
    pub fn set_tooltip(&self, text: Option<String>) {
        let text = text.filter(|text| !text.trim().is_empty());
        let changed = {
            let mut current = self
                .tooltip
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let changed = *current != text;
            *current = text;
            changed
        };
        if changed {
            self.frames.wake();
        }
    }

    pub fn ime(&self) -> OffscreenImeState {
        self.ime
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// The page's caret may have moved: asks the page where it is (page_caret.rs).
    pub fn ask_caret(self: &Arc<Self>, browser: &cef::Browser) {
        self.caret.ask(browser, self);
    }

    pub(super) fn has_composition_bounds(&self) -> bool {
        !self
            .ime
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .character_bounds
            .is_empty()
    }

    /// True once after Chromium reports updated composition character boxes or caret bounds, so
    /// the host can call `Window::invalidate_character_coordinates`.
    pub fn take_ime_bounds_changed(&self) -> bool {
        self.ime_bounds_changed.swap(false, Ordering::AcqRel)
    }

    fn mark_ime_bounds_changed(&self) {
        self.ime_bounds_changed.store(true, Ordering::Release);
        self.frames.wake();
    }

    pub(super) fn set_caret(&self, caret: Option<Rect>) {
        let should_notify = {
            let mut ime = self.ime.lock().unwrap_or_else(|poison| poison.into_inner());
            if opt_rect_eq(ime.caret.as_ref(), caret.as_ref()) {
                false
            } else {
                ime.caret = caret;
                ime.character_bounds.is_empty() && ime.caret.is_some()
            }
        };
        if should_notify {
            self.mark_ime_bounds_changed();
        }
    }

    /// The drag the page is running, if any (the element moves and drops it).
    pub fn with_drag<R>(&self, f: impl FnOnce(&mut Option<OffscreenDrag>) -> R) -> R {
        f(&mut self
            .drag
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()))
    }

    /// The render handler for a page with this state.
    pub fn render_handler(self: &Arc<Self>) -> RenderHandler {
        GhostexOffscreenRenderHandler::new(self.clone())
    }

    /// Whether the page is made with shared textures (`gpu_frames/` installed its hook).
    fn accelerated_paint(&self) -> bool {
        // Probes the GPU path the first time and installs its hook (gpu_frames/); false after a
        // GPU frame failed, so later pages take CPU frames.
        let gpu = !super::super::creating_with_cpu_frames()
            && self.rate.driven()
            && super::gpu_frames::install()
            && accelerated_paint_hook().is_some();
        self.gpu_frames.store(gpu, Ordering::Release);
        gpu
    }

    /// Whether the page hands over GPU frames; fixed when it is made.
    pub fn takes_gpu_frames(&self) -> bool {
        self.gpu_frames.load(Ordering::Acquire)
    }

    /// An element drew the page on screen (`FrameSlot::note_shown`). Only a driven page is owed the
    /// GPU frame that arms the watchdog for.
    pub fn note_shown(&self) {
        if self.rate.driven() {
            self.frames.note_shown();
        }
    }
}

/// The CEF window info for a windowless page whose window is `parent` (a native window or view,
/// as the platform passes it; null for none). CEF uses the parent only to find the screen and to
/// own native dialogs and menus.
pub fn windowless_window_info(
    parent: cef::sys::cef_window_handle_t,
    view: &OffscreenView,
) -> WindowInfo {
    let mut window_info = WindowInfo::default().set_as_windowless(parent);
    window_info.shared_texture_enabled = c_int::from(view.accelerated_paint());
    window_info.external_begin_frame_enabled = c_int::from(view.rate.external_begin_frame());
    window_info
}

wrap_render_handler! {
    pub(crate) struct GhostexOffscreenRenderHandler {
        view: Arc<OffscreenView>,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut cef::Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let geometry = self.view.geometry();
                *rect = Rect { x: 0, y: 0, width: geometry.width, height: geometry.height };
            }
        }

        fn screen_point(
            &self,
            _browser: Option<&mut cef::Browser>,
            view_x: c_int,
            view_y: c_int,
            screen_x: Option<&mut c_int>,
            screen_y: Option<&mut c_int>,
        ) -> c_int {
            let geometry = self.view.geometry();
            // macOS screens count DIPs; Windows and X11 count device pixels.
            let scale = if cfg!(target_os = "macos") { 1.0 } else { geometry.scale };
            let (Some(screen_x), Some(screen_y)) = (screen_x, screen_y) else {
                return 0;
            };
            *screen_x = ((geometry.screen_x + view_x) as f32 * scale).round() as c_int;
            *screen_y = ((geometry.screen_y + view_y) as f32 * scale).round() as c_int;
            1
        }

        fn screen_info(
            &self,
            _browser: Option<&mut cef::Browser>,
            screen_info: Option<&mut ScreenInfo>,
        ) -> c_int {
            let Some(screen_info) = screen_info else {
                return 0;
            };
            let geometry = self.view.geometry();
            let rect = Rect { x: 0, y: 0, width: geometry.width, height: geometry.height };
            screen_info.device_scale_factor = geometry.scale;
            screen_info.depth = 24;
            screen_info.depth_per_component = 8;
            /*
            CDXC:Browser 2026-12-17 WHY:
            Pages must see the real monitor in `window.screen`, not the page's own size: with screen.width equal to innerWidth, Cloudflare's human check (Turnstile) fails with error 600010. Brought over from OpenCode Rune fe73fc6dd. Until the element has reported its window, the page's own size stands in.
            */
            match self.view.display() {
                Some(display) => {
                    screen_info.rect = cef_rect(display.screen);
                    screen_info.available_rect = cef_rect(display.work_area);
                }
                None => {
                    screen_info.rect = rect.clone();
                    screen_info.available_rect = rect;
                }
            }
            1
        }

        fn root_screen_rect(&self, _browser: Option<&mut cef::Browser>, rect: Option<&mut Rect>) -> c_int {
            let (Some(rect), Some(display)) = (rect, self.view.display()) else {
                return 0;
            };
            *rect = cef_rect(display.window);
            1
        }

        fn on_popup_show(&self, browser: Option<&mut cef::Browser>, show: c_int) {
            if show == 0 {
                self.view.frames.set_popup(None);
                // Paint the view again where the popup was.
                if let Some(host) = browser.and_then(|browser| browser.host()) {
                    host.invalidate(PaintElementType::VIEW);
                }
            }
        }

        fn on_popup_size(&self, _browser: Option<&mut cef::Browser>, rect: Option<&Rect>) {
            if let Some(rect) = rect {
                // The popup's rect is in DIPs; frames are in device pixels.
                let scale = self.view.geometry().scale;
                self.view.frames.set_popup(Some(Rect {
                    x: (rect.x as f32 * scale).round() as i32,
                    y: (rect.y as f32 * scale).round() as i32,
                    width: (rect.width as f32 * scale).round() as i32,
                    height: (rect.height as f32 * scale).round() as i32,
                }));
            }
        }

        fn on_paint(
            &self,
            _browser: Option<&mut cef::Browser>,
            type_: PaintElementType,
            dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: c_int,
            height: c_int,
        ) {
            if buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            // SAFETY: CEF hands a `width * height * 4` BGRA buffer that lives for this call.
            let source =
                unsafe { std::slice::from_raw_parts(buffer, width as usize * height as usize * 4) };
            self.view.rate.note_cef_paint(false);
            self.view
                .frames
                .push_cpu_paint(type_, dirty_rects, source, width as u32, height as u32);
        }

        fn on_accelerated_paint(
            &self,
            _browser: Option<&mut cef::Browser>,
            type_: PaintElementType,
            dirty_rects: Option<&[Rect]>,
            info: Option<&AcceleratedPaintInfo>,
        ) {
            if let (Some(hook), Some(info)) = (accelerated_paint_hook(), info) {
                self.view.rate.note_cef_paint(true);
                hook(&self.view.frames, type_, dirty_rects, info);
            }
        }

        fn start_dragging(
            &self,
            _browser: Option<&mut cef::Browser>,
            drag_data: Option<&mut DragData>,
            allowed_ops: DragOperationsMask,
            _x: c_int,
            _y: c_int,
        ) -> c_int {
            // The page is its own drop target for the drag (the element runs it with the pointer);
            // CEF's copy of the data is read-only, so the drag keeps its own.
            let Some(data) = drag_data.and_then(|data| cef::ImplDragData::clone(&*data)) else {
                return 0;
            };
            self.view.with_drag(|drag| {
                *drag = Some(OffscreenDrag {
                    data,
                    allowed: allowed_ops,
                    entered: false,
                    operation: DragOperationsMask::default(),
                });
            });
            self.view.frames.wake();
            1
        }

        fn update_drag_cursor(
            &self,
            _browser: Option<&mut cef::Browser>,
            operation: DragOperationsMask,
        ) {
            self.view.with_drag(|drag| {
                if let Some(drag) = drag.as_mut() {
                    drag.operation = operation;
                }
            });
        }

        fn on_ime_composition_range_changed(
            &self,
            _browser: Option<&mut cef::Browser>,
            selected_range: Option<&cef::Range>,
            character_bounds: Option<&[Rect]>,
        ) {
            let changed = {
                let mut ime = self.view.ime.lock().unwrap_or_else(|poison| poison.into_inner());
                let range = selected_range
                    .filter(|range| range.from != u32::MAX && range.to != u32::MAX)
                    .map(|range| {
                        (range.from.min(range.to) as usize)..(range.from.max(range.to) as usize)
                    });
                let bounds = character_bounds.map(<[Rect]>::to_vec).unwrap_or_default();
                let changed =
                    ime.composition_range != range || !rects_eq(&ime.character_bounds, &bounds);
                ime.composition_range = range;
                ime.character_bounds = bounds;
                changed
            };
            if changed {
                self.view.mark_ime_bounds_changed();
            }
        }

        fn on_text_selection_changed(
            &self,
            _browser: Option<&mut cef::Browser>,
            _selected_text: Option<&CefString>,
            selected_range: Option<&cef::Range>,
        ) {
            // Chromium reports the caret's box only through the composition range; a new selection
            // ends a composition, so its boxes no longer apply.
            let mut ime = self.view.ime.lock().unwrap_or_else(|poison| poison.into_inner());
            ime.selection_range = selected_range
                .filter(|range| range.from != u32::MAX && range.to != u32::MAX)
                .map(|range| {
                    let reversed = range.from > range.to;
                    (
                        (range.from.min(range.to) as usize)..(range.from.max(range.to) as usize),
                        reversed,
                    )
                });
            if let Some(last) = ime.character_bounds.last().cloned() {
                ime.selection_bounds = Some(last);
            }
            ime.character_bounds.clear();
            ime.composition_range = None;
        }
    }
}

/// A CEF cursor as the GPUI cursor shown over the page.
pub fn cursor_style_for(cursor: cef::CursorType) -> gpui::CursorStyle {
    use cef::CursorType as C;
    use gpui::CursorStyle as S;
    match cursor {
        C::HAND => S::PointingHand,
        C::IBEAM => S::IBeam,
        C::VERTICALTEXT => S::IBeamCursorForVerticalLayout,
        C::CROSS | C::CELL => S::Crosshair,
        C::MOVE | C::MIDDLEPANNING | C::GRABBING => S::ClosedHand,
        C::GRAB => S::OpenHand,
        C::EASTRESIZE | C::WESTRESIZE | C::EASTWESTRESIZE | C::COLUMNRESIZE => S::ResizeLeftRight,
        C::NORTHRESIZE | C::SOUTHRESIZE | C::NORTHSOUTHRESIZE | C::ROWRESIZE => S::ResizeUpDown,
        C::NORTHEASTRESIZE | C::SOUTHWESTRESIZE | C::NORTHEASTSOUTHWESTRESIZE => {
            S::ResizeUpRightDownLeft
        }
        C::NORTHWESTRESIZE | C::SOUTHEASTRESIZE | C::NORTHWESTSOUTHEASTRESIZE => {
            S::ResizeUpLeftDownRight
        }
        C::NOTALLOWED | C::NODROP => S::OperationNotAllowed,
        C::COPY => S::DragCopy,
        C::ALIAS => S::DragLink,
        C::CONTEXTMENU => S::ContextualMenu,
        C::ZOOMIN => S::ZoomIn,
        C::ZOOMOUT => S::ZoomOut,
        _ => S::Arrow,
    }
}
