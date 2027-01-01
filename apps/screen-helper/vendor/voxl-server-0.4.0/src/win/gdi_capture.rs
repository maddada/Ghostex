//! Windows GDI (`BitBlt`) screen-capture fallback used when DXGI Desktop Duplication is
//! unavailable (virtual machines, headless virtual monitors, Remote Desktop transitions, or
//! Basic Display Adapter drivers).
//!
//! Uses a single persistent top-down 32-bit BGRA DIB section and compares 64x64 tiles against the
//! previous frame so still screens emit zero damage and zero video frames.

use std::ffi::c_void;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

/// Bounds of the display to capture for GDI: the selected DXGI output if present, or if no DXGI
/// outputs exist at all (virtual/headless displays), the primary Win32 screen metrics.
pub(super) fn display_rect() -> Result<RECT, String> {
    let outs = super::outputs();
    if !outs.is_empty() {
        if let Some(o) = super::output() {
            let r = o.rect();
            if r.right - r.left >= 2 && r.bottom - r.top >= 2 {
                return Ok(r);
            }
        }
        return Err("selected display is not attached".into());
    }
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if w < 2 || h < 2 {
        return Err("no display available for GDI capture".into());
    }
    Ok(RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    })
}

/// Persistent Win32 GDI surface backed by a top-down 32-bit BGRA DIB section.
pub(super) struct GdiSurface {
    screen_dc: HDC,
    mem_dc: HDC,
    bitmap: HBITMAP,
    prev_obj: HGDIOBJ,
    bits: *mut u8,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

impl GdiSurface {
    pub fn open() -> Result<Self, String> {
        let r = display_rect()?;
        let width = (r.right - r.left) as u32;
        let height = (r.bottom - r.top) as u32;
        Self::open_rect(r.left, r.top, width, height)
    }

    pub fn open_rect(left: i32, top: i32, width: u32, height: u32) -> Result<Self, String> {
        if width < 2 || height < 2 {
            return Err(format!("invalid GDI capture size {width}x{height}"));
        }
        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.is_invalid() {
            return Err("GetDC(NULL) failed".into());
        }
        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if mem_dc.is_invalid() {
            unsafe { ReleaseDC(None, screen_dc) };
            return Err("CreateCompatibleDC failed".into());
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative height creates a top-down DIB matching DXGI BGRA row order.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = match unsafe {
            CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        } {
            Ok(bm) if !bm.is_invalid() && !bits.is_null() => bm,
            Ok(bm) => {
                if !bm.is_invalid() {
                    let _ = unsafe { DeleteObject(HGDIOBJ(bm.0)) };
                }
                let _ = unsafe { DeleteDC(mem_dc) };
                unsafe { ReleaseDC(None, screen_dc) };
                return Err("CreateDIBSection returned null pixel buffer".into());
            }
            Err(e) => {
                let _ = unsafe { DeleteDC(mem_dc) };
                unsafe { ReleaseDC(None, screen_dc) };
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };
        let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(bitmap.0)) };
        if prev_obj.is_invalid() {
            let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
            let _ = unsafe { DeleteDC(mem_dc) };
            unsafe { ReleaseDC(None, screen_dc) };
            return Err("SelectObject(DIB) failed".into());
        }
        Ok(GdiSurface {
            screen_dc,
            mem_dc,
            bitmap,
            prev_obj,
            bits: bits.cast::<u8>(),
            left,
            top,
            width,
            height,
        })
    }

    /// Reopens the screen DC after a desktop switch (UAC, lock screen), display rearrangement, or
    /// transient `BitBlt` failure. Releases the old desktop-bound DC *before* switching desktops.
    pub fn refresh_screen_dc(&mut self) -> Result<(), String> {
        if !self.screen_dc.is_invalid() {
            unsafe { ReleaseDC(None, self.screen_dc) };
            self.screen_dc = HDC::default();
        }
        super::follow_input_desktop();
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() {
            return Err("GetDC(NULL) failed on reopen".into());
        }
        self.screen_dc = dc;
        if let Ok(r) = display_rect() {
            if (r.right - r.left) as u32 == self.width && (r.bottom - r.top) as u32 == self.height {
                self.left = r.left;
                self.top = r.top;
            }
        }
        Ok(())
    }

    /// Captures the current screen into the persistent top-down BGRA DIB and returns its pixels.
    pub fn grab(&mut self) -> Result<&[u8], String> {
        if self.screen_dc.is_invalid() {
            return Err("screen DC unavailable".into());
        }
        unsafe {
            BitBlt(
                self.mem_dc,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(self.screen_dc),
                self.left,
                self.top,
                SRCCOPY,
            )
        }
        .map_err(|e| format!("BitBlt failed: {e}"))?;
        let _ = unsafe { GdiFlush() };
        let len = self
            .width
            .checked_mul(self.height)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "GDI buffer size overflow".to_string())? as usize;
        Ok(unsafe { std::slice::from_raw_parts(self.bits, len) })
    }
}

impl Drop for GdiSurface {
    fn drop(&mut self) {
        if !self.mem_dc.is_invalid() {
            if !self.prev_obj.is_invalid() {
                let _ = unsafe { SelectObject(self.mem_dc, self.prev_obj) };
            }
            let _ = unsafe { DeleteDC(self.mem_dc) };
        }
        if !self.bitmap.is_invalid() {
            let _ = unsafe { DeleteObject(HGDIOBJ(self.bitmap.0)) };
        }
        if !self.screen_dc.is_invalid() {
            unsafe { ReleaseDC(None, self.screen_dc) };
        }
    }
}
