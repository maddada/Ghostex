//! Which chat is already picked when the user is done talking, and in what order the others stand
//! beside it.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User: "I want you to figure out a way so I don't need to always tell it which thread to send to or pick from a list; it needs to somehow know without me saying. Anyways usually I should just say the name of the project and it should send to the main coordinator of that project." So there is always a best guess. Here only one the user says it is for ("send this to…") is `sure`. For any other gxserver asks the small model, which may be sure as well (Q3007, "auto"), and in doubt the list comes with the best guess picked. Since 2026-12-28 that one goes without a word too, after a few seconds (by_itself.rs); it used to wait for "send it".

use crate::words::{self, Target};

/// When a chat was last used, for the order and the guess. Milliseconds since 1970, 0 for never.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Used {
    /// The user wrote to it.
    pub wrote: i64,
    /// Its agent did something.
    pub active: i64,
    pub running: bool,
}

/// A chat the user wrote to this recently stands above one that is only running.
const RECENTLY: i64 = 24 * 60 * 60 * 1000;

/// The key to sort chats by.
///
/// CDXC:HeyGhostex 2026-12-26 DECISION: User: "put sort of the recently used threads, basically the ones I sent something in recently and the ones that are active, at the top of the list". Supersedes running ones first (Q2764).
pub fn order(used: &Used, now: i64) -> (u8, i64) {
    if used.wrote > 0 && now - used.wrote <= RECENTLY {
        (0, -used.wrote)
    } else if used.running {
        (1, -used.wrote.max(used.active))
    } else {
        (2, -used.wrote.max(used.active))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guess {
    /// Its place in the list that was asked about.
    pub index: usize,
    /// The words say it is for this one.
    pub sure: bool,
}

/// The chat `text` is for. `targets` are in the order of the list, `used` belongs to them, and
/// `on_screen` is the id of the chat the user looked at or drew on.
pub fn guess(
    text: &str,
    targets: &[Target],
    used: &[Used],
    on_screen: Option<&str>,
) -> Option<Guess> {
    let place = |found: &Target| targets.iter().position(|target| target.id == found.id);
    let sure = !words::takes_back(text);
    if let Some(index) = words::named(text, targets).and_then(place) {
        // CDXC:HeyGhostex 2026-12-26 WHY: "in the same style as the one from Maestro" went to Maestro at once: a project named in passing looks just like "in Maestro…".
        let sure = sure && words::addresses(text, &targets[index]);
        return Some(Guess { index, sure });
    }
    let wrote = |index: usize| used.get(index).map_or(0, |used| used.wrote);
    // Several fit equally well: the one the user talked to last.
    let meant = words::sounds_like(text, targets);
    if let Some(index) = meant.iter().copied().max_by_key(|index| {
        let target = &targets[*index];
        (target.main, target.coordinator, wrote(*index))
    }) {
        return Some(Guess { index, sure });
    }
    let seen = on_screen.and_then(|id| targets.iter().position(|target| target.id == id));
    let last = (0..targets.len()).max_by_key(|index| (wrote(*index), std::cmp::Reverse(*index)));
    seen.or(last).map(|index| Guess { index, sure: false })
}
