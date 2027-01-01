//! A page's latest frame, handed from Chromium's paint callbacks to the GPUI element that draws it.
//!
//! The slot is latest-wins: a frame pushed before the element drew the previous one replaces it,
//! and only the parts that changed since the element last took a frame are uploaded again (the
//! dirty rects add up until then). Any thread may push; the slot wakes the element through the
//! waker it was given, once per frame the element has not taken yet.
//!
//! Two kinds of frame come in: CPU pixels from `on_paint` (BGRA, top row first) and GPU frames
//! from `on_accelerated_paint` (an IOSurface on macOS, dmabufs on Linux, a D3D11 shared texture on
//! Windows). The GPU path is built in `gpu_frames/` on top of this seam: it installs an
//! `AcceleratedPaintHook` (`set_accelerated_paint_hook`), which turns CEF's paint info into a
//! `GpuPageFrame` and pushes it here with `push_gpu`. Without a hook, pages are made without
//! shared textures and every frame takes the CPU path.
//!
//! CDXC:Browser 2026-12-09 WHY:
//! A slot per page rather than one `RenderImage` per paint: a new picture per frame cost a sprite-atlas tile and a full copy of the page (about 8 MB at 1080p) every time it painted. With the slot, macOS uploads only the dirty rects into one dynamic texture (gpui's `create_dynamic_texture`), and the GPU path can import a frame without any copy.
//! SEE-ALSO: cef/shell/offscreen/render_handler.rs (the producer), app/element/page_frame.rs (the consumer), docs/2026-12-09/chat-extensions/WINDOWLESS.md (the seam for `gpu_frames/`).
use super::*;
use cef::AcceleratedPaintInfo;

/// A dirty rectangle in frame pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl FrameRect {
    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }

    /// `rect` clipped to a `width` x `height` frame; `None` when nothing is left.
    fn clipped(rect: &Rect, width: u32, height: u32) -> Option<Self> {
        let x0 = rect.x.max(0) as u32;
        let y0 = rect.y.max(0) as u32;
        let x1 = ((rect.x + rect.width).max(0) as u32).min(width);
        let y1 = ((rect.y + rect.height).max(0) as u32).min(height);
        (x1 > x0 && y1 > y0).then_some(Self {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }
}

/// CPU pixels: BGRA, top row first, `width * 4` bytes per row. The buffer is shared with the slot
/// (copy-on-write), so taking a frame never copies it; drop it once uploaded so the next paint can
/// write in place.
#[derive(Clone)]
pub struct CpuPageFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<Vec<u8>>,
}

/// A frame that lives on the GPU, made by `gpu_frames/` from CEF's accelerated paint. Dropping it
/// gives the buffer back to Chromium (or to the importer's ring).
pub trait GpuPageFrame: Send + Sync {
    /// The frame's size in pixels.
    fn size(&self) -> (u32, u32);

    /// Draws the frame into `bounds` (window coordinates) with `corner_radii`, during GPUI's paint
    /// phase, on the main thread. An error leaves that frame undrawn (it is logged).
    fn paint(
        &self,
        window: &mut gpui::Window,
        bounds: gpui::Bounds<gpui::Pixels>,
        corner_radii: gpui::Corners<gpui::Pixels>,
    ) -> anyhow::Result<()>;

    /// The frame's pixels, for pictures of the page; `None` when they cannot be read back.
    fn read_back(&self) -> Option<CpuPageFrame> {
        None
    }

    /// The buffer may still be filling on the GPU (Chromium hands it over before its drawing
    /// finished): the element draws it again on the next frames while this says so.
    fn settling(&self) -> bool {
        false
    }
}

/// What the element gets from `FrameSlot::take`.
pub enum FrameUpdate {
    /// New CPU pixels. `dirty` lists what changed since the last take (`None`: all of it, as after
    /// a resize or the first frame).
    Cpu {
        frame: CpuPageFrame,
        dirty: Option<Vec<FrameRect>>,
    },
    /// A new GPU frame.
    Gpu(Arc<dyn GpuPageFrame>),
}

/// More dirty rects than this become their union: uploads per rect stop paying off.
const MAX_DIRTY_RECTS: usize = 16;

#[derive(Default)]
struct SlotState {
    /// The page's view as last painted on the CPU path (a `<select>` popup composited in).
    cpu: Option<CpuPageFrame>,
    /// The view without the popup, so a popup that moves or closes can be painted away.
    view_only: Option<Arc<Vec<u8>>>,
    /// The latest GPU frame, while frames come that way.
    gpu: Option<Arc<dyn GpuPageFrame>>,
    /// Which kind the latest frame was.
    latest_is_gpu: bool,
    /// Everything changed since the last take (`None` with `fresh` set: the whole frame).
    dirty: Vec<FrameRect>,
    whole: bool,
    /// A frame came that the element has not taken.
    fresh: bool,
    /// Where a `<select>` popup draws over the view, in frame pixels.
    popup: Option<Rect>,
    /// The popup's last pixels, painted over each new view frame until it closes.
    popup_pixels: Option<(u32, u32, Vec<u8>)>,
}

/// One page's latest frame. See the module comment.
#[derive(Default)]
pub struct FrameSlot {
    state: Mutex<SlotState>,
    /// A wake is outstanding: the element has not taken the frame that sent it.
    woken: AtomicBool,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Counts the frames pushed, so a reader can tell a new frame came (`generation`).
    pushed: std::sync::atomic::AtomicU64,
    /// An element has drawn the page's area on screen (`note_shown`).
    shown: AtomicBool,
    /// A frame larger than Chromium's 1x1 placeholder came (`drew_page`).
    drew: AtomicBool,
    /// The latest GPU frame could not be drawn, so the page shows an old picture or none
    /// (`note_lost_frame`).
    lost: AtomicBool,
    /// Unpremultiply Chromium's premultiplied BGRA pixels on CPU paints so GPUI's straight-alpha
    /// polychrome sprite shader composites translucent pages without double-darkening.
    unpremultiply_cpu: AtomicBool,
}

impl FrameSlot {
    pub fn set_unpremultiply_cpu(&self, enabled: bool) {
        self.unpremultiply_cpu.store(enabled, Ordering::Release);
    }
    fn state(&self) -> std::sync::MutexGuard<'_, SlotState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Runs `waker` whenever a frame (or anything else the element shows, such as the cursor)
    /// changes; once per change the element has not seen yet. It may run on any thread.
    pub fn set_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        *self
            .waker
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(waker);
    }

    /// Asks the element to draw again (a new frame, a new cursor).
    pub fn wake(&self) {
        if self.woken.swap(true, Ordering::AcqRel) {
            return;
        }
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    /// The element is drawing: the next change wakes it again.
    pub fn woken_seen(&self) {
        self.woken.store(false, Ordering::Release);
    }

    /// An element drew the page's area on screen at a non-zero size. The first time arms the GPU
    /// frame path's first-frame watchdog (`gpu_frames::page_shown`): a hidden page may get no
    /// frame at all, so only a shown one can tell whether Chromium sends GPU frames.
    pub fn note_shown(&self) {
        if !self.shown.swap(true, Ordering::AcqRel) {
            super::gpu_frames::page_shown();
        }
    }

    fn note_drawn(&self, width: u32, height: u32) {
        if width > 1 && height > 1 {
            self.drew.store(true, Ordering::Release);
        }
    }

    /// Whether the page drew a real frame, not only the 1x1 placeholder Chromium sends before it
    /// takes its viewport size (the blank page check, cef/windowless_pages.rs).
    pub fn drew_page(&self) -> bool {
        self.drew.load(Ordering::Acquire)
    }

    /// A frame came that could not be kept (`gpu_frames/`). Wakes the element, whose blank page
    /// check (app/element/blank_page.rs) looks whether the page gets over it.
    pub(super) fn note_lost_frame(&self) {
        self.lost.store(true, Ordering::Release);
        self.wake();
    }

    /// The page has no picture, or none of what it shows now.
    pub fn picture_missing(&self) -> bool {
        !self.drew_page() || self.lost.load(Ordering::Acquire)
    }

    /// Changes with every frame pushed.
    pub fn generation(&self) -> u64 {
        self.pushed.load(Ordering::Relaxed)
    }

    /// A GPU frame from `gpu_frames/` (any thread). Latest wins: an untaken one is dropped.
    pub fn push_gpu(&self, frame: Arc<dyn GpuPageFrame>) {
        self.pushed.fetch_add(1, Ordering::Relaxed);
        let (width, height) = frame.size();
        self.note_drawn(width, height);
        self.lost.store(false, Ordering::Release);
        {
            let mut state = self.state();
            state.gpu = Some(frame);
            state.latest_is_gpu = true;
            state.fresh = true;
        }
        self.wake();
    }

    /// Where a `<select>` popup is drawn over the view, in frame pixels; `None` when it closed.
    /// The GPU path reads it to place the popup's own frame (`popup_rect`). When closing, releases
    /// retained CPU popup/composited buffers and GPU popup textures immediately instead of waiting
    /// for the next view paint.
    pub fn set_popup(&self, popup: Option<Rect>) {
        let closing = popup.is_none();
        let (had_popup, dropped_popup_pixels, dropped_composited) = {
            let mut guard = self.state();
            let state = &mut *guard;
            if closing {
                let prev_popup = state.popup.take();
                let popup_pixels = state.popup_pixels.take();
                let had = prev_popup.is_some() || popup_pixels.is_some();
                let mut old_composited = None;
                let restored_size = if let (Some(view_only), Some(frame)) =
                    (state.view_only.as_ref(), state.cpu.as_mut())
                    && !Arc::ptr_eq(&frame.bgra, view_only)
                    && view_only.len() == frame.width as usize * frame.height as usize * 4
                {
                    old_composited = Some(std::mem::replace(&mut frame.bgra, view_only.clone()));
                    Some((frame.width, frame.height))
                } else {
                    None
                };
                if let Some((width, height)) = restored_size {
                    if let Some(rect) = prev_popup
                        .as_ref()
                        .and_then(|rect| FrameRect::clipped(rect, width, height))
                    {
                        state.note_dirty(rect);
                    } else {
                        state.whole = true;
                        state.dirty.clear();
                    }
                    if !state.latest_is_gpu {
                        state.fresh = true;
                    }
                }
                (had, popup_pixels, old_composited)
            } else {
                state.popup = popup;
                (false, None, None)
            }
        };
        drop(dropped_popup_pixels);
        drop(dropped_composited);
        if closing {
            super::gpu_frames::clear_popup(self);
            if had_popup {
                self.wake();
            }
        }
    }

    pub fn popup_rect(&self) -> Option<Rect> {
        self.state().popup.clone()
    }

    /// CEF's `on_paint`: `buffer` is `width * height * 4` BGRA bytes for the view or the popup.
    pub fn push_cpu_paint(
        &self,
        type_: PaintElementType,
        dirty_rects: Option<&[Rect]>,
        buffer: &[u8],
        width: u32,
        height: u32,
    ) {
        if type_ == PaintElementType::VIEW {
            self.pushed.fetch_add(1, Ordering::Relaxed);
            self.note_drawn(width, height);
        }
        let unpremultiply = self.unpremultiply_cpu.load(Ordering::Acquire);
        let should_wake = {
            let mut state = self.state();
            if type_ == PaintElementType::VIEW {
                state.paint_view(dirty_rects, buffer, width, height, unpremultiply);
                state.latest_is_gpu = false;
                state.fresh = true;
                true
            } else if state.popup.is_some() {
                self.pushed.fetch_add(1, Ordering::Relaxed);
                state.paint_popup(buffer, width, height, unpremultiply);
                state.latest_is_gpu = false;
                state.fresh = true;
                true
            } else {
                false
            }
        };
        if should_wake {
            self.wake();
        }
    }

    /// The frame to draw, when one came since the last take; `whole` asks for the whole CPU frame
    /// (the element lost what it uploaded before).
    /// Whether the latest frame arrived as a shared texture (`frame_rate.rs`).
    pub fn latest_is_gpu(&self) -> bool {
        self.state().latest_is_gpu
    }

    pub fn take(&self, whole: bool) -> Option<FrameUpdate> {
        let mut state = self.state();
        if !state.fresh && !whole {
            return None;
        }
        state.fresh = false;
        if state.latest_is_gpu {
            return state.gpu.clone().map(FrameUpdate::Gpu);
        }
        let frame = state.cpu.clone()?;
        let dirty = (!whole && !state.whole).then(|| std::mem::take(&mut state.dirty));
        state.dirty.clear();
        state.whole = false;
        Some(FrameUpdate::Cpu { frame, dirty })
    }

    /// The latest frame's pixels, for a picture of the page.
    pub fn latest_pixels(&self) -> Option<CpuPageFrame> {
        let state = self.state();
        if state.latest_is_gpu {
            return state.gpu.as_ref().and_then(|frame| frame.read_back());
        }
        state.cpu.clone()
    }

    /// The size of the latest frame, in pixels.
    pub fn latest_size(&self) -> Option<(u32, u32)> {
        let state = self.state();
        if state.latest_is_gpu {
            state.gpu.as_ref().map(|frame| frame.size())
        } else {
            state.cpu.as_ref().map(|frame| (frame.width, frame.height))
        }
    }

    /// Whether this slot (or `gpu_frames`) currently retains a CPU/GPU frame or popup buffer.
    pub fn has_retained_frame(&self) -> bool {
        let has_slot = {
            let state = self.state();
            state.cpu.is_some()
                || state.view_only.is_some()
                || state.gpu.is_some()
                || state.popup_pixels.is_some()
                || state.popup.is_some()
        };
        has_slot || super::gpu_frames::has_entry(self)
    }

    /// Releases retained CPU and GPU frame buffers while keeping the slot live for future paints
    /// (used when a hidden windowless page exceeds the idle eviction timeout). Preserves `drew`,
    /// `shown`, `lost`, and `latest_is_gpu` so `blank_page.rs` never mistakes a normal
    /// post-eviction repaint for a broken GPU page. Clears `woken` while holding the state lock so
    /// subsequent late frames or post-show repaints are never dropped.
    /// Returns true if any CPU/GPU frame or popup buffer was released.
    pub fn evict(&self) -> bool {
        let (had_frame, cpu, view_only, gpu, popup_pixels) = {
            let mut state = self.state();
            let had = state.cpu.is_some()
                || state.view_only.is_some()
                || state.gpu.is_some()
                || state.popup_pixels.is_some()
                || state.popup.is_some();
            let cpu = state.cpu.take();
            let view_only = state.view_only.take();
            let gpu = state.gpu.take();
            let popup_pixels = state.popup_pixels.take();
            state.popup = None;
            state.dirty.clear();
            state.whole = true;
            state.fresh = false;
            self.woken.store(false, Ordering::Release);
            (had, cpu, view_only, gpu, popup_pixels)
        };
        drop(cpu);
        drop(view_only);
        drop(gpu);
        drop(popup_pixels);
        let evicted_gpu = super::gpu_frames::evict(self);
        had_frame || evicted_gpu
    }

    /// Forgets every frame (the page went off screen for good, or is closing).
    pub fn clear(&self) {
        let old = {
            let mut state = self.state();
            let old = std::mem::take(&mut *state);
            self.woken.store(false, Ordering::Release);
            old
        };
        drop(old);
        super::gpu_frames::evict(self);
    }
}

impl SlotState {
    fn note_dirty(&mut self, rect: FrameRect) {
        if self.whole {
            return;
        }
        if self.dirty.len() >= MAX_DIRTY_RECTS {
            let union = self
                .dirty
                .drain(..)
                .fold(rect, |union, rect| union.union(rect));
            self.dirty.push(union);
        } else {
            self.dirty.push(rect);
        }
    }

    fn paint_view(
        &mut self,
        dirty_rects: Option<&[Rect]>,
        buffer: &[u8],
        width: u32,
        height: u32,
        unpremultiply: bool,
    ) {
        let len = width as usize * height as usize * 4;
        let same_size = self
            .cpu
            .as_ref()
            .is_some_and(|frame| frame.width == width && frame.height == height);
        // Drop the previous `self.cpu` reference before `Arc::make_mut(view_only)` when no popup
        // is open so `view_only` keeps `strong_count == 1` and updates in place with zero copy.
        let prev_cpu = if self.popup.is_none() {
            self.cpu = None;
            None
        } else {
            self.cpu.take()
        };
        let view_only = self.view_only.get_or_insert_with(Default::default);
        let rects: Vec<FrameRect> = dirty_rects
            .unwrap_or_default()
            .iter()
            .filter_map(|rect| FrameRect::clipped(rect, width, height))
            .collect();
        if same_size && view_only.len() == len && !rects.is_empty() {
            let target = Arc::make_mut(view_only);
            for rect in &rects {
                copy_rect(target, width, buffer, width, *rect, (rect.x, rect.y));
                if unpremultiply {
                    unpremultiply_bgra_rect(target, width, *rect);
                }
            }
        } else {
            let target = Arc::make_mut(view_only);
            target.clear();
            target.extend_from_slice(&buffer[..len]);
            if unpremultiply {
                unpremultiply_bgra_slice(target);
            }
            self.whole = true;
            self.dirty.clear();
        }
        let view_only = view_only.clone();
        // When no `<select>` popup is open, share `view_only` directly (`Arc::clone`) instead of
        // duplicating the entire BGRA buffer every paint; `composite_popup` uses `Arc::make_mut`
        // to copy-on-write only while a popup is actually shown.
        let bgra = if self.popup.is_none() {
            view_only
        } else {
            let mut bgra = match prev_cpu {
                Some(frame) if same_size => frame.bgra,
                _ => Arc::new(Vec::new()),
            };
            {
                let target = Arc::make_mut(&mut bgra);
                if target.len() != len || self.whole {
                    target.clear();
                    target.extend_from_slice(&view_only);
                } else {
                    for rect in &rects {
                        copy_rect(target, width, &view_only, width, *rect, (rect.x, rect.y));
                    }
                }
            }
            bgra
        };
        for rect in rects {
            self.note_dirty(rect);
        }
        self.cpu = Some(CpuPageFrame {
            width,
            height,
            bgra,
        });
        self.composite_popup();
    }

    fn paint_popup(&mut self, buffer: &[u8], width: u32, height: u32, unpremultiply: bool) {
        if self.popup.is_none() {
            return;
        }
        let len = width as usize * height as usize * 4;
        if buffer.len() < len {
            return;
        }
        let mut pixels = buffer[..len].to_vec();
        if unpremultiply {
            unpremultiply_bgra_slice(&mut pixels);
        }
        self.popup_pixels = Some((width, height, pixels));
        self.composite_popup();
    }

    /// Draws the open popup over the view frame, clipped to it (a list longer than the page is cut
    /// off at its edge).
    fn composite_popup(&mut self) {
        let (Some(popup), Some((popup_width, popup_height, pixels)), Some(frame)) = (
            self.popup.clone(),
            self.popup_pixels.as_ref(),
            self.cpu.as_mut(),
        ) else {
            return;
        };
        let (frame_width, frame_height) = (frame.width, frame.height);
        let target = Arc::make_mut(&mut frame.bgra);
        // Only the part of the popup inside the frame.
        let x0 = popup.x.max(0);
        let y0 = popup.y.max(0);
        let x1 = (popup.x + *popup_width as i32).min(frame_width as i32);
        let y1 = (popup.y + *popup_height as i32).min(frame_height as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let visible = FrameRect {
            x: (x0 - popup.x) as u32,
            y: (y0 - popup.y) as u32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        };
        copy_rect(
            target,
            frame_width,
            pixels,
            *popup_width,
            visible,
            (x0 as u32, y0 as u32),
        );
        self.note_dirty(FrameRect {
            x: x0 as u32,
            y: y0 as u32,
            width: visible.width,
            height: visible.height,
        });
    }
}

/// Copies `rect` of a `source_width`-wide BGRA source into a `target_width`-wide target with its
/// top-left corner at `at`. The caller keeps both inside their buffers.
fn copy_rect(
    target: &mut [u8],
    target_width: u32,
    source: &[u8],
    source_width: u32,
    rect: FrameRect,
    at: (u32, u32),
) {
    let count = rect.width as usize * 4;
    for row in 0..rect.height as usize {
        let source_offset = ((rect.y as usize + row) * source_width as usize + rect.x as usize) * 4;
        let target_offset = ((at.1 as usize + row) * target_width as usize + at.0 as usize) * 4;
        let (Some(from), Some(to)) = (
            source.get(source_offset..source_offset + count),
            target.get_mut(target_offset..target_offset + count),
        ) else {
            return;
        };
        to.copy_from_slice(from);
    }
}

/// Turns CEF's accelerated paint into a `GpuPageFrame` pushed into the page's slot. Returns false
/// when it could not (the frame is dropped; the page paints again on the next change). Called on
/// CEF's UI thread inside `on_accelerated_paint`; `info`'s handles are valid only for the call, so
/// the hook must import or duplicate them before it returns.
pub type AcceleratedPaintHook = fn(
    slot: &Arc<FrameSlot>,
    type_: PaintElementType,
    dirty_rects: Option<&[Rect]>,
    info: &AcceleratedPaintInfo,
) -> bool;

static ACCELERATED_PAINT_HOOK: OnceLock<AcceleratedPaintHook> = OnceLock::new();

/// Installs the GPU frame path (`gpu_frames/`). Pages made from then on ask Chromium for shared
/// textures (`on_accelerated_paint`) instead of CPU pixels; the first hook wins.
pub fn set_accelerated_paint_hook(hook: AcceleratedPaintHook) {
    let _ = ACCELERATED_PAINT_HOOK.set(hook);
}

/// Converts premultiplied BGRA pixels inside `rect` to straight alpha in place.
///
/// CDXC:Extensions 2026-12-30 WHY:
/// Chromium's offscreen renderer emits premultiplied BGRA (`c * a`), whereas GPUI's polychrome
/// sprite shaders (`gpui_wgpu` `fs_poly_sprite`, `gpui_windows` `polychrome_sprite_fragment`,
/// `gpui_apple` `polychrome_sprite_fragment`) expect straight alpha and multiply RGB by alpha
/// again when blending. Without unpremultiplying transparent pages, translucent cards over the
/// app wallpaper darkened (`a^2` instead of `a`). Opaque (`255`) and clear (`0`) pixels skip
/// division completely.
fn unpremultiply_bgra_rect(pixels: &mut [u8], stride_pixels: u32, rect: FrameRect) {
    let row_bytes = rect.width as usize * 4;
    for row in 0..rect.height as usize {
        let offset = ((rect.y as usize + row) * stride_pixels as usize + rect.x as usize) * 4;
        let Some(slice) = pixels.get_mut(offset..offset + row_bytes) else {
            return;
        };
        unpremultiply_bgra_slice(slice);
    }
}

fn unpremultiply_bgra_slice(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3];
        if a != 0 && a != 255 {
            let a32 = a as u32;
            let half = a32 / 2;
            px[0] = (((px[0] as u32) * 255 + half) / a32).min(255) as u8;
            px[1] = (((px[1] as u32) * 255 + half) / a32).min(255) as u8;
            px[2] = (((px[2] as u32) * 255 + half) / a32).min(255) as u8;
        }
    }
}

pub(crate) fn accelerated_paint_hook() -> Option<AcceleratedPaintHook> {
    ACCELERATED_PAINT_HOOK.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpremultiply_bgra_restores_translucent_white_and_preserves_opaque_and_clear() {
        // rgba(255, 255, 255, 31/255) premultiplied -> [31, 31, 31, 31]
        let mut pixels = vec![
            31, 31, 31, 31, // translucent white card (#ffffff1f)
            0, 0, 0, 0, // fully transparent
            10, 20, 30, 255, // fully opaque
            64, 32, 16, 128, // half alpha -> ~128, 64, 32
        ];
        unpremultiply_bgra_slice(&mut pixels);
        assert_eq!(&pixels[0..4], &[255, 255, 255, 31]);
        assert_eq!(&pixels[4..8], &[0, 0, 0, 0]);
        assert_eq!(&pixels[8..12], &[10, 20, 30, 255]);
        assert_eq!(&pixels[12..16], &[128, 64, 32, 128]);
    }
}
