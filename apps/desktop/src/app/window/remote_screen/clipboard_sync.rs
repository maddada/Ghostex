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
use std::time::{Duration, Instant};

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
    watch: Watch,
    /// This computer's clipboard was looked at once, so the other one's copies count as newer.
    opened: bool,
    /// The newest copy here, until it went over, and its number.
    waiting: Option<(u64, Copied)>,
    number: u64,
    from_there: Vec<Arrived>,
    /// What both computers have, for a paste (`is_there`).
    both: Option<u64>,
}

/// A copy from there. The watch sees it land on this clipboard too, and it must not go back.
struct Arrived {
    mark: u64,
    at: Instant,
    landed: bool,
}

/// A copy that has not landed by then was replaced before the watch looked.
const LANDS_IN: Duration = Duration::from_secs(10);

/// An 8K screen has 33 million pixels. A small file can unpack to far more than that, and the
/// clipboard of some systems wants it unpacked.
const MAX_PIXELS: u64 = 64 << 20;

impl ClipboardSync {
    pub(super) fn start() -> Self {
        let (tell, found) = channel();
        Self {
            found,
            watch: Watch::start(tell),
            opened: false,
            waiting: None,
            number: 0,
            from_there: Vec::new(),
            both: None,
        }
    }

    /// Takes in what was copied here since the last look, and says whether a copy was too large
    /// to go over.
    pub(super) fn look(&mut self) -> bool {
        let mut too_large = false;
        while let Ok(found) = self.found.try_recv() {
            self.opened = true;
            if matches!(found, Found::Placed) {
                for arrived in &mut self.from_there {
                    arrived.landed = true;
                }
                continue;
            }
            // Anything newer than the waiting copy takes its place, also when it stays here.
            self.waiting = None;
            too_large = matches!(found, Found::TooLarge);
            let copy = match found {
                Found::Copied(copy) => copy,
                _ => {
                    self.copied_here();
                    continue;
                }
            };
            let this = mark(&copy);
            if let Some(at) = self.from_there.iter().position(|from| from.mark == this) {
                self.from_there.drain(..at);
                self.from_there[0].landed = true;
                continue;
            }
            self.copied_here();
            self.number += 1;
            self.waiting = Some((self.number, copy));
        }
        too_large
    }

    /// What landed from there is no longer on this clipboard, so the same thing copied here
    /// again is a new copy.
    fn copied_here(&mut self) {
        self.from_there
            .retain(|from| !from.landed && from.at.elapsed() < LANDS_IN);
    }

    pub(super) fn waiting(&self) -> Option<(u64, &Copied)> {
        self.waiting.as_ref().map(|(number, copy)| (*number, copy))
    }

    /// Copy `number` went over. A newer one still waits.
    pub(super) fn sent(&mut self, number: u64) {
        if let Some((_, copy)) = self.waiting.take_if(|(waiting, _)| *waiting == number) {
            self.both = Some(mark(&copy));
        }
    }

    /// Whether a paste needs nothing sent: that computer has this text, with the formatting a
    /// paste would take away, or something newer that it keeps to itself.
    #[cfg(target_os = "linux")]
    pub(super) fn is_there(&self, text: &str) -> bool {
        self.both == Some(mark_text(text))
    }

    /// A paste brought `text` along.
    #[cfg(target_os = "linux")]
    pub(super) fn pasted(&mut self, text: &str) {
        self.both = Some(mark_text(text));
    }

    /// Something was copied there: whether it belongs on this computer's clipboard. Not before
    /// this computer's own copy was looked at, which is the newer one when a screen opens.
    pub(super) fn arrived(&mut self, copy: &Copied) -> bool {
        if !self.opened || matches!(copy, Copied::Picture(png) if pixels(png) > MAX_PIXELS) {
            return false;
        }
        let mark = mark(copy);
        self.waiting = None;
        self.both = Some(mark);
        self.from_there.retain(|from| from.mark != mark);
        self.from_there.push(Arrived {
            mark,
            at: Instant::now(),
            landed: false,
        });
        true
    }

    /// Puts what `arrived` on this computer's clipboard.
    pub(super) fn put(&self, copy: Copied, cx: &gpui::App) {
        if let Some(copy) = self.watch.put(copy) {
            copy.put(cx);
        }
    }
}

/// What a PNG says it unpacks to.
fn pixels(png: &[u8]) -> u64 {
    let side = |at: usize| {
        png.get(at..at + 4)
            .and_then(|side| side.try_into().ok())
            .map_or(u64::MAX, |side| u64::from(u32::from_be_bytes(side)))
    };
    side(16).saturating_mul(side(20))
}

fn mark(copy: &Copied) -> u64 {
    match copy {
        // Programs rewrite the formatting they are given, so only the text says what it is.
        Copied::Text(text) | Copied::Formatted { text, .. } => mark_text(text),
        Copied::Picture(png) => {
            let mut hasher = DefaultHasher::new();
            (1u8, png).hash(&mut hasher);
            hasher.finish()
        }
    }
}

fn mark_text(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    // Windows ends a line in two characters.
    (0u8, text.replace("\r\n", "\n")).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Sender;

    fn text(text: &str) -> Copied {
        Copied::Text(text.into())
    }

    fn sync() -> (Sender<Found>, ClipboardSync) {
        let (tell, found) = channel();
        let sync = ClipboardSync {
            found,
            watch: Watch::idle(),
            opened: false,
            waiting: None,
            number: 0,
            from_there: Vec::new(),
            both: None,
        };
        (tell, sync)
    }

    /// What goes over after `copy` was seen on this clipboard.
    fn goes(tell: &Sender<Found>, sync: &mut ClipboardSync, copy: Copied) -> bool {
        tell.send(Found::Copied(copy)).unwrap();
        sync.look();
        let number = sync.waiting().map(|(number, _)| number);
        number.inspect(|number| sync.sent(*number)).is_some()
    }

    #[test]
    fn a_copy_from_there_never_goes_back_but_a_new_copy_of_it_does() {
        let (tell, mut sync) = sync();
        assert!(goes(&tell, &mut sync, text("mine")));
        assert!(sync.arrived(&text("a\nb")));
        // Windows hands it back with its own line ends.
        assert!(!goes(&tell, &mut sync, text("a\r\nb")));
        assert!(goes(&tell, &mut sync, text("other")));
        assert!(goes(&tell, &mut sync, text("a\nb")));
        assert!(goes(&tell, &mut sync, text("a\nb")));
    }

    #[test]
    fn the_newest_copy_wins() {
        let (tell, mut sync) = sync();
        // What is there when the screen opens is older than this computer's own copy.
        assert!(!sync.arrived(&text("theirs")));
        tell.send(Found::Copied(text("one"))).unwrap();
        sync.look();
        let one = sync.waiting().unwrap().0;
        tell.send(Found::Copied(text("two"))).unwrap();
        sync.look();
        // The answer for "one" comes late: "two" still has to go.
        sync.sent(one);
        assert!(matches!(sync.waiting(), Some((_, Copied::Text(two))) if two == "two"));
        // Something newer from there, or a password copied here, takes its place.
        assert!(sync.arrived(&text("theirs")));
        assert!(sync.waiting().is_none());
        tell.send(Found::Copied(text("three"))).unwrap();
        tell.send(Found::Hidden).unwrap();
        assert!(!sync.look());
        assert!(sync.waiting().is_none());
        tell.send(Found::TooLarge).unwrap();
        assert!(sync.look());
    }
}
