//! When a message goes on without a word: a pause ends what is said, and a little later it goes to the
//! chat that is picked.
//!
//! CDXC:HeyGhostex 2026-12-28 DECISION: User: "Thing that I didn't like just now is when I finished my prompt I had to say over. Like maybe make it take five seconds and then send", "if I stop talking for, let's say not five seconds, let's say seven seconds", and of the chat it had picked: "I don't wanna have to click send it. Either I should say 'send it' [...] and the other thing is maybe you can actually wait for five seconds for this one and send". So both waits are settings (`heyGhostexSendAfterPause`, `heyGhostexSendToPicked`), on by default, and "over" and "send it" stay the fast way.
//!
//! CDXC:HeyGhostex 2026-12-28 WHY: the clock alone may never send. On a busy computer the last words are written seconds after they were spoken, so a pause counts only once everything the microphone heard is written down. In a room that is never silent that would be never: there it counts when speech to text got through the whole pause and found no word in it.

use std::time::{Duration, Instant};

/// A voice heard this recently may be saying more.
pub const STILL_TALKING: Duration = Duration::from_millis(700);
/// Speech to text needs this much of a voice to find a word in it. In a room that is never silent
/// somebody may have begun to speak just before the end, so it has to get this far past it.
const A_WORD: Duration = Duration::from_secs(1);
/// Nobody is surprised: the end of a longer pause is counted down this long.
pub const COUNTED: Duration = Duration::from_secs(3);

/// Speech to text is this far behind what is heard at the most while it keeps up.
const BEHIND: Duration = Duration::from_secs(4);

/// What the microphone and speech to text know.
#[derive(Clone, Copy, Debug)]
pub struct Sound {
    /// When the last word was spoken, or listening began.
    pub word: Instant,
    /// When the microphone last heard something that isn't silence.
    pub loud: Instant,
    /// What was heard up to here is written down.
    pub written: Instant,
}

impl Sound {
    /// Nobody speaks, and no word is still to come.
    pub fn heard_out(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.loud) >= STILL_TALKING
            && (self.loud <= self.word || self.written >= self.loud)
    }

    /// No word was said up to `to`, whatever else is heard.
    pub fn silent_to(&self, to: Instant, now: Instant) -> bool {
        self.heard_out(now) || self.written >= to + A_WORD
    }
}

/// One countdown that ends without a word.
#[derive(Clone, Copy, Debug)]
pub struct ByItself {
    after: Duration,
    /// When it began to be seen.
    seen: Option<Instant>,
    /// When it is over, while it is seen.
    at: Option<Instant>,
}

impl ByItself {
    /// `None` for a wait that is off.
    pub fn new(after: Duration) -> Option<Self> {
        (!after.is_zero()).then_some(Self {
            after,
            seen: None,
            at: None,
        })
    }

    /// From the start: something was said, typed, drawn or pressed.
    pub fn again(&mut self) {
        (self.seen, self.at) = (None, None);
    }

    /// When it is over, for the card to show.
    pub fn at(&self) -> Option<Instant> {
        self.at
    }

    /// Whether the time is over. `since` is when the user last did something. The last seconds are
    /// always seen in full, however late the last word was written.
    pub fn over(&mut self, sound: &Sound, since: Instant, now: Instant) -> bool {
        self.count(sound, since, COUNTED.min(self.after), now)
    }

    /// The same, seen from its start.
    pub fn over_all_seen(&mut self, sound: &Sound, since: Instant, now: Instant) -> bool {
        self.count(sound, since, self.after, now)
    }

    fn count(&mut self, sound: &Sound, since: Instant, seen_for: Duration, now: Instant) -> bool {
        let begins = since + (self.after - seen_for);
        if now < begins || self.seen.is_some_and(|seen| seen < since) {
            self.again();
        }
        if now < begins {
            return false;
        }
        let seen = match self.seen {
            Some(seen) => seen,
            // In a room that is never silent the last words may still come: they start it again.
            None if sound.heard_out(now)
                || sound.written + BEHIND >= now
                || sound.written >= begins =>
            {
                now
            }
            None => return false,
        };
        let at = (since + self.after).max(seen + seen_for);
        (self.seen, self.at) = (Some(seen), Some(at));
        now >= at && sound.silent_to(at, now)
    }
}

/// A message sent too early, or words that are lost, are seen by nobody until it is too late.
#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a pause of seven seconds in steps of 100 ms, as the app does. `sound` answers for a time
    /// in seconds the last word written by then, the last sound, and up to where it is written.
    /// Answers when it was over.
    fn over_at(until: f32, sound: impl Fn(f32) -> (f32, f32, f32)) -> Option<f32> {
        let zero = Instant::now();
        let moment = |at: f32| zero + Duration::from_secs_f32(at.max(0.0));
        let mut pause = ByItself::new(Duration::from_secs(7)).unwrap();
        let mut last = f32::MIN;
        (0..(until * 10.0) as u32)
            .map(|step| step as f32 / 10.0)
            .find(|now| {
                let (word, loud, written) = sound(*now);
                if word != last {
                    last = word;
                    pause.again();
                }
                let sound = Sound {
                    word: moment(word),
                    loud: moment(loud),
                    written: moment(written),
                };
                pause.over(&sound, moment(word), moment(*now))
            })
    }

    fn near(at: Option<f32>, wanted: f32) -> bool {
        at.is_some_and(|at| (at - wanted).abs() <= 0.21)
    }

    #[test]
    fn a_pause_is_over_after_its_time() {
        assert!(near(over_at(20.0, |now| (1.0, 1.0, now - 0.5)), 8.0));
        assert!(ByItself::new(Duration::ZERO).is_none());
    }

    #[test]
    fn a_long_pause_inside_a_sentence_goes_on() {
        // Speaks until 1, again from `from` to 9.5, and all of it is written a second later.
        let speaks = |from: f32, room: bool| {
            over_at(40.0, move |now| {
                let written = now - 1.0;
                let word = if written < from + 0.8 {
                    1.0
                } else {
                    written.min(9.5)
                };
                let loud = if room || (from..9.5).contains(&now) {
                    now
                } else if now < from {
                    1.0
                } else {
                    9.5
                };
                (word, loud, written)
            })
        };
        assert!(near(speaks(6.0, false), 16.5));
        // On the last moment, in a quiet room and in a loud one.
        assert!(near(speaks(7.9, false), 16.5));
        assert!(speaks(7.9, true).is_some_and(|at| at >= 16.4));
    }

    #[test]
    fn words_that_are_written_late_are_waited_for_and_then_counted_down() {
        // Spoken until 3, and written at 14.
        let sound = |now: f32| {
            if now < 14.0 {
                (1.0, 3.0, 1.0)
            } else {
                (3.0, 3.0, now)
            }
        };
        assert!(near(over_at(30.0, sound), 17.0));
        // Never written: it never goes by itself.
        assert_eq!(over_at(120.0, |_| (1.0, 3.0, 1.0)), None);
    }

    #[test]
    fn a_loud_room_is_a_pause_once_it_was_listened_through() {
        assert!(near(over_at(30.0, |now| (1.0, now, now - 2.0)), 11.0));
        // Far behind, it waits until everything is written.
        let late = |now: f32| (1.0, now, if now < 20.0 { 2.0 } else { now - 1.0 });
        assert!(near(over_at(40.0, late), 20.0));
        // On a slow computer it falls behind again and again.
        let slow = |now: f32| (1.0, now, (now / 5.0).floor() * 5.0 - 3.0);
        assert!(over_at(40.0, slow).is_some_and(|at| at <= 21.0));
        assert_eq!(over_at(60.0, |now| (1.0, now, 2.0)), None);
    }

    #[test]
    fn what_the_user_does_starts_it_again() {
        let zero = Instant::now();
        let at = |seconds: u64| zero + Duration::from_secs(seconds);
        let sound = Sound {
            word: at(0),
            loud: at(0),
            written: at(60),
        };
        let mut chat = ByItself::new(Duration::from_secs(5)).unwrap();
        assert!(!chat.over_all_seen(&sound, at(0), at(1)));
        assert!(!chat.over_all_seen(&sound, at(4), at(5)));
        assert_eq!(chat.at(), Some(at(10)));
        assert!(!chat.over_all_seen(&sound, at(4), at(9)));
        assert!(chat.over_all_seen(&sound, at(4), at(10)));
    }
}
