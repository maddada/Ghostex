//! Noticing, in a loop that looks all the time, that the computer slept since the last look.
use std::time::{Duration, SystemTime};

/// A loop that didn't get to look for this long slept with the computer. One look of an Easy
/// Connect link takes up to about 16 s (a probe and two looks for the relay).
const SLEPT_AFTER: Duration = Duration::from_secs(25);

pub struct SleepWatch(SystemTime);

impl Default for SleepWatch {
    fn default() -> Self {
        Self(SystemTime::now())
    }
}

impl SleepWatch {
    /// Whether the computer slept since the last call. By the clock on the wall: the other one
    /// stands still while a Mac or a Linux computer sleeps.
    pub fn slept(&mut self) -> bool {
        let away = self.0.elapsed().unwrap_or_default();
        self.0 = SystemTime::now();
        away >= SLEPT_AFTER
    }
}
