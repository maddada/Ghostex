use anyhow::{anyhow, Result};
use axum::{
    body::{to_bytes, Body},
    extract::{
        ws::{rejection::WebSocketUpgradeRejection, Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{
        header::{self, HeaderName, HeaderValue},
        HeaderMap, Method, Response, StatusCode, Uri,
    },
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::process::Command as StdCommand;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
#[cfg(not(unix))]
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::{process::Command, sync::broadcast};
use uuid::Uuid;

use crate::{
    agent_hooks::{
        install_agent_hooks, read_agent_hook_status, read_codex_hook_session_identities,
        uninstall_agent_hooks_for_server,
    },
    agents::{
        agent_metadata_title_revision, apply_created_session_identity,
        apply_live_process_session_identity, create_agent_session_params_for_project,
        default_agent_command, dispatch_agent_endpoint_with_presence, get_visible_terminal_title,
        is_terminal_auto_working_directory_title, normalize_agent_hook_event_activity,
        one_shot_text_job_command, read_agent_settings, read_first_user_input_draft,
        read_text_from_map, reconcile_agent_metadata_title_for_session,
        resolve_project_agent_config, terminal_title_indicates_agent_identity, AgentEndpointError,
        FIRST_PROMPT_AUTO_TITLE_ATTEMPT_ID_KEY, FIRST_USER_INPUT_DRAFT_STATUS_KEY,
        FIRST_USER_INPUT_DRAFT_UPDATED_AT_KEY,
    },
    automations::handle_automation_endpoint,
    config::GxserverConfig,
    constants::{
        GXSERVER_CAPABILITIES, GXSERVER_JSON_BODY_LIMIT_BYTES, GXSERVER_PRODUCT,
        GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION,
    },
    domain::{
        read_domain_rpc_params, read_project_id, read_session_id, DomainRepository,
        DomainStateError,
    },
    events::EventClientSender,
    ids::is_gxserver_project_id,
    logging::{
        query_gxserver_logs, DiagnosticLogScenario, GxserverLogInput, LogLevel, LogQueryError,
    },
    paths::GxserverPaths,
    platform::shell::command_shell,
    presentation::{
        build_presentation_project_delta, build_presentation_session_delta,
        increment_presentation_revision, read_presentation_snapshot,
    },
    project_docs, project_git_remote, project_icon,
    protocol::{
        protocol_mismatch_error, rpc_error, rpc_success, ApiPermission, MinimalHealthResponse,
        ServerHealthResponse,
    },
    repository_clone::{
        dispatch_repository_clone_endpoint, RepositoryCloneError, RepositoryCloneRuntime,
    },
    session_chat_follower::sync_session_chat_followers_for_all_sessions,
    session_git_status, session_keep_awake, session_lifecycle,
    session_status::{agent_activity_presentation_refresh_delay_ms, iso_from_ms},
    sidebar_hud::read_sidebar_hud_commands_by_project,
    sidebar_spaces::prune_sidebar_spaces_for_collections,
    source_control::{dispatch_source_control_endpoint, SourceControlError},
    storage::{open_gxserver_database, open_gxserver_database_with_busy_timeout},
    terminal_ws::{handle_terminal_socket, TerminalWsState},
    toolchain::{get_gxserver_tool_statuses, require_system_bd},
    typed_operations::{
        create_pull_request_for_project, dispatch_typed_operation_endpoint,
        dispatch_worktree_path_operation, typed_operation_log_details, typed_operation_log_level,
        TypedOperationError,
    },
    worktree_sessions,
    zmx::{
        append_zmx_endpoint_error_context, compensate_created_workspace_terminal,
        create_started_workspace_terminal, dispatch_zmx_lifecycle_endpoint,
        dispatch_zmx_session_interaction_endpoint, get_persisted_provider_startup_text_for_session,
        merge_session_with_renderer_result, prepare_focus_session_renderer_command,
        read_cached_zmx_existing_session_names, read_cached_zmx_session_process_identities,
        ZmxEndpointError, ZmxServerContext,
    },
};

#[cfg(test)]
use crate::{
    automations::AutomationRuntime,
    delayed_sends::DelayedSendRuntime,
    events::GxserverEventHub,
    extensions::ExtensionRegistry,
    logging::GxserverLogger,
    paths::get_gxserver_paths,
    protocol::{MigrationStatus, RuntimeMetadata},
    repository_clone::RepositoryCloneJobManager,
};
#[cfg(test)]
use axum::http::Request;

pub(crate) mod accounts_http;
pub(crate) mod after_approval;
pub(crate) mod agent_cli_http;
pub mod agent_http;
mod agent_message_delivery_runtime;
pub mod agent_prompt_search_http;
pub(crate) mod agentbox_http;
mod app_state;
mod autopilot_answers;
mod autopilot_ask;
mod autopilot_checkup;
mod autopilot_command_phrases;
mod autopilot_command_prose;
mod autopilot_folder_access;
mod autopilot_github_check;
mod autopilot_hard_limits;
pub(crate) use autopilot_hard_limits::names_person_step;
mod autopilot_http;
mod autopilot_judge;
mod autopilot_limit_words;
mod autopilot_safe_command;
mod autopilot_small_check;
pub(crate) mod autopilot_terminal_card;
/// An in-process call of a gxserver endpoint as gxserver itself (no_project/move_chat.rs uses it).
pub(crate) use autopilot_judge::internal_rpc;
mod agent_default_model_menu;
mod autopilot_runtime;
mod autopilot_supervisor_menu;
mod autopilot_write_reach;
pub mod background_tasks;
mod boosts_http;
mod bot_create;
mod bot_sync;
mod browser_tcp;
mod cef_devtools;
mod cef_devtools_scope;
pub(crate) mod chat_frame_dedupe;
mod chat_import_http;
mod close_after_done_runtime;
pub mod commit_message_generation;
mod coordinator_active_sends;
mod coordinator_close;
mod coordinator_compaction;
pub(crate) use coordinator_compaction::compaction_holds;
mod coordinator_copy;
mod coordinator_held_cards;
mod coordinator_open_http;
mod coordinator_remote_note;
pub(crate) use coordinator_remote_note::unsent_words_of;
mod coordinator_remote_runtime;
mod coordinator_work_menu;
mod machine_settings;
mod sent_agent_messages;
mod title_agent_menu;
pub(crate) use coordinator_remote_runtime::{
    deliver_remote_page_answers, remote_rpc, send_to_moved_chat, send_to_other_computer,
    shown_elsewhere, sync_moved_remote_thread_peer,
};
mod coordinator_report_retry;
mod coordinator_resolve;
mod coordinator_runtime;
mod coordinator_upkeep;
pub(crate) use coordinator_runtime::send_handover_notice_to_running_source;
mod empty_session_cleanup_runtime;
mod flagged_card_gate;
pub(crate) use flagged_card_gate::native_answer_refusal;
mod blocking_pool;
pub(crate) mod delete_check;
mod finished_worker_backlog;
mod finished_worker_runtime;
mod foreground;
mod fork_bring_back_http;
pub(crate) use blocking_pool::blocking_background;
pub use blocking_pool::{set_blocking_pool_thread_hooks, BlockingPoolThreadHooks};
mod http_dispatch;
mod reading_lane;
mod sessions_list_history;
pub(crate) use reading_lane::{reading, ReadingLane};
pub mod http_endpoints;
pub mod http_infra;
mod lead_runtime;
mod left_workers_refresh;
pub(crate) mod link_compression;
pub(crate) mod machine_integrations_http;
#[cfg(target_os = "macos")]
pub(crate) mod macos_login_recovery;
pub(crate) mod managed_tools_http;
mod memory_guard_runtime;
mod network_status_runtime;
pub(crate) mod never_stop;
mod open_conversation_http;
pub(crate) mod own_call_card_gate;
mod peer_http;
mod phone_link_log;
pub mod presentation_delta;
mod previous_session_restore_http;
mod session_keep_open;
mod session_made;
pub(crate) use session_made::{began as chat_began, own_work, Asked as AskedWork, OwnWork};
pub(crate) mod subworker_runtime;
pub(crate) use previous_session_restore_http::handle_restore_previous_session_http;
pub(crate) mod held_answers;
pub(crate) mod inbox_http;
pub(crate) use inbox_http::INBOX_MAX_WAIT_MS;
mod project_docs_http;
pub mod project_paths;
mod project_picker;
pub(crate) mod request_once;
mod route_http;
mod security_gates;
pub(crate) use security_gates::gate as check_routed_send;
pub(crate) use security_gates::may_write_acp_agent_command;
#[cfg(target_os = "linux")]
mod port_takeover_linux;
mod security_http;
mod session_auto_sleep_sweep;
mod session_clear_http;
mod session_delete_http;
mod session_idle_compaction_sweep;
mod session_links_auto_watch;
mod session_links_sync;
mod session_links_watch;
mod session_links_watch_own;
mod session_native_release_sweep;
mod session_remove;
mod session_self_heal_runtime;
mod session_stall_runtime;
pub(crate) mod sessions_list_stream;
mod stall_watch;
pub(crate) mod stop_all_agents;
pub(crate) use crate::collab_shim::http::{handle_collab_http, COLLAB_ENDPOINTS};
pub(crate) use agent_default_model_menu::{
    handle_agent_default_model_menu_http, AGENT_DEFAULT_MODEL_MENU_ENDPOINT,
};
pub(crate) use autopilot_http::{handle_autopilot_http, AUTOPILOT_ENDPOINTS};
pub(crate) use boosts_http::handle_boosts_http;
pub(crate) use coordinator_runtime::handle_coordinator_http;
pub(crate) use coordinator_work_menu::{
    add_models_without_room, handle_coordinator_work_menu, COORDINATOR_WORK_MENU_ENDPOINT,
};
pub(crate) use http_dispatch::{blocking_section, mark_off_worker, request_client_address};
pub(crate) use security_http::approvals_require_presence;
pub(crate) use security_http::approved_on;
pub(crate) use security_http::require_owner_presence;
pub(crate) use security_http::{presence_outcome, presence_outcome_response};
pub(crate) use title_agent_menu::{handle_title_agent_menu_http, TITLE_AGENT_MENU_ENDPOINT};
pub mod beads_view_http;
mod board_start_work_target_http;
mod session_auto_park;
mod session_repair_gate;
pub mod session_state_sync;
mod shared_settings_watch;
pub(crate) use shared_settings_watch::subscribe_shared_settings_changes;
mod shutdown_bounds;
mod side_chat_http;
mod sidebar_spaces_switch;
mod stale_server_takeover;
mod startup_gate;
mod storage_cleanup_sweep;
pub mod telemetry_http;
pub mod telemetry_tasks;
#[cfg(test)]
pub(crate) mod tests;
pub mod title_generation;
pub(crate) mod title_job_recovery;
pub mod typed_operation_http;
mod work_cleanup_threads;
pub(crate) use work_cleanup_threads::is_idle_thread;
mod work_mode_sync;
mod workspaces_switch;
pub(crate) use workspaces_switch::publish_presentation_snapshot;
pub mod worktree_ops;
pub mod ws;
pub mod zmx_http;

pub(crate) use agent_http::*;
pub(crate) use agent_prompt_search_http::*;
pub use app_state::*;
pub(crate) use background_tasks::*;
pub(crate) use beads_view_http::*;
pub(crate) use board_start_work_target_http::*;
pub(crate) use commit_message_generation::*;
pub(crate) use coordinator_active_sends::{enqueue_active_send, PendingActiveSend};
pub(crate) use coordinator_report_retry::request_report_retry;
pub(crate) use coordinator_runtime::queue_session_chat_prompt;
pub(crate) use coordinator_runtime::republish_session_chat;
pub(crate) use coordinator_runtime::{
    note_thread_resumed_after_limit, pick_start_model, prepare_coordinator_create_params,
    send_to_coordinator, start_orchestrator_role,
};
pub use foreground::*;
use http_dispatch::*;
pub(crate) use http_endpoints::*;
pub(crate) use http_infra::*;
pub(crate) use memory_guard_runtime::{agent_ended_by_kernel, resume_after_memory_stop};
pub(crate) use presentation_delta::*;
pub(crate) use project_paths::*;
pub(crate) use project_picker::{
    add_entry_details, enclosing_repository_root, folder_details,
    handle_project_picker_places_http, invalidate_places_cache, is_network_filesystem,
    note_recent_location, registered_project_paths, visible_project_paths,
};
pub(crate) use route_http::broadcast_workspaces;
use route_http::*;
pub(crate) use route_http::{deduplicate_snapshot_icons, strip_snapshot_icons_to_refs};
pub(crate) use session_remove::{
    note_made_there, note_started, remove_session_row, remove_unstarted_terminal,
};
pub(crate) use session_repair_gate::{
    all_rows_fresh, all_snapshot_sessions_fresh, has_fresh_full_repair,
    has_fresh_full_repair_at_revision, repair_all_sometimes, repair_rows_beside,
    run_due_full_repair_passes, run_due_repair_passes, LIST_REPAIR_WAIT,
};
pub(crate) use session_state_sync::*;
pub(crate) use side_chat_http::{after_side_chat_start, handle_side_chat_http};
use stale_server_takeover::*;
use startup_gate::*;
pub(crate) use telemetry_http::*;
pub(crate) use telemetry_tasks::*;
pub(crate) use title_generation::*;
pub(crate) use typed_operation_http::*;
pub(crate) use worktree_ops::*;
pub(crate) use ws::*;
pub(crate) use zmx_http::*;
