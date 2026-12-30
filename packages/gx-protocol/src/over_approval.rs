//! What gxserver says to an Allow or Deny that arrives for an agent's approval which is already
//! over. The chat core reads the same words to take the card away instead of offering it again,
//! and an older client shows them as they are.

/// Allowed or denied by the user, on any card or computer.
pub const ALREADY_ALLOWED: &str = "Already allowed.";
pub const ALREADY_DENIED: &str = "Already denied.";
pub const ALREADY_ALLOWED_BY_AUTOPILOT: &str = "Already allowed by Autopilot.";
pub const ALREADY_DENIED_BY_AUTOPILOT: &str = "Already denied by Autopilot.";
/// Nobody knows how it ended: answered in the terminal, or the agent went on without it.
pub const ALREADY_OVER: &str = "This approval is already over. There is nothing left to do.";

/// The words for an approval that ended as `allowed`, answered by Autopilot or by the user.
pub fn already_answered(allowed: bool, by_autopilot: bool) -> &'static str {
    match (allowed, by_autopilot) {
        (true, true) => ALREADY_ALLOWED_BY_AUTOPILOT,
        (true, false) => ALREADY_ALLOWED,
        (false, true) => ALREADY_DENIED_BY_AUTOPILOT,
        (false, false) => ALREADY_DENIED,
    }
}

/// Whether a refused Allow (`allows`) or Deny says that this very thing was picked already, so the
/// press has nothing to report. [`ALREADY_OVER`] is none: it may have ended the other way.
pub fn already_as_pressed(message: &str, allows: bool) -> bool {
    [false, true]
        .map(|by_autopilot| already_answered(allows, by_autopilot))
        .contains(&message.trim())
}

/// Whether a refused answer says its approval is over, so its card has nothing left to ask.
pub fn is_over(message: &str) -> bool {
    [
        ALREADY_ALLOWED,
        ALREADY_DENIED,
        ALREADY_ALLOWED_BY_AUTOPILOT,
        ALREADY_DENIED_BY_AUTOPILOT,
        ALREADY_OVER,
    ]
    .contains(&message.trim())
}
