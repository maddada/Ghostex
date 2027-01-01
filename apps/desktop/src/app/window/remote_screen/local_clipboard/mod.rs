//! What is on this computer's clipboard, and when it changes: the side of the shared clipboard
//! that belongs to the person viewing another computer (clipboard_sync.rs decides what goes over).
//!
//! CDXC:RemoteScreen 2026-12-29 WHY: Supersedes 2026-12-27: not GPUI's clipboard. It has no way to
//! say that something new was copied, it can't tell a password manager's item from any other text,
//! and reading a large picture (or macOS asking whether Ghostex may read the clipboard) would hold
//! up the window. A thread of its own waits for a change, and reads only then; on macOS that
//! thread runs a helper copy of Ghostex (`mac.rs`) so `NSPasteboard` is touched only on a main
//! thread and never races with AppKit inside Ghostex (issue #3206). Nothing here is ever logged.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux_wayland;
#[cfg(target_os = "linux")]
mod linux_x11;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
pub(crate) use mac::run_mac_helper_instead_of_app;

pub(super) const MAX_TEXT: usize = 5 << 20;
/// The screen helper takes no larger picture (`MAX_IMAGE` in the vendored src/desktop.rs).
pub(super) const MAX_PICTURE: usize = 15 << 20;

/// How often a changed clipboard, or the end of the watch, is noticed.
const LOOK_EVERY: Duration = Duration::from_millis(250);

#[derive(Clone, PartialEq)]
pub(super) enum Copied {
    Text(String),
    /// Text with its formatting, as HTML.
    Formatted {
        text: String,
        html: String,
    },
    /// A PNG.
    Picture(Vec<u8>),
}

impl Copied {
    /// Puts it on this computer's clipboard.
    pub(super) fn put(self, cx: &gpui::App) {
        #[cfg(target_os = "windows")]
        let this = self.with_windows_lines();
        #[cfg(not(target_os = "windows"))]
        let this = self;
        let item = match this {
            Self::Text(text) => gpui::ClipboardItem::new_string(text),
            Self::Formatted { text, html } => {
                if put_formatted(&text, &html) {
                    return;
                }
                gpui::ClipboardItem::new_string(text)
            }
            Self::Picture(png) => gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                png,
            )),
        };
        cx.write_to_clipboard(item);
    }

    /// Some Windows programs show text from another system as a single line.
    #[cfg(target_os = "windows")]
    fn with_windows_lines(self) -> Self {
        let lines = |text: String| text.replace("\r\n", "\n").replace('\n', "\r\n");
        match self {
            Self::Text(text) => Self::Text(lines(text)),
            Self::Formatted { text, html } => Self::Formatted {
                text: lines(text),
                html,
            },
            picture => picture,
        }
    }
}

/// GPUI's clipboard has no formatting. On Linux the copy lives as long as the program that made it
/// offers it, so this one is kept.
fn put_formatted(text: &str, html: &str) -> bool {
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut clipboard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if clipboard.is_none() {
        *clipboard = arboard::Clipboard::new().ok();
    }
    clipboard
        .as_mut()
        .is_some_and(|clipboard| clipboard.set_html(html, Some(text)).is_ok())
}

pub(super) enum Found {
    Copied(Copied),
    /// A password manager asked other programs to leave it alone.
    Hidden,
    TooLarge,
    /// Empty, or something that does not go over (files).
    Nothing,
    /// What `Watch::put` was given is there now.
    #[cfg_attr(not(target_os = "linux"), expect(dead_code))]
    Placed,
}

/// Watches the clipboard until it is dropped. What is on it now comes first, then every new copy.
pub(super) struct Watch {
    stop: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    puts: Arc<linux_wayland::Puts>,
    #[cfg(target_os = "macos")]
    helper: Arc<mac::HelperControl>,
}

impl Watch {
    pub(super) fn start(found: Sender<Found>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        #[cfg(target_os = "linux")]
        let puts = Arc::<linux_wayland::Puts>::default();
        #[cfg(target_os = "linux")]
        let run = {
            let puts = puts.clone();
            move |stop: &AtomicBool, found: &Sender<Found>| run(stop, found, &puts)
        };
        #[cfg(target_os = "macos")]
        let helper = Arc::<mac::HelperControl>::default();
        #[cfg(target_os = "macos")]
        let run = {
            let helper = helper.clone();
            move |stop: &AtomicBool, found: &Sender<Found>| mac::run(stop, found, &helper)
        };
        let started = std::thread::Builder::new()
            .name("remote-screen-clipboard".into())
            .spawn(move || run(&stopped, &found));
        if let Err(error) = started {
            log::warn!("remote screen: the clipboard is not shared: {error}");
        }
        Self {
            stop,
            #[cfg(target_os = "linux")]
            puts,
            #[cfg(target_os = "macos")]
            helper,
        }
    }

    /// One that looks at nothing, so a test never touches the real clipboard.
    #[cfg(test)]
    pub(super) fn idle() -> Self {
        Self {
            stop: Arc::default(),
            #[cfg(target_os = "linux")]
            puts: Arc::default(),
            #[cfg(target_os = "macos")]
            helper: Arc::default(),
        }
    }

    /// Puts a copy on the clipboard where only the watch can: the app is an X11 program, whose
    /// copies Hyprland and Sway refuse while its window is not in front. Gives it back elsewhere.
    pub(super) fn put(&self, copy: Copied) -> Option<Copied> {
        #[cfg(target_os = "linux")]
        return self.puts.take(copy);
        #[cfg(not(target_os = "linux"))]
        Some(copy)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(target_os = "macos")]
        self.helper.stop();
    }
}

/// Hyprland, Sway and KDE tell a program of its own about every copy. GNOME does not, and there
/// (as on an X11 desktop) the X server knows of it.
#[cfg(target_os = "linux")]
fn run(stop: &AtomicBool, found: &Sender<Found>, puts: &linux_wayland::Puts) {
    if linux_wayland::run(stop, found, puts) == linux_wayland::Watched::NotOffered
        && let Err(error) = linux_x11::run(stop, found)
    {
        log::warn!("remote screen: the clipboard is not shared: {error}");
    }
}

#[cfg(target_os = "windows")]
fn run(stop: &AtomicBool, found: &Sender<Found>) {
    use windows::{mark, read};

    /// A program empties the clipboard first and then puts its copy there, all under one mark.
    const SETTLES_IN: Duration = Duration::from_millis(40);
    const SETTLE_TRIES: usize = 5;

    let mut seen = None;
    while !stop.load(Ordering::Relaxed) {
        let now = mark();
        if seen != Some(now) {
            let mut copy = Found::Nothing;
            for _ in 0..SETTLE_TRIES {
                copy = read();
                if !matches!(copy, Found::Nothing) || mark() != now {
                    break;
                }
                std::thread::sleep(SETTLES_IN);
            }
            // Copied again while it was read: the next look takes the newer one.
            if mark() == now {
                seen = Some(now);
                if found.send(copy).is_err() {
                    return;
                }
                continue;
            }
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

fn text_found(text: String, html: Option<String>) -> Found {
    if text.is_empty() {
        Found::Nothing
    } else if text.len() > MAX_TEXT {
        Found::TooLarge
    } else {
        // Formatting that would make it too large stays here, and the text goes.
        match html.filter(|html| !html.is_empty() && html.len() + text.len() <= MAX_TEXT) {
            Some(html) => Found::Copied(Copied::Formatted { text, html }),
            None => Found::Copied(Copied::Text(text)),
        }
    }
}

fn picture_found(png: Vec<u8>) -> Found {
    if png.is_empty() {
        Found::Nothing
    } else if png.len() > MAX_PICTURE {
        Found::TooLarge
    } else {
        Found::Copied(Copied::Picture(png))
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn as_png(picture: image::DynamicImage) -> Option<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// The formats a Linux program offers its copy in, and which of them to ask for.
#[cfg(target_os = "linux")]
mod offered {
    use super::{Found, as_png, picture_found, text_found};

    /// KeePassXC, Bitwarden, 1Password and `wl-copy --sensitive` add it to a password.
    const HIDDEN: &str = "x-kde-passwordManagerHint";
    const TEXT: [&str; 5] = [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain;charset=UTF-8",
        "text/plain",
        "STRING",
    ];

    /// `ask` gets one format's bytes, or `None` when it did not come or was too large to take.
    pub(super) fn read(
        formats: &[String],
        mut ask: impl FnMut(&str) -> Result<Vec<u8>, NotTaken>,
    ) -> Found {
        let has = |format: &str| formats.iter().any(|offered| offered == format);
        if has(HIDDEN) {
            return Found::Hidden;
        }
        if has("x-special/gnome-copied-files")
            || (has("text/uri-list")
                && ask("text/uri-list").is_ok_and(|list| list.starts_with(b"file:")))
        {
            return Found::Nothing;
        }
        // Some programs offer a format they then don't hand over, so the next one is asked for.
        for format in TEXT.into_iter().filter(|format| has(format)) {
            match ask(format) {
                Ok(text) => {
                    let html = has("text/html")
                        .then(|| ask("text/html").ok().map(html_text))
                        .flatten();
                    return text_found(String::from_utf8_lossy(&text).into_owned(), html);
                }
                Err(NotTaken::TooLarge) => return Found::TooLarge,
                Err(NotTaken::Failed) => {}
            }
        }
        let picture = if has("image/png") {
            Some("image/png")
        } else {
            formats
                .iter()
                .map(String::as_str)
                .find(|format| format.starts_with("image/") && *format != "image/svg+xml")
        };
        let Some(format) = picture else {
            return Found::Nothing;
        };
        match ask(format) {
            Ok(png) if format == "image/png" => picture_found(png),
            Ok(other) => image::load_from_memory(&other)
                .ok()
                .and_then(as_png)
                .map_or(Found::Nothing, picture_found),
            Err(NotTaken::TooLarge) => Found::TooLarge,
            Err(NotTaken::Failed) => Found::Nothing,
        }
    }

    /// Programs offer HTML in UTF-8; some X11 ones in UTF-16.
    fn html_text(bytes: Vec<u8>) -> String {
        let utf16 = bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0);
        let text = if utf16 {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        text.trim_matches(['\0', '\u{feff}']).to_string()
    }

    pub(super) enum NotTaken {
        TooLarge,
        Failed,
    }
}
