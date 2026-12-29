//! Brings one session's open questions up to date.

use super::*;

/// The agent's last words reach its transcript a moment after the turn-end hook.
const SETTLE_DELAY: Duration = Duration::from_millis(1_500);

/// Brings the session's chat ledger up to date before a question tag is given out (a work item's
/// `item ask`, a thread's `needs-you add`), so a form or page the chat just showed is counted.
/// Blocking.
pub(crate) fn read_up_to_date(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        let _ = read_open(state, db, &session, false, None);
    }
}

/// The forms and pages waiting on the user in this session, brought up to date first. Blocking.
pub(crate) fn open_askers(state: &AppState, project_id: &str, session_id: &str) -> Vec<OpenAsker> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return Vec::new();
    };
    read_open(state, &db, &session, false, None)
        .map(|(open, _)| open)
        .unwrap_or_default()
}

/// Reads the session's transcript once into its resource index, without counting or announcing
/// anything: the backfill of a thread that is not running. Blocking.
pub(crate) fn index_only(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    // Without a transcript Ghostex can read there is nothing to index: write the empty index, so
    // the thread is not tried again every sweep.
    if read_open(state, &db, &session, false, None).is_none() {
        let mut stored = None;
        crate::session_chat_resources::store(
            state,
            &db,
            project_id,
            session_id,
            &mut stored,
            Vec::new(),
        );
    }
}

/// Brings the session's record up to date. `turn_end` is set when a turn just ended (`true` when
/// it ended idle, without attention), which may notify about the questions it asked. Blocking.
pub(crate) fn refresh(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    turn_end: Option<bool>,
) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let _ = refresh_with_session(
        state,
        &db,
        &repository,
        &session,
        project_id,
        session_id,
        turn_end,
    );
}

pub(super) struct RefreshOutcome {
    pub(super) wrote_session: bool,
    pub(super) deferred_unpasted_page: bool,
    pub(super) retry_needed: bool,
}

pub(super) fn refresh_with_session(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    session: &Value,
    project_id: &str,
    session_id: &str,
    turn_end: Option<bool>,
) -> RefreshOutcome {
    let mut wrote_session = false;
    let mut retry_needed = false;
    let mut read_flags = ReadOpenFlags::default();
    let thread = crate::coordinators::read_thread(db, project_id, session_id)
        .ok()
        .flatten();
    let is_active_thread = thread.as_ref().is_some_and(|t| !t.is_resolved());
    let resolved_cutoff_ms = thread
        .as_ref()
        .filter(|t| t.is_resolved())
        .and_then(|t| t.close_stamp())
        .and_then(crate::session_status::parse_iso_ms);
    // A coordinator's stopped threads have no sweep of their own: build the index of any that has
    // none yet, so their pages are listed (`session_chat_resources::backfill_threads`).
    let is_coordinator = crate::coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some();
    if is_coordinator {
        crate::session_chat_resources::backfill_threads(state, db, project_id, session_id);
    }
    if turn_end.is_some() {
        crate::visual_pages::clear_stale_change_requests_for_session(
            state,
            project_id,
            session_id,
            Some(chrono::Utc::now().timestamp_millis()),
        );
    }
    // Every form and page that still waits, before the ones that are only not counted (opened, asked
    // before the thread resolved) are left out of `open`: their For later marks are kept.
    let mut waiting_ids: HashSet<String> = HashSet::new();
    let (open, newly) = if is_active_thread {
        // A running thread's questions go to its coordinator, but its pages are indexed.
        let _ = read_open(state, db, session, false, Some(&mut read_flags));
        (Vec::new(), Vec::new())
    } else {
        let (mut open, mut newly) = match read_open(
            state,
            db,
            session,
            turn_end.is_some(),
            Some(&mut read_flags),
        ) {
            Some(found) => found,
            None => {
                // Even without a transcript file yet, surface any unpasted `ghostex show` pages.
                let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
                let empty_times = TranscriptTagTimes::default();
                let (unpasted_open, unpasted_entries) = unpasted_published_pages(
                    state,
                    db,
                    session,
                    &[],
                    turn_end.is_some(),
                    &empty_times,
                    &cli_withdrawn,
                    Some(&mut read_flags),
                );
                if unpasted_open.is_empty() && unpasted_entries.is_empty() {
                    return RefreshOutcome {
                        wrote_session,
                        deferred_unpasted_page: read_flags.deferred_by_grace,
                        retry_needed: retry_needed || read_flags.needs_retry(),
                    };
                }
                let mut stored = None;
                if !crate::session_chat_resources::store(
                    state,
                    db,
                    project_id,
                    session_id,
                    &mut stored,
                    unpasted_entries,
                ) {
                    retry_needed = true;
                }
                let newly = if turn_end.is_some() {
                    unpasted_open.clone()
                } else {
                    Vec::new()
                };
                (unpasted_open, newly)
            }
        };
        waiting_ids.extend(open.iter().map(|asker| asker.id.to_ascii_lowercase()));
        // A resolved thread's pre-resolve asks were already handed to its coordinator and must not
        // resurrect as pink pings later, while any new questions asked after it resolved (e.g. if
        // the user continues chatting with it directly) still count and notify.
        if let Some(cutoff_ms) = resolved_cutoff_ms {
            let after_resolve =
                |asker: &OpenAsker| asker.asked_at().is_some_and(|at| at > cutoff_ms);
            open.retain(after_resolve);
            newly.retain(after_resolve);
        }
        (open, newly)
    };
    if is_coordinator {
        settle_board_items(state, db, project_id, session_id);
    } else if !is_active_thread {
        settle_withdrawn_session_todos(state, db, project_id, session_id);
    }
    // For later questions still wait, but they are not counted and never notify. A mark whose
    // question was answered, withdrawn or asked again is forgotten; a snooze still running is
    // kept until its end whatever this reading says (`leave_out_later`).
    // A page its agent retired stops waiting here too, also when this chat showed it only after
    // the retire or its index had not listed it yet (visual_pages/retire.rs).
    let mut removed = removed_ids(session);
    let retired = crate::visual_pages::take_back_retired_pages(
        state,
        db,
        project_id,
        session_id,
        open.iter()
            .filter(|asker| asker.kind == AskerKind::Page && !removed.contains(&asker.id))
            .map(|asker| asker.id.as_str()),
    );
    removed.extend(retired);
    let (open, newly) = leave_out_removed(open, newly, &removed);
    // An opened page that waits only to be seen is still listed by every client, but not counted.
    // One whose page no longer waits (answered, its own Mark as read, withdrawn) is forgotten. The
    // session's index and, for a coordinator, its threads' pages its Inbox still lists are looked
    // through only for an open or a For later the pages above do not account for.
    let opened = opened_ids(session);
    let mut keep_opened: HashSet<String> = HashSet::new();
    let unaccounted =
        |keep: &HashSet<String>| opened_still_open(&opened, &open, keep).len() != opened.len();
    let later_unaccounted = later_ids(session)
        .iter()
        .any(|id| !waiting_ids.contains(&id.to_ascii_lowercase()));
    if !is_active_thread && (unaccounted(&keep_opened) || later_unaccounted) {
        keep_opened =
            crate::session_chat_resources::waiting_status_page_ids(db, project_id, session_id);
    }
    if is_coordinator && unaccounted(&keep_opened) {
        keep_opened.extend(crate::session_chat_resources::waiting_thread_page_ids(
            db, project_id, session_id,
        ));
    }
    // Retain opened/For later/reminded marks for any published page whose summary read failed
    // transiently, while continuing to prune settled pages whose reads succeeded.
    keep_opened.extend(read_flags.summary_read_failed_ids.iter().cloned());
    let still_opened = opened_still_open(&opened, &open, &keep_opened);
    if !is_active_thread && still_opened.len() != opened.len() {
        if write_id_list(state, db, project_id, session_id, OPENED_KEY, &still_opened).is_ok() {
            wrote_session = true;
        } else {
            retry_needed = true;
        }
    }
    let (open, newly) = leave_out_removed(open, newly, &still_opened);
    let until_value = session.pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}"));
    // Read before `later`, which leaves out what has ended: only an end that is in here is forgotten
    // below. One that passes meanwhile keeps it until its own refresh, or its question would be put
    // off with no end.
    let ended = expired(until_value);
    let later = later_ids(session);
    // CDXC:SessionChat 2026-12-27 WHY:
    // For later on a page the reader had opened, or on a coordinator's thread's page, switched back by itself seconds after the click: opened pages were already out of `open` here and thread pages never are in it, so the mark read as settled and was forgotten. What keeps a mark is that its page still waits (`waiting_ids`, `keep_opened`), not that it is counted. A page just published waits too, before this reading (`deferred_by_grace`) or its thread's index lists it.
    let mut keep_later = snoozes_running(until_value);
    for id in &later {
        let lower = id.to_ascii_lowercase();
        if !removed.contains(id)
            && (waiting_ids.contains(&lower)
                || keep_opened.contains(&lower)
                || (read_flags.deferred_by_grace
                    && crate::visual_pages::published_page_metadata(
                        &state.paths.root_dir,
                        id,
                        project_id,
                        session_id,
                    )
                    .is_some_and(|page| !page.retired && !page.answered))
                || (is_coordinator
                    && crate::visual_pages::another_sessions_page_waits(
                        &state.paths.root_dir,
                        id,
                        (project_id, session_id),
                    )))
        {
            keep_later.insert(id.clone());
        }
    }
    let (open, mut newly, still) = leave_out_later(open, newly, &later, &keep_later);
    // Q673: ensure unpasted published pages notify once even when surfaced by the 10-second sweep
    // (or when a turn-end hook was missed), and persist notified IDs so restarts do not re-ring.
    let mut sweep_unpasted_notify = false;
    if !is_active_thread
        && open
            .iter()
            .any(|asker| asker.unpasted_published && !asker.seen_only)
    {
        let mut notified_ids = read_id_list(db, project_id, session_id, PUBLISHED_NOTIFIED_KEY);
        let mut notified_changed = false;
        newly.retain(|asker| {
            !asker.unpasted_published
                || !notified_ids
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(&asker.id))
        });
        for asker in open
            .iter()
            .filter(|asker| asker.unpasted_published && !asker.seen_only)
        {
            if notified_ids
                .iter()
                .any(|known| known.eq_ignore_ascii_case(&asker.id))
            {
                continue;
            }
            notified_ids.push(asker.id.clone());
            notified_changed = true;
            // Pages that sat among the statuses because their questions had no tags come back to
            // Pings with an update (`untagged_questions`): none of them rings for that.
            if asker.tags.is_empty()
                && asker
                    .at
                    .is_some_and(|at| now_ms() - at > UNTAGGED_RING_MAX_AGE_MS)
            {
                newly.retain(|known| known.id != asker.id);
                continue;
            }
            if !newly.iter().any(|known| known.id == asker.id) {
                newly.push(asker.clone());
                sweep_unpasted_notify = true;
            }
        }
        if notified_changed {
            if notified_ids.len() > PUBLISHED_LIMIT {
                notified_ids.drain(..notified_ids.len() - PUBLISHED_LIMIT);
            }
            if write_id_list(
                state,
                db,
                project_id,
                session_id,
                PUBLISHED_NOTIFIED_KEY,
                &notified_ids,
            )
            .is_ok()
            {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
    }
    if !is_active_thread {
        // Prune expired snooze timestamps and clear their expired ids from LATER_KEY, even when
        // gxserver restarted after set_later spawned its in-memory timer, so connected clients get
        // a prompt-state frame as soon as the snooze ends.
        // A form or page whose snooze just ended is back as a reminder (`REMINDED_KEY`); one no
        // longer waiting, or put off again, stops being one.
        let reminded = session
            .pointer(&format!("/runtimeSettings/{REMINDED_KEY}"))
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut next_reminded: Vec<String> = reminded
            .iter()
            .filter(|id| {
                open.iter().any(|asker| asker.id == **id)
                    || read_flags
                        .summary_read_failed_ids
                        .contains(&id.to_ascii_lowercase())
            })
            .cloned()
            .collect();
        // One the coordinator's work has waited a day on comes back as a reminder too
        // (coordinators/question_waits.rs).
        let waited_on = if is_coordinator && !open.is_empty() {
            crate::coordinators::questions_waited_a_day_on(
                db,
                &(project_id.to_string(), session_id.to_string()),
            )
        } else {
            Default::default()
        };
        for asker in &open {
            let waited = asker
                .tags
                .iter()
                .any(|tag| waited_on.contains(&tag.to_ascii_uppercase()));
            if (waited || ended.contains(&asker.id)) && !next_reminded.contains(&asker.id) {
                next_reminded.push(asker.id.clone());
            }
        }
        if next_reminded != reminded {
            if write_id_list(
                state,
                db,
                project_id,
                session_id,
                REMINDED_KEY,
                &next_reminded,
            )
            .is_ok()
            {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
        let expired_until = !ended.is_empty();
        if expired_until {
            let _guard = lock_later();
            let mut next_until = read_until(db, project_id, session_id);
            let now = now_ms();
            if let Some(map) = next_until.as_object_mut() {
                map.retain(|id, at| !ended.contains(id) || at.as_i64().is_some_and(|at| at > now));
            }
            if write_until(db, project_id, session_id, &next_until).is_ok() {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
        // One put off again while this ran has a new end, which `session` does not know: it stays.
        let put_off_again = snoozes_running(Some(&read_until(db, project_id, session_id)));
        let dropped: HashSet<String> = session
            .pointer(&format!("/runtimeSettings/{LATER_KEY}"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| !still.iter().any(|kept| kept == id) && !put_off_again.contains(*id))
            .map(str::to_string)
            .collect();
        if !dropped.is_empty() {
            if forget_later(state, db, project_id, session_id, &dropped).is_ok() {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
    }
    let record = open_questions_record(&open);
    let recorded = session.pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"));
    let next = (!open.is_empty()).then_some(record);
    if recorded != next.as_ref() {
        if write_record(state, db, project_id, session_id, next.as_ref()).is_err() {
            return RefreshOutcome {
                wrote_session,
                deferred_unpasted_page: read_flags.deferred_by_grace,
                retry_needed: true,
            };
        }
        wrote_session = true;
    }
    if !newly.is_empty() {
        notify(
            state,
            db,
            repository,
            project_id,
            session_id,
            &newly,
            turn_end == Some(true) || sweep_unpasted_notify,
        );
    }
    RefreshOutcome {
        wrote_session,
        deferred_unpasted_page: read_flags.deferred_by_grace,
        retry_needed: retry_needed || read_flags.needs_retry(),
    }
}

/// Called from every place an agent's activity changes, beside the notification feed: a turn
/// that starts or ends brings the record up to date on a background thread, and a turn that ends
/// may notify about the questions it asked.
pub(crate) fn observe_activity(state: &AppState, params: &Map<String, Value>, result: &Value) {
    let Some(session) = result.get("session") else {
        return;
    };
    let previous = result
        .get("previousActivity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let next = result
        .pointer("/activity/activity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let id = |key: &str| {
        session
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| params.get(key).and_then(Value::as_str))
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (id("projectId"), id("sessionId")) else {
        return;
    };
    let entered_turn_end_attention = result.get("enteredAttention").and_then(Value::as_bool)
        == Some(true)
        && result
            .pointer("/activity/attentionSource")
            .and_then(Value::as_str)
            == Some(TURN_COMPLETE_ATTENTION_SOURCE);
    let ended_idle = previous == "working" && next == "idle";
    // A turn start brings the answers it was started with.
    let started = next == "working" && previous != "working";
    let turn_end = if entered_turn_end_attention || ended_idle {
        Some(ended_idle)
    } else if started {
        None
    } else {
        return;
    };
    crate::chat_search::notify_dirty();
    let state = state.clone();
    let run_settle = move || {
        if turn_end.is_some() {
            crate::coordinators::maybe_auto_convert_long_reply(&state, &project_id, &session_id);
        }
        refresh(&state, &project_id, &session_id, turn_end);
        if let Some(ended_idle) = turn_end {
            crate::session_needs_you::turn_ended(&state, &project_id, &session_id, ended_idle);
            crate::session_needs_you::note_report_suggestions(&state, &project_id, &session_id);
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            tokio::time::sleep(SETTLE_DELAY).await;
            let _ = tokio::task::spawn_blocking(run_settle).await;
        });
    } else {
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE_DELAY);
            run_settle();
        });
    }
}
