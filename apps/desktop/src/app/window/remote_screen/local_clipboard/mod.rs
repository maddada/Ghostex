//! What is on this computer's clipboard, and when it changes: the side of the shared clipboard
//! that belongs to the person viewing another computer (clipboard_sync.rs decides what goes over).
//!
//! CDXC:RemoteScreen 2026-12-27 WHY: not GPUI's clipboard. It has no way to say that something new
//! was copied, it can't tell a password manager's item from any other text, and reading a large
//! picture (or macOS asking whether Ghostex may read the clipboard) would hold up the window. A
//! thread of its own waits for a change, and reads only then. Nothing here is ever logged.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux_wayland;
#[cfg(target_os = "linux")]
mod linux_x11;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod windows;

pub(super) const MAX_TEXT: usize = 5 << 20;
/// The screen helper takes no larger picture (`MAX_IMAGE` in the vendored src/desktop.rs).
pub(super) const MAX_PICTURE: usize = 15 << 20;

/// How often a changed clipboard, or the end of the watch, is noticed.
const LOOK_EVERY: Duration = Duration::from_millis(250);

#[derive(Clone, PartialEq)]
pub(super) enum Copied {
    Text(String),
    /// A PNG.
    Picture(Vec<u8>),
}

impl Copied {
    pub(super) fn into_item(self) -> gpui::ClipboardItem {
        match self {
            Self::Text(text) => gpui::ClipboardItem::new_string(text),
            Self::Picture(png) => gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                png,
            )),
        }
    }
}

pub(super) enum Found {
    Copied(Copied),
    /// A password manager asked other programs to leave it alone.
    Hidden,
    TooLarge,
    /// Empty, or something that does not go over (files).
    Nothing,
}

/// Watches the clipboard until it is dropped. What is on it now comes first, then every new copy.
pub(super) struct Watch {
    stop: Arc<AtomicBool>,
}

impl Watch {
    pub(super) fn start(found: Sender<Found>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let started = std::thread::Builder::new()
            .name("remote-screen-clipboard".into())
            .spawn(move || run(&stopped, &found));
        if let Err(error) = started {
            log::warn!("remote screen: the clipboard is not shared: {error}");
        }
        Self { stop }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Hyprland, Sway and KDE tell a program of its own about every copy. GNOME does not, and there
/// (as on an X11 desktop) the X server knows of it.
#[cfg(target_os = "linux")]
fn run(stop: &AtomicBool, found: &Sender<Found>) {
    if linux_wayland::run(stop, found) == linux_wayland::Watched::NotOffered
        && let Err(error) = linux_x11::run(stop, found)
    {
        log::warn!("remote screen: the clipboard is not shared: {error}");
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn run(stop: &AtomicBool, found: &Sender<Found>) {
    #[cfg(target_os = "macos")]
    use mac::{mark, read};
    #[cfg(target_os = "windows")]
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

fn text_found(text: String) -> Found {
    if text.is_empty() {
        Found::Nothing
    } else if text.len() > MAX_TEXT {
        Found::TooLarge
    } else {
        Found::Copied(Copied::Text(text))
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
        if let Some(format) = TEXT.into_iter().find(|format| has(format)) {
            return match ask(format) {
                Ok(text) => text_found(String::from_utf8_lossy(&text).into_owned()),
                Err(NotTaken::TooLarge) => Found::TooLarge,
                Err(NotTaken::Failed) => Found::Nothing,
            };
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

    pub(super) enum NotTaken {
        TooLarge,
        Failed,
    }
}
