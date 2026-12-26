//! Session-only computer links. A link is never written to remoteMachines and never
//! gets an SSH connection, owner session or stream token. Each request goes through
//! the same local relay as ghostex sessions --computer, including its live access check.
use super::{gx_rpc_with_timeout, host::now_ms};
use crate::GpuiRemoteExecutionTarget;
use crate::app::remote_conn::connected_computers::gpui_remote_machine_for_server_id;
use crate::{GhostexGpuiApp, app::model::*};
use ghostex_gx_core::{ConnectionUpdate, Event, MachineId, protocol::PresentationSnapshot};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

const PREFIX: &str = "remote-link-";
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

pub(crate) fn server(id: &str) -> Option<&str> {
    id.strip_prefix(PREFIX).filter(|s| {
        (2..=64).contains(&s.len())
            && s.starts_with('S')
            && s[1..].bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

pub(crate) fn target(id: &str) -> Option<GpuiRemoteGxserverRequestTarget> {
    server(id)?;
    Some(GpuiRemoteGxserverRequestTarget {
        machine_id: id.into(),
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

fn links(answer: &Value, saved: &Value) -> BTreeMap<String, Link> {
    let mut rows: BTreeMap<_, _> = answer["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let sid = v["serverId"].as_str()?;
            let id = format!("{PREFIX}{sid}");
            server(&id)?;
            if gpui_remote_machine_for_server_id(sid).is_some() {
                return None;
            }
            Some((
                id,
                Link {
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
        let id = format!("{PREFIX}{sid}");
        if server(&id).is_none() || gpui_remote_machine_for_server_id(sid).is_some() {
            continue;
        }
        let row = rows.entry(id).or_insert_with(|| Link {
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
) -> BTreeMap<String, Link> {
    let mut rows = links(
        answer.unwrap_or(&Value::Null),
        saved.unwrap_or(&Value::Null),
    );
    for (id, old) in previous {
        if server(id)
            .and_then(gpui_remote_machine_for_server_id)
            .is_some()
        {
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
    // Never move draft text or bypass a mode switch on the saved machine.
    pub(crate) fn offer_link_access(&mut self, id: &str, cx: &mut gpui::Context<Self>) -> bool {
        let Some(sid) = server(id) else {
            return false;
        };
        if gpui_remote_machine_for_server_id(sid).is_some() {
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
            .map(|(id, row)| (id.as_str(), row.name.as_str(), row.allowed))
    }

    pub(crate) fn linked_computer_systems(&self) -> impl Iterator<Item = (String, &'static str)> {
        self.gx_store
            .remote
            .links
            .iter()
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

    fn refresh_links(&mut self, mut next: BTreeMap<String, Link>, cx: &mut gpui::Context<Self>) {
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
                    if !row.registered && old.registered {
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
        changed |= previous != next;
        self.gx_store.remote.links = next;
        if changed {
            self.gx_store_sync_remote_clients(true, cx);
            self.publish_session_chat_computers();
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
        let Some(remote) = target(&id) else {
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
            .filter(|_| {
                self.remote_machine_connect_states
                    .get(&id)
                    .is_some_and(|state| state == "connected")
            });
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
        if server(id).is_none() {
            return;
        }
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
        if read.is_some() {
            self.note_remote_contact(id, cx);
        }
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
        let state = if online { "connected" } else { "disconnected" };
        let was = self
            .remote_machine_connect_states
            .insert(id.into(), state.into());
        let transition = was.as_deref() != Some(state);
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
                server_id: server(id).unwrap_or_default().to_owned(),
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
            self.publish_session_chat_computers();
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
    #[test]
    fn failed_discovery_keeps_offline_rows_until_a_confirmed_removal() {
        let live = json!({"computers":[{"serverId":"S1","agentAccess":true}]});
        let rows = links(&live, &Value::Null);
        let unknown = discovered(None, None, &rows);
        assert!(!unknown["remote-link-S1"].registered);
        assert_eq!(discovered(None, None, &unknown).len(), 1);
        assert_eq!(discovered(None, Some(&Value::Null), &unknown).len(), 1);
        assert!(discovered(Some(&Value::Null), Some(&Value::Null), &unknown).is_empty());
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
        );
        assert_eq!(rows.len(), 2);
        assert!(!rows["remote-link-S1"].allowed);
        assert!(!rows["remote-link-S2"].registered);
        assert!(links(&Value::Null, &Value::Null).is_empty());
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
        );
        assert_eq!(rows.len(), 4);
        assert!(rows["remote-link-S1"].allowed);
        assert_eq!(rows.values().filter(|r| r.allowed).count(), 1);
        assert!(target("remote-link-S../api/x").is_none());
        assert!(target("local").is_none());
    }
}
