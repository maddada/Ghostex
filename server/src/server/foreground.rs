use anyhow::{anyhow, Context, Result};
use axum::{routing::any, Router};
use serde_json::json;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::broadcast};
use tower::service_fn;

use crate::{
    auth::{ensure_gxserver_auth_token, read_gxserver_auth_token},
    automations::AutomationRuntime,
    config::read_gxserver_config,
    constants::GXSERVER_PROTOCOL_VERSION,
    delayed_sends::DelayedSendRuntime,
    domain::DomainRepository,
    events::GxserverEventHub,
    extensions::ExtensionRegistry,
    http_client,
    identity::ensure_gxserver_identity,
    logging::{DiagnosticLogScenario, GxserverLogInput, GxserverLogger},
    paths::get_gxserver_paths,
    protocol::{RuntimeMetadata, ServerHealthResponse},
    remote_access::RemotePairingRuntime,
    repository_clone::RepositoryCloneJobManager,
    runtime::{
        create_source_build_identity, is_build_identity_reusable, remove_runtime_metadata,
        write_runtime_metadata,
    },
    session_chat_follower::{
        stop_all_session_chat_followers, sync_session_chat_followers_for_all_sessions,
    },
    session_chat_queue_runtime::{
        session_chat_queue_compacting_refresher, session_chat_queue_composer_reader,
        session_chat_queue_notice_reader, session_chat_queue_publisher_factory,
        session_chat_queue_sender_factory, session_chat_queue_waker,
    },
    storage::{
        create_gxserver_migration_status, initialize_gxserver_storage, open_gxserver_database,
    },
    tailcat::{start_tailcat_from_persisted_state, TailcatRuntime},
    zmx::cycle_wire_incompatible_zmx_session_daemons,
};

use super::*;

/*
CDXC:RepoStructure 2026-06-14-20:37:
Phase 1 must be a real foreground daemon, not a mock harness. Startup creates TypeScript-compatible auth, config, identity, SQLite, runtime metadata, logs directory, local HTTP listener, health/control endpoints, and the minimal event stream needed by Phase 0 compatibility.

CDXC:ServerDaemon 2026-06-22-04:53:
Foreground Rust startup must own the selected loopback port like TypeScript: reuse the same build, stop and replace a same-protocol build mismatch, and surface protocol mismatches before binding so selected-port failures are explicit instead of falling through to generic EADDRINUSE.
*/
#[crate::one_copy]
pub async fn run_gxserver_foreground(
    options: GxserverForegroundOptions,
) -> Result<GxserverForegroundResult> {
    let version = options.version;
    let build_identity = options
        .build_identity
        .unwrap_or_else(|| create_source_build_identity(&version));
    let paths = get_gxserver_paths(options.home_dir);
    // Before the first private file is restricted (`ensure_gxserver_auth_token`): a file that
    // can't be made private is logged to this server's gxserver.jsonl (platform/owner_only.rs).
    crate::platform::owner_only::log_failures_under(&paths);
    // Before anything reads the port: native Windows moves off a port Windows reserved (#639).
    let start_port = crate::config::resolve_local_api_port_for_start();

    let existing_auth = read_gxserver_auth_token(&paths)?;
    let token = existing_auth.as_ref().map(|auth| auth.token.as_str());
    if let Some(existing) = existing_gxserver_health(token).await? {
        match classify_existing_gxserver(Some(&existing), &build_identity) {
            ExistingGxserverState::Reusable => {
                return Ok(GxserverForegroundResult { reused: true });
            }
            ExistingGxserverState::Running => {
                let _ = http_client::ask_server_to_stop(token, 2_000)?;
                match wait_for_mismatched_gxserver_to_stop(token, &build_identity).await? {
                    ExistingGxserverState::Reusable => {
                        return Ok(GxserverForegroundResult { reused: true });
                    }
                    ExistingGxserverState::Stopped => {}
                    // An old build that answers but will not stop is ended, so the current migration code still runs.
                    ExistingGxserverState::Running if end_stale_gxserver(existing.pid) => {}
                    ExistingGxserverState::Running => {
                        return Err(anyhow!(
                            "gxserver build identity changed, but the old control plane did not stop. Stop gxserver and launch Ghostex again so the current migration code can run."
                        ));
                    }
                }
            }
            ExistingGxserverState::Stopped => {}
        }
    }

    // Before the storage opens and anything changes the pairing data (security_upgrade.rs).
    if let Err(error) = crate::security_upgrade::snapshot_before_pairing_changes(&paths) {
        eprintln!("gxserver: the security upgrade notice could not be prepared: {error:#}");
    }
    let new_database = matches!(paths.state_db_file.try_exists(), Ok(false));
    crate::first_use::note_install(!new_database);
    let storage = initialize_gxserver_storage(&paths)?;
    crate::storage::hold_gxserver_database_open(&paths)?;
    crate::native_mode_default::seed_fresh_install_native_mode_once(&paths, new_database);
    let config = read_gxserver_config(&paths)?;
    let identity = ensure_gxserver_identity(&paths)?;
    // A project folder move a crash interrupted is finished or forgotten before anything is served.
    crate::project_folder_move::recover_on_startup(&paths, &identity.server_id);
    // Before anything starts an agent: a coordinator that was packed for another computer goes on.
    if let Err(error) = open_gxserver_database(&paths)
        .map_err(|error| error.to_string())
        .and_then(|db| crate::coordinator_move::settle_at_start(&db).map_err(|error| error.message))
    {
        eprintln!("Could not settle the coordinator moves of the last run: {error}");
    }
    let auth = ensure_gxserver_auth_token(&paths)?;
    // Windows: private files an older gxserver wrote with the folder's inherited access become
    // this account's only (platform/owner_only.rs).
    crate::platform::owner_only::restrict_existing_private_files(&paths);
    let logger = Arc::new(GxserverLogger::new(paths.clone()));
    crate::crash_report::report_previous_crash(&paths, &logger, &version);
    crate::crash_report::install(&paths);
    /*
    CDXC:AgentSkills 2026-08-24:
    Older Ghostex builds installed skills that are now folded into the CLI
    help. Clean up unmodified shipped copies on every launch so user machines
    converge on the consolidated skill set without manual steps.
    */
    let removed_retired_skills = crate::agent_skills::remove_retired_ghostex_agent_skills(&paths);
    if !removed_retired_skills.is_empty() {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "retiredAgentSkillsRemoved".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({ "removed": removed_retired_skills })),
        });
    }
    // A renamed bundled skill (`ghostex-orchestrator`, now `ghostex-coordinator`) moves to its new
    // name before the refresh from the signed skill list runs (agent_skills_renamed.rs).
    if let Some(moved) = crate::agent_skills_renamed::migrate_renamed_ghostex_agent_skills(&paths) {
        let changed = ["installed", "linked", "removed", "failed"]
            .iter()
            .any(|key| moved[*key].as_array().is_some_and(|list| !list.is_empty()));
        if changed {
            let _ = logger.log(GxserverLogInput {
                level: crate::logging::LogLevel::Warn,
                event: "renamedAgentSkillsMoved".to_string(),
                server_id: None,
                request_id: None,
                client: None,
                duration_ms: None,
                error: None,
                details: Some(moved),
            });
        }
    }
    // Ghostex's skills that a model may pick up answer only to their slash command in a Claude
    // Ghostex didn't start (agent_skills_session.rs).
    if let Some(moved) = crate::agent_skills_session::keep_ghostex_skills_manual_at_startup(&paths)
    {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "ghostexSkillsManualOutsideGhostex".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(moved),
        });
    }
    // Sweep any leftover one-shot ACP channel secret files or account-switch scripts from an
    // interrupted switch before accepting traffic.
    crate::acp::channel::sweep_stale_channel_secret_files(&paths);
    // A GBot chat's first message still waiting in its queue names `ghostex gbots guide` instead of
    // the retired skill (gbots/session.rs `rewrite_queued_gbots_first_lines`).
    if let Ok(db) = crate::storage::open_gxserver_database(&paths) {
        if let Ok(rewritten) = crate::gbots::rewrite_queued_gbots_first_lines(&db) {
            if rewritten > 0 {
                let _ = logger.log(GxserverLogInput {
                    level: crate::logging::LogLevel::Info,
                    event: "queuedGbotsSkillLinesRewritten".to_string(),
                    server_id: None,
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(json!({ "rewritten": rewritten })),
                });
            }
        }
    }
    // A coordinator's first message still waiting in its queue names the skill's new name too.
    match crate::storage::open_gxserver_database(&paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            crate::coordinators::rename_queued_coordinator_skill_lines(&db)
                .map_err(|error| error.to_string())
        }) {
        Ok(0) => {}
        Ok(renamed) => {
            let _ = logger.log(GxserverLogInput {
                level: crate::logging::LogLevel::Info,
                event: "queuedCoordinatorSkillLinesRenamed".to_string(),
                server_id: None,
                request_id: None,
                client: None,
                duration_ms: None,
                error: None,
                details: Some(json!({ "renamed": renamed })),
            });
        }
        Err(error) => {
            eprintln!("gxserver: queued coordinator skill lines were not renamed: {error}")
        }
    }
    #[cfg(windows)]
    if let Some(details) = crate::platform::launch_context::launch_context_warning_details() {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "windowsLaunchContextLimited".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(details),
        });
    }
    if let Some(start_port) = start_port.filter(|start_port| start_port.reserved_default) {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "localPortReservedByWindows".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(format!(
                "Windows reserved port {}, so gxserver listens on {} instead.",
                ghostex_paths::windows_gxserver_port::DEFAULT_PORT,
                start_port.port
            )),
            details: Some(json!({
                "defaultPort": ghostex_paths::windows_gxserver_port::DEFAULT_PORT,
                "port": start_port.port,
            })),
        });
    }
    crate::agent_skills_remote::spawn_startup_skill_refresh(paths.clone(), logger.clone());
    crate::voice_agent::spawn_old_speech_models_delete(paths.clone(), logger.clone());
    let started_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    // Install age for the analytics heartbeat, taken before `identity` is
    // consumed by the runtime metadata below.
    let install_created_at = identity.created_at.clone();
    let metadata = RuntimeMetadata {
        build_identity: build_identity.clone(),
        pid: std::process::id(),
        port: config.listeners.local.port,
        protocol_version: GXSERVER_PROTOCOL_VERSION,
        server_id: identity.server_id,
        started_at,
        version: version.clone(),
    };
    let migration = create_gxserver_migration_status(&storage);
    // Before any Native host can reconnect and be handed its saved level (approval_migration.rs).
    if let Some((cleared, resolved)) =
        crate::acp::approval_migration::clear_automatic_ask_once(&paths, &metadata.server_id)
    {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "nativeAutomaticAskCleared".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({ "cleared": cleared, "givenSettingsLevel": resolved })),
        });
    }
    if let Some(filled) =
        crate::acp::approval_migration::fill_settings_level_once(&paths, &metadata.server_id)
    {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "nativeSettingsLevelFilled".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({ "givenSettingsLevel": filled })),
        });
    }
    let event_hub = GxserverEventHub::new(metadata.server_id.clone());
    crate::agent_model_catalog::start(
        paths.clone(),
        event_hub.clone(),
        metadata.server_id.clone(),
        logger.clone(),
    );
    crate::agent_model_pins::init(&paths);
    let presentation_event_sequence = Arc::new(Mutex::new(()));
    let (shutdown_tx, _) = broadcast::channel(8);
    crate::zmx::set_zmx_process_identity_shutdown(shutdown_tx.subscribe());
    let local_host = config.listeners.local.host.clone();
    let local_port = config.listeners.local.port;
    let automation_runtime = AutomationRuntime::new(
        paths.clone(),
        metadata.server_id.clone(),
        format!(
            "http://{}:{}",
            config.listeners.local.host, config.listeners.local.port
        ),
    );
    let delayed_send_runtime = DelayedSendRuntime::new(
        paths.clone(),
        metadata.server_id.clone(),
        event_hub.clone(),
        presentation_event_sequence.clone(),
    );

    let security = load_security_state(&paths, metadata.server_id.as_str(), &logger);
    crate::security::install(&security);
    let device_api_tokens = load_device_api_tokens(&paths);
    // Who keeps the door (CDXC:Security 2026-11-16 in security/policy.rs): a phone paired before
    // this start counts, also when `security.json` was unreadable and started empty.
    if device_api_tokens.names_any_device() {
        security.note_owner_device(crate::security::now_ms());
    }
    // The app's one-time value for the first owner key, read and deleted before anything starts a
    // session (review round 2, R2-3 in security/policy.rs).
    let handoff = paths.auth_dir.join(crate::security::FIRST_KEY_HANDOFF_FILE);
    if let Ok(secret) = std::fs::read_to_string(&handoff) {
        let _ = std::fs::remove_file(&handoff);
        if !secret.trim().is_empty() {
            security.set_first_key_secret(&secret);
        }
    }
    let client_presence = Arc::new(crate::client_presence::ClientPresence::new());
    let state = Arc::new(AppState {
        coordinator_places: Default::default(),
        accounts: Arc::new(crate::accounts::runtime::AccountRuntime::default()),
        auth_token: auth.token,
        device_api_tokens,
        security,
        cef_devtools: Default::default(),
        automation_runtime,
        delayed_send_runtime,
        board_start_work_gate: Arc::new(Mutex::new(())),
        build_identity,
        config,
        event_hub,
        extension_registry: ExtensionRegistry::new_with_api_url(
            &paths,
            format!("http://{local_host}:{local_port}"),
        ),
        logger: logger.clone(),
        metadata: metadata.clone(),
        migration,
        paths: paths.clone(),
        presentation_event_sequence,
        push: Arc::new(crate::push::PushRuntime::start(
            paths.clone(),
            logger.clone(),
            client_presence.clone(),
        )),
        client_presence,
        live_activity: Arc::new(crate::live_activity::LiveActivityRuntime::start(
            paths.clone(),
            metadata.server_id.clone(),
            logger.clone(),
        )),
        remote_pairing_runtime: RemotePairingRuntime::new(),
        repository_clone_jobs: RepositoryCloneJobManager::default(),
        session_chat_followers: Arc::new(Mutex::new(HashMap::new())),
        session_chat_option_cache: Arc::new(Mutex::new(HashMap::new())),
        sessions_list_cache: Arc::new(super::sessions_list_stream::SessionsListCache::default()),
        settings_patch_queue: Default::default(),
        share_manager: Arc::new(crate::sharing::ShareManager::new(
            paths.root_dir.clone(),
            local_port,
        )),
        outside_apps: Arc::new(crate::outside_apps::Service::new(
            &paths.auth_dir,
            paths.root_dir.clone(),
        )),
        shutdown_tx: shutdown_tx.clone(),
        stale_activity_timers: Arc::new(Mutex::new(HashMap::new())),
        tailcat_runtime: TailcatRuntime::with_logger(logger.clone()),
        version,
        zmx_title_observers: Arc::new(Mutex::new(HashMap::new())),
    });
    // Before anything reads a Live page's owner: a moved chat's pages name it by its old ref.
    if let Ok(db) = open_gxserver_database(&paths) {
        crate::no_project::moved_refs::load_at_start(&db, &metadata.server_id);
        let repository = DomainRepository::new(&db, &metadata.server_id);
        super::left_workers_refresh::remember_places(&state, &repository);
    }
    // Before any request: a chat deleted just before the server stopped shows in no list.
    super::session_delete_http::resume(&state);
    crate::audit::install_notifier(state.clone());
    // Canvas boards become drawings before the Community Canvas extension is removed
    // (extensions/canvas_migration.rs). Off the startup path: it may read many boards.
    {
        let state = state.clone();
        std::thread::spawn(move || crate::extensions::canvas_migration::run(&state));
    }
    /*
    CDXC:Build 2026-06-24-20:22:
    The JSON RPC catch-all needs the raw Request so server can preserve the
    TypeScript protocol/auth/body gate order for every endpoint, including app
    user data. Use Axum's service fallback instead of the Handler extractor path
    so all non-/api/events requests still flow through the single RPC router.
    */
    let http_state = state.clone();
    let app = Router::new()
        .route("/api/events", any(handle_events))
        .route("/api/terminal", any(handle_terminal))
        .route("/api/browserTcp", any(browser_tcp::handle_browser_tcp))
        .route("/api/voice", any(crate::voice_agent::handle_voice))
        .route(
            "/api/remoteScreen/{*rest}",
            any(crate::remote_screen::handle_remote_screen_proxy),
        )
        .route(
            "/api/cefDevtools/host",
            any(cef_devtools::handle_cef_devtools_host),
        )
        .route(
            "/api/cefDevtools/json",
            axum::routing::get(cef_devtools::handle_cef_devtools_pages),
        )
        .route(
            "/api/cefDevtools/page/{page_id}",
            any(cef_devtools::handle_cef_devtools_page),
        )
        .fallback_service(service_fn(move |request| {
            handle_http_request(http_state.clone(), request)
        }))
        .with_state(state.clone());
    let startup_gate = StartupGate::new();
    let app = {
        let gate = startup_gate.clone();
        let gate_state = state.clone();
        app.layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                startup_gate_middleware(gate.clone(), gate_state.clone(), request, next)
            },
        ))
    };

    let address: SocketAddr = format!("{local_host}:{local_port}")
        .parse()
        .expect("valid listener address");
    let Some(listener) = bind_local_listener_taking_over_stale_holder(
        address,
        &paths,
        &state.build_identity,
        &logger,
    )
    .await?
    else {
        return Ok(GxserverForegroundResult { reused: true });
    };
    // Restore saved Agent access vetoes before accepting any requests.
    crate::connected_computers::pairs::restore(&state.paths, &state.metadata.server_id);
    crate::connected_computers::mesh::use_helpers(state.tailcat_runtime.clone());
    crate::connected_computers::mesh::restore(&state.paths, &state.metadata.server_id);
    crate::connected_computers::mesh::use_phones(crate::remote_access::mesh_phones::Tools {
        paths: state.paths.clone(),
        tailcat: state.tailcat_runtime.clone(),
        tokens: state.device_api_tokens.clone(),
        security: state.security.clone(),
    });
    let loopback_v6_listener = match bind_loopback_ipv6_twin(address).await {
        Some(Ok(listener)) => Some(listener),
        Some(Err(error)) => {
            let _ = logger.log(GxserverLogInput {
                level: crate::logging::LogLevel::Warn,
                event: "loopbackIpv6ListenerUnavailable".to_string(),
                server_id: Some(metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error.to_string()),
                details: Some(json!({ "port": local_port })),
            });
            None
        }
        None => None,
    };
    // Served from here on: until `startup_gate.open()` below every request is answered "starting".
    let cleanup_paths = paths.clone();
    let cleanup_owner = metadata.clone();
    let (metadata_cleanup_tx, metadata_cleanup_rx) = tokio::sync::oneshot::channel();
    let http_drain_rx = shutdown_tx.subscribe();
    let loopback_v6_task = loopback_v6_listener.map(|listener| {
        let listener = send_at_once(listener);
        let mut shutdown_rx = shutdown_tx.subscribe();
        let app = app.clone();
        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.recv().await;
            })
            .await
        })
    });
    let mut serve_task = {
        let listener = send_at_once(listener);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.recv().await;
                // Remove discovery while this daemon still holds the listener: a replacement
                // cannot publish its record between our ownership check and unlink.
                let _ = metadata_cleanup_tx
                    .send(remove_runtime_metadata(&cleanup_paths, &cleanup_owner));
            })
            .await
        })
    };

    // Reclaim free SQLite pages only here: the port is already bound (clients see "starting"
    // instead of connection refused) and no background runtimes or HTTP writers are running yet
    // (so `VACUUM` can never cause `database is locked` errors on active writes). On normal
    // starts the two header PRAGMA reads return false in <0.1 ms.
    if let Ok(db) = open_gxserver_database(&paths) {
        if crate::storage::needs_reclaim_free_database_pages(&db).unwrap_or(false) {
            startup_gate.step("compacting database");
            let _ = crate::storage::reclaim_free_database_pages(&db);
        }
    }

    startup_gate.step("recovering title jobs");
    title_job_recovery::recover_title_jobs_after_restart(&paths)?;
    write_runtime_metadata(&paths, &metadata)?;
    let start_location = crate::toolchain::gxserver_start_location();
    let _ = logger.log_routine(
        DiagnosticLogScenario::ServerLifecycle,
        GxserverLogInput {
            level: if start_location["zmxFound"] == true {
                crate::logging::LogLevel::Info
            } else {
                crate::logging::LogLevel::Warn
            },
            event: "serverStarted".to_string(),
            server_id: Some(metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(start_location),
        },
    );
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": metadata.server_id.clone(),
        "type": "serverStarted",
    }));
    // The config folder's project in the home project's workspace before placement is read.
    crate::workspaces::config_project_follows_home_at_startup(&paths, &metadata.server_id);
    // Main Hub's project and Ghostex AI's back out of Recent Projects before the first snapshot.
    crate::chief::unpark_home_at_startup(&paths, &metadata.server_id);
    // Ghostex's own model-list scratch folders out of the project list (external_sessions/own_folders.rs).
    crate::external_sessions::remove_scratch_projects_at_startup(&paths, &metadata.server_id);
    // Seed last-known git origins and repository roots from SQLite before `startup_gate.open()` so
    // the very first presentation snapshot carries cross-machine project identity.
    if let Ok(db) = open_gxserver_database(&paths) {
        crate::project_git_remote::seed_project_git_remote_cache_from_db(&db);
    }
    // Which project is which depends on those origins, and no chat may start before it.
    crate::flow_lanes::keep_spaces_at_startup(&paths, &metadata.server_id);
    // Every coordinator's old setup moves into the shared one before any request can read it
    // (coordinators/settings.rs `migrate_shared_setup`, its only caller).
    if let Err(error) = open_gxserver_database(&paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            let repository = DomainRepository::new(&db, metadata.server_id.as_str());
            crate::coordinators::migrate_shared_setup(&db, &repository)
                .map_err(|error| error.message)
        })
    {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "coordinatorSetupMigrationFailed".to_string(),
            server_id: Some(metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(error),
            details: None,
        });
    }
    // Manual session order starts from the order the list showed, before anything reads the rows
    // (session_order_start.rs).
    if let Err(error) = open_gxserver_database(&paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            crate::session_order_start::number_sessions_at_startup(
                &paths,
                &db,
                metadata.server_id.as_str(),
            )
            .map_err(|error| error.message)
        })
    {
        let _ = logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "manualSessionOrderStartFailed".to_string(),
            server_id: Some(metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(error),
            details: None,
        });
    }
    // What the first snapshots show of Issues Workflow, so the first pass sends only real changes.
    super::work_mode_sync::record_work_mode_baseline_at_startup(&state);
    startup_gate.step("starting its background runtimes");
    // Before anything below can tell the user something.
    super::inbox_http::publish_mutes(&state);
    state.automation_runtime.attach_app_state(&state);
    state.automation_runtime.start(shutdown_tx.subscribe());
    state.delayed_send_runtime.start(
        shutdown_tx.subscribe(),
        session_chat_queue_sender_factory(&state),
        session_chat_queue_publisher_factory(&state),
    );
    /*
    CDXC:SessionChat 2026-08-21:
    A queued prompt left in `sending` is ambiguous after a restart — the bytes
    may already have reached the agent — so it is retired as `failed` with an
    explicit reason and waits for the user. Never silently re-sent.
    */
    let _ = crate::session_chat_queue::recover_session_chat_queue_after_restart(&paths);
    let _ = crate::session_needs_you::split_shared_rows(&paths);
    // New coordinators whose first message waits for Start (session_chat_first_message.rs).
    crate::session_chat_first_message::resume_all(&state);
    crate::collab_shim::migrate_at_start(&paths);
    crate::accounts::long_token::start(state.clone());
    {
        let home = paths.home_dir.clone();
        let _ = std::thread::Builder::new()
            .name("gx-replaced-logins".to_string())
            .spawn(move || crate::accounts::replaced_login::clear_left(&home));
    }
    crate::accounts::grok_homes::Homes::of(&paths).clear_removed();
    crate::accounts::recovery::start(state.clone());
    crate::accounts::reset_watch::start(state.clone());
    crate::accounts::usage_warning::start(state.clone());
    crate::computer_load::start(state.clone());
    crate::accounts::claude_swap_switch::start(state.clone());
    crate::accounts::usage_only::retire_usage_accounts(&state);
    // The sealed copies of the plain-text tokens (crate::sealed_copy), remade on their own thread:
    // the vault key may wait on the Keychain, which must never hold up the start.
    {
        let paths = paths.clone();
        let logger = logger.clone();
        let _ = std::thread::Builder::new()
            .name("gx-sealed-copies".to_string())
            .spawn(move || {
                crate::accounts::usage_only::sync_sealed_usage_accounts_at_startup(&paths, &logger);
                crate::work_mode::sync_sealed_work_credentials_at_startup(&paths, &logger);
            });
    }
    // Before the sweeps below ask what a chat waits on.
    crate::kept_commands::start(state.clone());
    session_auto_sleep_sweep::start_session_auto_sleep_sweep(state.clone());
    crate::session_snoozed_waits::start_wakes(state.clone());
    session_native_release_sweep::start_session_native_release_sweep(state.clone());
    session_idle_compaction_sweep::start_session_idle_compaction_sweep(state.clone());
    crate::chief::start_chief_sweep(state.clone());
    // The No project project and the one-time move of Main Hub's chats into it.
    crate::no_project::start_no_project_pass(state.clone());
    storage_cleanup_sweep::start_storage_cleanup_sweep(state.clone());
    // Whether this computer is in use and how much room it has (free_computers/).
    crate::free_computers::start(state.clone());
    // What agents make, in one folder of the user's and on one page (library/).
    crate::library::start(state.clone());
    // The Storage page's cleanups and low-space notice (storage_extension/).
    crate::storage_extension::start(state.clone());
    sidebar_spaces_switch::start_sidebar_spaces_switch_watch(state.clone());
    shared_settings_watch::start_shared_settings_watch(state.clone());
    crate::remote_screen::start_remote_screen_watch(state.clone());
    crate::settings_sync::start_settings_sync(state.clone());
    crate::connected_computers::start_held_send_delivery(state.clone());
    crate::remote_access::server_link_dialer::start(state.clone());
    workspaces_switch::start_workspaces_switch_watch(state.clone());
    crate::connectors::start_connectors(state.clone());
    super::security_http::start_security_events(state.clone());
    bot_sync::start_bot_project_sync(state.clone());
    close_after_done_runtime::start_close_after_done_runtime(state.clone());
    // Queued Terminal -> Native switches waiting for an active reply to finish (Q4771).
    crate::acp::pending_switch::start_pending_switch_runtime(state.clone());
    // Chats still in a terminal while agents in the terminal are hidden.
    crate::acp::leave_terminal::start_leave_terminal_runtime(state.clone());
    // Account switches waiting for a busy chat's task to finish (accounts/queued_switch.rs).
    crate::accounts::queued_switch::resume_waiting(&state);
    // Chats whose saved account was removed from Ghostex (accounts/removed_account.rs).
    crate::accounts::removed_account::restore(&state);
    // The Mode menu's "Restart in Bypass when idle" switches that were on when gxserver stopped.
    crate::session_chat_mode_restart::resume_waiting_restarts(&state);
    coordinator_runtime::start_coordinator_runtime(state.clone());
    lead_runtime::start_lead_runtime(state.clone());
    subworker_runtime::start_subworker_runtime(state.clone());
    finished_worker_runtime::start_finished_worker_runtime(state.clone());
    session_stall_runtime::start_session_stall_runtime(state.clone());
    network_status_runtime::start_network_status_runtime(state.clone());
    autopilot_runtime::start_autopilot_runtime(state.clone());
    // Waiting requests come back from `auth/approval-requests.json`; so do the pairings and
    // Collab calls they finish (CDXC:Security 2026-11-10 in security/approvals.rs).
    state
        .remote_pairing_runtime
        .restore_waiting(&state.security);
    crate::collab_shim::http::approvals::start(state.clone());
    crate::collab_shim::sidecar::start_supervisor(state.clone());
    crate::tray::start_supervisor(state.clone());
    crate::sharing::ShareManager::start_runtime(state.clone(), shutdown_tx.subscribe());
    crate::outside_apps::Service::start(state.clone());
    coordinator_remote_runtime::start_coordinator_remote_runtime(state.clone());
    tokio::spawn(peer_http::start_peer_listener(state.clone()));
    crate::extensions::ext_api::watch_extension_stops(state.clone());
    // A sidebar extension's own server runs while it is on (CDXC:Extensions in extensions/sidebar.rs).
    {
        let registry = state.extension_registry.clone();
        std::thread::spawn(move || registry.start_sidebar_servers());
    }
    // Script extensions' engines and the loops that serve them (extensions/script/service.rs).
    crate::extensions::script::service::start(state.clone());
    agent_message_delivery_runtime::start_agent_message_delivery_runtime(state.clone());
    crate::visual_pages::resume_answer_deliveries(state.clone());
    crate::visual_pages::resume_pending_withdrawals(state.clone());
    crate::session_needs_you::resume_suggestion_answers(state.clone());
    crate::session_needs_you::resume_approvals(state.clone());
    crate::session_needs_you::start_connect_watch(state.clone());
    // The branch chip of every open chat follows its folder's branch (session_branch_change.rs).
    crate::session_branch_change::start_branch_watch(state.clone());
    // Chats on their way to a project when gxserver stopped (no_project/after_turn.rs).
    crate::no_project::resume_moves(state.clone());
    /*
    CDXC:SessionChat 2026-08-21:
    The queue scheduler is built HERE rather than beside the other runtimes
    because its three handles all close over the finished `Arc<AppState>`: the
    internal chat send (so a queued prompt inherits the per-session send mutex),
    the state-frame publisher, and the cached terminal notice. It must be
    started after restart recovery, so a row left `sending` by the previous
    process is already retired before the first tick can look at it.
    */
    crate::session_chat_queue_runtime::SessionChatQueueRuntime::new(
        paths.clone(),
        metadata.server_id.clone(),
        session_chat_queue_sender_factory(&state),
        crate::session_chat_model_selection::sender(&state),
        session_chat_queue_publisher_factory(&state),
        session_chat_queue_notice_reader(&state),
        crate::session_chat_queue_runtime::session_chat_queue_limit_reader(&state),
        session_chat_queue_composer_reader(&state),
        session_chat_queue_compacting_refresher(&state),
        session_chat_queue_waker(&state),
        crate::session_chat_queue_runtime::session_chat_queue_stuck_notifier(&state),
        crate::session_chat_queue_runtime::session_chat_queue_input_box_reloader(&state),
    )
    .start(shutdown_tx.subscribe());
    crate::session_chat_send_failure::spawn_send_failure_task(
        state.clone(),
        shutdown_tx.subscribe(),
    );
    crate::session_chat_native_watch::spawn(state.clone(), shutdown_tx.subscribe());
    /*
    CDXC:ZmxWireGeneration 2026-08-23:
    An app or remote-package update replaces the bundled zmx binary underneath
    daemons that keep running the code of the binary that started them, and the
    two ends of a broken IPC tag contract cannot talk at all — the user sees
    blank panes. Cycle those daemons before the first client can attach to one,
    and before the title observers and chat followers below subscribe to them,
    so each affected session is simply sleeping and the ordinary wake-on-open
    path restores it with its saved resume plan.
    */
    startup_gate.step("checking the session daemons");
    // Read the live zmx session names once and share them across the unowned-daemon cleanup and
    // restart-resume scan instead of spawning `zmx list --short` twice before the gate opens.
    let mut live_zmx_sessions: Option<std::collections::HashSet<String>> = {
        #[cfg(unix)]
        let empty_socket_dir =
            crate::zmx::zmx_present_session_sockets().is_some_and(|sockets| sockets.is_empty());
        #[cfg(not(unix))]
        let empty_socket_dir = false;
        if empty_socket_dir {
            Some(std::collections::HashSet::new())
        } else {
            crate::zmx::read_zmx_existing_session_names().ok()
        }
    };
    let mut cycled_wire_sessions = std::collections::HashSet::new();
    if let Ok(db) = open_gxserver_database(&paths) {
        let repository = DomainRepository::new(&db, metadata.server_id.as_str());
        let (cycled_keys, cycled_zmx_names) =
            cycle_wire_incompatible_zmx_session_daemons(&repository, &logger, &metadata.server_id);
        cycled_wire_sessions = cycled_keys;
        if let Some(ref mut live) = live_zmx_sessions {
            for name in &cycled_zmx_names {
                live.remove(name);
            }
        }
        crate::zmx::end_unowned_zmx_session_daemons_with_live(
            &repository,
            &logger,
            &metadata.server_id,
            &paths.auth_token_file,
            live_zmx_sessions.as_ref(),
        );
    }
    // Read before any client connects: its first listing marks the daemons a shutdown ended as missing.
    let sessions_to_resume =
        crate::computer_startup::find_sessions_to_resume_after_restart_with_live(
            &paths,
            &metadata.server_id,
            live_zmx_sessions.as_ref(),
        );
    // Settle any sessions left `"working"` whose daemon died before this server started (or was
    // just cycled for a wire-generation change) so they show "Agent was interrupted" instead of
    // staying stuck on "Thinking...". Runs after `find_sessions_to_resume_after_restart_with_live`
    // so computer-startup still sees their pre-settlement `providerState` and `was_working` flags.
    super::session_state_sync::settle_interrupted_dead_sessions_at_startup(
        &paths,
        &metadata.server_id,
        live_zmx_sessions.as_ref(),
        &cycled_wire_sessions,
    );
    // Daemons of isolated gxservers whose state folder was deleted; their own server can never end
    // them (zmx/stranded_daemons.rs). Foreign daemons cannot be attached here, so run off-thread
    // instead of blocking `startup_gate.open()` on a full `ps` + env scan.
    #[cfg(unix)]
    {
        let stranded_logger = logger.clone();
        let stranded_server_id = metadata.server_id.clone();
        let _ = std::thread::Builder::new()
            .name("gx-stranded-zmx".to_string())
            .spawn(move || {
                crate::zmx::end_stranded_zmx_session_daemons(&stranded_logger, &stranded_server_id);
            });
    }
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new()
            .name("gx-prune-wmx".to_string())
            .spawn(|| {
                let _ = crate::zmx::prune_stale_wmx_session_files();
            });
    }
    // Before the helper starts and replaces the record of which one hosted (tailcat/helper_notice.rs).
    crate::tailcat::helper_notice::snapshot_before_helper_start(&paths);
    let tailcat_started_pre_gate =
        crate::cloud_boxes::box_mode::boot::devices_ticket_names().is_some();
    if tailcat_started_pre_gate {
        // On a Cloud Box, this only runs the fast allow-list trim against the boot ticket without
        // launching helpers, and must finish before `startup_gate.open()` so it never races the
        // boot script's `enableForBoxDevices`.
        start_tailcat_from_persisted_state(&paths, &state.tailcat_runtime);
    }
    // What gxserver was doing if it ever stops answering (server/stall_watch.rs).
    super::stall_watch::start(paths.logs_dir.clone());
    startup_gate.step("watching sessions");
    crate::program_status::init_program_status_logger(state.logger.clone(), &metadata.server_id);
    sync_zmx_title_observers_for_all_sessions(&state, "server-start");
    sync_session_chat_followers_for_all_sessions(&state, "server-start");
    tokio::spawn(crate::coordinator_move::hold_again(state.clone()));
    // After the wire cycle and the restart scan above: daemons those ended are never "seen alive".
    session_self_heal_runtime::start_session_self_heal_runtime(state.clone());
    memory_guard_runtime::start_memory_guard_runtime(state.clone());
    // Sessions an app update left without their folders: a card with Restart. See zmx/lost_folder_access.rs.
    crate::zmx::start_lost_folder_access_watch(state.clone());
    // Projects whose folder went missing, came back or changed cause: republished with their mark's
    // words (project_folder_problem.rs).
    crate::project_folder_problem::start_project_folder_watch(state.clone());
    crate::feedback::start_feedback_outbox(state.clone());
    crate::voice_agent::recover_voice_agent_memory(&state);
    let agent_metadata_title_sync_task = spawn_agent_metadata_title_sync_task(&state);
    let session_lifecycle_sweep_task = spawn_session_lifecycle_sweep_task(&state);
    let session_git_status_refresh_task = spawn_session_git_status_refresh_task(&state);
    let project_metadata_refresh_task = spawn_project_metadata_refresh_task(&state);
    let worktree_branch_rename_task = spawn_worktree_branch_rename_task(&state);
    // A coordinator's merged threads cleaned up by themselves (work_cleanup_threads.rs).
    let work_auto_cleanup_task = super::work_cleanup_threads::spawn_work_auto_cleanup_task(&state);
    let session_chat_follower_sync_task = spawn_session_chat_follower_sync_task(&state);
    let session_chat_fleet_status_task =
        crate::session_chat_fleet_status::spawn_fleet_status_task(&state);
    let session_chat_async_question_status_task =
        crate::session_chat_async_questions::spawn_async_question_status_task(&state);
    crate::session_chat_mention_paths::install(&state.paths, &state.metadata.server_id);
    crate::chat_message_numbers::install(&state);
    crate::agents::install_draft_switch_recovery(&state);
    crate::chat_compactions::install(&state.paths, &state.metadata.server_id);
    let session_chat_open_questions_task =
        crate::session_chat_open_questions::spawn_open_questions_task(&state);
    let session_chat_finished_pages_task =
        crate::session_chat_finished_pages::spawn_finished_pages_task(&state);
    let freebuff_activity_task = crate::freebuff_activity::spawn_freebuff_activity_task(&state);
    let dsh_activity_task = crate::dsh_activity::spawn_dsh_activity_task(&state);
    let hookless_activity_task = crate::hookless_activity::spawn_hookless_activity_task(&state);
    let zcode_turn_activity_task =
        crate::zcode_turn_activity::spawn_zcode_turn_activity_task(&state);
    let opencode_turn_activity_task =
        crate::opencode_turn_activity::spawn_opencode_turn_activity_task(&state);
    let program_status_source_task = tokio::spawn(crate::program_status::run_program_status_watch(
        (*state).clone(),
    ));
    let superseded_retire_task = spawn_superseded_retire_task(&state);
    /*
    CDXC:Telemetry 2026-08-26:
    Analytics exists only in the long-running daemon. Starting it here rather
    than in `AppState` construction is what keeps one-shot `ghostex` CLI verbs
    — which build no server loop — completely silent.
    */
    let telemetry_tasks = spawn_telemetry_tasks(&state, install_created_at);
    // The first count of all takes in the past, before anything new is done.
    crate::achievements::refresh(&state);

    let shutdown_for_signal = shutdown_tx.clone();
    let state_for_signal = state.clone();
    tokio::spawn(async move {
        wait_for_process_signal().await;
        broadcast_server_stopping(&state_for_signal);
        let _ = shutdown_for_signal.send(());
    });
    shutdown_bounds::arm_shutdown_exit_deadline(
        shutdown_tx.subscribe(),
        logger.clone(),
        metadata.server_id.clone(),
    );
    shutdown_bounds::stop_session_watchers_on_shutdown(&state);
    startup_gate.open();
    {
        let warm_state = state.clone();
        tokio::task::spawn_blocking(move || {
            warm_presentation_snapshot_cache(&warm_state);
        });
    }
    if !tailcat_started_pre_gate {
        let tailcat_paths = paths.clone();
        let tailcat_runtime = state.tailcat_runtime.clone();
        let _ = std::thread::Builder::new()
            .name("gx-tailcat-startup".to_string())
            .spawn(move || {
                start_tailcat_from_persisted_state(&tailcat_paths, &tailcat_runtime);
                #[cfg(target_os = "linux")]
                crate::tailcat::install::install_helper_missing_at_start(
                    &tailcat_paths,
                    &tailcat_runtime,
                );
            });
    }
    // Defer non-critical startup sweeps and background pollers briefly after `startup_gate.open()`
    // so cold clients get an immediate first snapshot without competing against backfill I/O.
    let deferred_startup_tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>> =
        Arc::new(Mutex::new(Vec::new()));
    let deferred_startup_handle = {
        let deferred_state = state.clone();
        let tasks = Arc::clone(&deferred_startup_tasks);
        let mut deferred_shutdown = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = deferred_shutdown.recv() => return,
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            }
            tokio::task::spawn_blocking(|| {
                // App copies session daemons ran from that no daemon runs from any more. See zmx/session_host.rs.
                crate::zmx::remove_unused_session_hosts();
            });
            crate::chat_search::start_with_gxserver(&deferred_state);
            crate::page_search::start_with_gxserver(&deferred_state);
            let lanes_state = deferred_state.clone();
            tokio::task::spawn_blocking(move || {
                crate::flow_lanes::drop_gone_chats(&lanes_state);
            });
            crate::agentbox::start_agentbox_activity_poller(deferred_state.clone());
            crate::cloud_boxes::start_cloud_boxes_scheduler(deferred_state.clone());
            crate::claude_cloud::start_claude_cloud_poller(deferred_state.clone());
            crate::gbots::retire_previous_gbots(deferred_state.clone());
            crate::gbots::start_gbots_sweep(deferred_state.clone());
            crate::gbots::start_gbots_problem_watch(deferred_state.clone());
            let spawned = vec![
                crate::app_update::spawn_app_auto_update_task(&deferred_state),
                crate::updates::spawn_updates_auto_task(&deferred_state),
                crate::team_sync::spawn_team_sync_task(&deferred_state),
            ];
            if let Ok(mut guard) = tasks.lock() {
                guard.extend(spawned);
            }
        })
    };
    {
        let post_start_paths = state.paths.clone();
        let post_start_state = state.clone();
        tokio::task::spawn_blocking(move || {
            // Codex's rule files get today's list of `ghostex` commands.
            crate::agent_folder_trust::update_codex_ghostex_rules(&post_start_state);
            // Secret request files are deleted a day after they were saved, even when no agent asks again.
            crate::secret_requests::sweep_saved_files(&post_start_paths);
            // Grok Bot notes a restart left waiting go out again (grokbot/delivery.rs).
            crate::grokbot::resume_delivery(&post_start_paths);
        });
    }
    crate::computer_startup::start_computer_startup(state.clone(), sessions_to_resume);
    #[cfg(target_os = "macos")]
    tokio::task::spawn_blocking(move || {
        if let Err(error) = super::macos_login_recovery::install(local_port) {
            eprintln!("install gxserver login-session recovery agent failed: {error:#}");
        }
    });

    // The drain waits for every in-flight request; long waits are cut off (shutdown_bounds.rs).
    let serve_result = tokio::select! {
        result = &mut serve_task => result.unwrap_or_else(|error| Err(std::io::Error::other(error))),
        _ = shutdown_bounds::http_drain_limit_elapsed(http_drain_rx) => {
            serve_task.abort();
            shutdown_bounds::log_http_drain_abandoned(&state);
            Ok(())
        }
    };
    if let Some(task) = loopback_v6_task {
        task.abort();
    }

    let metadata_cleanup_result = metadata_cleanup_rx.await;
    if let Some(task) = superseded_retire_task {
        task.abort();
    }
    /*
    CDXC:ServerDaemon 2026-09-16 WHY:
    Everything from here to the return runs after the listener has closed, while clients already see "connection refused" and may start a replacement daemon.
    On 2026-09-16 that tail kept the 9.6.0 daemon alive for over two seconds after an app update asked it to stop, long enough for the desktop's launchd re-bootstrap to race it.
    The desktop now waits for the process, but a slow tail still delays every restart, so a tail over 1.5 s is logged with per-step timings to make the culprit visible.
    */
    let shutdown_tail_started = std::time::Instant::now();
    let mut shutdown_tail_steps: Vec<(&str, u128)> = Vec::new();
    let step_started = std::time::Instant::now();
    // A phone's Voice panel made Ghostex Microphone the default input: it goes back now, or the
    // computer would keep a silent microphone after gxserver stops (a call nobody hears). Costs
    // nothing when no phone switched it; bounded so it cannot hold the exit.
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::task::spawn_blocking(crate::remote_screen::mic::input_route::give_back_for_shutdown),
    )
    .await;
    shutdown_tail_steps.push(("remoteScreenInput", step_started.elapsed().as_millis()));
    let step_started = std::time::Instant::now();
    agent_metadata_title_sync_task.abort();
    session_lifecycle_sweep_task.abort();
    session_git_status_refresh_task.abort();
    project_metadata_refresh_task.abort();
    worktree_branch_rename_task.abort();
    work_auto_cleanup_task.abort();
    session_chat_follower_sync_task.abort();
    session_chat_fleet_status_task.abort();
    session_chat_async_question_status_task.abort();
    session_chat_open_questions_task.abort();
    session_chat_finished_pages_task.abort();
    freebuff_activity_task.abort();
    dsh_activity_task.abort();
    hookless_activity_task.abort();
    deferred_startup_handle.abort();
    if let Ok(mut guard) = deferred_startup_tasks.lock() {
        for task in guard.drain(..) {
            task.abort();
        }
    }
    zcode_turn_activity_task.abort();
    opencode_turn_activity_task.abort();
    program_status_source_task.abort();
    /*
    The telemetry flush task is AWAITED rather than aborted, because it does a
    final flush after the shutdown broadcast: aborting it would throw away
    everything captured since the last interval, i.e. most of a short session.
    The wait is bounded so a dead network can never delay quitting.
    */
    telemetry_tasks.heartbeat.abort();
    let _ = tokio::time::timeout(
        crate::telemetry::SHUTDOWN_FLUSH_TIMEOUT,
        telemetry_tasks.flush,
    )
    .await;
    shutdown_tail_steps.push(("telemetryFlush", step_started.elapsed().as_millis()));
    let step_started = std::time::Instant::now();
    crate::accounts::setup::cancel_all(&state);
    state.extension_registry.stop_all();
    crate::project_views::stop_all();
    shutdown_tail_steps.push((
        "accountsExtensionsProjectViews",
        step_started.elapsed().as_millis(),
    ));
    let step_started = std::time::Instant::now();
    crate::remote_access::server_link_dialer::stop_all();
    crate::connected_computers::mesh::stop_door_tunnels();
    crate::cloud_boxes::box_link::stop_all();
    crate::remote_access::computer_pairing::stop_all();
    state.tailcat_runtime.stop();
    shutdown_tail_steps.push(("tailcatStop", step_started.elapsed().as_millis()));
    serve_result.with_context(|| "run gxserver HTTP listener")?;

    if let Ok(result) = metadata_cleanup_result {
        result?;
    }
    let step_started = std::time::Instant::now();
    stop_all_zmx_title_observers(&state);
    stop_all_session_chat_followers(&state);
    shutdown_tail_steps.push((
        "zmxTitleObserversAndChatFollowers",
        step_started.elapsed().as_millis(),
    ));
    let shutdown_tail = shutdown_tail_started.elapsed();
    if shutdown_tail >= std::time::Duration::from_millis(1500) {
        let _ = state.logger.log(GxserverLogInput {
            level: crate::logging::LogLevel::Warn,
            event: "serverShutdownTailSlow".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: Some(shutdown_tail.as_millis()),
            error: None,
            details: Some(json!({
                "stepsMs": shutdown_tail_steps
                    .iter()
                    .map(|(name, ms)| (name.to_string(), json!(ms)))
                    .collect::<serde_json::Map<String, serde_json::Value>>(),
            })),
        });
    }
    Ok(GxserverForegroundResult { reused: false })
}

/// Every connection this listener accepts sends each write at once (`TCP_NODELAY`).
///
/// CDXC:RemoteScreen 2026-12-22 WHY: without it the system holds the last small piece of a write
/// back until the viewer confirms the one before, up to 40 ms on Linux. A remote screen carried
/// through gxserver (`remote_screen/proxy.rs`) then arrived in bunches: measured at 4K and 30
/// frames a second, 1 frame in 20 came 75 ms after the last one, and 39 ms with this on. Terminals
/// and chat send small writes over the same listener. The peer listener and the share proxy use it
/// too.
pub(crate) fn send_at_once(
    listener: TcpListener,
) -> axum::serve::TapIo<TcpListener, fn(&mut tokio::net::TcpStream)> {
    use axum::serve::ListenerExt;
    listener.tap_io(|connection| {
        let _ = connection.set_nodelay(true);
    })
}

/// CDXC:ServerDaemon 2026-10-09 WHY:
/// gxserver also listens on `[::1]` at its own port, serving the same router and token, because an SSH forward to `localhost:<port>` must reach it. Windows OpenSSH resolves `localhost` to `::1` first, reports the forwarded channel open after that connect is refused, and never tries `127.0.0.1`, so every phone request through such a forward ended empty and the phone's chat could not send. `127.0.0.1` stays the address every client is given (`ghostex server endpoint`, runtime metadata, tunnels); this twin is never required, so a port taken on `::1` or IPv6 being off only logs a warning.
/// CDXC:ServerDaemon 2026-10-09 SEE-ALSO: `startPortForward` in apps/mobile/app/modules/ghostex-native/android/src/main/java/expo/modules/ghostexnative/GhostexSshConnection.kt, which now names `127.0.0.1` itself.
async fn bind_loopback_ipv6_twin(address: SocketAddr) -> Option<std::io::Result<TcpListener>> {
    if !matches!(address.ip(), std::net::IpAddr::V4(ip) if ip.is_loopback()) {
        return None;
    }
    let twin = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, address.port()));
    Some(TcpListener::bind(twin).await)
}

/// The health of the gxserver that has the port, asked again while it cuts the connection. One that
/// does nothing else for 5 seconds is an error: nothing starts beside a server that may still run.
async fn existing_gxserver_health(token: Option<&str>) -> Result<Option<ServerHealthResponse>> {
    let deadline = Instant::now() + Duration::from_millis(5_000);
    loop {
        match http_client::fetch_server_health(token, 800) {
            Err(error) if http_client::connection_was_cut(&error) && Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            health => return health,
        }
    }
}

async fn wait_for_mismatched_gxserver_to_stop(
    token: Option<&str>,
    expected_build_identity: &str,
) -> Result<ExistingGxserverState> {
    let deadline = Instant::now() + Duration::from_millis(5_000);
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let state = probe_existing_gxserver_state(token, expected_build_identity)?;
        if state != ExistingGxserverState::Running {
            return Ok(state);
        }
    }
    probe_existing_gxserver_state(token, expected_build_identity)
}

fn probe_existing_gxserver_state(
    token: Option<&str>,
    expected_build_identity: &str,
) -> Result<ExistingGxserverState> {
    let health = match http_client::fetch_server_health(token, 500) {
        // It still has the port, so it isn't gone.
        Err(error) if http_client::connection_was_cut(&error) => {
            return Ok(ExistingGxserverState::Running)
        }
        health => health?,
    };
    Ok(classify_existing_gxserver(
        health.as_ref(),
        expected_build_identity,
    ))
}

pub(super) fn classify_existing_gxserver(
    health: Option<&ServerHealthResponse>,
    expected_build_identity: &str,
) -> ExistingGxserverState {
    match health {
        Some(health)
            if is_build_identity_reusable(
                Some(&health.build_identity),
                Some(expected_build_identity),
            ) =>
        {
            ExistingGxserverState::Reusable
        }
        Some(_) => ExistingGxserverState::Running,
        None => ExistingGxserverState::Stopped,
    }
}

/// The paired phones' token hashes at startup; an unreadable database starts with none, so only the
/// main token works until the next pair or remove reloads them. Phones paired before 11.0.1 lose
/// their unrestricted SSH key lines here (CDXC:RemotePairing 2026-11-08 in paired_devices.rs).
fn load_device_api_tokens(paths: &GxserverPaths) -> crate::auth::DeviceApiTokens {
    let tokens = crate::auth::DeviceApiTokens::default();
    if let Ok(db) = crate::storage::open_gxserver_database(paths) {
        let _ = crate::remote_access::retire_legacy_pairings(&db);
        let _ = crate::remote_access::reload_device_api_tokens(&db, &tokens);
    }
    tokens
}

/// The keys and session tokens saved in `auth/security.json`. A file that can't be read is
/// moved aside and gxserver starts with none (the desktop enrolls its key again), rather than
/// refusing to start.
fn load_security_state(
    paths: &GxserverPaths,
    server_id: &str,
    logger: &GxserverLogger,
) -> crate::security::SecurityState {
    match crate::security::SecurityState::load(&paths.auth_dir, server_id) {
        Ok(state) => state,
        Err(error) => {
            let file = crate::security::persist::security_file(&paths.auth_dir);
            let aside =
                file.with_extension(format!("json.unreadable-{}", crate::security::now_ms()));
            let _ = std::fs::rename(&file, &aside);
            let _ = logger.log(GxserverLogInput {
                level: crate::logging::LogLevel::Error,
                event: "securityStateUnreadable".to_string(),
                server_id: None,
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error.to_string()),
                details: Some(json!({ "movedTo": aside.display().to_string() })),
            });
            crate::security::SecurityState::load(&paths.auth_dir, server_id)
                .unwrap_or_else(|_| crate::security::SecurityState::new(server_id))
        }
    }
}
