//! One clipboard for this computer and the one viewed in a remote screen window: what goes over,
//! and what comes back. Each open window has one, only while its screen is connected and may be
//! controlled.
//!
//! CDXC:RemoteScreen 2026-12-27 DECISION: the user, viewing Linux from a Mac: "when i open the
//! share my current mac clipboard needs to reach that machine and if i copy something new on mac i
//! should get it on that linux machine clipboard ... same everything for windows too ... clipboard
//! share should be between mac to mac also ... do same for all other os combinations". So this
//! computer's copy goes over when the screen opens, before anything from there is taken, and every
//! new copy follows. A password manager's item stays here unless the person pastes inside the
//! screen, which the viewer sends with the paste as it always did.
//! SEE-ALSO: `clipboardSet`, `clipboardPicture` and `clipboardHost` in the vendored page's
//! web/src/client/host.ts; `allow_client_text` in server/src/remote_screen/proxy.rs.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use super::local_clipboard::{Copied, Found, Watch};

/// Share the clipboard (Settings > Devices > Remote screen). The viewed computer has the same
/// switch for its own side, which its gxserver keeps (server/src/remote_screen/helper/session.rs).
static SHARED: AtomicBool = AtomicBool::new(true);

/// Takes the switch from the saved settings.
pub(super) fn read(settings: &crate::shared_settings::SharedSidebarSettingsSnapshot) {
    let off = settings
        .object()
        .get("remoteScreenShareClipboard")
        .and_then(|value| value.as_bool())
        == Some(false);
    SHARED.store(!off, Ordering::Relaxed);
}

/// Whether this computer shares its clipboard with the ones viewed from it.
pub(super) fn shared() -> bool {
    SHARED.load(Ordering::Relaxed)
}

pub(super) struct ClipboardSync {
    found: Receiver<Found>,
    _watch: Watch,
    /// This computer's clipboard was looked at once, so the other one's copies count as newer.
    opened: bool,
    /// The newest copy here, until it went over.
    waiting: Option<Copied>,
    /// What came from there last. The watch sees it arrive on this clipboard too, and it must not
    /// go back.
    from_there: Option<u64>,
}

impl ClipboardSync {
    pub(super) fn start() -> Self {
        let (tell, found) = channel();
        Self {
            found,
            _watch: Watch::start(tell),
            opened: false,
            waiting: None,
            from_there: None,
        }
    }

    /// Takes in what was copied here since the last look, and says whether a copy was too large
    /// to go over.
    pub(super) fn look(&mut self) -> bool {
        let mut too_large = false;
        while let Ok(found) = self.found.try_recv() {
            self.opened = true;
            too_large = matches!(found, Found::TooLarge);
            // Anything newer than the waiting copy takes its place, also when it stays here.
            self.waiting = match found {
                Found::Copied(copy) if self.from_there != Some(mark(&copy)) => Some(copy),
                _ => None,
            };
        }
        too_large
    }

    pub(super) fn waiting(&self) -> Option<&Copied> {
        self.waiting.as_ref()
    }

    pub(super) fn sent(&mut self) {
        self.waiting = None;
    }

    /// Something was copied there: whether it belongs on this computer's clipboard. Not before
    /// this computer's own copy was looked at, which is the newer one when a screen opens.
    pub(super) fn arrived(&mut self, copy: &Copied) -> bool {
        if !self.opened {
            return false;
        }
        self.waiting = None;
        self.from_there = Some(mark(copy));
        true
    }
}

fn mark(copy: &Copied) -> u64 {
    let mut hasher = DefaultHasher::new();
    match copy {
        // Programs rewrite the formatting they are given, so only the text says what it is.
        Copied::Text(text) | Copied::Formatted { text, .. } => (0u8, text).hash(&mut hasher),
        Copied::Picture(png) => (1u8, png).hash(&mut hasher),
    }
    hasher.finish()
}
