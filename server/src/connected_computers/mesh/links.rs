//! The mesh's links as the relay, the registry and the pair listener see them.
use super::{mesh, Closed, State, BROKEN};
use crate::connected_computers::{pairs, registry::ConnectedComputer};
use anyhow::{Context, Result};
use ghostex_pair_route::{Pair, Permit};
use std::{collections::BTreeMap, net::IpAddr, sync::atomic::Ordering};

use super::Id;

/// The computers the mesh lets agents here reach or names a reason for not doing so. One whose
/// switch was never turned on, or whose saved connection was removed here, is left out, so an
/// older link to it keeps working.
pub(in crate::connected_computers) fn list() -> Vec<ConnectedComputer> {
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return vec![];
    };
    let Some(me) = &state.view else {
        return vec![];
    };
    // One row per computer, also while two say they are the same one.
    let others: BTreeMap<_, _> = state
        .mesh()
        .into_iter()
        .flat_map(|mesh| mesh.members())
        .filter(|m| m.id != me.me && m.member.end.server_id != state.server_id)
        .map(|m| (&m.member.end.server_id, &m.member.end.name))
        .collect();
    others
        .into_iter()
        .filter_map(|(id, name)| {
            let usable = state.usable(id);
            (!matches!(usable, Err(Closed::Unset | Closed::Here)))
                .then(|| ConnectedComputer::pair(id, name, usable.is_ok()))
        })
        .collect()
}

/// Whether the mesh forbids agents between here and `server_id` on every link, older ones too.
/// Takes the mesh's lock, so ask before taking the pairs' or the registry's.
pub(in crate::connected_computers) fn off(server_id: &str) -> bool {
    BROKEN.load(Ordering::SeqCst) || mesh().as_ref().is_some_and(|state| state.is_off(server_id))
}

/// Whether agents on `server_id` are refused here on every link: when it is [`off`], and until this
/// computer has checked, after a start or sleep, that it is still in. The check says nothing about
/// a switch, so what waits to go out (held messages) keeps waiting and isn't given back.
pub(in crate::connected_computers) fn shut_out(server_id: &str) -> bool {
    // Asked under one lock, or a check that ends in between could let a removed one through.
    BROKEN.load(Ordering::SeqCst)
        || mesh()
            .as_ref()
            .is_some_and(|state| state.is_off(server_id) || state.waits_for_check(server_id))
}

pub(in crate::connected_computers) fn checking(server_id: &str) -> bool {
    mesh()
        .as_ref()
        .is_some_and(|state| state.waits_for_check(server_id))
}

pub(in crate::connected_computers) const CHECKING: &str =
    "This computer just started or woke up and is checking your other computers. Try again in a few seconds.";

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
    user_acted: bool,
) -> Result<pairs::Reply> {
    let (pair, me, backup, ways) = {
        let guard = mesh();
        let state = guard
            .as_ref()
            .context("This computer isn't connected to the others.")?;
        let member = match state.usable(server_id) {
            Ok(member) => member,
            Err(closed) => return pairs::access_off_reply(refusal(closed)),
        };
        let (pair, backup) = state
            .pair_with(&member.id)
            .context("This computer isn't connected to the others.")?;
        let me = state.saved.joined.as_ref().map(|j| j.me.clone());
        (
            pair,
            me.context("This computer isn't connected to the others.")?,
            backup,
            state.ways(&member.id, false),
        )
    };
    pairs::exchange_call(
        pair,
        &me,
        path,
        body,
        user_acted,
        backup,
        "Agent access is off on the other computer, or it just woke up and is checking your other computers. Try again in a minute, or open Settings › Devices.",
        "That computer did not answer. Check that it is on and online in Settings › Devices.",
        &ways,
    )
}

fn refusal(closed: Closed) -> &'static str {
    match closed {
        Closed::NotInMesh => "That computer isn't one of yours any more.",
        Closed::Unset => "Agent access isn't turned on for both computers in Settings › Devices.",
        Closed::OffHere => "Agent access is off for this computer in Settings › Devices.",
        Closed::OffThere => "Agent access is off for that computer in Settings › Devices.",
        Closed::Here | Closed::Vetoed => {
            "Agent access is off for that computer on this one. Check Settings › Devices."
        }
        Closed::Unsure => {
            "Some of your computers don't look right. Open Settings › Devices and remove the ones you don't know."
        }
        Closed::Checking => CHECKING,
    }
}

pub(in crate::connected_computers) fn accepts_source(source: IpAddr) -> bool {
    let guard = mesh();
    let Some(mesh) = guard
        .as_ref()
        .filter(|state| state.view.is_some())
        .and_then(State::mesh)
    else {
        return false;
    };
    // A removed computer is still told that it is out.
    let mut known = mesh
        .members()
        .iter()
        .map(|m| &m.member)
        .chain(mesh.removed().map(|(_, gone)| gone));
    known.any(|m| m.end.address.ip() == source)
        || guard.as_ref().is_some_and(|state| {
            let mut doors = state.easy.doors().iter();
            doors.any(|(_, door)| door.tailscale.is_some_and(|at| at.ip() == source))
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
    let endpoint = |enabled, backup| Permit::Endpoint {
        me: joined.me.clone(),
        enabled,
        backup,
    };
    if let Some((a, b)) = view.links.get(id) {
        let (pair, backup) = joined.mesh.link(a, b)?;
        return match state.other_end(a, b) {
            Some(other) => Some((pair, endpoint(may_call(state, other), backup))),
            // The hub passes on encrypted traffic between two computers of the mesh whatever their
            // Agent access is, since removals and off switches travel that way too. The two ends
            // enforce access.
            None => state.is_hub().then_some((pair, Permit::Hub)),
        };
    }
    // Only to say goodbye: no calls, no hub.
    let (pair, _) = joined.mesh.link(&view.me, view.farewells.get(id)?)?;
    Some((pair, endpoint(false, false)))
}

/// Whether the computer in place `other` may call agents here now.
fn may_call(state: &State, other: &str) -> bool {
    state
        .mesh()
        .and_then(|mesh| mesh.member(other))
        .is_some_and(|m| {
            state
                .usable(&m.member.end.server_id)
                .is_ok_and(|usable| usable.id == other)
        })
}

/// The name of `server_id` while a call that came over mesh link `id` may still run.
pub(in crate::connected_computers) fn authorizes(id: &Id, server_id: &str) -> Option<String> {
    let guard = mesh();
    let state = guard.as_ref()?;
    let member = state.usable(server_id).ok()?;
    let (pair, _) = state.pair_with(&member.id)?;
    (&pair.id == id).then(|| member.member.end.name.clone())
}
