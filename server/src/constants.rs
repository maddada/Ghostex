pub const GXSERVER_PRODUCT: &str = "gxserver";
pub const GXSERVER_PROTOCOL_VERSION: u64 = 1;
pub const GXSERVER_PROTOCOL_HEADER: &str = "x-gxserver-protocol-version";
pub const GXSERVER_LOCAL_API_HOST: &str = "127.0.0.1";
pub const GXSERVER_LOCAL_API_PORT: u16 = 58744;
pub const GXSERVER_DEV_LOCAL_API_PORT_ENV: &str = "GHOSTEX_GXSERVER_DEV_PORT";
pub const GXSERVER_REMOTE_API_HOST: &str = "0.0.0.0";
pub const GXSERVER_REMOTE_API_PORT: u16 = 58745;
pub const GXSERVER_JSON_BODY_LIMIT_BYTES: usize = 1024 * 1024;
/*
CDXC:Clipboard 2026-11-01 DECISION:
User chose a 32 MiB raw image limit after measuring agent image support. saveSessionChatImage carries base64 in JSON, so its 44 MiB body limit includes the 4/3 expansion and envelope headroom; the general RPC limit stays small.
*/
pub const GXSERVER_IMAGE_BODY_LIMIT_BYTES: usize = 44 * 1024 * 1024;
/*
Chat attachments cap at 32 MiB on disk (saveSessionChatAttachment); the same
4/3 base64 inflation plus envelope headroom lands at 44 MiB.
*/
pub const GXSERVER_ATTACHMENT_BODY_LIMIT_BYTES: usize = 44 * 1024 * 1024;
/*
CDXC:Feedback 2026-12-11 WHY:
sendFeedback, feedbackComment and startFeedbackAgent carry up to five 5 MiB
images and three 2 MiB attached files as base64 (about 43 MB), the same 44 MiB
request cap the feedback relay itself enforces; `FeedbackImage::from_params`
and `FeedbackAttachment::from_params` check the count and size of each. Start
Agent once posted under the general 1 MiB cap, so screenshots over about 750 KB
failed with 413 (GitHub issue #253). Supersedes the 2026-10-18 note, which had a
36 MiB cap for images only.
*/
pub const GXSERVER_FEEDBACK_BODY_LIMIT_BYTES: usize = 44 * 1024 * 1024;
/*
CDXC:ServerApi 2026-11-13 WHY:
Phones send request bodies through an SSH port forward, and a forward can stall mid-body: gxserver then waited until the socket closed (up to 326 s in production logs) before answering incompleteRequest. A body that goes this long without a single byte ends as incompleteRequest. The timer restarts with every piece that arrives and there is no total limit, because a total timeout would reject a healthy slow upload (a dictation or a screenshot over a weak link) that keeps sending.
*/
pub const GXSERVER_BODY_IDLE_TIMEOUT_SECS: u64 = 20;
/// The app version (`package.json`), not the placeholder crate version; see `server/build.rs`.
pub const GXSERVER_VERSION: &str = env!("GHOSTEX_BUILD_MARKETING_VERSION");

pub const GXSERVER_CAPABILITIES: &[&str] = &[
    "health",
    "events",
    "localFullApi",
    "remoteLimitedApi",
    "strictProtocolVersion",
    /*
    CDXC:PlatformSupport 2026-08-03:
    Windows shells can outlive or temporarily bundle an older WSL gxserver.
    Advertise the atomic create/start/attach operation explicitly so clients
    select it before sending a request instead of inferring endpoint support
    from a 404 response.
    */
    "atomicWorkspaceTerminalCreate",
    /*
    CDXC:StateSync 2026-07-29-00:00:
    Sidebar V2 hides its settle/snooze affordances against daemons that cannot
    persist the lifecycle. The presentation snapshot carries the machine-scoped
    `capabilities` object clients actually read; these strings keep
    /api/health/server's capability inventory in step for diagnostics.
    */
    "sessionSettlement",
    "sessionSnooze",
    "projectSessionOrder",
    "mutes",
    "oneMainCoordinator",
    /*
    CDXC:Git 2026-07-29-00:00:
    Sidebar V2's card row hides its branch/PR affordances against daemons that
    cannot resolve per-session git state. Same split as the lifecycle flags: the
    presentation snapshot's `capabilities` object is what clients read, this
    string keeps /api/health/server's inventory in step for diagnostics.
    */
    "sessionGitStatus",
    /*
    CDXC:Worktrees 2026-07-29-00:00:
    Sidebar V2 hides "New worktree session…" against daemons that cannot create
    a worktree session atomically. Same split as the flags above: the
    presentation snapshot's `capabilities` object is what clients read, this
    string keeps /api/health/server's inventory in step for diagnostics.
    */
    "worktreeSessions",
    /*
    CDXC:RemoteMachines 2026-08-20:
    A remote machine runs the gxserver package its client installed, so it can
    be older than the client that talks to it. `promptEditor: "code-server"` is
    rejected outright by daemons built before that mode existed, which turned a
    New Terminal click on a remote project into a bare 400. Advertise the mode
    explicitly, exactly like `atomicWorkspaceTerminalCreate`, so clients choose
    the prompt-editor selector this daemon accepts before sending the create.
    */
    "codeServerPromptEditor",
    "browserTcpWebSocketV1",
    /*
    CDXC:SessionNotes 2026-08-24:
    Session notes are keyed by the agent session id and published on the
    presentation snapshot, so a client talking to an older remote daemon must
    be able to tell "this daemon has no notes table" apart from "this session
    has no note" before it offers the Session Note affordances.
    */
    "sessionAgentNotes",
    /*
    CDXC:Coordinators 2026-11-02 WHY:
    A handed-off orchestrator keeps its staged handoff draft for its Chat box
    instead of having it typed into its terminal while `/ghostex-coordinator`
    starts (title_generation/first_input_draft.rs). An older remote daemon types
    it into the terminal on top of the skill line, so a client handing an
    orchestrator off to another computer checks this before it stages a draft
    there, and sends the handoff with the orchestrator's first message instead.
    Only clients from before 2026-12-23 (joined_chat/) still hand one off from a dialog.
    */
    "coordinatorHandoffDraft",
    /*
    CDXC:Spaces 2026-08-27:
    Spaces are the daemon-owned saved sidebar filter. Same split as the flags
    above: the presentation snapshot's `capabilities` object is what clients
    read before offering the Space row and the Spaces context submenu; this
    string keeps /api/health/server's inventory in step for diagnostics.
    */
    "spaces",
    // A paired phone or computer may register its own Easy Connect key here
    // (`/api/registerEasyConnectClientKey`, CDXC:RemotePairing 2026-11-10 in
    // remote_access/paired_devices.rs); older daemons have no such route.
    "easyConnectClientKeys",
    // Terminal -> Native switching with mid-reply queueing and cancellation
    // (`/api/switchSessionCliToAcp`, CDXC:AgentProviders 2026-11-24).
    "nativeModeSwitch",
    // Built-in tunnel sharing for Live pages and localhost ports (`/api/sharing`, CDXC:Sharing 2026-11-24).
    "shareLinks",
    // `/api/sendPageToClaude`: a Live page's Send to Claude (visual_pages/claude_copy.rs).
    "sendPageToClaude",
    // `/api/remoteScreenStart|Stop|Status` and the `/api/remoteScreen/<ticket>/` viewer (CDXC:RemoteScreen
    // 2026-11-26 in remote_screen/). Supported is not on: clients ask `/api/remoteScreenStatus`, whose
    // `enabled` follows this computer's `remoteScreenEnabled` setting.
    "remoteScreen",
    // `/api/remoteScreenSwitch`: Remote screen turned on or off from another of your computers
    // (CDXC:RemoteScreen 2026-12-14 in remote_screen/switch.rs); older daemons have no such route.
    "remoteScreenSwitch",
    // `/api/macPermissions`: what macOS lets Ghostex do on this Mac, for Settings > System > Permissions
    // on another computer and the phone (server/src/mac_permissions.rs); older daemons have no such route.
    ghostex_gx_protocol::mac_permissions::MAC_PERMISSIONS_CAPABILITY,
    // A POST with `x-ghostex-request-once` runs once and every repeat of its key gets that answer,
    // so the CLI may retry a write while gxserver is busy (CDXC:Cli 2026-12-08 in
    // server/server/request_once.rs). Must equal `request_once::REQUEST_ONCE_CAPABILITY`.
    "requestOnce",
    // The `noProjectChatsFolder` setting (CDXC:Projects 2026-12-15 in no_project/project.rs).
    "noProjectChatsFolder",
    // `/api/freefallCommand` and `/api/events?stream=freefall` (CDXC:Freefall 2026-12-21 in
    // freefall/remote.rs): watch Freefall live and send instructions or confirm steps remotely.
    crate::freefall::CAPABILITY_FREEFALL_REMOTE,
];

pub const GXSERVER_MIGRATION_IDS: &[&str] = &[
    "0001_foundation",
    "0002_domain_state",
    "0003_session_sidebar_order",
    "0004_previous_session_history_quality",
    "0005_session_tags",
    "0006_expand_session_tags",
    "0007_expand_session_tags_in_progress_and_type",
    "0008_remove_retired_session_type_tags",
    "0009_remove_legacy_zmux_chat_projects",
    "0010_portless_persistence_model",
    "0011_t3_session_kind",
    "0012_recent_projects",
    "0013_app_user_data",
    "0014_automations",
    "0015_project_visibility",
    "0016_session_settle_snooze_lifecycle",
    "0017_stashed_prompts",
    "0018_global_sidebar_commands",
    "0019_remove_unsupported_session_kinds",
    "0020_delayed_sends",
    "0021_session_chat_queue",
    "0022_stashed_prompt_tags",
    "0023_session_parking",
    "0024_stashed_prompt_tag",
    "0025_session_agent_notes",
    "0026_stashed_prompt_agent_session",
    "0027_tailcat_state",
    "0028_remote_pairing",
    "0029_session_chat_model_selections",
    "0030_session_chat_draft_versions",
    "0031_session_chat_selection_options",
    "0032_session_chat_delivered_drafts",
    "0033_session_chat_draft_recovery",
    "0034_session_chat_startup_sends",
    "0035_notification_feed",
    "0036_custom_session_tags",
    "0037_session_fork_revision",
    "0038_delayed_send_watched_session",
    "0039_session_chat_selection_scope",
    "0040_prune_consumed_draft_recovery",
    "0041_coordinators",
    "0042_coordinator_pending_messages",
    "0043_session_chat_send_requests",
    "0044_session_chat_queued_images",
    "0045_agent_message_deliveries",
    "0046_session_lifecycle_index",
    "0047_session_presentation_kept_index",
    "0048_session_chat_resources",
    "0049_cloud_boxes",
    "0050_coordinator_close_threads",
    "0051_coordinator_remote_threads",
    "0052_coordinator_remote_thread_message",
    "0053_coordinator_remote_thread_activity",
    "0054_work_ticket_titles",
    "0055_coordinator_board",
    "0056_coordinator_board_removed",
    "0057_coordinator_board_answers",
    "0058_coordinator_board_answered",
    "0059_paired_device_api_token",
    "0060_coordinator_board_tag",
    "0061_tailcat_relay",
    "0062_pairing_v2_device_keys",
    "0063_projects_revision",
    "0064_side_chat_index",
    "0065_gbots",
    "0066_gbots_routines",
    "0067_gbots_problems",
    "0068_gbots_day_watch",
    "0069_gbots_bot_keys",
    "0070_gbots_computer",
    "0071_gbots_voice",
    "0072_paired_device_link_keys",
    "0073_paired_device_purpose_keys",
    "0074_coordinator_work_items",
    "0075_coordinator_thread_watch_stamps",
    "0076_sessions_session_id_index",
    "0077_coordinator_thread_idle_rounds",
    "0078_drop_gemini_cli_agent",
    "0079_unpark_done_coordinator_threads",
    "0080_session_chat_queue_version",
    "0081_automation_model_effort",
    "0082_session_chat_first_messages",
    "0083_chat_message_numbers",
    "0084_lead_links",
    "0085_session_handovers",
    "0086_notification_feed_seen_at",
    "0087_session_agent_restarts",
    "0088_coordinator_thread_notes",
    "0089_keep_coordinator_threads_under_coordinator",
    "0090_project_git_remote_cache",
    "0091_lead_links_reported_turn",
    "0092_chat_import_receipts",
    "0093_coordinator_remote_close_threads",
    "0094_coordinator_coming_pages",
    "0095_coordinator_work_items_landed",
    "0096_coordinator_work_requests_archive",
    "0097_coordinator_work_seen_and_parent",
    "0098_coordinator_coming_page_request",
    "0099_agent_reminders",
    "0100_automation_report_to",
    "0101_gbots_face",
    "0102_session_chat_queue_paused",
    "0103_role_handoffs_and_cleanup",
    "0104_project_extra_folders",
    "0105_lead_links_report_marker",
    "0106_session_secret_lines",
    "0107_chat_compactions",
    "0108_subworker_links",
    "0109_agent_changes",
    "0110_finished_workers",
    "0111_gbots_follow_level",
    "0112_cloud_runs",
    "0113_session_identity_index",
    "0114_suggestion_lines",
    "0115_session_chat_queued_suggestions",
    "0116_session_link_scans",
    "0117_session_chat_model_selection_failing_since",
    "0118_achievements",
    "0119_achievement_notices",
    "0120_new_chat_openers",
    "0121_coordinator_moves",
    "0122_session_chat_queue_comes_back",
    "0123_session_inbox_deliveries",
    "0125_inbox_delivery_agent_and_link",
];
