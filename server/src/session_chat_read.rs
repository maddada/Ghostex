use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{
    domain_error_response, read_runtime_text, reading, routed_json, session_observer_key, AppState,
    ReadingLane, RoutedResponse,
};
use crate::session_chat_follower::{
    is_session_chat_followable_session, session_chat_display_agent_for_session,
    session_chat_hook_working,
};
use crate::session_chat_options::{
    cached_session_chat_screen_state, cached_session_chat_terminal_notice, hash_cached_acp_models,
    SessionChatOptionDetector,
};
use crate::storage::open_gxserver_database;
use axum::http::StatusCode;
use serde_json::{json, Map, Value};

/*
CDXC:Mobile 2026-07-31:
Session/transcript state resolved fresh from SQLite plus a change fingerprint
(transcript stat + prompt + lifecycle). The fingerprint lets SSH-only clients
(Ghostex mobile) long-poll readSessionChat instead of subscribing to
/api/events: pass the previous `fingerprint` with `waitMs` and the handler
holds the request until the fingerprint changes or the wait times out.
Transcript path re-resolution can scan agent home directories, so an
unchanged (agent, agentSessionId, agentSessionPath) triple reuses the cached
path while it still exists on disk.
*/
pub(crate) struct SessionChatReadResolution {
    agent: Option<String>,
    /// CDXC:Drafts 2026-08-28: the session's own `agentId`, not the
    /// transcript family `agent` above.
    session_agent_id: Option<String>,
    terminal_agent: Option<String>,
    agent_session_id: Option<String>,
    agent_session_path: Option<String>,
    lifecycle_running: bool,
    /// Agent-hook activity: true while the agent is working on a turn.
    working: bool,
    stored_prompt: Option<String>,
    /// What an approval card says about the level that asked (stop_asking/).
    approval_why: Option<Box<crate::stop_asking::ApprovalWhy>>,
    transcript_path: Option<std::path::PathBuf>,
    /*
    CDXC:SessionChat 2026-08-21: the Ghostex prompt queue and the
    synced composer draft, resolved on the SAME connection the rest of this
    state comes from. Folded into the fingerprint below, without which a mobile
    client — which synthesizes its frames from long-polled reads — would never
    learn that the queue or the draft changed at all.
    */
    queue: crate::session_chat_queue::SessionChatQueueSnapshot,
    /*
    CDXC:Drafts 2026-08-28: the agents this session may still be switched
    to, resolved from the project's agent configuration. `Some` ONLY while the
    session is a draft — its absence is what tells the composer to hide the
    "Agents" section — and folded into the fingerprint below so a long-polling
    client learns about a promotion (or a project agent edit) without a reload.
    */
    available_agents: Option<Value>,
    /*
    CDXC:AgentProviders 2026-09-03: the same-family accounts a PROMPTED session
    can be resumed under, for the composer's "Switch Account" submenu. `None`
    on drafts (they have the agent switcher) and when nothing is compatible.
    In the fingerprint for the same reason `available_agents` is: an SSH-only
    client learns about a project agent edit through the long-polled read.
    */
    switchable_agents: Option<Value>,
    /// The agents this chat can go on with in place, once it has a conversation (`chatAgents`).
    chat_agents: Option<Value>,
    /// The chat can't go to another project or computer (`chatStays`).
    chat_stays: bool,
    /// Whether the session runs on its own login, so the chat offers no account (CDXC:AgentProviders 2026-10-09 in accounts/launch.rs).
    uses_own_login: bool,
    /// The agents turned on in Settings › Agents and installed here
    /// (`crate::agents::enabled_agent_icons`), in the fingerprint so a long-polling phone learns
    /// when one is turned on or off, or installed.
    enabled_agent_icons: Vec<String>,
    /// True when this session is a coordinator worker thread (`Q4772`: hides the Switch to Native chip).
    is_coordinator_thread: bool,
    /// True when this server supports Terminal -> Native switching for this session (false for
    /// AgentBox, detected external sessions, and Claude Cloud / Teleport sessions).
    native_mode_switch_capable: bool,
    pub(crate) fingerprint: String,
}

impl SessionChatReadResolution {
    /// The transcript family and file the chat reads, for readers outside the chat read.
    pub(crate) fn transcript(&self) -> (Option<&str>, Option<&std::path::Path>) {
        (self.agent.as_deref(), self.transcript_path.as_deref())
    }

    /// Whether the agent is working on a turn right now.
    pub(crate) fn working(&self) -> bool {
        self.working
    }
}

/// The session's transcript as the chat reads it (its family and its file), for readers outside
/// this route: `ghostex message show` and the numbering of older messages
/// (chat_message_numbers.rs). Blocking.
pub(crate) fn session_transcript(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<(
    crate::session_chat::SessionChatTranscriptAgent,
    std::path::PathBuf,
)> {
    let resolution = resolve_session_chat_read_state(state, project_id, session_id, None).ok()?;
    let agent =
        crate::session_chat::resolve_session_chat_transcript_agent(resolution.agent.as_deref())?;
    Some((agent, resolution.transcript_path?))
}

/// Warms cold coordinator panels once after a gxserver start (single mutex check once built) and
/// notifies any newly built coordinators (except `skip_republish`, e.g. a sleeping snapshot about
/// to publish itself) so the first chat read or sleeping snapshot after a restart carries
/// `coordinatorThreads` before the supervisor's first tick runs.
pub(crate) fn ensure_coordinator_panels_built_except(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    skip_republish: Option<(&str, &str)>,
) {
    for (project_id, session_id) in
        crate::coordinators::build_missing_coordinator_panels(db, repository)
    {
        if skip_republish != Some((project_id.as_str(), session_id.as_str())) {
            crate::server::republish_session_chat(state, &project_id, &session_id);
        }
        let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
            state,
            db,
            repository,
            &project_id,
            &session_id,
        );
    }
}

pub(crate) fn ensure_coordinator_panels_built(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
) {
    ensure_coordinator_panels_built_except(state, db, repository, None);
}

pub(crate) fn resolve_session_chat_read_state(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    cached: Option<&SessionChatReadResolution>,
) -> Result<SessionChatReadResolution, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError {
            code: "notFound",
            message: "The session no longer exists.".to_string(),
        })?;
    ensure_coordinator_panels_built(state, &db, &repository);
    crate::session_chat_resources::ensure_indexed(state, &db, project_id, session_id);
    let agent = session_chat_display_agent_for_session(&session);
    /*
    CDXC:Drafts 2026-08-28:
    The session's OWN launch agent id, which `agent` above is not: that one is
    the transcript family, so a project custom agent built on Claude reports
    `claude` there and is indistinguishable from Claude itself. The composer's
    agent switcher needs the concrete id to tick the right row and to name the
    agent it is switching away from, and it is the id `/api/switchDraftAgent`
    takes.
    */
    let session_agent_id = session
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let terminal_agent = crate::session_chat_composer::session_chat_composer_agent_id(&session)
        .or_else(|| agent.clone());
    let agent_session_id = read_runtime_text(&session, "agentSessionId");
    let agent_session_path = read_runtime_text(&session, "agentSessionPath");
    let lifecycle_running = is_session_chat_followable_session(&session);
    let working = session_chat_hook_working(&session);
    let stored_prompt = crate::agents::session_chat_prompt_setting(&session);
    let approval_why = stored_prompt
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt)
        .and_then(|prompt| crate::stop_asking::why_of(&state.paths, &session, &prompt));
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db, project_id, session_id,
    )
    .with_resource_index(&db, project_id, session_id);
    // A session with no conversation yet (a draft, a coordinator before Start, an agent that has
    // recorded no prompt) gets the agent list that makes every chat switch it in place rather than
    // hand it over (CDXC:Drafts 2026-11-21 in agents/no_conversation.rs); the account rows below
    // are for a conversation that resumes under another account.
    let no_conversation = crate::agents::session_has_no_conversation(&db, &session);
    let project = repository.get_project(project_id)?;
    let available_agents = project.as_ref().filter(|_| no_conversation).map(|project| {
        let agents = crate::agents::available_draft_agents(project);
        let role = crate::joined_chat::role::Role::of(&db, &session);
        // Ghostex AI's own chat refuses the agents that can't run it (agents/drafts.rs).
        if role.is_chief() {
            role.agents(project, &session, agents)
        } else {
            agents
        }
    });
    let switchable_agents = project
        .as_ref()
        .filter(|_| !no_conversation)
        .and_then(|project| crate::agents::switchable_session_agents_value(project, &session));
    let enabled_agent_icons = project
        .as_ref()
        .map(crate::agents::enabled_agent_icons)
        .unwrap_or_default();
    let uses_own_login = project
        .as_ref()
        .and_then(|project| crate::accounts::launch::account_provider(project, &session))
        .is_some_and(|provider| {
            crate::accounts::launch::session_uses_own_login(provider, &session)
        });
    let is_coordinator_thread = crate::coordinators::read_thread(&db, project_id, session_id)
        .ok()
        .flatten()
        .is_some();
    // An imported chat whose agent history is gone has no agent until its first message hands it
    // over (chat_import/continued.rs), so until then it offers no switch to Native (or Terminal).
    let native_mode_switch_capable = !crate::chat_import::is_read_only_import(&session)
        && crate::acp::channel::session_is_switch_eligible(&session);
    // A continued import between its first message and the agent's first record shows its history.
    // So does a chat whose new agent has not written anything yet (joined_chat/).
    crate::joined_chat::registry::note_session(&session);
    let joined = crate::joined_chat::record::JoinedChat::of_session(&session);
    let starting_history = crate::chat_import::continued::history_while_starting(&session)
        .or_else(|| joined.as_ref().map(|joined| joined.history.clone().into()));
    // The agents a chat with a conversation can continue with, in place. Its own field: a phone
    // that predates it switches an `availableAgents` chat as an empty draft. Empty for a chat that
    // keeps its agent, so a client tells it from a gxserver that can't switch any chat, which
    // sends nothing (gx-chat-core menus/chat_switch.rs `hands_off`).
    let switches = !no_conversation && crate::joined_chat::switch::offered(&db, &session);
    let chat_agents = project
        .as_ref()
        .filter(|_| !no_conversation)
        .map(|project| {
            if switches {
                crate::joined_chat::role::Role::of(&db, &session).agents(
                    project,
                    &session,
                    crate::agents::available_draft_agents(project),
                )
            } else {
                json!([])
            }
        });
    // Its agent can change here, but it can't go to another project or computer.
    let chat_stays = switches && crate::joined_chat::switch::kept_apart(&db, &session).is_some();
    crate::accounts::removed_account::sync_session_if_bound(
        &repository,
        project.as_ref(),
        &session,
    );
    drop(session);
    drop(repository);
    drop(db);

    let transcript_path =
        match crate::session_chat::resolve_session_chat_transcript_agent(agent.as_deref()) {
            None => None,
            Some(transcript_agent) => {
                let cached_path = cached
                    .filter(|previous| {
                        previous.agent == agent
                            && previous.agent_session_id == agent_session_id
                            && previous.agent_session_path == agent_session_path
                    })
                    .and_then(|previous| previous.transcript_path.clone())
                    .filter(|path| {
                        path.is_file() && !crate::codex_rollout_archive::is_superseded_mirror(path)
                    });
                match cached_path {
                    Some(path) => Some(path),
                    None => crate::session_chat::resolve_session_chat_transcript_path(
                        transcript_agent,
                        agent_session_id.as_deref(),
                        agent_session_path.as_deref(),
                    )
                    .or(starting_history),
                }
            }
        };
    if let (Some(_), Some(path)) = (joined.as_ref(), transcript_path.as_deref()) {
        crate::joined_chat::registry::note_file(project_id, session_id, path);
    }

    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    agent.hash(&mut hasher);
    // CDXC:Drafts 2026-08-28: a switch between two agents of the SAME
    // transcript family moves only this value, and the composer has to follow it.
    session_agent_id.hash(&mut hasher);
    terminal_agent.hash(&mut hasher);
    if crate::acp::family_options::is_acp_option_agent(agent.as_deref()) {
        hash_cached_acp_models(state, project_id, session_id, &mut hasher);
    }
    agent_session_id.hash(&mut hasher);
    stored_prompt.hash(&mut hasher);
    // Hashed only when set, so a chat without one keeps its fingerprint.
    if let Some(why) = &approval_why {
        why.hash(&mut hasher);
    }
    lifecycle_running.hash(&mut hasher);
    // Long-pollers must wake on a working↔idle flip: it is the only way an
    // SSH-only client learns the spinner started.
    working.hash(&mut hasher);
    match transcript_path.as_deref() {
        Some(path) => {
            path.hash(&mut hasher);
            if let Ok(metadata) = std::fs::metadata(path) {
                metadata.len().hash(&mut hasher);
                if let Ok(modified) = metadata.modified() {
                    if let Ok(elapsed) = modified.duration_since(std::time::UNIX_EPOCH) {
                        elapsed.as_millis().hash(&mut hasher);
                    }
                }
            }
        }
        None => {
            0u8.hash(&mut hasher);
        }
    }
    /*
    CDXC:AgentScreenDetection 2026-08-19:
    CACHED notice identity only — kind plus the human text, never `detectedAt`
    and never the raw screen (both churn every probe). This loop runs every
    500ms per long-poller, so it reads the detector cache and the watchdog map
    and NOTHING else: a detection here would spawn a process per tick. Cost of
    that discipline: an SSH-only client can learn about a new SCREEN notice one
    poll cycle (≤20s) late, when the next probe refreshes the cache.
    */
    match cached_session_chat_terminal_notice(state, project_id, session_id) {
        Some(notice) => {
            notice.identity().hash(&mut hasher);
            // The every-account-full wait changes the card's words without changing what the screen says.
            notice
                .account_wait
                .as_ref()
                .map(Value::to_string)
                .hash(&mut hasher);
            notice
                .quota_wait
                .as_ref()
                .map(Value::to_string)
                .hash(&mut hasher);
        }
        None => 0u8.hash(&mut hasher),
    }
    if !lifecycle_running {
        if let Some(notice) = crate::accounts::long_token::night_cover::card(project_id, session_id)
            .or_else(|| crate::accounts::removed_account::card(project_id, session_id))
            .or_else(|| crate::accounts::next_model::asleep_card(project_id, session_id))
        {
            notice.identity().hash(&mut hasher);
        }
    }
    /*
    CDXC:SessionChat 2026-08-23:
    Ids only, and in-memory only — this term must wake an SSH-only long-poller
    when Ghostex renames its session out from under it, without costing the
    500ms loop a spawn or a query.
    */
    crate::session_chat_app_command::session_chat_app_commands_identity(project_id, session_id)
        .hash(&mut hasher);
    // Same discipline: the returned prompt's id wakes a long-poller so it can
    // put the text back into its composer.
    crate::session_chat_returned_prompt::session_chat_returned_prompt_identity(
        project_id, session_id,
    )
    .hash(&mut hasher);
    // Same discipline: a secret request card opening or closing wakes the long-poller.
    crate::secret_requests::secret_requests_identity(project_id, session_id).hash(&mut hasher);
    crate::owner_asks::owner_asks_identity(project_id, session_id).hash(&mut hasher);
    crate::session_snoozed_waits::snoozed_waits_identity(project_id, session_id).hash(&mut hasher);
    crate::kept_commands::identity(project_id, session_id).hash(&mut hasher);
    // A Needs you to-do opening or closing too (session_needs_you/).
    crate::session_needs_you::needs_you_identity(project_id, session_id).hash(&mut hasher);
    // Coordinator panel (`coordinatorThreads`, including work-item asks, threads and relayed
    // cards) and ordinary session work items (`sessionWork`), plus the per-session Inbox mutation
    // version — all in-memory O(1) digests so SSH long-polling phones wake immediately on any
    // waiting question or answer even while the coordinator sleeps (GitHub #3525).
    crate::coordinators::panel_fingerprint_digest(&(
        project_id.to_string(),
        session_id.to_string(),
    ))
    .hash(&mut hasher);
    crate::coordinators::session_work_fingerprint_digest(project_id, session_id).hash(&mut hasher);
    queue.inbox_version.hash(&mut hasher);
    // Autopilot's line on the waiting card and its "Autopilot did" rows (autopilot/card.rs).
    crate::autopilot::card::identity(project_id, session_id).hash(&mut hasher);
    /*
    CDXC:AgentScreenDetection 2026-08-22:
    The progress row DOES hash its numbers, unlike the notice above. A notice
    that says the same thing must not churn the fingerprint; a progress bar that
    moved is the only reason to re-read at all, and an SSH-only client with no
    event socket would otherwise watch a frozen bar for the whole compaction.
    Still cache-only: no detection, no spawn, on this 500ms loop.
    */
    let screen = cached_session_chat_screen_state(state, project_id, session_id);
    // An agent gone with no notice saying so wakes a long-poller (a phone over SSH), which reads
    // it from the result; hashed only when set, so a running agent keeps the fingerprint it had.
    if screen.agent_gone {
        screen.agent_gone.hash(&mut hasher);
    }
    match screen.activity {
        Some(activity) => {
            activity.kind.hash(&mut hasher);
            activity.percent.hash(&mut hasher);
            activity.elapsed_seconds.hash(&mut hasher);
        }
        None => 0u8.hash(&mut hasher),
    }
    // CDXC:SessionStatus 2026-09-10 WHY:
    // Long-poll clients must see idle/resumed and unavailable transitions even when the lead transcript and child progress text are unchanged. Renew the observation lease on a coarse cadence without hashing the ticking elapsed clocks.
    match screen.fleet {
        Some(fleet) => {
            fleet.stale.hash(&mut hasher);
            crate::session_chat_fleet_transcript::parse_time(&fleet.detected_at)
                .map(|at| at / 15_000)
                .hash(&mut hasher);
            for agent in &fleet.agents {
                agent.id.hash(&mut hasher);
                agent.started_at.hash(&mut hasher);
                agent.working.hash(&mut hasher);
                agent.name.hash(&mut hasher);
                agent.model.hash(&mut hasher);
                agent.effort.hash(&mut hasher);
                agent.task.hash(&mut hasher);
                agent.tokens.hash(&mut hasher);
                agent.nested.hash(&mut hasher);
            }
        }
        None => 0u8.hash(&mut hasher),
    }
    // CDXC:SessionChat 2026-09-03: every task's id, subject and
    // status. A status flip is what wakes a long poller; there are no clocks.
    // CDXC:SessionChat 2026-10-22: a workflow agent starting or finishing wakes a long poller.
    match screen.workflows {
        Some(workflows) => workflows.to_value().to_string().hash(&mut hasher),
        None => 0u8.hash(&mut hasher),
    }
    match screen.tasks {
        Some(tasks) => {
            for task in &tasks.tasks {
                task.id.hash(&mut hasher);
                task.subject.hash(&mut hasher);
                task.status.hash(&mut hasher);
                task.blocked_by.hash(&mut hasher);
            }
        }
        None => 0u8.hash(&mut hasher),
    }
    screen
        .prompt
        .as_ref()
        .and_then(|prompt| serde_json::to_string(prompt).ok())
        .hash(&mut hasher);
    /*
    CDXC:SessionChat 2026-08-21:
    Queue revision + draft updatedAt. This is load-bearing for Ghostex mobile:
    it has no /api/events socket and rebuilds its frames from long-polled
    readSessionChat results, so a queue or draft change that does not move the
    fingerprint is a change the phone never sees. Already-materialised rows —
    no extra query, no extra connection.
    */
    queue.revision().hash(&mut hasher);
    /*
    CDXC:Drafts 2026-08-28:
    Already-materialised value, no extra query. It has to be in the fingerprint
    because an SSH-only client rebuilds its frames from long-polled reads: the
    field going away is how it learns the draft was promoted and the "Agents"
    section must disappear.
    */
    available_agents
        .as_ref()
        .map(Value::to_string)
        .hash(&mut hasher);
    switchable_agents
        .as_ref()
        .map(Value::to_string)
        .hash(&mut hasher);
    // Hashed only when set, so an ordinary session keeps the fingerprint it had.
    if let Some(joined) = joined.as_ref() {
        (&joined.history, joined.history_bytes, &joined.divider).hash(&mut hasher);
    }
    if let Some(agents) = chat_agents.as_ref() {
        agents.to_string().hash(&mut hasher);
        chat_stays.hash(&mut hasher);
    }
    if uses_own_login {
        uses_own_login.hash(&mut hasher);
    }
    enabled_agent_icons.hash(&mut hasher);
    // A chat's view pick (session_chat_view.rs), in memory: a pick made on another device wakes a
    // phone's long poll. Hashed only when set, so a chat without one keeps its fingerprint.
    if let Some(pick) =
        crate::session_chat_view::fingerprint_part(&state.paths, project_id, session_id)
    {
        pick.hash(&mut hasher);
    }
    let fingerprint = format!("{:016x}", hasher.finish());

    Ok(SessionChatReadResolution {
        agent,
        session_agent_id,
        terminal_agent,
        agent_session_id,
        agent_session_path,
        lifecycle_running,
        working,
        stored_prompt,
        approval_why,
        transcript_path,
        queue,
        available_agents,
        switchable_agents,
        chat_agents,
        chat_stays,
        uses_own_login,
        enabled_agent_icons,
        is_coordinator_thread,
        native_mode_switch_capable,
        fingerprint,
    })
}

/*
CDXC:SessionChat 2026-07-31:
Read-path endpoint: reverse tail read of the resolved transcript. A missing
transcript on a RUNNING session reports status "starting" (never an error) —
the agent CLI can take seconds to minutes to flush its first JSONL line, and
the follower's resolve-poll keeps looking. epoch/seq mirror the live follower
stream when one exists so clients can order this read against frames.
*/
/// Whether `caller` is a real chat viewer whose `/api/readSessionChat` call may materialize inline
/// transcript pictures into `<data>/i/`.
///
/// CDXC:SessionChat 2026-12-29 DECISION:
/// GitHub #2871: only save inline screenshots when a person actually opens the chat (desktop, web,
/// paired phone, second computer via owner/tunnel auth, or Collab guest). Agents (`Session`,
/// `LocalAgent` carrying `X-Ghostex-Caller-Session`), connected-computer peer relays (`Peer`),
/// extensions, and unauthenticated callers never write `<data>/i/` copies.
pub(crate) fn caller_may_save_pictures(caller: &crate::security::Principal) -> bool {
    caller.is_users_own_caller() || matches!(caller, crate::security::Principal::Guest { .. })
}

pub(crate) fn decode_pictures_for_read(
    caller_may_save: bool,
    params: &Map<String, Value>,
    limit: usize,
) -> crate::session_chat::DecodePictures {
    if limit == 0 {
        crate::session_chat::DecodePictures::Skip
    } else if !caller_may_save || params.get("omitPictures").and_then(Value::as_bool) == Some(true)
    {
        // Non-viewer reads (CLI `read-session-chat`, coordinators, Voice, peer relays, agent panes)
        // never create new `<data>/i/` files, but still resolve paths of already-saved pictures so
        // agents can open screenshots from opened or earlier chats.
        crate::session_chat::DecodePictures::ExistingOnly
    } else {
        crate::session_chat::DecodePictures::Save
    }
}

/// The session's rows, on threads no hung call can hold (server/reading_lane.rs).
async fn read_rows(
    work: impl FnOnce() -> Result<SessionChatReadResolution, DomainStateError> + Send + 'static,
) -> Result<SessionChatReadResolution, DomainStateError> {
    reading(ReadingLane::Rows, work).await.unwrap_or_else(|| {
        Err(DomainStateError::corrupt_state(
            "The chat could not be read.",
        ))
    })
}

/// `owner_view` is false for a reader who cannot answer secret requests (a Collab guest).
/// `sign_in_link` is true only for callers the server counts as the user's own, the readers that
/// get a chat's sign-in page address and sign-in id (Q216).
/// `allow_saving_pictures` is true only for opened chat views (see [`caller_may_save_pictures`]).
/// `guest` is true only for a Collab guest, whose sign-in card names no account; agents and connected
/// computers have no `owner_view` either, and read the card as it is.
#[crate::one_copy]
pub(crate) async fn handle_read_session_chat_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    owner_view: bool,
    sign_in_link: bool,
    allow_saving_pictures: bool,
    guest: bool,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if project_id.is_empty() || session_id.is_empty() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "invalidParams",
                message: "readSessionChat requires projectId and sessionId.".to_string(),
            },
        );
    }
    let limit = params
        .get("limit")
        .and_then(Value::as_i64)
        .map(|value| value.clamp(0, crate::session_chat::SESSION_CHAT_MAX_LIMIT as i64) as usize)
        .unwrap_or(crate::session_chat::SESSION_CHAT_INITIAL_LIMIT);
    let pictures = decode_pictures_for_read(allow_saving_pictures, &params, limit);
    let before_offset = params.get("beforeOffset").and_then(Value::as_u64);
    if params.contains_key("subagent") {
        return crate::session_chat_subagent::handle_read_subagent(
            state,
            endpoint_path,
            request_id,
            &project_id,
            &session_id,
            params
                .get("subagent")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            limit,
            before_offset,
            pictures,
        )
        .await;
    }
    let wait_ms = params
        .get("waitMs")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, 30_000) as u64;
    let last_fingerprint = params
        .get("fingerprint")
        .and_then(Value::as_str)
        .map(str::to_string);

    // CDXC:SessionChat 2026-12-05 WHY:
    // The session's rows are read off the async threads (`read_rows`), here, in the long
    // poll below and for `current_working`: SQLite waits up to seconds on a locked database, and
    // after a restart every open chat reads at once, which with a slow Git read beside it left
    // gxserver answering nothing for 30 s and more on a MacBook short on memory (2026-12-05).
    let read_state = state.clone();
    let read_project_id = project_id.clone();
    let read_session_id = session_id.clone();
    let mut resolution = match read_rows(move || {
        resolve_session_chat_read_state(&read_state, &read_project_id, &read_session_id, None)
    })
    .await
    {
        Ok(resolution) => resolution,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // CDXC:SessionChat 2026-09-16 WHY:
    // A live read collapses older turns (see `collapse_snapshot_messages`); `historyMode: "detail"` without a cursor keeps the verbatim tail for the CLI and agents that read a transcript's rows.
    let history_mode = params.get("historyMode").and_then(Value::as_str);
    let verbatim_tail = history_mode == Some("detail") && before_offset.is_none();
    if let Some(mode) = history_mode.filter(|_| !verbatim_tail) {
        if !matches!(mode, "turns" | "detail") {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "historyMode must be turns or detail.".to_string(),
                },
            );
        }
        let history_agent =
            crate::session_chat::resolve_session_chat_transcript_agent(resolution.agent.as_deref());
        let path = resolution.transcript_path.clone();
        let detail = mode == "detail";
        let preserve = params
            .get("preserveNewest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let history_project = project_id.clone();
        let history_session = session_id.clone();
        // CDXC:SessionChat 2026-09-24 DECISION:
        // The user asked that reading a whole thread not need a live read first, so a history read without a cursor starts at the transcript's end (the newest turn).
        let history = reading(ReadingLane::Transcripts, move || {
            match (history_agent, path) {
                (Some(agent), Some(path)) => {
                    crate::session_chat_history::read_history_with_pictures(
                        agent,
                        &path,
                        match before_offset {
                            Some(before) => before,
                            None => std::fs::metadata(&path)?.len(),
                        },
                        limit,
                        detail,
                        preserve,
                        &history_project,
                        &history_session,
                        pictures,
                    )
                }
                _ => Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "The session transcript is unavailable.",
                )),
            }
        })
        .await;
        return match history {
            Some(Ok(mut value)) => {
                if let Some(page) = value.as_object_mut() {
                    crate::session_chat_mention_paths::annotate_result(
                        page,
                        &project_id,
                        &session_id,
                    );
                    crate::chat_compactions::annotate_result(page, &project_id, &session_id);
                    crate::chat_message_numbers::annotate_result_async(
                        page,
                        &project_id,
                        &session_id,
                    )
                    .await;
                }
                routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, value),
                )
            }
            outcome => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: match outcome {
                        Some(Err(error)) => error.to_string(),
                        _ => "The session transcript could not be read.".to_string(),
                    },
                },
            ),
        };
    }
    // Long-poll: hold while nothing observable changed, then fall through to
    // the normal read. A vanished session surfaces as the notFound error the
    // immediate read would have produced.
    if wait_ms > 0 {
        if let Some(last_fingerprint) = last_fingerprint.as_deref() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
            while resolution.fingerprint == last_fingerprint && std::time::Instant::now() < deadline
            {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let poll_state = state.clone();
                let poll_project_id = project_id.clone();
                let poll_session_id = session_id.clone();
                let prev_resolution = resolution;
                resolution = match read_rows(move || {
                    resolve_session_chat_read_state(
                        &poll_state,
                        &poll_project_id,
                        &poll_session_id,
                        Some(&prev_resolution),
                    )
                })
                .await
                {
                    Ok(resolution) => resolution,
                    Err(error) => return domain_error_response(endpoint_path, request_id, error),
                };
            }
        }
    }
    let SessionChatReadResolution {
        agent,
        session_agent_id,
        terminal_agent,
        agent_session_id,
        agent_session_path,
        lifecycle_running,
        mut working,
        stored_prompt,
        approval_why,
        transcript_path,
        queue,
        available_agents,
        switchable_agents,
        chat_agents,
        chat_stays,
        uses_own_login,
        enabled_agent_icons,
        is_coordinator_thread,
        native_mode_switch_capable,
        fingerprint,
    } = resolution;

    let stream_position = || {
        state
            .session_chat_followers
            .lock()
            .ok()
            .and_then(|followers| {
                followers
                    .get(&session_observer_key(&project_id, &session_id))
                    .map(|entry| entry.stream.current())
            })
            .unwrap_or((0, 0))
    };

    let mut result = Map::new();
    result.insert("fingerprint".to_string(), json!(fingerprint));
    result.insert("working".to_string(), json!(working));
    // Capability probe for clients that must also speak to older daemons whose
    // tail reader could compute `hasMore` before released queue rows were
    // removed. Current readers guarantee the flag describes the filtered page.
    result.insert("hasMoreExact".to_string(), json!(true));
    /*
    CDXC:SessionChat 2026-08-21:
    `queue` is written on EVERY readSessionChat answer, including the early
    "unsupported"/"starting" returns below, because its presence — even as an
    empty array — is the capability probe a client uses to decide whether to
    show queue controls at all. `draft` rides along only when the server holds
    one: an omitted draft means unchanged, never cleared.
    */
    queue.insert_into(&mut result);
    /*
    CDXC:Drafts 2026-08-28:
    Written on EVERY answer for a draft, including the early "unsupported" /
    "starting" returns below — a draft's CLI is usually still booting, which is
    exactly when the user reaches for the agent switcher. Absent on a promoted
    session: the agent is fixed once its first prompt has landed.
    */
    if let Some(available_agents) = available_agents.clone() {
        result.insert("availableAgents".to_string(), available_agents);
    }
    if let Some(switchable_agents) = switchable_agents.clone() {
        result.insert("switchableAgents".to_string(), switchable_agents);
    }
    if let Some(chat_agents) = chat_agents {
        result.insert("chatAgents".to_string(), chat_agents);
        result.insert("chatStays".to_string(), json!(chat_stays));
    }
    // On every answer, so a client tells "this daemon says no" from an older daemon that never sends it.
    result.insert("usesOwnLogin".to_string(), json!(uses_own_login));
    // Rides every read, so the model menu on every client (the phone included) hides the tabs of
    // agents that are off.
    result.insert("enabledAgentIcons".to_string(), json!(enabled_agent_icons));
    // One read of the shared settings file feeds all chat-read switches and look options.
    let settings = crate::session_chat_catch_up::read_settings_arc(&state.paths);
    let setting_bool = |key: &str| settings.get(key).and_then(Value::as_bool).unwrap_or(false);
    let setting_number = |key: &str| settings.get(key).and_then(Value::as_f64);
    // The Catch me up switch rides every read, so a client without the settings file (the phone) learns it too.
    result.insert("catchUp".to_string(), json!(setting_bool("chatCatchMeUp")));
    // The chat's view pick rides every read, so each device opens the chat in the view picked last
    // on any of them (session_chat_view.rs).
    crate::session_chat_view::insert_into(&mut result, &state.paths, &project_id, &session_id);
    // The Session details panel is always on since 2026-11-27 (no longer an extension); the key
    // stays because older phones and chat cores read it.
    result.insert("sessionDetails".to_string(), json!(true));
    // The Send when you pick an answer switch rides every read too, so the phone follows the computer's value.
    result.insert(
        "sendOnPick".to_string(),
        json!(setting_bool("chatSendOnPick")),
    );
    // The Branch changed card switch rides every read too, so the phone and the web follow the
    // computer's value (gx-chat-core `extras/composer_cards.rs`).
    result.insert(
        "branchChangedCard".to_string(),
        json!(setting_bool("chatBranchChangedCard")),
    );
    // Varied thinking words rides every read too, so the phone's working strip says Thinking or the
    // stint's word as the computer does (gx-chat-core `extras/working_strip.rs`).
    result.insert(
        "variedWorkingWords".to_string(),
        json!(setting_bool("chatVariedWorkingWords")),
    );
    // The Inbox reply arrow setting rides every read too, so the phone's reply arrow goes where the
    // computer's does.
    result.insert(
        "inboxReplyInChat".to_string(),
        json!(settings.get("chatInboxReplyArrow").and_then(Value::as_str) == Some("chat")),
    );
    // Tapping an answer rides every read too: the phone follows the computer's value, and only a
    // gxserver that writes it queues what stood in the chat box already paused, so with an older one
    // a tapped answer is sent (gx-chat-core `questions/box_answers.rs`).
    result.insert(
        "answerTapInChat".to_string(),
        json!(settings.get("chatAnswerTap").and_then(Value::as_str) == Some("chat")),
    );
    // Picking a model rides every read too, so the phone's model picker makes a pick the default
    // or keeps it to this chat as the computer's does. Older phones ignore the field.
    result.insert(
        "modelPicksSessionOnly".to_string(),
        json!(settings.get("chatModelPickScope").and_then(Value::as_str) == Some("session")),
    );
    // The phone reads the computer's answer delivery choice from this optional field; older
    // clients ignore it, and an older daemon leaves the core's default (normal send) in place.
    result.insert(
        "answersWaitForIdle".to_string(),
        json!(setting_bool("chatAnswersWaitForIdle")),
    );
    // Off, so a phone on a chat core older than CDXC:Coordinators 2026-12-22 (packages/gx-chat-core/src/menus/orchestrator_effort.rs) keeps hiding the levels a coordinator can't use. Newer clients dim them and don't read it.
    result.insert("allOrchestratorEfforts".to_string(), json!(false));
    // Handover heading color strength rides every read too, so the phone draws the computer's
    // strength (CDXC:MarkedHandovers 2026-10-20 in packages/gx-chat-core/src/transcript/marked_sections.rs).
    result.insert(
        "markedHeadingStrength".to_string(),
        json!(setting_number("markedHandoversHeadingStrength").unwrap_or(30.0)),
    );
    // Text strength rides every read too, so the phone draws the computer's strength
    // (CDXC:SessionChat 2026-10-31 in packages/gx-chat-core/src/transcript/text_strength.rs).
    result.insert(
        "chatTextStrength".to_string(),
        json!(setting_number("sessionChatTextStrengthPercent").unwrap_or(0.0)),
    );
    // The chat look rides every read too, so the phone draws the computer's look; an unset key is
    // sent as its default, so switching back to Default reaches the phone
    // (CDXC:SessionChat 2026-11-07 in packages/gx-chat-core/src/transcript/chat_look.rs).
    let look_option = |key: &str| {
        Some(
            settings
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_string(),
        )
    };
    result.insert(
        "chatLook".to_string(),
        json!(ghostex_gx_protocol::ChatLookSettings {
            message_layout: look_option("chatMessageLayout"),
            user_style: look_option("chatUserMessageStyle"),
            // Agent work Reduced and Quiet are retired (Q2773, Q2774): Default, so a phone that
            // still draws them goes back to Default.
            agent_work: Some("default".to_string()),
            // CDXC:SessionChat 2026-11-27 DECISION: user, of Status line in the chat: "remove this
            // setting please i dont like it". The setting is gone and everyone keeps its default:
            // the working line stays above the chat box. Sent as false so a phone that still has
            // the field draws it there too.
            status_in_transcript: Some(false),
            spacing: look_option("chatMessageSpacing"),
            agent_bubble: Some(
                settings
                    .get("chatAgentReplyBubble")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
            sender_names: Some(
                settings
                    .get("chatShowMessageSender")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        }),
    );
    // The quiet lines' setting rides every read too (CDXC:SessionChat 2026-11-11 in
    // packages/gx-chat-core/src/transcript/quiet_view.rs `apply_from_read`). A phone from before
    // 2026-12-30 folds the work between replies only where `coordinators` and `chats` say so.
    result.insert(
        "quietView".to_string(),
        json!(ghostex_gx_protocol::ChatQuietViewSettings {
            coordinators: Some(true),
            chats: Some(true),
            expand_last: Some(
                settings
                    .get("chatQuietViewExpandLast")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        }),
    );
    // The desktop's status line pins ride every read too, so the phone draws the line this
    // computer's chat shows (CDXC:SessionChat 2026-11-12 in
    // packages/gx-chat-core/src/menus/context/computer_pins.rs); a computer with no desktop chat
    // storage sends none.
    if let Some(pins) = crate::session_chat_status_line::status_line_pins(&state.paths) {
        result.insert("statusLinePins".to_string(), json!(pins));
    }
    // Offer to compact before sending (Q4396) and the size it starts at ride every read so web and
    // phone follow this computer's settings; older clients ignore the optional fields.
    result.insert(
        "offerCompactBeforeSending".to_string(),
        json!(settings
            .get(crate::agents::claude_idle_compaction::OFFER_COMPACT_BEFORE_SENDING_SETTING)
            .and_then(Value::as_bool)
            .unwrap_or(true)),
    );
    result.insert(
        "compactBeforeSendingAbove".to_string(),
        json!(
            crate::agents::claude_idle_compaction::compact_before_sending_above(Some(
                settings.as_ref()
            ))
        ),
    );
    // Which automatic compactions are on, so a compaction's row can turn its own off
    // (chat_compactions.rs).
    result.insert(
        "automaticCompactions".to_string(),
        json!(crate::chat_compactions::switches(Some(settings.as_ref()))),
    );
    // What a phone from before Automatic (2026-12-22) asks at.
    let compact_above = crate::agents::claude_idle_compaction::ClaudeCompaction::from_settings(
        Some(settings.as_ref()),
    )
    .min_tokens;
    result.insert("compactChatsAbove".to_string(), json!(compact_above));
    // The compact card's last pick, which its countdown runs (CDXC:SessionChat 2026-12-22 at
    // `PICKED_COMPACT` in packages/gx-chat-core/src/composer/compact_prompt.rs, where "compact" is an
    // older Ghostex's value); absent before the first pick.
    if let Some(choice) = settings
        .get("compactBeforeSendingChoice")
        .and_then(Value::as_str)
        .filter(|choice| matches!(*choice, "compact-picked" | "compact" | "send"))
    {
        result.insert("compactBeforeSendingChoice".to_string(), json!(choice));
    }
    // What the Mode list and an approval card say about deletes before Skip permissions.
    result.insert(
        "deletesChecked".to_string(),
        json!(crate::acp::delete_check::delete_check_active()),
    );
    // Terminal -> Native switch capability and per-agent state (`Q4768`–`Q4772`): additive fields
    // ignored by older clients (11.2.1+ phones), and absent on older remote servers so clients
    // hide the offer quietly there.
    result.insert(
        "nativeModeSwitchCapable".to_string(),
        json!(native_mode_switch_capable),
    );
    result.insert(
        "isCoordinatorThread".to_string(),
        json!(is_coordinator_thread),
    );
    if let Some(family) = terminal_agent
        .as_deref()
        .and_then(crate::acp::canonical_native_family)
        .or_else(|| {
            session_agent_id
                .as_deref()
                .and_then(crate::acp::canonical_native_family)
        })
        .or_else(|| {
            agent
                .as_deref()
                .and_then(crate::acp::canonical_native_family)
        })
    {
        let settings_map = settings.as_object();
        result.insert(
            "nativeDefaultForAgent".to_string(),
            json!(settings_map.is_some_and(|map| crate::acp::agent_acp_enabled(map, family))),
        );
        result.insert(
            "nativeSwitchDismissed".to_string(),
            json!(settings_map.is_some_and(|map| {
                crate::acp::dismissed_native_switch_families(map).contains(&family)
            })),
        );
        let overrides =
            settings_map.and_then(ghostex_settings_catalog::agents_in_terminal::view_overrides);
        let interface_pref = session_agent_id
            .as_deref()
            .and_then(|id| overrides.and_then(|m| m.get(id)).and_then(Value::as_str))
            .or_else(|| {
                overrides
                    .and_then(|m| m.get(family))
                    .and_then(Value::as_str)
            })
            .or_else(|| {
                settings_map.and_then(ghostex_settings_catalog::agents_in_terminal::default_view)
            })
            .unwrap_or("chat");
        result.insert(
            "preferredChatFirst".to_string(),
            json!(!interface_pref.eq_ignore_ascii_case("terminal")),
        );
    }
    if let Some(session_agent_id) = session_agent_id.as_deref() {
        result.insert("sessionAgentId".to_string(), json!(session_agent_id));
    }
    if let Some(agent) = agent.as_deref() {
        result.insert("agent".to_string(), json!(agent));
    }
    if let Some(agent_session_id) = agent_session_id.as_deref() {
        result.insert("agentSessionId".to_string(), json!(agent_session_id));
    }
    // CDXC:Coordinators 2026-09-30 WHY: outside the running gate, because a sleeping coordinator's threads keep working and its panel must still show them.
    crate::coordinators::insert_coordinator_threads_for_read(&mut result, &project_id, &session_id);
    crate::side_chats::insert_side_chats(&mut result, &project_id, &session_id);
    crate::secret_requests::insert_secret_requests(
        &mut result,
        &project_id,
        &session_id,
        owner_view,
    );
    crate::session_snoozed_waits::insert_snoozed_waits(&mut result, &project_id, &session_id);
    crate::owner_asks::insert_owner_asks(&mut result, &project_id, &session_id, owner_view);
    crate::session_needs_you::insert_needs_you(&mut result, &project_id, &session_id);
    crate::session_branch_change::insert_branch_change(&mut result, &project_id, &session_id);
    crate::coordinators::insert_relayed_answers(&mut result, &project_id, &session_id);
    crate::autopilot::insert_chat_autopilot(&mut result, &project_id, &session_id);
    crate::collab_shim::insert_chat_collab(&mut result, &project_id, &session_id);
    crate::agent_message_deliveries::insert_agent_message_deliveries(
        &mut result,
        &project_id,
        &session_id,
        crate::agent_message_deliveries::DeliveriesFrame::Whole,
    );
    let mut screen_prompt = None;
    /*
    The pills' "what is the agent ACTUALLY running" value. Structured
    transcript metadata fills values absent from the terminal footer. Read
    through the 5s cache, so a mobile long-poll loop or a paced follow-up read
    is free; a session that is not running (or whose agent has no table) never
    spawns anything and simply omits the field.
    */
    if lifecycle_running {
        /*
        CDXC:AgentScreenDetection 2026-08-24:
        Bounded exactly like the follower's seed probe
        (CDXC:AgentScreenDetection), with the same value, for the same
        reason: the capture's own socket read timeout is 5s, so a daemon that
        accepts the connection and never answers would hold the transcript
        answer hostage for it. The transcript is the product of this endpoint;
        the screen-derived fields below are decoration, and the client contract
        already treats every one of them as omissible.

        Missing the deadline is not an error and nothing is cancelled or left
        half-written: `detect` does its work in `spawn_blocking`, taking the
        shared cache lock only inside that closure, so abandoning the join
        handle simply lets the probe finish in the background and warm the 5s
        cache for the next read. A timed-out detection reads as the empty one,
        which omits `selectedOptions`, `terminalActivity`, `agentFleet` and
        `screenProbed` alike — the last one deliberately, since detection did
        not settle and "still pending" is the honest answer. The watchdog
        notice merge below still runs on its own cached inputs.
        */
        // CDXC:AgentProviders 2026-10-07 WHY: a missed deadline answers with the last settled
        // reading, however old, instead of none. Leaving it out drew the loading skeleton over a
        // chat whose model gxserver knew seconds earlier (a reopened Cursor chat sat 3.6s on it).
        // CDXC:SessionChat 2026-11-08 WHY: GitHub #502: of two new Claude threads on a headless
        // Linux computer, both at "Trust this folder?", one could not be opened in chat mode. A
        // session that has not reported its conversation gets into chat only when this read
        // carries its screen's notice (the desktop's `probe_agents_chat_notice_admission`), and
        // nothing had read that unfollowed screen before, so a capture slower than half a second
        // answered with no notice and the click was refused. Such a session has no transcript to
        // show yet, so its read waits for the screen longer; a session with a conversation keeps
        // the short wait.
        let detector = SessionChatOptionDetector::new(state);
        let detection_deadline = if agent_session_id.is_none() {
            crate::session_chat::STARTING_SESSION_DETECTION_DEADLINE
        } else {
            crate::session_chat::SEED_OPTION_DETECTION_DEADLINE
        };
        // CDXC:SessionChat 2026-11-08 WHY:
        // User: "scroll up a lot in this long chat we're in and then click on the Needs you question pill and it takes like 5 seconds before it jumps to it". Every read waited for the screen probe, which on a running agent took the whole half-second deadline, so each older page and each jump paid it before the transcript was even read. A page of history (`beforeOffset`) shows rows, not the screen: it answers with the last settled reading at once, exactly as a read whose probe missed the deadline does, and only the live tail read waits for the screen.
        let probe = async {
            if before_offset.is_some() {
                return Err(());
            }
            tokio::time::timeout(
                detection_deadline,
                detector.detect(&project_id, &session_id, terminal_agent.as_deref(), false),
            )
            .await
            .map_err(|_| ())
        };
        let detection = match probe.await {
            Ok(detection) => detection,
            Err(()) => {
                let mut cached = detector.cached(&project_id, &session_id);
                if cached.options.is_none() {
                    // Nothing cached yet (the first read after a gxserver start): the launch
                    // flags and the session's last reading are on disk.
                    let paths = state.paths.clone();
                    let server_id = state.metadata.server_id.clone();
                    let hook_state_directory =
                        crate::session_chat_options::session_chat_hook_state_directory(
                            &state.paths,
                        );
                    let (stored_project, stored_session) = (project_id.clone(), session_id.clone());
                    let stored_agent = terminal_agent.clone();
                    cached.options = reading(ReadingLane::Rows, move || {
                        let db = open_gxserver_database(&paths).ok()?;
                        let repository = DomainRepository::new(&db, server_id.as_str());
                        crate::session_chat_options::detect_session_chat_stored_options(
                            &repository,
                            &hook_state_directory,
                            &stored_project,
                            &stored_session,
                            stored_agent.as_deref(),
                        )
                    })
                    .await
                    .flatten();
                }
                cached
            }
        };
        let work_paths = state.paths.clone();
        let work_server_id = state.metadata.server_id.clone();
        let work_project_id = project_id.clone();
        let work_session_id = session_id.clone();
        let current_working = reading(ReadingLane::Rows, move || {
            open_gxserver_database(&work_paths).ok().and_then(|db| {
                DomainRepository::new(&db, work_server_id.as_str())
                    .get_session(&work_project_id, &work_session_id)
                    .ok()
                    .flatten()
                    .map(|session| session_chat_hook_working(&session))
            })
        })
        .await
        .flatten();
        if let Some(current_working) = current_working {
            working = current_working;
            result.insert("working".to_string(), json!(working));
        }
        screen_prompt = detection.prompt.clone();
        if let Some(detected) = detection.options {
            result.insert("selectedOptions".to_string(), detected.to_value());
        }
        /*
        CDXC:AgentScreenDetection 2026-08-19:
        Same capture, same 5s cache, same running-only gate: a stopped session
        has no live screen to classify. Followerless clients (mobile long-poll)
        get watchdog notices here, which is why the merge happens on the read
        path too and not only in the follower's reader.
        */
        // OMP's terminal card for a bash hook card answered in the terminal that no screen reading
        // has shown yet (CDXC:SessionChat 2026-11-26 in session_chat_notice/classify.rs).
        if let Some(notice) = crate::session_chat_notice::with_omp_hook_terminal_notice(
            terminal_agent.as_deref(),
            stored_prompt.as_deref(),
            crate::session_chat_notice::resolve_session_chat_terminal_notice(
                &project_id,
                &session_id,
                detection.notice,
            ),
        ) {
            /*
            CDXC:AgentScreenDetection 2026-10-06 WHY:
            A zcode exit screen names its conversation in the resume hint, so
            the same capture that classified the death can bind the session's
            identity — without it, a session whose hooks never reported an id
            keeps the "hasn't reported its session" Chat View gate forever.
            */
            if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_EXITED
                && crate::session_chat::resolve_session_chat_transcript_agent(
                    terminal_agent.as_deref(),
                ) == Some(crate::session_chat::SessionChatTranscriptAgent::Zcode)
            {
                if let Some(tail) = notice.screen_tail.as_deref() {
                    crate::session_chat_zcode::bind_zcode_conversation_from_exit_screen_tail(
                        state,
                        tail,
                        &project_id,
                        &session_id,
                    );
                }
            }
            result.insert("terminalNotice".to_string(), notice.to_value());
        }
        // Same capture, same cache: an agent gone with no notice saying so (frames.rs).
        if detection.agent_gone {
            result.insert("agentGone".to_string(), Value::Bool(true));
        }
        /*
        CDXC:SessionChat 2026-08-23: commands Ghostex itself typed
        into this session. Inside the running gate with the screen-derived
        fields because a stopped session is not one anything is renaming, and
        on the read path as well as the frames so a followerless mobile client
        sees them too.
        */
        crate::session_chat_app_command::insert_session_chat_app_commands(
            &mut result,
            &project_id,
            &session_id,
        );
        crate::session_chat_returned_prompt::insert_session_chat_returned_prompt(
            &mut result,
            &project_id,
            &session_id,
        );
        /*
        CDXC:AgentScreenDetection 2026-08-22: same capture, same cache.
        Ordinary activity is live only during the main turn, but Claude's
        background-shell footer deliberately remains live after that turn is
        ready. Omitted means the client clears its progress row.
        */
        if let Some(activity) = detection
            .activity
            .as_ref()
            .filter(|activity| working || activity.remains_live_when_ready())
        {
            result.insert("terminalActivity".to_string(), activity.to_value());
        }
        /*
        CDXC:AgentScreenDetection 2026-08-23: same capture, same cache — but no
        running gate. Sub-agents outlive the turn that spawned them, so
        an idle main agent is exactly when this is worth reading.
        */
        if let Some(fleet) = detection.fleet.as_ref() {
            result.insert("agentFleet".to_string(), fleet.to_value());
        }
        // CDXC:SessionChat 2026-09-03: same detection, no gate of
        // any kind: the store on disk is the list, working or idle.
        if let Some(tasks) = detection.tasks.as_ref() {
            result.insert("agentTasks".to_string(), tasks.to_value());
        }
        if let Some(workflows) = detection.workflows.as_ref() {
            result.insert("workflows".to_string(), workflows.to_value());
        }
        /*
        CDXC:AgentScreenDetection 2026-08-22: same capture again. Followerless
        clients need the "detection has run" bit for exactly the reason follower
        clients do — telling a pill that is still loading from one whose agent
        simply never names a model.
        */
        if detection.attempted {
            result.insert("screenProbed".to_string(), json!(true));
        }
    } else {
        // A chat stopped while its account's sign-in is checked, or whose saved account was
        // removed from Ghostex, or a coordinator's thread that sleeps at its limit: nothing else
        // says why it waits.
        if let Some(notice) =
            crate::accounts::long_token::night_cover::card(&project_id, &session_id)
                .or_else(|| crate::accounts::removed_account::card(&project_id, &session_id))
                .or_else(|| crate::accounts::next_model::asleep_card(&project_id, &session_id))
        {
            result.insert("terminalNotice".to_string(), notice.to_value());
        }
        /*
        CDXC:AgentScreenDetection 2026-08-22: a session that is not running
        has no screen, so detection is skipped entirely above — but the answer
        ("nothing to read") is settled, not pending. Saying so keeps a stopped
        session's pills from sitting under a loading skeleton forever.
        The values the session last ran with are still on disk, so they are
        reported (see `detect_session_chat_stored_options`).
        */
        let paths = state.paths.clone();
        let server_id = state.metadata.server_id.clone();
        let hook_state_directory =
            crate::session_chat_options::session_chat_hook_state_directory(&state.paths);
        let (stored_project, stored_session) = (project_id.clone(), session_id.clone());
        let stored_agent = terminal_agent.clone();
        let stored = reading(ReadingLane::Rows, move || {
            let db = open_gxserver_database(&paths).ok()?;
            let repository = DomainRepository::new(&db, server_id.as_str());
            crate::session_chat_options::detect_session_chat_stored_options(
                &repository,
                &hook_state_directory,
                &stored_project,
                &stored_session,
                stored_agent.as_deref(),
            )
        })
        .await
        .flatten();
        if let Some(stored) = stored {
            result.insert("selectedOptions".to_string(), stored.to_value());
        }
        // CDXC:SessionChat 2026-10-22: a finished workflow card survives the session sleeping:
        // its runs are on disk, so they are read without the running gate.
        if agent.as_deref() == Some("claude") {
            let path = agent_session_path.clone();
            if let Some(workflows) = reading(ReadingLane::Rows, move || {
                crate::session_chat_claude_workflow_cards::read_session_chat_workflows(
                    path.as_deref(),
                )
            })
            .await
            .flatten()
            {
                result.insert("workflows".to_string(), workflows.to_value());
            }
        }
        // Antigravity's helper cards stay too: its helpers' records are on disk
        // (session_chat_antigravity_fleet.rs `read_antigravity_helper_cards`).
        if matches!(
            agent.as_deref(),
            Some("antigravity" | "antigravity-cli" | "agy")
        ) {
            let (paths, server_id) = (state.paths.clone(), state.metadata.server_id.clone());
            let (card_project, card_session) = (project_id.clone(), session_id.clone());
            if let Some(cards) = reading(ReadingLane::Rows, move || {
                let db = open_gxserver_database(&paths).ok()?;
                let session = DomainRepository::new(&db, server_id.as_str())
                    .get_session(&card_project, &card_session)
                    .ok()??;
                crate::session_chat_antigravity_fleet::read_antigravity_helper_cards(&session)
            })
            .await
            .flatten()
            {
                result.insert("workflows".to_string(), cards.to_value());
            }
        }
        // CDXC:MemoryGuard 2026-11-14 WHY: a session the memory guard stopped is asleep, and its
        // card (what was stopped, and Resume) is what the user opens the chat to read; no other
        // notice outlives the screen it was read from.
        let stopped_card =
            crate::session_chat_notice::session_chat_watchdog_notice(&project_id, &session_id)
                .filter(|notice| notice.kind == crate::memory_guard::NOTICE_KIND)
                .or_else(|| {
                    // After a gxserver restart the card comes from the stop record the session keeps.
                    let db = open_gxserver_database(&state.paths).ok()?;
                    let session = DomainRepository::new(&db, state.metadata.server_id.as_str())
                        .get_session(&project_id, &session_id)
                        .ok()??;
                    crate::memory_guard::card_from_record(&session)
                })
                .or_else(|| crate::coordinators::stopped_threads_card(&project_id, &session_id));
        if let Some(notice) = stopped_card {
            result.insert("terminalNotice".to_string(), notice.to_value());
        }
        result.insert("screenProbed".to_string(), json!(true));
    }
    crate::kept_commands::insert_into_frame(&mut result, &project_id, &session_id);
    if !sign_in_link {
        crate::session_chat_agent_sign_in::drop_link(&mut result);
    }
    if guest {
        crate::session_chat_agent_sign_in::hide_account_from_guest(&mut result);
    }
    let stored_prompt = stored_prompt
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt)
        .map(|prompt| prompt.with_why(approval_why));

    let Some(transcript_agent) =
        crate::session_chat::resolve_session_chat_transcript_agent(agent.as_deref())
    else {
        let (epoch, seq) = stream_position();
        result.insert("epoch".to_string(), json!(epoch));
        result.insert("seq".to_string(), json!(seq));
        if let Some(value) = stored_prompt
            .as_ref()
            .and_then(|prompt| serde_json::to_value(prompt).ok())
        {
            result.insert("prompt".to_string(), value);
        }
        result.insert("messages".to_string(), json!([]));
        result.insert("hasMore".to_string(), json!(false));
        result.insert("beforeOffset".to_string(), json!(0));
        // A Claude cloud session's chat has no transcript here: it takes the first message, which
        // starts the session on claude.ai (CDXC:ClaudeCloud in packages/gx-core/src/claude_cloud.rs).
        let status = if agent.as_deref() == Some(crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID) {
            "empty"
        } else {
            "unsupported"
        };
        result.insert("status".to_string(), json!(status));
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, Value::Object(result)),
        );
    };

    /*
    CDXC:SessionChat 2026-08-01:
    The reported (epoch, seq) must be COHERENT with the bytes in `messages`.
    Sampling the stream before the file read let a resyncing client land at a
    seq whose frames carried rows this read never saw: the client then believed
    it was caught up and sat missing the end of a turn until the next write.
    The position is now sampled around the read, and a follower that published
    while the read was in flight forces a bounded re-read; if it keeps racing we
    report the EARLIER position, which costs one extra client resync instead of
    losing messages. A read that joined one already running takes the position
    that one began at, for the same reason (session_chat_one_read.rs).
    */
    const SESSION_CHAT_READ_COHERENCE_ATTEMPTS: usize = 3;
    let mut attempt = 0usize;
    let (read_outcome, epoch, seq) = loop {
        let now = stream_position();
        let (before, outcome) = match transcript_path.clone() {
            Some(path) => {
                let read = crate::session_chat_one_read::pages().join_or_start(
                    (
                        session_observer_key(&project_id, &session_id),
                        path.clone(),
                        limit,
                        before_offset,
                        pictures,
                    ),
                    /*
                    CDXC:SessionFork 2026-08-28:
                    Scroll-back follows a `codex fork` lineage across rollout files. Any
                    other agent, and any Codex rollout without a `forked_from_id`, takes
                    the untouched single-file read inside this helper.
                    */
                    move || {
                        let page =
                            crate::session_chat_fork_stitch::read_session_chat_tail_page_stitched_with_pictures(
                                transcript_agent,
                                &path,
                                limit,
                                before_offset,
                                pictures,
                            );
                        (now, page.ok())
                    },
                );
                match read.answer().await {
                    Some(answer) => std::sync::Arc::try_unwrap(answer)
                        .unwrap_or_else(|shared| (*shared).clone()),
                    None => (now, None),
                }
            }
            None => (
                now,
                Some(crate::session_chat_fork_stitch::SessionChatStitchedPage {
                    page: crate::session_chat::SessionChatTailPage::NotFound,
                    fork_info: None,
                }),
            ),
        };
        let after = stream_position();
        attempt += 1;
        if after == before {
            break (outcome, after.0, after.1);
        }
        if attempt >= SESSION_CHAT_READ_COHERENCE_ATTEMPTS {
            break (outcome, before.0, before.1);
        }
    };
    result.insert("epoch".to_string(), json!(epoch));
    result.insert("seq".to_string(), json!(seq));

    let read_outcome = read_outcome.map(|stitched| {
        /*
        CDXC:SessionFork 2026-08-28: lineage of the rollout this
        chat is reading, present only when it was opened by `codex fork`.
        Emitted next to the page so a client can label the boundary rows the
        stitched page carries.
        */
        if let Some(fork_info) = stitched.fork_info.as_ref() {
            result.insert("forkInfo".to_string(), fork_info.to_value());
        }
        stitched.page
    });

    let archive_project = project_id.clone();
    let archive_session = session_id.clone();
    let archived = reading(ReadingLane::Rows, move || {
        crate::session_chat_local_command::load_session_chat_local_commands(
            &archive_project,
            &archive_session,
        )
    })
    .await
    .unwrap_or_default();

    match read_outcome {
        Some(crate::session_chat::SessionChatTailPage::Page {
            codex_stats,
            messages,
            lifecycle,
            has_more,
            before_offset: page_before_offset,
        }) => {
            if before_offset.is_none() {
                if let Some(Value::Object(stats)) = codex_stats {
                    let options = result.entry("selectedOptions").or_insert_with(|| json!({}));
                    if let Some(options) = options.as_object_mut() {
                        for (key, value) in stats {
                            if key != "detectedAt" || !options.contains_key(&key) {
                                options.insert(key, value);
                            }
                        }
                    }
                }
            }
            let mut messages = messages;
            let mut lifecycle = lifecycle;
            if before_offset.is_none() {
                crate::session_chat_returned_prompt::filter_session_chat_returned_prompts(
                    &project_id,
                    &session_id,
                    &mut messages,
                    &mut lifecycle,
                );
                crate::session_chat_agent_restarts::settle_interrupted_lifecycle(
                    &mut lifecycle,
                    working,
                    &queue.agent_restarted_at,
                );
            }
            /*
            CDXC:SessionChat 2026-09-10 DECISION:
            User: the slash commands he sends from chat must still be shown
            after a reload. They are replayed from gxserver's own archive as the
            envelope the CLI would have written, anchored to the transcript row
            they followed so scroll-back puts them where they happened.

            Selected here, merged below the prompt scan: the interactive prompt
            state and the question card it drives are read off the CLI's own
            rows, and a replayed command must not be able to look like an answer
            to a card the agent is still holding open.
            */
            let local_commands =
                crate::session_chat_local_command::select_session_chat_local_commands(
                    archived,
                    &messages,
                    before_offset.is_none(),
                    has_more,
                );
            let status = if before_offset.is_none()
                && messages.is_empty()
                && local_commands.is_empty()
                && !has_more
            {
                "empty"
            } else {
                "ready"
            };
            /*
            Pagination pages look at old history, so only a live tail read may
            retire or supply a question card.
            */
            let prompt = if before_offset.is_none() {
                let transcript_prompt =
                    crate::session_chat::scan_transcript_prompt_state(&messages);
                crate::session_chat::resolve_session_chat_prompt(stored_prompt, &transcript_prompt)
                    .or(screen_prompt)
            } else {
                stored_prompt
            };
            if let Some(value) = prompt
                .as_ref()
                .and_then(|prompt| serde_json::to_value(prompt).ok())
            {
                result.insert("prompt".to_string(), value);
            }
            crate::session_chat_history::hide_version_updates(&mut messages);
            let messages = crate::session_chat_local_command::merge_session_chat_local_commands(
                messages,
                &local_commands,
            );
            let messages_value = if before_offset.is_none() && !verbatim_tail {
                Value::Array(crate::session_chat_history::collapse_snapshot_messages(
                    &messages,
                    page_before_offset,
                ))
            } else {
                serde_json::to_value(&messages).unwrap_or(json!([]))
            };
            result.insert("messages".to_string(), messages_value);
            if let Some(lifecycle) = lifecycle.as_ref() {
                if let Ok(value) = serde_json::to_value(lifecycle) {
                    result.insert("lifecycle".to_string(), value);
                }
            }
            result.insert("hasMore".to_string(), json!(has_more));
            result.insert("beforeOffset".to_string(), json!(page_before_offset));
            result.insert("status".to_string(), json!(status));
        }
        Some(crate::session_chat::SessionChatTailPage::NotFound) => {
            // Not-yet-flushed transcript on a running session is "starting",
            // never an error: the follower's resolve-poll keeps looking.
            if let Some(value) = stored_prompt
                .or(screen_prompt)
                .as_ref()
                .and_then(|prompt| serde_json::to_value(prompt).ok())
            {
                result.insert("prompt".to_string(), value);
            }
            let commands = crate::session_chat_local_command::merge_session_chat_local_commands(
                Vec::new(),
                &archived,
            );
            let has_commands = !commands.is_empty();
            result.insert("messages".to_string(), json!(commands));
            result.insert("hasMore".to_string(), json!(false));
            result.insert("beforeOffset".to_string(), json!(0));
            result.insert(
                "status".to_string(),
                json!(if has_commands {
                    "ready"
                } else if lifecycle_running {
                    "starting"
                } else {
                    "empty"
                }),
            );
        }
        None => {
            if let Some(value) = stored_prompt
                .or(screen_prompt)
                .as_ref()
                .and_then(|prompt| serde_json::to_value(prompt).ok())
            {
                result.insert("prompt".to_string(), value);
            }
            result.insert("messages".to_string(), json!([]));
            result.insert("hasMore".to_string(), json!(false));
            result.insert("beforeOffset".to_string(), json!(0));
            result.insert("status".to_string(), json!("error"));
            result.insert("error".to_string(), json!("Transcript unavailable"));
        }
    }
    crate::session_chat_mention_paths::annotate_result(&mut result, &project_id, &session_id);
    crate::chat_compactions::annotate_result(&mut result, &project_id, &session_id);
    crate::chat_message_numbers::annotate_result_async(&mut result, &project_id, &session_id).await;
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, Value::Object(result)),
    )
}
