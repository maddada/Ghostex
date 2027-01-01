//! Who may let a server link in ([`link_approval`]): only an Approve from this computer's
//! Ghostex app (its owner session) or a paired phone, from a card that words the ask as a link.
//! An Approve from a terminal (the token file the `ghostex` CLI and agents read), an agent's own
//! session token, another computer or anything else is refused. The desktop card's keyboard
//! (CDXC:AppModal 2026-12-06 in apps/desktop/src/app/window/notice_modal.rs) sends the same
//! approval as a click, so it lands in the first group and changes nothing here.

use super::*;
use crate::security::{ActionRequest, ApprovalStore, Principal, SessionRole};
use ghostex_gx_protocol::approval::{
    ApprovalRequest, ApprovalRequester, SensitiveAction, UNDERSTANDS_SERVER_LINK,
};

/// This computer, with an owner, asked by m7-arch.
const SIDES: LinkSides<'static> = LinkSides {
    here: "M7-Desktop",
    asking: "m7-arch",
    here_has_owner: true,
};

const NOW: u64 = 1_000_000;

/// A computer's link ask, approved by `by` through the store's real plain approval.
fn approved_by(by: &Principal, understands: &[&str]) -> ApprovalRequest {
    let store = ApprovalStore::default();
    let ask = ActionRequest::new(
        SensitiveAction::PairingApproveDevice,
        "Let \"m7-arch\" link its agents with this computer through Easy Connect",
    );
    // The asking computer, never one of the approvers below (the store refuses a request
    // approving itself before `link_approval` is reached).
    let created = store.create(
        &Principal::Peer {
            server_id: "S_ASKING".to_string(),
            name: "m7-arch".to_string(),
            user_acted: None,
        },
        ApprovalRequester {
            kind: "peer".to_string(),
            label: "m7-arch".to_string(),
            ..ApprovalRequester::default()
        },
        &ask,
        NOW,
    );
    let understands: Vec<String> = understands.iter().map(|word| word.to_string()).collect();
    store
        .approve_plain_understanding(&created.request.id, by, NOW + 1, false, &understands, None)
        .expect("the store takes the approval")
}

#[test]
fn the_app_and_a_paired_phone_let_a_link_in() {
    for by in [
        Principal::Owner {
            device_id: "dev_mac".to_string(),
        },
        Principal::Device {
            device_id: "dev_phone".to_string(),
        },
    ] {
        assert_eq!(
            link_approval(&approved_by(&by, &[UNDERSTANDS_SERVER_LINK]), &SIDES),
            Ok(()),
            "{by:?}"
        );
    }
}

#[test]
fn a_terminal_an_agent_or_another_computer_never_does() {
    for by in [
        // The token file: `ghostex` in a terminal, or an agent that reads it.
        Principal::LocalAgent,
        Principal::Session {
            project_id: "P1".to_string(),
            session_id: "G1".to_string(),
            role: SessionRole::Agent,
        },
        Principal::Peer {
            server_id: "S1".to_string(),
            name: "m7-arch".to_string(),
            user_acted: None,
        },
        Principal::Guest {
            share_id: "share".to_string(),
        },
        Principal::Extension {
            extension_id: "ext".to_string(),
        },
        Principal::Anonymous,
    ] {
        let verdict = link_approval(&approved_by(&by, &[UNDERSTANDS_SERVER_LINK]), &SIDES);
        assert!(
            verdict.is_err_and(|why| why.starts_with("It was approved in M7-Desktop's terminal")),
            "{by:?} must not let a link in"
        );
    }
}

#[test]
fn an_app_that_shows_it_as_a_plain_connection_does_not_either() {
    let owner = Principal::Owner {
        device_id: "dev_mac".to_string(),
    };
    assert!(link_approval(&approved_by(&owner, &[]), &SIDES).is_err());
}
