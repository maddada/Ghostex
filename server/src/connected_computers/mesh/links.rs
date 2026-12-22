//! The mesh's links as the relay, the registry and the pair listener see them.
use super::{mesh, Closed, State, BROKEN};
use crate::connected_computers::{pairs, registry::ConnectedComputer};
use anyhow::{Context, Result};
use ghostex_pair_route::{mesh::Access, Pair, Permit};
use std::{net::IpAddr, sync::atomic::Ordering};

use super::Id;

/// The computers the mesh lets agents here reach or names a reason for not doing so. One whose
/// switch was never turned on is left out, so an older link to it keeps working.
pub(in crate::connected_computers) fn list() -> Vec<ConnectedComputer> {
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return vec![];
    };
    let Some(view) = &state.view else {
        return vec![];
    };
    view.members
        .iter()
        .filter(|m| m.end.server_id != state.server_id)
        .filter_map(|m| {
            let usable = state.usable(&m.end.server_id);
            (usable.as_ref().err() != Some(&Closed::Unset))
                .then(|| ConnectedComputer::pair(&m.end.server_id, &m.end.name, usable.is_ok()))
        })
        .collect()
}

/// Whether the mesh forbids agents between here and `server_id` on every link, older ones too.
pub(in crate::connected_computers) fn off(server_id: &str) -> bool {
    if BROKEN.load(Ordering::SeqCst) {
        return true;
    }
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    if state
        .saved
        .blocked
        .get(server_id)
        .is_some_and(|b| b.why == super::Block::Removed)
    {
        return true;
    }
    let Some(view) = &state.view else {
        return false;
    };
    let is_off = |id: &str| {
        view.member(id)
            .is_some_and(|m| Access::from(m.access) == Access::Off)
    };
    // This computer's own switch covers everything its agents reach through a mesh computer.
    view.member(server_id).is_some() && (is_off(server_id) || is_off(&state.server_id))
}

pub(in crate::connected_computers) fn usable_link(server_id: &str) -> bool {
    mesh()
        .as_ref()
        .is_some_and(|state| state.usable(server_id).is_ok())
}

/// Sends one agent call over the mesh link to `server_id`.
pub(in crate::connected_computers) fn send(
    server_id: &str,
    path: &str,
    body: &[u8],
) -> Result<pairs::Reply> {
    let (pair, me, backup) = {
        let guard = mesh();
        let state = guard.as_ref().context("This computer isn't in a mesh.")?;
        let member = match state.usable(server_id) {
            Ok(member) => member,
            Err(closed) => return pairs::access_off_reply(refusal(closed)),
        };
        let (pair, backup) = state
            .pair_with(&member.end)
            .context("This computer isn't in a mesh.")?;
        let me = state.saved.joined.as_ref().map(|j| j.me.clone());
        (pair, me.context("This computer isn't in a mesh.")?, backup)
    };
    pairs::exchange_call(
        pair,
        &me,
        path,
        body,
        backup,
        "Agent access is off on the other computer, or it just woke up and is checking the mesh. Try again in a minute, or open Settings › Devices.",
        "That computer did not answer. Check that it is on and online in Settings › Devices.",
    )
}

fn refusal(closed: Closed) -> &'static str {
    match closed {
        Closed::NotInMesh => "That computer isn't in your mesh any more.",
        Closed::Unset => "Agent access isn't turned on for both computers in Settings › Devices.",
        Closed::OffHere => "Agent access is off for this computer in Settings › Devices.",
        Closed::OffThere => "Agent access is off for that computer in Settings › Devices.",
        Closed::Vetoed => {
            "Agent access is off for that computer on this one. Check Settings › Devices."
        }
        Closed::Checking => {
            "This computer just started or woke up and is checking the mesh. Try again in a few seconds."
        }
    }
}

pub(in crate::connected_computers) fn accepts_source(source: IpAddr) -> bool {
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    // A removed computer is still told that it is out.
    state.view.as_ref().is_some_and(|view| {
        view.members
            .iter()
            .map(|m| &m.end)
            .chain(view.farewells.values())
            .any(|end| end.address.ip() == source)
    })
}

pub(in crate::connected_computers) fn is_mesh_link(id: &Id) -> bool {
    mesh()
        .as_ref()
        .and_then(|s| s.view.as_ref())
        .is_some_and(|v| v.links.contains_key(id) || v.farewells.contains_key(id))
}

pub(in crate::connected_computers) fn lookup(id: &Id) -> Option<(Pair, Permit)> {
    let guard = mesh();
    let state = guard.as_ref()?;
    let view = state.view.as_ref()?;
    let joined = state.saved.joined.as_ref()?;
    if let Some((a, b)) = view.links.get(id) {
        let pair = joined.mesh.link(a, b);
        let permit = match state.other_end(a, b) {
            Some(other) => Permit::Endpoint {
                me: joined.me.clone(),
                enabled: state.usable(&other.server_id).is_ok(),
                backup: joined.mesh.has_backup(a, b),
            },
            None if hub_may_carry(state, &a.server_id, &b.server_id) => Permit::Hub,
            None => return None,
        };
        return Some((pair, permit));
    }
    // Only to say goodbye: no calls, no hub.
    let gone = view.farewells.get(id)?;
    Some((
        joined.mesh.link(&joined.me.public, gone),
        Permit::Endpoint {
            me: joined.me.clone(),
            enabled: false,
            backup: false,
        },
    ))
}

/// The hub passes on encrypted traffic between two computers of the mesh whatever their Agent
/// access is, since removals and off switches travel that way too. The two ends enforce access.
fn hub_may_carry(state: &State, a: &str, b: &str) -> bool {
    let removed = |id: &str| {
        state
            .saved
            .blocked
            .get(id)
            .is_some_and(|block| block.why == super::Block::Removed)
    };
    state.is_hub() && !removed(a) && !removed(b)
}

/// The name of `server_id` while a call that came over mesh link `id` may still run.
pub(in crate::connected_computers) fn authorizes(id: &Id, server_id: &str) -> Option<String> {
    let guard = mesh();
    let state = guard.as_ref()?;
    let member = state.usable(server_id).ok()?;
    let (pair, _) = state.pair_with(&member.end)?;
    (&pair.id == id).then(|| member.end.name.clone())
}
