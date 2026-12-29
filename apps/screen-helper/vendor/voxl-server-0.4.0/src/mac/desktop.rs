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
use parking_lot::{Condvar, Mutex};
use std::sync::Arc;
use std::time::{Duration, Instant};

const POLL_EVERY: Duration = Duration::from_millis(250);
/// Most a viewer clipboard write waits if the clipboard thread is held on a macOS permission
/// question or a slow pasteboard promise, so mouse and keyboard input stay live.
const WRITE_WAIT: Duration = Duration::from_secs(1);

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
    /// Monotonic sequence number of the newest write handed to the clipboard thread.
    latest_seq: u64,
    /// Pending write waiting for the clipboard thread; a newer write replaces an older one so a
    /// late write can never overwrite a newer one.
    pending: Option<(u64, ClipContent)>,
    /// Highest sequence number the clipboard thread has finished applying.
    applied_seq: u64,
}

impl ClipState {
    fn queue_write(&mut self, content: ClipContent) -> u64 {
        self.latest_seq += 1;
        let seq = self.latest_seq;
        self.pending = Some((seq, content));
        seq
    }

    fn cancel_if_still_pending(&mut self, seq: u64) -> bool {
        if self.pending.as_ref().is_some_and(|(s, _)| *s == seq) {
            self.pending = None;
            return true;
        }
        false
    }

    fn mark_applied(&mut self, seq: u64) {
        self.applied_seq = self.applied_seq.max(seq);
    }

    fn read_still_current(&self, seq_before_read: u64) -> bool {
        self.latest_seq == seq_before_read
    }
}

/// Sets the Mac's clipboard; returns once it holds the new contents (or after `WRITE_WAIT` if a
/// clipboard read is held on a macOS prompt), so a paste shortcut injected right afterwards pastes
/// them without freezing mouse and keyboard input.
#[derive(Clone)]
pub struct ClipboardHandle {
    state: Arc<Mutex<ClipState>>,
    wake: Arc<Condvar>,
    to_server: bool,
}

impl ClipboardHandle {
    pub fn set_blocking(&self, content: ClipContent) {
        if !self.to_server {
            return;
        }
        let mut st = self.state.lock();
        let seq = st.queue_write(content);
        self.wake.notify_all();
        let deadline = Instant::now() + WRITE_WAIT;
        while st.applied_seq < seq {
            if self.wake.wait_until(&mut st, deadline).timed_out() {
                if st.applied_seq < seq {
                    st.cancel_if_still_pending(seq);
                    log::warn!("clipboard busy; paste dropped");
                }
                break;
            }
        }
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
    let wake = Arc::new(Condvar::new());
    let handle = ClipboardHandle {
        state: state.clone(),
        wake: wake.clone(),
        to_server: mode.to_server,
    };
    if !super::show_cursor() {
        let h = hub.clone();
        std::thread::Builder::new()
            .name("cursor".into())
            .spawn(move || cursor_loop(h))
            .unwrap();
    }
    // Ghostex: all `NSPasteboard` and `NSAttributedString` calls stay serialized on this single
    // dedicated thread (not the main dispatch queue, so a held read never stalls `layout_map` or
    // remote mouse/keyboard input).
    if mode.to_client || mode.to_server {
        let to_client = mode.to_client;
        std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || clipboard_loop(hub, state, wake, to_client))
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

fn write_pasteboard(pb: &NSPasteboard, content: &ClipContent) {
    pb.clearContents();
    match content {
        ClipContent::Text(t) => {
            unsafe { pb.setString_forType(&NSString::from_str(t), NSPasteboardTypeString) };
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
            if let Some(tiff) =
                NSBitmapImageRep::imageRepWithData(&data).and_then(|rep| rep.TIFFRepresentation())
            {
                unsafe { pb.setData_forType(Some(&tiff), NSPasteboardTypeTIFF) };
            }
        }
    }
}

fn read_pasteboard(pb: &NSPasteboard, seen: &mut isize) -> Option<ReadClipboard> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let n = pb.changeCount();
        if n == *seen {
            return None;
        }
        *seen = n;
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
            let html = formatted(pb, &types);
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
}

fn clipboard_loop(
    hub: Arc<Hub>,
    state: Arc<Mutex<ClipState>>,
    wake: Arc<Condvar>,
    to_client: bool,
) {
    let pb = NSPasteboard::generalPasteboard();
    let mut seen = objc2::rc::autoreleasepool(|_| pb.changeCount());
    let mut next_poll = Instant::now() + POLL_EVERY;
    loop {
        let (pending, seq_before_read) = {
            let mut st = state.lock();
            loop {
                if let Some(write) = st.pending.take() {
                    break (Some(write), st.latest_seq);
                }
                if !to_client {
                    wake.wait(&mut st);
                    continue;
                }
                if wake.wait_until(&mut st, next_poll).timed_out() {
                    break (None, st.latest_seq);
                }
            }
        };
        if let Some((seq, content)) = pending {
            objc2::rc::autoreleasepool(|_| {
                write_pasteboard(&pb, &content);
                seen = pb.changeCount();
            });
            {
                let mut st = state.lock();
                st.mark_applied(seq);
                wake.notify_all();
            }
            hub.viewer_copied();
            continue;
        }
        next_poll = Instant::now() + POLL_EVERY;
        if !to_client {
            continue;
        }
        let read = read_pasteboard(&pb, &mut seen);
        // Drop a held read if the viewer sent a newer copy while it was blocked, so the Mac's
        // older text cannot overwrite or swap with the viewer's copy.
        if !state.lock().read_still_current(seq_before_read) {
            continue;
        }
        match read {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_write_replaces_pending_and_late_timeout_never_drops_it() {
        let mut st = ClipState::default();
        let first = st.queue_write(ClipContent::Text("old".into()));
        let second = st.queue_write(ClipContent::Text("new".into()));
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        // The first write timing out must not discard the newer pending write.
        assert!(!st.cancel_if_still_pending(first));
        let (seq, content) = st.pending.take().expect("newer write still queued");
        assert_eq!(seq, second);
        assert!(matches!(content, ClipContent::Text(ref t) if t == "new"));
        st.mark_applied(seq);
        assert_eq!(st.applied_seq, second);
    }

    #[test]
    fn timed_out_write_is_cancelled_so_it_never_runs_late() {
        let mut st = ClipState::default();
        let seq = st.queue_write(ClipContent::Text("stale".into()));
        assert!(st.cancel_if_still_pending(seq));
        assert!(st.pending.is_none());
    }

    #[test]
    fn viewer_write_during_held_read_marks_read_stale_even_if_cancelled() {
        let mut st = ClipState::default();
        let seq_before_read = st.latest_seq;
        assert!(st.read_still_current(seq_before_read));
        let seq = st.queue_write(ClipContent::Text("newer viewer copy".into()));
        assert!(!st.read_still_current(seq_before_read));
        // Even if the viewer write times out and cancels, the held read must still be dropped.
        assert!(st.cancel_if_still_pending(seq));
        assert!(!st.read_still_current(seq_before_read));
    }
}
