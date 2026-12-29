//! Cursor shape tracking and two-way clipboard sync (text and PNG images) on macOS.
//! Clients draw the cursor themselves from the images sent here, as on Linux.

use super::ffi::*;
use crate::hub::{Hub, Out};
use bytes::Bytes;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
#[allow(deprecated)]
use objc2_app_kit::{
    NSAttributedStringAppKitDocumentFormats, NSAttributedStringDocumentFormats,
    NSBitmapImageFileType, NSBitmapImageRep, NSCursor, NSDocumentTypeDocumentAttribute,
    NSHTMLTextDocumentType, NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypePNG,
    NSPasteboardTypeRTF, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{
    NSAttributedString, NSData, NSDictionary, NSRange, NSRect, NSSize, NSString,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

/// Clipboard contents exchanged with clients.
pub enum ClipContent {
    Text(String),
    /// Ghostex: text with its formatting, as HTML.
    Rich {
        text: String,
        html: String,
    },
    /// PNG bytes.
    Image(Vec<u8>),
}

pub struct ClipboardMode {
    pub to_server: bool,
    pub to_client: bool,
}

#[derive(Default)]
struct ClipState {
    /// Pasteboard change count after our own last write (not echoed back to clients).
    own_change: isize,
}

/// Sets the Mac's clipboard; returns once it holds the new contents, so a paste
/// shortcut injected right afterwards pastes them.
#[derive(Clone)]
pub struct ClipboardHandle {
    hub: Arc<Hub>,
    state: Arc<Mutex<ClipState>>,
    to_server: bool,
}

impl ClipboardHandle {
    pub fn set_blocking(&self, content: ClipContent) {
        if !self.to_server {
            return;
        }
        // Ghostex: `NSPasteboard.generalPasteboard` is not thread-safe; keep every read and write
        // serialized on the main queue (`dispatch_main` in lib.rs) inside an autorelease pool.
        let state = &self.state;
        dispatch2::run_on_main(|_| {
            objc2::rc::autoreleasepool(|_| {
                let pb = NSPasteboard::generalPasteboard();
                pb.clearContents();
                match &content {
                    ClipContent::Text(t) => {
                        unsafe {
                            pb.setString_forType(&NSString::from_str(t), NSPasteboardTypeString)
                        };
                    }
                    ClipContent::Rich { text, html } => {
                        unsafe {
                            pb.setString_forType(&NSString::from_str(text), NSPasteboardTypeString);
                            // Without this a Mac app takes the bytes for Latin-1.
                            let html = format!("<meta charset=\"utf-8\">{html}");
                            pb.setString_forType(&NSString::from_str(&html), NSPasteboardTypeHTML);
                        }
                    }
                    ClipContent::Image(png) => {
                        let data = NSData::with_bytes(png);
                        unsafe { pb.setData_forType(Some(&data), NSPasteboardTypePNG) };
                        // Many Mac apps only read TIFF images from the pasteboard.
                        if let Some(tiff) = NSBitmapImageRep::imageRepWithData(&data)
                            .and_then(|rep| rep.TIFFRepresentation())
                        {
                            unsafe { pb.setData_forType(Some(&tiff), NSPasteboardTypeTIFF) };
                        }
                    }
                }
                state.lock().own_change = pb.changeCount();
            });
        });
        self.hub.viewer_copied();
    }
}

fn hash(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

pub fn spawn(
    _display: Option<String>,
    hub: Arc<Hub>,
    mode: ClipboardMode,
) -> Result<ClipboardHandle, String> {
    let state = Arc::new(Mutex::new(ClipState::default()));
    let handle = ClipboardHandle {
        hub: hub.clone(),
        state: state.clone(),
        to_server: mode.to_server,
    };
    if !super::show_cursor() {
        let h = hub.clone();
        std::thread::Builder::new()
            .name("cursor".into())
            .spawn(move || cursor_loop(h))
            .unwrap();
    }
    if mode.to_client {
        std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || clipboard_loop(hub, state))
            .unwrap();
    }
    Ok(handle)
}

/// Whether the system cursor can be read; if not, capture draws it into the video.
#[allow(deprecated)]
pub fn cursor_readable() -> bool {
    NSCursor::currentSystemCursor().is_some()
}

/// Ghostex: a password manager asked other programs to leave its copy alone (nspasteboard.org).
fn has_type(types: &objc2_foundation::NSArray<NSString>, wanted: &NSString) -> bool {
    types.containsObject(wanted)
}

fn hidden_types(types: &objc2_foundation::NSArray<NSString>) -> bool {
    types.iter().any(|kind| {
        matches!(
            kind.to_string().as_str(),
            "org.nspasteboard.ConcealedType"
                | "org.nspasteboard.TransientType"
                | "com.agilebits.onepassword"
        )
    })
}

/// Ghostex: the copied text's formatting as HTML. TextEdit, Pages and other Mac apps offer only
/// RTF, which no other system's apps take.
fn formatted(pb: &NSPasteboard, types: &objc2_foundation::NSArray<NSString>) -> Option<String> {
    if has_type(types, unsafe { NSPasteboardTypeHTML }) {
        if let Some(html) = pb.stringForType(unsafe { NSPasteboardTypeHTML }) {
            return Some(html.to_string());
        }
    }
    if !has_type(types, unsafe { NSPasteboardTypeRTF }) {
        return None;
    }
    let rtf = pb.dataForType(unsafe { NSPasteboardTypeRTF })?;
    unsafe {
        let text = NSAttributedString::initWithRTF_documentAttributes(
            NSAttributedString::alloc(),
            &rtf,
            None,
        )?;
        let kind: &AnyObject = NSHTMLTextDocumentType.as_ref();
        let wanted = NSDictionary::from_slices(&[NSDocumentTypeDocumentAttribute], &[kind]);
        let html = text
            .dataFromRange_documentAttributes_error(NSRange::new(0, text.length()), &wanted)
            .ok()?;
        String::from_utf8(html.to_vec()).ok()
    }
}

enum ReadClipboard {
    Text { text: String, html: Option<String> },
    Picture(Vec<u8>),
}

fn read_clipboard_on_main(seen: &mut isize, state: &Mutex<ClipState>) -> Option<ReadClipboard> {
    dispatch2::run_on_main(|_| {
        objc2::rc::autoreleasepool(|_| unsafe {
            let pb = NSPasteboard::generalPasteboard();
            let n = pb.changeCount();
            if n == *seen {
                return None;
            }
            *seen = n;
            if state.lock().own_change == n {
                return None;
            }
            let types = pb.types()?;
            if hidden_types(&types) {
                return None;
            }
            if has_type(&types, NSPasteboardTypeString) {
                let s = pb.stringForType(NSPasteboardTypeString)?;
                let text = s.to_string();
                if text.is_empty() {
                    return None;
                }
                let html = formatted(&pb, &types);
                // Something else was copied meanwhile, a password maybe: the next look takes it.
                return (pb.changeCount() == n).then_some(ReadClipboard::Text { text, html });
            }
            let png = if has_type(&types, NSPasteboardTypePNG) {
                pb.dataForType(NSPasteboardTypePNG)
            } else if has_type(&types, NSPasteboardTypeTIFF) {
                pb.dataForType(NSPasteboardTypeTIFF).and_then(|tiff| {
                    NSBitmapImageRep::imageRepWithData(&tiff)?.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                })
            } else {
                None
            }?;
            let data = png.to_vec();
            (pb.changeCount() == n).then_some(ReadClipboard::Picture(data))
        })
    })
}

fn clipboard_loop(hub: Arc<Hub>, state: Arc<Mutex<ClipState>>) {
    let mut seen = dispatch2::run_on_main(|_| {
        objc2::rc::autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount())
    });
    loop {
        std::thread::sleep(Duration::from_millis(250));
        match read_clipboard_on_main(&mut seen, &state) {
            Some(ReadClipboard::Text { text, html }) => {
                hub.send_copied_text(&text, html.as_deref());
            }
            Some(ReadClipboard::Picture(data)) => {
                hub.send_copied_picture(&data);
            }
            None => {}
        }
    }
}

/// Polls the system cursor and sends its image whenever the shape changes.
#[allow(deprecated)]
fn cursor_loop(hub: Arc<Hub>) {
    let mut last: Option<u64> = None;
    let mut serial = 0u32;
    loop {
        std::thread::sleep(Duration::from_millis(33));
        if hub.clients.lock().is_empty() {
            continue;
        }
        let scale = super::GEOMETRY.lock().map(|g| g.scale()).unwrap_or(1.0);
        objc2::rc::autoreleasepool(|_| {
            let Some(cursor) = NSCursor::currentSystemCursor() else {
                return;
            };
            let image = cursor.image();
            let hot = cursor.hotSpot();
            let Some((w, h, rgba)) = render(&image, scale) else {
                return;
            };
            let key = hash(&rgba) ^ ((hot.x * scale) as u64) << 32 ^ (hot.y * scale) as u64;
            if last == Some(key) {
                return;
            }
            last = Some(key);
            serial = serial.wrapping_add(1);
            let mut msg = Vec::with_capacity(14 + rgba.len());
            msg.push(0x03);
            msg.push(0);
            msg.extend_from_slice(&(w as u16).to_be_bytes());
            msg.extend_from_slice(&(h as u16).to_be_bytes());
            msg.extend_from_slice(&((hot.x * scale).round() as u16).to_be_bytes());
            msg.extend_from_slice(&((hot.y * scale).round() as u16).to_be_bytes());
            msg.extend_from_slice(&serial.to_be_bytes());
            msg.extend_from_slice(&rgba);
            let b = Bytes::from(msg);
            *hub.cursor.lock() = Some(b.clone());
            hub.broadcast(|| Out::Bin(b.clone()));
        });
    }
}

/// The image at `scale` pixels per point, as straight (not premultiplied) RGBA.
fn render(image: &objc2_app_kit::NSImage, scale: f64) -> Option<(usize, usize, Vec<u8>)> {
    let size: NSSize = image.size();
    let (w, h) = (
        (size.width * scale).round().max(1.0) as usize,
        (size.height * scale).round().max(1.0) as usize,
    );
    if w > 256 || h > 256 {
        return None;
    }
    let mut rect = NSRect::new(
        objc2_foundation::NSPoint::new(0.0, 0.0),
        NSSize::new(w as f64, h as f64),
    );
    let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
    let mut px = vec![0u8; w * h * 4];
    unsafe {
        let cs = CGColorSpaceCreateDeviceRGB();
        let ctx = CGBitmapContextCreate(
            px.as_mut_ptr() as *mut _,
            w,
            h,
            8,
            w * 4,
            cs,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big,
        );
        CGColorSpaceRelease(cs);
        if ctx.is_null() {
            return None;
        }
        CGContextDrawImage(
            ctx,
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: w as f64,
                    height: h as f64,
                },
            },
            Retained::as_ptr(&cg) as CGImageRef,
        );
        CGContextRelease(ctx);
    }
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some((w, h, px))
}
