//! What a row shows from the press on Pin, Park, Star, a tag, Snooze or Wake until its computer
//! answers, and what a refusal says.
//!
//! CDXC:Sessions 2026-12-24 DECISION:
//! User, on the page "What else can feel instant", picked "Pin, park and snooze a chat": the row
//! moves at once. If it fails, the row goes back and a notice says why; before, nothing moved until
//! the computer answered, and a failed pin said nothing. Sleep and wake stay as they are, because a
//! computer may decline to put a working chat to sleep (sidebar_lifecycle.rs in the desktop app).

use serde_json::Value;

use crate::keys::SessionKey;
use crate::overlay::SessionPatch;

use super::flags::session_flags_of;
use super::lifecycle::LIFECYCLE_PATCH_TTL_MS;
use super::resolve::text_field;
use super::snooze::{snooze_request, SnoozeCall, LIFECYCLE_FAILURE_DESCRIPTION};

/// Under every such notice.
pub(super) const PRESS_FAILURE_DESCRIPTION: &str =
    "It's back as it was. Check that its computer is on, then try again.";

/// One press: the row it is on, and what that row shows from now on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPress {
    pub session: SessionKey,
    pub patch: SessionPatch,
    /// The notice's title when the computer refuses it or can't be reached.
    pub failure_title: &'static str,
    pub failure_description: &'static str,
}

/// What pressing `message` shows at once, on a row of any computer. `None` for a payload whose
/// result only its computer can tell (a sleep, a fork).
pub fn session_press(message: &Value, now_ms: u64) -> Option<SessionPress> {
    if let Some((flags, _)) = session_flags_of(message, false) {
        let session = SessionKey::parse_sidebar_session_id(text_field(message, "sessionId")?)?;
        let failure_title = match (flags.is_pinned, flags.is_parked) {
            (Some(true), _) => "Couldn't pin the chat",
            (Some(false), _) => "Couldn't unpin the chat",
            (_, Some(true)) => "Couldn't park the chat",
            (_, Some(false)) => "Couldn't unpark the chat",
            _ => "Couldn't change the chat's tag",
        };
        return Some(SessionPress {
            patch: flags.to_patch(now_ms),
            session,
            failure_title,
            failure_description: PRESS_FAILURE_DESCRIPTION,
        });
    }
    let request = snooze_request(message)?;
    let until = match request.call {
        SnoozeCall::Snooze => Some(text_field(message, "snoozedUntil")?.to_string()),
        SnoozeCall::Unsnooze => None,
    };
    Some(SessionPress {
        patch: SessionPatch::empty(now_ms.saturating_add(LIFECYCLE_PATCH_TTL_MS))
            .with_snoozed_until(until),
        failure_title: request.call.failure_title(),
        failure_description: LIFECYCLE_FAILURE_DESCRIPTION,
        session: request.session,
    })
}
