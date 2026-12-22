//! `/api/computerMesh`: what the Devices page asks and the owner's app changes.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! gxserver writes the next list, but only the app holds the key that signs it, and the app checks
//! that the list says what the user clicked before signing. Joining needs the owner session of the
//! computer that joins; every later change is accepted by its signature alone.
use super::{
    file, mesh, start, sync, After, Block, Closed, Id, Joined, State, Wanted, BROKEN,
    NEW_MEMBER_ACCESS_ON,
};
use crate::{
    connected_computers::{pairs, registry},
    paths::GxserverPaths,
    security::{Principal, SecurityState},
};
use anyhow::{bail, ensure, Context, Result};
use ghostex_pair_route::{
    mesh::{Access, Bundle, Member, Mesh, Roster, Switch},
    End, Identity,
};
use serde_json::{json, Value};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const UPDATE: &str = "Update Ghostex on this computer to use the mesh.";
const CHANGED: &str = "The mesh changed while you were deciding. Check it and try again.";
/// Heard from within this long counts as online: a round is a minute.
const ONLINE_MS: i64 = 150 * 1000;

pub(crate) fn manage(
    paths: &GxserverPaths,
    security: &SecurityState,
    server_id: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    ensure!(
        matches!(caller, Principal::Owner { .. }),
        "Only a signed-in owner can see or change the mesh."
    );
    ensure!(params["version"] == 1, UPDATE);
    let action = params["action"].as_str().unwrap_or_default();
    if action == "status" {
        if BROKEN.load(Ordering::SeqCst) && mesh().is_none() {
            return Ok(json!({"version":1,"serverId":server_id,"broken":true}));
        }
        start(paths, server_id)?;
        let guard = mesh();
        return Ok(status(guard.as_ref().context(UPDATE)?, security));
    }
    ensure!(
        params["expected"] == server_id,
        "The computer changed. Check Devices again."
    );
    if action == "forget" && mesh().is_none() {
        return forget_broken(paths, server_id, caller);
    }
    start(paths, server_id)?;
    let (result, after, notes) = match action {
        "prepare" => (
            prepare(paths, security, server_id)?,
            After::default(),
            vec![],
        ),
        "draft" => {
            let guard = mesh();
            let state = guard.as_ref().context(UPDATE)?;
            (draft(state, security, params)?, After::default(), vec![])
        }
        _ => {
            let mut guard = mesh();
            change(guard.as_mut().context(UPDATE)?, action, params)?
        }
    };
    for note in notes {
        crate::audit::record(
            crate::audit::Action::new("computers.mesh", note),
            crate::audit::Actor::from(caller),
            crate::audit::Outcome::Done,
            None,
        );
    }
    match action {
        "join" => {
            sync::run();
            after.run(paths);
        }
        "prepare" | "draft" => {}
        _ => after.run(paths),
    }
    Ok(result)
}

/// The owner keys of this computer's own app: what may change the mesh from here.
fn app_keys(security: &SecurityState) -> Vec<String> {
    security
        .listed_owner_keys()
        .into_iter()
        .filter(|key| security.is_app_owner_key(&key.key_id))
        .map(|key| key.public_key)
        // The app's own signing key; a hardware key it enrolled beside it can't sign lists.
        .filter(|key| ghostex_pair_route::mesh::can_sign(key))
        .collect()
}

/// A new identity for this computer, for one approval, and what the app there needs to add it.
fn prepare(paths: &GxserverPaths, security: &SecurityState, server_id: &str) -> Result<Value> {
    let (name, address) = pairs::local_node(paths, server_id)?;
    let fresh = Identity::new(server_id.to_owned(), name, address)
        .map_err(|_| anyhow::anyhow!("Could not prepare this computer's mesh identity."))?;
    let nonce = rand::random::<Id>();
    let mut guard = mesh();
    let state = guard.as_mut().context(UPDATE)?;
    let result = json!({
        "version":1, "end":fresh.public, "nonce":nonce,
        "ownerKey":app_keys(security).last(),
        "mesh":state.saved.joined.as_ref().map(|j| hex::encode(j.mesh.roster().mesh)),
    });
    state.pending = Some((fresh, nonce, Instant::now() + Duration::from_secs(120)));
    Ok(result)
}

fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params[key]
        .as_str()
        .filter(|t| !t.is_empty())
        .context("Check the computer and try again.")
}

fn check_end(end: &End) -> Result<()> {
    ensure!(
        registry::is_server_id(&end.server_id)
            && pairs::tailnet(end.address.ip())
            && end.address.port() > 1024,
        "That computer has to be on Tailscale to join the mesh."
    );
    Ok(())
}

fn switch(on: bool) -> Switch {
    Switch {
        turn: on.into(),
        on,
    }
}

/// The next list, for the app to check and sign. Nothing changes here.
fn draft(state: &State, security: &SecurityState, params: &Value) -> Result<Value> {
    let signer = text(params, "signer")?;
    let op = text(params, "op")?;
    let on = params["on"].as_bool();
    if op == "start" {
        ensure!(
            state.saved.joined.is_none(),
            "This computer is already in a mesh."
        );
        ensure!(
            app_keys(security).iter().any(|key| key == signer),
            "Open Ghostex on this computer and try again."
        );
        let (me, _, until) = state.pending.as_ref().context(CHANGED)?;
        ensure!(until > &Instant::now(), CHANGED);
        let roster = Roster::start(
            rand::random(),
            Member {
                end: me.public.clone(),
                owner_key: Some(signer.to_owned()),
                access: switch(on.unwrap_or(NEW_MEMBER_ACCESS_ON)),
            },
        );
        roster.validate()?;
        return Ok(json!({"version":1,"list":roster.body()?}));
    }
    let joined = state
        .saved
        .joined
        .as_ref()
        .context("This computer isn't in a mesh.")?;
    ensure!(
        joined.mesh.may_sign(signer),
        "Ghostex on this computer can't change the mesh any more. Remove this computer from the mesh on another one, then add it again."
    );
    let current = joined.mesh.current()?;
    let (next, removal) = match op {
        "add" => {
            let end: End = serde_json::from_value(params["end"].clone())
                .context("Check the computer and try again.")?;
            check_end(&end)?;
            ensure!(
                end.server_id != state.server_id,
                "This computer is already in the mesh."
            );
            let old = current.member(&end.server_id).cloned();
            let mut member = Member {
                end,
                owner_key: params["ownerKey"].as_str().map(str::to_owned),
                access: switch(on.unwrap_or(NEW_MEMBER_ACCESS_ON)),
            };
            // Adding one that is already in gives it a new identity (a new address, a reset).
            let (base, hub, removal) = match old {
                Some(old) => {
                    if on.is_none() {
                        member.access = old.access;
                    }
                    let id = old.end.server_id;
                    let hub = current.hub.clone();
                    let base = current.without_member(&id, &state.server_id)?;
                    (base, hub, Some(id))
                }
                None => (current.clone(), current.hub.clone(), None),
            };
            let mut next = base.with_member(member)?;
            next.hub = hub;
            next.validate()?;
            (next, removal)
        }
        "remove" => {
            let id = text(params, "server")?;
            let heir = current
                .members
                .iter()
                .map(|m| &m.end.server_id)
                .find(|m| *m == &state.server_id && *m != id)
                .or_else(|| {
                    current
                        .members
                        .iter()
                        .map(|m| &m.end.server_id)
                        .find(|m| *m != id)
                });
            let Some(heir) = heir.cloned() else {
                // The last computer: there is no list left to sign, only the way out.
                let body = current.body()?;
                let removal = joined.mesh.removal(id, &body, signer)?.body()?;
                return Ok(json!({"version":1,"list":null,"removal":removal}));
            };
            (current.without_member(id, &heir)?, Some(id.to_owned()))
        }
        "hub" => (current.with_hub(text(params, "server")?)?, None),
        "access" => (
            current.with_access(text(params, "server")?, on.context("Choose on or off.")?)?,
            None,
        ),
        _ => bail!(UPDATE),
    };
    let list = next.body()?;
    let removal = removal
        .map(|id| joined.mesh.removal(&id, &list, signer)?.body())
        .transpose()?;
    Ok(json!({"version":1,"list":list,"removal":removal}))
}

type Changed = (Value, After, Vec<String>);

fn change(state: &mut State, action: &str, params: &Value) -> Result<Changed> {
    let mut next = state.saved.clone();
    let done = json!({"version":1});
    match action {
        "join" => {
            let bundle: Bundle =
                serde_json::from_value(params["bundle"].clone()).context(CHANGED)?;
            let nonce: Id = serde_json::from_value(params["nonce"].clone()).context(CHANGED)?;
            let (me, wanted, until) = state.pending.take().context(CHANGED)?;
            ensure!(wanted == nonce && until > Instant::now(), CHANGED);
            let joining = Mesh::join(&bundle, &me.public)?;
            for member in joining.members() {
                check_end(&member.end)?;
            }
            if let Some(before) = &next.joined {
                ensure!(
                    before.mesh.roster().mesh == joining.roster().mesh,
                    "This computer is in another mesh. Remove it from that one first."
                );
            }
            next.joined = Some(Joined {
                me,
                mesh: joining,
                settings_recovery: pairs::settings_recovery(&state.paths),
            });
            next.was_removed = false;
            state.checked_ms = None;
            state.heard.clear();
            let (after, mut notes) = sync::follow(state, next)?;
            notes.insert(0, "This computer joined the mesh".to_owned());
            Ok((done, after, notes))
        }
        "apply" => {
            let bundle: Bundle =
                serde_json::from_value(params["bundle"].clone()).context(CHANGED)?;
            let joined = next
                .joined
                .as_mut()
                .context("This computer isn't in a mesh.")?;
            let before = joined.mesh.current()?;
            joined.mesh.merge(&bundle);
            let log = &joined.mesh.bundle().log;
            ensure!(
                bundle.log.iter().all(|list| log.contains(list))
                    && bundle.removals.iter().all(|gone| joined
                        .mesh
                        .bundle()
                        .removals
                        .contains(gone))
                    && bundle
                        .log
                        .last()
                        .is_none_or(|list| log.last() == Some(list)),
                CHANGED
            );
            let notes = describe(&before, &joined.mesh.roster());
            // Turning a switch on here is the owner's word that this computer's settings are
            // right again after a damaged file (`pairs::settings_recovery`).
            if notes.iter().any(|n| n.starts_with("Turned on")) {
                joined.settings_recovery = pairs::settings_recovery(&state.paths);
            }
            let (after, more) = sync::follow(state, next)?;
            Ok((done, after, notes.into_iter().chain(more).collect()))
        }
        "want" => {
            let id = text(params, "server")?.to_owned();
            ensure!(
                registry::is_server_id(&id) && next.wanted.len() < 32,
                "Check the computer and try again."
            );
            let name: String = text(params, "name")?.chars().take(80).collect();
            let on = params["on"].as_bool().unwrap_or(NEW_MEMBER_ACCESS_ON);
            next.wanted.insert(id, Wanted { name, on });
            Ok((done, state.commit(next)?, vec![]))
        }
        "unwant" => {
            next.wanted.remove(text(params, "server")?);
            Ok((done, state.commit(next)?, vec![]))
        }
        "allowAgain" => {
            let id = text(params, "server")?;
            let block = next
                .blocked
                .remove(id)
                .context("That computer isn't blocked any more.")?;
            let note = match block.why {
                Block::Removed => format!(
                    "Allowed agents on {}, removed from the mesh, on its other links again",
                    block.name
                ),
                Block::Here => format!("Allowed the mesh link to {} again", block.name),
            };
            Ok((done, state.commit(next)?, vec![note]))
        }
        "seenRemoval" => {
            next.was_removed = false;
            Ok((done, state.commit(next)?, vec![]))
        }
        // Drops this computer's copy when it can't be removed properly. The others still list it
        // until someone removes it there, but the key they know is gone.
        "forget" => {
            ensure!(next.joined.is_some(), "This computer isn't in a mesh.");
            next.joined = None;
            next.wanted.clear();
            Ok((
                done,
                state.commit(next)?,
                vec!["This computer left the mesh without telling the others".to_owned()],
            ))
        }
        _ => bail!(UPDATE),
    }
}

/// A damaged mesh file blocks every computer. The owner can put it aside and start again.
fn forget_broken(paths: &GxserverPaths, server_id: &str, caller: &Principal) -> Result<Value> {
    let path = file(paths);
    std::fs::rename(&path, path.with_extension("json.damaged"))
        .context("Couldn't put the damaged mesh file aside.")?;
    start(paths, server_id)?;
    crate::audit::record(
        crate::audit::Action::new(
            "computers.mesh",
            "Put this computer's damaged mesh file aside and left the mesh",
        ),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Done,
        None,
    );
    Ok(json!({"version":1}))
}

fn describe(before: &Roster, after: &Roster) -> Vec<String> {
    let mut notes = vec![];
    if before.hub != after.hub {
        let name = after.member(&after.hub).map_or("", |m| &m.end.name);
        notes.push(format!("Made {name} the mesh hub"));
    }
    for member in &after.members {
        let was = before
            .member(&member.end.server_id)
            .filter(|m| m.end == member.end);
        let (was, now) = (
            was.map(|m| Access::from(m.access)).unwrap_or_default(),
            Access::from(member.access),
        );
        if was != now {
            notes.push(format!(
                "Turned {} Agent access for {} in the mesh",
                if now == Access::On { "on" } else { "off" },
                member.end.name
            ));
        }
    }
    notes
}

fn status(state: &State, security: &SecurityState) -> Value {
    let keys = app_keys(security);
    let mesh = state
        .saved
        .joined
        .as_ref()
        .zip(state.view.as_ref())
        .map(|(joined, view)| {
            let roster = joined.mesh.roster();
            let now = super::now_ms();
            let members: Vec<_> = view
                .members
                .iter()
                .map(|m| {
                    let id = &m.end.server_id;
                    let me = id == &state.server_id;
                    let heard = state.heard.get(id);
                    let online =
                        me || heard.is_some_and(|h| (0..=ONLINE_MS).contains(&(now - h.at_ms)));
                    json!({
                        "serverId":id, "name":m.end.name, "me":me, "hub":id == &roster.hub,
                        "access":match Access::from(m.access) {
                            Access::On => "on", Access::Off => "off", Access::Unset => "unset",
                        },
                        "online":online,
                        "lastHeardMs":heard.map(|h| h.at_ms),
                        "route":heard.map(|h| if h.direct { "direct" } else { "hub" }),
                        // It has this exact list, so it knows about every removal here.
                        "upToDate":me || heard.is_some_and(|h| h.agreement == view.agreement),
                        "agents":if me { "me" } else {
                            state.usable(id).err().map_or("open", Closed::word)
                        },
                        "changes":m.owner_key.is_some(),
                    })
                })
                .collect();
            json!({
                "id":hex::encode(roster.mesh), "epoch":roster.epoch, "hub":roster.hub,
                "members":members,
                // Whose key may sign here: the app compares it with its own.
                "signers":keys.iter().filter(|key| joined.mesh.may_sign(key)).collect::<Vec<_>>(),
                // What the next draft is built on, so the app can check it before signing.
                "list":joined.mesh.current().ok(),
            })
        });
    let blocked: Vec<_> = state
        .saved
        .blocked
        .iter()
        .map(|(id, b)| json!({"serverId":id,"name":b.name,"why":b.why}))
        .collect();
    let wanted: Vec<_> = state
        .saved
        .wanted
        .iter()
        .map(|(id, w)| json!({"serverId":id,"name":w.name,"on":w.on}))
        .collect();
    json!({
        "version":1, "serverId":state.server_id, "name":super::super::this_computer_name(),
        "newComputersOn":NEW_MEMBER_ACCESS_ON, "mesh":mesh, "blocked":blocked, "wanted":wanted,
        "wasRemoved":state.saved.was_removed, "broken":BROKEN.load(Ordering::SeqCst),
    })
}
