//! How Hey Ghostex's shortcut does, as the app tells it (app/hey_ghostex/typing.rs) and Settings and
//! the setup show it. Nothing is told in a browser or in the preview program.

use std::sync::Mutex;

use super::super::fields::format_hotkey_label;

/// Why the shortcut doesn't work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Refused {
    /// Another app or the desktop has it.
    Taken,
    /// This desktop gives no app a key.
    Desktop,
    /// Not a key that can be asked for.
    Key,
}

impl Refused {
    /// A title and what to do.
    pub(crate) fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Taken => (
                "Shortcut already in use",
                "Something else on this computer has it. Click the keys and pick others.",
            ),
            Self::Desktop => (
                "No shortcut on this desktop",
                "It doesn't let apps have keys of their own. It works on Hyprland and X11.",
            ),
            Self::Key => (
                "These keys can't be used",
                "Other apps need them. Click the keys and pick others.",
            ),
        }
    }
}

/// The chord that works, or why the user's doesn't. None while the shortcut is off.
static STATUS: Mutex<Option<Result<String, Refused>>> = Mutex::new(None);

pub(crate) fn tell(status: Option<Result<String, Refused>>) {
    if let Ok(mut slot) = STATUS.lock() {
        *slot = status;
    }
}

fn status() -> Option<Result<String, Refused>> {
    STATUS.lock().ok().and_then(|slot| slot.clone())
}

pub(crate) fn refused() -> Option<Refused> {
    status().and_then(Result::err)
}

/// The keys as a user reads them, while they work.
pub(crate) fn label() -> Option<String> {
    let chord = status().and_then(Result::ok)?;
    Some(format_hotkey_label(&chord))
}
