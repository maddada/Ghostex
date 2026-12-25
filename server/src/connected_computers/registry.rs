//! The computers this gxserver can reach for its agents, and the access tokens it gave the
//! computers that may reach it.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::Rng;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

/// A registration lasts this long unless the desktop app that made it renews it.
pub(crate) const DEFAULT_REGISTRATION_TTL: Duration = Duration::from_secs(180);
const MAX_REGISTRATION_TTL: Duration = Duration::from_secs(900);
const MAX_NAME_CHARS: usize = 80;

/// Which side opened the connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Direction {
    /// This computer's desktop app connected to it (a machine in Settings > Devices > Saved computers).
    Outbound,
    /// It connected to this computer, and its desktop app told this gxserver how to reach it back.
    Inbound,
}

impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Direction::Outbound => "outbound",
            Direction::Inbound => "inbound",
        }
    }
}

/// A computer this gxserver forwards its agents' requests to.
///
/// CDXC:RemoteMachines 2026-11-03 DECISION:
/// The user chose that any agent on a computer may start, message and read sessions on every computer it is connected to, in both directions, with no question asked: "connecting a computer is permission enough". The one gate is the computer's Agent access switch in Settings > Devices > Saved computers (on by default), which `agent_access` carries; while it is off every agent request to or from that computer is refused with a plain error.
/// SEE-ALSO: apps/desktop/src/app/remote_conn/connected_computers.rs (registers and renews these), server/src/ghostex_cli/rpc.rs (the CLI's `--computer` and refs of another computer), server/src/coordinators/remote_threads.rs (threads on another computer).
#[derive(Clone)]
pub(crate) struct ConnectedComputer {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) base_url: String,
    token: String,
    pub(crate) direction: Direction,
    pub(crate) agent_access: bool,
    /// Whose switch turned Agent access off, for the refusal's wording.
    pub(crate) off_by: Option<OffBy>,
    /// The id this computer's desktop app keeps for it (Settings > Devices > Saved computers), so a
    /// message held for it (held_sends.rs) finds it even when the app only knew that id.
    pub(crate) machine_id: Option<String>,
    /// Connected, but the owner hasn't yet let the two computers' agents reach each other.
    pub(crate) waiting: Option<WaitingOn>,
    /// `macos`, `linux` or `windows`, as that computer's gxserver said it (`issueComputerGrant`);
    /// `None` from an older gxserver or app. GBot Settings > Computer offers computer use only on
    /// a Mac (gbots/computer/ops.rs).
    pub(crate) platform: Option<String>,
    expires_at: Instant,
}

/*
CDXC:RemoteMachines 2026-11-10 WHY:
A Ghostex user's coordinator could see no connected computer while the user worked with all three in the sidebar: "what I get to use in the UI and what it has access to in the ghostex agents commands are different". The app reaches a computer through its own SSH tunnel with that computer's token file, while agents reach it only through this registry, which the app filled only after both computers' "Let the agents on … reach each other" approvals; until then the computer wasn't listed at all and the CLI said nothing is connected. The app now registers it as waiting, with no address or token, so `ghostex computers` lists it and every agent call to it says what to approve and where.
*/
/// Where the approval that lets the two computers' agents reach each other waits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WaitingOn {
    /// A card in Ghostex on this computer can answer it (`waitingOn: "here"`).
    Here,
    /// Only Ghostex on that computer (or a phone paired with it) can (`waitingOn: "there"`).
    There,
}

/// Which computer's Agent access switch is off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OffBy {
    /// This computer's own switch (Settings here).
    ThisComputer,
    /// The other computer's switch (Settings there).
    OtherComputer,
}

impl ConnectedComputer {
    pub(super) fn pair(server: &str, name: &str, enabled: bool) -> Self {
        Self {
            server_id: server.into(),
            name: name.into(),
            base_url: String::new(),
            token: String::new(),
            direction: Direction::Outbound,
            agent_access: enabled,
            off_by: (!enabled).then_some(OffBy::ThisComputer),
            machine_id: None,
            waiting: None,
            platform: None,
            expires_at: Instant::now(),
        }
    }

    // Apply the same veto to callers outside the HTTP relay (held sends,
    // coordinator lookups and diagnostics). Do not hand out a usable token.
    fn effective(mut self) -> Self {
        if super::pairs::off(&self.server_id) || super::mesh::off(&self.server_id) {
            self.agent_access = false;
            self.off_by = Some(OffBy::ThisComputer);
            self.base_url.clear();
            self.token.clear();
        }
        self
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// Whether `url` (at this computer's address) may get its token: only a listener of this
    /// account, or, for a computer that connected in, the OpenSSH Server holding its SSH way back
    /// (ghostex_paths::loopback_owner::check_ssh_way_back_url).
    pub(crate) fn check_listener(
        &self,
        url: &str,
    ) -> Result<(), ghostex_paths::loopback_owner::ForeignListener> {
        match self.direction {
            Direction::Inbound => ghostex_paths::loopback_owner::check_ssh_way_back_url(url),
            Direction::Outbound => ghostex_paths::loopback_owner::check_url(url),
        }
    }

    /// What `listConnectedComputers` shows: never the token or the address it is reached at.
    pub(crate) fn public_view(&self) -> Value {
        let mut view = json!({
            "serverId": self.server_id,
            "name": self.name,
            "direction": self.direction.as_str(),
            "agentAccess": self.agent_access,
            "recoveryEpoch": super::reachability::recovery_epoch(&self.server_id),
        });
        if let Some(platform) = &self.platform {
            view["platform"] = json!(platform);
        }
        if let Some(message) = self.waiting_message() {
            view["waitingForApproval"] = json!(message);
        }
        view
    }

    /// Why agents can't reach it yet and what to approve where; `None` once they can. Only an
    /// older gxserver still asks for this (plain approvals let agents in without a card); the
    /// words name no card that no longer exists (the approval cards page, 2026-11-17).
    pub(crate) fn waiting_message(&self) -> Option<String> {
        let name = &self.name;
        let this = super::this_computer_name();
        Some(match self.waiting? {
            WaitingOn::Here => format!(
                "{name} is connected, but agents here can't use it yet: Ghostex on {this} shows a card asking to let {name}'s agents in. Approve it there, then try again."
            ),
            WaitingOn::There => format!(
                "{name} is connected, but agents here can't use it yet: {name} runs an older Ghostex, which asks first. Approve its card about {this}'s agents in Ghostex on a computer or phone that owns {name}, or update Ghostex on {name} so it doesn't ask, then try again."
            ),
        })
    }
}

/// A token this gxserver handed to another computer so that computer's agents can reach it.
struct PeerGrant {
    token: String,
    name: String,
    agent_access: bool,
    expires_at: Instant,
    /// The desktop app issued it (`issue_grant`'s `desktop_issued`): only such a computer's
    /// relayed messages may count as the user's (session_chat_send/sender_mark.rs
    /// `RELAYED_USER_SEND`). Both callers today pass true (the grant route, which only the owner
    /// session and the token file reach, and an approved server link), so this only guards a
    /// future caller that issues grants for someone else.
    owner_issued: bool,
    /// Issued through the grant route (`/api/issueComputerGrant`: the owner's app connecting it in
    /// Settings > Devices, or the token file), not for a server link, whose card only asked to link
    /// the two computers' agents (`issue_server_link_grant`). Only such a computer may switch
    /// CLIProxyAPI and GBots here (`app_connected`, machine_extensions.rs). Grants live in memory
    /// only: after an update each comes back on its next renewal (within a minute), as its kind.
    app_connected: bool,
}

/// Who asked for a grant: the grant route (the owner's app or the token file), a server link the
/// user approved, or anyone else.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GrantIssuer {
    App,
    ServerLink,
    Other,
}

#[derive(Default)]
struct Registry {
    computers: BTreeMap<String, ConnectedComputer>,
    // Diagnostic addresses only. Never cache a second grant, or change relay selection.
    tunnels: BTreeMap<String, (String, String, Instant)>,
    grants: BTreeMap<String, PeerGrant>,
    /// Computers this computer's own desktop app turned Agent access off for, until when (renewed
    /// while the app keeps renewing them).
    denied: BTreeMap<String, Instant>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(|| Mutex::new(Registry::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the desktop app sends to register a computer.
pub(crate) struct Registration {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) base_url: String,
    pub(crate) token: String,
    pub(crate) direction: Direction,
    pub(crate) agent_access: bool,
    pub(crate) ttl: Duration,
    /// This computer's own desktop app sent it (`owner`), rather than the other computer's.
    pub(crate) owner: bool,
    /// Agent access is off because the other computer's switch is (`offOnOtherComputer`).
    pub(crate) off_on_other_computer: bool,
    /// The desktop app's own id for the computer (`machineId`), when it sent one.
    pub(crate) machine_id: Option<String>,
    /// `waitingOn`: registered while the owner's approval waits (no address, no token).
    pub(crate) waiting: Option<WaitingOn>,
    /// `platform`: what the computer runs, when its gxserver said it.
    pub(crate) platform: Option<String>,
}

impl Registration {
    /// Reads and checks `registerConnectedComputer`'s params. Errors never quote the token.
    pub(crate) fn from_params(params: &Value, local_server_id: &str) -> Result<Self, String> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let server_id = text("serverId").ok_or("serverId is required.")?;
        if !is_server_id(&server_id) {
            return Err("serverId is not a gxserver server id.".to_string());
        }
        if server_id == local_server_id {
            return Err("A computer cannot be connected to itself.".to_string());
        }
        let name = text("name")
            .map(|name| name.chars().take(MAX_NAME_CHARS).collect::<String>())
            .unwrap_or_else(|| server_id.clone());
        let direction = match text("direction").as_deref() {
            None | Some("outbound") => Direction::Outbound,
            Some("inbound") => Direction::Inbound,
            Some(_) => return Err("direction must be outbound or inbound.".to_string()),
        };
        let waiting = match text("waitingOn").as_deref() {
            None => None,
            Some("here") => Some(WaitingOn::Here),
            Some("there") => Some(WaitingOn::There),
            Some(_) => return Err("waitingOn must be here or there.".to_string()),
        };
        let agent_access = waiting.is_none()
            && params
                .get("agentAccess")
                .and_then(Value::as_bool)
                .unwrap_or(true);
        // A computer with Agent access off, or still waiting for the owner, is registered only so
        // its refusals can name it: it has no address and no token.
        let (base_url, token) = if agent_access {
            let base_url = text("baseUrl").ok_or("baseUrl is required.")?;
            let base_url = loopback_base_url(&base_url)
                .ok_or("baseUrl must be http://127.0.0.1:<port> or http://localhost:<port>.")?;
            let token = text("token").ok_or("token is required.")?;
            if !is_token(&token) {
                return Err("token is not a gxserver token.".to_string());
            }
            (base_url, token)
        } else {
            (String::new(), String::new())
        };
        let ttl = params
            .get("ttlMs")
            .and_then(Value::as_u64)
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_REGISTRATION_TTL)
            .clamp(Duration::from_secs(10), MAX_REGISTRATION_TTL);
        let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
        Ok(Self {
            server_id,
            name,
            base_url,
            token,
            direction,
            agent_access,
            ttl,
            owner: flag("owner"),
            off_on_other_computer: flag("offOnOtherComputer"),
            machine_id: text("machineId").map(|id| id.chars().take(MAX_NAME_CHARS).collect()),
            waiting,
            platform: text("platform").filter(|platform| is_platform(platform)),
        })
    }
}

/// The platforms `RemoteAccessPlatform` names (remote_access/identity.rs).
pub(crate) fn is_platform(value: &str) -> bool {
    matches!(value, "macos" | "linux" | "windows")
}

fn is_token(token: &str) -> bool {
    token.len() <= 512 && !token.chars().any(char::is_whitespace)
}

/// Server ids are `S` plus base-36 digits (`ids::create_server_id`).
pub(crate) fn is_server_id(value: &str) -> bool {
    value.len() >= 2
        && value.len() <= 64
        && value.starts_with('S')
        && value[1..].chars().all(|c| c.is_ascii_alphanumeric())
}

/// Only a loopback address is accepted: a registered computer is always reached through the SSH
/// tunnel's forwarded port on this computer, so nothing can point gxserver at another host.
fn loopback_base_url(value: &str) -> Option<String> {
    let rest = value.trim_end_matches('/').strip_prefix("http://")?;
    let (host, port) = rest.rsplit_once(':')?;
    if !matches!(host, "127.0.0.1" | "localhost") {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port != 0).then(|| format!("http://127.0.0.1:{port}"))
}

/// Adds or renews a computer: where this gxserver reaches it and the token that computer gave
/// this one (`issue_grant` on its side). Returns whether Agent access is on for it.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// When two computers each connect to the other, both desktop apps renew both gxservers every minute, so one side's "on" used to overwrite the other side's "off" until the next renewal flipped it back. A switch this computer's own app turned off is a local deny: another computer's registration cannot turn access back on, and `issue_grant` mints nothing for it, until this computer's app turns it on again.
pub(crate) fn register(registration: Registration) -> bool {
    if registration.owner && registration.direction == Direction::Outbound {
        if let Some(machine) = &registration.machine_id {
            super::pairs::remember_saved_hub(&registration.server_id, machine);
        }
    }
    if !registration.agent_access && registration.waiting.is_none() {
        super::pairs::disable(&registration.server_id);
    }
    let mut registry = registry();
    let now = Instant::now();
    prune(&mut registry, now);
    let denied_here = !registration.owner && registry.denied.contains_key(&registration.server_id);
    let agent_access = registration.agent_access && !denied_here;
    let waiting = registration.waiting.filter(|_| !denied_here);
    let off_by = match (
        agent_access || waiting.is_some(),
        registration.owner,
        registration.off_on_other_computer,
    ) {
        (true, _, _) => None,
        (false, _, true) => Some(OffBy::OtherComputer),
        (false, true, false) => Some(OffBy::ThisComputer),
        // Another computer's app says its switch is off, unless this one's own deny holds.
        (false, false, false) if denied_here => Some(OffBy::ThisComputer),
        (false, false, false) => Some(OffBy::OtherComputer),
    };
    let (base_url, token) = if agent_access {
        (registration.base_url, registration.token)
    } else {
        (String::new(), String::new())
    };
    let (server_id, name) = (registration.server_id.clone(), registration.name.clone());
    if !agent_access || waiting.is_some() {
        registry.tunnels.retain(|_, (id, _, _)| id != &server_id);
    } else if registration.owner && registration.direction == Direction::Outbound {
        if let Some(mid) = registration.machine_id.as_ref() {
            registry.tunnels.insert(
                mid.clone(),
                (server_id.clone(), base_url.clone(), now + registration.ttl),
            );
        }
    }
    registry.computers.insert(
        registration.server_id.clone(),
        ConnectedComputer {
            server_id: registration.server_id,
            name: registration.name,
            base_url,
            token,
            direction: registration.direction,
            agent_access,
            off_by,
            machine_id: registration.machine_id,
            waiting,
            platform: registration.platform,
            expires_at: now + registration.ttl,
        },
    );
    drop(registry);
    // A computer that is back may have messages waiting for it here.
    if agent_access {
        super::reachability::record_success(&server_id, super::reachability::Route::Direct);
        super::held_sends::note_registered(&server_id, &name);
    }
    agent_access
}

/// Agent access for `server_id` is off on this computer (its own app's switch), so nothing is
/// minted for it.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct GrantDenied;

/// The token `server_id`'s agents use to reach this gxserver: kept and renewed, or a new one when
/// `rotate` (a new way back was opened, or the machine reconnected) or when there is none. With
/// Agent access off the grant is dropped and there is no token. `owner` is this computer's own
/// app: its "on" lifts this computer's deny; anyone else is refused while the deny holds.
/// `desktop_issued`: the desktop app asked for it (the owner session or the token file, or a
/// server link the user approved), so the computer's relayed messages may count as the user's
/// (`owner_issued`); a renewal that keeps the token keeps it.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// The token rotates whenever the way back is (re)opened: a dead reverse forward frees its port on the other computer, where any local user could listen and collect the token the other side keeps sending, so a token must never outlive the tunnel it was handed over through.
pub(crate) fn issue_grant(
    server_id: &str,
    name: &str,
    agent_access: bool,
    rotate: bool,
    ttl: Duration,
    owner: bool,
    desktop_issued: bool,
) -> Result<Option<String>, GrantDenied> {
    let issuer = if desktop_issued {
        GrantIssuer::App
    } else {
        GrantIssuer::Other
    };
    issue_grant_by(server_id, name, agent_access, rotate, ttl, owner, issuer)
}

/// [`issue_grant`] for a server link the user approved (remote_access/server_links.rs `grant`):
/// owner-issued like the app's, but not `app_connected`.
pub(crate) fn issue_server_link_grant(
    server_id: &str,
    name: &str,
    rotate: bool,
    ttl: Duration,
) -> Result<Option<String>, GrantDenied> {
    issue_grant_by(
        server_id,
        name,
        true,
        rotate,
        ttl,
        false,
        GrantIssuer::ServerLink,
    )
}

fn issue_grant_by(
    server_id: &str,
    name: &str,
    agent_access: bool,
    rotate: bool,
    ttl: Duration,
    owner: bool,
    issuer: GrantIssuer,
) -> Result<Option<String>, GrantDenied> {
    let mut registry = registry();
    let now = Instant::now();
    prune(&mut registry, now);
    if owner && agent_access {
        registry.denied.remove(server_id);
    }
    if !owner && registry.denied.contains_key(server_id) {
        registry.grants.remove(server_id);
        return Err(GrantDenied);
    }
    if !agent_access {
        registry.grants.remove(server_id);
        return Ok(None);
    }
    let kept = registry.grants.get(server_id).filter(|_| !rotate);
    let token = kept
        .map(|grant| grant.token.clone())
        .unwrap_or_else(new_peer_token);
    // A renewal that keeps the token keeps what the desktop app said of it.
    let owner_issued = issuer != GrantIssuer::Other || kept.is_some_and(|grant| grant.owner_issued);
    let app_connected = issuer == GrantIssuer::App || kept.is_some_and(|grant| grant.app_connected);
    registry.grants.insert(
        server_id.to_string(),
        PeerGrant {
            token: token.clone(),
            name: name.chars().take(MAX_NAME_CHARS).collect(),
            agent_access,
            expires_at: now + ttl.clamp(Duration::from_secs(10), MAX_REGISTRATION_TTL),
            owner_issued,
            app_connected,
        },
    );
    drop(registry);
    super::reachability::record_success(server_id, super::reachability::Route::Direct);
    Ok(Some(token))
}

/// Whether `server_id`'s live grant was issued by the desktop app (`issue_grant`'s
/// `desktop_issued`).
pub(crate) fn owner_issued(server_id: &str) -> bool {
    let mut registry = registry();
    prune(&mut registry, Instant::now());
    registry
        .grants
        .get(server_id)
        .is_some_and(|grant| grant.owner_issued && grant.agent_access)
}

/// Whether `server_id`'s live grant came through the grant route (the owner's app connected it),
/// not a server link (`PeerGrant::app_connected`).
pub(crate) fn app_connected(server_id: &str) -> bool {
    let mut registry = registry();
    prune(&mut registry, Instant::now());
    registry
        .grants
        .get(server_id)
        .is_some_and(|grant| grant.app_connected && grant.owner_issued && grant.agent_access)
}

/// Whether `server_id` holds a live grant now (a renewal keeps it; the security log notes only new ones).
pub(crate) fn has_grant(server_id: &str) -> bool {
    let mut registry = registry();
    prune(&mut registry, Instant::now());
    registry.grants.contains_key(server_id)
}

/// Drops the token `server_id` was given, so its agents are refused from now on. `deny` (this
/// computer's own app turning the switch off) also keeps it from being minted again for `ttl`.
pub(crate) fn revoke_grant(server_id: &str, deny: bool, ttl: Duration) -> bool {
    if deny {
        super::pairs::disable(server_id);
    }
    let mut registry = registry();
    if deny {
        registry.denied.insert(
            server_id.to_string(),
            Instant::now() + ttl.clamp(Duration::from_secs(10), MAX_REGISTRATION_TTL),
        );
    }
    registry.tunnels.retain(|_, (id, _, _)| id != server_id);
    registry.grants.remove(server_id).is_some()
}

/// Forgets a computer and the token it was given, so its agents are refused from now on.
pub(crate) fn unregister(server_id: &str) -> bool {
    let mut registry = registry();
    registry.tunnels.retain(|_, (id, _, _)| id != server_id);
    let had_grant = registry.grants.remove(server_id).is_some();
    let removed = registry.computers.remove(server_id).is_some() || had_grant;
    drop(registry);
    if removed {
        super::reachability::record_success(server_id, super::reachability::Route::Direct);
    }
    removed
}

/// Forgets how `server_id` is reached if that is still `base_url`, whose tunnel is gone. The token
/// it was given stays. Returns whether it was listed there.
pub(crate) fn forget_address(server_id: &str, base_url: &str) -> bool {
    let mut registry = registry();
    let gone = registry
        .computers
        .get(server_id)
        .is_some_and(|computer| computer.base_url == base_url);
    if gone {
        registry.computers.remove(server_id);
    }
    gone
}

/// Every connected computer, without tokens.
pub(crate) fn list() -> Vec<ConnectedComputer> {
    let mut all = snapshot().1;
    for paired in approved_links() {
        if let Some(old) = all.iter_mut().find(|old| old.server_id == paired.server_id) {
            if !paired.agent_access {
                old.agent_access = false;
                old.off_by = paired.off_by;
            }
        } else {
            all.push(paired);
        }
    }
    all
}

/// The computers reached over an approved link: a mesh link where the mesh lets agents through,
/// else an older approved pair. An older pair that is off keeps its say.
pub(super) fn approved_links() -> Vec<ConnectedComputer> {
    let mut links = super::pairs::list();
    for meshed in super::mesh::list() {
        match links.iter_mut().find(|l| l.server_id == meshed.server_id) {
            Some(pair) if pair.agent_access => *pair = meshed,
            Some(_) => {}
            None => links.push(meshed),
        }
    }
    for link in &mut links {
        if link.agent_access && super::mesh::off(&link.server_id) {
            *link = ConnectedComputer::pair(&link.server_id, &link.name, false);
        }
    }
    links
}

/// Capture the observation time while holding the same lock as registration
/// changes. Concurrent reports can start and finish in either order.
pub(super) fn snapshot() -> (Instant, Vec<ConnectedComputer>) {
    let mut registry = registry();
    let at = Instant::now();
    prune(&mut registry, at);
    let computers: Vec<_> = registry.computers.values().cloned().collect();
    drop(registry);
    (
        at,
        computers
            .into_iter()
            .map(ConnectedComputer::effective)
            .collect(),
    )
}

/// The connected computer a held message names: by its server id, or by the desktop app's own id
/// for it when the message was held before this computer learned the server id.
pub(crate) fn find_by_server_or_machine(
    server_id: &str,
    machine_id: Option<&str>,
) -> Option<ConnectedComputer> {
    let mut registry = registry();
    prune(&mut registry, Instant::now());
    let found = registry
        .computers
        .get(server_id)
        .filter(|_| !server_id.is_empty())
        .or_else(|| {
            let machine_id = machine_id.filter(|id| !id.is_empty())?;
            registry
                .computers
                .values()
                .find(|computer| computer.machine_id.as_deref() == Some(machine_id))
        })
        .cloned();
    drop(registry);
    found.map(ConnectedComputer::effective)
}

pub(crate) fn find(server_id: &str) -> Option<ConnectedComputer> {
    find_by_server_or_machine(server_id, None)
}

/// Who a bearer token belongs to when it is not this gxserver's own token.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum PeerAuthorization {
    Allowed { server_id: String, name: String },
    AccessOff { name: String },
}

// Called with the pair lock held. Effective registrations themselves consult
// the pair veto, so only read the identity mapping here.
pub(super) fn registered_machine_ids() -> Vec<(String, String)> {
    let mut r = registry();
    prune(&mut r, Instant::now());
    r.computers
        .iter()
        .filter_map(|(sid, c)| Some((c.machine_id.clone()?, sid.clone())))
        .collect()
}

pub(super) fn switch_permits(server: &str) -> bool {
    let mut r = registry();
    prune(&mut r, Instant::now());
    !r.denied.contains_key(server)
        && r.computers
            .get(server)
            .is_none_or(|c| c.agent_access && c.waiting.is_none())
}
pub(crate) fn authorize_peer_token(provided: &str) -> Option<PeerAuthorization> {
    if provided.starts_with("gxpeer_pair_") {
        return super::pairs::authorize(provided);
    }

    let mut registry = registry();
    prune(&mut registry, Instant::now());
    let (server_id, name, enabled) = registry.grants.iter().find_map(|(server_id, grant)| {
        (grant.token.len() == provided.len()
            && bool::from(grant.token.as_bytes().ct_eq(provided.as_bytes())))
        .then(|| (server_id.clone(), grant.name.clone(), grant.agent_access))
    })?;
    drop(registry);
    Some(
        if enabled && !super::pairs::off(&server_id) && !super::mesh::shut_out(&server_id) {
            PeerAuthorization::Allowed { server_id, name }
        } else {
            PeerAuthorization::AccessOff { name }
        },
    )
}

fn prune(registry: &mut Registry, now: Instant) {
    registry
        .computers
        .retain(|_, computer| computer.expires_at > now);
    registry.grants.retain(|_, grant| grant.expires_at > now);
    registry.tunnels.retain(|_, (_, _, expires)| *expires > now);
    registry.denied.retain(|_, until| *until > now);
}

fn new_peer_token() -> String {
    let mut random = [0_u8; 32];
    rand::rng().fill_bytes(&mut random);
    format!("gxpeer_{}", URL_SAFE_NO_PAD.encode(random))
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    let mut registry = registry();
    registry.tunnels.clear();
    registry.computers.clear();
    registry.grants.clear();
    registry.denied.clear();
}

// CDXC:RemoteMachines 2026-12-13 WHY: two saved machines may reach one server.
// Give diagnostics its other live loopback address only while the current grant
// permits it. Do not pass a token to this path, even if a port has been reused.
pub(super) fn diagnostic_tunnel(mid: &str) -> Option<(String, String)> {
    let mut r = registry();
    prune(&mut r, Instant::now());
    let (sid, url, _) = r.tunnels.get(mid)?;
    let current = r.computers.get(sid)?;
    (current.agent_access
        && current.waiting.is_none()
        && !r.denied.contains_key(sid)
        && current.base_url != *url)
        .then(|| (sid.clone(), url.clone()))
}
