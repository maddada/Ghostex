//! The sizes of the bar's four seats, for a chat's Catch up and the full Inbox's: the same on every
//! card of a window, whatever the seats hold, so none of them ever moves.
//! SEE-ALSO: gx-chat-core extras/inbox_catch_up/seats.rs (what each holds, and the user's decision).

/// The room between two seats.
pub(crate) const SEATS_GAP: f32 = 8.0;
/// Snooze, Reply, Open or Discard; and the last one, Seen or the arrow that goes on.
const SEAT: f32 = 124.0;
const LAST: f32 = 124.0;
/// How a seat's width is shared out where four don't have their full one.
const LAST_SHARE: f32 = LAST / SEAT;
/// A narrower seat has only its word.
const KEYS_FROM: f32 = 88.0;
/// Several words (Add to Chat) have full letters from here on.
pub(crate) const WORDS_FROM: f32 = 110.0;

/// In lengths of the bar's own scale.
#[derive(Clone, Copy)]
pub(crate) struct SeatSizes {
    pub(crate) seat: f32,
    pub(crate) last: f32,
    /// Their icons and keys have room beside the word.
    pub(crate) roomy: bool,
}

/// The seats of a bar that is `room` wide.
pub(crate) fn seat_sizes(room: f32) -> SeatSizes {
    let seat = ((room - 3.0 * SEATS_GAP) / (3.0 + LAST_SHARE)).clamp(0.0, SEAT);
    SeatSizes {
        seat,
        last: seat * LAST_SHARE,
        roomy: seat >= KEYS_FROM,
    }
}
