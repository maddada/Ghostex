//! Owns the core and the sidebar view model, and turns the daemon's frames into the list the shared renderer draws. The desktop's `host.rs` + `sidebar_list.rs` do the same with a native client thread and SQLite-backed sidebar state; neither exists here, so the inputs this host cannot read yet stay at their defaults. Like the desktop, the page runs no QuickJS: the facts in `runtime_facts.rs` come from Rust writers, and the chat beside this store is the desktop's own Rust chat host on `gx-chat-core` (`app/gx_chat/`).
//!
//! CDXC:WebGpui 2026-09-25 DECISION:
//! User (app runtime port, question 2, answered 2A): new code is written web-ready and step 4 wires it into the web build right after. So the desktop's store executor files are symlinked into this folder rather than rewritten for the page, and this host gives them the desktop's field and method names (`sidebar_list`, `runtime_facts`, `diagnostics`, the counters); what they hand to the app is answered in `app/web_host/`, and what a page cannot do answers there with a toast rather than a stand-in that pretends.
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use ghostex_gx_core::protocol::ClientMessage;
use ghostex_gx_core::{
    ConnectionUpdate, Core, Event, MachineId, MenuHost, SessionKey, SidebarUiStore,
};
use serde_json::Value;

use super::web_transport::{self, GxserverEndpoint, StreamEvent};
use crate::GhostexGpuiApp;

#[derive(Default)]
pub(crate) struct GxStoreHost {
    sidebar_update_pending: bool,
    pub(crate) core: Core,
    /// The close a close confirmation holds while it is open (`sidebar_close_confirm.rs`).
    pub(crate) pending_session_close: Option<super::sidebar_close_confirm::PendingSessionClose>,
    /// The action a checkbox confirmation dialog holds while it is open (`sidebar_close_confirm.rs`).
    pub(crate) pending_session_confirm_checkbox:
        Option<super::sidebar_close_confirm::PendingSessionConfirmWithCheckbox>,
    /// Set while a confirmed close runs, so the same close does not ask again.
    pub(crate) session_close_confirmed: bool,
    /// Bounded LIFO stack of recently closed sessions for Reopen Closed Session (Q5426).
    pub(crate) recently_closed: ghostex_gx_core::RecentlyClosedSessions,
    pub(crate) endpoint: Option<GxserverEndpoint>,
    /// What the page shows while there is no list: the connection's last failure.
    pub(crate) status: Option<String>,
    /// The sidebar's own state (collapse, Space, filters, multi-selection); `web_commands.rs` moves it.
    pub(crate) sidebar_ui: SidebarUiStore,
    /// The drawn list, under the desktop's field name so its executor files read it unchanged.
    pub(crate) sidebar_list: super::sidebar_list::SidebarList,
    /// The Unified sidebar's per-machine lists, as on the desktop (`unified_sidebar.rs`).
    pub(crate) unified_sidebar: super::unified_sidebar::UnifiedSidebarHost,
    /// The minute tick over the unfolded coordinators runs (worker_resort.rs).
    pub(super) worker_resort_runs: bool,
    /// The drafts each sidebar last drew, as on the desktop (`draft_arrivals.rs`).
    pub(crate) draft_arrivals: super::draft_arrivals::DraftArrivalsHost,
    pub(crate) menu_host: MenuHost,
    /// The desktop's record lines; the page writes none (`diagnostics.rs`).
    pub(crate) diagnostics: super::diagnostics::GxStoreDiagnostics,
    /// The counters of the desktop executor files this build compiles.
    pub(crate) sidebar_actions: super::sidebar_actions::SidebarActionCounters,
    pub(crate) sidebar_modals: super::sidebar_modals::SidebarModalCounters,
    pub(crate) sidebar_open: super::sidebar_open::SidebarOpenCounters,
    pub(crate) sidebar_lifecycle: super::sidebar_lifecycle::SidebarLifecycleCounters,
    /// The desktop's Full Reload marker (`sidebar_reload.rs`); the page has no pane workspace to read it.
    pub(crate) reloading_sessions: Vec<ghostex_gx_core::SessionKey>,
    pub(crate) sidebar_flags: super::sidebar_flags::SidebarFlagsCounters,
    pub(crate) sidebar_snooze: super::sidebar_snooze::SidebarSnoozeCounters,
    pub(crate) sidebar_bulk: super::sidebar_bulk::SidebarBulkCounters,
    pub(crate) sidebar_drag: super::sidebar_drag::SidebarDragCounters,
    pub(crate) drop_queue: super::sidebar_drop_queue::SidebarDropQueue,
    /// Where the user put chats in the list (`chat_places.rs`).
    pub(crate) chat_places: super::chat_places::ChatPlacesHost,
    /// The client-owned workspace session groups document (`workspace_groups.rs`), stored in the page's localStorage and pushed to gxserver.
    pub(crate) workspace_groups: super::workspace_groups::WorkspaceGroupsHost,
    /// The project collections and Spaces documents (`client_document.rs`, `project_docs.rs`).
    pub(crate) collections:
        super::client_document::ClientDocumentHost<ghostex_gx_core::CollectionsDocument>,
    pub(crate) spaces: super::client_document::ClientDocumentHost<ghostex_gx_core::SpacesDocument>,
    pub(crate) project_moves: super::project_docs::ProjectMoveCounters,
    pub(crate) collection_menu: super::collection_menu::CollectionMenuCounters,
    pub(crate) pending_collection_rename: Option<(String, u64)>,
    /// Creates and opens (`create/`).
    pub(crate) create: super::create::CreateHost,
    /// Git, worktrees and Export: the desktop's `gx_store/git/`.
    pub(crate) git: super::git::GitHost,
    /// The HUD and the per-row facts the list reads, under the desktop's name (`runtime_facts.rs`).
    pub(crate) runtime_facts: super::runtime_facts::SidebarRuntimeFacts,
    /// The HUD's sources and its composition: the desktop's `hud/`.
    pub(crate) hud: super::hud::HudHost,
    /// This computer's Inbox (the desktop's `gx_store/inbox/`).
    pub(crate) inbox: super::inbox::InboxHost,
    /// The page's socket to the daemon, under the desktop's name for its client (`request_resubscribe`).
    pub(crate) client: Option<WebStoreClient>,
    pub(crate) custom_tags: super::custom_tags_sync::CustomTagsSyncHost,
    pub(crate) close_project: super::sidebar_close_project::CloseProjectCounters,
    /// The agentbox locations gxserver reported ready when the page connected, for the
    /// launcher's Run in a Box page (the desktop's `gx_store/agentbox.rs` reads them on open).
    pub(crate) agentbox_locations: Vec<ghostex_gx_core::AgentboxLocation>,
    /// The launcher's pages (accounts, Run in a Box) and a row's Switch Account flyout: the desktop's `sidebar_accounts.rs`.
    pub(crate) sidebar_accounts: super::sidebar_accounts::SidebarAccountsHost,
    /// Per-coordinator caches, in-flight deduplication and active-modal handle (`coordinator_actions.rs`).
    pub(crate) coordinator_cache: super::coordinator_actions::CoordinatorModalCache,
    /// Cuts the connect loop's current wait short (`gx_store_retry_now`).
    pub(crate) retry_now: Option<mpsc::UnboundedSender<()>>,
}

/// The desktop's `GxClient`, as far as the shared files use it: ask for a fresh full snapshot.
pub(crate) struct WebStoreClient {
    socket: web_sys::WebSocket,
}

impl WebStoreClient {
    pub(crate) fn request_resubscribe(&self) {
        let message = ClientMessage::SubscribePresentation {
            client_id: Some("ghostex-gpui-web".to_string()),
            last_revision: None,
            renderer_commands: None,
            icon_refs: Some(true),
        };
        if let Ok(text) = serde_json::to_string(&message) {
            let _ = self.socket.send_with_str(&text);
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// What the page's centre says while it waits for Ghostex, with the browser's own reason last.
fn waiting_status(error: &str) -> String {
    format!("Loading sessions\u{2026} ({error})")
}

/// Waits before the next connect attempt: 1 s after the first failure, then the user's 2 s retry
/// interval, or less when Try now asks. Requests that arrived during the attempt that just failed
/// are dropped first, so one click is one retry.
async fn wait_for_retry(
    cx: &mut gpui::AsyncApp,
    retry_requests: &mut mpsc::UnboundedReceiver<()>,
    attempt: u32,
) {
    while retry_requests.try_recv().is_ok() {}
    let delay = (1_000 * u64::from(attempt.max(1))).min(ghostex_gx_core::DAEMON_RETRY_INTERVAL_MS);
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_millis(delay));
    let _ = futures::future::select(Box::pin(timer), retry_requests.next()).await;
}

impl GhostexGpuiApp {
    /// The desktop's accessor of the same name (gx_store/sidebar_ui.rs), over the page's store.
    pub(crate) fn gx_store_sidebar_mode(&self) -> ghostex_gx_core::SidebarMode {
        self.gx_store
            .sidebar_ui
            .state()
            .collapse
            .sidebar_mode
            .clone()
    }

    /// The desktop's accessor of the same name (gx_store/sidebar_ui.rs), over the page's store.
    pub(crate) fn gx_store_extension_dock(&self) -> &ghostex_gx_core::ExtensionDock {
        &self.gx_store.sidebar_ui.state().collapse.extension_dock
    }

    /// Reads `/api/agentbox` status once the daemon is known; a gxserver without the endpoint
    /// leaves the launcher without its Run in a Box page.
    fn web_read_agentbox_locations(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |app, cx| {
            let Ok(status) = super::gx_rpc(
                None,
                "/api/agentbox",
                serde_json::json!({ "action": "status" }),
            )
            .await
            else {
                return;
            };
            let ready = ghostex_gx_core::agentbox_locations_from_status(&status).ready;
            let _ = app.update(cx, |app, cx| {
                if app.gx_store.agentbox_locations != ready {
                    app.gx_store.agentbox_locations = ready;
                    app.gx_store_sidebar_state_changed(cx);
                }
            });
        })
        .detach();
    }

    /// Bootstraps, connects and pumps until the page goes away, trying again every
    /// `DAEMON_RETRY_INTERVAL_MS` while Ghostex is not answering (CDXC:Sidebar 2026-10-08 in
    /// `packages/gx-core/src/sidebar_view/daemon_wait.rs`). One attempt runs at a time, and the
    /// empty list's Try now cuts the current wait short (`gx_store_retry_now`).
    pub(crate) fn gx_store_start(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store_restore_sidebar_ui();
        let (retry_now, mut retry_requests) = mpsc::unbounded::<()>();
        self.gx_store.retry_now = Some(retry_now);
        cx.spawn(async move |app, cx| {
            let mut attempt = 0u32;
            let endpoint = loop {
                match web_transport::bootstrap().await {
                    Ok(endpoint) => break endpoint,
                    Err(error) => {
                        attempt += 1;
                        let alive = app.update(cx, |app, cx| {
                            app.gx_store.status = Some(waiting_status(&error));
                            // The list's waiting copy counts from the first failure.
                            app.gx_store_sidebar_state_changed(cx);
                        });
                        if alive.is_err() {
                            return;
                        }
                        wait_for_retry(cx, &mut retry_requests, attempt).await;
                    }
                }
            };
            // The chat host's socket connects to the same daemon (`app/gx_chat/`).
            crate::app::gx_chat::set_endpoint(
                crate::app::gx_chat::LOCAL_MACHINE_ID,
                &endpoint.base_url,
                &endpoint.auth_token,
            );
            let _ = app.update(cx, |app, cx| {
                app.gx_store.status = None;
                app.gx_store.endpoint = Some(endpoint.clone());
                app.web_read_agentbox_locations(cx);
            });
            attempt = 0;
            loop {
                let (sender, mut receiver) = mpsc::unbounded();
                let opened = app.update(cx, |app, cx| {
                    app.gx_store_handle(
                        Event::Connection {
                            machine: MachineId::Local,
                            update: ConnectionUpdate::Connecting { attempt },
                        },
                        cx,
                    );
                    match web_transport::open_events(&endpoint, sender) {
                        Ok(socket) => {
                            app.gx_store.client = Some(WebStoreClient { socket });
                            true
                        }
                        Err(error) => {
                            app.gx_store.status = Some(waiting_status(&error));
                            false
                        }
                    }
                });
                match opened {
                    Err(_) => return,
                    // A socket that could not even be created sends no close event.
                    Ok(false) => {}
                    Ok(true) => {
                        while let Some(event) = receiver.next().await {
                            let closed = matches!(event, StreamEvent::Closed);
                            // A socket that opened starts the short first steps over for its next drop.
                            if matches!(event, StreamEvent::Open) {
                                attempt = 0;
                            }
                            if app
                                .update(cx, |app, cx| app.gx_store_stream_event(event, cx))
                                .is_err()
                            {
                                return;
                            }
                            if closed {
                                break;
                            }
                        }
                    }
                }
                attempt += 1;
                wait_for_retry(cx, &mut retry_requests, attempt).await;
            }
        })
        .detach();
    }

    /// The empty list's Try now: the connect loop stops waiting and tries again at once. A request
    /// made while an attempt is already running is dropped, so retries never stack.
    pub(crate) fn gx_store_retry_now(&mut self) {
        if let Some(retry_now) = &self.gx_store.retry_now {
            let _ = retry_now.unbounded_send(());
        }
    }

    fn gx_store_stream_event(&mut self, event: StreamEvent, cx: &mut gpui::Context<Self>) {
        match event {
            StreamEvent::Open => {
                self.gx_store_subscribe(true);
                self.gx_store_read_shared_settings(cx);
                // The Language's file, once the page reaches gxserver (started once).
                super::language_files::start(cx);
            }
            StreamEvent::Frame(text) => {
                if text.contains(super::shared_settings_sync::SHARED_SETTINGS_CHANGED_FRAME) {
                    self.gx_store_read_shared_settings(cx);
                    return;
                }
                // Older gxservers send one per HTTP request any client makes; nothing reads it.
                if text.contains("\"type\":\"apiRequestHandled\"") || text.contains("\"sessionChat")
                {
                    return;
                }
                match self
                    .gx_store
                    .core
                    .handle_raw_frame(MachineId::Local, &text, now_ms())
                {
                    Ok(output) => self.gx_store_after_frame(output, cx),
                    Err(error) => log::warn!("frame did not parse: {error:?}"),
                }
            }
            StreamEvent::Closed => {
                self.gx_store.client = None;
                self.gx_store_handle(
                    Event::Connection {
                        machine: MachineId::Local,
                        update: ConnectionUpdate::Lost { error: None },
                    },
                    cx,
                );
            }
        }
    }

    fn gx_store_subscribe(&mut self, full_snapshot: bool) {
        let held = self
            .gx_store
            .core
            .presentation()
            .machine(&MachineId::Local)
            .and_then(|machine| machine.loaded())
            .map(|loaded| loaded.revision);
        let message = ClientMessage::SubscribePresentation {
            client_id: Some("ghostex-gpui-web".to_string()),
            last_revision: if full_snapshot { None } else { held },
            renderer_commands: None,
            icon_refs: Some(true),
        };
        if let (Some(client), Ok(text)) = (&self.gx_store.client, serde_json::to_string(&message)) {
            let _ = client.socket.send_with_str(&text);
        }
    }

    pub(crate) fn gx_store_handle(&mut self, event: Event, cx: &mut gpui::Context<Self>) {
        let output = self.gx_store.core.handle(event, now_ms());
        self.gx_store_after(output, cx);
    }

    /// Marks an idle session unread: sets the unseen dot locally and reports `markUnread` to the
    /// daemon (Q5425).
    pub(crate) fn gx_store_mark_session_unread(
        &mut self,
        session: ghostex_gx_core::SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_handle(
            Event::Intent(ghostex_gx_core::Intent::MarkSessionUnread { session }),
            cx,
        );
    }

    /// A daemon frame: the client-owned documents' guards judge the daemon's copy, as the desktop's pump does (`gx_store/host.rs`), then the frame's changes are applied like any other.
    fn gx_store_after_frame(
        &mut self,
        output: ghostex_gx_core::Output,
        cx: &mut gpui::Context<Self>,
    ) {
        let side = &output.changes.side_state;
        let (groups_changed, collections_changed, spaces_changed) =
            (side.workspace_groups, side.project_collections, side.spaces);
        let local_reloaded = output
            .changes
            .machines_reloaded
            .iter()
            .any(MachineId::is_local);
        self.gx_store_after(output, cx);
        if ghostex_gx_core::document_reconcile_wanted(groups_changed, local_reloaded) {
            self.gx_store.workspace_groups.counters.reconcile_seen += 1;
            self.gx_store_reconcile_workspace_groups(cx);
        }
        self.gx_store_book_project_docs_read(cx);
        let collections_wanted =
            ghostex_gx_core::document_reconcile_wanted(collections_changed, local_reloaded);
        let spaces_wanted =
            ghostex_gx_core::document_reconcile_wanted(spaces_changed, local_reloaded);
        if collections_wanted || spaces_wanted {
            self.gx_store_reconcile_project_docs(collections_wanted, spaces_wanted, cx);
        }
        self.gx_store_prune_workspace_groups(cx);
    }

    /// Applies a store output the way a frame's is applied (`cloud_boxes.rs` feeds its box machines
    /// through it).
    pub(crate) fn gx_store_apply_output(
        &mut self,
        output: ghostex_gx_core::Output,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_after(output, cx);
    }

    fn gx_store_after(&mut self, output: ghostex_gx_core::Output, cx: &mut gpui::Context<Self>) {
        let cloud_boxes_changed = output.changes.cloud_boxes_changed;
        for effect in output.effects {
            // Home gxserver's box registry is read when this computer's stream goes live and when
            // a `cloudBoxesChanged` frame asks for it (`cloud_boxes.rs`).
            if matches!(
                &effect,
                ghostex_gx_core::Effect::MachineLive { machine } if machine.is_local()
            ) || matches!(effect, ghostex_gx_core::Effect::RefetchCloudBoxes)
            {
                self.gx_store_refresh_cloud_boxes(cx);
            }
            if matches!(
                &effect,
                ghostex_gx_core::Effect::MachineLive { machine } if machine.is_local()
            ) || matches!(effect, ghostex_gx_core::Effect::FlowLanesChanged)
            {
                self.gx_store_read_chat_places(cx);
            }
            if let ghostex_gx_core::Effect::MachineLive { machine }
            | ghostex_gx_core::Effect::RefetchInbox { machine } = &effect
            {
                self.gx_store_refresh_inbox(machine.clone(), cx);
            }
            match effect {
                // A box machine's snapshot is asked of its own socket (`cloud_boxes.rs`).
                ghostex_gx_core::Effect::ResubscribePresentation { machine, .. } => {
                    match machine.remote_id() {
                        Some(machine_id) => super::cloud_boxes::cloud_box_resubscribe(machine_id),
                        None => self.gx_store_subscribe(true),
                    }
                }
                effect @ (ghostex_gx_core::Effect::MachineLive { .. }
                | ghostex_gx_core::Effect::RefetchSidebarHud { .. }
                | ghostex_gx_core::Effect::DomainProjectChanged { .. }) => {
                    self.gx_store_perform_hud_effect(effect, cx)
                }
                ghostex_gx_core::Effect::SwitchRequest { machine, request } => {
                    self.show_gpui_switch_request_toast(machine, *request, cx);
                }
                ghostex_gx_core::Effect::ReportAgentActivity {
                    session,
                    report,
                    agent_name,
                } => {
                    if session.machine.is_local() {
                        let mut params = serde_json::Map::new();
                        if let Some(agent_name) = agent_name {
                            params.insert("agentName".into(), serde_json::Value::from(agent_name));
                        }
                        params.insert("event".into(), serde_json::Value::from(report.event()));
                        params.insert(
                            "projectId".into(),
                            serde_json::Value::from(session.project_id),
                        );
                        params.insert(
                            "sessionId".into(),
                            serde_json::Value::from(session.session_id),
                        );
                        cx.background_executor()
                            .spawn(async move {
                                let _ = super::gx_rpc(
                                    None,
                                    "/api/updateAgentActivity",
                                    serde_json::Value::Object(params),
                                )
                                .await;
                            })
                            .detach();
                    }
                }
                _ => {}
            }
        }
        self.gx_store_hud_store_changed(&output.changes, cx);
        self.gx_store_inbox_store_changed(cx);
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            if !self.gx_store.sidebar_update_pending {
                self.gx_store.sidebar_update_pending = true;
                let timer = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(16));
                cx.spawn(async move |app, cx| {
                    timer.await;
                    let _ = app.update(cx, |app, cx| {
                        app.gx_store.sidebar_update_pending = false;
                        app.gx_store_update_sidebar_list(cx);
                    });
                })
                .detach();
            }
        }
        if cloud_boxes_changed {
            self.gx_store_sync_cloud_boxes(cx);
        }
        self.web_sync_git_active_project(cx);
        // A draft whose first message started its agentbox box leaves Chat View (gx-core's
        // `session_chat_view_unavailable`), so its terminal is attached as the rule flips.
        if let Some(session) = self.web_visible_session().cloned()
            && self.web_shows_terminal(&session)
            && !self.terminals.contains_key(&session)
        {
            self.ensure_terminal(&session, cx);
            cx.notify();
        }
    }

    /// Something outside the store moved (the sidebar's own state, a setting): the list is rebuilt.
    pub(crate) fn gx_store_sidebar_state_changed(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store.sidebar_list.mark_dirty();
        self.gx_store_update_sidebar_list(cx);
    }

    /// Applies what changed since the last update and installs the list the shared renderer draws.
    pub(crate) fn gx_store_update_sidebar_list(&mut self, cx: &mut gpui::Context<Self>) {
        // The chats name the other session on a message between agents from this list.
        // The page has no machine tabs: it streams only its own computer.
        crate::app::gx_chat::session_directory::publish(
            self.gx_store.core.presentation(),
            &[],
            None,
        );
        // Script extensions' chat actions (chat_extensions.rs; the page draws no slots).
        crate::app::gx_chat::chat_extensions::publish(self.gx_store.core.presentation());
        let now_ms = now_ms();
        let store = &mut self.gx_store;
        let ui = store.sidebar_ui.state().clone();
        let hud = store.runtime_facts.hud_value();
        // The menus' facts, from the HUD and the launcher's stored picks, as the desktop's `gx_store_menu_host` builds them. The page has no Keep Awake.
        store.menu_host = MenuHost {
            agents: super::menu_host_lifted::launcher_agents(&hud["agents"]),
            default_agent_id: hud["defaultAgentId"].as_str().map(str::to_string),
            // A page draws only this computer's projects (README "Remote machines are not drawn").
            remote_launchers: Default::default(),
            agent_choices: super::read_agent_choices(),
            global_commands: super::menu_host_lifted::header_commands(&hud["globalCommands"]),
            project_commands: super::menu_host_lifted::header_commands_by_project(
                &hud["commandsByProject"],
            ),
            keep_awake_supported: false,
            keep_awake_minutes: None,
            machine_connected: true,
            // A page cannot launch an app, so a bot's menu offers no Open in.
            open_targets: Vec::new(),
            // A page cannot update, restart or quit the app.
            app_lifecycle: false,
            // Nor does it have the app's panels (Ask Ghostex, Resources, Dev
            // servers, Extensions): they are the desktop's own windows.
            menu_panels: false,
            // Nor Gx Air, which is the desktop window's.
            gx_air_offered: false,
            // Nor Ghostex Flow.
            flow_offered: false,
            // A page in a browser keeps no answers, so it does not start anyone with Spaces.
            new_space_offered: false,
            agentbox_locations: store.agentbox_locations.clone(),
            browser_view_tab_hidden: hud["settings"]["browserViewTabHidden"]
                .as_bool()
                .unwrap_or(false),
        };
        store.sidebar_list.last_inputs.host.project_diff_stats = store
            .runtime_facts
            .project_diff_stats
            .iter()
            .map(|(project_id, stats)| (project_id.clone(), *stats))
            .collect();
        let snapshot =
            store
                .sidebar_list
                .update(&mut store.core, ui, &store.menu_host, &hud, now_ms);
        self.latest_sidebar_project_snapshot = Some(crate::app::model::GpuiProjectSnapshot {
            active_project_id: self
                .gx_store
                .core
                .focus()
                .active_project
                .as_ref()
                .filter(|project| project.machine == MachineId::Local)
                .map(|project| crate::app::model::GpuiProjectId(project.project_id.clone())),
        });
        // The worktree dialog's agent list: the HUD's agents (the desktop reads the New Thread picker's list, which the page does not have).
        self.new_thread_picker_agents = hud["agents"].as_array().cloned();
        self.install_native_sidebar_snapshot(Arc::new(snapshot), cx);
        let changes = std::mem::take(&mut self.gx_store.sidebar_list.last_changes);
        self.gx_store_book_worker_resort(cx);
        self.gx_store_unified_sidebar_changed(&changes, cx);
        self.gx_store_open_arrived_drafts(cx);
        self.web_open_linked_session(cx);
        self.web_book_sidebar_deadline(cx);
        // A showing Quick Access republishes from the store it reads (`quick_access/host.rs`).
        self.gx_store_quick_access_store_changed(true, cx);
        cx.notify();
    }

    /// Whether the list is drawn yet: the page has no launch window to wait out, only the first snapshot.
    /// The desktop's immediate install; the page's update installs at once.
    pub(crate) fn gx_store_install_sidebar_list(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store_update_sidebar_list(cx);
    }

    pub(crate) fn gx_store_sidebar_list_ready(&self) -> bool {
        self.gx_store.sidebar_list.view().ready
    }

    /// The HUD the list carries, as the desktop's `gx_store_sidebar_hud`.
    pub(crate) fn gx_store_sidebar_hud(&self) -> Option<Arc<Value>> {
        Some(self.gx_store.runtime_facts.hud_value())
    }

    pub(crate) fn gx_store_sidebar_hud_value(&self) -> Arc<Value> {
        self.gx_store.runtime_facts.hud_value()
    }
}

impl GxStoreHost {
    /// Whose row the sidebar draws focused. On the desktop that can also be one that did not start.
    pub(crate) fn session_in_front(&self) -> Option<&SessionKey> {
        self.core.focus().focused_session.as_ref()
    }

    pub(crate) fn sidebar_view(&self) -> &ghostex_gx_core::SidebarView {
        self.sidebar_list.view()
    }

    /// The store key of a drawn row; `None` for a browser tab or a row the list no longer holds.
    pub(crate) fn session_key_for_row(&self, sidebar_session_id: &str) -> Option<SessionKey> {
        self.sidebar_list
            .view()
            .groups
            .iter()
            .flat_map(|group| group.core.sessions.iter())
            .find(|session| session.row.sidebar_session_id == sidebar_session_id)
            .and_then(|session| session.row.key.clone())
            // A Unified sidebar card can be a session the Project list does not draw.
            .or_else(|| self.unified_sidebar.session_key_for_row(sidebar_session_id))
    }
}
