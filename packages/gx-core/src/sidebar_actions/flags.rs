//! Pin, unpin, park, unpark and tag: one call, one shared planner.
//!
//! CDXC:Sessions 2026-09-20 WHY:
//! Four sidebar commands are the same call with different fields (`setSessionPinned`,
//! `setSessionParked`, `setSessionTag`, `setSessionFavorite`), so they are one planner rather than
//! four: `/api/updateSession` with whichever flags the payload names. Two details are easy to lose
//! and both are ported here rather than rediscovered:
//!
//! - Setting a TAG also sets `isFavorite`, derived from whether the tag is `favorite`. The
//!   TypeScript writes both in one call and a port that sent only the tag would leave the star
//!   and the tag disagreeing until the daemon's own row arrived.
//! - `/api/updateSession` clears a tag with an explicit `null`, and a presentation row models "no
//!   tag" as an ABSENT field. The optimistic patch therefore writes absence, not null, so it
//!   predicts the shape the daemon will send back.
//!
//! **No tag catalog is read here, by either side.** The three catalogs M4d separated (this
//! computer's for which filters exist and for pruning, every machine's merged for a label, the
//! row's own machine's for its submenu) are all inputs to BUILDING the menu, which M4c already
//! owns. The action carries the tag id the chosen row was built with and passes it through
//! untouched, so there is no catalog choice left to get wrong at this point.
//!
//! The press shows the new value at once and a refused call takes it back (`press.rs`).
//!
//! Ported from `updateSessionFlags` and `setSessionParked` in the deleted
//! `gxserver-runtime/sessions-and-focus.ts` (see git history).
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/sidebar_flags.rs.

use serde_json::{json, Map, Value};

use crate::keys::SessionKey;
use crate::overlay::SessionPatch;
use crate::selectors::QUICK_AUTOMATIONS_PROJECT_ID;

use super::lifecycle::LIFECYCLE_PATCH_TTL_MS;
use super::resolve::text_field;

/// The flags one payload names. A field left `None` is one the call does not mention, which the
/// daemon then leaves alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionFlags {
    pub is_pinned: Option<bool>,
    pub is_parked: Option<bool>,
    pub is_favorite: Option<bool>,
    /// `Some(None)` is the explicit clear.
    pub session_tag: Option<Option<String>>,
    /// A pin dropped at a position in Pinned names the order the row takes there, which gxserver
    /// keeps instead of putting a newly pinned row at the bottom (sidebar_drag/session_drop.rs).
    pub sidebar_order: Option<i64>,
}

impl SessionFlags {
    /// The call's body, in the order the TypeScript spreads it: the flags, then the ids. The same
    /// body on either machine: a remote leg spreads the same flags over that machine's raw ids.
    pub(super) fn to_params(&self, session: &SessionKey) -> Value {
        let mut params = Map::new();
        if let Some(is_favorite) = self.is_favorite {
            params.insert("isFavorite".to_string(), Value::Bool(is_favorite));
        }
        if let Some(is_parked) = self.is_parked {
            params.insert("isParked".to_string(), Value::Bool(is_parked));
        }
        if let Some(is_pinned) = self.is_pinned {
            params.insert("isPinned".to_string(), Value::Bool(is_pinned));
        }
        if let Some(sidebar_order) = self.sidebar_order {
            params.insert("sidebarOrder".to_string(), Value::from(sidebar_order));
        }
        if let Some(session_tag) = &self.session_tag {
            params.insert(
                "sessionTag".to_string(),
                session_tag
                    .as_ref()
                    .map_or(Value::Null, |tag| Value::String(tag.clone())),
            );
        }
        params.insert(
            "projectId".to_string(),
            Value::String(session.project_id.clone()),
        );
        params.insert(
            "sessionId".to_string(),
            Value::String(session.session_id.clone()),
        );
        Value::Object(params)
    }

    /// What the row shows from the press until the daemon says it.
    pub(super) fn to_patch(&self, now_ms: u64) -> SessionPatch {
        let mut patch = SessionPatch::empty(now_ms.saturating_add(LIFECYCLE_PATCH_TTL_MS));
        if let Some(is_pinned) = self.is_pinned {
            patch = patch.with_pinned(is_pinned);
        }
        if let Some(is_parked) = self.is_parked {
            patch = patch.with_parked(is_parked);
        }
        if let Some(is_favorite) = self.is_favorite {
            patch = patch.with_favorite(is_favorite);
        }
        if let Some(session_tag) = &self.session_tag {
            patch = patch.with_session_tag(session_tag.clone());
        }
        if let Some(sidebar_order) = self.sidebar_order {
            patch = patch.with_sidebar_order(sidebar_order);
        }
        patch
    }
}

/// What the host must call, and what follows a sleep when parking is configured to sleep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlagsRequest {
    pub session: SessionKey,
    pub rpc_path: &'static str,
    pub rpc_params: Value,
    pub flags: SessionFlags,
    /// Parking also sleeps when `sleepSessionWhenParking` is on. The sleep runs after the flag
    /// call has come back, through the lifecycle path that already owns it.
    pub then_sleep: bool,
}

impl FlagsRequest {
    pub fn to_json(&self) -> Value {
        json!({
            "rpc": { "path": self.rpc_path, "params": self.rpc_params },
            "thenSleep": self.then_sleep,
        })
    }
}

/// The four flag payloads, or `None` when this file does not own one.
///
/// `sleep_session_when_parking` is the setting the host reads; it only matters for a park.
///
/// Refused, with the reason at each refusal: a browser row is an app tab with no daemon session
/// behind it, and the Quick Automations row has no daemon session either. A REMOTE row is answered
/// by `remote.rs` from the same flags (`session_flags_of`). A row the store does not hold is NOT
/// refused, because the TypeScript does not check: it parses the id and calls, and a port that
/// checked would silently do nothing where the shipped code still asks.
pub fn plan_flags_request(
    message: &Value,
    sleep_session_when_parking: bool,
) -> Option<FlagsRequest> {
    let sidebar_session_id = text_field(message, "sessionId")?;
    if sidebar_session_id.starts_with("gpui-browser:") {
        return None;
    }
    let session = SessionKey::parse_sidebar_session_id(sidebar_session_id)?;
    if !session.machine.is_local() || session.project_id == QUICK_AUTOMATIONS_PROJECT_ID {
        return None;
    }
    let (flags, then_sleep) = session_flags_of(message, sleep_session_when_parking)?;
    Some(FlagsRequest {
        rpc_path: "/api/updateSession",
        rpc_params: flags.to_params(&session),
        flags,
        then_sleep,
        session,
    })
}

/// The flags one of the four payloads names, and whether a park also sleeps. One parse for both
/// machines, so a remote pin and a local pin cannot read `pinned` two ways.
pub(super) fn session_flags_of(
    message: &Value,
    sleep_session_when_parking: bool,
) -> Option<(SessionFlags, bool)> {
    let mut then_sleep = false;
    let flags = match text_field(message, "type")? {
        "setSessionPinned" => SessionFlags {
            is_pinned: Some(message.get("pinned")?.as_bool()?),
            sidebar_order: message.get("sidebarOrder").and_then(Value::as_i64),
            ..SessionFlags::default()
        },
        "setSessionParked" => {
            let parked = message.get("parked")?.as_bool()?;
            then_sleep = parked && sleep_session_when_parking;
            SessionFlags {
                is_parked: Some(parked),
                ..SessionFlags::default()
            }
        }
        // A tag and the star are one call: `isFavorite` is whether the tag IS `favorite`.
        "setSessionTag" => {
            let tag = message.get("sessionTag").and_then(|tag| match tag {
                Value::Null => None,
                other => other.as_str().map(str::to_string),
            });
            SessionFlags {
                is_favorite: Some(tag.as_deref() == Some("favorite")),
                session_tag: Some(tag),
                ..SessionFlags::default()
            }
        }
        // The same pair from the other direction: starring sets the `favorite` tag, unstarring
        // clears whatever tag was there.
        "setSessionFavorite" => {
            let favorite = message.get("favorite")?.as_bool()?;
            SessionFlags {
                is_favorite: Some(favorite),
                session_tag: Some(favorite.then(|| "favorite".to_string())),
                ..SessionFlags::default()
            }
        }
        _ => return None,
    };
    Some((flags, then_sleep))
}

/// Whether this payload is one this file answers.
pub fn owns_flags_message(message: &Value) -> bool {
    matches!(
        text_field(message, "type"),
        Some("setSessionPinned" | "setSessionParked" | "setSessionTag" | "setSessionFavorite")
    )
}

/// Every message type this file answers, for a host that wants to count a decline by name.
pub const FLAGS_MESSAGE_TYPES: [&str; 4] = [
    "setSessionPinned",
    "setSessionParked",
    "setSessionTag",
    "setSessionFavorite",
];
