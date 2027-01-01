//! `/api/computerMesh`: what the Devices page asks and the owner's app changes.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! gxserver only hands out the records and takes in signed ones. The app checks the records
//! itself, writes the one for the user's click and signs it, so nothing gxserver says can get
//! something else signed. Joining needs the owner session of the computer that joins; every later
//! change is accepted by its signature alone.
use super::{
    door, file, mesh, requests, requests::Side, run, start, After, Block, Closed, Id, Joined,
    Pending, State, BROKEN,
};
use crate::{
    connected_computers::pairs,
    paths::GxserverPaths,
    security::{ApprovalRequest, Principal, SecurityEvent, SecurityState},
};
use anyhow::{bail, ensure, Context, Result};
use ghostex_pair_route::{
    easy::{Doors, Rules, SignedDoor},
    mesh::{Access, Bundle, Mesh},
    phones::{Card, Hosts, Phones},
    Identity, Route,
};
use serde_json::{json, Value};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const UPDATE: &str = "Update Ghostex on this computer first.";
const CHANGED: &str = "Your computers changed while you were deciding. Check them and try again.";
const NO_ROOM: &str = "Couldn't save the change. Make room on the disk.";
/// How long the app waits for this computer's own door at a time: the helper may have to be
/// downloaded first.
const DOOR_WAIT: Duration = Duration::from_secs(12);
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
            return Ok(json!({
                "version":1, "serverId":server_id, "broken":true,
                "phones":{"lines":lines(paths)},
            }));
        }
        start(paths, server_id)?;
        let guard = mesh();
        return Ok(status(guard.as_ref().context(UPDATE)?));
    }
    if action == "phoneCheck" {
        return requests::phone_check(security, params);
    }
    ensure!(
        params["expected"] == server_id,
        "The computer changed. Check Devices again."
    );
    if action == "door" {
        start(paths, server_id)?;
        return own_door(paths, params["wait"] == true);
    }
    if action == "phoneHere" {
        // The owner's click for the administrator prompt Windows shows (phone_rows.rs).
        super::phone_rows::with_prompt(text(params, "phone")?)?;
        return Ok(json!({"version":1}));
    }
    if action == "easyOff" {
        start(paths, server_id)?;
        let mut guard = mesh();
        let state = guard.as_mut().context(UPDATE)?;
        state.easy.say_off(params["said"].as_u64());
        ensure!(!state.easy.unsaved(), NO_ROOM);
        return Ok(json!({"version":1}));
    }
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
            run(paths);
        }
        ensure!(
            !BROKEN.load(Ordering::SeqCst),
            "Couldn't save the change. Agent access stays off here until there is room on the disk."
        );
        ensure!(!mesh().as_ref().is_some_and(|s| s.easy.unsaved()), NO_ROOM);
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
    // Before the lock: the helper may have to be downloaded first. Whoever asks says whether the
    // others need the door to get here.
    let door = match params["door"].as_str() {
        Some("wait") => door::details(paths, DOOR_WAIT),
        Some("ready") => door::details(paths, Duration::ZERO),
        _ => None,
    };
    let door = door.and_then(|door| SignedDoor::new(&fresh, &door).ok());
    let tailscale = door::has_tailscale();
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
        "easy":{"door":door,"tailscale":tailscale,"helper":door::Helper::now().word()},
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
    allow: impl FnOnce(Side<'_>, Side<'_>) -> Result<()>,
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

/// What the app sends about Easy Connect beside the records.
fn easy(params: &Value) -> Result<(Rules, Doors)> {
    #[derive(Default, serde::Deserialize)]
    struct Sent {
        #[serde(default)]
        rules: Rules,
        #[serde(default)]
        doors: Doors,
    }
    let sent: Option<Sent> = serde_json::from_value(params["easy"].clone()).context(CHANGED)?;
    let sent = sent.unwrap_or_default();
    Ok((sent.rules, sent.doors))
}

/// Takes in what the app sent about Easy Connect.
fn take_easy(state: &mut State, rules: &Rules, doors: &Doors) -> Vec<String> {
    let was_on = state.easy_on();
    state.with_easy(|easy, mesh| easy.merge(rules, doors, mesh, true));
    let on = state.easy_on();
    let word = if on { "on" } else { "off" };
    let note = format!("Turned Easy Connect between your computers {word}");
    (on != was_on).then_some(note).into_iter().collect()
}

/// The phones the app let in, beside the records.
fn phones(params: &Value) -> Result<Phones> {
    let sent: Option<Phones> = serde_json::from_value(params["phones"].clone()).context(CHANGED)?;
    Ok(sent.unwrap_or_default())
}

fn take_phones(state: &mut State, phones: &Phones) -> Vec<String> {
    let mut notes = vec![];
    for key in phones.keys() {
        if let Some(card) = state
            .phones
            .cards()
            .get(key)
            .and_then(|c| Card::open(c).ok())
        {
            notes.push(format!("{} can use all your computers", card.name));
        }
    }
    let changed = state.with_phones(|book, mesh| book.merge(phones, &Hosts::default(), mesh));
    if changed == Some(true) {
        notes
    } else {
        vec![]
    }
}

/// Whether this computer has its own door and Tailscale. `wait` gives the door a moment to be
/// there, before or after this computer is in a mesh.
fn own_door(paths: &GxserverPaths, wait: bool) -> Result<Value> {
    let tailscale = door::has_tailscale();
    let until = Instant::now() + if wait { DOOR_WAIT } else { Duration::ZERO };
    run(paths);
    loop {
        // `None` while this computer is in no mesh.
        let signed = {
            let guard = mesh();
            let state = guard.as_ref().context(UPDATE)?;
            state.mesh().map(|_| state.own_door().is_some())
        };
        let ready =
            signed.unwrap_or_else(|| wait && door::details(paths, Duration::ZERO).is_some());
        if ready || Instant::now() >= until {
            let guard = mesh();
            let state = guard.as_ref().context(UPDATE)?;
            return Ok(json!({
                "version":1, "ready":ready, "tailscale":tailscale,
                "helper":door::Helper::now().word(), "easy":about_easy(state),
            }));
        }
        door::wake();
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn about_easy(state: &State) -> Option<Value> {
    let (said, answered) = state.easy.said();
    let Some(mesh) = state.mesh() else {
        let off = state.easy.was_off();
        let known = off || said.is_some() || answered.is_some();
        return known.then(|| json!({"on":!off, "said":said, "answered":answered}));
    };
    Some(json!({
        "on":state.easy.on(mesh), "rules":state.easy.rules(), "doors":state.easy.doors(),
        "helper":door::Helper::now().word(), "said":said, "answered":answered,
    }))
}

fn records(params: &Value) -> Result<Bundle> {
    serde_json::from_value(params["bundle"].clone()).context(CHANGED)
}

/// Takes this computer's place in the mesh, with the identity it just made for it.
pub(super) fn join(params: &Value) -> Result<Changed> {
    // Checking the signatures takes a while, so before the lock.
    let mut joining = Mesh::open(&records(params)?)?;
    let nonce: Id = serde_json::from_value(params["nonce"].clone()).context(CHANGED)?;
    let (rules, doors) = easy(params)?;
    let mut guard = mesh();
    let state = guard.as_mut().context(UPDATE)?;
    // Another app's older try leaves the newest one alone.
    let its_own = |p: &mut Pending| p.nonce == nonce && p.until > Instant::now();
    let pending = state.pending.take_if(its_own).context(CHANGED)?;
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
    let (after, mut notes) = super::sync::follow(state, next);
    notes.insert(0, "This computer was connected to the others".to_owned());
    // Whoever is let in goes by the others' word from now on.
    notes.extend(take_easy(state, &rules, &doors));
    if let Some(said) = params["answersOff"].as_u64() {
        state.easy.answer(said);
    }
    Ok((json!({"version":1}), after, notes))
}

/// Takes in what the owner's app signed: all of it, or nothing. `allow` sees the mesh before and
/// after, last, right before it counts.
fn apply(params: &Value, allow: impl FnOnce(Side<'_>, Side<'_>) -> Result<()>) -> Result<Changed> {
    let offered = records(params)?;
    ensure!(offered.records.len() <= 64, CHANGED);
    let (rules, doors) = easy(params)?;
    let let_in = phones(params)?;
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
    let mut after = state.easy.rules().clone();
    after.merge(&rules, &joined.mesh);
    ensure!(after.hold(&rules), CHANGED);
    let mut with_them = state.phones.phones().clone();
    with_them.merge(&let_in, &joined.mesh);
    ensure!(with_them.hold(&let_in), CHANGED);
    let was = Side {
        mesh: &before,
        easy: state.easy.on(&before),
        phones: state.phones.phones(),
    };
    let is = Side {
        mesh: &joined.mesh,
        easy: state.easy.would_be_on(&rules, &joined.mesh),
        phones: &with_them,
    };
    // Somebody turned it off since that app read it.
    ensure!(!rules.turns_on() || is.easy, CHANGED);
    allow(was, is)?;
    let notes = describe(&before, &joined.mesh);
    // Turning a switch on here is the owner's word that this computer's settings are right again
    // after a damaged file (`pairs::settings_recovery`).
    if notes.iter().any(|n| n.starts_with("Turned on")) {
        joined.settings_recovery = pairs::settings_recovery(&state.paths);
    }
    let (after, more) = super::sync::follow(state, next);
    let more: Vec<String> = more
        .into_iter()
        .chain(take_easy(state, &rules, &doors))
        .chain(take_phones(state, &let_in))
        .collect();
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
                super::sync::leave(state),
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

/// The names of the phones that are out while their SSH key is still here, by pairing.
fn lines(paths: &GxserverPaths) -> std::collections::BTreeMap<String, String> {
    let lines = super::phone_lines::read(paths).into_iter();
    lines.map(|(id, line)| (id, line.name)).collect()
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
                    "route":heard.map(|h| match h.route {
                        Route::Direct => "direct",
                        Route::Easy => "easy",
                        Route::Backup => "hub",
                    }),
                    // It knows of every computer here that is in or out.
                    "upToDate":heard.is_some_and(|h| h.agreement == mesh.agreement()),
                    "agents":agents,
                    "blockedBy":(agents == Closed::Vetoed.word()).then(|| state.blocked_by(&m.member.end.server_id)).flatten(),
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
        "mesh":mesh, "blocked":blocked, "easy":about_easy(state),
        "phones":{
            "all":state.phones.phones(), "cards":state.phones.cards(),
            "takes":state.takes_phones(), "waiting":state.phones.waiting, "lines":lines(&state.paths),
        },
        "wasRemoved":state.saved.was_removed, "broken":BROKEN.load(Ordering::SeqCst),
    })
}
