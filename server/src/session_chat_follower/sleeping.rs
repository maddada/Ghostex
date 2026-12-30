//! One-shot `sessionChatSnapshot` publisher for subscribed non-running (sleeping/stopped) sessions.
//!
//! CDXC:SessionChat 2026-12-30 WHY:
//! GitHub #3525: subscribing to a sleeping coordinator's chat over `/api/events` previously sent
//! no snapshot and established no stream epoch, so neither initial `coordinatorThreads` /
//! `inboxDeliveries` nor subsequent `sessionChatState` frames could reach the chat until the
//! coordinator woke up. This module publishes one authoritative snapshot for a subscribed
//! non-running session without starting a reconcile loop, capturing a terminal screen, or waking
//! the agent; subsequent Inbox and work-item updates then flow over `sessionChatState` in the
//! same generation, and reconnecting clients resume cleanly from `SessionChatStream::recent`.

use super::*;

struct SleepingSnapshotPrepared {
    agent: Option<String>,
    agent_session_id: Option<String>,
    working: bool,
    stored_options: Option<crate::session_chat_options::SessionChatDetectedOptions>,
    non_running_screen: crate::session_chat_options::NonRunningScreenState,
    prompt: Option<SessionChatInteractivePrompt>,
    rows: Vec<Value>,
    lifecycle: Option<SessionChatTurnLifecycle>,
    has_more: bool,
    before_offset: u64,
    status: &'static str,
    codex_stats: Option<Value>,
    fork_info: Option<Value>,
}

/// Spawns a one-shot snapshot task for a subscribed non-running session. Never wakes the session
/// or starts a periodic loop; if a live follower task is running or the entry is no longer wanted,
/// does nothing.
pub(crate) fn spawn_sleeping_session_chat_snapshot(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let key = session_observer_key(project_id, session_id);
    let Ok(mut followers) = state.session_chat_followers.lock() else {
        return;
    };
    let Some(entry) = followers.get_mut(&key) else {
        return;
    };
    let task_alive = entry.task.as_ref().is_some_and(|task| !task.is_finished());
    if !entry.wanted() || task_alive {
        return;
    }
    if let Some(previous) = entry.snapshot_task.take() {
        previous.abort();
    }
    let limit = entry.limit;
    let stream = entry.stream.clone();
    let task_state = state.clone();
    let task_project = project_id.to_string();
    let task_session = session_id.to_string();
    entry.snapshot_task = Some(runtime.spawn(async move {
        emit_sleeping_session_chat_snapshot(task_state, task_project, task_session, limit, stream)
            .await;
    }));
}

async fn emit_sleeping_session_chat_snapshot(
    state: AppState,
    project_id: String,
    session_id: String,
    limit: usize,
    stream: Arc<SessionChatStream>,
) {
    let observer_key = session_observer_key(&project_id, &session_id);
    // Clear the pre-snapshot latch and capture `(epoch, seq)` before reading any snapshot inputs
    // so any concurrent `republish_session_chat` (whether `epoch == 0` or an already-active
    // generation that advanced `seq`) is detected atomically under `emit_order` below.
    stream.take_dirty_before_snapshot();
    let before = stream.current();

    let prep_state = state.clone();
    let prep_project = project_id.clone();
    let prep_session = session_id.clone();
    let prepared = crate::server::blocking_section(move || {
        prepare_sleeping_snapshot(&prep_state, &prep_project, &prep_session, limit)
    })
    .await;
    let Some(mut prepared) = prepared else {
        return;
    };

    let still_sleeping_and_wanted = state
        .session_chat_followers
        .lock()
        .ok()
        .and_then(|followers| {
            followers.get(&observer_key).map(|entry| {
                entry.wanted()
                    && entry.task.as_ref().is_none_or(|task| task.is_finished())
                    && Arc::ptr_eq(&entry.stream, &stream)
            })
        })
        .unwrap_or(false);
    if !still_sleeping_and_wanted {
        return;
    }

    let queue_paths = state.paths.clone();
    let queue_project = project_id.clone();
    let queue_session = session_id.clone();
    let queue = crate::server::blocking_section(move || {
        crate::session_chat_queue::read_session_chat_frame_snapshot(
            &queue_paths,
            &queue_project,
            &queue_session,
        )
    })
    .await;

    crate::session_chat_agent_restarts::settle_interrupted_lifecycle(
        &mut prepared.lifecycle,
        prepared.working,
        &queue.agent_restarted_at,
    );

    let still_sleeping_and_wanted = state
        .session_chat_followers
        .lock()
        .ok()
        .and_then(|followers| {
            followers.get(&observer_key).map(|entry| {
                entry.wanted()
                    && entry.task.as_ref().is_none_or(|task| task.is_finished())
                    && Arc::ptr_eq(&entry.stream, &stream)
            })
        })
        .unwrap_or(false);
    if !still_sleeping_and_wanted {
        return;
    }

    let server_id = state.metadata.server_id.clone();
    let event_hub = state.event_hub.clone();
    let (_, raced) = stream.emit_generation_snapshot(
        before,
        |epoch, seq| {
            let mut frame = Map::new();
            frame.insert("type".to_string(), json!("sessionChatSnapshot"));
            frame.insert("projectId".to_string(), json!(project_id));
            frame.insert("sessionId".to_string(), json!(session_id));
            frame.insert("epoch".to_string(), json!(epoch));
            frame.insert("seq".to_string(), json!(seq));
            frame.insert(
                "protocolVersion".to_string(),
                json!(GXSERVER_PROTOCOL_VERSION),
            );
            frame.insert("serverId".to_string(), json!(server_id));
            frame.insert("messages".to_string(), Value::Array(prepared.rows));
            if let Some(lifecycle) = prepared.lifecycle.as_ref() {
                if let Ok(value) = serde_json::to_value(lifecycle) {
                    frame.insert("lifecycle".to_string(), value);
                }
            }
            frame.insert("hasMore".to_string(), json!(prepared.has_more));
            frame.insert("hasMoreExact".to_string(), json!(true));
            frame.insert("beforeOffset".to_string(), json!(prepared.before_offset));
            frame.insert("status".to_string(), json!(prepared.status));
            frame.insert("working".to_string(), json!(prepared.working));
            if let Some(agent) = prepared.agent.as_deref() {
                frame.insert("agent".to_string(), json!(agent));
            }
            if let Some(prompt) = prepared.prompt.as_ref() {
                if let Ok(value) = serde_json::to_value(prompt) {
                    frame.insert("prompt".to_string(), value);
                }
            }
            insert_optional_selected_options(&mut frame, prepared.stored_options.as_ref());
            if let Some(Value::Object(stats)) = prepared.codex_stats {
                let options = frame.entry("selectedOptions").or_insert_with(|| json!({}));
                if let Some(options) = options.as_object_mut() {
                    for (key, value) in stats {
                        if key != "detectedAt" || !options.contains_key(&key) {
                            options.insert(key, value);
                        }
                    }
                }
            }
            insert_screen_state(
                &mut frame,
                SessionChatScreenState {
                    prompt: None,
                    notice: prepared.non_running_screen.notice.as_ref(),
                    activity: None,
                    fleet: None,
                    tasks: None,
                    workflows: prepared.non_running_screen.workflows.as_ref(),
                    probed: true,
                    agent_gone: false,
                },
            );
            queue.insert_into(&mut frame);
            crate::session_chat_app_command::insert_session_chat_app_commands(
                &mut frame,
                &project_id,
                &session_id,
            );
            crate::session_chat_returned_prompt::insert_session_chat_returned_prompt(
                &mut frame,
                &project_id,
                &session_id,
            );
            crate::coordinators::insert_coordinator_threads(&mut frame, &project_id, &session_id);
            crate::side_chats::insert_side_chats(&mut frame, &project_id, &session_id);
            crate::secret_requests::insert_secret_requests(
                &mut frame,
                &project_id,
                &session_id,
                true,
            );
            crate::session_snoozed_waits::insert_snoozed_waits(
                &mut frame,
                &project_id,
                &session_id,
            );
            crate::owner_asks::insert_owner_asks(&mut frame, &project_id, &session_id, true);
            crate::session_needs_you::insert_needs_you(&mut frame, &project_id, &session_id);
            crate::session_branch_change::insert_branch_change(
                &mut frame,
                &project_id,
                &session_id,
            );
            crate::coordinators::insert_relayed_answers(&mut frame, &project_id, &session_id);
            crate::autopilot::insert_chat_autopilot(&mut frame, &project_id, &session_id);
            crate::collab_shim::insert_chat_collab(&mut frame, &project_id, &session_id);
            crate::agent_message_deliveries::insert_agent_message_deliveries(
                &mut frame,
                &project_id,
                &session_id,
                crate::agent_message_deliveries::DeliveriesFrame::Whole,
            );
            if let Some(agent_session_id) = prepared
                .agent_session_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                frame.insert("agentSessionId".to_string(), json!(agent_session_id));
            }
            if let Some(fork_info) = prepared.fork_info {
                frame.insert("forkInfo".to_string(), fork_info);
            }
            Value::Object(frame)
        },
        |frame| event_hub.broadcast(frame),
    );

    if raced {
        let republish_state = state.clone();
        let republish_project = project_id.clone();
        let republish_session = session_id.clone();
        crate::server::blocking_section(move || {
            crate::server::republish_session_chat(
                &republish_state,
                &republish_project,
                &republish_session,
            );
        })
        .await;
    }
}

fn prepare_sleeping_snapshot(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    limit: usize,
) -> Option<SleepingSnapshotPrepared> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository.get_session(project_id, session_id).ok()??;
    if is_session_chat_followable_session(&session) {
        return None;
    }
    crate::session_chat_read::ensure_coordinator_panels_built_except(
        state,
        &db,
        &repository,
        Some((project_id, session_id)),
    );
    crate::session_chat_resources::ensure_indexed(state, &db, project_id, session_id);

    let agent = session_chat_display_agent_for_session(&session);
    let terminal_agent = crate::session_chat_composer::session_chat_composer_agent_id(&session)
        .or_else(|| agent.clone());
    let agent_session_id = read_runtime_text(&session, "agentSessionId");
    let agent_session_path = read_runtime_text(&session, "agentSessionPath");
    let working = session_chat_hook_working(&session);
    let stored_prompt = crate::agents::session_chat_prompt_setting(&session)
        .as_deref()
        .and_then(parse_stored_session_chat_prompt);
    let hook_state_directory =
        crate::session_chat_options::session_chat_hook_state_directory(&state.paths);
    let stored_options = crate::session_chat_options::detect_session_chat_stored_options(
        &repository,
        &hook_state_directory,
        project_id,
        session_id,
        terminal_agent.as_deref(),
    );
    let non_running_screen = crate::session_chat_options::read_non_running_screen_state(
        &session, project_id, session_id,
    );
    crate::joined_chat::registry::note_session(&session);
    let joined = crate::joined_chat::record::JoinedChat::of_session(&session);
    let starting_history = crate::chat_import::continued::history_while_starting(&session)
        .or_else(|| joined.as_ref().map(|joined| joined.history.clone().into()));
    drop(session);
    drop(repository);
    drop(db);

    let Some(transcript_agent) = resolve_session_chat_transcript_agent(agent.as_deref()) else {
        let status = if agent.as_deref() == Some(crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID) {
            "empty"
        } else {
            "unsupported"
        };
        return Some(SleepingSnapshotPrepared {
            agent,
            agent_session_id,
            working,
            stored_options,
            non_running_screen,
            prompt: stored_prompt,
            rows: Vec::new(),
            lifecycle: None,
            has_more: false,
            before_offset: 0,
            status,
            codex_stats: None,
            fork_info: None,
        });
    };

    let transcript_path = resolve_session_chat_transcript_path(
        transcript_agent,
        agent_session_id.as_deref(),
        agent_session_path.as_deref(),
    )
    .or(starting_history);
    if let (Some(_), Some(path)) = (joined.as_ref(), transcript_path.as_deref()) {
        crate::joined_chat::registry::note_file(project_id, session_id, path);
    }

    let archived =
        crate::session_chat_local_command::load_session_chat_local_commands(project_id, session_id);
    let stitched = transcript_path.as_deref().and_then(|path| {
        crate::session_chat_fork_stitch::read_session_chat_tail_page_stitched_with_pictures(
            transcript_agent,
            path,
            limit,
            None,
            DecodePictures::Save,
        )
        .ok()
    });
    match stitched {
        Some(crate::session_chat_fork_stitch::SessionChatStitchedPage {
            page:
                SessionChatTailPage::Page {
                    codex_stats,
                    mut messages,
                    mut lifecycle,
                    has_more,
                    before_offset,
                },
            fork_info,
        }) => {
            crate::session_chat_returned_prompt::filter_session_chat_returned_prompts(
                project_id,
                session_id,
                &mut messages,
                &mut lifecycle,
            );
            let local_commands =
                crate::session_chat_local_command::select_session_chat_local_commands(
                    archived, &messages, true, has_more,
                );
            let status = if messages.is_empty() && local_commands.is_empty() && !has_more {
                "empty"
            } else {
                "ready"
            };
            let transcript_prompt = scan_transcript_prompt_state(&messages);
            let prompt = resolve_session_chat_prompt(stored_prompt, &transcript_prompt);
            crate::session_chat_history::hide_version_updates(&mut messages);
            let messages = crate::session_chat_local_command::merge_session_chat_local_commands(
                messages,
                &local_commands,
            );
            let mut rows =
                crate::session_chat_history::collapse_snapshot_messages(&messages, before_offset);
            annotate_sleeping_rows(&mut rows, project_id, session_id);
            Some(SleepingSnapshotPrepared {
                agent,
                agent_session_id,
                working,
                stored_options,
                non_running_screen,
                prompt,
                rows,
                lifecycle,
                has_more,
                before_offset,
                status,
                codex_stats,
                fork_info: fork_info.as_ref().map(|info| info.to_value()),
            })
        }
        _ => {
            let commands = crate::session_chat_local_command::merge_session_chat_local_commands(
                Vec::new(),
                &archived,
            );
            let status = if commands.is_empty() {
                "empty"
            } else {
                "ready"
            };
            let mut rows = crate::session_chat_history::collapse_snapshot_messages(&commands, 0);
            annotate_sleeping_rows(&mut rows, project_id, session_id);
            Some(SleepingSnapshotPrepared {
                agent,
                agent_session_id,
                working,
                stored_options,
                non_running_screen,
                prompt: stored_prompt,
                rows,
                lifecycle: None,
                has_more: false,
                before_offset: 0,
                status,
                codex_stats: None,
                fork_info: None,
            })
        }
    }
}

fn annotate_sleeping_rows(rows: &mut [Value], project_id: &str, session_id: &str) {
    crate::session_chat_mention_paths::annotate_messages(rows, project_id, session_id);
    crate::chat_compactions::annotate_messages(rows, project_id, session_id, false);
    crate::chat_message_numbers::annotate_messages_nonblocking(rows, project_id, session_id);
}
