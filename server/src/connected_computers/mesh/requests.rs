//! `/api/meshChangeRequests`: a paired phone reads who is in the mesh and asks for one change.
//!
//! CDXC:RemotePairing 2026-12-25 DECISION:
//! User, asked what a phone may do with the mesh: "The phone asks, a computer approves". What they
//! were promised: "You flip the switch on the phone. The change waits until you press Approve in
//! Ghostex on one of your computers. The phone never gets the power itself, but you need to be at
//! a computer."
//!
//! CDXC:RemotePairing 2026-12-25 WHY:
//! So an ask is only words here: it changes nothing, holds no record and can't be turned into one
//! by gxserver, which has no key that counts. The app that approves it writes and signs the record
//! itself, as for a click in Devices, and hands it to `/api/computerMesh` with the ask's id. That
//! is taken only if it does exactly what the card said, on the same mesh the phone saw.
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/device_checks/mesh_asked.rs, the phone's
//! src/screens/machine-form/MeshPage.tsx, ai/computer-mesh.md.
use super::{file, mesh, now_ms, start, State, BROKEN};
use crate::{
    connected_computers::registry,
    paths::GxserverPaths,
    remote_access::{PairedDeviceStatus, RemotePairedDeviceRecord, RemotePairingRepository},
    security::{self, ActionRequest, ApprovalRequest, Principal, SecurityEvent, SecurityState},
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use ghostex_gx_protocol::{
    approval::{ApprovalStatus, MeshChange, MeshChangeKind, PhoneCheck, SensitiveAction},
    pairing::{is_phone_ask_value, phone_ask_commit_input},
};
use ghostex_pair_route::{
    mesh::{Access, Listed, Mesh, NEW_MEMBER_ACCESS_ON},
    phones::{is_row, Card, Phones},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{atomic::Ordering, Mutex},
};

pub(crate) const ENDPOINT: &str = "/api/meshChangeRequests";

const PHONES_ONLY: &str = "Only a paired phone can ask for this.";
const UPDATE_PHONE: &str = "Update Ghostex on the phone to use this.";
const UPDATE: &str = "Update Ghostex on this computer to use this.";
/// These two are matched word for word by phones that are out already (src/copy/mesh.ts there), which
/// show their own words for them.
const NO_MESH: &str = "Add your computers to a mesh in Ghostex on a computer first.";
const CHANGED: &str = "Your mesh just changed. Check it and ask again.";
const ON_A_COMPUTER: &str = "Do this in Ghostex on a computer: Settings › Devices.";
const ONE_AT_A_TIME: &str =
    "Another change still waits for your approval. Cancel it, or answer it on a computer.";
const TOO_MANY: &str = "You asked for many changes in a short time. Try again in a few minutes.";
const NOT_ASKED: &str = "This isn’t the change the phone asked for. Nothing was changed.";

/// Why an ask ended before anyone answered, as the security log says it.
const CANCELLED: &str = "the phone cancelled it";
const MESH_CHANGED: &str = "your computers changed";
const PHONE_REMOVED: &str = "the phone isn't paired any more";

/// How many asks one phone may make in [`ASKS_WITHIN_MS`], so it can't keep putting up cards.
const ASKS: usize = 5;
const ASKS_WITHIN_MS: u64 = 10 * 60 * 1000;

/// The phone `caller` is, while it is paired here with a token of its own. Nobody else may read or
/// ask: not the token file, an agent, another computer or the app itself.
pub(super) fn paired_phone(
    paths: &GxserverPaths,
    caller: &Principal,
) -> Result<Option<RemotePairedDeviceRecord>> {
    let Principal::Device { device_id } = caller else {
        return Ok(None);
    };
    let db = crate::storage::open_gxserver_database(paths)?;
    Ok(RemotePairingRepository::new(&db)
        .find_device(device_id)?
        .filter(|device| {
            device.status == PairedDeviceStatus::Paired
                && device.api_token_hash.is_some()
                && matches!(device.platform.as_str(), "ios" | "android")
        }))
}

pub(crate) fn requests(
    paths: &GxserverPaths,
    security: &SecurityState,
    server_id: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    let phone = paired_phone(paths, caller)?.context(PHONES_ONLY)?;
    ensure!(params["version"] == 1, UPDATE);
    if BROKEN.load(Ordering::SeqCst) && mesh().is_none() {
        bail!(ON_A_COMPUTER);
    }
    start(paths, server_id)?;
    end_stale(paths, security);
    // Before the mesh's lock: the registry asks the mesh.
    let connected: Vec<(String, String)> = registry::list()
        .into_iter()
        .filter(|computer| computer.server_id != server_id)
        .map(|computer| (computer.server_id, computer.name))
        .collect();
    match params["action"].as_str().unwrap_or_default() {
        "read" => {}
        "ask" => ask(security, caller, &phone, &connected, params)?,
        "reveal" => reveal(security, caller, &phone, params)?,
        "cancel" => {
            let id = params["id"].as_str().unwrap_or_default();
            let ended = security.approvals.withdraw_for_mesh(
                id,
                Some(caller),
                CANCELLED,
                security::now_ms(),
            );
            if let Some(request) = ended {
                withdrawn(security, request, CANCELLED);
            }
        }
        _ => bail!(UPDATE),
    }
    let last = security.approvals.last_for_mesh(caller, security::now_ms());
    let guard = mesh();
    Ok(view(guard.as_ref().context(UPDATE)?, &connected, last))
}

/// What the phone shows: names and switches, never keys, addresses or records.
fn view(
    state: &State,
    connected: &[(String, String)],
    last: Option<(ApprovalRequest, Option<String>)>,
) -> Value {
    let mut computers = vec![];
    let mut can_add = vec![];
    if let Some((mesh, view)) = state.mesh().zip(state.view.as_ref()) {
        let mut members: Vec<&Listed> = mesh.members().iter().collect();
        // The computer the phone is looking at first, then by name.
        members.sort_by_key(|m| (m.id != view.me, m.member.end.name.to_lowercase()));
        for m in members {
            let here = m.id == view.me;
            computers.push(json!({
                "id":m.id, "name":m.member.end.name, "here":here,
                "on":m.access == Access::On,
                "online":here || state.online(&m.id),
                // Only its own app can turn it on again.
                "offByItself":m.off_by_itself && !here,
                "main":mesh.hub_chosen() && m.id == mesh.hub(),
            }));
        }
        can_add = connected
            .iter()
            .filter(|(id, _)| mesh.members().iter().all(|m| m.member.end.server_id != *id))
            .map(|(id, name)| json!({"serverId":id,"name":name}))
            .collect();
    }
    json!({
        "version":1,
        "name":super::super::this_computer_name(),
        // Absent in answers from before it, where the phone shows no switch.
        "easy":state.mesh().map(|_| state.easy_on()),
        "meshVersion":state.mesh().map(|mesh| hex::encode(mesh.version())),
        "computers":computers, "canAdd":can_add,
        "request":last.map(|(request, ended)| about(&request, ended.as_deref())),
    })
}

fn about(request: &ApprovalRequest, ended: Option<&str>) -> Value {
    let status = match (&request.status, ended) {
        (ApprovalStatus::Pending, _) => "waiting",
        (ApprovalStatus::Approved | ApprovalStatus::Consumed, _) => "approved",
        (ApprovalStatus::Denied, _) => "declined",
        (_, Some(CANCELLED)) => "cancelled",
        (_, Some(MESH_CHANGED)) => "changed",
        _ => "expired",
    };
    let asked = request.mesh_change.as_ref();
    json!({
        "id":request.id, "status":status,
        "change":asked.map(|a| a.change.as_str()),
        "name":asked.map(|a| &a.name),
        "computer":asked.and_then(|a| a.member.as_ref()),
        "serverId":asked.map(|a| &a.server_id),
        "on":asked.and_then(|a| a.on),
        "easy":asked.and_then(|a| a.easy),
        "expiresAtMs":request.expires_at_ms,
        // The app's value for the PIN, and where that app is.
        "check":asked.and_then(|a| a.check.as_ref()).and_then(|check| {
            Some(json!({"random":check.app_random.as_ref()?, "app":check.app}))
        }),
    })
}

fn ask(
    security: &SecurityState,
    caller: &Principal,
    device: &RemotePairedDeviceRecord,
    connected: &[(String, String)],
    params: &Value,
) -> Result<()> {
    let now = security::now_ms();
    let phone = device.name.as_str();
    // Held until the ask is made, so it is about this mesh and one phone has one at a time.
    let guard = mesh();
    let state = guard.as_ref().context(UPDATE)?;
    let mesh = state.mesh().context(NO_MESH)?;
    let version = hex::encode(mesh.version());
    ensure!(params["meshVersion"] == version, CHANGED);
    ensure!(!mesh.crowded() && !mesh.full(), ON_A_COMPUTER);
    let me = state.view.as_ref().map(|view| view.me.as_str());
    let change = |change, member: &Listed, on| MeshChange {
        phone: phone.to_owned(),
        change,
        server_id: member.member.end.server_id.clone(),
        name: member.member.end.name.clone(),
        member: Some(member.id.clone()),
        on,
        easy: None,
        phone_key: None,
        check: None,
        mesh: mesh.id().to_owned(),
        version: version.clone(),
    };
    // The switch as the phone showed it has to be how it is, or it asks for something else.
    let easy_is = state.easy_on();
    let easy_seen = || ensure_same(params["easyWas"].as_bool(), easy_is);
    let member = || {
        mesh.member(params["computer"].as_str().unwrap_or_default())
            .filter(|m| !m.doubled)
            .context(CHANGED)
    };
    let asked = match params["change"].as_str().unwrap_or_default() {
        "access" => {
            let (member, on) = (member()?, params["on"].as_bool().context(UPDATE)?);
            ensure!((member.access == Access::On) != on, CHANGED);
            ensure!(
                !on || !member.off_by_itself || me == Some(member.id.as_str()),
                "{} turned its own Agent access off. Turn it on there.",
                member.member.end.name
            );
            change(MeshChangeKind::Access, member, Some(on))
        }
        "remove" => {
            let member = member()?;
            // It would have to leave by its own word, which also ends what it turned on.
            ensure!(me != Some(member.id.as_str()), ON_A_COMPUTER);
            change(MeshChangeKind::Remove, member, None)
        }
        "add" => {
            let (server_id, name) = connected
                .iter()
                .find(|(id, _)| params["serverId"] == *id)
                .context(CHANGED)?;
            let members = mesh.members();
            ensure!(
                members.iter().all(|m| m.member.end.server_id != *server_id),
                CHANGED
            );
            MeshChange {
                phone: phone.to_owned(),
                change: MeshChangeKind::Add,
                server_id: server_id.clone(),
                name: name.clone(),
                member: None,
                // One that was taken out before comes back shut, as nobody said otherwise.
                on: Some(NEW_MEMBER_ACCESS_ON && !mesh.was_removed(server_id)),
                easy: match params["easy"].as_bool() {
                    Some(easy) => {
                        easy_seen()?;
                        (easy != easy_is).then_some(easy)
                    }
                    None => None,
                },
                phone_key: None,
                check: None,
                mesh: mesh.id().to_owned(),
                version,
            }
        }
        "easy" => {
            let on = params["on"].as_bool().context(UPDATE)?;
            easy_seen()?;
            ensure!(on != easy_is, CHANGED);
            let own = me.and_then(|me| mesh.member(me)).context(CHANGED)?;
            MeshChange {
                member: None,
                ..change(MeshChangeKind::Easy, own, Some(on))
            }
        }
        // It wants to use all of the computers itself, with the card it showed (phone_page.rs).
        "phone" => {
            let key = device.device_key.as_ref().context(PHONES_ONLY)?;
            let card = state.phones.cards().get(&key.public_key).context(CHANGED)?;
            let own = me.and_then(|me| mesh.member(me)).context(CHANGED)?;
            ensure!(!is_row(&device.id) && state.takes_phones(), ON_A_COMPUTER);
            let known = state.phones.phones().is_live(&key.public_key);
            let again = state.phones.has_new_card(&key.public_key);
            ensure!(again || !known, CHANGED);
            // The PIN comes from what the two sides tell each other next, not from here.
            let commit = params["commit"].as_str().unwrap_or_default();
            ensure!(is_phone_ask_value(commit), UPDATE_PHONE);
            MeshChange {
                // As it calls itself on the card, which is what the app signs for.
                phone: Card::open(card)?.name,
                member: None,
                phone_key: Some(key.public_key.clone()),
                check: Some(PhoneCheck {
                    commit: commit.to_owned(),
                    app_random: None,
                    app: None,
                    phone_random: None,
                }),
                ..change(MeshChangeKind::Phone, own, None)
            }
        }
        _ => bail!(UPDATE),
    };
    let waiting = security.approvals.waiting_for_mesh(now);
    ensure!(waiting.iter().all(|(_, by)| by != caller), ONE_AT_A_TIME);
    ensure!(may_ask(caller, now), TOO_MANY);
    let mut action = ActionRequest::new(SensitiveAction::MeshChange, summary(&asked))
        .target(asked.server_id.clone())
        .detail(format!("The phone {phone} asked for this."))
        .mesh_change(asked);
    let is_phone = |asked: &MeshChange| asked.phone_key.is_some();
    if let (true, Some(key)) = (
        action.mesh_change.as_ref().is_some_and(is_phone),
        &device.device_key,
    ) {
        action.asking_key = Some(key.key_id.clone());
    }
    let request = security
        .open_request(caller, security::requester_for(caller, phone), &action, now)
        .request;
    crate::audit::record(
        crate::audit::Action::from_approval(&request),
        crate::audit::Actor::from(caller),
        crate::audit::Outcome::Pending,
        Some(crate::audit::ApprovalRef::from(&request)),
    );
    Ok(())
}

/// The phone says its value, which counts only after an app gave one and if it is the one it
/// promised.
fn reveal(
    security: &SecurityState,
    caller: &Principal,
    device: &RemotePairedDeviceRecord,
    params: &Value,
) -> Result<()> {
    let id = params["id"].as_str().unwrap_or_default();
    let random = params["random"].as_str().unwrap_or_default();
    let key = device.device_key.as_ref().context(PHONES_ONLY)?;
    let guard = mesh();
    let state = guard.as_ref().context(UPDATE)?;
    let card = state.phones.cards().get(&key.public_key).context(CHANGED)?;
    let commit = hex::encode(Sha256::digest(phone_ask_commit_input(&card.body, random)));
    let request =
        security
            .approvals
            .check_for_mesh(id, Some(caller), security::now_ms(), |check| {
                if is_phone_ask_value(random)
                    && check.app_random.is_some()
                    && check.commit == commit
                {
                    check.phone_random = Some(random.to_owned());
                }
            });
    let check = request.and_then(|request| request.mesh_change?.check);
    ensure!(
        check.is_some_and(|check| check.phone_random.is_some()),
        CHANGED
    );
    Ok(())
}

/// An owner's app gives its value for the PIN of the ask `id`, and asks again with it until the
/// phone said its own. The first app that does is the one the phone names.
pub(super) fn phone_check(security: &SecurityState, params: &Value) -> Result<Value> {
    let field = |key: &str| params[key].as_str().unwrap_or_default();
    let (id, random) = (field("id"), field("random"));
    ensure!(is_phone_ask_value(random), UPDATE);
    let guard = mesh();
    let state = guard.as_ref().context(UPDATE)?;
    let app: String = field("app")
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    let request = security
        .approvals
        .check_for_mesh(id, None, security::now_ms(), |check| {
            if check.app_random.is_none() {
                check.app_random = Some(random.to_owned());
                check.app = Some(app);
            }
        });
    let Some(asked) = request.and_then(|request| request.mesh_change) else {
        return Ok(json!({"version":1,"state":"over"}));
    };
    let check = asked.check.context(NOT_ASKED)?;
    if check.app_random.as_deref() != Some(random) {
        return Ok(json!({"version":1,"state":"elsewhere","app":check.app}));
    }
    let card = asked
        .phone_key
        .and_then(|key| state.phones.cards().get(&key));
    Ok(json!({"version":1,"state":"waits","random":check.phone_random,"card":card}))
}

fn ensure_same(seen: Option<bool>, is: bool) -> Result<()> {
    ensure!(seen == Some(is), CHANGED);
    Ok(())
}

/// One line for the security log and for apps that don't know this kind of ask.
fn summary(asked: &MeshChange) -> String {
    let name = &asked.name;
    let easy = |on| {
        let on = if on { "on" } else { "off" };
        format!("Turn {on} Fall back to Easy Connect for all your computers")
    };
    match (&asked.change, asked.on) {
        (MeshChangeKind::Easy, on) => easy(on.unwrap_or_default()),
        (MeshChangeKind::Add, _) if asked.easy.is_some() => format!(
            "Connect {name} to all your computers. {}",
            easy(asked.easy.unwrap_or_default())
        ),
        (MeshChangeKind::Add, _) => format!("Connect {name} to all your computers"),
        (MeshChangeKind::Phone, _) => format!("Let {} use all your computers", asked.phone),
        (MeshChangeKind::Remove, _) => format!("Take {name} out of all your computers"),
        (_, Some(true)) => format!("Turn on Agent access for {name}"),
        _ => format!("Turn off Agent access for {name}"),
    }
}

fn may_ask(caller: &Principal, now: u64) -> bool {
    static ASKED: Mutex<Option<HashMap<String, Vec<u64>>>> = Mutex::new(None);
    let Principal::Device { device_id } = caller else {
        return false;
    };
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    let asked = asked.get_or_insert_with(HashMap::new);
    asked.retain(|_, times| {
        times.retain(|at| now.saturating_sub(*at) < ASKS_WITHIN_MS);
        !times.is_empty()
    });
    let times = asked.entry(device_id.clone()).or_default();
    let free = times.len() < ASKS;
    if free {
        times.push(now);
    }
    free
}

/// Ends the asks that can't be approved any more: the mesh is another one now, or the phone isn't
/// paired. Their cards close.
pub(crate) fn end_stale(paths: &GxserverPaths, security: &SecurityState) {
    let waiting = security.approvals.waiting_for_mesh(security::now_ms());
    if waiting.is_empty() {
        return;
    }
    let now = {
        let guard = mesh();
        // Not read yet: nothing is known about it.
        if guard.is_none() && file(paths).is_file() {
            return;
        }
        guard.as_ref().and_then(State::mesh).map(named)
    };
    for (request, by) in waiting {
        let about = request.mesh_change.as_ref();
        let why = if about.map(|a| (a.mesh.clone(), a.version.clone())) != now {
            MESH_CHANGED
        } else if matches!(paired_phone(paths, &by), Ok(None)) {
            PHONE_REMOVED
        } else {
            continue;
        };
        end(security, &request.id, why);
    }
}

fn named(mesh: &Mesh) -> (String, String) {
    (mesh.id().to_owned(), hex::encode(mesh.version()))
}

fn end(security: &SecurityState, id: &str, why: &str) {
    let ended = security
        .approvals
        .withdraw_for_mesh(id, None, why, security::now_ms());
    if let Some(request) = ended {
        withdrawn(security, request, why);
    }
}

fn withdrawn(security: &SecurityState, request: ApprovalRequest, why: &str) {
    security.publish(SecurityEvent::ApprovalWithdrawn {
        request,
        why: why.to_owned(),
    });
}

/// The mesh on one side of a change, and whether its computers fall back to Easy Connect then.
#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    pub(super) mesh: &'a Mesh,
    pub(super) easy: bool,
    pub(super) phones: &'a Phones,
}

/// The owner's app signed the ask `id`: `after` is `before` with what it signed. Spends the ask, or
/// says why not. Called under the mesh's lock, right before `after` counts.
pub(super) fn approve(
    paths: &GxserverPaths,
    security: &SecurityState,
    caller: &Principal,
    id: &str,
    before: Side<'_>,
    after: Side<'_>,
) -> Result<ApprovalRequest> {
    let now = security::now_ms();
    let request = security
        .approvals
        .read(id, caller, now)
        .filter(|request| request.action == SensitiveAction::MeshChange)
        .context(security::GONE_MESSAGE)?;
    let asked = request.mesh_change.as_ref().context(NOT_ASKED)?;
    if request.status == ApprovalStatus::Pending {
        let by = Principal::Device {
            device_id: request.requested_by.device_id.clone().unwrap_or_default(),
        };
        if (asked.mesh.clone(), asked.version.clone()) != named(before.mesh) {
            end(security, id, MESH_CHANGED);
            bail!("Your computers changed after the phone asked. Ask again from the phone.");
        }
        if paired_phone(paths, &by)?.is_none() {
            end(security, id, PHONE_REMOVED);
            bail!("That phone isn’t paired with this computer any more.");
        }
        ensure!(does_only(before.mesh, after.mesh, asked), NOT_ASKED);
        ensure!(lets_in_only(before.phones, after.phones, asked), NOT_ASKED);
        let easy = match asked.change {
            MeshChangeKind::Easy => asked.on,
            _ => asked.easy,
        };
        ensure!(after.easy == easy.unwrap_or(before.easy), NOT_ASKED);
    }
    security
        .approvals
        .spend_mesh(&request, caller, now)
        .map_err(|error| anyhow!(error.to_string()))
}

/// Whether going from `before` to `after` is `asked` and nothing besides.
fn does_only(before: &Mesh, after: &Mesh, asked: &MeshChange) -> bool {
    type Switch = (Access, bool, bool);
    let sides = |mesh: &Mesh| -> BTreeMap<String, Switch> {
        let side = |m: &Listed| (m.id.clone(), (m.access, m.off_by_itself, m.doubled));
        mesh.members().iter().map(side).collect()
    };
    let (mut was, mut is) = (sides(before), sides(after));
    let hub_stays = before.hub() == after.hub();
    let on = |side: Option<Switch>| side.map(|(access, ..)| access == Access::On);
    match (&asked.change, asked.member.as_deref()) {
        (MeshChangeKind::Access, Some(id)) => {
            was.remove(id).is_some()
                && asked.on.is_some()
                && on(is.remove(id)) == asked.on
                && was == is
                && hub_stays
        }
        (MeshChangeKind::Remove, Some(id)) => {
            was.remove(id).is_some() && was == is && (hub_stays || before.hub() == id)
        }
        (MeshChangeKind::Add, None) => {
            let mut new = after
                .members()
                .iter()
                .filter(|m| before.member(&m.id).is_none());
            let (Some(new), None) = (new.next(), new.next()) else {
                return false;
            };
            new.member.end.server_id == asked.server_id
                && asked.on.is_some()
                && on(is.remove(&new.id)) == asked.on
                && was == is
                && hub_stays
        }
        (MeshChangeKind::Easy | MeshChangeKind::Phone, None) => was == is && hub_stays,
        _ => false,
    }
}

/// Whether the only phone that is let in between the two is the one that asked, if one did.
fn lets_in_only(before: &Phones, after: &Phones, asked: &MeshChange) -> bool {
    let key = asked.phone_key.as_deref();
    if before.all_outs() != after.all_outs() {
        return false;
    }
    let new = |key: &&str| after.is_live(key);
    let changed = after.keys().filter(|key| before.get(key) != after.get(key));
    let mut changed = changed.peekable();
    match (&asked.change, key) {
        (MeshChangeKind::Phone, Some(key)) => {
            changed.peek().is_some_and(|who| *who == key)
                && changed.next().as_ref().is_some_and(new)
                && changed.next().is_none()
        }
        (MeshChangeKind::Phone, None) => false,
        _ => changed.next().is_none(),
    }
}

impl State {
    pub(super) fn online(&self, id: &str) -> bool {
        let now = now_ms();
        let heard = self.heard.get(id);
        heard.is_some_and(|h| (0..=super::manage::ONLINE_MS).contains(&(now - h.at_ms)))
    }
}
