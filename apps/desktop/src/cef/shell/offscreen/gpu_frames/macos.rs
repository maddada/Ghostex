//! macOS GPU frames: Chromium hands each frame as an IOSurface. It is wrapped as a BGRA
//! `CVPixelBuffer` (which retains the surface) and drawn with `paint_surface`; GPUI's Metal renderer
//! samples it through its CoreVideo texture cache with no copy and keeps the wrapper alive until
//! the GPU finished reading it. As in opencode-rune there is no release signal: Chromium's pool
//! keeps the surface alive while the buffer holds it, and may draw the next frame into it.

use anyhow::{Context as _, Result, bail};
use cef::AcceleratedPaintInfo;
use gpui::{Bounds, Corners, Pixels, Window};
use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreateWithIOSurface, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, kCVPixelFormatType_32BGRA,
    kCVReturnSuccess,
};
use objc2_io_surface::IOSurfaceRef;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use super::PageInPicture;

static DISABLED: AtomicBool = AtomicBool::new(false);

/// How long a new frame is drawn again on every display frame after it came.
///
/// CDXC:Browser 2026-12-09 WHY:
/// Chromium calls `OnAcceleratedPaint` with an IOSurface its GPU process may still be drawing into, and hands no fence. A frame drawn once on arrival therefore showed the surface's older content: a page opened by `ghostex browser open` stayed blank until Reload, and a `<select>` showed the option before the one picked until the next paint. Drawing it again for a short while after it came shows the finished frame, as CPU frames already did with their one extra frame after an upload.
pub(super) const SETTLE: Option<std::time::Duration> = Some(std::time::Duration::from_millis(150));

pub(super) fn available() -> bool {
    !DISABLED.load(Ordering::Acquire)
}

/// Returns whether GPU frames were on until now (so the caller logs the change once).
pub(super) fn disable_for_new_pages() -> bool {
    !DISABLED.swap(true, Ordering::AcqRel)
}

/// A wrapped frame. CoreVideo objects are reference counted and thread safe; the frames are only
/// made and drawn on the main thread.
struct Frame(CFRetained<CVPixelBuffer>);

// SAFETY: CVPixelBuffer is a thread-safe CoreFoundation object.
unsafe impl Send for Frame {}

fn wrap(info: &AcceleratedPaintInfo) -> Result<Frame> {
    let surface = NonNull::new(info.shared_texture_io_surface.cast::<IOSurfaceRef>())
        .context("no IOSurface")?;
    let mut buffer = std::ptr::null_mut();
    // SAFETY: CEF's IOSurface is valid for the callback; the pixel buffer retains it.
    let status = unsafe {
        CVPixelBufferCreateWithIOSurface(None, surface.as_ref(), None, NonNull::from(&mut buffer))
    };
    if status != kCVReturnSuccess {
        bail!("wrapping the IOSurface failed: status {status}");
    }
    let buffer = NonNull::new(buffer).context("no pixel buffer")?;
    // SAFETY: the create call returned a +1 reference.
    let buffer = unsafe { CFRetained::from_raw(buffer) };
    let format = CVPixelBufferGetPixelFormatType(&buffer);
    if format != kCVPixelFormatType_32BGRA {
        bail!("unsupported IOSurface format {format:#x}");
    }
    Ok(Frame(buffer))
}

/// Buffers removed under `PageTextures::frames`, dropped after releasing the lock.
#[derive(Default)]
pub(super) struct Retired {
    _frames: Vec<Frame>,
}

#[derive(Default)]
pub(super) struct Frames {
    view: Option<Frame>,
    /// Set when the page does not fill the view's picture at its own size.
    squeezed: Option<PageInPicture>,
    popup: Option<Frame>,
}

impl Frames {
    /// Keeps a frame; returns the view's size in pixels and any replaced buffer to drop outside
    /// the `frames` lock. `_check_visible`: IOSurfaces are not read back; a frame that comes is
    /// trusted.
    pub(super) fn accept(
        &mut self,
        popup: bool,
        info: &AcceleratedPaintInfo,
        _check_visible: bool,
    ) -> (Result<(u32, u32)>, Retired) {
        let mut retired = Retired::default();
        let result = (|| -> Result<(u32, u32)> {
            let frame = wrap(info)?;
            let old = if popup {
                self.popup.replace(frame)
            } else {
                self.squeezed = PageInPicture::of(info);
                self.view.replace(frame)
            };
            if let Some(old) = old {
                retired._frames.push(old);
            }
            let view = self
                .view
                .as_ref()
                .context("a popup before the page's first frame")?;
            if let Some(squeezed) = self.squeezed {
                return Ok(squeezed.page);
            }
            Ok((
                CVPixelBufferGetWidth(&view.0) as u32,
                CVPixelBufferGetHeight(&view.0) as u32,
            ))
        })();
        (result, retired)
    }

    pub(super) fn clear_popup(&mut self) -> Retired {
        let mut retired = Retired::default();
        if let Some(old) = self.popup.take() {
            retired._frames.push(old);
        }
        retired
    }

    /// Draws the view, then the popup over it. Surfaces have no rounded corners in GPUI, so
    /// `corner_radii` is not applied (the content mask still clips).
    pub(super) fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        _corner_radii: Corners<Pixels>,
        popup_bounds: Option<Bounds<Pixels>>,
    ) -> Result<()> {
        let view = self.view.as_ref().context("no frame to draw")?;
        let picture_bounds = self.squeezed.map_or(bounds, |squeezed| {
            let picture = (
                CVPixelBufferGetWidth(&view.0) as u32,
                CVPixelBufferGetHeight(&view.0) as u32,
            );
            squeezed.picture_bounds(bounds, picture)
        });
        // The bars around a squeezed page stay outside.
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            window.paint_surface(picture_bounds, view.0.clone())
        });
        if let (Some(popup), Some(popup_bounds)) = (&self.popup, popup_bounds) {
            window.paint_surface(popup_bounds, popup.0.clone());
        }
        Ok(())
    }

    /// Pictures of the page come from CPU frames on macOS.
    pub(super) fn read_back(&self) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
}
