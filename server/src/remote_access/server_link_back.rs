//! One approval links both ways (CDXC:ServerLinks 2026-12-05 DECISION in server_links.rs): the
//! owner's app that approves a server link on one computer, and owns this one too, approves the
//! link back here in the same click, with its own owner session here.
//!
//! The asking computer B (where `ghostex computers add` ran) asks A to pair back with a code B made
//! for A's pinned device key only (`this_computer_code` in server_link_dialer.rs, the bound code of
//! CDXC:ServerLinks 2026-11-19 DECISION and 2026-12-05 WHY in pairing_code.rs). `begin_pairing`
//! marks the card that spends that code as A's link back (`linkBackOf` in its approval params, which no caller can set). The app
//! calls `/api/approveServerLinkBack` here with B's own owner session (or a phone with its device
//! token here): that is B's owner's word, proven the way every Approve here is proven, and it
//! approves only that marked card, now or when it arrives within ten minutes. A's word counts for
//! nothing here: A never holds B's owner session, and a card made with any other code is not marked.
//! The approval held here is for that one link only (removed and added again, it is another link),
//! goes when the link ends or is removed, and counts only while its approver still keeps this
//! computer's door: its owner key still enrolled, or its phone still paired (review of #1258).
//! SEE-ALSO: apps/desktop/src/app/owner_security/server_link_back.rs (the app's side),
//! server/src/remote_access/pair_device.rs (`begin_pairing`), server/src/security/policy.rs
//! (`DOOR_SESSION_ENDPOINTS`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use rusqlite::Connection;

use crate::paths::GxserverPaths;
use crate::security::{Principal, SecurityState};
use crate::server::AppState;
use ghostex_gx_protocol::approval::ApproverPresence;

use super::repository::{PairedDeviceStatus, RemotePairingRepository};
use super::server_links::{self as links, LinkState, OutgoingLink};

/// Approves the link back of a server link this computer started, with its owner's own word.
pub const APPROVE_SERVER_LINK_BACK_ENDPOINT: &str = "/api/approveServerLinkBack";
/// The approval params key `begin_pairing` sets on a link back's card: the server id it links.
pub const LINK_BACK_OF: &str = "linkBackOf";
/// How long an owner's approval waits here for the link back's card.
const WAITS_FOR_MS: u64 = 10 * 60 * 1000;

/// An owner's approval of a link back that hasn't arrived yet, for one link only.
struct Approved {
    by: Principal,
    until_ms: u64,
    /// The link it was given for (`link_instance`): a link removed and added again is another
    /// link, and the approval is not spent on it (review of #1258, finding 1).
    link: (String, u64, Option<String>),
}

/// What tells one of this computer's own links apart from a later one to the same server: its
/// address, when it was made, and the device key it pinned.
fn link_instance(link: &OutgoingLink) -> (String, u64, Option<String>) {
    (
        link.address.clone(),
        link.created_at_ms,
        link.peer_device_key.clone(),
    )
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
    /*
    CDXC:ServerLinks 2026-12-06 FIX:
    Security review of #1258: the same click approved the link back here without this computer's "Require Touch ID or password to approve" (Settings › Security, `approvalsRequirePresence`), which every other Approve here asks for first. With the switch on, the app now shows this computer's presence prompt (Touch ID, Windows Hello or the password; the phone's Face ID or fingerprint) before it calls this route and says so (`presenceConfirmed`), and this route refuses an approval that doesn't, or that comes from an app whose owner key can show no prompt at all (a test copy's file-store key, presence `none`). Refused, nothing is held, and the link back's own card waits here for its owner as before. Like every plain Approve here, the prompt is the approving app's or phone's own; gxserver can't see it, so it checks the app's word and the key's kind.
    */
    if crate::server::approvals_require_presence(state) {
        let confirmed = params.get("presenceConfirmed").and_then(Value::as_bool) == Some(true);
        let cannot_prompt = match caller {
            Principal::Owner { device_id } => state
                .security
                .listed_owner_keys()
                .iter()
                .filter(|key| &key.device_id == device_id)
                .all(|key| key.presence == ApproverPresence::NoPrompt),
            _ => false,
        };
        if !confirmed || cannot_prompt {
            return Err((
                403,
                format!(
                    "{here} asks for Touch ID, Windows Hello or your password before an Approve (Settings › Agent Permissions), and this approval came without it, so the link back was not approved. Approve its card on {here}, or on a phone paired with it."
                ),
            ));
        }
    }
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
                link: link_instance(link),
            },
        );
    // Only held here so far: the card's own approval is logged when it is spent (review of #1258,
    // finding 2), and nothing more when no card comes within ten minutes.
    crate::audit::record(
        crate::audit::Action::new(
            "computers.serverLinkBack",
            format!(
                "Will approve {name}'s link back to this computer when its card arrives within ten minutes (approved with the same click as the link on {name})"
            ),
        )
        .target(name),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Pending,
        None,
    );
    // Its card may already wait here.
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| (500, format!("{error:#}")))?;
    let mut approved_now = false;
    for approval_id in state
        .remote_pairing_runtime
        .waiting_link_back(&server_id, now)
    {
        approved_now |= approve_if_owner_approved(
            &state.security,
            &state.paths,
            &db,
            &approval_id,
            &server_id,
            now,
        );
    }
    Ok(json!({ "approved": true, "linkedNow": approved_now }))
}

/// The link to `server_id` ended or was removed here: an approval held for its link back goes
/// with it (review of #1258, finding 1).
pub(crate) fn forget(server_id: &str) {
    approved()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(server_id);
}

/// Whether `by` still keeps this computer's door now: an owner session's key is still enrolled
/// (and not retired), or a phone is still paired with its own token (review of #1258, finding 1:
/// `keeps_door` alone trusts the principal's kind, and the owner may have removed it meanwhile).
fn still_keeps_door(security: &SecurityState, db: &Connection, by: &Principal) -> bool {
    if !security.keeps_door(by) {
        return false;
    }
    match by {
        Principal::Owner { device_id } => security
            .listed_owner_keys()
            .iter()
            .any(|key| &key.device_id == device_id),
        Principal::Device { device_id } => RemotePairingRepository::new(db)
            .find_device(device_id)
            .ok()
            .flatten()
            .is_some_and(|device| {
                device.status == PairedDeviceStatus::Paired && device.api_token_hash.is_some()
            }),
        _ => false,
    }
}

/// A link back's card (`linkBackOf` = `server_id`) was just made, or already waits: approves it
/// when this computer's owner approved that link back here in the last ten minutes, for the link
/// that is still here, and still keeps this computer's door; as that owner, worded as a server
/// link. Spends that approval.
pub(crate) fn approve_if_owner_approved(
    security: &SecurityState,
    paths: &GxserverPaths,
    db: &Connection,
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
    let same_link = links::read(paths)
        .outgoing_for_server(server_id)
        .is_some_and(|link| link.state != LinkState::Ended && link_instance(link) == owner.link);
    if !same_link || !still_keeps_door(security, db, &owner.by) {
        return false;
    }
    let Ok(request) = security.approvals.approve_plain_understanding(
        approval_id,
        &owner.by,
        now_ms,
        false,
        &[ghostex_gx_protocol::approval::UNDERSTANDS_SERVER_LINK.to_string()],
        None,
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
        crate::audit::Outcome::ApprovedBy(crate::server::approved_on(&owner.by)),
        Some(crate::audit::ApprovalRef::from(&request)),
    );
    security.publish(crate::security::SecurityEvent::ApprovalApproved {
        request,
        key_id: owner.by.kind().to_string(),
    });
    true
}
