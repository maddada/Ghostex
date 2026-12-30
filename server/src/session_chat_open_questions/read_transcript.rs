//! Brings a chat's ledger up to the end of its transcript.

use super::*;

/// The forms and pages waiting on the user in this session, reading only what its transcript
/// added since the last call. With `notify_turn`, also answers the ones the latest turn asked that
/// no turn end announced yet, and remembers them as announced. `None` when the session has no
/// transcript Ghostex reads.
pub(super) fn read_open(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    notify_turn: bool,
    mut flags: Option<&mut ReadOpenFlags>,
) -> Option<(Vec<OpenAsker>, Vec<OpenAsker>)> {
    let project_id = session.get("projectId").and_then(Value::as_str)?;
    let session_id = session.get("sessionId").and_then(Value::as_str)?;
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let published_only = |notify: bool,
                          mut flags: Option<&mut ReadOpenFlags>|
     -> Option<(Vec<OpenAsker>, Vec<OpenAsker>)> {
        let empty_times = TranscriptTagTimes::default();
        let (mut unpasted_open, mut unpasted_entries) = unpasted_published_pages(
            state,
            db,
            session,
            &[],
            notify,
            &empty_times,
            &cli_withdrawn,
            flags.as_deref_mut(),
        );
        // A chat that has not begun may hold sections too: they came with their cover.
        let (linked_open, linked_entries) = linked_pages(
            state,
            db,
            project_id,
            session_id,
            &[],
            &empty_times,
            &cli_withdrawn,
        );
        unpasted_open.extend(linked_open);
        unpasted_entries.extend(linked_entries);
        if unpasted_open.is_empty() && unpasted_entries.is_empty() {
            return None;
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
            if let Some(flags) = flags.as_deref_mut() {
                flags.resource_store_failed = true;
            }
        }
        let newly = if notify {
            unpasted_open
                .iter()
                .filter(|asker| !asker.seen_only && asker.latest_turn)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        Some((unpasted_open, newly))
    };
    let Some((agent, path, version)) = transcript_of(session, true) else {
        return published_only(notify_turn, flags);
    };
    // Read before the ledger is taken: none of it needs the ledger.
    let queued = queued_answers(db, project_id, session_id);
    let forked_at = forked_at(session);
    let mut cli_withdrawn_sorted: Vec<(String, i64)> =
        cli_withdrawn.iter().map(|(k, v)| (k.clone(), *v)).collect();
    cli_withdrawn_sorted.sort();
    let settled_key = SettledCacheKey {
        version: version.clone(),
        queued: queued.clone(),
        forked_at,
        cli_withdrawn: cli_withdrawn_sorted,
        page_records_gen: crate::visual_pages::page_records_generation(),
    };
    let key = crate::server::session_observer_key(project_id, session_id);
    let entry = get_or_insert_ledger(key)?;
    let mut ledger = entry.lock().ok()?;
    ledger.last_accessed = Some(Instant::now());
    catch_up(
        &mut ledger,
        &path,
        &version,
        agent,
        Some(&saved_ledgers_dir(state)),
    );
    ledger.note_taken_back(crate::visual_pages::taken_back_pages(&state.paths.root_dir));
    let (mut open, mut read) = if ledger.cached_settled_key.as_ref() == Some(&settled_key) {
        (
            ledger.cached_open.clone(),
            ledger.materialize_settled_entries(&ledger.cached_entry_states),
        )
    } else {
        let open = ledger.open_with(
            &queued,
            forked_at,
            |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
            &cli_withdrawn,
        );
        // The resource index: what the whole transcript holds, kept in its own table (survives a
        // restart, a compaction and a partly loaded chat).
        let entry_states = ledger.compute_settled_entry_states(
            &queued,
            forked_at,
            |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
            &cli_withdrawn,
        );
        let read = ledger.materialize_settled_entries(&entry_states);
        ledger.cached_settled_key = Some(settled_key);
        ledger.cached_open = open.clone();
        ledger.cached_entry_states = entry_states;
        (open, read)
    };
    let tag_times = ledger.tag_times.clone();
    // The rest reads pages, the database and the chat's stream with the ledger let go, and takes it
    // back only to note what was announced and what was stored.
    //
    // CDXC:Coordinators 2026-11-16 WHY:
    // gxserver hung right after a start, every request unanswered: this sweep held the ledger
    // while waiting for the emit order; the followers held the emit order while waiting for the
    // coordinator panels (`insert_coordinator_threads`); the coordinator runtime held the panels
    // while waiting for this ledger (`work_value` → `asked_question_tags`). No lock is held here
    // while another is taken now.
    //
    // CDXC:Coordinators 2026-12-08 WHY:
    // Reading every published page's questions (`unpasted_published_pages`, `page_question_counts`) under the ledger made `coordinatorWork` wait 4 to 5 s on it (`asked_question_tags`), so only the transcript catch-up and the ledger's own reading hold it now.
    drop(ledger);
    // A page counts the questions it still asks, as its Inbox row does ("0/3",
    // `page_question_counts`), not one for a page whose questions carry no tags: the bell said
    // "1 question is waiting" beside an Inbox row of 0/3.
    for asker in open
        .iter_mut()
        .filter(|asker| asker.kind == AskerKind::Page)
    {
        if let Some((answered, total)) =
            crate::visual_pages::page_question_counts(&state.paths.root_dir, &asker.id)
        {
            asker.waiting = total.saturating_sub(answered).max(1);
        }
    }
    // A coordinator's question that a work item asks waits on the item's card, not here: it is
    // counted once, as the ask (coordinators/work.rs `ask_tags`, gx-chat-core `card_tags`).
    let card_tags =
        crate::coordinators::ask_tags(db, &(project_id.to_string(), session_id.to_string()));
    let open: Vec<OpenAsker> = if card_tags.is_empty() {
        open
    } else {
        open.into_iter()
            .filter(|asker| {
                asker.tags.is_empty() || !asker.tags.iter().all(|tag| card_tags.contains(tag))
            })
            .collect()
    };
    // The sections opened through links on this session's cover pages, which no reply holds.
    let (linked_open, linked_entries) = linked_pages(
        state,
        db,
        project_id,
        session_id,
        &read,
        &tag_times,
        &cli_withdrawn,
    );
    let (unpasted_open, unpasted_entries) = unpasted_published_pages(
        state,
        db,
        session,
        &read,
        notify_turn,
        &tag_times,
        &cli_withdrawn,
        flags.as_deref_mut(),
    );
    let mut open = open;
    for asker in linked_open.into_iter().chain(unpasted_open) {
        if !open.iter().any(|known| known.id == asker.id) {
            open.push(asker);
        }
    }
    for resource in linked_entries.into_iter().chain(unpasted_entries) {
        if !read.iter().any(|known| known.id == resource.id) {
            read.push(resource);
        }
    }
    let (newly, mut stored) = {
        let mut ledger = entry.lock().ok()?;
        let newly: Vec<OpenAsker> = if notify_turn {
            open.iter()
                .filter(|asker| {
                    !asker.seen_only
                        && asker.latest_turn
                        && ledger.notified.insert(asker.id.clone())
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        (newly, std::mem::take(&mut ledger.stored))
    };
    // Stored with the ledger let go: storing announces the resources on the chat's stream, which
    // takes its emit order (see the 2026-11-16 note above).
    if !crate::session_chat_resources::store(state, db, project_id, session_id, &mut stored, read) {
        if let Some(flags) = flags.as_deref_mut() {
            flags.resource_store_failed = true;
        }
    }
    if let Ok(mut ledger) = entry.lock() {
        ledger.stored = stored;
    }
    Some((open, newly))
}

/// The session's transcript as it is now, when it has one Ghostex reads. When `refresh_remote` is
/// false, OpenCode reads only the mirror file already on disk instead of asking OpenCode over
/// HTTP (callers that hold a database write lock refresh ahead of it via [`index_only`]).
pub(super) fn transcript_of(
    session: &Value,
    refresh_remote: bool,
) -> Option<(SessionChatTranscriptAgent, PathBuf, TranscriptFileVersion)> {
    let agent =
        resolve_session_chat_transcript_agent(session_chat_agent_for_session(session).as_deref())?;
    let session_id = read_runtime_text(session, "agentSessionId");
    let session_path = read_runtime_text(session, "agentSessionPath");
    // For OpenCode, `resolve_session_chat_transcript_path` already fetches a fresh snapshot into
    // the mirror file when `refresh_remote` is true, and `resolve_session_chat_transcript_path_local`
    // checks only existing mirror files on disk with no HTTP calls.
    let path = if refresh_remote {
        resolve_session_chat_transcript_path(agent, session_id.as_deref(), session_path.as_deref())?
    } else {
        crate::session_chat_paths::resolve_session_chat_transcript_path_local(
            agent,
            session_id.as_deref(),
            session_path.as_deref(),
        )?
    };
    let version = read_transcript_file_version(&path).ok()?;
    Some((agent, path, version))
}

/// Brings `ledger` up to the end of the transcript at `path`: from where it stopped, else from the
/// copy kept in `saved_dir` when that copy still describes this file, else from the start.
pub(super) fn catch_up(
    ledger: &mut Ledger,
    path: &Path,
    version: &TranscriptFileVersion,
    agent: SessionChatTranscriptAgent,
    saved_dir: Option<&Path>,
) {
    if ledger.path == path && ledger.last_version.as_ref() == Some(version) {
        if let Some(dir) = saved_dir {
            ledger.save(dir);
        }
        return;
    }
    if ledger.path != path
        || ledger.identity != version.identity
        || version.size < ledger.incremental.offset
    {
        let notified = std::mem::take(&mut ledger.notified);
        *ledger = saved_dir
            .and_then(|dir| Ledger::restore(dir, path, version))
            .unwrap_or_else(|| Ledger {
                path: path.to_path_buf(),
                identity: version.identity.clone(),
                ..Default::default()
            });
        ledger.notified.extend(notified);
    }
    // Batches, so a first read of a long conversation never holds all of it in memory.
    let mut incremental = std::mem::take(&mut ledger.incremental);
    let mut on_batch = |messages| ledger.observe(messages);
    let read = read_incremental_transcript_messages(
        path,
        &mut incremental,
        session_chat_line_decoder(agent),
        Some(&mut on_batch),
        None,
        None,
        None,
    );
    if let Ok(messages) = read {
        ledger.observe(messages);
    }
    ledger.incremental = incremental;
    ledger.last_version = Some(version.clone());
    if let Some(dir) = saved_dir {
        ledger.save(dir);
    }
}

/// The forms and pages whose answers are on their way to the agent: waiting in the session's queue,
/// held there as a failed message card whose Retry sends them (removing the card opens them
/// again), or taken by gxserver for a send that is being typed or was typed before the transcript
/// holds it (`answers_sent.rs`).
pub(super) fn queued_answers(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, project_id, session_id)
        .queue
        .iter()
        .flat_map(|prompt| answers_page_ids(&prompt.text))
        .chain(answers_sent::sent_ids(db, project_id, session_id))
        .collect()
}
