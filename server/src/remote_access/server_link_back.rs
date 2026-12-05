//! One approval links both ways (CDXC:ServerLinks 2026-12-05 DECISION in server_links.rs): the
//! owner's app that approves a server link on one computer, and owns this one too, approves the
//! link back here in the same click, with its own owner session here.
//!
//! The asking computer B (where `ghostex computers add` ran) asks A to pair back with a code B made
//! for A's pinned device key only (`this_computer_code` in server_link_dialer.rs, the bound code of
//! CDXC:ServerLinks 2026-12-05 in pairing_code.rs). `begin_pairing` marks the card that spends that
//! code as A's link back (`linkBackOf` in its approval params, which no caller can set). The app
//! calls `/api/approveServerLinkBack` here with B's own owner session (or a phone with its device
//! token here): that is B's owner's word, proven the way every Approve here is proven, and it
//! approves only that marked card, now or when it arrives within ten minutes. A's word counts for
//! nothing here: A never holds B's owner session, and a card made with any other code is not marked.
//! SEE-ALSO: apps/desktop/src/app/owner_security/server_link_back.rs (the app's side),
//! server/src/remote_access/pair_device.rs (`begin_pairing`), server/src/security/policy.rs
//! (`DOOR_SESSION_ENDPOINTS`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::security::{Principal, SecurityState};
use crate::server::AppState;

use super::server_links::{self as links, LinkState};

/// Approves the link back of a server link this computer started, with its owner's own word.
pub const APPROVE_SERVER_LINK_BACK_ENDPOINT: &str = "/api/approveServerLinkBack";
/// The approval params key `begin_pairing` sets on a link back's card: the server id it links.
pub const LINK_BACK_OF: &str = "linkBackOf";
/// How long an owner's approval waits here for the link back's card.
const WAITS_FOR_MS: u64 = 10 * 60 * 1000;

/// An owner's approval of a link back that hasn't arrived yet.
struct Approved {
    by: Principal,
    until_ms: u64,
}

/// By the server id of the computer whose link back the owner approved.
fn approved() -> &'static Mutex<HashMap<String, Approved>> {
    static APPROVED: OnceLock<Mutex<HashMap<String, Approved>>> = OnceLock::new();
    APPROVED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `/api/approveServerLinkBack` `{ serverId }`: the owner approves `serverId`'s link back here.
pub(crate) fn answer(
    state: &AppState,
    caller: &Principal,
    params: &Value,
) -> Result<Value, (u16, String)> {
    let here = crate::connected_computers::this_computer_name();
    // Only this computer's owner: its app's owner session or a paired phone. Never the token
    // file (a terminal, an agent, an app reaching it over SSH) and never another computer.
    if !matches!(caller, Principal::Owner { .. } | Principal::Device { .. }) {
        return Err((
            403,
            format!(
                "Only Ghostex on a computer or phone that owns {here} can approve a link to it."
            ),
        ));
    }
    let server_id = params
        .get("serverId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or((400, "serverId is required.".to_string()))?
        .to_string();
    let file = links::read(&state.paths);
    // Only a link this computer started (`ghostex computers add` here), which asks to be linked back.
    let Some(link) = file
        .outgoing_for_server(&server_id)
        .filter(|link| link.connect_back && link.state != LinkState::Ended)
    else {
        return Err((
            404,
            format!("{here} has no server link waiting to be linked back with that computer."),
        ));
    };
    if file.pin_for_server(&server_id).is_some() {
        return Ok(json!({ "alreadyLinked": true }));
    }
    let name = link.name.clone();
    let now = crate::security::now_ms();
    approved()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            server_id.clone(),
            Approved {
                by: caller.clone(),
                until_ms: now + WAITS_FOR_MS,
            },
        );
    crate::audit::record(
        crate::audit::Action::new(
            "computers.serverLinkBack",
            format!("Approved {name}'s link back to this computer with the same click"),
        )
        .target(name),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Done,
        None,
    );
    // Its card may already wait here.
    let mut approved_now = false;
    for approval_id in state
        .remote_pairing_runtime
        .waiting_link_back(&server_id, now)
    {
        approved_now |= approve_if_owner_approved(&state.security, &approval_id, &server_id, now);
    }
    Ok(json!({ "approved": true, "linkedNow": approved_now }))
}

/// A link back's card (`linkBackOf` = `server_id`) was just made, or already waits: approves it
/// when this computer's owner approved that link back here in the last ten minutes, as that
/// owner, worded as a server link. Spends that approval.
pub(crate) fn approve_if_owner_approved(
    security: &SecurityState,
    approval_id: &str,
    server_id: &str,
    now_ms: u64,
) -> bool {
    let Some(owner) = approved()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(server_id)
        .filter(|owner| owner.until_ms > now_ms)
    else {
        return false;
    };
    let Ok(request) = security.approvals.approve_plain_understanding(
        approval_id,
        &owner.by,
        now_ms,
        false,
        &[ghostex_gx_protocol::approval::UNDERSTANDS_SERVER_LINK.to_string()],
    ) else {
        return false;
    };
    // Logged and announced as the route's Approve is (`/api/approveApprovalRequest`), so its card
    // closes wherever it shows.
    let mut logged = crate::audit::Action::new("approval.approved", request.summary.clone());
    if let Some(target) = &request.target {
        logged = logged.target(target.clone());
    }
    crate::audit::record(
        logged,
        crate::audit::Actor::from(&owner.by),
        crate::audit::Outcome::Done,
        Some(crate::audit::ApprovalRef::from(&request)),
    );
    security.publish(crate::security::SecurityEvent::ApprovalApproved {
        request,
        key_id: owner.by.kind().to_string(),
    });
    true
}
