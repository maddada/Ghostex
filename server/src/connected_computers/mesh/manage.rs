//! `/api/computerMesh`: what the Devices page asks and the owner's app changes.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! gxserver only hands out the records and takes in signed ones. The app checks the records
//! itself, writes the one for the user's click and signs it, so nothing gxserver says can get
//! something else signed. Joining needs the owner session of the computer that joins; every later
//! change is accepted by its signature alone.
use super::{
    file, mesh, requests, start, sync, After, Block, Closed, Id, Joined, Pending, State, BROKEN,
};
use crate::{
    connected_computers::pairs,
    paths::GxserverPaths,
    security::{ApprovalRequest, Principal, SecurityEvent, SecurityState},
};
use anyhow::{bail, ensure, Context, Result};
use ghostex_pair_route::{
    mesh::{Access, Bundle, Mesh},
    Identity,
};
use serde_json::{json, Value};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const UPDATE: &str = "Update Ghostex on this computer first.";
const CHANGED: &str = "Your computers changed while you were deciding. Check them and try again.";
/// Heard from within this long counts as online: a round is a minute.
pub(super) const ONLINE_MS: i64 = 150 * 1000;

pub(crate) fn manage(
    paths: &GxserverPaths,
    security: &SecurityState,
    server_id: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    ensure!(
        matches!(caller, Principal::Owner { .. }),
        "Only a signed-in owner can see or change these computers."
    );
    ensure!(params["version"] == 1, UPDATE);
    let action = params["action"].as_str().unwrap_or_default();
    if action == "status" {
        if BROKEN.load(Ordering::SeqCst) && mesh().is_none() {
            return Ok(json!({"version":1,"serverId":server_id,"broken":true}));
        }
        start(paths, server_id)?;
        let guard = mesh();
        return Ok(status(guard.as_ref().context(UPDATE)?));
    }
    ensure!(
        params["expected"] == server_id,
        "The computer changed. Check Devices again."
    );
    if action == "forget" && mesh().is_none() {
        return forget_broken(paths, server_id, caller);
    }
    start(paths, server_id)?;
    let (mut approved, mut from_card) = (None, None);
    let (result, after, notes) = if action == "prepare" {
        (
            prepare(paths, security, server_id, params)?,
            After::default(),
            vec![],
        )
    } else {
        change(action, params, |before, after| {
            if let Some(id) = params["approvalId"].as_str() {
                let request = requests::approve(paths, security, caller, id, before, after)?;
                from_card = Some(crate::audit::ApprovalRef::from(&request));
                approved = Some(request);
            }
            Ok(())
        })?
    };
    if let Some(request) = approved {
        note_approved(security, caller, request);
    }
    for note in notes {
        crate::audit::record(
            crate::audit::Action::new("computers.mesh", note),
            crate::audit::Actor::from(caller),
            crate::audit::Outcome::Done,
            from_card.clone(),
        );
    }
    if action != "prepare" {
        requests::end_stale(paths, security);
        after.run(paths);
        if mesh().as_ref().is_some_and(|s| s.saved.joined.is_some()) {
            sync::run();
        }
        ensure!(
            !BROKEN.load(Ordering::SeqCst),
            "Couldn't save the change. Agent access stays off here until there is room on the disk."
        );
    }
    Ok(result)
}

/// The phone's ask was approved with this change: its card closes and the phone reads it.
fn note_approved(security: &SecurityState, caller: &Principal, request: ApprovalRequest) {
    let mut logged = crate::audit::Action::from_approval(&request);
    logged.kind = "approval.approved".to_owned();
    crate::audit::record(
        logged,
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::ApprovedBy(crate::server::approved_on(caller)),
        Some(crate::audit::ApprovalRef::from(&request)),
    );
    security.publish(SecurityEvent::ApprovalApproved {
        request,
        key_id: caller.kind().to_owned(),
    });
}

/// The owner keys of this computer's own app: what may change the mesh from here.
fn app_keys(security: &SecurityState) -> Vec<String> {
    security
        .listed_owner_keys()
        .into_iter()
        .filter(|key| security.is_app_owner_key(&key.key_id))
        .map(|key| key.public_key)
        // The app's own signing key; a hardware key it enrolled beside it can't sign records.
        .filter(|key| ghostex_pair_route::mesh::can_sign(key))
        .collect()
}

/// A new identity for this computer, for one approval, and what the app there needs to add it.
fn prepare(
    paths: &GxserverPaths,
    security: &SecurityState,
    server_id: &str,
    params: &Value,
) -> Result<Value> {
    let (name, address) = pairs::local_node(paths, server_id)?;
    let fresh = Identity::new(server_id.to_owned(), name, address)
        .map_err(|_| anyhow::anyhow!("Could not prepare this computer."))?;
    let nonce = rand::random::<Id>();
    let mut keys = app_keys(security);
    let owner_key = match params["ownerKey"].as_str() {
        // The app here names its own; asked from another computer, the newest one is taken.
        Some(asked) => {
            keys.retain(|key| key == asked);
            Some(
                keys.pop()
                    .context("Open Ghostex on this computer and try again.")?,
            )
        }
        None => keys.pop(),
    };
    let mut guard = mesh();
    let state = guard.as_mut().context(UPDATE)?;
    let result = json!({
        "version":1, "end":fresh.public, "nonce":nonce, "ownerKey":owner_key,
        "mesh":state.mesh().map(Mesh::id),
    });
    state.pending = Some(Pending {
        me: fresh,
        owner_key,
        nonce,
        until: Instant::now() + Duration::from_secs(120),
    });
    Ok(result)
}

fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params[key]
        .as_str()
        .filter(|t| !t.is_empty())
        .context("Check the computer and try again.")
}

type Changed = (Value, After, Vec<String>);

fn change(
    action: &str,
    params: &Value,
    allow: impl FnOnce(&Mesh, &Mesh) -> Result<()>,
) -> Result<Changed> {
    match action {
        "join" => join(params),
        "apply" => apply(params, allow),
        _ => {
            let mut guard = mesh();
            settle(guard.as_mut().context(UPDATE)?, action, params)
        }
    }
}

fn records(params: &Value) -> Result<Bundle> {
    serde_json::from_value(params["bundle"].clone()).context(CHANGED)
}

/// Takes this computer's place in the mesh, with the identity it just made for it.
pub(super) fn join(params: &Value) -> Result<Changed> {
    // Checking the signatures takes a while, so before the lock.
    let mut joining = Mesh::open(&records(params)?)?;
    let nonce: Id = serde_json::from_value(params["nonce"].clone()).context(CHANGED)?;
    let mut guard = mesh();
    let state = guard.as_mut().context(UPDATE)?;
    let pending = state.pending.take().context(CHANGED)?;
    ensure!(
        pending.nonce == nonce && pending.until > Instant::now(),
        CHANGED
    );
    let mut next = state.saved.clone();
    // A damaged settings file still shuts this computer until its owner turns a switch on here.
    let mut settings_recovery = None;
    if let Some(before) = &next.joined {
        ensure!(
            before.mesh.id() == joining.id(),
            "This computer is in another group. Take it out of that one first."
        );
        // It may know of a removal the other computer hasn't heard of.
        joining.merge(&before.mesh.bundle());
        settings_recovery = before.settings_recovery.clone();
    }
    if let Some(before) = next.left.remove(joining.id()) {
        joining.merge(&before.bundle());
    }
    let joined = Joined {
        me: pending.me,
        mesh: joining,
        settings_recovery,
    };
    let me = joined.listed().context(CHANGED)?;
    ensure!(me.member.owner_key == pending.owner_key, CHANGED);
    next.joined = Some(joined);
    next.was_removed = false;
    state.uncheck();
    state.heard.clear();
    let (after, mut notes) = sync::follow(state, next);
    notes.insert(0, "This computer was connected to the others".to_owned());
    Ok((json!({"version":1}), after, notes))
}

/// Takes in what the owner's app signed: all of it, or nothing. `allow` sees the mesh before and
/// after, last, right before it counts.
fn apply(params: &Value, allow: impl FnOnce(&Mesh, &Mesh) -> Result<()>) -> Result<Changed> {
    let offered = records(params)?;
    ensure!(offered.records.len() <= 64, CHANGED);
    let mut guard = mesh();
    let state = guard.as_mut().context(UPDATE)?;
    let mut next = state.saved.clone();
    let joined = next
        .joined
        .as_mut()
        .context("This computer isn't connected to the others.")?;
    let before = joined.mesh.clone();
    joined.mesh.merge(&offered);
    ensure!(
        offered.records.iter().all(|r| joined.mesh.holds(r)),
        CHANGED
    );
    allow(&before, &joined.mesh)?;
    let notes = describe(&before, &joined.mesh);
    // Turning a switch on here is the owner's word that this computer's settings are right again
    // after a damaged file (`pairs::settings_recovery`).
    if notes.iter().any(|n| n.starts_with("Turned on")) {
        joined.settings_recovery = pairs::settings_recovery(&state.paths);
    }
    let (after, more) = sync::follow(state, next);
    // The owner took this computer out from here, so there is nothing to tell them.
    if state.saved.joined.is_none() {
        state.saved.was_removed = false;
        state.save();
    }
    Ok((
        json!({"version":1}),
        after,
        notes.into_iter().chain(more).collect(),
    ))
}

fn settle(state: &mut State, action: &str, params: &Value) -> Result<Changed> {
    let mut next = state.saved.clone();
    let mut notes = vec![];
    match action {
        "allowAgain" => {
            let block = next
                .blocked
                .remove(text(params, "server")?)
                .context("That computer isn't blocked any more.")?;
            notes.push(match block.why {
                Block::Removed | Block::Off => {
                    format!("Allowed agents on {} on its other links again", block.name)
                }
                Block::Here => format!("Allowed {} again", block.name),
            });
        }
        "seenRemoval" => next.was_removed = false,
        // Drops this computer's copy when it can't be removed properly. The others still list it
        // until someone removes it there, but the key they know is gone. What was off stays off.
        "forget" => {
            ensure!(
                next.joined.is_some(),
                "This computer isn't connected to the others."
            );
            return Ok((
                json!({"version":1}),
                sync::leave(state),
                vec!["This computer left the others without telling them".to_owned()],
            ));
        }
        _ => bail!(UPDATE),
    }
    Ok((json!({"version":1}), state.commit(next), notes))
}

/// A damaged mesh file blocks every computer. The owner can put it aside and start again.
fn forget_broken(paths: &GxserverPaths, server_id: &str, caller: &Principal) -> Result<Value> {
    let path = file(paths);
    std::fs::rename(&path, path.with_extension("json.damaged"))
        .context("Couldn't put the damaged file aside.")?;
    start(paths, server_id)?;
    crate::audit::record(
        crate::audit::Action::new(
            "computers.mesh",
            "Put this computer's damaged list of computers aside and left the others",
        ),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Done,
        None,
    );
    Ok(json!({"version":1}))
}

fn describe(before: &Mesh, after: &Mesh) -> Vec<String> {
    let mut notes = vec![];
    if before.hub() != after.hub() {
        if let Some(hub) = after.member(after.hub()) {
            notes.push(format!("Made {} the main computer", hub.member.end.name));
        }
    }
    for member in after.members() {
        let was = before.member(&member.id).map(|m| m.access);
        if was.unwrap_or_default() != member.access {
            notes.push(format!(
                "Turned {} Agent access for {} on all your computers",
                if member.access == Access::On {
                    "on"
                } else {
                    "off"
                },
                member.member.end.name
            ));
        }
    }
    notes
}

/// The records, for the app to check and read, and what only this gxserver knows about each
/// computer in them.
fn status(state: &State) -> Value {
    let mesh = state.mesh().zip(state.view.as_ref()).map(|(mesh, view)| {
        let now = super::now_ms();
        let members: serde_json::Map<_, _> = mesh
            .members()
            .iter()
            .filter(|m| m.id != view.me)
            .map(|m| {
                let heard = state.heard.get(&m.id);
                let agents = match state.usable(&m.member.end.server_id) {
                    Ok(usable) if usable.id == m.id => "open",
                    Ok(_) => Closed::Unsure.word(),
                    Err(closed) => closed.word(),
                };
                let about = json!({
                    "online":heard.is_some_and(|h| (0..=ONLINE_MS).contains(&(now - h.at_ms))),
                    "lastHeardMs":heard.map(|h| h.at_ms),
                    "route":heard.map(|h| if h.direct { "direct" } else { "hub" }),
                    // It knows of every computer here that is in or out.
                    "upToDate":heard.is_some_and(|h| h.agreement == mesh.agreement()),
                    "agents":agents,
                });
                (m.id.clone(), about)
            })
            .collect();
        json!({"me":view.me,"records":mesh.bundle(),"members":members})
    });
    let blocked: Vec<_> = state
        .saved
        .blocked
        .iter()
        .map(|(id, b)| json!({"serverId":id,"name":b.name,"why":b.why}))
        .collect();
    json!({
        "version":1, "serverId":state.server_id, "name":super::super::this_computer_name(),
        "mesh":mesh, "blocked":blocked,
        "wasRemoved":state.saved.was_removed, "broken":BROKEN.load(Ordering::SeqCst),
    })
}
