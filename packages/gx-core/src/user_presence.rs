//! Whether somebody is really at this computer, so "it is on screen" may count as "it was seen".
//!
//! The host reads the computer (its idle time, its lock, its display) and its own input; the rule
//! is here, so the desktop and the web build decide the same way.
//!
//! CDXC:Notifications 2026-12-17 DECISION:
//! User, on GitHub #1816 (a notification was marked read 5 ms after it was made, because its chat
//! was open on a computer nobody was using): "please fix". A chat on screen counts as seen only
//! while its window is focused and the keyboard or mouse was used in the last
//! [`SEEN_INPUT_LIMIT`]; a locked computer or a sleeping display never counts.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/client_presence.rs (asks, and tells gxserver as
//! `userPresent`), apps/desktop/src/app/gx_store/computer_presence.rs and its web stand-in in
//! apps/gpui-web (the readings), server/src/client_presence.rs (`is_session_viewed`).

use std::time::Duration;

/// How long after the last keyboard or mouse input somebody still counts as being there.
pub const SEEN_INPUT_LIMIT: Duration = Duration::from_secs(60);

/// What the computer itself says about its user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComputerPresence {
    /// The screen is locked or the display is asleep.
    pub away: bool,
    /// Whether any app got keyboard or mouse input within [`SEEN_INPUT_LIMIT`]; `None` when this
    /// computer cannot tell.
    pub recent_input: Option<bool>,
}

/// Whether somebody is there. `app_input_age` is the time since Ghostex itself last got input,
/// which is all there is to go by when the computer cannot tell.
pub fn user_is_present(
    computer: Option<ComputerPresence>,
    app_input_age: Option<Duration>,
) -> bool {
    let computer = computer.unwrap_or_default();
    if computer.away {
        return false;
    }
    computer.recent_input == Some(true) || app_input_age.is_some_and(|age| age < SEEN_INPUT_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JUST_NOW: Option<Duration> = Some(Duration::from_secs(5));
    const LONG_AGO: Option<Duration> = Some(Duration::from_secs(720));

    fn computer(away: bool, recent_input: Option<bool>) -> Option<ComputerPresence> {
        Some(ComputerPresence { away, recent_input })
    }

    #[test]
    fn an_unattended_computer_has_nobody_there() {
        assert!(!user_is_present(computer(false, Some(false)), LONG_AGO));
        assert!(!user_is_present(computer(false, Some(false)), None));
    }

    #[test]
    fn input_in_any_app_or_in_ghostex_means_somebody_is_there() {
        assert!(user_is_present(computer(false, Some(true)), LONG_AGO));
        assert!(user_is_present(computer(false, Some(false)), JUST_NOW));
    }

    #[test]
    fn a_locked_or_sleeping_screen_is_never_seen() {
        assert!(!user_is_present(computer(true, Some(true)), JUST_NOW));
    }

    #[test]
    fn without_a_reading_only_input_in_ghostex_counts() {
        for unknown in [None, computer(false, None)] {
            assert!(user_is_present(unknown, JUST_NOW));
            assert!(!user_is_present(unknown, Some(SEEN_INPUT_LIMIT)));
            assert!(!user_is_present(unknown, None));
        }
    }
}
