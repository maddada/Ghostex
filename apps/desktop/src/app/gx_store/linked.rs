//! Session-only computer links. A link is never written to remoteMachines and never
//! gets an SSH connection, owner session or stream token. Each request goes through
//! the same local relay as ghostex sessions --computer, including its live access check.
use super::{gx_rpc_with_timeout, host::now_ms};
use crate::GpuiRemoteExecutionTarget;
use crate::app::remote_conn::connected_computers::gpui_remote_machine_for_server_id;
use crate::{GhostexGpuiApp, app::model::*};
use ghostex_gx_core::{ConnectionUpdate, Event, MachineId, protocol::PresentationSnapshot};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::RwLock,
    time::Duration,
};

pub(super) const PREFIX: &str = "remote-link-";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Per-link exponential polling backoff (seconds) after consecutive unanswered snapshot reads.
const LINK_BACKOFF_SECS: &[u64] = &[3, 6, 12, 30, 60];

fn link_backoff_for_failures(consecutive_failures: u32) -> Duration {
    let index = consecutive_failures.saturating_sub(1) as usize;
    let secs = LINK_BACKOFF_SECS
        .get(index)
        .copied()
        .unwrap_or(*LINK_BACKOFF_SECS.last().unwrap_or(&60));
    Duration::from_secs(secs)
}

/// The saved computers reached over their link now, with their server ids: the saved connection is
/// down and the link answers.
///
/// CDXC:RemoteMachines 2026-12-28 DECISION:
/// User: "i see all sessions twice in sidebar for arch machine from mac16 pls fix / 1 of them disconnected". A computer that is saved in Settings > Devices and also linked is one computer: it keeps its saved id, so its drafts, open chats and place stay with it, and while its own connection is down its rows and chats go over the link. Its tab keeps the state of its own connection, so the sidebar still says why that one failed. A link used to be left out only while the saved connection was up, so a refused sign-in showed the computer a second time.
static OVER_LINK: RwLock<BTreeMap<String, &'static str>> = RwLock::new(BTreeMap::new());

fn over_link(id: &str) -> Option<&'static str> {
    OVER_LINK
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(id)
        .copied()
}

/// Whether this changed anything.
fn set_over_link(id: &str, sid: Option<&str>) -> bool {
    let mut over = OVER_LINK
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match sid {
        Some(sid) if over.get(id) == Some(&sid) => false,
        Some(sid) => {
            // `server` hands its answer out beyond the lock. Each computer's id is kept once.
            static IDS: RwLock<BTreeSet<&'static str>> = RwLock::new(BTreeSet::new());
            let mut ids = IDS.write().unwrap_or_else(|poisoned| poisoned.into_inner());
            let sid = match ids.get(sid) {
                Some(kept) => *kept,
                None => {
                    let kept: &'static str = Box::leak(sid.to_owned().into_boxed_str());
                    ids.insert(kept);
                    kept
                }
            };
            over.insert(id.to_owned(), sid);
            true
        }
        None => over.remove(id).is_some(),
    }
}

fn saved_ids_over_link() -> Vec<String> {
    OVER_LINK
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keys()
        .cloned()
        .collect()
}

/// The server id of a computer that is only linked, not saved.
pub(crate) fn link_only(id: &str) -> Option<&str> {
    id.strip_prefix(PREFIX).filter(|s| {
        (2..=64).contains(&s.len())
            && s.starts_with('S')
            && s[1..].bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// The server id of a computer reached over its link: one that is only linked, or a saved one
/// whose own connection is down.
pub(crate) fn server(id: &str) -> Option<&str> {
    link_only(id).or_else(|| over_link(id))
}

/// The saved computer with this server id that is reached over its link now.
pub(crate) fn saved_over_link(sid: &str) -> Option<String> {
    OVER_LINK
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find_map(|(id, over)| (*over == sid).then(|| id.clone()))
}

/// The id the sidebar shows this linked computer under: the saved computer's when it is saved,
/// and `None` while the saved connection is up.
fn shown_as(sid: &str) -> Option<String> {
    if gpui_remote_machine_for_server_id(sid).is_some() {
        return None;
    }
    let id = super::saved_machine_shown(sid).unwrap_or_else(|| format!("{PREFIX}{sid}"));
    Some(id)
}

pub(crate) fn target(id: &str) -> Option<GpuiRemoteGxserverRequestTarget> {
    let sid = server(id)?;
    Some(GpuiRemoteGxserverRequestTarget {
        // The link's own id, which names the computer also after a saved connection is back.
        machine_id: format!("{PREFIX}{sid}"),
        local_port: 0,
        token: String::new(),
        capabilities: Default::default(),
        code_server_component_platform: None,
        execution_target: GpuiRemoteExecutionTarget::PosixHost,
    })
}

/// What a linked computer answered when asked for its rows.
enum LinkRead {
    Rows(Box<PresentationSnapshot>),
    /// It is still on the revision this app shows.
    Unchanged,
}

#[derive(Clone, Default)]
pub(super) struct Link {
    sid: String,
    pub name: String,
    pub allowed: bool,
    platform: Option<&'static str>,
    direction: Option<&'static str>,
    registered: bool,
    revision: Option<i64>,
    last_snapshot: Option<std::time::Instant>,
    consecutive_failures: u32,
    next_poll_at: Option<std::time::Instant>,
    recovery_epoch: Option<u64>,
    was_focused: bool,
    probe_now: bool,
}

impl PartialEq for Link {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.allowed == other.allowed
            && self.platform == other.platform
            && self.registered == other.registered
            && self.revision == other.revision
            && self.last_snapshot == other.last_snapshot
    }
}

impl Eq for Link {}

impl Link {
    /// True only while this linked computer has active access, is currently registered, and is
    /// not in offline polling backoff.
    pub(super) fn is_healthy(&self) -> bool {
        self.allowed
            && self.registered
            && self.consecutive_failures == 0
            && self.next_poll_at.is_none()
    }
}

fn links(
    answer: &Value,
    saved: &Value,
    shown_as: &dyn Fn(&str) -> Option<String>,
) -> BTreeMap<String, Link> {
    let mut rows: BTreeMap<_, _> = answer["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let sid = v["serverId"].as_str()?;
            link_only(&format!("{PREFIX}{sid}"))?;
            Some((
                shown_as(sid)?,
                Link {
                    sid: sid.to_owned(),
                    name: v["name"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(sid)
                        .chars()
                        .take(80)
                        .collect(),
                    allowed: v["agentAccess"] == true && v["waitingForApproval"].is_null(),
                    platform: match v["platform"].as_str() {
                        Some("macos") => Some("macos"),
                        Some("linux") => Some("linux"),
                        Some("windows") => Some("windows"),
                        _ => None,
                    },
                    direction: match v["direction"].as_str() {
                        Some("outbound") => Some("outbound"),
                        Some("inbound") => Some("inbound"),
                        _ => None,
                    },
                    registered: true,
                    revision: None,
                    last_snapshot: None,
                    consecutive_failures: 0,
                    next_poll_at: None,
                    recovery_epoch: v["recoveryEpoch"].as_u64(),
                    was_focused: false,
                    probe_now: false,
                },
            ))
        })
        .collect();
    // An incoming-only grant says nothing about our right to contact that computer.
    // Only retain established outgoing links while their registration is absent.
    for v in saved["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["outgoing"] == true)
    {
        let Some(sid) = v["serverId"].as_str() else {
            continue;
        };
        if link_only(&format!("{PREFIX}{sid}")).is_none() {
            continue;
        }
        let Some(id) = shown_as(sid) else {
            continue;
        };
        let row = rows.entry(id).or_insert_with(|| Link {
            sid: sid.to_owned(),
            name: v["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(sid)
                .chars()
                .take(80)
                .collect(),
            allowed: true,
            ..Default::default()
        });
        row.allowed &= v["agentAccess"] == true;
    }
    rows
}

// A failed discovery call is not a removal. Keep only the rows whose
// source failed, offline until it answers. A successful empty list clears them.
fn discovered(
    answer: Option<&Value>,
    saved: Option<&Value>,
    previous: &BTreeMap<String, Link>,
    shown_as: &dyn Fn(&str) -> Option<String>,
) -> BTreeMap<String, Link> {
    let mut rows = links(
        answer.unwrap_or(&Value::Null),
        saved.unwrap_or(&Value::Null),
        shown_as,
    );
    for (id, old) in previous {
        // Its saved connection is back, or it was saved meanwhile and shows there.
        if shown_as(&old.sid).as_ref() != Some(id) {
            continue;
        }
        if answer.is_none() || (!old.registered && saved.is_none()) {
            rows.entry(id.clone()).or_insert_with(|| Link {
                registered: false,
                ..old.clone()
            });
        }
    }
    rows
}

impl GhostexGpuiApp {
    // A tab can outlive its link when a saved machine takes over. A draft
    // and the user's choice of chat or terminal belong to that exact tab.
    // Never move draft text while it is open (the next start does, linked_drafts.rs) or bypass a
    // mode switch on the saved machine.
    pub(crate) fn offer_link_access(&mut self, id: &str, cx: &mut gpui::Context<Self>) -> bool {
        let Some(sid) = server(id) else {
            return false;
        };
        if link_only(id).is_none() {
            let id = id.to_owned();
            self.dispatch_gpui_app_modal_toast(
                "info",
                "This needs its own connection",
                "Chats go over your other link to this computer. Terminals, files, notes and its screen need its own connection, which Ghostex is trying again now.",
                cx,
            );
            self.remote_reconnect_from_sidebar(&id, cx);
        } else if shown_as(sid).as_deref() != Some(id) {
            self.dispatch_gpui_app_modal_toast(
                "info",
                "Computer already connected",
                "Open the saved computer in the sidebar for full access. Your draft stays here.",
                cx,
            );
        } else {
            self.connect_for_full_access(cx);
        }
        true
    }

    pub(crate) fn connect_for_full_access(&mut self, cx: &mut gpui::Context<Self>) {
        self.open_app_modal_from_bridge(
            json!({"type":"open","modal":"remoteSetup","device":"computer"}),
            cx,
        );
    }

    pub(crate) fn linked_computers(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        self.gx_store
            .remote
            .links
            .iter()
            // A saved computer is listed as that one.
            .filter(|(id, _)| link_only(id).is_some())
            .map(|(id, row)| (id.as_str(), row.name.as_str(), row.allowed))
    }

    pub(crate) fn linked_computer_systems(&self) -> impl Iterator<Item = (String, &'static str)> {
        self.gx_store
            .remote
            .links
            .iter()
            .filter(|(id, _)| link_only(id).is_some())
            .filter_map(|(id, link)| link.platform.map(|platform| (id.clone(), platform)))
    }

    pub(super) fn watch_links(&self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let (answer, saved) = futures::join!(
                    gx_rpc_with_timeout(None, "/api/listConnectedComputers", json!({}), TIMEOUT),
                    gx_rpc_with_timeout(None, "/api/serverLinks", json!({"op":"list"}), TIMEOUT)
                );
                if this
                    .update(cx, |app, cx| {
                        let rows = discovered(
                            answer.as_ref().ok(),
                            saved.as_ref().ok(),
                            &app.gx_store.remote.links,
                            &shown_as,
                        );
                        app.refresh_links(rows, cx);
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        })
        .detach();
    }

    /// A saved computer whose own connection is up again is no longer reached over its link. Its
    /// rows stay: the connection's stream carries on with them.
    pub(super) fn leave_links_of_connected_computers(&mut self) {
        for id in self.remote_gxserver_connections.keys() {
            set_over_link(id, None);
            self.gx_store.remote.links.remove(id);
        }
    }

    /// The link of a saved computer stopped answering: it is as away as its own connection says.
    fn saved_computer_left_link(&mut self, id: &str) {
        set_over_link(id, None);
        if self.remote_gxserver_connections.contains_key(id) || !self.rows_live(id) {
            return;
        }
        let output = self.gx_store.core.handle(
            Event::Connection {
                machine: MachineId::Remote(id.to_owned()),
                update: ConnectionUpdate::Lost { error: None },
            },
            now_ms(),
        );
        self.gx_store.sidebar_list.note_changes(&output.changes);
    }

    /// Whether this window shows the computer's rows as live. Another window reads the same link
    /// at its own time, so the shared `OVER_LINK` can't say it for this one.
    fn rows_live(&self, id: &str) -> bool {
        self.gx_store
            .core
            .presentation()
            .machine(&MachineId::Remote(id.to_owned()))
            .is_some_and(|entry| entry.connection().phase == ghostex_gx_core::ConnectionPhase::Live)
    }

    fn link_shows_connected(&self, id: &str) -> bool {
        (over_link(id).is_some() && self.rows_live(id))
            || (link_only(id).is_some()
                && self
                    .remote_machine_connect_states
                    .get(id)
                    .is_some_and(|state| state == "connected"))
    }

    fn refresh_links(&mut self, mut next: BTreeMap<String, Link>, cx: &mut gpui::Context<Self>) {
        next.retain(|id, _| !self.remote_gxserver_connections.contains_key(id));
        let mut changed = false;
        let selected_machine = self.gx_store.sidebar_ui.selected_machine_id().to_string();
        let focused_machine = self
            .gx_store
            .core
            .focus()
            .focused_session
            .as_ref()
            .and_then(|session| session.machine.remote_id())
            .map(str::to_owned);
        for (id, row) in &mut next {
            row.was_focused =
                selected_machine == *id || focused_machine.as_deref() == Some(id.as_str());
        }
        let previous = std::mem::take(&mut self.gx_store.remote.links);
        for (id, old) in &previous {
            if let Some(row) = next.get_mut(id) {
                row.platform = row.platform.or(old.platform);
                if old.allowed && row.allowed {
                    row.revision = old.revision;
                    row.last_snapshot = old.last_snapshot;
                    if old.registered && row.registered && old.direction == row.direction {
                        let recovered = row.recovery_epoch.is_some()
                            && old.recovery_epoch != row.recovery_epoch;
                        let in_backoff = old.consecutive_failures > 0 || old.next_poll_at.is_some();
                        // Reset backoff immediately when the user focuses/selects this computer or
                        // when gxserver reports a peer recovery epoch advance.
                        if in_backoff && ((row.was_focused && !old.was_focused) || recovered) {
                            row.probe_now = true;
                        } else {
                            row.consecutive_failures = old.consecutive_failures;
                            row.next_poll_at = old.next_poll_at;
                            row.probe_now = old.probe_now;
                        }
                    }
                }
                if row.allowed {
                    if link_only(id).is_none() {
                        if !row.registered {
                            self.saved_computer_left_link(id);
                        }
                    } else if !row.registered && old.registered {
                        self.remote_machine_connect_states
                            .insert(id.clone(), "disconnected".into());
                        let output = self.gx_store.core.handle(
                            Event::Connection {
                                machine: MachineId::Remote(id.clone()),
                                update: ConnectionUpdate::Lost { error: None },
                            },
                            now_ms(),
                        );
                        self.gx_store.sidebar_list.note_changes(&output.changes);
                    }
                    continue;
                }
            }
            if link_only(id).is_none() {
                self.saved_computer_left_link(id);
                continue;
            }
            self.remote_machine_connect_states.remove(id);
            if old.revision.is_some() {
                let output = self.gx_store.core.handle(
                    Event::MachineUnloaded {
                        machine: MachineId::Remote(id.clone()),
                    },
                    now_ms(),
                );
                self.gx_store.sidebar_list.note_changes(&output.changes);
                self.gx_store.run_effects(output.effects);
                changed = true;
            }
        }
        // One whose link went away while no window was open.
        for id in saved_ids_over_link() {
            if !next
                .get(&id)
                .is_some_and(|row| row.allowed && row.registered)
            {
                self.saved_computer_left_link(&id);
            }
        }
        changed |= previous != next;
        self.gx_store.remote.links = next;
        if changed {
            self.gx_store_sync_remote_clients(true, cx);
            self.refresh_session_chat_runtime_endpoints(false, cx);
            self.gx_store_sidebar_state_changed(cx);
            self.gx_store_after_pump(true, cx);
            cx.notify();
        }
        let now = std::time::Instant::now();
        let to_poll: Vec<(String, bool)> = self
            .gx_store
            .remote
            .links
            .iter_mut()
            .filter_map(|(id, row)| {
                if !row.allowed || !row.registered {
                    return None;
                }
                if !row.probe_now && row.next_poll_at.is_some_and(|at| now < at) {
                    return None;
                }
                if !self.gx_store.remote.reading_links.insert(id.clone()) {
                    return None;
                }
                let probe = std::mem::take(&mut row.probe_now);
                Some((id.clone(), probe))
            })
            .collect();
        for (id, probe) in to_poll {
            self.spawn_link_poll(id, probe, cx);
        }
    }

    fn spawn_link_poll(&mut self, id: String, probe: bool, cx: &mut gpui::Context<Self>) {
        let Some(remote) = self
            .gx_store
            .remote
            .links
            .get(&id)
            .and_then(|row| target(&format!("{PREFIX}{}", row.sid)))
        else {
            self.gx_store.remote.reading_links.remove(&id);
            return;
        };
        let started_epoch = self
            .gx_store
            .remote
            .links
            .get(&id)
            .and_then(|row| row.recovery_epoch);
        // Only what changed since the rows shown here, and each project icon once: a computer with
        // many worktrees sent 7 MB of the same rows and pictures every three seconds. A Ghostex
        // from before these options answers with the whole list, which is read the same way.
        let mut params = json!({ "iconsByRef": true });
        if probe {
            params["probe"] = json!(true);
        }
        let shown = self
            .gx_store
            .remote
            .links
            .get(&id)
            .and_then(|row| row.revision)
            .filter(|_| self.link_shows_connected(&id));
        if let Some(revision) = shown {
            params["unlessRevision"] = json!(revision);
        }
        cx.spawn(async move |this, cx| {
            let read = gx_rpc_with_timeout(
                Some(remote),
                "/api/readPresentationSnapshot",
                params,
                TIMEOUT,
            )
            .await
            .ok()
            .and_then(|mut v| {
                if v["unchanged"] == true {
                    return Some(LinkRead::Unchanged);
                }
                serde_json::from_value::<PresentationSnapshot>(v["snapshot"].take())
                    .ok()
                    .map(|snapshot| LinkRead::Rows(Box::new(snapshot)))
            });
            let _ = this.update(cx, |app, cx| {
                app.gx_store.remote.reading_links.remove(&id);
                let recovered_in_flight = read.is_none()
                    && app.gx_store.remote.links.get(&id).is_some_and(|row| {
                        row.allowed
                            && row.registered
                            && (row.probe_now
                                || (row.recovery_epoch.is_some()
                                    && row.recovery_epoch != started_epoch))
                    });
                app.apply_link(&id, read, recovered_in_flight, cx);
                if recovered_in_flight {
                    if let Some(row) = app.gx_store.remote.links.get_mut(&id) {
                        row.probe_now = false;
                    }
                    if app.gx_store.remote.reading_links.insert(id.clone()) {
                        app.spawn_link_poll(id, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Resets offline polling backoff for `id` and probes it immediately when the user focuses or
    /// selects that linked computer.
    pub(crate) fn reset_link_backoff(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let should_poll = if let Some(row) = self.gx_store.remote.links.get_mut(id) {
            if row.allowed
                && row.registered
                && (row.consecutive_failures > 0 || row.next_poll_at.is_some())
            {
                row.consecutive_failures = 0;
                row.next_poll_at = None;
                if self.gx_store.remote.reading_links.insert(id.to_string()) {
                    row.probe_now = false;
                    true
                } else {
                    row.probe_now = true;
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if should_poll {
            self.spawn_link_poll(id.to_string(), true, cx);
        }
    }

    pub(crate) fn link_check_failed(
        &mut self,
        id: &str,
        started: std::time::Instant,
        cx: &mut gpui::Context<Self>,
    ) {
        if self
            .gx_store
            .remote
            .links
            .get(id)
            .and_then(|row| row.last_snapshot)
            .is_none_or(|at| at < started)
        {
            self.apply_link(id, None, false, cx);
        }
    }

    fn apply_link(
        &mut self,
        id: &str,
        read: Option<LinkRead>,
        recovered_in_flight: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // Its own connection came up while this was read, and knows better.
        if self.remote_gxserver_connections.contains_key(id) {
            return;
        }
        if read.is_some() {
            self.note_remote_contact(id, cx);
        }
        let was_live = self.rows_live(id);
        let Some(row) = self
            .gx_store
            .remote
            .links
            .get_mut(id)
            .filter(|r| r.allowed && r.registered)
        else {
            return;
        };
        let snapshot = match read {
            Some(LinkRead::Unchanged) => {
                // The rows shown are still right. One that went away while this was read stays
                // away until the next read, which asks for the whole list.
                row.last_snapshot = Some(std::time::Instant::now());
                row.consecutive_failures = 0;
                row.next_poll_at = None;
                row.probe_now = false;
                return;
            }
            Some(LinkRead::Rows(snapshot)) => Some(snapshot),
            None => None,
        };
        let online = snapshot.is_some();
        let transition = if link_only(id).is_some() {
            let state = if online { "connected" } else { "disconnected" };
            let was = self
                .remote_machine_connect_states
                .insert(id.into(), state.into());
            was.as_deref() != Some(state)
        } else {
            set_over_link(id, online.then_some(row.sid.as_str()));
            was_live != online
        };
        let machine = MachineId::Remote(id.into());
        let mut events = Vec::new();
        if let Some(snapshot) = snapshot {
            row.last_snapshot = Some(std::time::Instant::now());
            row.consecutive_failures = 0;
            row.next_poll_at = None;
            row.probe_now = false;
            if !transition && row.revision == Some(snapshot.revision) {
                return;
            }
            row.revision = Some(snapshot.revision);
            events.push(Event::SnapshotRead {
                machine: machine.clone(),
                server_id: row.sid.clone(),
                snapshot,
            });
        } else if recovered_in_flight {
            row.consecutive_failures = 0;
            row.next_poll_at = None;
        } else {
            let now = std::time::Instant::now();
            if row.next_poll_at.is_none_or(|at| now >= at) {
                row.consecutive_failures = row.consecutive_failures.saturating_add(1);
                row.next_poll_at = Some(now + link_backoff_for_failures(row.consecutive_failures));
            }
        }
        if transition {
            events.push(Event::Connection {
                machine,
                update: if online {
                    ConnectionUpdate::Live
                } else {
                    ConnectionUpdate::Lost { error: None }
                },
            });
        }
        if events.is_empty() {
            return;
        }
        let output = self.gx_store.core.handle_batch(events, now_ms());
        self.gx_store.sidebar_list.note_changes(&output.changes);
        self.gx_store.run_effects(output.effects);
        if transition {
            self.gx_store_sync_remote_clients(true, cx);
            self.refresh_session_chat_runtime_endpoints(false, cx);
            if online {
                self.gx_store_read_remote_sidebar_hud(id, cx);
            }
        }
        self.gx_store_after_pump(true, cx);
        self.gx_store_update_sidebar_list(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn not_saved(sid: &str) -> Option<String> {
        Some(format!("{PREFIX}{sid}"))
    }
    fn saved_down(sid: &str) -> Option<String> {
        if sid == "S1" {
            return Some("remote-saved".to_owned());
        }
        not_saved(sid)
    }

    #[test]
    fn a_saved_computer_with_a_link_is_one_computer() {
        let live = json!({"computers":[
            {"serverId":"S1","agentAccess":true,"name":"Arch"},
            {"serverId":"S2","agentAccess":true}
        ]});
        let outgoing = json!({"links":[{"serverId":"S1","outgoing":true,"agentAccess":true}]});
        // Its own connection is down: the link shows under the saved id, once.
        let rows = links(&live, &outgoing, &saved_down);
        assert_eq!(
            rows.keys().collect::<Vec<_>>(),
            ["remote-link-S2", "remote-saved"]
        );
        // Its own connection is up again: no link, also when the lists can't be read.
        let saved_up = |sid: &str| (sid != "S1").then(|| not_saved(sid)).flatten();
        assert!(!links(&live, &outgoing, &saved_up).contains_key("remote-saved"));
        assert!(!discovered(None, None, &rows, &saved_up).contains_key("remote-saved"));
        // A link shown on its own before the computer was saved moves there.
        let before = links(&live, &Value::Null, &not_saved);
        assert!(!discovered(None, None, &before, &saved_down).contains_key("remote-link-S1"));
    }

    #[test]
    fn a_saved_computer_is_reached_over_its_link_only_while_that_answers() {
        let id = "remote-over-link-test";
        assert!(server(id).is_none() && target(id).is_none());
        assert!(set_over_link(id, Some("S7")));
        assert!(!set_over_link(id, Some("S7")));
        assert_eq!(server(id), Some("S7"));
        assert_eq!(saved_over_link("S7").as_deref(), Some(id));
        assert!(link_only(id).is_none());
        let way = target(id).unwrap();
        assert_eq!(way.machine_id, "remote-link-S7");
        assert!(way.token.is_empty() && way.local_port == 0);
        assert!(set_over_link(id, None));
        assert!(server(id).is_none() && target(id).is_none());
    }

    #[test]
    fn failed_discovery_keeps_offline_rows_until_a_confirmed_removal() {
        let live = json!({"computers":[{"serverId":"S1","agentAccess":true}]});
        let rows = links(&live, &Value::Null, &not_saved);
        let unknown = discovered(None, None, &rows, &not_saved);
        assert!(!unknown["remote-link-S1"].registered);
        assert_eq!(discovered(None, None, &unknown, &not_saved).len(), 1);
        assert_eq!(
            discovered(None, Some(&Value::Null), &unknown, &not_saved).len(),
            1
        );
        assert!(
            discovered(Some(&Value::Null), Some(&Value::Null), &unknown, &not_saved).is_empty()
        );
    }

    #[test]
    fn offline_links_do_not_grant_access_or_duplicate_live_rows() {
        let rows = links(
            &json!({"computers":[{"serverId":"S1","agentAccess":true}]}),
            &json!({"links":[
                {"serverId":"S1","outgoing":true,"agentAccess":false},
                {"serverId":"S2","outgoing":true,"agentAccess":true},
                {"serverId":"S3","incoming":true,"outgoing":false}
            ]}),
            &not_saved,
        );
        assert_eq!(rows.len(), 2);
        assert!(!rows["remote-link-S1"].allowed);
        assert!(!rows["remote-link-S2"].registered);
        assert!(links(&Value::Null, &Value::Null, &not_saved).is_empty());
    }
    #[test]
    fn links_require_explicit_access_and_a_valid_identity() {
        let rows = links(
            &json!({"computers":[
                {"serverId":"S1","agentAccess":true,"name":"Mac"},
                {"serverId":"S2","agentAccess":false,"name":"Mac"},
                {"serverId":"S3","agentAccess":true,"waitingForApproval":"pending"},
                {"serverId":"S4"},{"serverId":"S5/relay","agentAccess":true}
            ]}),
            &Value::Null,
            &not_saved,
        );
        assert_eq!(rows.len(), 4);
        assert!(rows["remote-link-S1"].allowed);
        assert_eq!(rows.values().filter(|r| r.allowed).count(), 1);
        assert!(target("remote-link-S../api/x").is_none());
        assert!(target("local").is_none());
    }
}
