//! The Mac's clipboard, through a helper copy of Ghostex (`--ghostex-local-clipboard`) whose main
//! thread alone calls `native/macos/GpuiLocalClipboard.m`.
//!
//! CDXC:RemoteScreen 2026-12-29 WHY: `NSPasteboard.generalPasteboard` is not thread-safe, so
//! calling it from a background thread of Ghostex raced with GPUI, AppKit and Chromium on the main
//! thread and crashed in `pasteboard.types` (issue #3206). Reading synchronously on Ghostex's own
//! main thread would freeze every window whenever macOS holds a read waiting for its clipboard
//! permission prompt or a slow pasteboard promise. Running the watch in a child copy of Ghostex's
//! own executable keeps every `NSPasteboard` and `NSAttributedString` call on that process's main
//! thread, shares Ghostex's macOS privacy identity (same bundle and responsible process, just like
//! `app/mac_permissions/read.rs`), never blocks Ghostex's UI, and exits immediately when `Watch`
//! drops or Ghostex ends without `dispatch_sync`.
//! SEE-ALSO: apps/desktop/native/macos/GpuiLocalClipboard.m (the AppKit shim).

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::fd::FromRawFd;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use super::{Copied, Found, LOOK_EVERY, MAX_PICTURE, MAX_TEXT, picture_found, text_found};

const HELPER_ARGUMENT: &str = "--ghostex-local-clipboard";

/// A program empties the clipboard first and then puts its copy there, all under one mark.
const SETTLES_IN: Duration = Duration::from_millis(40);
const SETTLE_TRIES: usize = 5;

const RESTART_BACKOFF: Duration = Duration::from_secs(1);
/// A helper only resets the restart count once it has stayed alive this long (its first frame
/// arrives immediately on start).
const HEALTHY_RUN: Duration = Duration::from_secs(30);
const MAX_RESTARTS: usize = 3;

const FRAME_NOTHING: u8 = 0;
const FRAME_HIDDEN: u8 = 1;
const FRAME_TOO_LARGE: u8 = 2;
const FRAME_TEXT: u8 = 3;
const FRAME_PICTURE: u8 = 4;

unsafe extern "C" {
    fn GhostexGpuiLocalClipboardMark() -> i64;
    fn GhostexGpuiLocalClipboardRead(
        max_text: usize,
        max_picture: usize,
        take: extern "C" fn(*mut c_void, *const u8, usize),
        context: *mut c_void,
        take_formatting: extern "C" fn(*mut c_void, *const u8, usize),
        formatting_context: *mut c_void,
    ) -> i32;
}

#[derive(Default)]
pub(super) struct HelperControl {
    state: Mutex<HelperState>,
}

#[derive(Default)]
struct HelperState {
    stopped: bool,
    stdin: Option<ChildStdin>,
    pid: Option<u32>,
}

impl HelperControl {
    /// Stops any running helper without blocking the caller (safe to call from `Watch::drop` on
    /// Ghostex's main thread).
    pub(super) fn stop(&self) {
        let (stdin, pid) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.stopped = true;
            (state.stdin.take(), state.pid.take())
        };
        drop(stdin);
        if let Some(pid) = pid {
            // SAFETY: `pid` is cleared before `child.wait()` in `run`, so it has not been reaped
            // or recycled while stored here.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }

    fn attach(&self, stdin: Option<ChildStdin>, pid: u32) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopped {
            return false;
        }
        state.stdin = stdin;
        state.pid = Some(pid);
        true
    }

    fn detach(&self) {
        let stdin = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.pid = None;
            state.stdin.take()
        };
        drop(stdin);
    }
}

/// Watches the Mac clipboard via the helper child process and sends each copy to `found`.
pub(super) fn run(stop: &AtomicBool, found: &Sender<Found>, control: &HelperControl) {
    let Ok(executable) = std::env::current_exe() else {
        log::warn!("remote screen: could not find Ghostex executable for clipboard helper");
        return;
    };
    let mut restarts = 0usize;
    while !stop.load(Ordering::Relaxed) {
        let mut child = match Command::new(&executable)
            .arg(HELPER_ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                log::warn!("remote screen: the clipboard helper could not start: {error}");
                return;
            }
        };
        let stdin = child.stdin.take();
        let Some(stdout) = child.stdout.take() else {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        if !control.attach(stdin, child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        let mut reader = BufReader::new(stdout);
        let started_at = Instant::now();
        let mut saw_frame = false;
        let mut receiver_closed = false;
        loop {
            match read_frame(&mut reader) {
                Ok(Some(item)) => {
                    saw_frame = true;
                    if stop.load(Ordering::Relaxed) || found.send(item).is_err() {
                        receiver_closed = true;
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    if !stop.load(Ordering::Relaxed) {
                        log::warn!("remote screen: clipboard helper stream ended: {error}");
                    }
                    break;
                }
            }
        }
        // Clear `pid` before `wait()` so `HelperControl::stop` can never signal a reaped PID.
        control.detach();
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        if stop.load(Ordering::Relaxed) || receiver_closed {
            return;
        }
        if saw_frame && started_at.elapsed() >= HEALTHY_RUN {
            restarts = 0;
        } else {
            restarts += 1;
            if restarts > MAX_RESTARTS {
                log::warn!("remote screen: clipboard helper stopped; giving up");
                return;
            }
        }
        std::thread::sleep(RESTART_BACKOFF);
    }
}

/// `main`'s early check on a Mac: started as the clipboard helper, this watches `NSPasteboard`
/// strictly on its own main thread and streams changes over stdout until stdin closes.
pub(crate) fn run_mac_helper_instead_of_app() {
    let mut args = std::env::args_os();
    let _program = args.next();
    if args.next().as_deref() != Some(OsStr::new(HELPER_ARGUMENT)) || args.next().is_some() {
        return;
    }
    let Some(mut out) = claim_frame_output() else {
        unsafe { libc::_exit(1) };
    };
    if spawn_stdin_exit_watcher().is_err() {
        unsafe { libc::_exit(1) };
    }
    watch_on_main_thread(&mut out);
    unsafe { libc::_exit(0) };
}

/// Duplicates stdout to a private fd and points fd 1 at `/dev/null` so no stray library output can
/// corrupt the framed binary stream.
fn claim_frame_output() -> Option<BufWriter<File>> {
    unsafe {
        let out_fd = libc::dup(libc::STDOUT_FILENO);
        if out_fd < 0 {
            return None;
        }
        let devnull = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY);
        if devnull >= 0 {
            let _ = libc::dup2(devnull, libc::STDOUT_FILENO);
            if devnull != libc::STDOUT_FILENO {
                libc::close(devnull);
            }
        }
        Some(BufWriter::new(File::from_raw_fd(out_fd)))
    }
}

/// Exits the helper immediately when the parent drops `Watch` or dies, even if the main thread is
/// blocked inside a macOS clipboard permission prompt or slow pasteboard promise. This thread
/// never touches AppKit or `NSPasteboard`.
fn spawn_stdin_exit_watcher() -> io::Result<()> {
    std::thread::Builder::new()
        .name("clipboard-stdin-watch".into())
        .spawn(|| {
            let mut byte = [0u8; 1];
            loop {
                let n = unsafe { libc::read(libc::STDIN_FILENO, byte.as_mut_ptr().cast(), 1) };
                if n == 0 {
                    unsafe { libc::_exit(0) };
                }
                if n < 0 {
                    if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    unsafe { libc::_exit(0) };
                }
            }
        })
        .map(|_| ())
}

fn watch_on_main_thread(out: &mut BufWriter<File>) {
    let mut seen = None;
    loop {
        let now = mark();
        if seen != Some(now) {
            let mut outcome = ReadOutcome::Empty;
            for _ in 0..SETTLE_TRIES {
                outcome = read_once();
                if !matches!(outcome, ReadOutcome::Empty) || mark() != now {
                    break;
                }
                std::thread::sleep(SETTLES_IN);
            }
            // Copied again while it was read: the next look takes the newer one.
            if mark() == now {
                seen = Some(now);
                let found = match outcome {
                    ReadOutcome::Empty => Found::Nothing,
                    ReadOutcome::Found(found) => found,
                };
                if write_frame(out, &found).is_err() {
                    return;
                }
                continue;
            }
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

enum ReadOutcome {
    /// Clipboard has no readable types yet (e.g. between `clearContents` and writing the copy).
    Empty,
    /// Read settled (including file URLs, denied permission, or empty text) — do not retry.
    Found(Found),
}

/// Changes with every copy. Reading it never makes macOS ask. Main thread only.
fn mark() -> i64 {
    unsafe { GhostexGpuiLocalClipboardMark() }
}

/// Reads the current clipboard on the helper's main thread.
fn read_once() -> ReadOutcome {
    extern "C" fn take(context: *mut c_void, bytes: *const u8, length: usize) {
        if context.is_null() || bytes.is_null() {
            return;
        }
        // The shim calls this at most once per slot, before `GhostexGpuiLocalClipboardRead` returns.
        let taken = unsafe { &mut *context.cast::<Vec<u8>>() };
        taken.extend_from_slice(unsafe { std::slice::from_raw_parts(bytes, length) });
    }
    let mut taken: Vec<u8> = Vec::new();
    let mut html: Vec<u8> = Vec::new();
    let kind = unsafe {
        GhostexGpuiLocalClipboardRead(
            MAX_TEXT,
            MAX_PICTURE,
            take,
            std::ptr::from_mut(&mut taken).cast(),
            take,
            std::ptr::from_mut(&mut html).cast(),
        )
    };
    match kind {
        0 => ReadOutcome::Empty,
        1 => ReadOutcome::Found(Found::Hidden),
        2 => ReadOutcome::Found(Found::TooLarge),
        3 => {
            let html = (!html.is_empty())
                .then(|| String::from_utf8(html).ok())
                .flatten();
            ReadOutcome::Found(text_found(
                String::from_utf8_lossy(&taken).into_owned(),
                html,
            ))
        }
        4 => ReadOutcome::Found(picture_found(taken)),
        _ => ReadOutcome::Found(Found::Nothing),
    }
}

fn write_frame<W: Write>(writer: &mut W, found: &Found) -> io::Result<()> {
    let (kind, primary, secondary): (u8, &[u8], &[u8]) = match found {
        Found::Nothing | Found::Placed => (FRAME_NOTHING, &[], &[]),
        Found::Hidden => (FRAME_HIDDEN, &[], &[]),
        Found::TooLarge => (FRAME_TOO_LARGE, &[], &[]),
        Found::Copied(Copied::Text(text)) => (FRAME_TEXT, text.as_bytes(), &[]),
        Found::Copied(Copied::Formatted { text, html }) => {
            (FRAME_TEXT, text.as_bytes(), html.as_bytes())
        }
        Found::Copied(Copied::Picture(png)) => (FRAME_PICTURE, png.as_slice(), &[]),
    };
    let primary_len = u32::try_from(primary.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "clipboard item too large"))?;
    let secondary_len = u32::try_from(secondary.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "clipboard html too large"))?;
    let mut header = [0u8; 9];
    header[0] = kind;
    header[1..5].copy_from_slice(&primary_len.to_le_bytes());
    header[5..9].copy_from_slice(&secondary_len.to_le_bytes());
    writer.write_all(&header)?;
    if !primary.is_empty() {
        writer.write_all(primary)?;
    }
    if !secondary.is_empty() {
        writer.write_all(secondary)?;
    }
    writer.flush()
}

fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<Found>> {
    let mut header = [0u8; 9];
    let mut offset = 0;
    while offset < header.len() {
        match reader.read(&mut header[offset..]) {
            Ok(0) if offset == 0 => return Ok(None),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated clipboard frame header",
                ));
            }
            Ok(n) => offset += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    let kind = header[0];
    let primary_len = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
    let secondary_len = u32::from_le_bytes([header[5], header[6], header[7], header[8]]) as usize;
    if primary_len > MAX_PICTURE || secondary_len > MAX_TEXT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "clipboard frame exceeds size limit",
        ));
    }
    let mut primary = vec![0u8; primary_len];
    if !primary.is_empty() {
        reader.read_exact(&mut primary)?;
    }
    let mut secondary = vec![0u8; secondary_len];
    if !secondary.is_empty() {
        reader.read_exact(&mut secondary)?;
    }
    let found = match kind {
        FRAME_NOTHING => Found::Nothing,
        FRAME_HIDDEN => Found::Hidden,
        FRAME_TOO_LARGE => Found::TooLarge,
        FRAME_TEXT => {
            let html = (!secondary.is_empty())
                .then(|| String::from_utf8(secondary).ok())
                .flatten();
            text_found(String::from_utf8_lossy(&primary).into_owned(), html)
        }
        FRAME_PICTURE => picture_found(primary),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown clipboard frame kind",
            ));
        }
    };
    Ok(Some(found))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_every_clipboard_kind() {
        let mut wire = Vec::new();
        let items = [
            Found::Nothing,
            Found::Hidden,
            Found::TooLarge,
            Found::Copied(Copied::Text("hello".into())),
            Found::Copied(Copied::Formatted {
                text: "bold".into(),
                html: "<b>bold</b>".into(),
            }),
            Found::Copied(Copied::Picture(vec![0x89, b'P', b'N', b'G'])),
        ];
        for item in &items {
            write_frame(&mut wire, item).unwrap();
        }
        let mut cursor = io::Cursor::new(wire);
        assert!(matches!(
            read_frame(&mut cursor).unwrap(),
            Some(Found::Nothing)
        ));
        assert!(matches!(
            read_frame(&mut cursor).unwrap(),
            Some(Found::Hidden)
        ));
        assert!(matches!(
            read_frame(&mut cursor).unwrap(),
            Some(Found::TooLarge)
        ));
        assert!(matches!(
            read_frame(&mut cursor).unwrap(),
            Some(Found::Copied(Copied::Text(t))) if t == "hello"
        ));
        assert!(matches!(
            read_frame(&mut cursor).unwrap(),
            Some(Found::Copied(Copied::Formatted { text, html })) if text == "bold" && html == "<b>bold</b>"
        ));
        assert!(matches!(
            read_frame(&mut cursor).unwrap(),
            Some(Found::Copied(Copied::Picture(p))) if p == [0x89, b'P', b'N', b'G']
        ));
        assert!(read_frame(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn oversized_frame_header_is_rejected_without_allocating() {
        let mut bad = [0u8; 9];
        bad[0] = FRAME_PICTURE;
        bad[1..5].copy_from_slice(&((MAX_PICTURE as u32) + 1).to_le_bytes());
        let mut cursor = io::Cursor::new(bad);
        assert!(read_frame(&mut cursor).is_err());
    }
}
