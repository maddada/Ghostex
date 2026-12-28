// Tells this computer's gxserver which machines the app is connected to, and tells each machine
// how its agents reach this computer back, so agents on either side can use the other.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::helpers::*;
use crate::*;

/// How often a connected machine is registered again; the registration lasts three times as long,
/// so a missed renewal never cuts an agent off.
const RENEW_EVERY: Duration = Duration::from_secs(60);
const REGISTRATION_TTL_MS: u64 = 180_000;
/// After a machine refused the way back (an sshd without remote forwarding), it is tried again
/// this much later instead of on every renewal.
const REVERSE_TUNNEL_RETRY: Duration = Duration::from_secs(10 * 60);
const RPC_TIMEOUT: Duration = Duration::from_secs(10);

/// One machine's registration, kept per machine: each window holds its own connections, so one
/// window's renewal or close must not decide for another's.
#[derive(Default)]
struct MachineRegistration {
    last_renewal: Option<Instant>,
    /// The server id it was registered under, to unregister it when its last connection ends.
    server_id: Option<String>,
    /// The connections (by their unique per-connection holder id) that still reach it, across
    /// windows.
    holders: HashSet<u64>,
    /// When the way back may be tried again after the machine refused it.
    reverse_retry_at: Option<Instant>,
    /// The request letting this pair connect that each side's gxserver is waiting on: the
    /// renewal reads it instead of calling that side again (CDXC:Security 2026-11-08 below).
    waiting: HashMap<Side, String>,
    /// Sides whose request was denied or lapsed unanswered: not asked again until Agent access is
    /// turned off and on, or the app restarts.
    declined: HashSet<Side>,
    /// The note that this machine shares this computer's server id was shown, so the renewal every
    /// minute does not show it again.
    shared_server_id_noted: bool,
    /// A registration pass for this machine is currently running on its background thread.
    in_flight: bool,
}

/// Which gxserver a renewal call goes to: this computer's or the connected machine's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    Local,
    Remote,
}

fn state() -> MutexGuard<'static, HashMap<String, MachineRegistration>> {
    static STATE: OnceLock<Mutex<HashMap<String, MachineRegistration>>> = OnceLock::new();
    STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct RegistrationJob {
    machine_id: String,
    holder_id: u64,
    name: String,
    agent_access: bool,
    target: GpuiRemoteGxserverRequestTarget,
    /// The live way back: its port on the machine and the listener here it lands on.
    reverse: Option<(u16, u16)>,
    may_open_reverse: bool,
    /// Mint new tokens on both sides: the way back is about to be (re)opened.
    rotate: bool,
}

struct RegistrationOutcome {
    machine_id: String,
    holder_id: u64,
    /// Requests this renewal waits on, to show as approval cards (machine id `None` for this
    /// computer's gxserver).
    waiting: Vec<(
        Option<String>,
        ghostex_gx_protocol::approval::ApprovalRequest,
    )>,
    opened_reverse: Option<GpuiRemoteReverseTunnel>,
    reverse_failed: bool,
    /// The machine's own switch is off for this computer: the way back closes here too.
    close_reverse: bool,
    /// Agent access is on, but the machine is another computer whose gxserver has this computer's
    /// server id, so it was not registered: the machine's name and the shared id, for the note.
    shared_server_id: Option<(String, String)>,
}

/// The gxserver server id of a connected remote machine, once its registration learned it.
pub(crate) fn gpui_remote_machine_server_id(remote_machine_id: &str) -> Option<String> {
    state()
        .get(remote_machine_id)
        .and_then(|machine| machine.server_id.clone())
}

/// Whether a connected remote machine other than `remote_machine_id` reported `server_id` when it
/// registered (owner_security's check before it signs: CDXC:Security 2026-11-17 at
/// `check_server_id`).
pub(crate) fn gpui_other_remote_machine_has_server_id(
    remote_machine_id: &str,
    server_id: &str,
) -> bool {
    state().iter().any(|(machine_id, machine)| {
        machine_id != remote_machine_id && machine.server_id.as_deref() == Some(server_id)
    })
}

/// `remote_machine_id` and every other connected machine entry whose gxserver reported the same
/// server id (the same computer added twice, say over SSH and through Easy Connect), sorted, so
/// each entry picks the same one to show that computer's cards through (CDXC:Security 2026-11-17
/// in owner_security/ui.rs at `owner_security_show_card`). Just `remote_machine_id` until it
/// registered.
pub(crate) fn gpui_remote_machines_sharing_server_id(remote_machine_id: &str) -> Vec<String> {
    let registration = state();
    let Some(server_id) = registration
        .get(remote_machine_id)
        .and_then(|machine| machine.server_id.clone())
    else {
        return vec![remote_machine_id.to_string()];
    };
    let mut machines: Vec<String> = registration
        .iter()
        .filter(|(machine_id, machine)| {
            machine_id.as_str() == remote_machine_id
                || machine.server_id.as_deref() == Some(server_id.as_str())
        })
        .map(|(machine_id, _)| machine_id.clone())
        .collect();
    machines.sort();
    machines
}

/// The connected remote machine whose gxserver has `server_id`, the way gxserver names another
/// computer's session (`serverId:projectId:sessionId`).
pub(crate) fn gpui_remote_machine_for_server_id(server_id: &str) -> Option<String> {
    state()
        .iter()
        .find(|(_, machine)| machine.server_id.as_deref() == Some(server_id))
        .map(|(machine_id, _)| machine_id.clone())
}

/// The Agent access switch of a machine in Settings > Devices (on unless the
/// user turned it off).
pub(crate) fn gpui_remote_machine_agent_access(remote_machine_id: &str) -> bool {
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .and_then(|machines| {
            machines.iter().find(|machine| {
                gpui_remote_machine_id_from_value(machine).as_deref() == Some(remote_machine_id)
            })
        })
        .and_then(|machine| machine.get("agentAccess"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// A machine's Agent access switch differs between two saved settings.
pub(crate) fn gpui_remote_machine_agent_access_changed(
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
) -> bool {
    let switches = |settings: &serde_json::Map<String, Value>| {
        settings
            .get("remoteMachines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|machine| {
                Some((
                    gpui_remote_machine_id_from_value(machine)?,
                    machine
                        .get("agentAccess")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                ))
            })
            .collect::<HashMap<_, _>>()
    };
    switches(previous) != switches(next)
}

impl GhostexGpuiApp {
    /// Registers every connected machine with this computer's gxserver (and this computer with
    /// each machine), each at most once a minute unless `force`: a new connection, a changed Agent
    /// access switch and a way back that died register at once.
    pub(crate) fn renew_connected_computers(&mut self, force: bool, cx: &mut gpui::Context<Self>) {
        let now = Instant::now();
        let mut jobs = Vec::new();
        for (machine_id, connection) in self.remote_gxserver_connections.iter_mut() {
            if connection.this_computer {
                continue;
            }
            let agent_access = gpui_remote_machine_agent_access(machine_id);
            // A dead way back is dropped here and reopened below with new tokens; with Agent
            // access off the way back is closed at once.
            let mut reverse_changed = false;
            if connection
                .reverse_tunnel
                .as_mut()
                .is_some_and(|reverse| !agent_access || !reverse.is_alive())
            {
                if let Some(mut reverse) = connection.reverse_tunnel.take() {
                    reverse.terminate();
                }
                reverse_changed = true;
            }
            let mut registration = state();
            let machine = registration.entry(machine_id.clone()).or_default();
            // A connection not seen before is a (re)connect: its tokens are new either way.
            let new_connection = machine.holders.insert(connection.holder_id);
            if machine.in_flight && !force && !reverse_changed && !new_connection {
                continue;
            }
            if !renewal_due(machine, force || reverse_changed || new_connection, now) {
                continue;
            }
            machine.last_renewal = Some(now);
            machine.in_flight = true;
            let may_open_reverse = agent_access
                && connection.reverse_tunnel.is_none()
                && machine.reverse_retry_at.is_none_or(|at| at <= now);
            jobs.push(RegistrationJob {
                machine_id: machine_id.clone(),
                holder_id: connection.holder_id,
                name: gpui_remote_machine_name_from_settings(machine_id)
                    .unwrap_or_else(|| machine_id.clone()),
                agent_access,
                target: connection.request_target(),
                reverse: connection
                    .reverse_tunnel
                    .as_ref()
                    .map(|reverse| (reverse.remote_port, reverse.peer_port)),
                may_open_reverse,
                rotate: may_open_reverse || new_connection,
            });
        }
        if jobs.is_empty() {
            return;
        }
        #[cfg(not(ghostex_web))]
        self.retry_pair_removals_on_registration(cx);
        let pass_already_done = crate::app::owner_security::registration_pass_done();
        let batch_remaining = (!pass_already_done).then(|| Arc::new(AtomicUsize::new(jobs.len())));
        let batch_targets: Option<Arc<Vec<(String, GpuiRemoteGxserverRequestTarget)>>> =
            (!pass_already_done).then(|| {
                Arc::new(
                    jobs.iter()
                        .map(|job| (job.machine_id.clone(), job.target.clone()))
                        .collect(),
                )
            });
        for job in jobs {
            let machine_id = job.machine_id.clone();
            let cleanup_machine_id = machine_id.clone();
            let target = job.target.clone();
            let batch_remaining_thread = batch_remaining.clone();
            let batch_targets_thread = batch_targets.clone();
            let (tx, rx) = futures::channel::oneshot::channel();
            let spawn_ok = std::thread::Builder::new()
                .name("ghostex-remote-register".into())
                .spawn(move || {
                    let result = crate::app::owner_security::without_prompts(|| {
                        let outcome = register_machine(job);
                        let unlock_offer = if pass_already_done {
                            crate::app::owner_security::old_key_unlock_offer(&target)
                        } else {
                            None
                        };
                        let waiting_there = crate::app::owner_security::pending_requests(
                            &crate::app::owner_security::Transport::Remote(target),
                        );
                        (outcome, unlock_offer, waiting_there)
                    });
                    if let Some(machine) = state().get_mut(&machine_id) {
                        machine.in_flight = false;
                    }
                    let trigger_first_pass_offers = batch_remaining_thread
                        .as_ref()
                        .is_some_and(|rem| rem.fetch_sub(1, Ordering::AcqRel) == 1);
                    if trigger_first_pass_offers {
                        // A full pass: every connected machine's server id is known now, so the
                        // old owner key may be offered (never signed) for a locked computer
                        // (CDXC:Security 2026-11-17 at `owner_security::approve_with_shared_owner_key`).
                        crate::app::owner_security::note_registration_pass();
                    }
                    let _ = tx.send((
                        result,
                        if trigger_first_pass_offers {
                            batch_targets_thread
                        } else {
                            None
                        },
                    ));
                })
                .is_ok();
            if !spawn_ok {
                if let Some(machine) = state().get_mut(&cleanup_machine_id) {
                    machine.in_flight = false;
                }
                if batch_remaining
                    .as_ref()
                    .is_some_and(|rem| rem.fetch_sub(1, Ordering::AcqRel) == 1)
                {
                    crate::app::owner_security::note_registration_pass();
                }
                continue;
            }
            cx.spawn(async move |this, cx| {
                let Ok(((outcome, unlock_offer, waiting_there), first_pass_targets)) = rx.await
                else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    this.apply_connected_computer_outcome(outcome, unlock_offer, waiting_there, cx);
                    if let Some(targets) = first_pass_targets {
                        for (offer_machine_id, offer_target) in targets.iter() {
                            let offer_machine_id = offer_machine_id.clone();
                            let offer_target = offer_target.clone();
                            let (offer_tx, offer_rx) = futures::channel::oneshot::channel();
                            let ok = std::thread::Builder::new()
                                .name("ghostex-remote-unlock-offer".into())
                                .spawn(move || {
                                    let offer = crate::app::owner_security::without_prompts(|| {
                                        crate::app::owner_security::old_key_unlock_offer(
                                            &offer_target,
                                        )
                                    });
                                    let _ = offer_tx.send(offer);
                                })
                                .is_ok();
                            if ok {
                                cx.spawn(async move |this, cx| {
                                    if let Ok(Some(request)) = offer_rx.await {
                                        let _ = this.update(cx, |this, cx| {
                                            this.owner_security_show_unlock_card(
                                                offer_machine_id,
                                                request,
                                                cx,
                                            );
                                        });
                                    }
                                })
                                .detach();
                            }
                        }
                    }
                });
            })
            .detach();
        }
    }

    fn apply_connected_computer_outcome(
        &mut self,
        outcome: RegistrationOutcome,
        unlock_offer: Option<ghostex_gx_protocol::approval::ApprovalRequest>,
        waiting_there: Option<Vec<ghostex_gx_protocol::approval::ApprovalRequest>>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(request) = unlock_offer {
            self.owner_security_show_unlock_card(outcome.machine_id.clone(), request, cx);
        }
        if let Some(requests) = waiting_there {
            self.owner_security_show_missed_requests(outcome.machine_id.clone(), requests, cx);
        }
        for (machine, request) in &outcome.waiting {
            self.owner_security_show_waiting_request(machine.clone(), request, cx);
        }
        if let Some((name, server_id)) = &outcome.shared_server_id {
            let first = state().get_mut(&outcome.machine_id).is_some_and(|machine| {
                !std::mem::replace(&mut machine.shared_server_id_noted, true)
            });
            if first {
                self.dispatch_gpui_app_modal_toast(
                    "warning",
                    &format!("Agents can't reach {name}"),
                    &format!(
                        "{name} and this computer both use the Ghostex server id {server_id}, so their agents can't message each other. The connection itself works."
                    ),
                    cx,
                );
            }
        }
        if outcome.close_reverse {
            if let Some(connection) = self
                .remote_gxserver_connections
                .get_mut(outcome.machine_id.as_str())
            {
                if let Some(mut reverse) = connection.reverse_tunnel.take() {
                    reverse.terminate();
                }
            }
        }
        if outcome.reverse_failed {
            if let Some(machine) = state().get_mut(&outcome.machine_id) {
                machine.reverse_retry_at = Some(Instant::now() + REVERSE_TUNNEL_RETRY);
            }
        }
        let Some(mut reverse) = outcome.opened_reverse else {
            return;
        };
        // The connection it was opened for may have been replaced or closed meanwhile;
        // a way back that replaced an older one (this computer's gxserver restarted on
        // a new port) closes the old one.
        match self
            .remote_gxserver_connections
            .get_mut(outcome.machine_id.as_str())
            .filter(|connection| connection.holder_id == outcome.holder_id)
        {
            Some(connection) => {
                if let Some(mut old) = connection.reverse_tunnel.replace(reverse) {
                    old.terminate();
                }
            }
            None => reverse.terminate(),
        }
    }

    /// The connection identified by `holder_id` to a machine ended. The machine is forgotten (so
    /// this computer's agents stop reaching it, and its agents stop reaching this computer) only
    /// when no other window still connects to it; otherwise that window registers its own
    /// connection again on its next tick.
    pub(crate) fn unregister_connected_computer(
        &mut self,
        remote_machine_id: &str,
        holder_id: u64,
    ) {
        let Some(server_id) = release_connection(&mut state(), remote_machine_id, holder_id) else {
            return;
        };
        let removed = !gpui_settings_object_has_remote_machine_id(
            shared_settings::shared_sidebar_settings_snapshot().object(),
            remote_machine_id,
        ) && crate::app::owner_security::re_added::another_saved_with(
            &server_id,
            remote_machine_id,
        )
        .is_none();
        spawn_unregister_connected_computer(server_id, removed);
    }

    /// Drops a replaced connection's `holder_id` after its replacement has already been registered
    /// by `renew_connected_computers`, so stale holder ids never leak without briefly emptying the
    /// holder set or resetting `last_renewal`.
    pub(crate) fn release_replaced_connected_computer_holder(
        &mut self,
        remote_machine_id: &str,
        replaced_holder_id: u64,
    ) {
        let server_id = {
            let mut registration = state();
            let Some(machine) = registration.get_mut(remote_machine_id) else {
                return;
            };
            machine.holders.remove(&replaced_holder_id);
            if !machine.holders.is_empty() {
                return;
            }
            registration
                .remove(remote_machine_id)
                .and_then(|machine| machine.server_id)
        };
        if let Some(server_id) = server_id {
            spawn_unregister_connected_computer(server_id, false);
        }
    }
}

fn spawn_unregister_connected_computer(server_id: String, removed: bool) {
    let _ = std::thread::Builder::new()
        .name("ghostex-unregister-computer".into())
        .spawn(move || {
            let _ = gxserver_post_typed_operation(
                "/api/unregisterConnectedComputer",
                &json!({ "serverId": server_id, "removed": removed }),
                RPC_TIMEOUT,
            );
            let _ = gxserver_post_typed_operation(
                "/api/revokeComputerGrant",
                &json!({ "serverId": server_id }),
                RPC_TIMEOUT,
            );
        });
}

/// Whether a machine's registration is renewed this tick: always when `now_needed`, else once a
/// minute, each machine on its own clock (one window's renewal never stands in for another's).
fn renewal_due(machine: &MachineRegistration, now_needed: bool, now: Instant) -> bool {
    now_needed
        || machine
            .last_renewal
            .is_none_or(|at| now.saturating_duration_since(at) >= RENEW_EVERY)
}

/// Lets go of the connection identified by `holder_id`. Returns the server id to forget when it
/// was the machine's last connection in any window; otherwise the machine is renewed on the next
/// tick, so the window still connected registers its own tunnel again.
fn release_connection(
    registration: &mut HashMap<String, MachineRegistration>,
    machine_id: &str,
    holder_id: u64,
) -> Option<String> {
    let machine = registration.get_mut(machine_id)?;
    machine.holders.remove(&holder_id);
    if !machine.holders.is_empty() {
        machine.last_renewal = None;
        return None;
    }
    registration
        .remove(machine_id)
        .and_then(|machine| machine.server_id)
}

/// A grant minted by `issueComputerGrant`: the token, the minting gxserver's way-back port, and
/// who minted it.
struct Grant {
    token: String,
    peer_port: Option<u16>,
    server_id: String,
    name: String,
    /// What the minting computer runs (`macos`, `linux`, `windows`); `None` from an older one.
    platform: Option<String>,
}

fn grant_from(result: &Value) -> Option<Grant> {
    Some(Grant {
        token: result.get("peerToken")?.as_str()?.to_string(),
        peer_port: result
            .get("peerPort")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok()),
        server_id: result.get("serverId")?.as_str()?.to_string(),
        name: result
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Another computer")
            .to_string(),
        platform: result
            .get("platform")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

enum Grants {
    Issued(Grant, Grant),
    /// A side waits for the owner to let this pair connect.
    Waiting(Side),
    /// A side's owner denied it, or let it lapse: not asked again for now.
    Declined,
    /// The machine's own Agent access switch is off for this computer.
    DeniedThere,
    /// One side's gxserver predates connected computers.
    Unsupported,
}

/// The tokens each side gives the other, minted (or renewed) on this computer (as its own app,
/// `owner`, which lifts a deny this computer's switch set) and on the machine (as another
/// computer's app, which the machine refuses while its own switch is off).
fn issue_grants(
    job: &RegistrationJob,
    remote_server_id: &str,
    rotate: bool,
    outcome: &mut RegistrationOutcome,
) -> Grants {
    let local = match gated_post(
        job,
        Side::Local,
        "/api/issueComputerGrant",
        json!({ "serverId": remote_server_id, "name": job.name, "rotate": rotate, "owner": true, "ttlMs": REGISTRATION_TTL_MS }),
        outcome,
    ) {
        Gated::Answered(answer) => match answer.as_ref().and_then(grant_from) {
            Some(local) => local,
            None => return Grants::Unsupported,
        },
        Gated::Waiting => return Grants::Waiting(Side::Local),
        Gated::Declined => return Grants::Declined,
    };
    let remote = match gated_post(
        job,
        Side::Remote,
        "/api/issueComputerGrant",
        json!({ "serverId": local.server_id, "name": local.name, "rotate": rotate, "ttlMs": REGISTRATION_TTL_MS }),
        outcome,
    ) {
        Gated::Answered(Some(remote)) => remote,
        Gated::Answered(None) => return Grants::Unsupported,
        Gated::Waiting => return Grants::Waiting(Side::Remote),
        Gated::Declined => return Grants::Declined,
    };
    if remote.get("denied").and_then(Value::as_bool) == Some(true) {
        return Grants::DeniedThere;
    }
    match grant_from(&remote) {
        Some(remote) => Grants::Issued(local, remote),
        None => Grants::Unsupported,
    }
}

/// One machine's registration, run on the background executor. Never logs or returns a token.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// Each side mints its own token for the other (`issueComputerGrant`), limited to the agent allowlist, so this computer's gxserver never holds the machine's full token and its relay cannot reach the machine's settings or controls. The way back is opened only after the machine answered, so an older gxserver there gets no tunnel it cannot use; it is closed (and both tokens dropped) when Agent access goes off on either computer, and every new way back gets new tokens. Calls to this computer's own gxserver say `owner`: only they set or lift this computer's deny, so when two computers connect to each other, one app's renewals never undo the other's switch.
fn register_machine(job: RegistrationJob) -> RegistrationOutcome {
    let mut outcome = RegistrationOutcome {
        machine_id: job.machine_id.clone(),
        holder_id: job.holder_id,
        waiting: Vec::new(),
        opened_reverse: None,
        reverse_failed: false,
        close_reverse: false,
        shared_server_id: None,
    };
    let Some(remote_server_id) = remote_server_id(&job.target) else {
        return outcome;
    };
    /*
    CDXC:RemoteMachines 2026-11-09 WHY:
    The Windows PC's log had `/api/issueComputerGrant` answered 400 ("serverId must be another
    computer's server id") every minute for a quarter of an hour: a saved machine that is this
    computer itself, connected by an app that didn't know it, registered itself on every renewal,
    and a refused grant reads as "unsupported", which the next renewal tries again. The connect
    marks such a machine as this computer (connect.rs); this is the check where registering would
    happen, so a machine that names this computer's own server id never registers.

    CDXC:RemoteMachines 2026-11-14 WHY:
    The renewal skips a machine the connect found to be this computer, so a machine reaching this
    line with this computer's server id is another computer that shares it (ids are short, PR #616).
    Agents are routed by server id, so the pair cannot be registered and Agent access silently did
    nothing. The outcome carries it so the user is told once why.
    */
    if crate::app::helpers::gpui_local_gxserver_server_id().as_deref()
        == Some(remote_server_id.as_str())
    {
        if job.agent_access {
            outcome.shared_server_id = Some((job.name.clone(), remote_server_id));
        }
        return outcome;
    }
    if let Some(machine) = state().get_mut(&job.machine_id) {
        machine.server_id = Some(remote_server_id.clone());
    }
    // The id it first registered with, kept for good (CDXC:Security 2026-11-20 in
    // owner_security/re_added.rs).
    crate::app::owner_security::re_added::note_registered(
        &job.machine_id,
        &remote_server_id,
        &job.name,
    );
    if !job.agent_access {
        // Turning Agent access off and on asks again for a pair that was declined.
        if let Some(machine) = state().get_mut(&job.machine_id) {
            machine.waiting.clear();
            machine.declined.clear();
        }
        // Registered with access off so refusals on either side can name it; no tokens remain,
        // and the deny keeps the machine's own renewals from minting one here again.
        let _ = post_local(
            "/api/revokeComputerGrant",
            json!({ "serverId": remote_server_id, "deny": true, "ttlMs": REGISTRATION_TTL_MS }),
        );
        let _ = post_local(
            "/api/registerConnectedComputer",
            json!({ "serverId": remote_server_id, "name": job.name, "machineId": job.machine_id, "agentAccess": false, "owner": true, "ttlMs": REGISTRATION_TTL_MS }),
        );
        if let Some(local) = post_local("/api/listConnectedComputers", json!({})) {
            let local_server_id = local
                .get("serverId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let fallback = crate::host_name::local_computer_name();
            let local_name = local
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(fallback.as_str());
            let _ = post_remote(
                &job.target,
                "/api/revokeComputerGrant",
                json!({ "serverId": local_server_id }),
            );
            let _ = post_remote(
                &job.target,
                "/api/registerConnectedComputer",
                json!({ "serverId": local_server_id, "name": local_name, "direction": "inbound", "agentAccess": false, "ttlMs": REGISTRATION_TTL_MS }),
            );
        }
        return outcome;
    }
    let (mut local, mut remote) =
        match issue_grants(&job, &remote_server_id, job.rotate, &mut outcome) {
            Grants::Issued(local, remote) => (local, remote),
            // Nothing is torn down while the owner hasn't answered: the pair was never let in.
            Grants::Waiting(side) => {
                register_waiting(&job, &remote_server_id, side);
                return outcome;
            }
            Grants::Declined => return outcome,
            Grants::DeniedThere => {
                off_on_other_computer(&remote_server_id, &job.name, &job.machine_id);
                outcome.close_reverse = true;
                return outcome;
            }
            Grants::Unsupported => {
                // One side predates connected computers: agents can't use this machine, and nothing is
                // left registered that could suggest they can.
                let _ = post_local(
                    "/api/unregisterConnectedComputer",
                    json!({ "serverId": remote_server_id }),
                );
                let _ = post_local(
                    "/api/revokeComputerGrant",
                    json!({ "serverId": remote_server_id }),
                );
                return outcome;
            }
        };
    // The way back: kept while it lands on this gxserver's current way-back listener, else
    // (re)opened, with new tokens on both sides when it was not opened with them already.
    let mut reverse_port = job
        .reverse
        .filter(|(_, peer_port)| Some(*peer_port) == local.peer_port)
        .map(|(remote_port, _)| remote_port);
    if reverse_port.is_none() && (job.may_open_reverse || job.reverse.is_some()) {
        if !job.rotate {
            match issue_grants(&job, &remote_server_id, true, &mut outcome) {
                Grants::Issued(rotated_local, rotated_remote) => {
                    (local, remote) = (rotated_local, rotated_remote);
                }
                Grants::Waiting(side) => {
                    register_waiting(&job, &remote_server_id, side);
                    return outcome;
                }
                Grants::Declined => return outcome,
                Grants::DeniedThere => {
                    off_on_other_computer(&remote_server_id, &job.name, &job.machine_id);
                    outcome.close_reverse = true;
                    return outcome;
                }
                Grants::Unsupported => {}
            }
        }
        match local
            .peer_port
            .and_then(|peer_port| open_reverse_tunnel(&job.machine_id, &job.target, peer_port))
        {
            Some(reverse) => {
                reverse_port = Some(reverse.remote_port);
                outcome.opened_reverse = Some(reverse);
            }
            None => {
                // If an earlier way-back tunnel pointed at a previous local gxserver peer_port
                // (e.g. after a local gxserver restart), drop that stale ssh child even when
                // opening the replacement failed.
                if job.reverse.is_some() {
                    outcome.close_reverse = true;
                }
                outcome.reverse_failed = true;
            }
        }
    }
    /*
    CDXC:RemoteMachines 2026-12-11 WHY:
    User, on GBot Settings > Computer: the same Mac was "Macbook 16" in its own list and "Mohamad's MacBook Pro (2)" in the PC's. This computer registered the machine under the name saved when it was added in Settings > Devices, which goes stale when the machine is renamed, while the machine side already used this computer's live name. The machine's own gxserver says its name in the grant it just minted (`this_computer_name`, CDXC:RemoteMachines 2026-11-19 in server/src/remote_access/identity.rs), so agents and GBots here use that one name.
    */
    let _ = post_local(
        "/api/registerConnectedComputer",
        json!({
            "serverId": remote_server_id,
            "name": if remote.name.trim().is_empty() { job.name.as_str() } else { remote.name.as_str() },
            "platform": remote.platform,
            "baseUrl": format!("http://127.0.0.1:{}", job.target.local_port),
            "token": remote.token,
            "owner": true,
            "ttlMs": REGISTRATION_TTL_MS,
            // A message held for this machine while it was offline names it by this id when the
            // app had not learned its server id yet (server/src/connected_computers/held_sends.rs).
            "machineId": job.machine_id,
        }),
    );
    if let Some(reverse_port) = reverse_port {
        let _ = post_remote(
            &job.target,
            "/api/registerConnectedComputer",
            json!({
                "serverId": local.server_id,
                "name": local.name,
                "platform": local.platform,
                "baseUrl": format!("http://127.0.0.1:{reverse_port}"),
                "token": local.token,
                "direction": "inbound",
                "ttlMs": REGISTRATION_TTL_MS,
            }),
        );
    }
    outcome
}

/// The pair waits for the owner's approval on `side`: this computer's gxserver lists the machine
/// as waiting, with no address and no token, so agents here are told what to approve and where
/// instead of finding no such computer (CDXC:RemoteMachines 2026-11-10 in
/// server/src/connected_computers/registry.rs). "here" when a card in this app can answer it.
fn register_waiting(job: &RegistrationJob, remote_server_id: &str, side: Side) {
    use crate::app::owner_security::{Answerer, Transport, answerer};
    let here = match side {
        Side::Local => true,
        Side::Remote => matches!(
            answerer(&Transport::Remote(job.target.clone())),
            Answerer::ThisApp
        ),
    };
    let _ = post_local(
        "/api/registerConnectedComputer",
        json!({
            "serverId": remote_server_id,
            "name": job.name,
            "waitingOn": if here { "here" } else { "there" },
            "owner": true,
            "ttlMs": REGISTRATION_TTL_MS,
            "machineId": job.machine_id,
        }),
    );
}

/// The machine turned Agent access off for this computer, so the pair is off here too: drop the
/// token this computer gave it (with no deny of this computer's own) and register it off, naming
/// the machine's switch.
fn off_on_other_computer(remote_server_id: &str, name: &str, machine_id: &str) {
    let _ = post_local(
        "/api/revokeComputerGrant",
        json!({ "serverId": remote_server_id }),
    );
    let _ = post_local(
        "/api/registerConnectedComputer",
        json!({
            "serverId": remote_server_id,
            "name": name,
            "agentAccess": false,
            "owner": true,
            "offOnOtherComputer": true,
            "machineId": machine_id,
            "ttlMs": REGISTRATION_TTL_MS,
        }),
    );
}

fn open_reverse_tunnel(
    machine_id: &str,
    target: &GpuiRemoteGxserverRequestTarget,
    peer_port: u16,
) -> Option<GpuiRemoteReverseTunnel> {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    let config = gpui_remote_machine_config_from_settings(settings.object(), machine_id)?;
    gpui_open_remote_reverse_tunnel(&config, &target.execution_target, peer_port)
}

/// What a call that may need the owner's approval came to.
enum Gated {
    /// gxserver answered (`None`: refused, failed or unreachable, as [`post_local`] reads it).
    Answered(Option<Value>),
    /// The owner hasn't answered this side's request yet: nothing was called.
    Waiting,
    /// The owner declined this side's request, or let it lapse: nothing was called.
    Declined,
}

/*
CDXC:Security 2026-11-08 WHY:
User, on 11.1.0: "Man i see 1 million pin requests on my windows machine saying let the agents on x and x reach each other. Please don't do this! You spammed my machine with those, have like 50 open. What's solution?" This renewal runs every minute; letting a new pair connect needs the owner's signed approval on each side's gxserver, and every renewal used to call again, prompt again and, unanswered, ask again. Now a side's request is asked once and then waited on: while it is pending the renewal reads it and doesn't call that side, and its approval card shows (never the system prompt, `without_prompts`); once approved the call goes again with its id, which lets the pair in for 30 days; denied or lapsed, that side is not asked again until Agent access is turned off and on or the app restarts. gxserver keeps one such request per pair whoever asks (server/security_gates.rs), so an app restart, a reconnect or the other computer's own renewal reuse it too.
*/
/// `path` on `side`'s gxserver, for a call gxserver may answer with a request for the owner's
/// approval (see the CDXC note above).
fn gated_post(
    job: &RegistrationJob,
    side: Side,
    path: &str,
    params: Value,
    outcome: &mut RegistrationOutcome,
) -> Gated {
    use crate::app::owner_security::{self, RequestState, Transport};
    let transport = match side {
        Side::Local => Transport::Local,
        Side::Remote => Transport::Remote(job.target.clone()),
    };
    let card_machine = match side {
        Side::Local => None,
        Side::Remote => Some(job.machine_id.clone()),
    };
    let (waiting, declined) = {
        let registration = state();
        let machine = registration.get(&job.machine_id);
        (
            machine.and_then(|machine| machine.waiting.get(&side).cloned()),
            machine.is_some_and(|machine| machine.declined.contains(&side)),
        )
    };
    if declined {
        return Gated::Declined;
    }
    let forget = |declined: bool| {
        if let Some(machine) = state().get_mut(&job.machine_id) {
            machine.waiting.remove(&side);
            if declined {
                machine.declined.insert(side);
            }
        }
    };
    let mut params = params;
    if let Some(id) = waiting {
        match owner_security::request_state(&transport, &id) {
            RequestState::Pending(request) => {
                outcome.waiting.push((card_machine, request));
                return Gated::Waiting;
            }
            RequestState::Unknown => return Gated::Waiting,
            RequestState::Declined | RequestState::Lapsed => {
                forget(true);
                return Gated::Declined;
            }
            RequestState::Approved => {
                params = owner_security::with_approval_id(&params, &id).unwrap_or(params);
                forget(false);
            }
            RequestState::Gone => forget(false),
        }
    }
    let answer = match side {
        Side::Local => gxserver_post_typed_operation(path, &params, RPC_TIMEOUT).ok(),
        Side::Remote => {
            gpui_remote_gxserver_post_typed_operation(&job.target, path, &params, RPC_TIMEOUT).ok()
        }
    };
    let Some((status, body)) = answer else {
        return Gated::Answered(None);
    };
    if let Some(request) = owner_security::waiting_request_in(status, &body) {
        // Its card is this renewal's to show (`owner_security_show_waiting_request`).
        owner_security::plain::note_own_request(&request.id);
        if let Some(machine) = state().get_mut(&job.machine_id) {
            machine.waiting.insert(side, request.id.clone());
        }
        outcome.waiting.push((card_machine, request));
        return Gated::Waiting;
    }
    let denied = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|envelope| envelope.get("error")?.as_str().map(str::to_string))
        .is_some_and(|code| code == "approvalDenied");
    if denied {
        forget(true);
        return Gated::Declined;
    }
    Gated::Answered(result_of(status, &body))
}

fn post_local(path: &str, params: Value) -> Option<Value> {
    let (status, body) = gxserver_post_typed_operation(path, &params, RPC_TIMEOUT).ok()?;
    result_of(status, &body)
}

fn post_remote(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: Value,
) -> Option<Value> {
    let (status, body) =
        gpui_remote_gxserver_post_typed_operation(target, path, &params, RPC_TIMEOUT).ok()?;
    result_of(status, &body)
}

fn result_of(status: u16, body: &str) -> Option<Value> {
    if !(200..300).contains(&status) {
        return None;
    }
    serde_json::from_str::<Value>(body)
        .ok()?
        .get("result")
        .cloned()
}

/// The machine's server id, from its `/api/health/server` answer through the tunnel.
fn remote_server_id(target: &GpuiRemoteGxserverRequestTarget) -> Option<String> {
    let address = format!("127.0.0.1:{}", target.local_port);
    ghostex_paths::loopback_owner::check_host_port("127.0.0.1", target.local_port).ok()?;
    let mut stream = ghostex_paths::loopback_connect::connect(address.as_str()).ok()?;
    stream.set_read_timeout(Some(RPC_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(RPC_TIMEOUT)).ok()?;
    let request = format!(
        "GET /api/health/server HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAuthorization: Bearer {}\r\n{GPUI_GXSERVER_PROTOCOL_HEADER}: {GPUI_GXSERVER_PROTOCOL_VERSION}\r\n\r\n",
        target.token
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let (headers, body) = response.split_once("\r\n\r\n")?;
    let body = gxserver_http_response_body(headers, body).ok()?;
    serde_json::from_str::<Value>(&body)
        .ok()?
        .get("serverId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_is_forgotten_only_when_its_last_window_lets_go() {
        let mut registration = HashMap::new();
        let machine: &mut MachineRegistration =
            registration.entry("omarchy".to_string()).or_default();
        machine.server_id = Some("S4k".into());
        machine.holders.extend([50001, 50002]);
        machine.last_renewal = Some(Instant::now());
        assert_eq!(
            release_connection(&mut registration, "omarchy", 50001),
            None
        );
        let kept = &registration["omarchy"];
        assert!(kept.holders.contains(&50002));
        assert!(
            kept.last_renewal.is_none(),
            "the other window re-registers on its next tick"
        );
        assert_eq!(
            release_connection(&mut registration, "omarchy", 50002).as_deref(),
            Some("S4k")
        );
        assert!(registration.is_empty());
        assert_eq!(
            release_connection(&mut registration, "omarchy", 50002),
            None
        );
    }

    #[test]
    fn a_machine_and_its_gxserver_server_id_name_each_other() {
        state()
            .entry("remote-voice-test".to_string())
            .or_default()
            .server_id = Some("S9voice".into());
        assert_eq!(
            gpui_remote_machine_server_id("remote-voice-test").as_deref(),
            Some("S9voice")
        );
        assert_eq!(
            gpui_remote_machine_for_server_id("S9voice").as_deref(),
            Some("remote-voice-test")
        );
        assert_eq!(gpui_remote_machine_for_server_id("S9unknown"), None);
        state().remove("remote-voice-test");
    }

    #[test]
    fn each_machine_renews_on_its_own_clock() {
        let now = Instant::now();
        let fresh = MachineRegistration {
            last_renewal: Some(now),
            ..Default::default()
        };
        let stale = MachineRegistration {
            last_renewal: now.checked_sub(RENEW_EVERY + Duration::from_secs(1)),
            ..Default::default()
        };
        assert!(!renewal_due(&fresh, false, now));
        assert!(
            renewal_due(&fresh, true, now),
            "a new connection or a dead way back renews now"
        );
        assert!(renewal_due(&stale, false, now));
        assert!(renewal_due(&MachineRegistration::default(), false, now));
    }
}
