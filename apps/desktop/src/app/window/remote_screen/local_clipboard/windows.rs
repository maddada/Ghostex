//! The Windows clipboard.

use std::time::Duration;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::core::w;

use super::{Found, MAX_PICTURE, MAX_TEXT, as_png, picture_found, text_found};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

/// Changes with every copy.
pub(super) fn mark() -> i64 {
    i64::from(unsafe { GetClipboardSequenceNumber() })
}

struct Open;

impl Open {
    /// One program at a time has the clipboard open, so a busy one is tried again.
    fn new() -> Option<Self> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    fn has(&self, format: u32) -> bool {
        format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0
    }

    fn bytes(&self, format: u32, most: usize) -> Result<Vec<u8>, TooLarge> {
        // The memory stays the clipboard's: it is copied while the clipboard is open and locked.
        unsafe {
            let handle: HANDLE = GetClipboardData(format);
            if handle.is_null() {
                return Ok(Vec::new());
            }
            let size = GlobalSize(handle);
            if size > most {
                return Err(TooLarge);
            }
            let start = GlobalLock(handle).cast::<u8>();
            if start.is_null() {
                return Ok(Vec::new());
            }
            let bytes = std::slice::from_raw_parts(start, size).to_vec();
            GlobalUnlock(handle);
            Ok(bytes)
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

struct TooLarge;

/// A password manager marks its copy with one of these. The others say "not in the history" and
/// "not to my other devices", which is what the shared clipboard would do with it.
fn hidden(open: &Open) -> bool {
    let named = |name| unsafe { RegisterClipboardFormatW(name) };
    if open.has(named(w!("ExcludeClipboardContentFromMonitorProcessing"))) {
        return true;
    }
    [
        named(w!("CanIncludeInClipboardHistory")),
        named(w!("CanUploadToCloudClipboard")),
    ]
    .into_iter()
    .any(|allowed| {
        open.has(allowed)
            && open
                .bytes(allowed, 64)
                .is_ok_and(|allowed| allowed.len() >= 4 && allowed[..4] == [0; 4])
    })
}

/// The HTML in a Windows copy, which follows a header that says at which bytes the document and the
/// copied part of it are. A program that gives no document says -1.
fn document(copy: &[u8]) -> Option<String> {
    let header = String::from_utf8_lossy(&copy[..copy.len().min(1024)]).into_owned();
    let number = |name: &str| -> Option<usize> {
        let rest = &header[header.find(name)? + name.len()..];
        rest.lines().next()?.trim().parse().ok()
    };
    let part = |from: &str, to: &str| copy.get(number(from)?..number(to)?);
    let html = part("StartHTML:", "EndHTML:").or_else(|| part("StartFragment:", "EndFragment:"))?;
    Some(String::from_utf8_lossy(html).into_owned())
}

pub(super) fn read() -> Found {
    let Some(open) = Open::new() else {
        return Found::Nothing;
    };
    if hidden(&open) {
        return Found::Hidden;
    }
    if open.has(CF_HDROP) {
        return Found::Nothing;
    }
    if open.has(CF_UNICODETEXT) {
        // UTF-16 takes up to twice the bytes of the same text in UTF-8.
        return match open.bytes(CF_UNICODETEXT, MAX_TEXT * 2 + 2) {
            Ok(bytes) => {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
                    .take_while(|unit| *unit != 0)
                    .collect();
                let html = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
                let html = open
                    .has(html)
                    .then(|| open.bytes(html, MAX_TEXT).ok())
                    .flatten()
                    .and_then(|copy| document(&copy));
                text_found(String::from_utf16_lossy(&units).replace("\r\n", "\n"), html)
            }
            Err(TooLarge) => Found::TooLarge,
        };
    }
    let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if open.has(png) {
        return match open.bytes(png, MAX_PICTURE) {
            Ok(bytes) => picture_found(bytes),
            Err(TooLarge) => Found::TooLarge,
        };
    }
    if !open.has(CF_DIB) {
        return Found::Nothing;
    }
    // Uncompressed, so far larger than the PNG that goes over: an 8K screen is 128 MB.
    let dib = open.bytes(CF_DIB, 256 << 20);
    drop(open);
    match dib {
        Ok(bytes) => {
            image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(bytes))
                .ok()
                .and_then(|decoder| image::DynamicImage::from_decoder(decoder).ok())
                .and_then(as_png)
                .map_or(Found::Nothing, picture_found)
        }
        Err(TooLarge) => Found::TooLarge,
    }
}
