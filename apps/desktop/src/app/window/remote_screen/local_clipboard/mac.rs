//! The Mac's clipboard, through native/macos/GpuiLocalClipboard.m.

use std::ffi::c_void;

use super::{Found, MAX_PICTURE, MAX_TEXT, picture_found, text_found};

unsafe extern "C" {
    fn GhostexGpuiLocalClipboardMark() -> i64;
    fn GhostexGpuiLocalClipboardRead(
        max_text: usize,
        max_picture: usize,
        take: extern "C" fn(*mut c_void, *const u8, usize),
        context: *mut c_void,
    ) -> i32;
    fn GhostexGpuiLocalClipboardReadFormatting(
        max_text: usize,
        take: extern "C" fn(*mut c_void, *const u8, usize),
        context: *mut c_void,
    );
}

/// Changes with every copy. Reading it never makes macOS ask.
pub(super) fn mark() -> i64 {
    unsafe { GhostexGpuiLocalClipboardMark() }
}

pub(super) fn read() -> Found {
    extern "C" fn take(context: *mut c_void, bytes: *const u8, length: usize) {
        if context.is_null() || bytes.is_null() {
            return;
        }
        // The shim calls this at most once, before the function it was given to returns.
        let taken = unsafe { &mut *context.cast::<Vec<u8>>() };
        taken.extend_from_slice(unsafe { std::slice::from_raw_parts(bytes, length) });
    }
    let mut taken: Vec<u8> = Vec::new();
    let kind = unsafe {
        GhostexGpuiLocalClipboardRead(
            MAX_TEXT,
            MAX_PICTURE,
            take,
            std::ptr::from_mut(&mut taken).cast(),
        )
    };
    match kind {
        1 => Found::Hidden,
        2 => Found::TooLarge,
        3 => {
            let mut html: Vec<u8> = Vec::new();
            unsafe {
                GhostexGpuiLocalClipboardReadFormatting(
                    MAX_TEXT,
                    take,
                    std::ptr::from_mut(&mut html).cast(),
                );
            }
            let html = String::from_utf8(html).ok();
            text_found(String::from_utf8_lossy(&taken).into_owned(), html)
        }
        4 => picture_found(taken),
        _ => Found::Nothing,
    }
}
