//! Windows GPU frames: Chromium hands each frame as a Direct3D 11 texture shared by NT handle
//! (without a keyed mutex) that is only valid during `OnAcceleratedPaint`, so it is opened on
//! GPUI's own Direct3D 11 device and copied on the GPU into a `DirectXDynamicTexture` before the
//! call returns. GPUI's sprite pipeline then samples that texture like any image. CEF calls back on
//! the main thread (Windows runs CEF's external message pump there), the thread GPUI draws on, so
//! the copy and the draws share one device context in order.
//!
//! CDXC:Browser 2026-12-12 WHY:
//! CPU frames hold Windows windowless pages at half rate on a 240Hz screen (`display_frame_rate` caps CPU frames at 144 or a clean divisor, 240 -> 120, since each one is a full-page copy through CPU memory and an upload). The shared texture is copied once on the GPU instead: measured on a 240Hz screen, 230-240 fps while scrolling against 113-120 with CPU frames, at about 4 ms of CPU per frame against 5. The adapter check (`gpui_windows::shared_textures_supported`) keeps CPU frames when GPUI draws on a different adapter than the default one Chromium's GPU process opens, where the handle cannot be opened.

use anyhow::{Context as _, Result};
use cef::AcceleratedPaintInfo;
use gpui::{Bounds, Corners, DevicePixels, Pixels, Window, point, size};
use gpui_windows::DirectXDynamicTexture;
use std::sync::atomic::{AtomicU8, Ordering};

const UNTESTED: u8 = 0;
const ENABLED: u8 = 1;
const DISABLED: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNTESTED);

/// Frames need no second draw: the copy is on GPUI's queue before `OnAcceleratedPaint` returns,
/// ahead of every draw that samples it.
pub(super) const SETTLE: Option<std::time::Duration> = None;

pub(super) fn available() -> bool {
    match STATE.load(Ordering::Acquire) {
        ENABLED => true,
        UNTESTED => {
            // Needs GPUI's device, which exists once a window was opened; until then, CPU frames
            // and no decision yet.
            let Some(supported) = gpui_windows::shared_textures_supported() else {
                return false;
            };
            match &supported {
                Ok(()) => eprintln!(
                    "Ghostex: web pages use GPU frames (Direct3D 11 shared textures copied on GPUI's device)"
                ),
                Err(error) => eprintln!("Ghostex: web pages use CPU frames: {error:#}"),
            }
            STATE.store(
                if supported.is_ok() { ENABLED } else { DISABLED },
                Ordering::Release,
            );
            supported.is_ok()
        }
        _ => false,
    }
}

/// Returns whether GPU frames were on until now (so the caller logs the change once).
pub(super) fn disable_for_new_pages() -> bool {
    STATE.swap(DISABLED, Ordering::AcqRel) != DISABLED
}

/// One texture per picture: the view, and a `<select>` popup drawn over it.
#[derive(Default)]
struct Target {
    texture: Option<DirectXDynamicTexture>,
    /// Copied into since the last paint: the window must be told before it samples it.
    dirty: bool,
}

impl Target {
    /// Copies the frame in; returns its size in pixels.
    fn accept(&mut self, info: &AcceleratedPaintInfo, check_visible: bool) -> Result<(u32, u32)> {
        anyhow::ensure!(!info.shared_texture_handle.is_null(), "no shared texture");
        let coded = &info.extra.coded_size;
        let visible = &info.extra.visible_rect;
        anyhow::ensure!(coded.width > 0 && coded.height > 0, "empty frame");
        let (x, y, width, height) = if visible.width > 0 && visible.height > 0 {
            (visible.x, visible.y, visible.width, visible.height)
        } else {
            (0, 0, coded.width, coded.height)
        };
        let wanted = size(DevicePixels(width), DevicePixels(height));
        if self
            .texture
            .as_ref()
            .is_none_or(|texture| texture.size() != wanted || !texture.is_current())
        {
            self.texture = None;
            self.texture = Some(DirectXDynamicTexture::new(wanted)?);
        }
        let texture = self.texture.as_ref().context("no texture")?;
        // SAFETY: CEF keeps the NT handle open for the whole callback, and Chromium finished
        // drawing the texture before handing it over.
        unsafe {
            texture.copy_from_shared_handle(
                info.shared_texture_handle,
                Bounds::new(point(DevicePixels(x), DevicePixels(y)), wanted),
            )
        }?;
        if super::trace() {
            eprintln!(
                "[gpu-frames] frame coded={}x{} visible={}x{}+{}+{} format={:?}",
                coded.width, coded.height, width, height, x, y, info.format
            );
        }
        if check_visible {
            let pixels = texture.read_back()?;
            anyhow::ensure!(
                pixels.iter().any(|byte| *byte != 0),
                "Chromium's first GPU frame was empty"
            );
        }
        self.dirty = true;
        Ok((width as u32, height as u32))
    }

    fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
    ) -> Result<bool> {
        let Some(texture) = &self.texture else {
            return Ok(false);
        };
        if std::mem::take(&mut self.dirty) {
            texture.refresh(window)?;
        }
        texture.paint_with_corners(window, bounds, corner_radii)?;
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Frames {
    view: Target,
    popup: Target,
}

impl Frames {
    /// Keeps a frame; returns the view's size in pixels.
    pub(super) fn accept(
        &mut self,
        popup: bool,
        info: &AcceleratedPaintInfo,
        check_visible: bool,
    ) -> Result<(u32, u32)> {
        if popup {
            self.popup.accept(info, false)?;
            self.view
                .texture
                .as_ref()
                .map(|texture| {
                    let size = texture.size();
                    (size.width.0 as u32, size.height.0 as u32)
                })
                .context("a popup before the page's first frame")
        } else {
            self.view.accept(info, check_visible)
        }
    }

    pub(super) fn clear_popup(&mut self) {
        self.popup = Target::default();
    }

    /// Draws the view, then the popup over it.
    pub(super) fn paint(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        popup_bounds: Option<Bounds<Pixels>>,
    ) -> Result<()> {
        anyhow::ensure!(
            self.view.paint(window, bounds, corner_radii)?,
            "no frame to draw"
        );
        if let Some(popup_bounds) = popup_bounds {
            self.popup.paint(window, popup_bounds, Corners::default())?;
        }
        Ok(())
    }

    /// The view's pixels (BGRA, top row first), for a picture of the page.
    pub(super) fn read_back(&self) -> Option<(u32, u32, Vec<u8>)> {
        let texture = self.view.texture.as_ref()?;
        let size = texture.size();
        let pixels = texture
            .read_back()
            .inspect_err(|error| log::warn!("reading a GPU frame back failed: {error:#}"))
            .ok()?;
        Some((size.width.0 as u32, size.height.0 as u32, pixels))
    }
}
