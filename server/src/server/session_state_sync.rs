use super::*;
use crate::agents::{repair_session_working_directory_title, LifecycleParams};

/*
CDXC:StateSync 2026-09-01:
The presentation sync passes used to each run their own `list_sessions`, so a
single `listSessions` or `readPresentationSnapshot` request built the full JSON
row set roughly five times over. They now operate on the one list their caller
already fetched and report whether they changed any row, so the caller re-reads
only when a (rare) mutation actually happened.
*/
pub(crate) fn sync_zmx_provider_existence(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    sessions: &[Value],
) -> std::result::Result<bool, DomainStateError> {
    let mut changed_any = false;
    let candidates = sessions
        .iter()
        .filter(|session| {
            matches!(
                session.get("lifecycleState").and_then(Value::as_str),
                Some("running" | "sleeping")
            ) && matches!(
                session
                    .get("providerState")
                    .and_then(Value::as_object)
                    .and_then(|provider| provider.get("lifecycleState"))
                    .and_then(Value::as_str),
                Some("exists" | "missing")
            ) && read_session_persistence_provider(session).as_deref() == Some("zmx")
                && session
                    .get("createdAt")
                    .and_then(Value::as_str)
                    .and_then(|created_at| chrono::DateTime::parse_from_rfc3339(created_at).ok())
                    .is_some_and(|created_at| {
                        chrono::Utc::now()
                            .signed_duration_since(created_at.with_timezone(&chrono::Utc))
                            >= chrono::Duration::seconds(30)
                    })
        })
        .filter_map(|session| {
            let zmx_name = read_session_text(session, "zmxName")?;
            if crate::zmx::has_pending_teardown(&zmx_name) {
                return None;
            }
            Some((
                read_session_text(session, "projectId")?,
                read_session_text(session, "sessionId")?,
                zmx_name,
                session
                    .get("providerState")?
                    .get("lifecycleState")?
                    .as_str()?
                    .to_string(),
            ))
        })
        .collect::<Vec<_>>();
    let mut sessions_updated_here: HashSet<(String, String)> = HashSet::new();
    if !candidates.is_empty() {
        if let Ok(existing_names) = read_cached_zmx_existing_session_names() {
            for (candidate_project_id, candidate_session_id, zmx_name, current_provider_state) in
                candidates
            {
                if crate::zmx::has_pending_teardown(&zmx_name) {
                    continue;
                }
                /*
                CDXC:SessionSleep 2026-11-08 WHY:
                A running row whose daemon is missing reads as sleeping (GitHub #512,
                `effective_lifecycle_state`), so a false "missing" here now dims a live
                session and stops it counting as running everywhere. `zmx list --short`
                leaves out a daemon that missed its 1s probe (a busy one), and this list
                is a two-second cache that can predate a wake that just started the
                daemon (seen on a test gxserver: the woken session flipped straight back
                to missing). So a listed name is not enough either way: flip to missing
                only when the daemon's socket is gone too (zmx removes a refused socket
                in the same `list`), and flip a missing row back to exists when its
                daemon is listed and its socket is there, since nothing else would.
                */
                let listed = existing_names.contains(&zmx_name);
                let next_provider_state = match (current_provider_state.as_str(), listed) {
                    ("exists", false)
                        if crate::zmx::zmx_session_daemon_socket_present(&zmx_name)
                            == Some(false) =>
                    {
                        "missing"
                    }
                    ("missing", true)
                        if crate::zmx::zmx_session_daemon_socket_present(&zmx_name)
                            == Some(true) =>
                    {
                        "exists"
                    }
                    _ => continue,
                };
                let Some(current) =
                    repository.get_session(&candidate_project_id, &candidate_session_id)?
                else {
                    continue;
                };
                if crate::zmx::has_pending_teardown(&zmx_name) {
                    continue;
                }
                let mut provider_state = current
                    .get("providerState")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if provider_state.get("lifecycleState").and_then(Value::as_str)
                    != Some(current_provider_state.as_str())
                {
                    continue;
                }
                provider_state.remove("killError");
                provider_state.remove("probeError");
                provider_state.insert("lifecycleState".to_string(), json!(next_provider_state));
                provider_state.insert("probedAt".to_string(), json!(now_iso()));
                provider_state.insert("zmxName".to_string(), json!(zmx_name));
                /*
                CDXC:SessionSleep 2026-12-17 WHY:
                GitHub #1747: a row stored asleep whose daemon is listed and has its socket is
                running (its agent and memory are there), yet only running rows were checked, so
                Native chats a start brought back without updating their row read as asleep for
                a day while their whole tree ran. Such a row turns running again here, like a
                running row whose daemon came back.
                */
                let woke_under_sleeping_row = next_provider_state == "exists"
                    && current.get("lifecycleState").and_then(Value::as_str) == Some("sleeping");
                let next_lifecycle_state = if next_provider_state == "missing"
                    && current.get("surface").and_then(Value::as_str) == Some("commands")
                {
                    "stopped".to_string()
                } else if woke_under_sleeping_row {
                    "running".to_string()
                } else {
                    current
                        .get("lifecycleState")
                        .and_then(Value::as_str)
                        .unwrap_or("running")
                        .to_string()
                };
                let is_real_agent = current.get("kind").and_then(Value::as_str) == Some("agent")
                    && current.get("surface").and_then(Value::as_str) != Some("commands")
                    && !crate::agents::session_is_draft(&current);
                let settle_working_interrupt = next_provider_state == "missing"
                    && crate::agents::stored_activity_is_working(&current)
                    && !crate::session_self_heal::was_seen_alive(&(
                        candidate_project_id.clone(),
                        candidate_session_id.clone(),
                    ));
                if settle_working_interrupt {
                    let was_background_only = crate::session_status::is_background_only_working(
                        current.pointer("/runtimeSettings/agentActivity"),
                    );
                    let mark_at_ms = (is_real_agent && !was_background_only)
                        .then(|| chrono::Utc::now().timestamp_millis());
                    let observed_activity = current
                        .pointer("/runtimeSettings/agentActivity")
                        .cloned()
                        .unwrap_or(Value::Null);
                    let settled = settle_dead_working_session_tx(
                        db,
                        repository.server_id.as_str(),
                        &candidate_project_id,
                        &candidate_session_id,
                        Some(current_provider_state.as_str()),
                        &observed_activity,
                        Some((Value::Object(provider_state), Some(next_lifecycle_state))),
                        mark_at_ms,
                        None,
                    )?;
                    if !settled {
                        continue;
                    }
                    if mark_at_ms.is_some() {
                        crate::session_chat_agent_restart::note_agent_restarted(
                            state,
                            &candidate_project_id,
                            &candidate_session_id,
                        );
                    }
                } else {
                    let mut update = Map::new();
                    update.insert("projectId".to_string(), json!(candidate_project_id.clone()));
                    update.insert("sessionId".to_string(), json!(candidate_session_id.clone()));
                    update.insert("lifecycleState".to_string(), json!(next_lifecycle_state));
                    update.insert("providerState".to_string(), Value::Object(provider_state));
                    repository.update_session_for_lifecycle(&update)?;
                }
                changed_any = true;
                sessions_updated_here
                    .insert((candidate_project_id.clone(), candidate_session_id.clone()));
                schedule_presentation_session_delta(
                    state,
                    db,
                    repository,
                    &candidate_project_id,
                    &candidate_session_id,
                )?;
            }
        }
    }

    /*
    CDXC:SessionSleep 2026-08-04:
    A workspace agent whose zmx provider disappeared is recoverable only when
    durable state can produce the same queued launch/resume startup text used
    by startSessionProvider. Keeping an agent with neither a provider nor that
    startup text as `running` creates an impossible active row: desktop clients
    retain or reveal an empty terminal tab, while gxserver correctly advertises
    attach/focus as unavailable. Mark only those unrestorable agent rows
    during the existing authoritative provider reconciliation. Plain terminal
    rows still restart as shells, and agents with queued or resume startup text
    remain running so the ordinary restore path can revive them.

    CDXC:SessionSleep 2026-09-01:
    They are marked "sleeping", not "stopped". "stopped" is the user's close
    action; writing it here made sessions silently vanish from the sidebar
    whenever a daemon died outside Ghostex's control (crash, reboot, external
    kill). Sleeping avoids the impossible active row just as well — a sleeping
    session holds no terminal tab — while the row stays visible and its chat
    history reachable; waking one relaunches a plain shell in the session's
    cwd. Only an explicit user close writes "stopped".
    */
    /*
    The pass above flips providerState `exists` -> `missing`, and this filter
    looks for `missing`, so it must see those writes. Re-read only the rows the
    pass actually updated (normally none) instead of re-listing every session.
    */
    let mut missing_agent_candidates = sessions
        .iter()
        .filter(|session| {
            let key = (
                read_session_text(session, "projectId").unwrap_or_default(),
                read_session_text(session, "sessionId").unwrap_or_default(),
            );
            !sessions_updated_here.contains(&key)
        })
        .filter(|session| is_running_missing_zmx_agent(session))
        .cloned()
        .collect::<Vec<_>>();
    for (updated_project_id, updated_session_id) in &sessions_updated_here {
        let Some(refreshed) = repository.get_session(updated_project_id, updated_session_id)?
        else {
            continue;
        };
        if is_running_missing_zmx_agent(&refreshed) {
            missing_agent_candidates.push(refreshed);
        }
    }
    if missing_agent_candidates.is_empty() {
        return Ok(changed_any);
    }
    let agent_settings = read_agent_settings(db)?;
    for session in missing_agent_candidates {
        let Some(candidate_project_id) = read_session_text(&session, "projectId") else {
            continue;
        };
        let Some(candidate_session_id) = read_session_text(&session, "sessionId") else {
            continue;
        };
        let Some(project) = repository.get_project(&candidate_project_id)? else {
            continue;
        };
        if !should_sleep_unrestorable_missing_zmx_agent(&project, &session, &agent_settings) {
            continue;
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(candidate_project_id.clone()));
        update.insert("sessionId".to_string(), json!(candidate_session_id.clone()));
        update.insert("lifecycleState".to_string(), json!("sleeping"));
        repository.update_session_for_lifecycle(&update)?;
        changed_any = true;
        schedule_presentation_session_delta(
            state,
            db,
            repository,
            &candidate_project_id,
            &candidate_session_id,
        )?;
    }
    Ok(changed_any)
}

/// The only `runtimeSettings` keys dead-session settlement may touch, merged onto the freshly read
/// row inside an immediate transaction so concurrent writers (account switches, question cards,
/// `agentSessionId`, wake activity) are never clobbered.
const DEAD_SESSION_RUNTIME_MEMBERS: &[&str] = &[
    "agentActivity",
    "sessionChatFleetDetectedAt",
    "sessionChatCompactingDetectedAt",
    "sessionChatMonitorDetectedAt",
];

/// Builds a settled `"idle"` `agentActivity` value from `fresh`, preserving its old `lastChangedAt`
/// and `lastMeaningfulActivityAt` timestamps so settling a dead or old sleeping row never dates it
/// to today or bumps recency sorting.
fn settled_dead_session_activity(fresh: &Value, project_id: &str, session_id: &str) -> Value {
    let mut activity_params = Map::new();
    activity_params.insert("projectId".to_string(), json!(project_id));
    activity_params.insert("sessionId".to_string(), json!(session_id));
    let mut activity_update = crate::session_status::compute_activity_update(
        fresh,
        &activity_params,
        Some("terminalExited"),
    );
    crate::agents::activity::carry_session_chat_prompt(fresh, &mut activity_update.activity);
    if let (Some(prev), Some(next)) = (
        fresh
            .pointer("/runtimeSettings/agentActivity")
            .and_then(Value::as_object),
        activity_update.activity.as_object_mut(),
    ) {
        for key in ["lastChangedAt", "lastMeaningfulActivityAt"] {
            match prev.get(key) {
                Some(old) if !old.is_null() => {
                    next.insert(key.to_string(), old.clone());
                }
                _ => {
                    next.remove(key);
                }
            }
        }
        // "terminalExited" drops the user's Stop, but the next start still asks for it: messages a
        // dead host held wait for the user after a Stop (`session_chat_native_watch::host_died`).
        if prev.get("userInterrupted") == Some(&Value::Bool(true)) {
            next.insert("userInterrupted".to_string(), Value::Bool(true));
        }
    }
    activity_update.activity
}

/// Atomically re-reads `(project_id, session_id)` inside a `BEGIN IMMEDIATE` transaction (when
/// `db` is in autocommit mode), verifies its `providerState` and `agentActivity` still match what
/// the caller observed, updates only `DEAD_SESSION_RUNTIME_MEMBERS` (plus optional `providerState`
/// / `lifecycleState`), and records an interrupted-turn mark in the same transaction when requested.
#[allow(clippy::too_many_arguments)]
fn settle_dead_working_session_tx(
    db: &rusqlite::Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    observed_provider_state: Option<&str>,
    observed_activity: &Value,
    provider_patch: Option<(Value, Option<String>)>,
    mark_at_ms: Option<i64>,
    open_turn_floor_ms: Option<i64>,
) -> std::result::Result<bool, DomainStateError> {
    let apply = |conn: &rusqlite::Connection| -> std::result::Result<bool, DomainStateError> {
        let tx_repo = DomainRepository::new(conn, server_id);
        let Some(fresh) = tx_repo.get_session(project_id, session_id)? else {
            return Ok(false);
        };
        if let Some(expected_provider) = observed_provider_state {
            if fresh
                .pointer("/providerState/lifecycleState")
                .and_then(Value::as_str)
                != Some(expected_provider)
            {
                return Ok(false);
            }
        }
        let fresh_activity = fresh
            .pointer("/runtimeSettings/agentActivity")
            .cloned()
            .unwrap_or(Value::Null);
        if &fresh_activity != observed_activity
            || !crate::agents::stored_activity_is_working(&fresh)
        {
            return Ok(false);
        }
        let settled_activity = settled_dead_session_activity(&fresh, project_id, session_id);
        let mut runtime_patch = Map::new();
        runtime_patch.insert("agentActivity".to_string(), settled_activity);
        let mut runtime_settings = fresh
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for member in DEAD_SESSION_RUNTIME_MEMBERS {
            match runtime_patch.get(*member) {
                Some(value) => {
                    runtime_settings.insert((*member).to_string(), value.clone());
                }
                None => {
                    runtime_settings.remove(*member);
                }
            }
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(project_id));
        update.insert("sessionId".to_string(), json!(session_id));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        if let Some((provider_state, lifecycle_state)) = provider_patch {
            update.insert("providerState".to_string(), provider_state);
            if let Some(lifecycle_state) = lifecycle_state {
                update.insert("lifecycleState".to_string(), json!(lifecycle_state));
            }
        }
        tx_repo.update_session_for_lifecycle(&update)?;
        if let Some(at_ms) = mark_at_ms {
            let already_marked = open_turn_floor_ms.is_some_and(|floor| {
                crate::session_chat_agent_restarts::read_agent_restarted_at(
                    conn, project_id, session_id,
                )
                .ok()
                .and_then(|times| times.last().copied())
                .is_some_and(|last| last >= floor)
            });
            if !already_marked {
                crate::session_chat_agent_restarts::record_agent_restarted_mid_turn(
                    conn, project_id, session_id, at_ms,
                )
                .map_err(crate::domain::sql_error)?;
            }
        }
        Ok(true)
    };
    if !db.is_autocommit() {
        return apply(db);
    }
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(crate::domain::sql_error)?;
    let settled = apply(&tx)?;
    if settled {
        tx.commit().map_err(crate::domain::sql_error)?;
    }
    Ok(settled)
}

/// Confirms a session's zmx/wmx daemon and (for Native sessions) `acp-host` are truly absent so
/// startup settlement never interrupts an agent that survived the server restart. Only called for
/// rows whose stored `providerState` still says `"exists"` and uses the non-sleeping
/// `session_daemon_process_id` check so startup never stalls before `startup_gate.open()`.
fn session_daemon_confirmed_dead(
    paths: &crate::paths::GxserverPaths,
    session: &Value,
    zmx_name: &str,
    live_daemons: &HashSet<String>,
) -> bool {
    if live_daemons.contains(zmx_name) {
        return false;
    }
    if crate::zmx::zmx_session_daemon_socket_present(zmx_name) != Some(false) {
        return false;
    }
    if !matches!(crate::zmx::session_daemon_process_id(zmx_name), Ok(None)) {
        return false;
    }
    #[cfg(windows)]
    if crate::zmx::wmx_lock_held(zmx_name) {
        return false;
    }
    if crate::acp::session_is_acp(session)
        && crate::acp::host_lock::is_host_lock_held(paths, zmx_name).is_some()
    {
        return false;
    }
    true
}

/// If `session`'s transcript tail ends on an open `Working` turn, returns that turn's epoch-ms
/// timestamp. Used when settling already-sleeping or already-missing rows so old chats whose turn
/// actually finished (missed Stop hook) settle cleanly without a false "Agent was interrupted"
/// marker, while chats stuck since 15.0.x with a real open turn are repaired.
fn open_transcript_turn_timestamp(session: &Value) -> Option<i64> {
    let agent_name =
        crate::session_chat_composer::session_chat_composer_agent_id(session).or_else(|| {
            session
                .get("agentId")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let transcript_agent =
        crate::session_chat::resolve_session_chat_transcript_agent(agent_name.as_deref())?;
    let agent_session_id = read_runtime_text(session, "agentSessionId");
    let agent_session_path = read_runtime_text(session, "agentSessionPath");
    let path = crate::session_chat_paths::resolve_session_chat_transcript_path(
        transcript_agent,
        agent_session_id.as_deref(),
        agent_session_path.as_deref(),
    )?;
    let page =
        crate::session_chat_tail::read_session_chat_tail_page(transcript_agent, &path, 8, None)
            .ok()?;
    let crate::session_chat_tail::SessionChatTailPage::Page { lifecycle, .. } = &*page else {
        return None;
    };
    let lifecycle = lifecycle.as_ref()?;
    (lifecycle.state == crate::session_chat::SessionChatTurnLifecycleState::Working)
        .then(|| lifecycle.timestamp.unwrap_or(0))
}

/// Old timestamp of `session`'s last activity/update (never `now`), floored at `min_ms` so an
/// interrupted-turn mark for an already-missing/sleeping row always sorts after its open turn.
fn old_session_interruption_time_ms(session: &Value, min_ms: i64) -> i64 {
    let parse = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.timestamp_millis())
    };
    session
        .pointer("/runtimeSettings/agentActivity/lastChangedAt")
        .and_then(Value::as_str)
        .and_then(parse)
        .or_else(|| {
            session
                .pointer("/runtimeSettings/agentActivity/workingStartedAt")
                .and_then(Value::as_str)
                .and_then(parse)
        })
        .or_else(|| {
            session
                .get("updatedAt")
                .and_then(Value::as_str)
                .and_then(parse)
        })
        .unwrap_or(min_ms)
        .max(min_ms)
}

/// Settles agent sessions that were stored `"working"` when gxserver stopped and whose terminal
/// daemon is confirmed dead at startup (e.g. a Windows update from a version that ends `wmx.exe`,
/// crashes, reboots, or wire-generation cycles), marking their cut-off turn interrupted so the
/// chat shows "Agent was interrupted" instead of staying stuck on "Thinking...".
///
/// CDXC:SessionStatus 2026-12-29 WHY:
/// Runs once at startup right after `find_sessions_to_resume_after_restart_with_live` (which
/// needs the pre-settlement `providerState: "exists"` and `was_working` flags) and before
/// `startup_gate.open()` so no client ever reads stale `"working"` for a dead daemon, even when
/// the session is younger than `sync_zmx_provider_existence`'s 30-second creation grace.
/// - Sessions whose daemon survived the restart are left untouched so their live agent keeps going.
/// - Sessions freshly lost at this start (`running` + `providerState == "exists"`, or ended by
///   `cycle_wire_incompatible_zmx_session_daemons`) get an interrupted mark at `now_ms`.
/// - Already-sleeping or already-missing rows settle their stale `"working"` to `"idle"` while
///   preserving their old timestamps, and record an interrupted mark (dated at their old timestamp,
///   never `now`) ONLY if their transcript tail confirms the last turn is really still open.
pub(crate) fn settle_interrupted_dead_sessions_at_startup(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    live_zmx_sessions: Option<&HashSet<String>>,
    cycled_wire_sessions: &HashSet<(String, String)>,
) -> usize {
    let Some(live_daemons) = live_zmx_sessions else {
        return 0;
    };
    let Ok(db) = open_gxserver_database(paths) else {
        return 0;
    };
    // Filter in SQLite before hydrating full rows so startups with thousands of sleeping sessions
    // avoid hydrating idle rows (cf. wire_cycle.rs).
    let keys: Vec<(String, String)> = {
        let Ok(mut stmt) = db.prepare(
            "SELECT projectId, sessionId \
             FROM sessions \
             WHERE lifecycleState IN ('running', 'sleeping') \
               AND kind = 'agent' \
               AND (json_extract(runtimeSettingsJson, '$.agentActivity.activity') = 'working' \
                 OR json_extract(runtimeSettingsJson, '$.activity') = 'working')",
        ) else {
            return 0;
        };
        let Ok(rows) = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?))) else {
            return 0;
        };
        rows.filter_map(Result::ok).collect()
    };
    if keys.is_empty() {
        return 0;
    }
    let repository = DomainRepository::new(&db, server_id);
    let now = now_iso();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut settled = 0usize;
    for (project_id, session_id) in keys {
        let Ok(Some(session)) = repository.get_session(&project_id, &session_id) else {
            continue;
        };
        if session.get("kind").and_then(Value::as_str) != Some("agent")
            || session.get("surface").and_then(Value::as_str) == Some("commands")
            || read_session_persistence_provider(&session).as_deref() != Some("zmx")
            || crate::agentbox::is_agentbox_session(&session)
            || crate::agents::session_is_draft(&session)
            || !crate::agents::stored_activity_is_working(&session)
        {
            continue;
        }
        let Some(zmx_name) = read_session_text(&session, "zmxName") else {
            continue;
        };
        let lifecycle_state = session
            .get("lifecycleState")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let provider_lifecycle = session
            .pointer("/providerState/lifecycleState")
            .and_then(Value::as_str);
        let was_cycled = cycled_wire_sessions.contains(&(project_id.clone(), session_id.clone()));
        let provider_said_exists = provider_lifecycle == Some("exists");
        // Only probe OS/socket/lock liveness when providerState still claims "exists" (and wasn't
        // just cycled by wire_cycle). Already-missing/sleeping rows need no daemon probe.
        if provider_said_exists
            && !was_cycled
            && !session_daemon_confirmed_dead(paths, &session, &zmx_name, live_daemons)
        {
            continue;
        }
        let was_background_only = crate::session_status::is_background_only_working(
            session.pointer("/runtimeSettings/agentActivity"),
        );
        let freshly_cut_off = was_cycled || (lifecycle_state == "running" && provider_said_exists);
        let (mark_at_ms, open_turn_floor_ms) = if was_background_only {
            (None, None)
        } else if freshly_cut_off {
            (Some(now_ms), None)
        } else if let Some(open_ts) = open_transcript_turn_timestamp(&session) {
            (
                Some(old_session_interruption_time_ms(&session, open_ts)),
                Some(open_ts),
            )
        } else {
            (None, None)
        };
        let provider_patch = if provider_said_exists {
            let mut provider_state = session
                .get("providerState")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            provider_state.remove("killError");
            provider_state.remove("probeError");
            provider_state.insert("lifecycleState".to_string(), json!("missing"));
            provider_state.insert("probedAt".to_string(), json!(now));
            provider_state.insert("zmxName".to_string(), json!(zmx_name));
            Some((Value::Object(provider_state), None))
        } else {
            None
        };
        let observed_activity = session
            .pointer("/runtimeSettings/agentActivity")
            .cloned()
            .unwrap_or(Value::Null);
        if settle_dead_working_session_tx(
            &db,
            server_id,
            &project_id,
            &session_id,
            provider_lifecycle,
            &observed_activity,
            provider_patch,
            mark_at_ms,
            open_turn_floor_ms,
        )
        .unwrap_or(false)
        {
            settled += 1;
        }
    }
    settled
}

pub(crate) fn should_sleep_unrestorable_missing_zmx_agent(
    project: &Value,
    session: &Value,
    agent_settings: &Map<String, Value>,
) -> bool {
    is_running_missing_zmx_agent(session)
        && get_persisted_provider_startup_text_for_session(project, session, agent_settings)
            .is_none()
}

pub(crate) fn is_running_missing_zmx_agent(session: &Value) -> bool {
    session.get("lifecycleState").and_then(Value::as_str) == Some("running")
        && session.get("kind").and_then(Value::as_str) == Some("agent")
        && read_session_persistence_provider(session).as_deref() == Some("zmx")
        && session
            .get("providerState")
            .and_then(Value::as_object)
            .and_then(|provider| provider.get("lifecycleState"))
            .and_then(Value::as_str)
            == Some("missing")
}

/// The conversation a Freebuff or DeepSeek Harness session without one started, if any.
///
/// CDXC:SessionIdentity 2026-12-29 WHY:
/// Both discoveries leave a conversation alone when another live session owns it or could have
/// started it, so they need every live session. They got the rows of the read that ran the repair:
/// a read of one session saw no other and took the conversation of another chat in the same folder.
/// SEE-ALSO: session_chat_dsh.rs `discover_dsh_session_for_session`, session_chat_freebuff.rs.
pub(crate) fn discover_unbound_conversation(
    repository: &DomainRepository<'_>,
    session: &Value,
    agent_id: Option<&str>,
) -> std::result::Result<Option<(String, std::path::PathBuf)>, DomainStateError> {
    let discover = match agent_id {
        Some("freebuff") => crate::session_chat_freebuff::discover_freebuff_chat_for_session,
        Some("dsh") => crate::session_chat_dsh::discover_dsh_session_for_session,
        _ => return Ok(None),
    };
    let live = repository.list_sessions_excluding_stopped(None)?;
    Ok(discover(repository, session, &live))
}

pub(crate) fn sync_live_zmx_process_identities(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    sessions: &[Value],
    target_session_id: Option<&str>,
    _reason: &str,
) -> std::result::Result<bool, DomainStateError> {
    let candidates = sessions
        .iter()
        .filter(|session| should_sync_live_zmx_process_identity(session))
        .filter(|session| match target_session_id {
            None => true,
            Some(target_session_id) => {
                should_probe_title_signaled_zmx_process_identity(session)
                    && read_session_text(session, "sessionId").as_deref() == Some(target_session_id)
            }
        })
        .filter_map(|session| {
            let project_id = read_session_text(session, "projectId")?;
            let session_id = read_session_text(session, "sessionId")?;
            if crate::agents::draft_agent_switch_in_progress(&project_id, &session_id) {
                return None;
            }
            Some((
                project_id,
                session_id,
                read_session_text(session, "zmxName")?,
                read_session_text(session, "agentId"),
            ))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(false);
    }
    let session_names = candidates
        .iter()
        .map(|(_, _, zmx_name, _)| zmx_name.clone())
        .collect::<Vec<_>>();
    let Ok(identities) =
        read_cached_zmx_session_process_identities(&session_names, &state.paths.home_dir)
    else {
        return Ok(false);
    };
    let mut changed_any = false;
    let codex_hook_identities = read_codex_hook_session_identities(&state.paths);
    for (candidate_project_id, candidate_session_id, _, candidate_agent_id) in candidates {
        let Some(current) = repository.get_session(&candidate_project_id, &candidate_session_id)?
        else {
            continue;
        };
        // CDXC:Drafts 2026-09-16 WHY:
        // A process scan started before a CLI switch can finish after it. Its old observation must not undo the selected agent and clear the new account.
        if read_session_text(&current, "agentId") != candidate_agent_id {
            continue;
        }
        if !should_sync_live_zmx_process_identity(&current) {
            continue;
        }
        let Some(zmx_name) = read_session_text(&current, "zmxName") else {
            continue;
        };
        let Some(identity) = identities.get(&zmx_name) else {
            continue;
        };
        if identity.agent_id.is_none() {
            continue;
        }
        /*
        CDXC:SessionTitles 2026-08-04:
        Codex forks and in-TUI resumes do not put the current conversation id
        in the process argv that this live zmx repair scans. The installed hook
        records that id against the exact GHOSTEX_SESSION_ID/zmx surface. Fold
        the newest persisted mapping into this existing authoritative live
        repair so restart/status reads correct stale identities automatically;
        title reconciliation below then consumes the same session_index.jsonl
        metadata as terminal-title notifications.
        */
        let hook_identity = (identity.agent_id.as_deref() == Some("codex"))
            .then(|| codex_hook_identities.get(&zmx_name))
            .flatten();
        // CDXC:SessionIdentity 2026-09-11 WHY: A persisted hook can still name the pre-rewind thread. The process's open rollout supplies an inseparable ID/path pair and takes precedence over that older observation.
        let (mut agent_session_id, mut agent_session_path) =
            if identity.agent_session_path.is_some() {
                (
                    identity.agent_session_id.clone(),
                    identity.agent_session_path.clone(),
                )
            } else {
                hook_identity
                    .map(|hook| {
                        (
                            Some(hook.agent_session_id.clone()),
                            hook.agent_session_path.clone(),
                        )
                    })
                    .unwrap_or_else(|| (identity.agent_session_id.clone(), None))
            };
        // Before the first prompt, the new conversation has no rollout handle.
        // Retired handles and startup argv from this same process cannot undo a
        // verified rewind; a newly launched process can still resume an ancestor.
        let retired_in_same_process = identity.process_id.is_some()
            && identity.process_id
                == current
                    .pointer("/runtimeSettings/codexRewindProcessId")
                    .and_then(Value::as_i64)
            && agent_session_id.as_deref()
                != current
                    .pointer("/runtimeSettings/agentSessionId")
                    .and_then(Value::as_str)
            && agent_session_id.as_ref().is_some_and(|incoming| {
                current
                    .pointer("/runtimeSettings/previousAgentSessionIds")
                    .and_then(Value::as_array)
                    .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(incoming)))
            });
        if retired_in_same_process {
            agent_session_id = None;
            agent_session_path = None;
        }
        // An open rollout this process was already seen holding, which the session has since
        // moved off (a title or hook named the conversation Codex moved to before writing it),
        // is not news (CDXC:SessionIdentity 2026-11-11 in agents/session_state_ingest.rs).
        let open_rollout_identity = (identity.agent_id.as_deref() == Some("codex")
            && identity.agent_session_path.is_some()
            && agent_session_path == identity.agent_session_path)
            .then(|| identity.process_id.zip(agent_session_id.clone()))
            .flatten();
        let open_rollout_identity_is_new =
            open_rollout_identity
                .as_ref()
                .is_some_and(|(process_id, rollout_agent_session_id)| {
                    !crate::agents::open_rollout_identity_already_applied(
                        &current,
                        *process_id,
                        rollout_agent_session_id,
                    )
                });
        if open_rollout_identity.is_some()
            && !open_rollout_identity_is_new
            && agent_session_id.as_deref()
                != read_runtime_text(&current, "agentSessionId").as_deref()
        {
            agent_session_id = None;
            agent_session_path = None;
        }
        let launch_argv_identity = (identity.agent_session_path.is_none()
            && hook_identity.is_none())
        .then(|| identity.process_id.zip(agent_session_id.clone()))
        .flatten();
        let launch_argv_identity_is_new =
            launch_argv_identity
                .as_ref()
                .is_some_and(|(process_id, argv_agent_session_id)| {
                    !crate::agents::launch_argv_identity_already_applied(
                        &current,
                        *process_id,
                        argv_agent_session_id,
                    )
                });
        if launch_argv_identity.is_some() && !launch_argv_identity_is_new {
            agent_session_id = None;
        }
        if agent_session_id.is_none() && read_runtime_text(&current, "agentSessionId").is_none() {
            if let Some((id, path)) =
                discover_unbound_conversation(repository, &current, identity.agent_id.as_deref())?
            {
                agent_session_id = Some(id);
                agent_session_path = Some(path.to_string_lossy().into_owned());
            }
        }
        if identity.agent_id.as_deref() == Some("command-code")
            && agent_session_id.is_none()
            && crate::session_chat_commandcode::commandcode_session_is_unbound(&current)
        {
            // See CDXC:SessionIdentity in session_chat_commandcode.rs.
            if let Some((id, path)) = identity.process_id.and_then(|process_id| {
                crate::session_chat_commandcode::discover_commandcode_session_for_session(
                    repository, &current, process_id,
                )
            }) {
                agent_session_id = Some(id);
                agent_session_path = Some(path.to_string_lossy().into_owned());
            }
        }
        /*
        CDXC:SessionIdentity 2026-06-21-18:25:
        Rust must copy TypeScript gxserver's live zmx process repair before sidebar list/snapshot responses. A running zmx terminal whose foreground process is Codex/Claude/etc. must be promoted to the matching agent row in durable state so macOS shows the same session identity after the server cutover.
        */
        let changed = apply_live_process_session_identity(
            repository,
            &current,
            &candidate_project_id,
            &candidate_session_id,
            identity.agent_id.clone(),
            agent_session_id,
            agent_session_path,
        )?;
        if let Some((process_id, rollout_agent_session_id)) =
            open_rollout_identity.filter(|_| open_rollout_identity_is_new)
        {
            crate::agents::record_applied_open_rollout_identity(
                repository,
                &candidate_project_id,
                &candidate_session_id,
                process_id,
                &rollout_agent_session_id,
            )?;
        }
        if let Some((process_id, argv_agent_session_id)) =
            launch_argv_identity.filter(|_| launch_argv_identity_is_new)
        {
            crate::agents::record_applied_launch_argv_identity(
                repository,
                &candidate_project_id,
                &candidate_session_id,
                process_id,
                &argv_agent_session_id,
            )?;
        }
        let reconciled = if changed {
            reconcile_agent_metadata_title_for_session(
                repository,
                &candidate_project_id,
                &candidate_session_id,
                &state.paths.home_dir,
                "pending",
            )
            .unwrap_or(false)
        } else {
            false
        };
        if changed || reconciled {
            changed_any = true;
            schedule_presentation_session_delta(
                state,
                db,
                repository,
                &candidate_project_id,
                &candidate_session_id,
            )?;
        }
    }
    Ok(changed_any)
}

pub(crate) fn sync_title_signaled_zmx_process_identity(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    // The targeted repair keeps only the row with this session id, which is unique within its
    // project, so it reads that row instead of hydrating the whole project (thousands of rows).
    let sessions = repository
        .get_session(project_id, session_id)?
        .into_iter()
        .collect::<Vec<_>>();
    sync_live_zmx_process_identities(
        state,
        &db,
        &repository,
        &sessions,
        Some(session_id),
        "terminal-title-agent-signal",
    )?;
    Ok(())
}

/*
CDXC:SessionStatus 2026-06-22-00:47:
Rust gxserver must read the same hook sidecar files as TypeScript before list, snapshot, and subscription projections. Hooks can write provider session id and working/idle state even when an HTTP hook POST is missed, so presentation state must ingest those sidecars at the daemon boundary instead of leaving Codex rows idle or unresumable.
*/
pub(crate) fn sync_session_state_sidecars(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    sessions: &[Value],
    _reason: &str,
) -> std::result::Result<bool, DomainStateError> {
    // Old rows without a working folder used to trigger a full project
    // history read, a full-row rewrite and a separate commit per session.
    // Recheck missing values while holding the writer. One batch allows a single snapshot.
    let missing = sessions
        .iter()
        .filter(|row| read_session_text(row, "cwd").is_none())
        .filter_map(|row| Some((row["projectId"].as_str()?, row["sessionId"].as_str()?)))
        .collect::<Vec<_>>();
    let mut repaired = std::collections::HashMap::new();
    if !missing.is_empty() {
        presentation_write(state, db, |events| {
            let mut paths = std::collections::HashMap::new();
            let mut update = db
                .prepare_cached(
                    "UPDATE sessions SET cwd=?3,updatedAt=?4
                 WHERE projectId=?1 AND sessionId=?2 AND (cwd IS NULL OR trim(cwd)='')",
                )
                .map_err(crate::domain::sql_error)?;
            for &(pid, sid) in &missing {
                if !paths.contains_key(pid) {
                    paths.insert(
                        pid,
                        repository
                            .get_project_without_session_history(pid)?
                            .as_ref()
                            .and_then(|p| read_session_text(p, "path")),
                    );
                }
                if let Some(Some(path)) = paths.get(pid) {
                    if update
                        .execute(rusqlite::params![pid, sid, path, crate::domain::now_iso()])
                        .map_err(crate::domain::sql_error)?
                        > 0
                    {
                        queue_session_change(events, repository, pid, sid)?;
                        repaired.insert((pid, sid), path.clone());
                    }
                }
            }
            Ok(())
        })?;
    }
    let mut changed_any = !repaired.is_empty();
    for mut session in sessions.iter().cloned() {
        if let (Some(pid), Some(sid)) =
            (session["projectId"].as_str(), session["sessionId"].as_str())
        {
            if let Some(path) = repaired.get(&(pid, sid)) {
                session["cwd"] = json!(path);
            }
        }
        let Some(session_project_id) = read_session_text(&session, "projectId") else {
            continue;
        };
        let Some(session_id) = read_session_text(&session, "sessionId") else {
            continue;
        };
        let lifecycle = LifecycleParams {
            project_id: session_project_id.clone(),
            session_id: session_id.clone(),
        };
        let (session, repaired_working_directory_title) =
            repair_session_working_directory_title(repository, &lifecycle, session)?;
        if repaired_working_directory_title {
            changed_any = true;
            schedule_presentation_session_delta(
                state,
                db,
                repository,
                &session_project_id,
                &session_id,
            )?;
        }
        if !should_sync_session_state_sidecar(&session) {
            continue;
        }
        let Some(sidecar) =
            read_session_state_sidecar(&state.paths, &session_project_id, &session_id)
        else {
            continue;
        };
        if !has_session_state_sidecar_payload(&sidecar) {
            continue;
        }
        let changed = apply_session_state_sidecar(
            state,
            db,
            repository,
            &session_project_id,
            &session_id,
            &sidecar,
        )?;
        if changed {
            changed_any = true;
            schedule_presentation_session_delta(
                state,
                db,
                repository,
                &session_project_id,
                &session_id,
            )?;
        }
    }
    Ok(changed_any)
}

pub(crate) fn should_sync_session_state_sidecar(session: &Value) -> bool {
    session.get("lifecycleState").and_then(Value::as_str) == Some("running")
        && session.get("surface").and_then(Value::as_str) != Some("commands")
}

#[derive(Default)]
pub(crate) struct SessionStateSidecar {
    pub(crate) agent_name: Option<String>,
    pub(crate) agent_session_id: Option<String>,
    pub(crate) agent_session_path: Option<String>,
    pub(crate) first_user_message: Option<String>,
    pub(crate) last_activity_at: Option<String>,
    pub(crate) pending_first_prompt_auto_rename_prompt: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) status_updated_at: Option<String>,
    pub(crate) title: Option<String>,
}

pub(crate) fn read_session_state_sidecar(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> Option<SessionStateSidecar> {
    let path = build_session_state_sidecar_path(paths, project_id, session_id);
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > GXSERVER_SESSION_STATE_SIDECAR_MAX_BYTES {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    parse_session_state_sidecar(&raw)
}

pub(crate) fn build_session_state_sidecar_path(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> PathBuf {
    paths
        .root_dir
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("session-state")
        .join(sanitize_session_state_sidecar_path_part(project_id))
        .join(format!(
            "{}.env",
            sanitize_session_state_sidecar_path_part(session_id)
        ))
}

pub(crate) fn sanitize_session_state_sidecar_path_part(value: &str) -> String {
    let mut output = String::new();
    let mut last_was_dash = false;
    for ch in value.chars() {
        let keep = ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-');
        if keep {
            output.push(ch);
            last_was_dash = false;
        } else if !last_was_dash {
            output.push('-');
            last_was_dash = true;
        }
    }
    let trimmed = output.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed
    }
}

pub(crate) fn parse_session_state_sidecar(raw: &str) -> Option<SessionStateSidecar> {
    let mut sidecar = SessionStateSidecar::default();
    for line in raw.lines() {
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let value = if matches!(key, "firstUserMessageBase64" | "agentSessionPath") {
            raw_value.trim().to_string()
        } else {
            raw_value.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        if value.is_empty() {
            continue;
        }
        match key {
            "agent" => sidecar.agent_name = Some(value),
            "agentSessionId" => sidecar.agent_session_id = Some(value),
            "agentSessionPath" => sidecar.agent_session_path = Some(value),
            "firstUserMessageBase64" => {
                sidecar.first_user_message = decode_session_state_sidecar_base64(&value);
            }
            "lastActivityAt" => sidecar.last_activity_at = normalize_sidecar_iso_timestamp(&value),
            "pendingFirstPromptAutoRenamePrompt" => {
                sidecar.pending_first_prompt_auto_rename_prompt = Some(value);
            }
            "status" if matches!(value.as_str(), "attention" | "idle" | "working") => {
                sidecar.status = Some(value);
            }
            "statusUpdatedAt" => {
                sidecar.status_updated_at = normalize_sidecar_iso_timestamp(&value);
            }
            "title" => sidecar.title = get_visible_terminal_title(&value),
            _ => {}
        }
    }
    if sidecar.first_user_message.is_none() {
        sidecar.first_user_message = sidecar.pending_first_prompt_auto_rename_prompt.clone();
    }
    Some(sidecar)
}

pub(crate) fn has_session_state_sidecar_payload(sidecar: &SessionStateSidecar) -> bool {
    sidecar.agent_name.is_some()
        || sidecar.agent_session_id.is_some()
        || sidecar.agent_session_path.is_some()
        || sidecar.first_user_message.is_some()
        || sidecar.status.is_some()
        || sidecar.title.is_some()
}

pub(crate) fn decode_session_state_sidecar_base64(value: &str) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let decoded = STANDARD.decode(value).ok()?;
    String::from_utf8(decoded)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

pub(crate) fn normalize_sidecar_iso_timestamp(value: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|timestamp| {
            timestamp
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
}

pub(crate) fn apply_session_state_sidecar(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    sidecar: &SessionStateSidecar,
) -> std::result::Result<bool, DomainStateError> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    insert_optional_json_string(&mut params, "agentName", sidecar.agent_name.as_deref());
    insert_optional_json_string(
        &mut params,
        "agentSessionId",
        sidecar.agent_session_id.as_deref(),
    );
    insert_optional_json_string(
        &mut params,
        "agentSessionPath",
        sidecar.agent_session_path.as_deref(),
    );
    insert_optional_json_string(
        &mut params,
        "firstUserMessage",
        sidecar.first_user_message.as_deref(),
    );
    insert_optional_json_string(&mut params, "status", sidecar.status.as_deref());
    insert_optional_json_string(
        &mut params,
        "statusUpdatedAt",
        sidecar
            .status_updated_at
            .as_deref()
            .or(sidecar.last_activity_at.as_deref()),
    );
    insert_optional_json_string(&mut params, "title", sidecar.title.as_deref());
    params.insert(
        "eventName".to_string(),
        Value::String("legacy-session-state".to_string()),
    );
    // Respect hook-free observation: when an agent's hookless watcher owns this session,
    // a stale legacy `.env` sidecar must not bypass `hook_superseded` and revert its identity.
    if crate::hookless_activity::hook_superseded(state, "/api/ingestAgentHookEvent", &params) {
        return Ok(false);
    }
    let output = dispatch_agent_endpoint_with_presence(
        repository,
        db,
        &state.paths.home_dir,
        "/api/ingestAgentHookEvent",
        &params,
        None,
        Some(&state.client_presence),
    )
    .map_err(|error| match error {
        AgentEndpointError::Domain(error) => error,
        AgentEndpointError::DependencyUnavailable(message) => DomainStateError {
            code: "dependencyUnavailable",
            message,
        },
    })?;
    let changed = output
        .result
        .get("changed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if changed {
        if let Some(claimed) = output
            .result
            .get("reason")
            .and_then(Value::as_str)
            .filter(|reason| *reason == "first-prompt-auto-title-claimed")
        {
            let _ = claimed;
            if let Some(attempt_id) = output.result.get("session").and_then(|session| {
                read_runtime_text(session, FIRST_PROMPT_AUTO_TITLE_ATTEMPT_ID_KEY)
            }) {
                schedule_first_prompt_auto_title_job(
                    state.clone(),
                    project_id.to_string(),
                    session_id.to_string(),
                    attempt_id,
                );
            }
        }
        if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
            schedule_stale_activity_presentation_refresh(
                state,
                &session,
                "session-state-sidecar-stale-activity",
            );
        }
    }
    Ok(changed)
}

pub(crate) fn insert_optional_json_string(
    map: &mut Map<String, Value>,
    key: &str,
    value: Option<&str>,
) {
    if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
        map.insert(key.to_string(), Value::String(value.to_string()));
    }
}

pub(crate) fn should_sync_live_zmx_process_identity(session: &Value) -> bool {
    session.get("lifecycleState").and_then(Value::as_str) == Some("running")
        && session.get("surface").and_then(Value::as_str) != Some("commands")
        && read_session_persistence_provider(session).as_deref() == Some("zmx")
        // CDXC:Drafts 2026-12-21 WHY: An Any ACP host owns the agent identity. Its child
        // can look like a built-in CLI (CodeBuddy, OpenCode, OMP). Adopting that child on
        // a sidebar refresh erased the custom launch and account before a move (#2001).
        && !(crate::acp::session_is_acp(session)
            && session.pointer("/runtimeSettings/acpFamily")
                .and_then(Value::as_str)
                .is_some_and(crate::acp::local_command::is_local_family))
}

pub(crate) fn should_probe_title_signaled_zmx_process_identity(session: &Value) -> bool {
    should_sync_live_zmx_process_identity(session)
        && matches!(
            read_session_text(session, "kind").as_deref(),
            Some("terminal" | "agent")
        )
        && read_runtime_text(session, "agentSessionId").is_none()
}

/*
CDXC:SessionIdentity 2026-06-30-11:15:
Live process identity repair must use the same persistence-provider source as
presentation rows. Remote/attached zmx sessions can have providerState.provider
without runtimeSettings.sessionPersistenceProvider, and those rows still need
server-side Codex/Claude/etc. promotion so sidebar agent icons come from
canonical gxserver metadata instead of client guesses.
*/
pub(crate) fn read_session_persistence_provider(session: &Value) -> Option<String> {
    read_runtime_text(session, "sessionPersistenceProvider").or_else(|| {
        session
            .get("providerState")
            .and_then(Value::as_object)
            .and_then(|state| state.get("provider"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

pub(crate) fn read_runtime_text(session: &Value, key: &str) -> Option<String> {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn read_session_text(session: &Value, key: &str) -> Option<String> {
    session
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn result_activity(result: &Value) -> Option<&str> {
    result
        .get("activity")
        .and_then(Value::as_object)
        .and_then(|activity| activity.get("activity"))
        .and_then(Value::as_str)
}
