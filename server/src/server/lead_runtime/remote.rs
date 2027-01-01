use super::*;

/// Memory for watching remote lead workers (`leadRemoteLinks.v1`) across connected computers.
#[derive(Default)]
struct RemoteLeadMemory {
    idle_since: HashMap<RemoteLeadKey, i64>,
    closed_since: HashMap<RemoteLeadKey, i64>,
    in_flight: HashSet<RemoteLeadKey>,
    retry_at: HashMap<(SessionKey, RemoteLeadKey), i64>,
    send_ids: HashMap<(RemoteLeadKey, String), String>,
    /// Keyed by the link (lead, worker) that held them.
    held_reports: HashMap<(SessionKey, RemoteLeadKey), Vec<HeldThreadReport>>,
    /// Per-peer exponential backoff after unanswered snapshot polls.
    server_retry_at: HashMap<String, i64>,
    server_failure_streak: HashMap<String, u32>,
    server_recovery_epoch: HashMap<String, u64>,
}

struct RemoteLeadDelivery {
    link: RemoteLeadLink,
    report: LeadReport,
    sender: crate::coordinators::MessageSender,
    message_id: Option<String>,
    activity_ms: Option<i64>,
    computer: Option<crate::connected_computers::ConnectedComputer>,
}

pub(super) fn start_remote_lead_runtime(state: Arc<AppState>) {
    let memory = Arc::new(Mutex::new(RemoteLeadMemory::default()));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(REMOTE_TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let (ticking, ticking_memory) = (state.clone(), memory.clone());
            let deliveries =
                tokio::task::spawn_blocking(move || tick_remote(&ticking, &ticking_memory))
                    .await
                    .unwrap_or_default();
            for delivery in deliveries {
                tokio::spawn(deliver_remote(state.clone(), memory.clone(), delivery));
            }
        }
    });
}

fn remote_lead_sender(
    link: &RemoteLeadLink,
    row: Option<&Value>,
) -> crate::coordinators::MessageSender {
    let global_ref =
        crate::ids::create_global_session_ref(&link.server_id, &link.project_id, &link.session_id);
    let title = row
        .and_then(|r| r.get("title").and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| link.title.clone());
    let agent_name = row
        .and_then(|r| {
            r.get("agentName")
                .or_else(|| r.get("agentId"))
                .and_then(Value::as_str)
        })
        .unwrap_or("Agent")
        .to_string();
    let agent_id = row
        .and_then(|r| r.get("agentId").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    let agent_session_id = row
        .and_then(|r| r.get("agentSessionId").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    crate::coordinators::MessageSender {
        agent_name,
        title,
        session_id: link.session_id.clone(),
        agent_id,
        agent_session_id,
        global_ref,
    }
}

/// Runs `work` (a request to another computer, up to 15s) with the remote watcher's memory
/// unlocked, so deliveries finishing meanwhile don't wait on it, and locks it again after.
fn without_lock<'a, T>(
    shared: &'a Mutex<RemoteLeadMemory>,
    guard: std::sync::MutexGuard<'a, RemoteLeadMemory>,
    work: impl FnOnce() -> T,
) -> (std::sync::MutexGuard<'a, RemoteLeadMemory>, T) {
    drop(guard);
    let value = work();
    (
        shared.lock().unwrap_or_else(|error| error.into_inner()),
        value,
    )
}

fn tick_remote(state: &AppState, shared: &Mutex<RemoteLeadMemory>) -> Vec<RemoteLeadDelivery> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let links = list_remote_lead_links(&db);
    let Ok(mut memory) = shared.lock() else {
        return Vec::new();
    };
    let keys: HashSet<RemoteLeadKey> = links.iter().map(RemoteLeadLink::remote_key).collect();
    // Held progress belongs to the link (lead and worker) that produced it: a worker moved to
    // another lead drops what it held for the first, instead of sending it to the new one.
    let pairs: HashSet<(SessionKey, RemoteLeadKey)> = links
        .iter()
        .map(|link| (link.lead_key(), link.remote_key()))
        .collect();
    memory.idle_since.retain(|k, _| keys.contains(k));
    memory.closed_since.retain(|k, _| keys.contains(k));
    memory.send_ids.retain(|(k, _), _| keys.contains(k));
    memory.held_reports.retain(|k, _| pairs.contains(k));
    memory.retry_at.retain(|k, _| pairs.contains(k));
    if links.is_empty() {
        memory.server_retry_at.clear();
        memory.server_failure_streak.clear();
        memory.server_recovery_epoch.clear();
        return Vec::new();
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let now = now_ms();
    let mut by_server: std::collections::BTreeMap<String, Vec<RemoteLeadLink>> =
        std::collections::BTreeMap::new();
    for link in links {
        by_server
            .entry(link.server_id.clone())
            .or_default()
            .push(link);
    }
    memory
        .server_retry_at
        .retain(|server_id, _| by_server.contains_key(server_id));
    memory
        .server_failure_streak
        .retain(|server_id, _| by_server.contains_key(server_id));
    memory
        .server_recovery_epoch
        .retain(|server_id, _| by_server.contains_key(server_id));
    let mut deliveries = Vec::new();
    for (server_id, server_links) in by_server {
        let Some(computer) = crate::connected_computers::find(&server_id) else {
            continue;
        };
        if !computer.agent_access {
            continue;
        }
        let current_epoch = crate::connected_computers::reachability::route_recovery_epoch(
            &server_id,
            crate::connected_computers::reachability::Route::Direct,
        );
        if memory
            .server_recovery_epoch
            .get(&server_id)
            .is_some_and(|seen| *seen != current_epoch)
        {
            memory.server_retry_at.remove(&server_id);
            memory.server_failure_streak.remove(&server_id);
            memory
                .server_recovery_epoch
                .insert(server_id.clone(), current_epoch);
        }
        if crate::connected_computers::reachability::in_cooldown(
            &server_id,
            crate::connected_computers::reachability::Route::Direct,
        ) || memory
            .server_retry_at
            .get(&server_id)
            .is_some_and(|at| now < *at)
        {
            continue;
        }
        let started_epoch = current_epoch;
        // Only these workers (`onlySessions`); an older gxserver sends its whole snapshot.
        let only_sessions: Vec<Value> = server_links
            .iter()
            .map(|link| json!({ "projectId": link.project_id, "sessionId": link.session_id }))
            .collect();
        let (guard, snapshot) = without_lock(shared, memory, || {
            remote_rpc(
                &computer,
                "/api/readPresentationSnapshot",
                json!({ "onlySessions": only_sessions, "sessionsOnly": true }),
            )
        });
        memory = guard;
        let Some(snapshot) = snapshot else {
            let streak = memory
                .server_failure_streak
                .entry(server_id.clone())
                .or_insert(0);
            *streak = streak.saturating_add(1);
            let backoff = crate::connected_computers::reachability::cooldown_for_failures(*streak);
            memory
                .server_retry_at
                .insert(server_id.clone(), now_ms() + backoff.as_millis() as i64);
            memory
                .server_recovery_epoch
                .insert(server_id.clone(), started_epoch);
            continue;
        };
        let recovered_epoch = crate::connected_computers::reachability::record_success(
            &server_id,
            crate::connected_computers::reachability::Route::Direct,
        );
        memory.server_retry_at.remove(&server_id);
        memory.server_failure_streak.remove(&server_id);
        memory
            .server_recovery_epoch
            .insert(server_id.clone(), recovered_epoch);
        // The peer answers `{ snapshot: { sessions: [...] } }` (as the remote coordinator
        // watcher reads it); reading `sessions` at the top found nothing, so every worker
        // looked closed.
        let rows: Vec<Value> = snapshot
            .pointer("/snapshot/sessions")
            .or_else(|| snapshot.get("sessions"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for link in server_links {
            let remote_key = link.remote_key();
            let lead_key = link.lead_key();
            let retry_key = (lead_key.clone(), remote_key.clone());
            let lead = repository
                .get_session(&lead_key.0, &lead_key.1)
                .ok()
                .flatten();
            if lead.is_none() || became_coordinator_side(&db, &lead_key) {
                let _ = crate::agents::lead_links::delete_remote_lead_link(&db, &remote_key);
                continue;
            }
            let lead_open = lead.as_ref().is_some_and(running_or_sleeping);
            let lead_compacting = is_holding_reports(&lead_key);
            let row = rows.iter().find(|r| {
                r.get("projectId").and_then(Value::as_str) == Some(link.project_id.as_str())
                    && r.get("sessionId").and_then(Value::as_str) == Some(link.session_id.as_str())
            });
            let observed = observe_remote_session(row);
            let next_state = match observed {
                RemoteObservation::Working => "working",
                RemoteObservation::Waiting => "waiting",
                RemoteObservation::Idle => "idle",
                RemoteObservation::Sleeping => "sleeping",
                RemoteObservation::Closed => "closed",
            };
            let next_title = row
                .and_then(|r| r.get("title").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let state_changed = link.last_state != next_state
                || next_title.as_deref().is_some_and(|t| t != link.title)
                || (observed == RemoteObservation::Working && !link.observed_working);
            if state_changed {
                let _ = update_remote_lead_link(&db, &remote_key, |entry| {
                    entry.last_state = next_state.to_string();
                    if let Some(title) = &next_title {
                        entry.title = title.clone();
                    }
                    if observed == RemoteObservation::Working {
                        entry.observed_working = true;
                    }
                });
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    &lead_key.0,
                    &lead_key.1,
                );
            }
            if memory.in_flight.contains(&remote_key)
                || memory.retry_at.get(&retry_key).is_some_and(|at| now < *at)
            {
                continue;
            }
            if link.owed_since.is_none() {
                memory.idle_since.remove(&remote_key);
                memory.closed_since.remove(&remote_key);
                if let Some(held) = memory
                    .held_reports
                    .get(&retry_key)
                    .filter(|list| !list.is_empty())
                    .cloned()
                {
                    let oldest = held.first().map(|h| h.held_at_ms).unwrap_or(now);
                    let newest = held.last().map(|h| h.held_at_ms).unwrap_or(now);
                    let closed = observed == RemoteObservation::Closed;
                    let due = closed
                        || now - oldest >= held_report_max_age_ms()
                        || now - newest >= held_report_idle_flush_ms();
                    if due && lead_open && (!lead_compacting || closed) {
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report: LeadReport::HeldFlush { held },
                            message_id: None,
                            activity_ms: None,
                            computer: Some(computer.clone()),
                        });
                    }
                }
                continue;
            }
            match observed {
                RemoteObservation::Working => {
                    memory.idle_since.remove(&remote_key);
                    memory.closed_since.remove(&remote_key);
                }
                RemoteObservation::Closed => {
                    memory.idle_since.remove(&remote_key);
                    let since = *memory.closed_since.entry(remote_key.clone()).or_insert(now);
                    if lead_open && now - since >= CLOSED_GRACE_MS {
                        let held = memory
                            .held_reports
                            .get(&retry_key)
                            .cloned()
                            .unwrap_or_default();
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report: LeadReport::Closed { held },
                            message_id: None,
                            activity_ms: None,
                            computer: Some(computer.clone()),
                        });
                    }
                }
                RemoteObservation::Waiting => {
                    memory.idle_since.remove(&remote_key);
                    memory.closed_since.remove(&remote_key);
                    if !lead_open {
                        continue;
                    }
                    let (guard, chat) = without_lock(shared, memory, || {
                        remote_rpc(
                            &computer,
                            "/api/readSessionChat",
                            json!({
                                "projectId": link.project_id,
                                "sessionId": link.session_id,
                                "limit": 6,
                                "omitPictures": true,
                            }),
                        )
                    });
                    memory = guard;
                    if memory.in_flight.contains(&remote_key) {
                        continue;
                    }
                    // Nothing says what it asks (its chat could not be read): the next pass looks again.
                    let Some((prompt_key, summary)) = chat
                        .as_ref()
                        .and_then(waiting_prompt)
                        .or_else(|| wait_without_prompt(row, chat.is_some(), None))
                    else {
                        continue;
                    };
                    if link.reported_prompt_key.as_deref() != Some(prompt_key.as_str()) {
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report: LeadReport::Waiting {
                                key: prompt_key,
                                summary,
                                relayed: false,
                            },
                            message_id: None,
                            activity_ms: None,
                            computer: Some(computer.clone()),
                        });
                    }
                }
                RemoteObservation::Idle | RemoteObservation::Sleeping => {
                    memory.closed_since.remove(&remote_key);
                    let since = *memory.idle_since.entry(remote_key.clone()).or_insert(now);
                    if now - since < FINISH_STABILITY_MS {
                        continue;
                    }
                    let act_ms = row.and_then(activity_marker_ms);
                    let moved = link.observed_working
                        || match (act_ms, link.checked_activity_ms) {
                            (Some(now_act), Some(prev)) => now_act > prev,
                            (Some(_), None) => true,
                            (None, _) => true,
                        };
                    if !moved {
                        continue;
                    }
                    let (guard, chat) = without_lock(shared, memory, || {
                        remote_rpc(
                            &computer,
                            "/api/readSessionChat",
                            json!({
                                "projectId": link.project_id,
                                "sessionId": link.session_id,
                                "limit": 12,
                                "omitPictures": true,
                            }),
                        )
                    });
                    memory = guard;
                    if memory.in_flight.contains(&remote_key) {
                        continue;
                    }
                    let Some(chat) = chat else {
                        continue;
                    };
                    let Some((msg_id, mut message)) = last_assistant_message(&chat) else {
                        continue;
                    };
                    // A marked message a newer unmarked turn followed (a background job's
                    // hand-back) still goes; the newest message's id settles both.
                    if let Some(marker) = link.report_marker.as_deref() {
                        if !starts_with_marker(&message, marker) {
                            if let Some(marked) = newest_marked_unreported(
                                &chat,
                                marker,
                                link.reported_message_id.as_deref(),
                            ) {
                                message = marked;
                            }
                        }
                    }
                    if msg_id.is_some() && msg_id == link.reported_message_id {
                        continue;
                    }
                    if let Some(marker) = link.report_marker.as_deref() {
                        if !starts_with_marker(&message, marker) {
                            let _ = update_remote_lead_link(&db, &remote_key, |entry| {
                                if entry.owed_since == link.owed_since {
                                    entry.owed_since = None;
                                    entry.observed_working = false;
                                }
                                entry.reported_message_id = msg_id.clone();
                                entry.checked_activity_ms = act_ms;
                                entry.reported_at = Some(crate::presentation::now_iso());
                            });
                            memory.idle_since.remove(&remote_key);
                            continue;
                        }
                    } else if should_hold_finished_text(&message)
                        && !crate::visual_pages::has_page_blocks(&message)
                    {
                        memory
                            .held_reports
                            .entry(retry_key.clone())
                            .or_default()
                            .push(HeldThreadReport::new(&message, now));
                        let _ = update_remote_lead_link(&db, &remote_key, |entry| {
                            if entry.owed_since == link.owed_since {
                                entry.owed_since = None;
                                entry.observed_working = false;
                            }
                            entry.reported_message_id = msg_id.clone();
                            entry.checked_activity_ms = act_ms;
                            entry.reported_at = Some(crate::presentation::now_iso());
                        });
                        memory.idle_since.remove(&remote_key);
                        continue;
                    }
                    let held = memory
                        .held_reports
                        .get(&retry_key)
                        .cloned()
                        .unwrap_or_default();
                    let report = LeadReport::Finished {
                        message,
                        reply_at: act_ms,
                        earlier: Vec::new(),
                        held,
                    };
                    if lead_open && (!lead_compacting || report.is_urgent()) {
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report,
                            message_id: msg_id,
                            activity_ms: act_ms,
                            computer: Some(computer.clone()),
                        });
                    }
                }
            }
        }
    }
    deliveries
}

async fn deliver_remote(
    state: Arc<AppState>,
    memory: Arc<Mutex<RemoteLeadMemory>>,
    mut delivery: RemoteLeadDelivery,
) {
    let remote_key = delivery.link.remote_key();
    let lead_key = delivery.link.lead_key();
    let retry_key = (lead_key.clone(), remote_key.clone());
    // Forward any Live page blocks published on the remote computer into the lead's local chat so
    // the user can view and answer them directly without opening the remote machine.
    if let (LeadReport::Finished { message, .. }, Some(computer)) =
        (&mut delivery.report, delivery.computer.clone())
    {
        if crate::visual_pages::has_page_blocks(message) {
            let lead_ref = crate::ids::create_global_session_ref(
                state.metadata.server_id.as_str(),
                &lead_key.0,
                &lead_key.1,
            );
            let state_clone = state.clone();
            let raw = message.clone();
            if let Ok(forwarded) = tokio::task::spawn_blocking(move || {
                crate::visual_pages::forward_thread_pages(
                    &state_clone,
                    &lead_ref,
                    &raw,
                    |page_id| {
                        let answer = remote_rpc(
                            &computer,
                            crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                            json!({ "pageId": page_id }),
                        )?;
                        crate::visual_pages::ForwardPage::from_answer(&answer).map(|page| {
                            page.with_videos(|params| {
                                remote_rpc(
                                    &computer,
                                    crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                                    params,
                                )
                            })
                        })
                    },
                )
            })
            .await
            {
                *message = forwarded.message;
                for missing in &forwarded.missing_videos {
                    message.push_str(&format!("\n\n({missing})"));
                }
                // A page that could not be copied keeps its block for the other computer: say so,
                // so the Lead can publish it from there instead of the report hiding the miss.
                if !forwarded.failures.is_empty() {
                    let computer_name = delivery
                        .computer
                        .as_ref()
                        .map(|computer| computer.name.clone())
                        .unwrap_or_default();
                    message.push_str(&format!(
                        "\n\n(Ghostex could not copy {} of its pages to this computer: {}. Publish it here with `ghostex show --computer \"{computer_name}\" <its file>`.)",
                        forwarded.failures.len(),
                        forwarded.failures.join("; "),
                    ));
                }
            }
        }
    }
    let clears_held = matches!(
        delivery.report,
        LeadReport::Finished { .. }
            | LeadReport::HeldFlush { .. }
            | LeadReport::Closed { .. }
            | LeadReport::Ended { .. }
    );
    let body = report_text(&delivery.report, &delivery.sender.global_ref);
    let message = agent_message(&delivery.sender, &body);
    let ledger_key = (remote_key.clone(), message.clone());
    let send_id = memory
        .lock()
        .map(|mut memory| {
            memory
                .send_ids
                .entry(ledger_key.clone())
                .or_insert_with(|| Uuid::new_v4().to_string())
                .clone()
        })
        .unwrap_or_else(|_| Uuid::new_v4().to_string());
    let sent = send_to_coordinator(&state, &lead_key, &message, &send_id).await;
    if sent.is_ok() {
        let settle_state = state.clone();
        let remote_key_settle = remote_key.clone();
        let lead_key_settle = lead_key.clone();
        let report = delivery.report;
        let msg_id = delivery.message_id;
        let act_ms = delivery.activity_ms;
        let owed_at_send = delivery.link.owed_since.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&settle_state.paths) else {
                return;
            };
            if !read_remote_lead_link(
                &db,
                &remote_key_settle.0,
                &remote_key_settle.1,
                &remote_key_settle.2,
            )
            .is_some_and(|now| now.lead_key() == lead_key_settle)
            {
                return;
            }
            let _ = update_remote_lead_link(&db, &remote_key_settle, |entry| match &report {
                LeadReport::Finished { .. } => {
                    // CDXC:LeadLinks 2026-12-24 WHY: a task the Lead sent while this report was on its
                    // way is still owed one; clearing it here meant its result never came back.
                    if entry.owed_since == owed_at_send {
                        entry.owed_since = None;
                        entry.observed_working = false;
                    }
                    entry.reported_prompt_key = None;
                    entry.reported_quiet_since = None;
                    entry.reported_message_id = msg_id.clone();
                    entry.checked_activity_ms = act_ms;
                    entry.reported_at = Some(crate::presentation::now_iso());
                }
                LeadReport::Closed { .. } | LeadReport::Ended { .. } => {
                    entry.owed_since = None;
                    entry.observed_working = false;
                    entry.reported_at = Some(crate::presentation::now_iso());
                }
                LeadReport::Waiting { key, .. } => {
                    entry.reported_prompt_key = Some(key.clone());
                }
                LeadReport::Quiet { since, .. } => {
                    entry.reported_quiet_since = Some(*since);
                }
                LeadReport::HeldFlush { .. } | LeadReport::Unread { .. } => {}
            });
        })
        .await;
    }
    if let Ok(mut memory) = memory.lock() {
        memory.in_flight.remove(&remote_key);
        match &sent {
            Ok(()) => {
                memory.send_ids.remove(&ledger_key);
                memory.retry_at.remove(&retry_key);
                memory.idle_since.remove(&remote_key);
                if clears_held {
                    memory.held_reports.remove(&retry_key);
                }
            }
            Err(_) => {
                memory.retry_at.insert(retry_key, now_ms() + RETRY_AFTER_MS);
            }
        }
    }
}

/// The newest assistant message of a remote chat that starts with `marker`, written in the current
/// task: after the newest message someone sent (the lead's task, or the user's) and after the last
/// reported one (`reported_id`), so a marked answer from before the link is never sent as today's.
/// A message that also called a tool was written mid-turn, never a turn's final message.
fn newest_marked_unreported(
    chat: &Value,
    marker: &str,
    reported_id: Option<&str>,
) -> Option<String> {
    let messages = chat.get("messages").and_then(Value::as_array)?;
    for message in messages.iter().rev() {
        if reported_id.is_some() && message.get("id").and_then(Value::as_str) == reported_id {
            return None;
        }
        if message.get("role").and_then(Value::as_str) == Some("user")
            && message.get("queued").and_then(Value::as_bool) != Some(true)
        {
            return None;
        }
        let called_tool = message
            .get("blocks")
            .and_then(Value::as_array)
            .is_some_and(|blocks| {
                blocks.iter().any(|block| {
                    block
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind.starts_with("tool"))
                })
            });
        if called_tool {
            continue;
        }
        let one = json!({ "messages": [message] });
        if let Some((_, text)) = last_assistant_message(&one) {
            if starts_with_marker(&text, marker) {
                return Some(text);
            }
        }
    }
    None
}
