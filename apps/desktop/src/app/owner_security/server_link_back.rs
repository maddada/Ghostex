//! One approval links both ways, the app's side (CDXC:ServerLinks 2026-12-05 DECISION in
//! server/src/remote_access/server_links.rs, user: "One approval if I own both"). When this app
//! approves a server link's first card on one computer and also owns the computer that asked (it
//! holds an owner session there already), the same click tells that computer, with that owner
//! session, to approve the link back. That computer checks it as its own owner's Approve and
//! approves only the link back's own card (server/src/remote_access/server_link_back.rs). Where this
//! app holds no owner session on the asking computer, nothing is sent and its second card waits for
//! its owner as before; this never asks that computer to let this app in.
//! SEE-ALSO: owner_security/ui.rs (the card's Approve), owner_security/mod.rs (`is_door_call`).

use ghostex_gx_protocol::approval::ApprovalRequest;
use serde_json::json;

use super::{Transport, ensure_owner_session, in_security_flow, rpc, text, with_session};

/// The asking computer's route that takes its owner's Approve of the link back.
pub(crate) const APPROVE_SERVER_LINK_BACK: &str = "/api/approveServerLinkBack";

/// [`approve_link_back_too`] on a thread of its own, so the card's Approve answers at once: asking
/// each connected computer for its server id may wait on a slow one.
pub(crate) fn approve_link_back_too_in_background(
    approved_on: Transport,
    request: ApprovalRequest,
    candidates: Vec<Transport>,
) {
    if candidates.is_empty()
        || ghostex_gx_protocol::plain_ask::server_link_asking_server_id(&request).is_none()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("server-link-back".to_string())
        .spawn(move || {
            approve_link_back_too(&approved_on, &request, candidates);
        });
}

/// After this app approved `request` on `approved_on`: when it is a server link's first card and
/// one of `candidates` (this computer and the connected ones) is the computer that asked, and this
/// app already holds an owner session there, approves the link back there too. Answers that
/// computer's transport when it did. Blocks: never on the main thread.
pub(crate) fn approve_link_back_too(
    approved_on: &Transport,
    request: &ApprovalRequest,
    candidates: Vec<Transport>,
) -> Option<Transport> {
    let asking = ghostex_gx_protocol::plain_ask::server_link_asking_server_id(request)?;
    let server_id = |transport: &Transport| {
        in_security_flow(|| rpc(transport, "/api/securityStatus", json!({})))
            .ok()
            .and_then(|status| text(&status, "serverId"))
    };
    let approver = server_id(approved_on)?;
    if approver == asking {
        return None;
    }
    /*
    CDXC:ServerLinks 2026-12-05 WHY:
    Review of #1258 (finding 3): a server id has only about 360 values (server/src/ids.rs), so two of the user's computers can share one, and the card on the approving computer names nothing else that tells the asking computer apart (its device key and address stay in that computer's own pairing). So the app never guesses: it approves the way back only when exactly one computer it reaches reports the asking id, and otherwise sends nothing, so the second card waits for its owner as before. The same computer added twice (over SSH and through Easy Connect) counts as two here and gets the second card too: from the id alone it can't be told apart from two computers.
    */
    let mut matching = candidates
        .into_iter()
        .filter(|candidate| server_id(candidate).as_deref() == Some(asking.as_str()));
    let far = matching.next()?;
    if matching.next().is_some() {
        log::info!(
            "server link back not approved with the same click: more than one computer reports server id {asking}"
        );
        return None;
    }
    // Only an owner session this app already has or opens without a card: the click proves
    // nothing to that computer otherwise, and its second card waits for its owner.
    ensure_owner_session(&far, false);
    if !with_session(&far.key(), |session| session.token.is_some()) {
        log::info!("server link back not approved with the same click: no owner session there");
        return None;
    }
    /*
    CDXC:ServerLinks 2026-12-06 FIX:
    Security review of #1258: the same click skipped the asking computer's own "Require Touch ID or password to approve" (Settings › Agent Permissions there). Where that computer asks for it (or doesn't answer whether it does), its presence prompt shows first, as for any Approve of a card there (`plain::approve_plain`), and nothing is sent unless the owner passes it; gxserver there refuses a link-back approval without it (`answer` in server/src/remote_access/server_link_back.rs). A test copy (`GHOSTEX_OWNER_KEYS_STORE=file`) has no prompt, so it never approves the way back where the switch is on.
    */
    let Some(approvals) = super::plain::server_approvals(&far) else {
        log::info!(
            "server link back not approved with the same click: no answer about its approval settings"
        );
        return None;
    };
    if approvals.require_presence {
        let reason = format!(
            "let {} link its agents with {}",
            super::plain::transport_place(approved_on),
            super::plain::transport_place(&far)
        );
        if let Err(error) = ghostex_owner_keys::confirm_presence(&reason) {
            log::info!(
                "server link back not approved with the same click: its presence prompt did not pass ({error})"
            );
            return None;
        }
    }
    match in_security_flow(|| {
        rpc(
            &far,
            APPROVE_SERVER_LINK_BACK,
            json!({ "serverId": approver, "presenceConfirmed": approvals.require_presence }),
        )
    }) {
        Ok(_) => Some(far),
        Err((_, message)) => {
            log::info!("server link back not approved with the same click: {message}");
            None
        }
    }
}
