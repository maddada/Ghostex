//! One gxserver client per connected remote machine, feeding the same store.
//!
//! CDXC:RemoteMachines 2026-09-20 DECISION:
//! User (2026-09-19): one Rust state store owns projects, sessions, tabs, panes, focus and chat
//! state, and gxserver is the only thing the app syncs with. A remote machine is another gxserver,
//! so it is another client of the same shape feeding the same store, keyed by machine id, through
//! the same parse and reduce path as this computer's. What stays out of gx-core is everything that
//! is not the daemon's state: which machines are saved, whether the user enabled them, the SSH
//! tunnel, the connect ladder, the reconnect and the wire generation are all the host's, and the
//! core only ever learns "connecting", "live" or "lost" about them.
//!
//! The tunnel is already the app's: `remote_gxserver_connections` holds the loopback port and the
//! bearer token of every machine whose SSH connection is up, and every connect transition funnels
//! through `dispatch_gpui_remote_machine_status_with_message`. So a client starts on the connected
//! edge and stops when the machine leaves that state; nothing here opens a tunnel or speaks SSH.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use ghostex_gx_client::{ClientOutput, GxClient, GxClientConfig};
use ghostex_gx_core::{
    ConnectionPhase, ConnectionUpdate, Event, MACHINE_STATE_CONNECTED, MachineId, MachineTabInput,
};

use super::host::{GxStoreHost, now_ms};
use crate::GhostexGpuiApp;
use crate::app::helpers::{
    gpui_remote_machine_config_from_settings, gpui_remote_machine_id_from_value,
};

/// How long the machine list is reused. Building it stats the settings file and clones its map
/// under a global lock, and the publish path asks on every publish.
/// The setting that turns the dot under the computer you're on off (settings catalog
/// `general/sidebar.rs`).
const MARK_THIS_COMPUTER_SETTING: &str = "markComputerYouAreOn";

const TABS_MAX_AGE: Duration = Duration::from_secs(10);
/// Delay before a client whose thread ended on its own is replaced (the last entry repeats), the
/// same ladder the local client uses.
const CLIENT_RESTART_BACKOFF_MS: [u64; 5] = [1000, 5000, 15000, 30000, 60000];
/// A client that lived this long before its thread ended starts the backoff over.
const CLIENT_HEALTHY_LIFETIME: Duration = Duration::from_secs(60);
/// Coalescing window for sustained bursts of non-urgent remote presentation deltas. The first
/// update after a quiet period flushes immediately (0 ms latency); further non-urgent remote
/// deltas arriving within this window drain into `core` at once and flush once on a single
/// trailing timer across all remote computers.
const REMOTE_PUMP_COALESCE_WINDOW: Duration = Duration::from_millis(50);
/// `normalizeRemoteMachineSettings` slices a machine's name here.
const MACHINE_NAME_MAX_CHARS: usize = 80;

/// What happened since the app started. Memory only; the log lines are built from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteClientCounters {
    pub(crate) starts: u64,
    /// Clients stopped because their machine left the connected state.
    pub(crate) stops: u64,
    /// Machines whose rows were dropped because the user disabled or removed them.
    pub(crate) unloads: u64,
    pub(crate) thread_exits: u64,
    pub(crate) events: u64,
    pub(crate) reloads: u64,
    /// Times a stored machine tab the sidebar no longer offers was reset to this computer.
    pub(crate) tab_corrections: u64,
    /// Machines seeded from their last-seen copy, so an offline machine draws its rows faded.
    /// A run with a disabled or unreachable machine that has connected before and a zero here
    /// means the copy was not found or not read.
    pub(crate) last_seen_seeds: u64,
    /// Machines asked for a last-seen copy that had none stored, which is every machine that has
    /// never connected on this computer.
    pub(crate) last_seen_absent: u64,
    /// Machines whose stored copy was older than the catalog's `maxAgeMs`, so it was not used.
    /// The row is left where it is; the client-storage service owns removing it.
    pub(crate) last_seen_expired: u64,
    /// Reads that failed or whose payload the protocol could not parse. Not retried: the copy is
    /// a convenience and the machine connecting replaces it.
    pub(crate) last_seen_failures: u64,
}

/// One remote machine's client.
struct RemoteClient {
    client: Option<GxClient>,
    /// Shared with the client thread, which quotes it as `lastRevision` when it subscribes.
    held_revision: Arc<AtomicI64>,
    /// The loopback port and token the client was started for. A machine that reconnects through
    /// another port gets a new client.
    port: u16,
    token: String,
    /// The generation this client was started with. Minted by [`RemoteClients::next_generation`],
    /// which is monotonic for the life of the app so an id is never handed out twice.
    ///
    /// CDXC:RemoteMachines 2026-09-20 WHY:
    /// It was per client and started at 0 for every fresh entry, so a machine that disconnected
    /// (entry removed) and reconnected (entry re-inserted) handed generation 1 to a brand new
    /// client while the previous client's pump task was still holding generation 1. That task's
    /// "my thread ended" then matched the new entry and retired a live client, leaving the machine
    /// stale until the next reconcile. Monotonic here removes the class rather than the window.
    generation: u64,
    started_at: Option<Instant>,
    restart_attempt: u32,
    /// The earliest a replacement may start after the thread ended on its own. Without it the
    /// reconcile, which runs on the publish path, would start a new client within a second of
    /// every death and the backoff ladder would never be walked.
    restart_due_at: Option<Instant>,
}

/// Wake signal from any connected remote machine's `GxClient` thread into the single per-window
/// remote pump task.
enum RemoteWake {
    Output,
    ThreadEnded { machine_id: String, generation: u64 },
}

/// Lives inside each remote client's `wake` closure so thread exit reports `ThreadEnded` on drop,
/// even when the client died without producing a final output.
struct RemoteWakeGuard {
    tx: mpsc::UnboundedSender<RemoteWake>,
    machine_id: String,
    generation: u64,
}

impl Drop for RemoteWakeGuard {
    fn drop(&mut self) {
        let _ = self.tx.unbounded_send(RemoteWake::ThreadEnded {
            machine_id: std::mem::take(&mut self.machine_id),
            generation: self.generation,
        });
    }
}

/// Coalesces all queued remote wake messages without dropping any `ThreadEnded` signal.
fn drain_remote_wakes(
    wakes: &mut mpsc::UnboundedReceiver<RemoteWake>,
    ended: &mut Vec<(String, u64)>,
) {
    while let Ok(wake) = wakes.try_recv() {
        if let RemoteWake::ThreadEnded {
            machine_id,
            generation,
        } = wake
        {
            ended.push((machine_id, generation));
        }
    }
}

/// Accumulated remote pump changes waiting for one coalesced sidebar/HUD flush.
#[derive(Default)]
struct PendingRemoteFlush {
    sidebar_needed: bool,
    tab_lists_changed: bool,
    focus_changed: bool,
    urgent: bool,
    changed_machines: std::collections::BTreeSet<String>,
}

impl PendingRemoteFlush {
    fn is_empty(&self) -> bool {
        !self.sidebar_needed
            && !self.tab_lists_changed
            && !self.focus_changed
            && self.changed_machines.is_empty()
    }
}

/// What draining one remote client produced.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RemotePumpOutcome {
    pub(super) thread_ended: bool,
    pub(super) any_changed: bool,
    pub(super) sidebar_changed: bool,
    pub(super) tab_lists_changed: bool,
    pub(super) focus_changed: bool,
    pub(super) urgent: bool,
    pub(super) chat_extensions_changed: bool,
}

/// Every remote machine's client, and the machine tabs the sidebar draws.
#[derive(Default)]
pub(crate) struct RemoteClients {
    pub(super) links: BTreeMap<String, super::linked::Link>,
    // Two opens of the same row may disagree about keeping keyboard focus.
    pub(crate) linked_open_generation: u64,
    pub(super) reading_links: std::collections::BTreeSet<String>,
    clients: BTreeMap<String, RemoteClient>,
    /// Never reused, never reset: see [`RemoteClient::generation`].
    next_generation: u64,
    /// The machine tabs, this computer first, as the settings and the connect states describe
    /// them. The sidebar list reads this; nothing else builds it.
    tabs: Vec<MachineTabInput>,
    tabs_read_at: Option<Instant>,
    /// Each tab's computer mark (computer_icons.rs), empty with only this computer: the icon its
    /// tile and every session row it holds draw.
    pub(super) marks: std::collections::HashMap<String, super::computer_icons::ComputerMark>,
    /// The computers whose icon has been asked for since their client started (this computer's
    /// once a run).
    pub(super) icons_asked: std::collections::BTreeSet<String>,
    /// When every computer's icon was last asked for (computer_icons.rs).
    pub(super) icons_read_at: Option<std::time::Instant>,
    /// Machines whose last-seen copy has been asked for in this run, whatever the answer was. A
    /// second ask would open the database again per reconcile for a machine that has no stored
    /// copy, which is most of them, and the answer cannot change: only the machine connecting
    /// changes what is drawn, and then the seed is refused anyway.
    last_seen_asked: std::collections::BTreeSet<String>,
    pending_flush: PendingRemoteFlush,
    last_flush_at: Option<Instant>,
    flush_scheduled: bool,
    wake_sender: Option<mpsc::UnboundedSender<RemoteWake>>,
    pump_cursor: usize,
    pub(super) counters: RemoteClientCounters,
}

impl RemoteClients {
    /// Asks that machine's client for a full snapshot, on its live socket or with its next connect.
    /// A machine with no client (not connected) has nothing to ask.
    pub(crate) fn request_full_snapshot(&self, machine_id: &str) {
        if let Some(client) = self
            .clients
            .get(machine_id)
            .and_then(|remote| remote.client.as_ref())
        {
            client.request_resubscribe();
        }
    }

    /// The machine tabs. Empty until the first reconcile, which is the moment before the app has
    /// read its settings.
    pub(crate) fn tabs(&self) -> &[MachineTabInput] {
        &self.tabs
    }

    /// The computers this app is or was connected to in this run.
    pub(super) fn machine_ids(&self) -> impl Iterator<Item = &String> {
        self.clients.keys()
    }

    pub(super) fn client(&self, machine_id: &str) -> Option<&GxClient> {
        self.clients
            .get(machine_id)
            .and_then(|remote| remote.client.as_ref())
    }

    pub(super) fn held_revision(&self, machine_id: &str) -> Option<&Arc<AtomicI64>> {
        self.clients
            .get(machine_id)
            .map(|remote| &remote.held_revision)
    }

    /// Notes that `gx_store_update_sidebar_list` just consumed `sidebar_list.changes`, so a
    /// pending coalesced remote flush does not run a redundant sidebar rebuild.
    pub(super) fn note_sidebar_flushed(&mut self) {
        if self.pending_flush.sidebar_needed {
            self.pending_flush.sidebar_needed = false;
            self.last_flush_at = Some(Instant::now());
        }
    }

    fn next_generation(&mut self) -> u64 {
        self.next_generation += 1;
        self.next_generation
    }

    fn next_restart_delay(&mut self, machine_id: &str) -> Duration {
        let Some(remote) = self.clients.get_mut(machine_id) else {
            return Duration::from_millis(CLIENT_RESTART_BACKOFF_MS[0]);
        };
        if remote
            .started_at
            .take()
            .is_some_and(|at| at.elapsed() >= CLIENT_HEALTHY_LIFETIME)
        {
            remote.restart_attempt = 0;
        }
        let step = (remote.restart_attempt as usize).min(CLIENT_RESTART_BACKOFF_MS.len() - 1);
        remote.restart_attempt = remote.restart_attempt.saturating_add(1);
        let delay = Duration::from_millis(CLIENT_RESTART_BACKOFF_MS[step]);
        remote.restart_due_at = Some(Instant::now() + delay);
        delay
    }
}

impl GxStoreHost {
    /// Applies what one remote client delivered. Returns whether its thread is gone and what
    /// changed, so a wake that found nothing (or only unchanged snapshots / diagnostics) costs no
    /// sidebar or HUD rebuild.
    pub(super) fn pump_remote(&mut self, machine_id: &str) -> RemotePumpOutcome {
        let Some(client) = self.remote.client(machine_id) else {
            return RemotePumpOutcome::default();
        };
        let outputs = client.drain();
        let thread_ended = client.thread_ended();
        if outputs.is_empty() {
            return RemotePumpOutcome {
                thread_ended,
                ..RemotePumpOutcome::default()
            };
        }
        let machine = MachineId::Remote(machine_id.to_string());
        let mut events = Vec::with_capacity(outputs.len());
        for output in outputs {
            match output {
                ClientOutput::Event(event) => {
                    if let Event::Connection { update, .. } = &event {
                        self.diagnostics.connection(&machine, update);
                    }
                    events.push(event);
                }
                ClientOutput::Diagnostic(diagnostic) => {
                    self.counters.client_diagnostics += 1;
                    self.diagnostics.client_diagnostic(&diagnostic);
                }
                // Never produced: a remote machine's client does not register (see its config).
                ClientOutput::RendererCommand(_) => {}
            }
        }
        if events.is_empty() {
            return RemotePumpOutcome {
                thread_ended,
                ..RemotePumpOutcome::default()
            };
        }
        self.remote.counters.events += events.len() as u64;
        let output = self.core.handle_batch(events, now_ms());
        // The sidebar list derives from these, whichever machine they belong to: the selected tab
        // draws one machine's rows and every tab draws a badge counted over another's.
        // Neither `SidebarViewModel` nor `SidebarHud` reads `extension_panels` or
        // `chat_extensions`; strip them here so updates that only touch those skip rebuilding the
        // sidebar and HUD.
        let mut sidebar_changes = output.changes.clone();
        sidebar_changes.side_state.extension_panels = false;
        sidebar_changes.side_state.installed_extensions = false;
        sidebar_changes.side_state.chat_extensions = false;
        let sidebar_changed = !sidebar_changes.is_empty();
        if sidebar_changed {
            self.sidebar_list.note_changes(&sidebar_changes);
        }
        // The same filter the start path applies, and for the same reason: a LAST SEEN revision is
        // the previous run's and nothing may resume from it. A machine seeded from its stored copy
        // whose client then started can reach this before its first live snapshot, so without the
        // filter here the resume revision the start path deliberately left at zero would be set to
        // yesterday's number by the first pump that found nothing new.
        if let Some(loaded) = self
            .core
            .presentation()
            .loaded(&machine)
            .filter(|loaded| !loaded.last_seen && !loaded.from_read)
            && let Some(held) = self.remote.held_revision(machine_id)
        {
            held.store(loaded.revision, Ordering::Release);
        }
        if output.changes.machines_reloaded.contains(&machine) {
            self.remote.counters.reloads += 1;
            self.diagnostics.remote_machine_loaded(&self.core, &machine);
        }
        let any_changed = !output.changes.is_empty();
        let tab_lists_changed = output.changes.tab_lists_changed();
        let focus_changed = output.changes.focus_changed;
        let urgent = !output.changes.machines_reloaded.is_empty()
            || !output.changes.connection_changed.is_empty()
            || focus_changed
            || tab_lists_changed;
        let chat_extensions_changed = output.changes.side_state.chat_extensions;
        self.run_effects(output.effects);
        RemotePumpOutcome {
            thread_ended,
            any_changed,
            sidebar_changed,
            tab_lists_changed,
            focus_changed,
            urgent,
            chat_extensions_changed,
        }
    }

    /// Drops a machine's client and tells the core its stream is down, so the rows it holds stay on
    /// screen as stale instead of vanishing. `MachineUnloaded` is the other path, for a machine the
    /// user disabled or removed.
    fn retire_remote_client(&mut self, machine_id: &str, reason: &str) {
        let Some(remote) = self.remote.clients.get_mut(machine_id) else {
            return;
        };
        remote.client = None;
        // Cleared here and set again by `next_restart_delay` when a thread death is what retired
        // it. A machine that simply reconnected through another port must not sit out the ladder
        // of the client that died before it.
        remote.restart_due_at = None;
        let machine = MachineId::Remote(machine_id.to_string());
        let still_connected = self
            .core
            .presentation()
            .machine(&machine)
            .is_some_and(|entry| {
                matches!(
                    entry.connection().phase,
                    ConnectionPhase::Connecting | ConnectionPhase::Live
                )
            });
        if !still_connected {
            return;
        }
        let lost = ConnectionUpdate::Lost {
            error: Some(reason.to_string()),
        };
        self.diagnostics.connection(&machine, &lost);
        let output = self.core.handle(
            Event::Connection {
                machine,
                update: lost,
            },
            now_ms(),
        );
        self.sidebar_list.note_changes(&output.changes);
    }
}

impl GhostexGpuiApp {
    /// Brings the remote clients in line with the machines that are connected right now, and
    /// rebuilds the machine tabs the sidebar draws.
    ///
    /// `force` is for the connect funnel, which must act in the frame the state changed; the
    /// publish path asks with `false` and is answered from the cache most of the time.
    pub(crate) fn gx_store_sync_remote_clients(
        &mut self,
        force: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !force
            && self
                .gx_store
                .remote
                .tabs_read_at
                .is_some_and(|at| at.elapsed() < TABS_MAX_AGE)
        {
            return;
        }
        self.gx_store.remote.tabs_read_at = Some(Instant::now());
        self.leave_links_of_connected_computers();
        // One settings read per reconcile: the order is what the tabs are drawn in and the map is
        // what every membership test below asks. The revision says whether the file has been read
        // at all, which is what the machine-tab correction below is gated on.
        let (mut ordered, settings_revision) = enabled_remote_machines();
        ordered.extend(
            self.gx_store
                .remote
                .links
                .iter()
                // A saved computer has its own tab, also while it is reached over its link.
                .filter(|(id, _)| super::linked::link_only(id).is_some())
                .map(|(id, row)| (id.clone(), row.name.clone())),
        );
        let enabled: BTreeMap<&str, &str> = ordered
            .iter()
            .map(|(machine_id, label)| (machine_id.as_str(), label.as_str()))
            .collect();
        // A machine is fed while its tunnel is up and the connect funnel says connected: those two
        // are what make a loopback port and a token exist at all.
        // A box's hidden machine is fed while home gxserver says it is reachable and its address is
        // known (gx_store/cloud_boxes.rs); it has no tab and is never in the settings.
        self.gx_store_sync_cloud_box_links(cx);
        let mut connected: BTreeMap<String, (u16, String)> = enabled
            .keys()
            .filter(|machine_id| {
                self.remote_machine_connect_states
                    .get(**machine_id)
                    .map(String::as_str)
                    == Some(MACHINE_STATE_CONNECTED)
            })
            .filter_map(|machine_id| {
                let connection = self.remote_gxserver_connections.get(*machine_id)?;
                let target = connection.request_target();
                Some(((*machine_id).to_string(), (target.local_port, target.token)))
            })
            .collect();
        connected.extend(super::cloud_boxes::connected_cloud_box_targets());

        // Stop what is no longer connected, and forget a machine the user disabled or removed.
        let held: Vec<String> = self.gx_store.remote.clients.keys().cloned().collect();
        for machine_id in held {
            let wanted = connected.get(&machine_id);
            let same_target = wanted.is_some_and(|(port, token)| {
                self.gx_store
                    .remote
                    .clients
                    .get(&machine_id)
                    .is_some_and(|remote| remote.port == *port && remote.token == *token)
            });
            if same_target {
                continue;
            }
            if self.gx_store.remote.client(&machine_id).is_some() {
                self.gx_store.remote.counters.stops += 1;
            }
            self.gx_store
                .retire_remote_client(&machine_id, "the machine is no longer connected");
            match wanted {
                // Still connected, through a new tunnel: a fresh target is a fresh start.
                Some(_) => {
                    if let Some(remote) = self.gx_store.remote.clients.get_mut(&machine_id) {
                        remote.restart_attempt = 0;
                    }
                }
                None => {
                    self.gx_store.remote.clients.remove(&machine_id);
                    // Flush on disconnect and on disable (a disabled computer stays saved in
                    // Settings and keeps its last-seen copy); skip only for removed computers so
                    // we do not race with `remote_last_seen_prune.rs`.
                    if enabled.contains_key(machine_id.as_str())
                        || remote_machine_is_saved(&machine_id)
                    {
                        self.gx_store_flush_machine_last_seen(&machine_id, cx);
                    }
                }
            }
        }
        // A machine that left the settings, or that the user disabled, loses its rows and its tab.
        let forget: Vec<MachineId> = self
            .gx_store
            .core
            .presentation()
            .machines()
            .map(|(machine, _)| machine.clone())
            .filter(|machine| {
                machine.remote_id().is_some_and(|machine_id| {
                    !enabled.contains_key(machine_id)
                        && !super::cloud_boxes::cloud_box_machine_known(machine_id)
                })
            })
            .collect();
        let unloaded_any = !forget.is_empty();
        for machine in forget {
            self.gx_store.remote.counters.unloads += 1;
            if let Some(machine_id) = machine.remote_id() {
                self.gx_store.remote.clients.remove(machine_id);
            }
            let output = self
                .gx_store
                .core
                .handle(Event::MachineUnloaded { machine }, super::host::now_ms());
            self.gx_store.sidebar_list.note_changes(&output.changes);
        }
        if unloaded_any {
            self.gx_store_sync_armed_actions_clock(cx);
        }
        // A machine this run has not streamed to draws its LAST SEEN rows, faded, instead of an
        // empty tab (the user decision on `seed_last_seen`). Asked once per machine per run, and
        // only for one the store holds nothing for: a machine whose client is running holds
        // something newer than any stored copy.
        for machine_id in enabled.keys() {
            if connected.contains_key(*machine_id) || super::linked::server(machine_id).is_some() {
                continue;
            }
            self.gx_store_seed_last_seen_machine(machine_id, cx);
        }
        let mut came = false;
        for (machine_id, (port, token)) in &connected {
            let running = self
                .gx_store
                .remote
                .clients
                .get(machine_id)
                .is_some_and(|remote| {
                    remote.client.is_some() && remote.port == *port && remote.token == *token
                });
            let waiting = self
                .gx_store
                .remote
                .clients
                .get(machine_id)
                .and_then(|remote| remote.restart_due_at)
                .is_some_and(|due| Instant::now() < due);
            if running || waiting {
                continue;
            }
            self.start_gx_store_remote_client(machine_id, *port, token, cx);
            came = true;
        }
        if came {
            self.finish_coordinator_moves(cx);
        }

        let tabs = self.remote_machine_tabs(&ordered);
        // The computer you're on wears its dot while another computer in the sidebar is connected
        // (one that is offline or can't be reached doesn't count) and Mark the computer you're on
        // is on (native_sidebar/computer_mark.rs `with_here_dot`).
        let mark = tabs
            .iter()
            .any(|tab| !tab.is_local() && !tab.this_computer && tab.is_connected())
            && crate::shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .get(MARK_THIS_COMPUTER_SETTING)
                .and_then(serde_json::Value::as_bool)
                == Some(true);
        if crate::app::gx_chat::session_directory::mark_this_computer() != mark {
            crate::app::gx_chat::session_directory::set_mark_this_computer(mark);
            cx.notify();
        }
        let moved = self.gx_store.remote.tabs != tabs;
        let marks = self.gx_store_computer_marks(&tabs);
        if self.gx_store.remote.marks != marks {
            // A session pill for a session on another computer ends with that computer's icon.
            crate::app::gx_chat::session_directory::set_computer_icons(
                marks
                    .iter()
                    .map(|(machine, mark)| (machine.clone(), (mark.icon, mark.name.clone())))
                    .collect(),
            );
            self.gx_store.remote.marks = marks;
            cx.notify();
        }
        self.gx_store.remote.tabs = tabs;
        self.gx_store_ask_computer_icons(cx);
        self.gx_store_correct_selected_machine_tab(settings_revision, cx);
        if moved {
            self.gx_store_sidebar_state_changed(cx);
        }
    }

    /// Draws a machine that has not connected in this run from its last-seen copy.
    ///
    /// CDXC:RemoteMachines 2026-09-21 WHY:
    /// The read is booked on the background executor and never run here, because this function is
    /// on the reconcile path and opening SQLite on the main thread once per pump is the defect the
    /// workspace-groups restore had to be fixed for. It is asked once per machine per run; a
    /// machine the store already holds rows for is refused inside `seed_last_seen`, so a reply that
    /// lands after the machine connected cannot replace live rows with yesterday's.
    fn gx_store_seed_last_seen_machine(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) {
        if !self
            .gx_store
            .remote
            .last_seen_asked
            .insert(machine_id.to_string())
        {
            return;
        }
        let machine = MachineId::Remote(machine_id.to_string());
        if self.gx_store.core.presentation().loaded(&machine).is_some() {
            return;
        }
        let machine_id = machine_id.to_string();
        // Read here rather than on the background thread: the clock is the host's, the way it is
        // for every other value the store is fed.
        let now_ms = super::host::now_ms() as i64;
        // CDXC:Startup 2026-11-16 WHY:
        // The launch's first reconcile runs inside the window's construction, before the first
        // frame (gx_store/local_last_seen.rs). Read there on this thread, once per machine, the
        // copy is on the first frame instead of popping in a few frames later; every later ask
        // stays on the background executor as above.
        if self.gx_store.seed_remote_synchronously {
            let stored = super::remote_last_seen::read_last_seen_raw(&machine_id, now_ms);
            self.gx_store_apply_last_seen_machine(&machine_id, stored, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let stored = cx
                .background_executor()
                .spawn({
                    let machine_id = machine_id.clone();
                    async move { super::remote_last_seen::read_last_seen_raw(&machine_id, now_ms) }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_apply_last_seen_machine(&machine_id, stored, cx);
            });
        })
        .detach();
    }

    /// What the booked read came back with.
    fn gx_store_apply_last_seen_machine(
        &mut self,
        machine_id: &str,
        stored: Result<super::records_storage::RecordRead, &'static str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let raw = match stored {
            Err(code) => {
                self.gx_store.remote.counters.last_seen_failures += 1;
                self.gx_store.diagnostics.remote_last_seen_failed(code);
                return;
            }
            Ok(super::records_storage::RecordRead::Missing) => {
                self.gx_store.remote.counters.last_seen_absent += 1;
                return;
            }
            Ok(super::records_storage::RecordRead::Expired) => {
                self.gx_store.remote.counters.last_seen_expired += 1;
                return;
            }
            Ok(super::records_storage::RecordRead::Payload(raw)) => raw,
        };
        // The stored value is a `GxserverPresentationSnapshot`, the same shape the stream and
        // `/api/readPresentationSnapshot` deliver, which is why nothing here needs a codec of its
        // own. A payload this parser refuses is counted, not retried: the machine connecting
        // replaces it.
        let Ok(snapshot) =
            serde_json::from_str::<ghostex_gx_core::protocol::PresentationSnapshot>(&raw)
        else {
            self.gx_store.remote.counters.last_seen_failures += 1;
            self.gx_store.diagnostics.remote_last_seen_failed("parse");
            return;
        };
        self.gx_store_note_seeded_last_seen(machine_id, &raw);
        let machine = MachineId::Remote(machine_id.to_string());
        let bytes = raw.len();
        let output = self
            .gx_store
            .core
            .seed_last_seen_presentation(&machine, snapshot);
        if output.changes.is_empty() {
            return;
        }
        self.gx_store.remote.counters.last_seen_seeds += 1;
        self.gx_store.sidebar_list.note_changes(&output.changes);
        self.gx_store
            .diagnostics
            .remote_last_seen_seeded(bytes, self.gx_store.remote.counters);
        self.gx_store.run_effects(output.effects);
        self.gx_store_sidebar_state_changed(cx);
    }

    /// Falls back to this computer when the selected machine tab is not one the sidebar offers,
    /// which is what `createNativeSidebarSnapshot` does with its own copy.
    ///
    /// CDXC:RemoteMachines 2026-09-20 WHY:
    /// Two properties, and the first cut of this had neither. It runs on EVERY reconcile, not only
    /// when the tab list moved: the sidebar's own state is restored asynchronously, so at the one
    /// forced reconcile of a launch the selection is still the default and the check passes over a
    /// stored remote tab that lands a moment later, after which the tab list never moves again. And
    /// it is gated on the settings having actually been READ, not on the list being non-empty: an
    /// unreadable settings file offers no machines, and resetting the tab on that would persist the
    /// loss of a stored remote selection. This is what the deleted `hud.settings` guard was doing.
    fn gx_store_correct_selected_machine_tab(
        &mut self,
        settings_revision: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let selected = self.gx_store.sidebar_ui.selected_machine_id();
        if settings_revision == 0
            || selected == ghostex_gx_core::LOCAL_MACHINE_ID
            || !self.gx_store.sidebar_ui.restored()
            || self
                .gx_store
                .remote
                .tabs
                .iter()
                .any(|machine| machine.machine_id == selected)
        {
            return;
        }
        self.gx_store.remote.counters.tab_corrections += 1;
        self.gx_store_apply_sidebar_ui_intent(
            ghostex_gx_core::SidebarUiIntent::SelectMachine {
                machine_id: ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
            },
            cx,
        );
    }

    /// The machine tabs this window draws: [`Self::remote_machine_tabs`] less the remote machines
    /// placed in another workspace on this computer (gx-core `window_machine_tabs`).
    pub(super) fn gx_store_window_machine_tabs(
        &self,
        inputs: &ghostex_gx_core::SidebarInputs,
    ) -> Vec<MachineTabInput> {
        ghostex_gx_core::window_machine_tabs(
            self.gx_store.core.presentation(),
            inputs.host.window_workspace_id.as_deref(),
            self.gx_store.remote.tabs(),
        )
    }

    /// A remote machine's tab that this window no longer draws because it is in another workspace
    /// (the window switched, or the machine was moved) hands the list back to this computer, as a
    /// tab that went away does (`gx_store_correct_selected_machine_tab`).
    pub(super) fn gx_store_leave_machine_outside_window_workspace(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let selected = self.gx_store.sidebar_ui.selected_machine_id();
        // The one-list sidebar shows every machine from this computer's list (gx-core
        // `sidebar_view/merged.rs`), so a remote tab left selected from Separate by machine goes.
        let merged = self.gx_store.sidebar_list.last_inputs.host.merge_machines;
        if selected == ghostex_gx_core::LOCAL_MACHINE_ID
            || !self.gx_store.sidebar_ui.restored()
            || (!merged
                && (!self
                    .gx_store
                    .remote
                    .tabs
                    .iter()
                    .any(|machine| machine.machine_id == selected)
                    || self
                        .gx_store
                        .sidebar_list
                        .last_inputs
                        .host
                        .machines
                        .iter()
                        .any(|machine| machine.machine_id == selected)))
        {
            return;
        }
        self.gx_store_apply_sidebar_ui_intent(
            ghostex_gx_core::SidebarUiIntent::SelectMachine {
                machine_id: ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
            },
            cx,
        );
    }

    /// The machine tabs: this computer, then every machine the user has enabled, in settings order.
    fn remote_machine_tabs(&self, ordered: &[(String, String)]) -> Vec<MachineTabInput> {
        let short_names = super::machine_short_names::machine_short_names_by_id();
        let short_name =
            |machine_id: &str| short_names.get(machine_id).cloned().unwrap_or_default();
        // This computer goes by its own name like every other (CDXC:RemoteMachines 2026-11-19 in
        // packages/gx-chat-core/src/extras/where_pill.rs: never "This computer" or "Local").
        let mut tabs = vec![MachineTabInput {
            machine_id: ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
            label: super::machine_short_names::local_computer_name(),
            short_name: short_name(ghostex_gx_core::LOCAL_MACHINE_ID),
            picked_short_name: super::computer_icons::computer_picked_short_name(
                ghostex_gx_core::LOCAL_MACHINE_ID,
            ),
            state: MACHINE_STATE_CONNECTED.to_string(),
            message: None,
            fed: true,
            this_computer: false,
        }];
        for (machine_id, label) in ordered {
            tabs.push(MachineTabInput {
                machine_id: machine_id.clone(),
                label: label.clone(),
                short_name: short_name(machine_id),
                picked_short_name: super::computer_icons::computer_picked_short_name(machine_id),
                state: self
                    .remote_machine_connect_states
                    .get(machine_id.as_str())
                    .cloned()
                    .unwrap_or_else(|| "disconnected".to_string()),
                // The sanitized failure summary of the newest connect transition, which the tab's
                // header draws. This app's own since M4d part 2 step 3; it used to be carried out
                // of the old projection's publish.
                message: self
                    .remote_machine_status_messages
                    .get(machine_id.as_str())
                    .cloned(),
                // "The store can draw this machine's list", which is what `supported` gates the
                // renderer on. Three machines qualify: one the host has a client for, running or
                // waiting out a backoff; one whose rows are still held after its stream dropped;
                // and, since the seed, one that has not connected in this run at all but whose
                // LAST SEEN copy was read back (`seed_last_seen`), which is the case that used to
                // fall through to the old projection's copy of the same rows. What is left saying
                // no is a machine with no client and nothing stored, whose tab draws nothing.
                fed: self
                    .gx_store
                    .remote
                    .clients
                    .contains_key(machine_id.as_str())
                    || self
                        .gx_store
                        .core
                        .presentation()
                        .loaded(&MachineId::Remote(machine_id.clone()))
                        .is_some(),
                this_computer: self
                    .remote_gxserver_connections
                    .get(machine_id.as_str())
                    .is_some_and(|connection| connection.this_computer),
            });
        }
        tell_apart_same_names(&mut tabs);
        tabs
    }

    /// Starts the single coalesced wake loop shared by all connected remote clients in this
    /// window so N remote computers never queue N back-to-back pump tasks in one event-loop turn.
    fn ensure_gx_store_remote_wake_task(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> mpsc::UnboundedSender<RemoteWake> {
        if let Some(sender) = &self.gx_store.remote.wake_sender {
            return sender.clone();
        }
        let (sender, mut wakes) = mpsc::unbounded::<RemoteWake>();
        self.gx_store.remote.wake_sender = Some(sender.clone());
        cx.spawn(async move |this, cx| {
            let mut pending_ended: Vec<(String, u64)> = Vec::new();
            let mut more_work = false;
            loop {
                if !more_work && pending_ended.is_empty() {
                    let Some(first) = wakes.next().await else {
                        return;
                    };
                    if let RemoteWake::ThreadEnded {
                        machine_id,
                        generation,
                    } = first
                    {
                        pending_ended.push((machine_id, generation));
                    }
                }
                if pending_ended.is_empty() {
                    super::drag_rest::drag_rests(&this, super::drag_rest::LONGEST, cx).await;
                }
                super::pump_yield::wait_for_turn(cx).await;
                drain_remote_wakes(&mut wakes, &mut pending_ended);
                let ended = std::mem::take(&mut pending_ended);
                let started = Instant::now();
                let next = this.update(cx, |this, cx| {
                    let more = this.gx_store_pump_all_remote_budgeted(
                        Some(super::pump_yield::PUMP_TURN_BUDGET),
                        cx,
                    );
                    for (machine_id, generation) in ended {
                        this.gx_store_remote_thread_ended(&machine_id, generation, cx);
                    }
                    more
                });
                super::pump_yield::finish_turn(started.elapsed(), cx);
                match next {
                    Ok(more) => more_work = more,
                    Err(_) => return,
                }
            }
        })
        .detach();
        sender
    }

    /// The one start path for a remote machine's client.
    fn start_gx_store_remote_client(
        &mut self,
        machine_id: &str,
        port: u16,
        token: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        // Its icon may have been picked from another device while it was away.
        self.gx_store.remote.icons_asked.remove(machine_id);
        super::computer_icons::forget_computer_icon_read_failures(machine_id);
        self.gx_store
            .remote
            .clients
            .entry(machine_id.to_string())
            .or_insert_with(|| RemoteClient {
                client: None,
                held_revision: Arc::new(AtomicI64::new(0)),
                port,
                token: token.to_string(),
                generation: 0,
                started_at: None,
                restart_attempt: 0,
                restart_due_at: None,
            });
        let generation = self.gx_store.remote.next_generation();
        let entry = self
            .gx_store
            .remote
            .clients
            .get_mut(machine_id)
            .expect("inserted above");
        // Dropping the client stops its thread; its wake guard reports ThreadEnded for the old
        // generation, which `gx_store_remote_thread_ended` ignores once replaced.
        entry.client = None;
        entry.port = port;
        entry.token = token.to_string();
        entry.restart_due_at = None;
        entry.generation = generation;
        // The revision the store holds for this machine, so a restart resumes rather than asking
        // for a whole snapshot it already has.
        //
        // CDXC:RemoteMachines 2026-09-21 WHY:
        // Zero for rows seeded from the LAST SEEN copy, which forces a full snapshot. That
        // revision came from the previous run, the daemon over there may have restarted and reset
        // its counter, and a daemon that answers `presentationSnapshotCurrent` to a number it
        // happens to be at would leave the user looking at yesterday's faded rows while the
        // machine is connected. The store refuses that confirmation too (`last_seen` in
        // `presentation_store/apply.rs`), so this is the first of two locks on the same door
        // rather than the only one.
        let held_revision = entry.held_revision.clone();
        held_revision.store(
            self.gx_store
                .core
                .presentation()
                .loaded(&MachineId::Remote(machine_id.to_string()))
                .filter(|loaded| !loaded.last_seen && !loaded.from_read)
                .map_or(0, |loaded| loaded.revision),
            Ordering::Release,
        );
        let wake_tx = self.ensure_gx_store_remote_wake_task(cx);
        let wake_guard = RemoteWakeGuard {
            tx: wake_tx,
            machine_id: machine_id.to_string(),
            generation,
        };
        let client = GxClient::start(
            GxClientConfig {
                machine: MachineId::Remote(machine_id.to_string()),
                base_url: format!("http://127.0.0.1:{port}"),
                auth_token: token.to_string(),
                client_id: format!("ghostex-gpui-store:{machine_id}"),
                held_revision,
                forward_chat_frames: false,
                // The renderer-command target is this computer's own store socket only.
                renderer_commands: false,
            },
            move || {
                let _ = wake_guard.tx.unbounded_send(RemoteWake::Output);
            },
        );
        match client {
            Ok(client) => {
                let entry = self
                    .gx_store
                    .remote
                    .clients
                    .get_mut(machine_id)
                    .expect("inserted above");
                entry.client = Some(client);
                entry.started_at = Some(Instant::now());
                self.gx_store.remote.counters.starts += 1;
            }
            Err(error) => {
                self.gx_store.diagnostics.client_start_failed(&error);
                let delay = self.gx_store.remote.next_restart_delay(machine_id);
                self.schedule_gx_store_remote_restart(
                    machine_id.to_string(),
                    generation,
                    delay,
                    cx,
                );
            }
        }
    }

    /// Drains all active remote clients synchronously (used before a drag drop so order is exact).
    pub(super) fn gx_store_pump_all_remote(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store_pump_all_remote_budgeted(None, cx);
    }

    /// Drains active remote clients before running a single coalesced sidebar and HUD flush. When
    /// `budget` is set and a pass exceeds it with more remote machines still unchecked (or after a
    /// heavy urgent snapshot), pauses and returns `true` so the wake loop yields for a window draw
    /// before continuing in round-robin order.
    fn gx_store_pump_all_remote_budgeted(
        &mut self,
        budget: Option<Duration>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let active: Vec<(String, u64)> = self
            .gx_store
            .remote
            .clients
            .iter()
            .filter(|(_, remote)| remote.client.is_some())
            .map(|(machine_id, remote)| (machine_id.clone(), remote.generation))
            .collect();
        let started = Instant::now();
        // If the previous turn finished a pass and yielded specifically to run an urgent flush,
        // flush first so continuous remote traffic cannot defer the sidebar rebuild indefinitely.
        if budget.is_some()
            && self.gx_store.remote.pump_cursor == 0
            && self.gx_store.remote.pending_flush.urgent
            && !self.gx_store.remote.pending_flush.is_empty()
        {
            self.gx_store_flush_remote_updates(cx);
            if budget.is_some_and(|limit| started.elapsed() >= limit) {
                return true;
            }
        }
        let mut ended: Vec<(String, u64)> = Vec::new();
        let mut urgent = false;
        let mut chat_extensions_changed = false;
        let mut more_work = false;
        let count = active.len();
        if count > 0 {
            let start_index = self.gx_store.remote.pump_cursor % count;
            let mut worked_any = false;
            for offset in 0..count {
                let index = (start_index + offset) % count;
                let (machine_id, generation) = &active[index];
                let outcome = self.gx_store.pump_remote(machine_id);
                if outcome.thread_ended {
                    ended.push((machine_id.clone(), *generation));
                }
                chat_extensions_changed |= outcome.chat_extensions_changed;
                if outcome.any_changed {
                    worked_any = true;
                    let pending = &mut self.gx_store.remote.pending_flush;
                    pending.sidebar_needed |= outcome.sidebar_changed;
                    pending.tab_lists_changed |= outcome.tab_lists_changed;
                    pending.focus_changed |= outcome.focus_changed;
                    pending.changed_machines.insert(machine_id.clone());
                    urgent |= outcome.urgent;
                }
                if worked_any
                    && offset + 1 < count
                    && budget.is_some_and(|limit| started.elapsed() >= limit)
                {
                    self.gx_store.remote.pump_cursor = (index + 1) % count;
                    more_work = true;
                    break;
                }
            }
            if !more_work {
                self.gx_store.remote.pump_cursor = 0;
            }
        }
        if chat_extensions_changed {
            crate::app::gx_chat::chat_extensions::publish(self.gx_store.core.presentation());
        }
        if !self.gx_store.remote.pending_flush.is_empty() {
            let budget_spent = budget.is_some_and(|limit| started.elapsed() >= limit);
            let flush_urgent = urgent || self.gx_store.remote.pending_flush.urgent;
            let immediate = !more_work
                && !budget_spent
                && (flush_urgent
                    || !ended.is_empty()
                    || self.gx_store.focus_publish.unplaced.is_some()
                    || self.gx_store.local_focus.drawn_focus
                        == super::local_focus::DrawnFocus::Unplaced
                    || self
                        .gx_store
                        .remote
                        .last_flush_at
                        .is_none_or(|at| at.elapsed() >= REMOTE_PUMP_COALESCE_WINDOW));
            if immediate {
                self.gx_store_flush_remote_updates(cx);
            } else if more_work {
                self.gx_store.remote.pending_flush.urgent = flush_urgent;
                self.gx_store_schedule_remote_flush(cx);
            } else if budget_spent && (flush_urgent || !ended.is_empty()) {
                // One heavy snapshot already exceeded the turn budget: yield a frame before the
                // sidebar rebuild flush so decode and rebuild do not stack into one stall.
                self.gx_store.remote.pending_flush.urgent = true;
                more_work = true;
            } else {
                self.gx_store_schedule_remote_flush(cx);
            }
        }
        for (machine_id, generation) in ended {
            self.gx_store_remote_thread_ended(&machine_id, generation, cx);
        }
        more_work
    }

    fn gx_store_schedule_remote_flush(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.remote.flush_scheduled {
            return;
        }
        let wait = self
            .gx_store
            .remote
            .last_flush_at
            .map(|at| REMOTE_PUMP_COALESCE_WINDOW.saturating_sub(at.elapsed()))
            .unwrap_or(Duration::ZERO)
            .max(Duration::from_millis(1));
        self.gx_store.remote.flush_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            super::pump_yield::wait_for_turn(cx).await;
            let started = Instant::now();
            let _ = this.update(cx, |this, cx| {
                this.gx_store.remote.flush_scheduled = false;
                this.gx_store_flush_remote_updates(cx);
            });
            super::pump_yield::finish_turn(started.elapsed(), cx);
        })
        .detach();
    }

    pub(super) fn gx_store_flush_remote_updates(&mut self, cx: &mut gpui::Context<Self>) {
        let pending = std::mem::take(&mut self.gx_store.remote.pending_flush);
        if pending.is_empty() {
            return;
        }
        self.gx_store.remote.last_flush_at = Some(Instant::now());
        let focus_relevant = pending.focus_changed
            || !self.gx_store.focus_publish.has_published_focus()
            || self.gx_store.focus_publish.unplaced.is_some()
            || self.gx_store.local_focus.drawn_focus == super::local_focus::DrawnFocus::Unplaced
            || self.gx_store.local_focus.disputed_empty_tab_list.is_some()
            || self.gx_store_focus_uses_any_remote(&pending.changed_machines);
        if focus_relevant && self.gx_store_after_pump(pending.tab_lists_changed, cx) {
            cx.notify();
        }
        if pending.sidebar_needed {
            self.gx_store_update_sidebar_list_after_drag(cx);
        }
        for machine_id in pending.changed_machines {
            // The rows this machine's tab draws are also the copy the NEXT run seeds from while it
            // is offline, so every frame that moves them owes the stored key an update
            // (`remote_last_seen.rs`, which debounces and skips a payload that is already stored).
            self.gx_store_note_last_seen_change(&machine_id, cx);
            self.gx_store_note_cloud_box_sessions(&machine_id, cx);
        }
    }

    fn gx_store_focus_uses_any_remote(
        &self,
        changed_machines: &std::collections::BTreeSet<String>,
    ) -> bool {
        let matches = |machine: &MachineId| {
            machine
                .remote_id()
                .is_some_and(|id| changed_machines.contains(id))
        };
        let focus = self.gx_store.core.focus();
        focus
            .active_project
            .as_ref()
            .is_some_and(|project| matches(&project.machine))
            || focus
                .active_group
                .as_ref()
                .is_some_and(|group| match group {
                    ghostex_gx_core::ActiveGroup::Project(project) => matches(&project.machine),
                    ghostex_gx_core::ActiveGroup::Subgroup { project, .. } => {
                        matches(&project.machine)
                    }
                })
            || focus
                .focused_session
                .as_ref()
                .is_some_and(|session| matches(&session.machine))
            || focus
                .visible_sessions
                .iter()
                .any(|session| matches(&session.machine))
    }

    /// Applies what one remote client delivered and flushes immediately (used when a remote client
    /// thread exits so its last outputs are not lost).
    fn gx_store_pump_remote(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) -> bool {
        let outcome = self.gx_store.pump_remote(machine_id);
        if outcome.chat_extensions_changed {
            crate::app::gx_chat::chat_extensions::publish(self.gx_store.core.presentation());
        }
        if outcome.any_changed {
            let pending = &mut self.gx_store.remote.pending_flush;
            pending.sidebar_needed |= outcome.sidebar_changed;
            pending.tab_lists_changed |= outcome.tab_lists_changed;
            pending.focus_changed |= outcome.focus_changed;
            pending.changed_machines.insert(machine_id.to_string());
            self.gx_store_flush_remote_updates(cx);
        }
        outcome.thread_ended
    }

    /// The thread of a remote client is gone. Nothing to do when that client was replaced or
    /// dropped on purpose; otherwise its last outputs are applied, its machine is marked stale, and
    /// a new client starts after a bounded backoff, as long as the machine is still connected.
    fn gx_store_remote_thread_ended(
        &mut self,
        machine_id: &str,
        generation: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let current = self
            .gx_store
            .remote
            .clients
            .get(machine_id)
            .filter(|remote| remote.generation == generation && remote.client.is_some());
        if current.is_none() {
            return;
        }
        self.gx_store_pump_remote(machine_id, cx);
        self.gx_store.remote.counters.thread_exits += 1;
        self.gx_store
            .retire_remote_client(machine_id, "the client thread ended");
        let delay = self.gx_store.remote.next_restart_delay(machine_id);
        self.gx_store
            .diagnostics
            .remote_client_thread_ended(machine_id, delay);
        self.schedule_gx_store_remote_restart(machine_id.to_string(), generation, delay, cx);
    }

    fn schedule_gx_store_remote_restart(
        &mut self,
        machine_id: String,
        generation: u64,
        delay: Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                // A newer client, or a machine that is no longer connected, settles this itself.
                let stale = this
                    .gx_store
                    .remote
                    .clients
                    .get(&machine_id)
                    .is_none_or(|remote| {
                        remote.generation != generation || remote.client.is_some()
                    });
                if stale {
                    return;
                }
                this.gx_store_sync_remote_clients(true, cx);
            });
        })
        .detach();
    }
}

/// The remote machines the user has enabled in the sidebar, in settings order, with the name each
/// one carries, and the settings revision they were read at (0 means the file has never been read).
/// `settings.remoteMachines.filter(isRemoteMachineEnabledInSidebar)`: a machine with `disabled`
/// true stays saved and is kept out of the sidebar.
pub(crate) fn enabled_remote_machines() -> (Vec<(String, String)>, u64) {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let object = settings.object();
    let machines = object
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .map(|machines| {
            machines
                .iter()
                .filter(|machine| {
                    machine.get("disabled").and_then(serde_json::Value::as_bool) != Some(true)
                })
                .filter_map(|machine| {
                    // `normalizeRemoteMachineSettings`' own rules, not a looser reading of the
                    // file: an id that is not a well-formed machine id, a machine with no name,
                    // and a machine with no reachable endpoint (no `sshHost`, and not a valid Easy
                    // Connect machine) are all dropped before the sidebar sees them. Reading the
                    // array raw gave a half-configured machine a tab in the store that the
                    // projection does not draw.
                    let machine_id = gpui_remote_machine_id_from_value(machine)?;
                    let label = machine
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(|name| {
                            name.chars()
                                .take(MACHINE_NAME_MAX_CHARS)
                                .collect::<String>()
                        })?;
                    gpui_remote_machine_config_from_settings(object, machine_id.as_str())?;
                    Some((machine_id, label))
                })
                .collect()
        })
        .unwrap_or_default();
    (machines, settings.revision())
}

/// Whether `machine_id` is still listed in `settings.remoteMachines`, including disabled entries
/// (which keep their last-seen copy in `remote_last_seen_prune.rs`).
fn remote_machine_is_saved(machine_id: &str) -> bool {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|machines| {
            machines
                .iter()
                .filter_map(gpui_remote_machine_id_from_value)
                .any(|id| id == machine_id)
        })
}

/// Two computers that go by the same name are told apart wherever their tabs' names show (Clone
/// on…, the Unified filter, the sessions' computer, the chat): the computer you're on keeps its
/// name, every other one sharing it adds its address from Settings > Devices, else the start of its
/// id ("studio · 10.0.0.4").
///
/// CDXC:RemoteMachines 2026-11-19 WHY:
/// Every computer goes by its own name since "This computer" went (packages/gx-chat-core/src/extras/where_pill.rs),
/// so two Macs both called "MacBook Pro" would read the same in a menu that picks one of them.
fn tell_apart_same_names(tabs: &mut [MachineTabInput]) {
    let key = |label: &str| label.trim().to_lowercase();
    let mut counts = std::collections::HashMap::<String, usize>::new();
    for tab in tabs.iter() {
        *counts.entry(key(&tab.label)).or_default() += 1;
    }
    if counts.values().all(|count| *count < 2) {
        return;
    }
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let saved = settings
        .object()
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let address = |machine_id: &str| {
        saved
            .iter()
            .find(|entry| entry.get("id").and_then(serde_json::Value::as_str) == Some(machine_id))
            .and_then(|entry| entry.get("sshHost").and_then(serde_json::Value::as_str))
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_string)
    };
    for tab in tabs.iter_mut() {
        if tab.machine_id == ghostex_gx_core::LOCAL_MACHINE_ID
            || counts.get(&key(&tab.label)).copied().unwrap_or(0) < 2
        {
            continue;
        }
        let tag = address(&tab.machine_id)
            .or_else(|| super::linked::server(&tab.machine_id).map(str::to_owned))
            .unwrap_or_else(|| tab.machine_id.chars().take(4).collect::<String>());
        tab.label = format!("{} · {tag}", tab.label.trim());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_remote_wakes_coalesces_outputs_and_preserves_every_thread_exit() {
        let (tx, mut rx) = mpsc::unbounded::<RemoteWake>();
        let guard_a = RemoteWakeGuard {
            tx: tx.clone(),
            machine_id: "remote-a".to_string(),
            generation: 1,
        };
        let guard_b = RemoteWakeGuard {
            tx: tx.clone(),
            machine_id: "remote-b".to_string(),
            generation: 2,
        };
        let _ = tx.unbounded_send(RemoteWake::Output);
        let _ = tx.unbounded_send(RemoteWake::Output);
        drop(guard_a);
        let _ = tx.unbounded_send(RemoteWake::Output);
        drop(guard_b);

        let mut ended = Vec::new();
        drain_remote_wakes(&mut rx, &mut ended);
        assert_eq!(
            ended,
            vec![("remote-a".to_string(), 1), ("remote-b".to_string(), 2)]
        );
    }
}
