use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use futures::channel::mpsc;
use ghostex_gx_client::{ClientOutput, GxClient, GxClientConfig};
use ghostex_gx_core::{ConnectionPhase, ConnectionUpdate, Core, Event, MachineId};

use super::diagnostics::GxStoreDiagnostics;
use super::layout_persist::LayoutPersist;
use super::local_focus::LocalFocus;
use super::sidebar_list::SidebarList;
use super::sidebar_self_check::SidebarSelfCheck;
use super::sidebar_ui::SidebarUiHost;
use crate::GhostexGpuiApp;

/// The daemon does not route by this id; it only tells this socket apart from the old runtime's
/// (`ghostex-gpui-sidebar`) in a frame capture.
const GX_STORE_CLIENT_ID: &str = "ghostex-gpui-store";
/// Delay before a client whose thread ended on its own is replaced (the last entry repeats). The
/// client reconnects by itself for as long as its thread lives, so this path only runs after a
/// panic; the steps keep a panic that repeats on every start from spinning.
const CLIENT_RESTART_BACKOFF_MS: [u64; 5] = [1000, 5000, 15000, 30000, 60000];
/// A client that lived this long before its thread ended starts the backoff over.
const CLIENT_HEALTHY_LIFETIME: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq, Eq)]
struct GxStoreTransport {
    base_url: String,
    auth_token: String,
}

/// What happened since the app started. Memory only; the log lines are built from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GxStoreCounters {
    pub(crate) client_starts: u64,
    pub(crate) pumps: u64,
    pub(crate) events: u64,
    pub(crate) largest_burst: usize,
    pub(crate) connections_lost: u64,
    pub(crate) reloads: u64,
    pub(crate) resubscribes_requested: u64,
    pub(crate) skipped_row_reports: u64,
    pub(crate) client_diagnostics: u64,
    pub(crate) client_thread_exits: u64,
}

/// What one pump changed, for the app-level follow-up that needs more than the host.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PumpOutcome {
    /// The drain found the client's channel closed: its thread is gone and must be replaced.
    pub(super) thread_ended: bool,
    /// True when at least one store event was drained and applied to `core`.
    pub(super) applied: bool,
    pub(super) tab_lists_changed: bool,
    prune_groups: bool,
    /// The daemon's copy of the workspace session groups document landed. The guard decides what
    /// that means, one level up, where there is a `cx` to write storage and book a push with.
    pub(super) workspace_groups_changed: bool,
    /// The daemon's copy of the project collections document landed.
    pub(super) project_collections_changed: bool,
    /// The daemon's copy of the Spaces document landed.
    pub(super) spaces_changed: bool,
    /// One or more sidebar / side-panel extension documents changed (`extensionPanelsChanged`).
    pub(super) extension_panels_changed: bool,
    /// An extension was installed, updated, removed or switched on or off.
    installed_extensions_changed: bool,
    /// Script extensions' chat actions or slots changed (`chatExtensionsChanged`).
    pub(super) chat_extensions_changed: bool,
    /// A full snapshot replaced this computer's machine.
    ///
    /// CDXC:Sessions 2026-09-21 WHY:
    /// Every client-owned document has to be judged against the daemon's copy on a reload, whatever
    /// the three flags above say. A host that SEEDS the store with a document (all three of these
    /// do: the stored key is read and put into the side state) makes those flags mean "the daemon's
    /// copy differs from what this host last wrote there", so on an ordinary launch, where they
    /// agree, the guard is never asked at all. That cost two live rounds to find, because it is
    /// invisible except as a counter that stays at zero.
    pub(super) local_reloaded: bool,
    /// This computer's socket delivered a snapshot (or confirmed the held one as current), which
    /// a reconnect to a restarted daemon does while the machine stays loaded, so
    /// `local_reloaded` alone never reports it.
    pub(super) local_snapshot: bool,
}

/// A snapshot frame from this computer's own socket.
fn is_local_snapshot(event: &Event) -> bool {
    use ghostex_gx_core::protocol::ServerEvent;
    matches!(
        event,
        Event::Frame { machine: MachineId::Local, frame }
            if matches!(
                **frame,
                ServerEvent::PresentationSnapshot(_) | ServerEvent::PresentationSnapshotCurrent(_)
            )
    )
}

/// CDXC:StateSync 2026-09-19 DECISION:
/// User: the desktop app stops running product logic in QuickJS; one Rust state store owns projects, sessions, tabs, panes, focus, and chat state, and gxserver is the only thing the app syncs with.
/// This is that store inside the app, fed by its own socket to the local daemon. It owns focus: local selections are its intents, the sidebar row highlight reads it (local_focus.rs), and the workspace's tab list and active project are published from it (focus_publish.rs). It always runs; only the disk logging is gated.
#[derive(Default)]
pub(crate) struct GxStoreHost {
    pub(crate) core: Core,
    /// The close a close confirmation holds while it is open (`sidebar_close_confirm.rs`).
    pub(crate) pending_session_close: Option<super::sidebar_close_confirm::PendingSessionClose>,
    /// The action a checkbox confirmation dialog holds while it is open (`sidebar_close_confirm.rs`).
    pub(crate) pending_session_confirm_checkbox:
        Option<super::sidebar_close_confirm::PendingSessionConfirmWithCheckbox>,
    /// Set while a confirmed close runs, so the same close does not ask again.
    pub(crate) session_close_confirmed: bool,
    /// The door a tab or session-control close came through, set by that door and taken by the
    /// request it builds, for gxserver's close log (server/src/session_close_log.rs).
    pub(crate) close_source: Option<&'static str>,
    /// Bounded LIFO stack of recently closed sessions for Reopen Closed Session (Q5426).
    pub(crate) recently_closed: ghostex_gx_core::RecentlyClosedSessions,
    pub(super) client: Option<GxClient>,
    transport: Option<GxStoreTransport>,
    /// Bumped by every client start, so a pump task or a restart timer of an earlier client can
    /// tell that it is no longer the one in charge.
    client_generation: u64,
    client_started_at: Option<Instant>,
    client_restart_attempt: u32,
    /// Shared with the client thread, which quotes it as `lastRevision` when it subscribes.
    held_revision: Arc<AtomicI64>,
    pub(super) counters: GxStoreCounters,
    /// The remote machines' start-up connect and reconnect ladder (remote_conn/reconnect_ladder.rs).
    pub(crate) remote_reconnect: crate::app::remote_conn::reconnect_ladder::RemoteReconnectLadder,
    /// CLI renderer commands the local client handed over in the last pump, performed right after
    /// it (renderer_commands/).
    pending_renderer_commands: Vec<ghostex_gx_core::protocol::RendererCommand>,
    connecting_since: Option<Instant>,
    pub(crate) sidebar_ui: SidebarUiHost,
    pub(crate) sidebar_list: SidebarList,
    pub(super) sidebar_self_check: SidebarSelfCheck,
    pub(super) diagnostics: GxStoreDiagnostics,
    pub(crate) local_focus: LocalFocus,
    /// The workspace's focus state and active project context, published from the store.
    pub(crate) focus_publish: super::focus_publish::FocusPublish,
    pub(crate) focus_perform: super::focus_perform::FocusPerformCounters,
    pub(crate) project_activation: super::project_activation::ProjectActivationHost,
    pub(crate) layout_persist: LayoutPersist,
    /// One client per connected remote machine, and the machine tabs the sidebar draws.
    pub(crate) remote: super::remote_clients::RemoteClients,
    pub(super) menu_host: super::sidebar_menus::MenuHostCache,
    pub(super) sidebar_actions: super::sidebar_actions::SidebarActionCounters,
    pub(super) sidebar_lifecycle: super::sidebar_lifecycle::SidebarLifecycleCounters,
    /// Local rows a Full Reload is cycling, once per reload in flight (sidebar_reload.rs). The
    /// workspace keeps their tabs when the sleep kills the attach client.
    pub(crate) reloading_sessions: Vec<ghostex_gx_core::SessionKey>,
    /// Rows this app is switching to Native, once per switch in flight
    /// (session_chat/drafts_and_attachments.rs). The workspace keeps their tabs and chat views
    /// when the switch's sleep kills the attach client.
    pub(crate) switching_host_sessions: Vec<ghostex_gx_core::SessionKey>,
    pub(super) sidebar_flags: super::sidebar_flags::SidebarFlagsCounters,
    pub(super) sidebar_modals: super::sidebar_modals::SidebarModalCounters,
    pub(super) sidebar_open: super::sidebar_open::SidebarOpenCounters,
    /// The two account pages' state and counters.
    pub(super) sidebar_accounts: super::sidebar_accounts::SidebarAccountsHost,
    pub(super) sidebar_snooze: super::sidebar_snooze::SidebarSnoozeCounters,
    pub(super) sidebar_bulk: super::sidebar_bulk::SidebarBulkCounters,
    pub(super) sidebar_drag: super::sidebar_drag::SidebarDragCounters,
    /// A move to Manual session order, numbered from the order the list showed.
    pub(super) manual_order_seed: super::manual_order_seed::ManualOrderSeed,
    /// Close Project's successor, which the sidebar page used to fill in.
    pub(super) close_project: super::sidebar_close_project::CloseProjectCounters,
    /// A local row's click, performed by the store's focus route instead of through the page.
    pub(super) local_focus_route: super::sidebar_focus_route::LocalFocusRouteCounters,
    /// Drags dropped before the document they edit had been read.
    pub(super) drop_queue: super::sidebar_drop_queue::SidebarDropQueue,
    /// A remote row's session actions: their counters and their log budgets.
    pub(super) sidebar_remote: super::sidebar_remote::SidebarRemoteHost,
    pub(super) sidebar_remote_focus: super::sidebar_remote_focus::SidebarRemoteFocusHost,
    /// The project slot hotkeys' jump: its counters and its log budget.
    pub(super) slot_jump: super::sidebar_slot_jump::SlotJumpHost,
    /// The session slot hotkeys (cmd+1..9): their counters and their log budget.
    pub(super) session_slot: super::sidebar_session_slot::SessionSlotHost,
    /// The client-owned workspace session groups document, its stored key and its pending-push
    /// guard.
    pub(crate) workspace_groups: super::workspace_groups::WorkspaceGroupsHost,
    /// K5, the project collections document, on the generic client-document host.
    pub(crate) collections:
        super::client_document::ClientDocumentHost<ghostex_gx_core::CollectionsDocument>,
    /// K6, the Spaces document. Same host, no stored key.
    pub(crate) spaces: super::client_document::ClientDocumentHost<ghostex_gx_core::SpacesDocument>,
    pub(super) project_moves: super::project_docs::ProjectMoveCounters,
    /// K5 and K6 on a REMOTE machine: the per-machine `nextCollectionNumber` floor and what this
    /// run sent down the machine tunnels.
    pub(super) remote_project_docs: super::remote_project_docs::RemoteProjectDocsHost,
    /// The passes that keep every computer's Spaces and groups alike in the one-list sidebar.
    /// A Project Group's Rename, colour and Ungroup, which write the same K5 document.
    pub(super) collection_menu: super::collection_menu::CollectionMenuCounters,
    /// The New/Edit Space dialog's results, which write the K6 document.
    pub(super) space_editor: super::space_editor::SpaceEditorCounters,
    /// The focus a Space switch restores.
    pub(super) space_switch: super::space_switch::SpaceSwitchCounters,
    /// The project the Add Project dialog last reported, and where it goes.
    pub(super) added_project: super::added_project::AddedProjectHost,
    /// The last-seen copy of every remote machine: which ones owe a write, and what is unwritten.
    pub(crate) last_seen: super::remote_last_seen::RemoteLastSeenWriter,
    /// This computer's own stored copy, which the next launch's first frame is drawn from
    /// (local_last_seen.rs).
    pub(crate) local_last_seen: super::local_last_seen::LocalLastSeenWriter,
    /// The warm start before the first frame has run (local_last_seen.rs).
    pub(super) warm_started: bool,
    /// Set only during the warm start: a remote machine's last-seen copy is read on this thread
    /// so it is on the first frame too (remote_clients.rs).
    pub(super) seed_remote_synchronously: bool,
    pub(super) remote_seeded_once: bool,
    /// What the fall-through of the sidebar dispatch did with each command.
    pub(super) runtime_route: super::sidebar_runtime_route::SidebarRuntimeRouteCounters,
    /// The facts the list reads from outside the store (the old runtime's one-way facts channel
    /// until 2026-09-25; runtime_facts.rs).
    pub(crate) runtime_facts: super::runtime_facts::SidebarRuntimeFacts,
    /// Git, worktrees and transcript export (family F5, gx_store/git/).
    pub(crate) git: super::git::GitHost,
    /// The effects the app performs rather than the store (`effects.rs`).
    pub(super) app_effects: super::effects::AppEffectQueue,
    /// The sidebar HUD's sources (hud/).
    pub(super) hud: super::hud::HudHost,
    /// Every computer's notification feed, merged into the bell (notifications/).
    pub(super) notifications: super::notifications::NotificationFeedsHost,
    /// Every computer's Inbox, joined for the sidebar's Inbox row and its page (inbox/).
    pub(crate) inbox: super::inbox::InboxHost,
    /// The status item's per-machine views (indicators/).
    pub(super) indicators: super::indicators::IndicatorsHost,
    /// Ghostex Flow's lanes, alive only while this window shows them (flow_lanes.rs).
    pub(super) flow_lanes: super::flow_lanes::FlowLanesHost,
    /// What the closed sidebar's narrow column shows (narrow_column.rs).
    #[cfg(not(ghostex_web))]
    pub(crate) narrow_column: super::narrow_column::NarrowColumnHost,
    /// Where the user put chats in Ghostex Classic's list (`chat_places.rs`).
    pub(super) chat_places: super::chat_places::ChatPlacesHost,
    /// Whose browser sign-ins the pages of a Space open with (flow_sign_ins.rs).
    pub(super) flow_sign_ins: super::flow_sign_ins::FlowSignInsHost,
    /// The Unified sidebar's per-machine lists, alive only while it is selected (unified_sidebar.rs).
    pub(crate) unified_sidebar: super::unified_sidebar::UnifiedSidebarHost,
    /// The minute tick over the unfolded coordinators runs (worker_resort.rs).
    pub(super) worker_resort_runs: bool,
    /// The drafts each sidebar last drew, to open Drafts for a new one (draft_arrivals.rs).
    pub(crate) draft_arrivals: super::draft_arrivals::DraftArrivalsHost,
    /// The collection a project move just created, which the renderer opens its Rename on. Held
    /// here rather than carried from the old projection's publish, because the create is the
    /// store's now and the publish would not know about it.
    pub(super) pending_collection_rename: Option<(String, u64)>,
    pub(crate) shown_sessions: super::terminal_lifecycle::shown_sessions::ShownSessionsHost,
    pub(crate) chat_grid_claims: super::terminal_lifecycle::chat_grid_claims::ChatGridClaimsHost,
    /// F4's creates and opens: counters and the browser open waiting for its project switch.
    pub(crate) create: super::create::CreateHost,
    /// The custom session tag catalog's debounced push to this computer's gxserver.
    pub(crate) custom_tags: super::custom_tags_sync::CustomTagsSyncHost,
    /// Per-coordinator / per-computer caches, in-flight deduplication and active-modal handle for
    /// instant Goal & Instructions, Memory, Playbook, and Control panel opens (`coordinator_actions.rs`).
    pub(crate) coordinator_cache: super::coordinator_actions::CoordinatorModalCache,
    /// The coordinator Move Coordinator… is about (`coordinator_move.rs`).
    pub(crate) coordinator_move: Option<super::coordinator_move::CoordinatorMove>,
    /// Moves that lost their connection half way (`coordinator_move_finish.rs`).
    pub(super) coordinator_moves_left: super::coordinator_move_finish::MovesLeft,
    /// How many coordinators' workers this app is bringing now.
    pub(super) coordinator_crews_on_the_way: usize,
    #[cfg(target_os = "windows")]
    pub(crate) terminal_title_settle:
        super::terminal_lifecycle::terminal_events::TerminalTitleSettle,
}

impl GxStoreHost {
    /// Drains the client and applies the burst. Runs on the UI thread and does no I/O: frames are
    /// parsed on the client thread, and everything here is memory work bounded by the burst.
    ///
    /// The outcome says whether the client's thread is gone (the caller must replace the client)
    /// and what changed, so the caller repaints only when something on screen reads it.
    fn pump(&mut self) -> PumpOutcome {
        let Some(client) = &self.client else {
            return PumpOutcome::default();
        };
        let outputs = client.drain();
        let thread_ended = client.thread_ended();
        if outputs.is_empty() {
            return PumpOutcome {
                thread_ended,
                ..PumpOutcome::default()
            };
        }
        let mut events = Vec::with_capacity(outputs.len());
        let mut local_snapshot = false;
        for output in outputs {
            match output {
                ClientOutput::Event(event) => {
                    if let Event::Connection { update, .. } = &event {
                        self.note_connection(update);
                    }
                    local_snapshot |= is_local_snapshot(&event);
                    events.push(event);
                }
                ClientOutput::Diagnostic(diagnostic) => {
                    self.counters.client_diagnostics += 1;
                    self.diagnostics.client_diagnostic(&diagnostic);
                }
                ClientOutput::RendererCommand(command) => {
                    self.pending_renderer_commands.push(command);
                }
            }
        }
        if events.is_empty() {
            return PumpOutcome {
                thread_ended,
                ..PumpOutcome::default()
            };
        }
        self.counters.pumps += 1;
        self.counters.events += events.len() as u64;
        self.counters.largest_burst = self.counters.largest_burst.max(events.len());
        let output = self.core.handle_batch(events, now_ms());
        // The sidebar list derives from these; it applies them when it next updates.
        // CDXC:Extensions 2026-12-07 WHY:
        // `SidebarViewModel` and `SidebarHud` do not read `extension_panels` or
        // `chat_extensions`: native extension panels read `side_state().extension_panels` directly
        // in `render()`, and `gx_chat::chat_extensions::publish` handles `chat_extensions`.
        // Stripping both here avoids rebuilding `SidebarInputs`, `SidebarViewModel`, and the HUD
        // JSON on every panel PUT while `gx_store_pump` still notifies the window directly via
        // `outcome.extension_panels_changed` (GitHub #1344).
        let mut sidebar_changes = output.changes.clone();
        sidebar_changes.side_state.extension_panels = false;
        sidebar_changes.side_state.installed_extensions = false;
        sidebar_changes.side_state.chat_extensions = false;
        if !sidebar_changes.is_empty() {
            self.sidebar_list.note_changes(&sidebar_changes);
        }
        // Never the revision of rows seeded from the last run's copy (local_last_seen.rs): the
        // daemon never told this client that revision, so it must not be quoted on a subscribe.
        if let Some(loaded) = self.core.presentation().loaded_live(&MachineId::Local) {
            self.held_revision.store(loaded.revision, Ordering::Release);
        }
        if !output.changes.machines_reloaded.is_empty() {
            self.counters.reloads += 1;
            let since_connect = self.connecting_since.map(|since| since.elapsed());
            self.diagnostics
                .store_loaded(&self.core, &self.counters, since_connect);
        }
        let live = self
            .core
            .presentation()
            .machine(&MachineId::Local)
            .is_some_and(|machine| machine.connection().phase == ConnectionPhase::Live);
        if live {
            // The next "connect to loaded" time starts at the next reconnect.
            self.connecting_since = None;
        }
        let outcome = PumpOutcome {
            thread_ended,
            applied: true,
            tab_lists_changed: output.changes.tab_lists_changed(),
            prune_groups: !output.changes.machines_reloaded.is_empty()
                || !output.changes.projects_removed.is_empty()
                || !output.changes.sessions_removed.is_empty()
                || output.changes.side_state.workspace_groups,
            workspace_groups_changed: output.changes.side_state.workspace_groups,
            project_collections_changed: output.changes.side_state.project_collections,
            spaces_changed: output.changes.side_state.spaces,
            extension_panels_changed: output.changes.side_state.extension_panels,
            installed_extensions_changed: output.changes.side_state.installed_extensions,
            chat_extensions_changed: output.changes.side_state.chat_extensions,
            local_reloaded: output
                .changes
                .machines_reloaded
                .iter()
                .any(MachineId::is_local),
            local_snapshot,
        };
        self.run_effects(output.effects);
        outcome
    }

    /// Drops a client whose thread ended on its own and returns the delay before its successor
    /// starts. The thread normally reports `Lost` itself as its last output; when it could not,
    /// the core is told here, so the rows never stay marked live behind a dead socket.
    fn retire_dead_client(&mut self) -> Duration {
        self.client = None;
        self.counters.client_thread_exits += 1;
        let still_connected = self
            .core
            .presentation()
            .machine(&MachineId::Local)
            .is_some_and(|machine| {
                matches!(
                    machine.connection().phase,
                    ConnectionPhase::Connecting | ConnectionPhase::Live
                )
            });
        if still_connected {
            let lost = ConnectionUpdate::Lost {
                error: Some("the client thread ended".to_string()),
            };
            self.note_connection(&lost);
            self.core.handle(
                Event::Connection {
                    machine: MachineId::Local,
                    update: lost,
                },
                now_ms(),
            );
        }
        let delay = self.next_restart_delay();
        self.diagnostics
            .client_thread_ended(self.client_restart_attempt, delay);
        delay
    }

    fn next_restart_delay(&mut self) -> Duration {
        if self
            .client_started_at
            .take()
            .is_some_and(|at| at.elapsed() >= CLIENT_HEALTHY_LIFETIME)
        {
            self.client_restart_attempt = 0;
        }
        let step = (self.client_restart_attempt as usize).min(CLIENT_RESTART_BACKOFF_MS.len() - 1);
        self.client_restart_attempt = self.client_restart_attempt.saturating_add(1);
        Duration::from_millis(CLIENT_RESTART_BACKOFF_MS[step])
    }

    fn note_connection(&mut self, update: &ConnectionUpdate) {
        match update {
            ConnectionUpdate::Connecting { .. } => {
                self.connecting_since.get_or_insert_with(Instant::now);
            }
            ConnectionUpdate::Lost { .. } => self.counters.connections_lost += 1,
            _ => {}
        }
        self.diagnostics.connection(&MachineId::Local, update);
    }
}

impl GhostexGpuiApp {
    /// Starts the store's client for the local daemon, or restarts it when the transport (base
    /// URL or token) changed. Called wherever the sidebar bootstrap is set. The core and its rows
    /// survive a restart of the client: the new socket subscribes with the held revision, and a
    /// daemon with another identity makes the core ask for a full snapshot.
    pub(crate) fn sync_gx_store_transport(&mut self, cx: &mut gpui::Context<Self>) {
        if self.workspace_window_closing {
            return;
        }
        let next = self
            .sidebar_gxserver_bootstrap
            .as_ref()
            .map(|bootstrap| GxStoreTransport {
                base_url: bootstrap.base_url.clone(),
                auth_token: bootstrap.auth_token.clone(),
            });
        // Both run once, before the first frame can be applied: the persisted focus seeds the core,
        // and the task that writes the shell layout starts waiting.
        self.gx_store
            .restore_focus_once(&self.sidebar_gxserver_presentation_focus_state);
        self.start_gx_store_layout_persist_task(cx);
        // The sidebar's own once-a-second tick, which the armed-timer labels and the menu-host
        // re-read ride (sidebar_clock.rs). Started once, and not tied to having a transport.
        self.gx_store_start_sidebar_clock(cx);
        self.gx_store_start_app_effects(cx);
        // The sidebar's own state and this computer's stored rows, read before the first frame so
        // it is drawn settled (local_last_seen.rs); then the asynchronous read, which only acts
        // when that one failed and books the retries.
        #[cfg(not(ghostex_web))]
        self.restore_failed_starts(cx);
        self.gx_store_warm_start(cx);
        #[cfg(not(ghostex_web))]
        self.stand_failed_rows(cx);
        self.gx_store_restore_sidebar_ui(cx);
        // A machine may already have connected before the store came up, and the machine tabs are
        // built here whether or not one has. The first time, the remote computers' last-seen
        // copies are read on this thread too, so they are on the first frame with the rest.
        self.gx_store.seed_remote_synchronously = !self.gx_store.remote_seeded_once;
        self.gx_store.remote_seeded_once = true;
        self.gx_store_sync_remote_clients(true, cx);
        self.gx_store.seed_remote_synchronously = false;
        self.remote_reconnect_on_launch(cx);
        if self.gx_store.transport == next {
            return;
        }
        self.gx_store.transport = next;
        self.gx_store.client_restart_attempt = 0;
        self.start_gx_store_client(cx);
    }

    /// A workspace window closing while another stays open lets go of its socket for good: no
    /// transport means neither a restart timer nor a later bootstrap starts a client again
    /// (app/workspace_windows/).
    pub(crate) fn gx_store_disconnect_for_window_close(&mut self) {
        let host = &mut self.gx_store;
        host.transport = None;
        host.client_generation += 1;
        host.client = None;
    }

    /// The one start path: a transport change and the replacement of a dead client both end here.
    fn start_gx_store_client(&mut self, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store;
        // Dropping the client stops its thread; its wake channel closes and ends the old pump.
        host.client = None;
        host.client_generation += 1;
        let generation = host.client_generation;
        let Some(transport) = host.transport.clone() else {
            return;
        };
        let (wake, mut wakes) = mpsc::unbounded::<()>();
        let client = GxClient::start(
            GxClientConfig {
                machine: MachineId::Local,
                base_url: transport.base_url,
                auth_token: transport.auth_token,
                client_id: GX_STORE_CLIENT_ID.to_string(),
                held_revision: host.held_revision.clone(),
                forward_chat_frames: false,
                // This socket is the app's one renderer-command target (renderer_commands/).
                renderer_commands: true,
            },
            move || {
                let _ = wake.unbounded_send(());
            },
        );
        match client {
            Ok(client) => {
                host.client = Some(client);
                host.client_started_at = Some(Instant::now());
                host.counters.client_starts += 1;
            }
            Err(error) => {
                host.diagnostics.client_start_failed(&error);
                let delay = host.next_restart_delay();
                self.schedule_gx_store_client_restart(generation, delay, cx);
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            while wakes.next().await.is_some() {
                super::drag_rest::drag_rests(&this, super::drag_rest::LONGEST, cx).await;
                super::pump_yield::wait_for_turn(cx).await;
                while wakes.try_recv().is_ok() {}
                let started = Instant::now();
                let alive = this.update(cx, |this, cx| {
                    if this.gx_store_pump(cx) {
                        this.gx_store_client_thread_ended(generation, cx);
                    }
                });
                super::pump_yield::finish_turn(started.elapsed(), cx);
                if alive.is_err() {
                    return;
                }
            }
            // The wake closure lives on the client thread and is dropped with it, so the stream
            // ending is the signal that the thread is gone. Unlike the channel check in the pump
            // it cannot be missed: it arrives even when the thread died without a last output.
            let _ = this.update(cx, |this, cx| {
                this.gx_store_client_thread_ended(generation, cx);
            });
        })
        .detach();
    }

    /// The thread of client `generation` is gone. Nothing to do when that client was replaced or
    /// dropped on purpose; otherwise its last outputs are applied, the store is marked lost, and
    /// a new client starts after a bounded backoff.
    fn gx_store_client_thread_ended(&mut self, generation: u64, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store;
        if host.client_generation != generation || host.client.is_none() {
            return;
        }
        self.gx_store_pump(cx);
        let delay = self.gx_store.retire_dead_client();
        self.schedule_gx_store_client_restart(generation, delay, cx);
    }

    fn schedule_gx_store_client_restart(
        &mut self,
        generation: u64,
        delay: Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                // A transport change in the meantime already started a newer client.
                if this.gx_store.client_generation == generation && this.gx_store.client.is_none() {
                    this.start_gx_store_client(cx);
                }
            });
        })
        .detach();
    }

    /// Applies what the client delivered and follows up on it. Repaints only when the focused or
    /// visible sessions moved, because focus is the only store state the screen reads so far.
    /// Returns `true` when the client's thread is gone.
    pub(super) fn gx_store_pump(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let outcome = self.gx_store.pump();
        let renderer_commands = std::mem::take(&mut self.gx_store.pending_renderer_commands);
        if !renderer_commands.is_empty() {
            self.gx_store_take_renderer_commands(renderer_commands, cx);
        }
        if !outcome.applied {
            return outcome.thread_ended;
        }
        if outcome.chat_extensions_changed {
            crate::app::gx_chat::chat_extensions::publish(self.gx_store.core.presentation());
        }
        if outcome.local_reloaded || outcome.local_snapshot {
            self.gx_store_presentation_ready(cx);
        }
        // This computer's rows are also the copy the next launch draws its first frame from
        // (local_last_seen.rs, which debounces the rebuild).
        self.gx_store_note_local_last_seen_change(cx);
        // NOT `workspace_groups_changed` alone. This host seeds the core's side state with the
        // stored document itself, so on an ordinary launch the reducer compares the daemon's copy
        // against what this host just put there, agrees, and reports no change: the guard was then
        // never asked anything for a whole run. A reload asks it regardless
        // (gx-core `doc_sync::document_reconcile_wanted`). K5 and K6 need the same treatment on
        // their own flags below; `local_reloaded` is here for all three.
        if ghostex_gx_core::document_reconcile_wanted(
            outcome.workspace_groups_changed,
            outcome.local_reloaded,
        ) {
            self.gx_store.workspace_groups.counters.reconcile_seen += 1;
            // The daemon's copy is already in the store by now; the guard says whether it may stay.
            self.gx_store_reconcile_workspace_groups(cx);
        }
        // The collections key is read here rather than by whatever asks for it first, so the read
        // is already in hand when the daemon's first snapshot arrives and the first echo of a run
        // is judged rather than deferred (gx_store/project_docs.rs).
        self.gx_store_book_project_docs_read(cx);
        // The same funnel for K5 and K6: the daemon's copy is already in the store by now, and the
        // guard says whether it may stay. One place, off the change summary, rather than an
        // interception on the frame path.
        let collections_wanted = ghostex_gx_core::document_reconcile_wanted(
            outcome.project_collections_changed,
            outcome.local_reloaded,
        );
        let spaces_wanted = ghostex_gx_core::document_reconcile_wanted(
            outcome.spaces_changed,
            outcome.local_reloaded,
        );
        if collections_wanted || spaces_wanted {
            self.gx_store_reconcile_project_docs(collections_wanted, spaces_wanted, cx);
        }
        if outcome.prune_groups {
            self.gx_store_prune_workspace_groups(cx);
            self.close_parked_pages_of_removed_projects(cx);
        }
        let mut notify = self.gx_store_after_pump(outcome.tab_lists_changed, cx);
        // CDXC:Extensions 2026-12-07 WHY:
        // Native extension panels (sidebar mode, Projects sections, and side panel views) read
        // `side_state().extension_panels` directly during render, and the docked sidebar is a
        // cached GPUI view (`NativeSidebarHost`) that only redraws when `GhostexGpuiApp` notifies.
        // Without this notify, `extensionPanelsChanged` landed in the store with neither
        // `gx_store_after_pump` nor `gx_store_update_sidebar_list` requesting a frame, so panel
        // taps sat unpainted until an unrelated event repainted the window (GitHub #1344).
        if outcome.installed_extensions_changed {
            self.extensions_changed(cx);
        }
        if outcome.extension_panels_changed {
            self.note_extension_panels_update_received();
            notify = true;
        }
        if notify {
            cx.notify();
        }
        self.gx_store_report_updates_read(cx);
        // A project the Add Project dialog reported is held until the daemon lists it; this is the
        // burst that can be the one carrying it (gx_store/added_project.rs).
        self.gx_store_place_added_project(cx);
        // The list reads the store, so it is brought up to date once per burst rather than per
        // event, and does nothing at all when the burst changed nothing it draws.
        self.gx_store_update_sidebar_list_after_drag(cx);
        // A draft whose first message started its agentbox box leaves Chat View for its terminal.
        self.leave_chat_view_for_unavailable_sessions(cx);
        outcome.thread_ended
    }
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}
