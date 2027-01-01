//! Windowless pages whose frames stay on the GPU: CEF's `OnAcceleratedPaint` hands the page's
//! picture as a GPU buffer, and GPUI draws it without copying pixels through CPU memory. Plugs into
//! the frame slot (frame_slot.rs) as its `AcceleratedPaintHook`, pushing `GpuPageFrame`s.
//!
//! - Linux: a dmabuf (Chromium on Ozone X11 with ANGLE on EGL), imported into GPUI's own wgpu
//!   (Vulkan) device and copied on the GPU into a `WgpuDynamicTexture` before the callback returns
//!   (linux.rs).
//! - macOS: an IOSurface, wrapped as a BGRA `CVPixelBuffer` and drawn with `paint_surface`, which
//!   samples it through Metal's texture cache with no copy at all (macos.rs).
//! - Windows: a Direct3D 11 texture shared by NT handle, opened on GPUI's own Direct3D 11 device
//!   and copied on the GPU into a `DirectXDynamicTexture` before the callback returns
//!   (d3d11.rs).
//!
//! Only for driven pages (`PageFrameRate`): all of them while Windowless web views is on
//! (cef/windowless_pages.rs), and those of an island; the chat extension slots take CPU frames while
//! it is off.
//!
//! CDXC:Browser 2026-12-09 WHY:
//! A CPU frame costs a BGRA copy out of Chromium's GPU process and an upload into GPUI every paint (about 8 MB per 1080p frame, 0.5 GB/s at 60 fps), so pages take Chromium's GPU buffer instead, as opencode-rune does (docs/2026-12-09/chat-extensions/rune-cef-gpui.txt): zero-copy on macOS, one GPU-to-GPU copy on Linux and Windows (CEF takes the dmabuf or shared texture back when the callback returns). CEF calls either `OnPaint` or `OnAcceleratedPaint` for a page's whole life, chosen by `shared_texture_enabled` when it is made, so the choice is made before a page exists. On Linux a 16x16 linear ARGB buffer is allocated with GBM before CEF starts (only then does Chromium get its Vulkan switches), then imported into GPUI's device and read back before the first windowless page is made; an import that fails or reads back all zeros (drivers without dmabuf import, such as some NVIDIA ones, no X server, software Vulkan) keeps every page on CPU frames. A frame that fails later turns GPU frames off for pages made after it and is dropped, and the page it failed on is opened again with CPU frames (app/element/blank_page.rs). `GHOSTEX_CEF_GPU_FRAMES=0` forces CPU frames on every OS.
//! SEE-ALSO: .dependencies/zed crates/gpui_wgpu/src/fast/external_texture.rs (the dmabuf import), crates/gpui_apple/src/metal_renderer.rs `draw_surfaces` (the BGRA surface), docs/2026-12-09/chat-extensions/WINDOWLESS.md (the seam).

#[cfg(target_os = "windows")]
mod d3d11;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use super::{FrameSlot, GpuPageFrame, set_accelerated_paint_hook};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use cef::{AcceleratedPaintInfo, PaintElementType, Rect};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use std::sync::{Arc, Mutex, Weak};

#[cfg(target_os = "windows")]
use d3d11 as platform;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;

/// `GHOSTEX_CEF_GPU_FRAMES=0` (or `off`/`false`/`no`) keeps every windowless page on CPU frames.
fn turned_off_by_environment() -> bool {
    std::env::var("GHOSTEX_CEF_GPU_FRAMES").is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

/// `GHOSTEX_CEF_GPU_FRAMES_TRACE=1`: one stderr line per GPU frame (diagnostics only).
pub(super) fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("GHOSTEX_CEF_GPU_FRAMES_TRACE").is_some())
}

/// Records the DXGI adapter LUID passed to Chromium via `--use-adapter-luid` on Windows.
#[cfg(target_os = "windows")]
pub(crate) fn note_windows_chromium_adapter_luid(luid: (i32, u32)) {
    d3d11::note_chromium_adapter_luid(luid);
}

/// Drops any remaining page GPU resources outside `PAGES` and drains Linux off-thread Vulkan
/// dmabuf ring teardowns before process exit.
pub(crate) fn shutdown() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let retired = {
            let mut pages = PAGES.lock().unwrap_or_else(|poison| poison.into_inner());
            std::mem::take(&mut *pages)
        };
        drop(retired);
    }
    #[cfg(target_os = "linux")]
    gpui_wgpu::shutdown_dmabuf_teardown();
}

/// Whether Chromium's own GPU-process crash limit was turned off this run (Linux GPU frames).
pub(crate) fn crash_limit_disabled() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::crash_limit_disabled()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Stops new windowless pages from asking Chromium for shared GPU textures for the rest of this
/// run.
pub(crate) fn disable_for_new_pages() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let _ = platform::disable_for_new_pages();
    }
}

/// Chromium switches the GPU frame path needs, added before CEF starts (Linux only: ANGLE on EGL).
/// Nothing is added when the path cannot work here.
pub(crate) fn append_command_line_switches(command_line: &mut cef::CommandLine) {
    // With Windowless web views off only the chat extension slots are windowless, and they keep
    // CPU frames: Chromium's GPU switches would change how every windowed page draws too.
    if !crate::cef::windowless_pages() {
        return;
    }
    #[cfg(target_os = "linux")]
    linux::append_command_line_switches(command_line);
    #[cfg(not(target_os = "linux"))]
    let _ = command_line;
}

/// Whether a driven page made now should take GPU frames (`shared_texture_enabled`); installs
/// the frame slot's hook the first time it says yes. Call on the main thread when making a page:
/// Linux probes GPUI's GPU device the first time one exists.
pub(crate) fn install() -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let turned_off = turned_off_by_environment();
        // Linux names its choice while probing (linux.rs); macOS has no probe, so it is named
        // here once, with the first page.
        #[cfg(target_os = "macos")]
        {
            static ANNOUNCED: std::sync::Once = std::sync::Once::new();
            ANNOUNCED.call_once(|| {
                if turned_off {
                    eprintln!("Ghostex: web pages use CPU frames: GHOSTEX_CEF_GPU_FRAMES turns GPU frames off");
                } else {
                    eprintln!("Ghostex: web pages use GPU frames (IOSurface, drawn by Metal with no copy)");
                }
            });
        }
        if turned_off || !platform::available() {
            return false;
        }
        set_accelerated_paint_hook(accelerated_paint);
        true
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// No GPU frame this long after the first page was shown on screen means Chromium is not sending
/// them (its GPU process could not share buffers): pages made after that take CPU frames.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const FIRST_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);

/// A GPU frame arrived and showed something: the path works on this computer.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
static PROVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A page was drawn on screen for the first time (`FrameSlot::note_shown`): arms the first-frame
/// watchdog, measured from now.
///
/// CDXC:Browser 2026-12-09 WHY:
/// The watchdog used to start with the first GPU page made. A page made while its project is off screen paints at 1 fps or not at all, so the watchdog fired and every later page in the session took CPU frames. Only a page on screen at a non-zero size is owed a frame.
pub(crate) fn page_shown() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    if super::accelerated_paint_hook().is_some()
        && !PROVEN.load(std::sync::atomic::Ordering::Acquire)
    {
        start_first_frame_watchdog();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn start_first_frame_watchdog() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("gpu-frames-watchdog".into())
            .spawn(|| {
                std::thread::sleep(FIRST_FRAME_TIMEOUT);
                if !PROVEN.load(std::sync::atomic::Ordering::Acquire)
                    && platform::disable_for_new_pages()
                {
                    eprintln!(
                        "Ghostex: no GPU frame from Chromium within {}s; new web pages use CPU frames",
                        FIRST_FRAME_TIMEOUT.as_secs()
                    );
                }
            });
    });
}

/// Where the page is in a view's picture, in pixels.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[derive(Clone, Copy)]
struct PageInPicture {
    /// The rectangle of the picture the page fills; the rest is black.
    origin: (f32, f32),
    size: (f32, f32),
    /// The page's own size.
    page: (u32, u32),
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl PageInPicture {
    /// CDXC:Browser 2026-12-28 WHY:
    /// While a page changes its size, Chromium hands over pictures still as large as the page was, with the page at its new size squeezed or widened into them between black bars. Drawn as they came, the text of a Live page changed its size for single frames while its window grew. Each is drawn so that the page in it has its own size again.
    fn of(info: &AcceleratedPaintInfo) -> Option<Self> {
        let (content, page) = (&info.extra.content_rect, &info.extra.source_size);
        (info.extra.has_source_size != 0
            && content.width > 0
            && content.height > 0
            && page.width > 0
            && page.height > 0
            && (content.width, content.height) != (page.width, page.height))
            .then_some(Self {
                origin: (content.x as f32, content.y as f32),
                size: (content.width as f32, content.height as f32),
                page: (page.width as u32, page.height as u32),
            })
    }

    /// Where a picture of `picture` pixels goes for the page in it to fill `bounds`.
    fn picture_bounds(
        &self,
        bounds: gpui::Bounds<gpui::Pixels>,
        picture: (u32, u32),
    ) -> gpui::Bounds<gpui::Pixels> {
        let (x, y) = (
            bounds.size.width / self.size.0,
            bounds.size.height / self.size.1,
        );
        gpui::Bounds::new(
            gpui::point(
                bounds.origin.x - x * self.origin.0,
                bounds.origin.y - y * self.origin.1,
            ),
            gpui::size(x * picture.0 as f32, y * picture.1 as f32),
        )
    }
}

/// The page's textures, kept from frame to frame (a new frame is copied into the same texture on
/// Linux) and shared by the frames pushed into its slot.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
struct PageTextures {
    slot: Weak<FrameSlot>,
    frames: Mutex<platform::Frames>,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl PageTextures {
    fn frames(&self) -> std::sync::MutexGuard<'_, platform::Frames> {
        self.frames
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Every live page's textures, found by its slot. Pages are few; dead ones are pruned on each look.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
static PAGES: Mutex<Vec<Arc<PageTextures>>> = Mutex::new(Vec::new());

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn page_textures(slot: &Arc<FrameSlot>) -> Arc<PageTextures> {
    let (page, retired) = {
        let mut pages = PAGES.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut retired = Vec::new();
        let mut idx = 0;
        while idx < pages.len() {
            if pages[idx].slot.strong_count() == 0 {
                retired.push(pages.swap_remove(idx));
            } else {
                idx += 1;
            }
        }
        let page = if let Some(page) = pages
            .iter()
            .find(|page| std::ptr::eq(page.slot.as_ptr(), Arc::as_ptr(slot)))
        {
            page.clone()
        } else {
            let page = Arc::new(PageTextures {
                slot: Arc::downgrade(slot),
                frames: Mutex::new(platform::Frames::default()),
            });
            pages.push(page.clone());
            page
        };
        (page, retired)
    };
    drop(retired);
    page
}

/// Drops any retained GPU popup buffer for `slot` immediately when a popup closes, off-lock.
pub(super) fn clear_popup(slot: &super::FrameSlot) {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let page = {
            let pages = PAGES.lock().unwrap_or_else(|poison| poison.into_inner());
            pages
                .iter()
                .find(|page| std::ptr::eq(page.slot.as_ptr(), slot as *const FrameSlot))
                .cloned()
        };
        if let Some(page) = page {
            let retired = {
                let mut frames = page.frames();
                frames.clear_popup()
            };
            drop(retired);
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let _ = slot;
}

/// Whether `PAGES` currently retains a `PageTextures` entry for `slot`.
pub(super) fn has_entry(slot: &super::FrameSlot) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let pages = PAGES.lock().unwrap_or_else(|poison| poison.into_inner());
        pages
            .iter()
            .any(|page| std::ptr::eq(page.slot.as_ptr(), slot as *const FrameSlot))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = slot;
        false
    }
}

/// Removes `slot`'s `PageTextures` entry from `PAGES` (also pruning dropped slots) and clears its
/// GPU view and popup buffers off-lock. Returns true when an entry for `slot` was removed.
pub(super) fn evict(slot: &super::FrameSlot) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let mut evicted_slot = false;
        let removed: Vec<Arc<PageTextures>> = {
            let mut pages = PAGES.lock().unwrap_or_else(|poison| poison.into_inner());
            let mut removed = Vec::new();
            let mut i = 0;
            while i < pages.len() {
                let is_target = std::ptr::eq(pages[i].slot.as_ptr(), slot as *const FrameSlot);
                if is_target || pages[i].slot.strong_count() == 0 {
                    if is_target {
                        evicted_slot = true;
                    }
                    removed.push(pages.swap_remove(i));
                } else {
                    i += 1;
                }
            }
            removed
        };
        for page in removed {
            let dropped = std::mem::take(&mut *page.frames());
            drop(dropped);
        }
        evicted_slot
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = slot;
        false
    }
}

/// The frame slot's hook: keeps the frame (CEF's buffer is valid only during the call) and pushes
/// a `GpuPageFrame` into the slot.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn accelerated_paint(
    slot: &Arc<FrameSlot>,
    type_: PaintElementType,
    _dirty_rects: Option<&[Rect]>,
    info: &AcceleratedPaintInfo,
) -> bool {
    let popup = type_ == PaintElementType::POPUP;
    if popup && slot.popup_rect().is_none() {
        return false;
    }
    let page = page_textures(slot);
    // The first non-placeholder frame is read back once: a frame that arrives empty is as broken
    // as none. Ignore transient 1x1 frames emitted before the page takes its real viewport size.
    let placeholder = info.extra.coded_size.width <= 1 && info.extra.coded_size.height <= 1;
    let check_visible =
        !popup && !placeholder && !PROVEN.load(std::sync::atomic::Ordering::Acquire);
    let (accepted, retired) = {
        let mut frames = page.frames();
        frames.accept(popup, info, check_visible)
    };
    drop(retired);
    match accepted {
        Ok(size) => {
            if check_visible && !PROVEN.swap(true, std::sync::atomic::Ordering::AcqRel) && trace() {
                eprintln!("[gpu-frames] first GPU frame drew");
            }
            slot.push_gpu(Arc::new(PageFrame {
                page,
                size,
                arrived: std::time::Instant::now(),
            }));
            true
        }
        Err(error) => {
            if platform::disable_for_new_pages() {
                eprintln!("Ghostex: a GPU frame failed; new web pages use CPU frames: {error:#}");
            }
            slot.note_lost_frame();
            false
        }
    }
}

/// What the slot hands the element: the page's current textures.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
struct PageFrame {
    page: Arc<PageTextures>,
    /// The view's size in pixels when this frame came.
    size: (u32, u32),
    /// When Chromium handed the frame over (`platform::SETTLE` runs from here).
    arrived: std::time::Instant,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl GpuPageFrame for PageFrame {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn paint(
        &self,
        window: &mut gpui::Window,
        bounds: gpui::Bounds<gpui::Pixels>,
        corner_radii: gpui::Corners<gpui::Pixels>,
    ) -> anyhow::Result<()> {
        // The popup's rect is in frame pixels; the view's frame fills `bounds`.
        let popup_bounds = self
            .page
            .slot
            .upgrade()
            .and_then(|slot| slot.popup_rect())
            .filter(|_| self.size.0 > 0 && self.size.1 > 0)
            .map(|rect| {
                let scale_x = f32::from(bounds.size.width) / self.size.0 as f32;
                let scale_y = f32::from(bounds.size.height) / self.size.1 as f32;
                gpui::Bounds::new(
                    gpui::point(
                        bounds.origin.x + gpui::px(rect.x as f32 * scale_x),
                        bounds.origin.y + gpui::px(rect.y as f32 * scale_y),
                    ),
                    gpui::size(
                        gpui::px(rect.width as f32 * scale_x),
                        gpui::px(rect.height as f32 * scale_y),
                    ),
                )
            });
        let (result, retired) = {
            let mut frames = self.page.frames();
            let retired = popup_bounds.is_none().then(|| frames.clear_popup());
            let result = frames.paint(window, bounds, corner_radii, popup_bounds);
            (result, retired)
        };
        drop(retired);
        result
    }

    fn settling(&self) -> bool {
        platform::SETTLE.is_some_and(|settle| self.arrived.elapsed() < settle)
    }

    fn read_back(&self) -> Option<super::CpuPageFrame> {
        let (width, height, bgra) = self.page.frames().read_back()?;
        Some(super::CpuPageFrame {
            width,
            height,
            bgra: Arc::new(bgra),
        })
    }
}
