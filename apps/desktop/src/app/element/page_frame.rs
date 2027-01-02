//! Draws a windowless page's frames and hands it the input GPUI sees, for every element that shows
//! a page: the app's pages (cef_surface.rs) and chat extension slots (offscreen_page.rs).
//!
//! The owner keeps a `SharedPageFrame` beside its browser, points it at the page
//! (`PageFrame::set_target`), and from its element's paint calls `paint_page_frame` with the
//! element's hitbox and focus handle. Key downs reach the page whose element has focus before any
//! Ghostex shortcut (page_keys.rs), key ups come from the element's own listener (`page_key_up`),
//! and file drops from the system through `page_file_drops` on
//! the element's div.
//!
//! CDXC:Browser 2026-12-09 WHY:
//! CPU frames go into a dynamic texture updated by dirty rect where the platform has one (Metal via `DynamicTexture`, Linux wgpu via `WgpuDynamicTexture::write_region`); elsewhere (Windows, or when wgpu is unavailable) each new frame is a `RenderImage` and the previous one leaves the sprite atlas. A Metal dynamic texture updated while a frame is drawing shows on the next one, so the element asks for one more frame after an upload. GPU frames draw themselves (`GpuPageFrame::paint`). A frame whose size is not the element's yet (a resize in flight) draws at its own size from the top-left corner instead of stretching.
//! SEE-ALSO: cef/shell/offscreen/ (the slot, render handler and input), docs/2026-12-09/chat-extensions/WINDOWLESS.md.

use crate::cef::{
    self, CpuPageFrame, FrameRect, FrameUpdate, GpuPageFrame, OffscreenMouseButton,
    OffscreenPageInput, OffscreenView, OffscreenWheelEvent, OffscreenWheelPhase,
};
use gpui::{
    App, Bounds, Corners, CursorStyle, DevicePixels, DispatchPhase, DynamicTexture, ExternalPaths,
    FocusHandle, Hitbox, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, TouchPhase, UTF16Selection, Window,
    point, px, size,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A page the element talks to: its browser and what it shares with the render handler.
#[derive(Clone)]
pub(crate) struct PageTarget {
    browser: ::cef::Browser,
    view: Arc<OffscreenView>,
}

impl PageTarget {
    pub(crate) fn new(browser: ::cef::Browser, view: Arc<OffscreenView>) -> Self {
        Self { browser, view }
    }

    /// The page's browser id (cef/shell/offscreen/key_routing.rs).
    pub(crate) fn browser_id(&self) -> i32 {
        ::cef::ImplBrowser::identifier(&self.browser)
    }

    pub(crate) fn note_interaction(&self) {
        self.view.frame_rate().note_interaction(&self.browser);
    }

    pub(crate) fn note_hover(&self) {
        self.view.frame_rate().note_hover(&self.browser);
    }

    /// The page's caret may have moved, for the input method's list (cef/shell/offscreen/page_caret.rs).
    pub(crate) fn ask_caret(&self) {
        self.view.ask_caret(&self.browser);
    }

    /// The page paints only when GPUI draws it, so input has to have it drawn.
    pub(crate) fn draws_on_input(&self) -> bool {
        self.view.frame_rate().external_begin_frame()
    }

    pub(crate) fn wake_for_input(&self) {
        self.note_interaction();
        if self.draws_on_input() {
            self.view.frames().wake();
        }
    }
}

impl OffscreenPageInput for PageTarget {
    fn page_browser(&self) -> Option<::cef::Browser> {
        Some(self.browser.clone())
    }
}

/// What is on screen for the page.
enum Picture {
    Texture {
        texture: DynamicTexture,
        width: u32,
        height: u32,
    },
    #[cfg(target_os = "linux")]
    WgpuTexture {
        texture: gpui_wgpu::WgpuDynamicTexture,
        device: usize,
        width: u32,
        height: u32,
    },
    Image {
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
    },
    Gpu(Arc<dyn GpuPageFrame>),
}

impl Picture {
    fn size(&self) -> (u32, u32) {
        match self {
            Picture::Texture { width, height, .. } | Picture::Image { width, height, .. } => {
                (*width, *height)
            }
            #[cfg(target_os = "linux")]
            Picture::WgpuTexture { width, height, .. } => (*width, *height),
            Picture::Gpu(frame) => frame.size(),
        }
    }
}

/// Set once creating a dynamic texture failed: this platform has no CPU dynamic textures.
static NO_DYNAMIC_TEXTURES: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Textures of pictures dropped outside a paint, removed by the next paint (removing one needs
    /// a `Window`, though textures are not tied to one).
    static RETIRED_TEXTURES: RefCell<Vec<DynamicTexture>> = const { RefCell::new(Vec::new()) };
}

/// Active IME / dead-key composition tracked alongside Chromium's UTF-16 document offsets.
struct PageComposition {
    /// Document UTF-16 offset where the composition started.
    start: usize,
    text: String,
    /// Selection inside `text`, in UTF-16 units relative to `start`.
    selection: Range<usize>,
}

impl PageComposition {
    fn utf16_len(&self) -> usize {
        self.text.encode_utf16().count()
    }

    fn marked_range(&self) -> Range<usize> {
        self.start..(self.start + self.utf16_len())
    }
}

/// Windows `WM_KEYDOWN` metadata kept briefly so the immediately-following `WM_CHAR` from
/// `TranslateMessage` pairs with it as `CEF_KEYEVENT_CHAR` (preserving `keydown` `preventDefault`,
/// dead keys and AltGr while keeping unpaired `VK_PACKET` / IME commits on `ime_commit`).
#[cfg(target_os = "windows")]
pub(crate) struct PendingWinChar {
    pub(crate) browser_id: i32,
    pub(crate) vk: i32,
    pub(crate) native_key_code: i32,
    pub(crate) modifiers: u32,
    pub(crate) is_altgr: bool,
    pub(crate) sent_at: std::time::Instant,
}

#[cfg(target_os = "windows")]
const PENDING_WIN_CHAR_TTL: std::time::Duration = std::time::Duration::from_millis(50);

/// Transient single character just typed on macOS (for Press-and-Hold's
/// `attributedSubstringForProposedRange:` lookup); tied to its expected confirmed UTF-16 document
/// range so a canceled keydown or script-moved caret never serves stale text. Never logged.
#[cfg(target_os = "macos")]
struct LastTypedChar {
    text: String,
    expected_range: Option<Range<usize>>,
}

/// One page's element state between frames.
#[derive(Default)]
pub(crate) struct PageFrame {
    target: Option<PageTarget>,
    /// Where the page was drawn last, in window coordinates.
    bounds: Bounds<Pixels>,
    picture: Option<Picture>,
    pressed: Option<OffscreenMouseButton>,
    click_count: i32,
    /// Last left-click inside the page (DIPs), fallback anchor when Chromium has not reported a
    /// caret or IME box yet.
    last_click_point: Option<(i32, i32)>,
    hovered: bool,
    /// What the page was last told about keyboard focus.
    focused: bool,
    /// An input method's text being composed.
    composing: Option<PageComposition>,
    /// Transient single character just typed (for macOS Press-and-Hold); cleared on click/blur/key.
    #[cfg(target_os = "macos")]
    last_typed: Option<LastTypedChar>,
    /// Windows `WM_KEYDOWN` awaiting its paired `WM_CHAR`.
    #[cfg(target_os = "windows")]
    pending_win_char: Option<PendingWinChar>,
    /// Files from the system over the page: where they were last.
    file_drag: Option<Point<Pixels>>,
    /// The owner keeps the page's frames off screen (a page held until its first paint).
    held: bool,
    /// The picture stays as it is while the page draws frames nobody should see (an agent's
    /// size change, `agent_holds_page_size`).
    frozen: bool,
    /// A frame of the element's own size was drawn: until then frames of another size (the page
    /// was made at a size it no longer has) are not drawn at all.
    matched: bool,
    /// See `keep_in_middle`.
    in_middle: bool,
    /// See `follow_width`.
    follows_width: bool,
    /// Widths of a moving browser pane in this frame and at rest.
    pane_widths: Option<(f32, f32)>,
    /// Where a touchpad's scroll on the page is, on platforms without the native phases of macOS.
    scroll: PageScroll,
    /// Last non-drag `MouseMove` forwarded to CEF as `(x, y, modifiers, leave)`, used to drop
    /// consecutive identical sub-pixel / high-poll-rate moves.
    last_mouse_move: Option<(i32, i32, u32, bool)>,
    /// The page's own tooltip (page_tooltip.rs).
    pub(super) tooltip: super::page_tooltip::PageTooltip,
}

/// CEF only gets coherent sequences: `Began -> Changed -> Ended`, then the same as momentum.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PageScroll {
    #[default]
    Idle,
    Fingers,
    /// The fingers left. On Windows the coasting can follow.
    Lifted,
    Coasting,
}

impl PageScroll {
    /// The next event of a touchpad: its phase and momentum phase for CEF.
    ///
    /// CDXC:CefRuntime 2026-12-28 WHY: Windows sends its coasting as `Moved` after the `Ended`, and at rest a `Moved` of nothing (gpui_windows/src/direct_manipulation.rs). Without any phase Chromium takes that for a new scroll: a list thrown to its end handed the rest of the coasting to the page behind it. On Linux a `Moved` after an `Ended` is a trackpoint, which has no phases.
    fn next(
        &mut self,
        touch: TouchPhase,
        still: bool,
    ) -> (OffscreenWheelPhase, OffscreenWheelPhase) {
        use OffscreenWheelPhase::{Began, Changed, Ended, None};
        let coasts = cfg!(target_os = "windows");
        let (next, phases) = match (touch, *self) {
            (TouchPhase::Started, _) => (Self::Fingers, (Began, None)),
            (TouchPhase::Moved, Self::Fingers) => (Self::Fingers, (Changed, None)),
            (TouchPhase::Ended, Self::Fingers) => (Self::Lifted, (Ended, None)),
            (TouchPhase::Moved, Self::Lifted) if coasts && !still => {
                (Self::Coasting, (None, Began))
            }
            (TouchPhase::Moved, Self::Coasting) if still => (Self::Idle, (None, Ended)),
            (TouchPhase::Moved, Self::Coasting) => (Self::Coasting, (None, Changed)),
            (_, state) => (state, (None, None)),
        };
        *self = next;
        phases
    }

    /// Ends a coasting whose rest the page will not hear of: the pointer went elsewhere, or another
    /// scroll begins.
    fn let_go(&mut self, target: &PageTarget, (x, y): (f32, f32)) {
        if *self != Self::Coasting {
            return;
        }
        *self = Self::Idle;
        let (screen_x, screen_y) = target.view.screen_origin();
        target.mouse_wheel(&OffscreenWheelEvent {
            x,
            y,
            screen_x: screen_x as f32 + x,
            screen_y: screen_y as f32 + y,
            delta_x: 0.0,
            delta_y: 0.0,
            wheel_ticks_x: 0.0,
            wheel_ticks_y: 0.0,
            modifiers: 0,
            precise: true,
            phase: OffscreenWheelPhase::None,
            momentum_phase: OffscreenWheelPhase::Ended,
        });
    }
}

pub(crate) type SharedPageFrame = Rc<RefCell<PageFrame>>;

impl PageFrame {
    pub(crate) fn shared() -> SharedPageFrame {
        Rc::new(RefCell::new(Self::default()))
    }

    /// The rest of a coasting the page heard the beginning of goes elsewhere. Nothing happens when
    /// it is over already.
    pub(crate) fn end_coasting(&mut self) {
        if let Some(target) = &self.target {
            self.scroll.let_go(target, (0.0, 0.0));
        }
    }

    /// A picture for an older size is drawn in the middle instead of from the left edge, for a page
    /// whose content is a column in its middle.
    ///
    /// CDXC:SessionChat 2026-12-28 WHY:
    /// The pictures of a page come a few steps after its size. Drawn from the left edge while a Live page's window grew to fill the screen, its text ran 80 points to the left and back.
    pub(crate) fn keep_in_middle(&mut self) {
        self.in_middle = true;
    }

    /// Keep the page centred until Chromium catches up with a moving Flow pane. Aligning an older
    /// picture to the left made a centred column jump after the pane stopped. Extend the outermost
    /// pixels into any exposed margins so there are no dark strips and the type stays the same size.
    pub(crate) fn follow_width(&mut self, widths: Option<(f32, f32)>) {
        self.follows_width = true;
        self.pane_widths = widths;
    }

    /// CDXC:Browser 2027-01-02 WHY:
    /// During Share the window, Chromium could paint a previous layout into a smaller frame. The column went backwards for one frame. Give the page its final width once while the visible bounds keep moving. A page that shares its pane with developer tools has its own width.
    pub(super) fn layout_bounds(&mut self, mut bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        if let Some((current, target)) = self.pane_widths.take()
            && self.matched
            && (bounds.size.width - px(current)).abs() < px(1.0)
        {
            bounds.size.width = px(target);
        }
        bounds
    }

    /// The page this element draws; a new page starts from a blank picture.
    pub(crate) fn set_target(&mut self, target: Option<PageTarget>) {
        let same = match (&self.target, &target) {
            (Some(old), Some(new)) => Arc::ptr_eq(&old.view, &new.view),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.target = target;
        self.retire_picture();
        self.pressed = None;
        self.last_click_point = None;
        self.hovered = false;
        self.focused = false;
        self.composing = None;
        #[cfg(target_os = "macos")]
        {
            self.last_typed = None;
        }
        #[cfg(target_os = "windows")]
        {
            self.pending_win_char = None;
        }
        self.file_drag = None;
        self.matched = false;
        self.scroll = PageScroll::Idle;
        self.tooltip = Default::default();
        self.reset_mouse_move_dedup();
    }

    fn reset_mouse_move_dedup(&mut self) {
        self.last_mouse_move = None;
    }

    /// The tooltip the page asks for under the pointer; none while the pointer is elsewhere.
    pub(super) fn page_tooltip_text(&self) -> Option<String> {
        if !self.hovered || self.held {
            return None;
        }
        self.target.as_ref()?.view.tooltip()
    }

    /// A button is held on the page.
    pub(super) fn pressed(&self) -> bool {
        self.pressed.is_some()
    }

    /// True while waiting for the first frame or a matching post-resize frame.
    fn awaiting_frame(&self) -> bool {
        !self.frozen && (self.picture.is_none() || self.held || !self.matched)
    }

    pub(crate) fn has_picture(&self) -> bool {
        self.picture.is_some()
    }

    /// Drops the retained picture while a hidden page stays off screen, resetting match state and
    /// `MouseMove` deduplication so the first frame after showing paints cleanly.
    pub(crate) fn evict_picture(&mut self) -> bool {
        let had = self.picture.is_some();
        self.retire_picture();
        self.matched = false;
        self.reset_mouse_move_dedup();
        had
    }

    pub(crate) fn target(&self) -> Option<&PageTarget> {
        self.target.as_ref()
    }

    /// Drops the picture (the page went off screen for good, or the element is going away).
    pub(crate) fn retire_picture(&mut self) {
        match self.picture.take() {
            Some(Picture::Texture { texture, .. }) => {
                RETIRED_TEXTURES.with(|retired| retired.borrow_mut().push(texture));
            }
            Some(Picture::Image { image, .. }) => retire_image(image),
            #[cfg(target_os = "linux")]
            Some(Picture::WgpuTexture { .. }) => {}
            Some(Picture::Gpu(_)) | None => {}
        }
    }

    /// Keeps the page's frames off screen while `held`.
    pub(crate) fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    /// Keeps the picture as it is, taking no new frames, while `frozen`. True when that changed.
    pub(crate) fn set_frozen(&mut self, frozen: bool) -> bool {
        let changed = self.frozen != frozen;
        self.frozen = frozen;
        changed
    }

    /// Tells the page whether it has the keyboard, when that changed.
    pub(crate) fn sync_focus(&mut self, focused: bool) {
        // A page hidden while it had the keyboard was blurred (`CefBrowser::set_visible`) behind
        // the element's back; shown again with GPUI's focus still on it, it gets Chromium's back.
        let page_lost_focus = focused
            && self.target.as_ref().is_some_and(|target| {
                !crate::cef::windowless_page_has_focus(::cef::ImplBrowser::identifier(
                    &target.browser,
                ))
            });
        if self.focused == focused && !page_lost_focus {
            return;
        }
        self.focused = focused;
        self.reset_mouse_move_dedup();
        if let Some(target) = self.target.as_ref() {
            if !focused {
                #[cfg(target_os = "macos")]
                {
                    self.last_typed = None;
                }
                #[cfg(target_os = "windows")]
                {
                    self.pending_win_char = None;
                }
                if self.composing.take().is_some() {
                    target.ime_finish();
                }
            }
            target.set_focus(focused);
            if focused {
                target.ask_caret();
            }
        }
    }

    /// Commits any active composition before running a frame edit or text command.
    pub(crate) fn finish_composition_before_command(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.last_typed = None;
        }
        #[cfg(target_os = "windows")]
        {
            self.pending_win_char = None;
        }
        if self.composing.take().is_some()
            && let Some(target) = self.target.as_ref()
        {
            target.ime_finish();
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn note_typed_char(&mut self, text: Option<&str>) {
        self.last_typed = text.map(|text| {
            let utf16_len = text.encode_utf16().count();
            let expected_range = self
                .target
                .as_ref()
                .and_then(|target| target.view.ime().selection_range)
                .map(|(sel, _)| sel.start..(sel.start + utf16_len));
            LastTypedChar {
                text: text.to_string(),
                expected_range,
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn note_typed_char(&mut self, _text: Option<&str>) {}

    #[cfg(target_os = "windows")]
    pub(crate) fn note_pending_win_char(&mut self, pending: Option<PendingWinChar>) {
        self.pending_win_char = pending;
    }

    #[cfg(target_os = "windows")]
    fn take_fresh_pending_win_char(&mut self, browser_id: i32) -> Option<PendingWinChar> {
        self.pending_win_char.take().filter(|pending| {
            pending.browser_id == browser_id && pending.sent_at.elapsed() <= PENDING_WIN_CHAR_TTL
        })
    }

    /// Takes the newest frame from the page's slot into the picture. True when something was
    /// uploaded that shows only on the next drawn frame.
    fn upload(&mut self, window: &mut Window) -> bool {
        let Some(target) = self.target.as_ref() else {
            return false;
        };
        if self.frozen {
            return false;
        }
        let frames = target.view.frames().clone();
        frames.woken_seen();
        #[cfg(target_os = "linux")]
        let whole = !matches!(
            self.picture,
            Some(Picture::Texture { .. } | Picture::WgpuTexture { .. })
        );
        #[cfg(not(target_os = "linux"))]
        let whole = !matches!(self.picture, Some(Picture::Texture { .. }));
        match frames.take(whole) {
            None => false,
            Some(FrameUpdate::Gpu(frame)) => {
                self.retire_picture();
                // A buffer Chromium may still be drawing into is drawn again next frame
                // (`GpuPageFrame::settling`); the slot hands it back on every paint until then.
                let settling = frame.settling();
                self.picture = Some(Picture::Gpu(frame));
                settling
            }
            Some(FrameUpdate::Cpu { frame, dirty }) => self.upload_cpu(frame, dirty, window),
        }
    }

    fn upload_cpu(
        &mut self,
        frame: CpuPageFrame,
        dirty: Option<Vec<FrameRect>>,
        window: &mut Window,
    ) -> bool {
        let stride = frame.width * 4;
        if let Some(Picture::Texture {
            texture,
            width,
            height,
        }) = self.picture.as_ref()
            && (*width, *height) == (frame.width, frame.height)
        {
            let texture = *texture;
            let rects = dirty.unwrap_or_else(|| {
                vec![FrameRect {
                    x: 0,
                    y: 0,
                    width: frame.width,
                    height: frame.height,
                }]
            });
            let mut uploaded = false;
            for rect in rects {
                if rect.width == 0 || rect.height == 0 {
                    continue;
                }
                let start = (rect.y * stride + rect.x * 4) as usize;
                let region = Bounds::new(
                    point(DevicePixels(rect.x as i32), DevicePixels(rect.y as i32)),
                    size(
                        DevicePixels(rect.width as i32),
                        DevicePixels(rect.height as i32),
                    ),
                );
                match window.update_dynamic_texture(texture, region, &frame.bgra[start..], stride) {
                    Ok(()) => uploaded = true,
                    // The platform still holds earlier uploads; take the whole frame next time.
                    Err(_) => {
                        self.retire_picture();
                        return true;
                    }
                }
            }
            return uploaded;
        }
        #[cfg(target_os = "linux")]
        if self.update_cpu_wgpu(&frame, dirty.as_deref(), window) {
            return false;
        }
        self.retire_picture();
        #[cfg(target_os = "linux")]
        if self.upload_cpu_wgpu(&frame, dirty.as_deref(), window) {
            return false;
        }
        if !NO_DYNAMIC_TEXTURES.load(Ordering::Relaxed) {
            let texture_size = size(
                DevicePixels(frame.width as i32),
                DevicePixels(frame.height as i32),
            );
            match window.create_dynamic_texture(texture_size, &frame.bgra, stride) {
                Ok(texture) => {
                    self.picture = Some(Picture::Texture {
                        texture,
                        width: frame.width,
                        height: frame.height,
                    });
                    return true;
                }
                Err(_) => NO_DYNAMIC_TEXTURES.store(true, Ordering::Relaxed),
            }
        }
        // RenderImage holds BGRA, which is what CEF paints.
        if let Some(buffer) =
            image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra.to_vec())
        {
            self.picture = Some(Picture::Image {
                image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
                width: frame.width,
                height: frame.height,
            });
        }
        false
    }

    /// Uploads dirty rects into an existing Linux `WgpuDynamicTexture` via `queue.write_texture`.
    /// Returns true if the frame was uploaded in place.
    #[cfg(target_os = "linux")]
    fn update_cpu_wgpu(
        &mut self,
        frame: &CpuPageFrame,
        dirty: Option<&[FrameRect]>,
        window: &mut Window,
    ) -> bool {
        let Some(context) = gpui_wgpu::WgpuContext::current() else {
            return false;
        };
        let current_device = Arc::as_ptr(&context.device) as usize;
        let Some(Picture::WgpuTexture {
            texture,
            device,
            width,
            height,
        }) = self.picture.as_ref()
        else {
            return false;
        };
        if *device != current_device || (*width, *height) != (frame.width, frame.height) {
            return false;
        }
        let stride = frame.width * 4;
        let full = [FrameRect {
            x: 0,
            y: 0,
            width: frame.width,
            height: frame.height,
        }];
        let rects = dirty.unwrap_or(&full);
        for rect in rects {
            if rect.width == 0 || rect.height == 0 {
                continue;
            }
            let start = (rect.y * stride + rect.x * 4) as usize;
            let Some(slice) = frame.bgra.get(start..) else {
                return false;
            };
            if texture
                .write_region(
                    point(DevicePixels(rect.x as i32), DevicePixels(rect.y as i32)),
                    size(
                        DevicePixels(rect.width as i32),
                        DevicePixels(rect.height as i32),
                    ),
                    slice,
                    stride,
                )
                .is_err()
            {
                return false;
            }
        }
        texture.refresh(window).is_ok()
    }

    /// Allocates a Linux `WgpuDynamicTexture` and uploads the full CPU frame into it directly,
    /// avoiding per-frame `RenderImage` allocations and sprite-atlas thrashing.
    #[cfg(target_os = "linux")]
    fn upload_cpu_wgpu(
        &mut self,
        frame: &CpuPageFrame,
        _dirty: Option<&[FrameRect]>,
        window: &mut Window,
    ) -> bool {
        let Some(context) = gpui_wgpu::WgpuContext::current() else {
            return false;
        };
        if context.color_texture_format() != gpui_wgpu::wgpu::TextureFormat::Bgra8Unorm {
            return false;
        }
        let texture_size = size(
            DevicePixels(frame.width as i32),
            DevicePixels(frame.height as i32),
        );
        let Ok(texture) = context.create_dynamic_texture(texture_size) else {
            return false;
        };
        let stride = frame.width * 4;
        if texture
            .write_region(
                point(DevicePixels(0), DevicePixels(0)),
                texture_size,
                &frame.bgra,
                stride,
            )
            .is_err()
            || texture.refresh(window).is_err()
        {
            return false;
        }
        self.picture = Some(Picture::WgpuTexture {
            texture,
            device: Arc::as_ptr(&context.device) as usize,
            width: frame.width,
            height: frame.height,
        });
        true
    }
}

impl Drop for PageFrame {
    fn drop(&mut self) {
        self.retire_picture();
    }
}

thread_local! {
    static RETIRED_IMAGES: RefCell<Vec<Arc<RenderImage>>> = const { RefCell::new(Vec::new()) };
}

fn retire_image(image: Arc<RenderImage>) {
    RETIRED_IMAGES.with(|retired| retired.borrow_mut().push(image));
}

/// Removes pictures dropped since the last paint.
fn sweep_retired(window: &mut Window, cx: &mut App) {
    for texture in RETIRED_TEXTURES.with(|retired| std::mem::take(&mut *retired.borrow_mut())) {
        window.remove_dynamic_texture(texture);
    }
    for image in RETIRED_IMAGES.with(|retired| std::mem::take(&mut *retired.borrow_mut())) {
        cx.drop_image(image, Some(window));
    }
}

/// Drops pictures retired outside a paint (for example, when a hidden windowless page evicts its
/// retained texture while no windowless page is visible to run `sweep_retired`).
pub(crate) fn sweep_retired_without_window(cx: &mut App) {
    for texture in RETIRED_TEXTURES.with(|retired| std::mem::take(&mut *retired.borrow_mut())) {
        texture.remove();
    }
    for image in RETIRED_IMAGES.with(|retired| std::mem::take(&mut *retired.borrow_mut())) {
        cx.drop_image(image, None);
    }
}

/// What the owner of a page element hears from it.
#[derive(Clone, Default)]
pub(crate) struct PageFrameHooks {
    /// A button went down on the page (after it took focus).
    pub(crate) on_press: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

/// Runs `attempt` until it reaches the app, for a task that tells an element about its page.
/// False when it never did (the element or its window is gone).
///
/// CDXC:CefRuntime 2026-12-09 WHY:
/// A foreground task can be polled while an app update is still running (a nested run loop such as a macOS live resize), and then every update from it fails with "RefCell already borrowed". The page's frame and event tasks used to stop for good on the first failure, so the page stopped drawing; they try again a frame later instead.
pub(crate) async fn retry_while_app_borrowed(
    executor: gpui::BackgroundExecutor,
    mut attempt: impl FnMut() -> bool,
) -> bool {
    for _ in 0..60 {
        if attempt() {
            return true;
        }
        executor.timer(std::time::Duration::from_millis(16)).await;
    }
    false
}

/// Draws the page's latest frame into `bounds` and hands it the pointer, its cursor and the
/// input method. Call from the element's paint.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_page_frame(
    frame: &SharedPageFrame,
    bounds: Bounds<Pixels>,
    hitbox: &Hitbox,
    corner_radii: Corners<Pixels>,
    focus: &FocusHandle,
    hooks: PageFrameHooks,
    window: &mut Window,
    cx: &mut App,
) {
    sweep_retired(window, cx);
    super::page_keys::note_page_focus_handle(focus, frame);
    let focused = focus.is_focused(window);
    let (target, cursor, needs_frame, awaiting_frame) = {
        let mut state = frame.borrow_mut();
        if state.bounds != bounds {
            state.bounds = bounds;
            state.reset_mouse_move_dedup();
        }
        state.sync_focus(focused);
        if state.file_drag.is_some() && !cx.has_active_drag() {
            state.file_drag = None;
            state.reset_mouse_move_dedup();
            if let Some(target) = state.target.as_ref() {
                target.file_drag_leave();
            }
        }
        let needs_frame = state.upload(window);
        if !state.held
            && bounds.size.width > px(0.0)
            && bounds.size.height > px(0.0)
            && let Some(target) = state.target.as_ref()
        {
            target.view.note_shown();
        }
        (
            state.target.clone(),
            state
                .target
                .as_ref()
                .map_or(CursorStyle::Arrow, |target| target.view.cursor()),
            needs_frame,
            state.awaiting_frame(),
        )
    };
    paint_picture(frame, bounds, corner_radii, window);
    let Some(target) = target else {
        if needs_frame {
            window.request_animation_frame();
        }
        return;
    };
    target
        .view
        .frame_rate()
        .note_gpui_paint(target.browser_id());
    let rate = target.view.frame_rate();
    let keep_pumping = if rate.external_begin_frame() {
        rate.tick_external_begin_frame(
            &target.browser,
            page_refresh_interval(window, cx),
            target.view.frames().latest_is_gpu(),
            awaiting_frame,
        )
    } else {
        rate.follow(
            &target.browser,
            rate.display_frame_rate(
                page_refresh_interval(window, cx),
                target.view.frames().latest_is_gpu(),
            ),
        );
        false
    };
    if needs_frame || keep_pumping {
        window.request_animation_frame();
    }
    if focused && target.view.take_ime_bounds_changed() {
        window.invalidate_character_coordinates();
    }
    window.set_cursor_style(cursor, hitbox);
    window.handle_input(
        focus,
        PageInputHandler {
            frame: frame.clone(),
        },
        cx,
    );
    register_pointer(
        frame,
        target,
        bounds,
        hitbox,
        focus,
        hooks,
        window.current_view(),
        window,
    );
}

/// The time between refreshes of the display `window` is on. GPUI knows it on macOS, Windows and
/// Wayland; its X11 backend does not (one X screen spans every monitor), so Linux asks XRandR.
fn page_refresh_interval(window: &Window, cx: &App) -> Option<std::time::Duration> {
    let interval = window.refresh_interval(cx);
    #[cfg(target_os = "linux")]
    let interval = interval.or_else(|| {
        let handle = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            raw_window_handle::RawWindowHandle::Xcb(handle) => {
                cef::x11_window_refresh_interval(handle.window.get())
            }
            raw_window_handle::RawWindowHandle::Xlib(handle) => {
                cef::x11_window_refresh_interval(handle.window as u32)
            }
            _ => None,
        }
    });
    interval
}

/// Where a stretch of the element shows a picture along one axis: what of it, and the whole
/// picture's place.
struct Stretch {
    shows: (Pixels, Pixels),
    picture: (Pixels, Pixels),
}

/// Place the picture at its original scale. Each exposed margin samples only the outer half
/// pixel of the picture on that side.
fn stretches(
    start: Pixels,
    long: Pixels,
    room: Pixels,
    pixels: u32,
    centred: bool,
) -> Vec<Stretch> {
    let difference = room - long;
    let before = if centred { difference / 2.0 } else { px(0.0) };
    let mut stretches = vec![Stretch {
        shows: (start + before.max(px(0.0)), long.min(room)),
        picture: (start + before, long),
    }];
    let widen = |margin: Pixels| margin * (2.0 * pixels as f32);
    if before > px(0.0) {
        stretches.push(Stretch {
            shows: (start, before),
            picture: (start, widen(before)),
        });
    }
    let after = difference - before;
    if after > px(0.0) {
        let widened = widen(after);
        stretches.push(Stretch {
            shows: (start + room - after, after),
            picture: (start + room - widened, widened),
        });
    }
    stretches
}

fn paint_picture(
    frame: &SharedPageFrame,
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    window: &mut Window,
) {
    let mut state = frame.borrow_mut();
    if state.held {
        return;
    }
    let Some((width, height)) = state.picture.as_ref().map(Picture::size) else {
        return;
    };
    let scale = window.scale_factor();
    let frame_size = size(px(width as f32 / scale), px(height as f32 / scale));
    // A frame for an older size draws at its own size (a live resize); a matching one fills the
    // element exactly. Until one has matched, none is drawn.
    let close = (frame_size.width - bounds.size.width).abs() < px(1.0)
        && (frame_size.height - bounds.size.height).abs() < px(1.0);
    if close {
        state.matched = true;
        state.follows_width = false;
    } else if !state.matched {
        return;
    }
    let late = state.follows_width;
    let draws = if close {
        vec![(bounds, bounds, corner_radii)]
    } else if late {
        let (at, room) = (bounds.origin, bounds.size);
        let across = stretches(at.x, frame_size.width, room.width, width, true);
        let down = stretches(at.y, frame_size.height, room.height, height, false);
        let part =
            |x: (Pixels, Pixels), y: (Pixels, Pixels)| Bounds::new(point(x.0, y.0), size(x.1, y.1));
        down.iter()
            .flat_map(|y| {
                across.iter().map(move |x| {
                    let (shows, picture) = (part(x.shows, y.shows), part(x.picture, y.picture));
                    (shows, picture, Corners::default())
                })
            })
            .collect()
    } else {
        let mut origin = bounds.origin;
        if state.in_middle {
            origin.x += (bounds.size.width - frame_size.width) / 2.0;
        }
        let place = Bounds::new(origin, frame_size);
        vec![(bounds, place, Corners::default())]
    };
    let Some(picture) = state.picture.as_ref() else {
        return;
    };
    for (shows, place, corners) in draws {
        window.with_content_mask(Some(gpui::ContentMask { bounds: shows }), |window| {
            let painted = match picture {
                Picture::Texture { texture, .. } => {
                    window.paint_dynamic_texture_with_corners(place, *texture, corners)
                }
                #[cfg(target_os = "linux")]
                Picture::WgpuTexture { texture, .. } => {
                    texture.paint_with_corners(window, place, corners)
                }
                Picture::Image { image, .. } => {
                    window.paint_image(place, place, corners, image.clone(), 0, false)
                }
                Picture::Gpu(gpu) => gpu.paint(window, place, corners),
            };
            if let Err(error) = painted {
                log::debug!("windowless page: frame not drawn: {error:#}");
            }
        });
    }
}

/// How many of the page's DIPs one point of the window is: a web page does not grow with the app's
/// zoom (`app_zoom::page_place`), a chat extension's slot does.
fn page_dips_per_point(target: &PageTarget, window: &Window) -> f32 {
    let (_, _, page_scale) = target.view.size();
    window.scale_factor() / page_scale
}

/// The page's own coordinates (DIPs from its top-left corner) for a window position.
fn page_point(
    target: &PageTarget,
    window: &Window,
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
) -> (i32, i32) {
    let (x, y) = page_point_f32(target, window, bounds, position);
    (x.round() as i32, y.round() as i32)
}

/// Exact floating-point DIP coordinates relative to the page's top-left corner, for
/// `SendWheelEvent`.
fn page_point_f32(
    target: &PageTarget,
    window: &Window,
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
) -> (f32, f32) {
    let dips = page_dips_per_point(target, window);
    (
        (position.x - bounds.origin.x).as_f32() * dips,
        (position.y - bounds.origin.y).as_f32() * dips,
    )
}

fn offscreen_button(button: MouseButton) -> Option<OffscreenMouseButton> {
    match button {
        MouseButton::Left => Some(OffscreenMouseButton::Left),
        MouseButton::Middle => Some(OffscreenMouseButton::Middle),
        MouseButton::Right => Some(OffscreenMouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

fn register_pointer(
    frame: &SharedPageFrame,
    target: PageTarget,
    bounds: Bounds<Pixels>,
    hitbox: &Hitbox,
    focus: &FocusHandle,
    hooks: PageFrameHooks,
    view: gpui::EntityId,
    window: &mut Window,
) {
    {
        let frame = frame.clone();
        let target = target.clone();
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let hovered = hitbox.is_hovered(window);
            let mut state = frame.borrow_mut();
            let (x, y) = page_point(&target, window, bounds, event.position);
            let modifiers = cef::offscreen_modifiers(&event.modifiers, state.pressed);
            if target.view.with_drag(|drag| drag.is_some()) {
                // A drag the page started: the page is its own drop target until the button
                // comes up.
                state.reset_mouse_move_dedup();
                target.page_drag_move(&target.view, x, y, modifiers);
                target.note_interaction();
                if target.draws_on_input() {
                    cx.notify(view);
                }
                return;
            }
            // Files from the system are being dragged (handled by `page_file_drops`).
            if state.file_drag.is_some() || (cx.has_active_drag() && state.pressed.is_none()) {
                state.reset_mouse_move_dedup();
                return;
            }
            if state.pressed.is_some() {
                state.reset_mouse_move_dedup();
                target.mouse_move(x, y, modifiers, false);
                target.note_interaction();
                if target.draws_on_input() {
                    cx.notify(view);
                }
            } else if hovered {
                if !state.hovered {
                    state.reset_mouse_move_dedup();
                }
                let move_key = (x, y, modifiers, false);
                if state.last_mouse_move != Some(move_key) {
                    state.last_mouse_move = Some(move_key);
                    target.mouse_move(x, y, modifiers, false);
                    target.note_hover();
                    if target.draws_on_input() {
                        cx.notify(view);
                    }
                }
            } else if state.hovered {
                state.reset_mouse_move_dedup();
                state.scroll.let_go(&target, (x as f32, y as f32));
                target.mouse_move(x, y, modifiers, true);
                target.note_hover();
                if target.draws_on_input() {
                    cx.notify(view);
                }
            }
            state.hovered = hovered;
        });
    }
    {
        let frame = frame.clone();
        let target = target.clone();
        let hitbox = hitbox.clone();
        let focus = focus.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let Some(button) = offscreen_button(event.button) else {
                return;
            };
            // A click focuses the page, as in a browser.
            window.focus(&focus, cx);
            {
                let mut state = frame.borrow_mut();
                /*
                CDXC:FocusRouting 2026-12-09 WHY:
                Chromium's focus is given again before every press, not only when GPUI's focus changes: a navigation swaps the page's renderer for one that starts unfocused while the element keeps GPUI's focus, and a press into an unfocused page only focused it, so a `<select>` on a Live page loaded by its URL in the Browser opened on the second click.
                */
                state.focused = true;
                state.reset_mouse_move_dedup();
                #[cfg(target_os = "macos")]
                {
                    state.last_typed = None;
                }
                #[cfg(target_os = "windows")]
                {
                    state.pending_win_char = None;
                }
                if state.composing.take().is_some() {
                    target.ime_finish();
                }
                target.set_focus(true);
                let (x, y) = page_point(&target, window, bounds, event.position);
                if button == OffscreenMouseButton::Left {
                    state.last_click_point = Some((x, y));
                }
                let modifiers = cef::offscreen_modifiers(&event.modifiers, None);
                target.mouse_click(x, y, button, false, event.click_count as i32, modifiers);
                target.note_interaction();
                if target.draws_on_input() {
                    cx.notify(view);
                }
                state.pressed = Some(button);
                state.tooltip.dismiss();
                state.click_count = event.click_count as i32;
            }
            if let Some(on_press) = hooks.on_press.as_ref() {
                on_press(window, cx);
            }
            cx.stop_propagation();
        });
    }
    {
        let frame = frame.clone();
        let target = target.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let Some(button) = offscreen_button(event.button) else {
                return;
            };
            let mut state = frame.borrow_mut();
            if state.pressed != Some(button) {
                return;
            }
            state.pressed = None;
            state.reset_mouse_move_dedup();
            let (x, y) = page_point(&target, window, bounds, event.position);
            let modifiers = cef::offscreen_modifiers(&event.modifiers, None);
            if target.view.with_drag(|drag| drag.is_some()) {
                target.page_drag_end(&target.view, x, y, modifiers);
                target.note_interaction();
                if target.draws_on_input() {
                    cx.notify(view);
                }
                return;
            }
            target.mouse_click(x, y, button, true, state.click_count, modifiers);
            target.ask_caret();
            target.note_interaction();
            if target.draws_on_input() {
                cx.notify(view);
            }
        });
    }
    {
        let frame = frame.clone();
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                return;
            }
            {
                let mut state = frame.borrow_mut();
                state.reset_mouse_move_dedup();
                state.tooltip.dismiss();
            }
            let (x, y) = page_point_f32(&target, window, bounds, event.position);
            let (screen_origin_x, screen_origin_y) = target.view.screen_origin();
            let modifiers = cef::offscreen_modifiers(&event.modifiers, None);
            // A trackpad's pixel deltas scroll by exact floating-point DIPs; a discrete wheel's
            // lines scale by 40 DIPs per notch (Chromium's standard line height).
            const PIXELS_PER_TICK: f32 = 40.0;
            let (delta_x, delta_y, wheel_ticks_x, wheel_ticks_y, precise) = match event.delta {
                ScrollDelta::Pixels(delta) => {
                    let dips = page_dips_per_point(&target, window);
                    let dx = delta.x.as_f32() * dips;
                    let dy = delta.y.as_f32() * dips;
                    (dx, dy, dx / PIXELS_PER_TICK, dy / PIXELS_PER_TICK, true)
                }
                ScrollDelta::Lines(lines) => (
                    lines.x * PIXELS_PER_TICK,
                    lines.y * PIXELS_PER_TICK,
                    lines.x,
                    lines.y,
                    false,
                ),
            };
            if !precise || event.touch_phase == TouchPhase::Started {
                frame.borrow_mut().scroll.let_go(&target, (x, y));
            }
            let (scroll_phase, momentum_phase) =
                if let Some((raw_phase, raw_momentum)) = cef::current_scroll_wheel_phases() {
                    (
                        OffscreenWheelPhase::from_macos_nsevent_phase(raw_phase, false),
                        OffscreenWheelPhase::from_macos_nsevent_phase(raw_momentum, true),
                    )
                } else if precise {
                    let still = (delta_x, delta_y) == (0.0, 0.0);
                    frame.borrow_mut().scroll.next(event.touch_phase, still)
                } else {
                    (OffscreenWheelPhase::None, OffscreenWheelPhase::None)
                };
            target.mouse_wheel(&OffscreenWheelEvent {
                x,
                y,
                screen_x: screen_origin_x as f32 + x,
                screen_y: screen_origin_y as f32 + y,
                delta_x,
                delta_y,
                wheel_ticks_x,
                wheel_ticks_y,
                modifiers,
                precise,
                phase: scroll_phase,
                momentum_phase,
            });
            target.note_interaction();
            if target.draws_on_input() {
                cx.notify(view);
            }
            cx.stop_propagation();
        });
    }
}

/// `window` and the monitor it is on, for its pages' `window.screen`.
pub(super) fn host_display(window: &Window, cx: &App) -> Option<cef::shell::HostDisplay> {
    let display = window.display(cx)?;
    let rect = |b: Bounds<Pixels>| {
        // In the display's points, as the page itself (`app_zoom::page_place`).
        let dips =
            |length: Pixels| crate::app::app_zoom::system_points(length.as_f32()).round() as i32;
        (
            dips(b.origin.x),
            dips(b.origin.y),
            dips(b.size.width),
            dips(b.size.height),
        )
    };
    Some(cef::shell::HostDisplay {
        window: rect(window.bounds()),
        screen: rect(display.bounds()),
        work_area: rect(display.visible_bounds()),
    })
}

pub(crate) fn page_key_up(frame: &SharedPageFrame, event: &KeyUpEvent) {
    if event.keystroke.key.is_empty() {
        return;
    }
    let state = frame.borrow();
    if let Some(target) = state.target.as_ref() {
        for key in cef::offscreen_key_events(&event.keystroke, false) {
            target.key(&key);
        }
        target.ask_caret();
    }
}

/// Lets a trackpad pinch reach the page as Chromium's own pinch does: a Control wheel, which
/// pages that zoom themselves (Excalidraw, maps) read as zoom.
pub(crate) fn page_pinch<E>(element: E, frame: &SharedPageFrame) -> E
where
    E: gpui::InteractiveElement,
{
    let frame = frame.clone();
    element.on_pinch(move |event, window, cx| {
        let (bounds, target) = {
            let mut state = frame.borrow_mut();
            state.reset_mouse_move_dedup();
            let Some(target) = state.target.clone() else {
                return;
            };
            (state.bounds, target)
        };
        let (x, y) = page_point_f32(&target, window, bounds, event.position);
        let (screen_origin_x, screen_origin_y) = target.view.screen_origin();
        let mut modifiers = event.modifiers;
        modifiers.control = true;
        let modifiers = cef::offscreen_modifiers(&modifiers, None);
        let delta_y = event.delta * 100.0;
        target.mouse_wheel(&OffscreenWheelEvent {
            x,
            y,
            screen_x: screen_origin_x as f32 + x,
            screen_y: screen_origin_y as f32 + y,
            delta_x: 0.0,
            delta_y,
            wheel_ticks_x: 0.0,
            wheel_ticks_y: delta_y / 40.0,
            modifiers,
            precise: true,
            phase: OffscreenWheelPhase::None,
            momentum_phase: OffscreenWheelPhase::None,
        });
        target.note_interaction();
        if target.draws_on_input() {
            target.view.frames().wake();
        }
        cx.stop_propagation();
    })
}

/// Lets files dragged in from the system drop on the page (CEF's drag target).
pub(crate) fn page_file_drops<E>(element: E, frame: &SharedPageFrame) -> E
where
    E: gpui::InteractiveElement,
{
    let moved = frame.clone();
    let dropped = frame.clone();
    element
        .on_drag_move::<ExternalPaths>(move |event, window, cx| {
            let position = event.event.position;
            let inside = event.bounds.contains(&position);
            let mut state = moved.borrow_mut();
            state.reset_mouse_move_dedup();
            let bounds = state.bounds;
            let entered = state.file_drag.is_some();
            let Some(target) = state.target.clone() else {
                return;
            };
            let (x, y) = page_point(&target, window, bounds, position);
            let modifiers = cef::offscreen_modifiers(&event.event.modifiers, None);
            match (entered, inside) {
                (false, true) => {
                    target.file_drag_enter(event.drag(cx).paths(), x, y, modifiers);
                    target.file_drag_over(x, y, modifiers);
                    state.file_drag = Some(position);
                }
                (true, true) => {
                    target.file_drag_over(x, y, modifiers);
                    state.file_drag = Some(position);
                }
                (true, false) => {
                    target.file_drag_leave();
                    state.file_drag = None;
                }
                (false, false) => {}
            }
        })
        .on_drop::<ExternalPaths>(move |_, window, _| {
            let mut state = dropped.borrow_mut();
            state.reset_mouse_move_dedup();
            let bounds = state.bounds;
            let (Some(position), Some(target)) = (state.file_drag.take(), state.target.clone())
            else {
                return;
            };
            let (x, y) = page_point(&target, window, bounds, position);
            target.file_drag_drop(x, y, 0);
        })
}

/// The page's side of the platform's text input: what an input method composes goes to the page
/// as a composition, what it commits as text. Positions come from the page's IME boxes and caret.
struct PageInputHandler {
    frame: SharedPageFrame,
}

impl gpui::InputHandler for PageInputHandler {
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<UTF16Selection> {
        let state = self.frame.borrow();
        if let Some(composing) = state.composing.as_ref() {
            let start = composing.start + composing.selection.start;
            let end = composing.start + composing.selection.end;
            return Some(UTF16Selection {
                range: start..end,
                reversed: false,
            });
        }
        if let Some(target) = state.target.as_ref()
            && let Some((range, reversed)) = target.view.ime().selection_range
        {
            return Some(UTF16Selection { range, reversed });
        }
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _window: &mut Window, _cx: &mut App) -> Option<Range<usize>> {
        self.frame
            .borrow()
            .composing
            .as_ref()
            .map(PageComposition::marked_range)
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<String> {
        let state = self.frame.borrow();
        if let Some(composing) = state.composing.as_ref() {
            let marked = composing.marked_range();
            let start = range_utf16.start.clamp(marked.start, marked.end);
            let end = range_utf16.end.clamp(start, marked.end);
            if start < end {
                let units: Vec<u16> = composing.text.encode_utf16().collect();
                *adjusted_range = Some(start..end);
                return String::from_utf16(&units[(start - marked.start)..(end - marked.start)])
                    .ok();
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(last_typed) = state.last_typed.as_ref()
            && let Some(target) = state.target.as_ref()
            && let Some((selection, _)) = target.view.ime().selection_range
        {
            let units: Vec<u16> = last_typed.text.encode_utf16().collect();
            let confirmed_range = match last_typed.expected_range.as_ref() {
                Some(expected) => (selection.start == expected.end
                    && selection.end == expected.end)
                    .then(|| expected.clone()),
                None => (selection.end >= units.len())
                    .then(|| (selection.end - units.len())..selection.end),
            };
            if let Some(base_range) = confirmed_range
                && range_utf16.start >= base_range.start
                && range_utf16.end <= base_range.end
                && range_utf16.start < range_utf16.end
            {
                *adjusted_range = Some(range_utf16.clone());
                return String::from_utf16(
                    &units[(range_utf16.start - base_range.start)
                        ..(range_utf16.end - base_range.start)],
                )
                .ok();
            }
        }
        None
    }

    fn replace_text_in_range(
        &mut self,
        replacement_range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        #[cfg(target_os = "macos")]
        if !text.is_empty() {
            let units: Vec<u16> = text.encode_utf16().collect();
            if cef::text_is_stray_key_character(&units) {
                return;
            }
        }
        let mut state = self.frame.borrow_mut();
        #[cfg(target_os = "macos")]
        {
            state.last_typed = None;
        }
        let prev_composing = state.composing.take();
        let Some(target) = state.target.clone() else {
            return;
        };

        // Windows: pair `WM_CHAR` from `TranslateMessage` with its preceding `WM_KEYDOWN`
        // `RawKeyDown` so dead keys, AltGr and `keydown` `preventDefault()` match Chrome.
        #[cfg(target_os = "windows")]
        if prev_composing.is_none()
            && replacement_range.is_none()
            && text.encode_utf16().count() == 1
            && let Some(pending) = state.take_fresh_pending_win_char(target.browser_id())
        {
            let unit = text.encode_utf16().next().unwrap_or(0);
            let modifiers = if pending.is_altgr {
                cef::offscreen_altgr_char_modifiers(pending.modifiers)
            } else {
                pending.modifiers
            };
            let event =
                cef::offscreen_char_event(pending.vk, pending.native_key_code, unit, modifiers);
            drop(state);
            target.key(&event);
            target.ask_caret();
            target.wake_for_input();
            return;
        }
        #[cfg(target_os = "windows")]
        {
            state.pending_win_char = None;
        }

        let has_real_selection = target.view.ime().selection_range.is_some();
        let replaces_marked = replacement_range.as_ref().is_none_or(|range| {
            prev_composing
                .as_ref()
                .is_some_and(|comp| *range == comp.marked_range())
        });
        drop(state);

        if text.is_empty() {
            if prev_composing.is_some() && replaces_marked {
                target.ime_cancel();
            } else if has_real_selection && replacement_range.is_some() {
                target.ime_commit("", replacement_range);
            } else {
                return;
            }
        } else {
            let cef_replace = replacement_range.filter(|_| has_real_selection && !replaces_marked);
            target.ime_commit(text, cef_replace);
        }
        target.ask_caret();
        target.wake_for_input();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        let mut state = self.frame.borrow_mut();
        #[cfg(target_os = "macos")]
        {
            state.last_typed = None;
        }
        #[cfg(target_os = "windows")]
        {
            state.pending_win_char = None;
        }
        let Some(target) = state.target.clone() else {
            return;
        };
        if new_text.is_empty() {
            if state.composing.take().is_none() {
                return;
            }
            drop(state);
            target.ime_cancel();
            target.ask_caret();
            target.wake_for_input();
        } else {
            let ime = target.view.ime();
            let has_real_selection = ime.selection_range.is_some();
            let prev_marked = state.composing.as_ref().map(PageComposition::marked_range);
            let start = range_utf16
                .as_ref()
                .map(|range| range.start)
                .or_else(|| state.composing.as_ref().map(|comp| comp.start))
                .or_else(|| ime.selection_range.as_ref().map(|(range, _)| range.start))
                .unwrap_or(0);
            let cef_replace = range_utf16.filter(|range| {
                has_real_selection && prev_marked.as_ref().is_none_or(|marked| marked != range)
            });
            let utf16_len = new_text.encode_utf16().count();
            let selection = new_selected_range.clone().unwrap_or(utf16_len..utf16_len);
            state.composing = Some(PageComposition {
                start,
                text: new_text.to_string(),
                selection,
            });
            drop(state);
            target.ime_set_composition(new_text, cef_replace, new_selected_range);
            target.wake_for_input();
        }
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut App) {
        let mut state = self.frame.borrow_mut();
        if state.composing.take().is_some()
            && let Some(target) = state.target.clone()
        {
            drop(state);
            target.ime_finish();
            target.ask_caret();
            target.wake_for_input();
        }
    }

    /// Where the candidate window, Press-and-Hold accent popup or Emoji picker goes: the composed
    /// character's box on the page, else the caret, else the last click inside the page.
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        _cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let state = self.frame.borrow();
        let target = state.target.as_ref()?;
        let dips = page_dips_per_point(target, window);
        let points = |dip: i32| px(dip as f32 / dips);
        let ime = target.view.ime();
        let comp_start = ime
            .composition_range
            .as_ref()
            .map(|range| range.start)
            .or_else(|| state.composing.as_ref().map(|comp| comp.start))
            .unwrap_or(0);
        let rect = if !ime.character_bounds.is_empty() {
            let rel = range_utf16.start.saturating_sub(comp_start);
            ime.character_bounds
                .get(rel)
                .or_else(|| ime.character_bounds.last())
                .cloned()
        } else {
            None
        }
        .or(ime.caret)
        .or(ime.selection_bounds)
        .or_else(|| {
            let (page_w, page_h, _) = target.view.size();
            state.last_click_point.map(|(x, y)| ::cef::Rect {
                x: x.clamp(0, page_w.max(1)),
                y: y.clamp(0, page_h.max(1)),
                width: 1,
                height: 18,
            })
        })?;
        let origin = state.bounds.origin;
        Some(Bounds::new(
            point(origin.x + points(rect.x), origin.y + points(rect.y)),
            size(points(rect.width.max(1)), points(rect.height.max(1))),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<usize> {
        None
    }

    fn prefers_ime_for_printable_keys(&mut self, _window: &mut Window, _cx: &mut App) -> bool {
        true
    }

    fn prefers_platform_text_input(&mut self, _window: &mut Window, _cx: &mut App) -> bool {
        true
    }
}
