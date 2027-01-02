//! The coordinator board's requests.

use super::*;

pub(crate) fn handle_coordinator_http(
    state: &AppState,
    endpoint_path: &str,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    handle_coordinator_http_with_caller(state, endpoint_path, db, repository, params, false)
}

pub(crate) fn handle_coordinator_http_with_caller(
    state: &AppState,
    endpoint_path: &str,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    owner_caller: bool,
) -> std::result::Result<Value, DomainStateError> {
    // A GBot's chat keeps what it remembers in its bot's memory (server/src/gbots/memory/ops.rs).
    if let Some(answer) = crate::gbots::gbot_coordinator_remember(state, endpoint_path, db, params)?
    {
        return Ok(answer);
    }
    // A Needs you to-do's Done, answer, Reply or Dismiss (session_needs_you/), which its dock row
    // sends as a coordinator ask's answer naming the to-do's tag.
    if let Some(answer) = crate::session_needs_you::route_board_answer(
        state,
        endpoint_path,
        db,
        repository,
        params,
        owner_caller,
    )? {
        return Ok(answer);
    }
    // An ask a thread made with `ghostex needs-you add`: once the user answers it here, the
    // thread hears the answer too (session_needs_you/thread.rs).
    let thread_ask = crate::session_needs_you::thread_ask_of(db, endpoint_path, params);
    // A Ping Ghostex filed for a worker's waiting question card (coordinators/
    // worker_question_ping.rs): checked against the card before the answer is recorded, so an
    // answer to a card that already ended is refused and the ask stays as it is.
    let _answering = thread_ask
        .as_ref()
        .and_then(|ask| coordinators::worker_question_answer_lock(state, ask));
    if let Some(ask) = thread_ask.as_ref().filter(|_| _answering.is_some()) {
        if let Some(checked) =
            coordinators::check_worker_question_answer(state, db, repository, ask, params)
        {
            checked?;
        }
    }
    // An ask takes the next free tag: the chat's ledger is read up to now first, so a form or page
    // the chat showed seconds ago is counted, not only what the last sweep read.
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("ask")
    {
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        crate::session_chat_open_questions::read_up_to_date(
            state,
            db,
            repository,
            text("projectId"),
            text("sessionId"),
        );
    }
    let before = coordinators::control::texts_before(db, endpoint_path, params)?;
    let mut output =
        coordinators::handle_coordinator_endpoint(endpoint_path, db, repository, params)?;
    if let Some(before) = before {
        // It is saved by now, so a list that can't be written is no reason to say it isn't.
        if let Err(error) = before.note(db, owner_caller) {
            eprintln!("coordinator: latest changes not written: {}", error.message);
        }
    }
    // CDXC:Notifications 2026-12-23 (GitHub #2069, Q1126/Q1127): a worker filing an ask directly
    // via `coordinator item ask` alerts once from its coordinator, matching `needs-you add` and
    // 60s built-in question Pings.
    // CDXC:Notifications 2026-12-31: a coordinator's own `item ask` alerts the same way, and the end
    // of its turn then says nothing (`its_ask_rang` in coordinators/quiet_turn_end.rs).
    let worker_scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("ask")
        && output.result.get("alreadyOpen").is_none()
        && (worker_scoped || own_ask_rings(db, params))
    {
        let text = |v: &Value, key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let param = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let worker = (param("projectId"), param("sessionId"));
        let coord = if worker_scoped {
            (
                text(&output.result, "coordinatorProjectId"),
                text(&output.result, "coordinatorSessionId"),
            )
        } else {
            worker.clone()
        };
        let ask_title = params
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let holds = params.get("holds").and_then(Value::as_bool) == Some(true);
        let tag = output.result["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|ask| ask["open"] == true)
            .filter_map(|ask| ask["tag"].as_str())
            .max_by_key(|tag| tag.trim_start_matches('Q').parse::<u64>().unwrap_or(0))
            .unwrap_or_default()
            .to_string();
        if !coord.0.is_empty() && !coord.1.is_empty() && !ask_title.is_empty() {
            crate::notification_feed::notify_coordinator_worker_ask(
                state,
                db,
                repository,
                &coord,
                &worker,
                &tag,
                &[ask_title],
                holds,
                holds,
            );
        }
    }
    if matches!(
        endpoint_path,
        "/api/coordinatorBoard" | "/api/coordinatorWork"
    ) && matches!(
        params.get("op").and_then(Value::as_str),
        Some("answer" | "reply" | "cancel" | "settle" | "snooze")
    ) {
        let coord = if output.result.get("workerScoped") == Some(&Value::Bool(true)) {
            (
                output.result["coordinatorProjectId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                output.result["coordinatorSessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            (
                params
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        if !coord.0.is_empty() && !coord.1.is_empty() {
            crate::notification_feed::clear_coordinator_worker_ask_if_none_open(state, db, &coord);
        }
    }
    if let Some(ask) = thread_ask {
        // The answer goes to the worker's own card, not as a message (worker_question_ping.rs).
        if let Some(forwarded) = coordinators::take_worker_question_answer(state, db, &ask, params)
        {
            if forwarded {
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("forwardedToThread".to_string(), json!(true));
                    obj.insert("noteKept".to_string(), json!(true));
                }
            }
        } else if let Some(((project_id, session_id), reopened)) =
            crate::session_needs_you::forward_answer(db, repository, &ask, params, owner_caller)
        {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state,
                &project_id,
                &session_id,
            );
            if reopened {
                let _ = crate::server::schedule_presentation_session_delta(
                    state,
                    db,
                    repository,
                    &project_id,
                    &session_id,
                );
            }
            republish_session_chat(state, &project_id, &session_id);
            if let Some(obj) = output.result.as_object_mut() {
                obj.insert("forwardedToThread".to_string(), json!(true));
                obj.insert("noteKept".to_string(), json!(true));
                if reopened {
                    obj.insert("reopenedThread".to_string(), json!(true));
                }
            }
        }
    }
    // Coordinators v2: whenever a work item moves to `done` (by a worker thread or the
    // coordinator), post a silent status note (`S<n>`) into the coordinator's Statuses Inbox
    // automatically unless already done, explicitly suppressed (`noStatus: true`), the worker
    // already published a status Live page this turn, or the task only produced an open question
    // Live page that is already sitting in the user's Pings / Needs you.
    //
    // CDXC:Coordinators 2026-12-09 DECISION:
    // User (W186): "you already sent me, as a ping, as needs you, the triage live page. In that
    // case, you do not need to send me again the status that you finished creating the live page.
    // This doesn't make any sense. I can already see the live page, so you don't need to say it
    // again."
    // When `landed` is `none` (or omitted) and the work item or worker already has an active,
    // unanswered, unretired question Live page in Needs you for this task, skip the redundant
    // `Done:` status card. Real outcomes (`landed` = `main`/`app`/`release`/`phone`, work after
    // the page was answered, or items without an open question Live page Ping) still post.
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("done")
        && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        && params.get("noStatus").and_then(Value::as_bool) == Some(true)
        && output.result.get("workerScoped") == Some(&Value::Bool(true))
    {
        let caller_key = (
            params
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        coordinators::note_thread_item_done_delivery(&caller_key, "no status card (--no-status)");
    }
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("done")
        && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        && params.get("noStatus").and_then(Value::as_bool) != Some(true)
        && params.get("byUser").and_then(Value::as_bool) != Some(true)
    {
        let worker_scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
        let caller_key = (
            params
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        let (coord_pid, coord_sid) = if worker_scoped {
            (
                output.result["coordinatorProjectId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                output.result["coordinatorSessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            caller_key.clone()
        };
        let landed = output.result["landed"].as_str().unwrap_or_default().trim();
        let summary = output.result["now"]
            .as_str()
            .or_else(|| params.get("text").and_then(Value::as_str))
            .map(str::trim)
            .unwrap_or_default();
        let page_coverage = classify_done_page_coverage(
            state,
            db,
            worker_scoped,
            &caller_key,
            &coord_pid,
            &coord_sid,
            summary,
            &output.result,
        );
        let coord_key = (coord_pid.clone(), coord_sid.clone());
        let is_v2 = !coord_pid.is_empty()
            && !coord_sid.is_empty()
            && crate::coordinators::is_coordinator_v2(db, &coord_key);
        // CDXC:Coordinators 2026-12-12 DECISION (Q1105-Q1107 `server-completion-gate`,
        // `explicit-milestone-only`, `hold-subitem-done`):
        // Hold mid-step Done cards out of Inbox > Finished while the item's parent, children,
        // undone steps, or active shared-request (`R#`) siblings are still open (unless the caller
        // explicitly passed `--checkpoint` because the user asked for a mid-way check-in). When
        // the last piece finishes, post ONE consolidated Finished card covering all pieces.
        let checkpoint = params.get("checkpoint").and_then(Value::as_bool) == Some(true);
        let done_item_num = output.result["number"].as_i64().unwrap_or(0);
        let gate_outcome = if is_v2 && done_item_num > 0 {
            crate::coordinators::list_work_items(db, &coord_key)
                .map(|all_items| {
                    crate::coordinators::assess_item_done_gate(
                        &all_items,
                        done_item_num,
                        checkpoint,
                    )
                })
                .unwrap_or(crate::coordinators::CompletionGateOutcome::PostSingle)
        } else {
            crate::coordinators::CompletionGateOutcome::PostSingle
        };
        // `item done --link-purpose <purpose>=<url>`: keep what each Live page is for on its
        // record, also when this piece is held for a later consolidated Finished card.
        let declared_purposes = declared_link_purposes(&params);
        for (url, purpose) in &declared_purposes {
            if let Some(page_id) = crate::visual_pages::page_id_of(url) {
                crate::visual_pages::note_page_purpose(&state.paths.root_dir, &page_id, *purpose);
            }
        }
        // A v1 coordinator posts no cards of its own, but what an agent asks the user to check still
        // has to reach them.
        let asks_review = crate::session_needs_you::review_what_to_check(params.get("review"))
            .is_ok_and(|what| what.is_some());
        if is_v2 || asks_review {
            // CDXC:Coordinators 2026-12-12 DECISION (Q1112-Q1114 "One result per task in Inbox"):
            // User, after W22 posted both Q24 ("Choose a look for How Ghostex works") in Pings
            // and unread S11 ("Six onboarding designs ready") in Finished because `--landed main`
            // bypassed W186, while W24's AWS finding (`--landed none`) was buried in Recent:
            // "please just to keep it simple. if there's no live page, and some work was completed
            // i dont mind getting status about it. but if work is finished and i already got live
            // page about it then no need for status telling me to look at the fucking live page.
            // the live page is already in my inbox maan. it's sooo simple"
            // - Q1112 `fold-into-ping`: when an open question Live page already sits in Pings,
            //   NEVER post an unread Finished card (even if `--landed main` also landed a small
            //   fix; log any bundled side fix quietly into Recent with the open page demoted out
            //   of the footer action button).
            // - Q1113 (user note): when no Live page covers this task, completed work posts unread
            //   in Finished by default (both landed code and non-code findings like W24), staying
            //   quiet in Recent only when closing a `--landed none` item right after the user
            //   answered its ask/page (`recently_answered`, Q1093) or when `--no-status` is passed.
            // - Q1114 `demote-old-page-cta` + `honest-digest-no-wake`: demote already-answered,
            //   opened/seen, retired, or open-ping Live pages out of the footer action button into
            //   collapsed Details, and record exact Inbox placement on `ThreadTurnSelfAction`.
            if !matches!(
                gate_outcome,
                crate::coordinators::CompletionGateOutcome::HoldMidstep { .. }
            ) {
                crate::coordinators::settle_held_done_cards(
                    db,
                    &coord_key,
                    done_item_num,
                    &gate_outcome,
                );
            }
            let done_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            match page_coverage {
                DonePageCoverage::StatusPage => {
                    crate::coordinators::forget_line(db, &coord_key, &done_ref);
                    if let Some(obj) = output.result.as_object_mut() {
                        obj.insert("statusDelivery".to_string(), json!("covered-by-page"));
                    }
                    if worker_scoped {
                        coordinators::note_thread_item_done_delivery(
                            &caller_key,
                            "covered by status Live page in Finished",
                        );
                    }
                }
                DonePageCoverage::OpenQuestionPage { page_ids }
                    if landed.is_empty() || landed.eq_ignore_ascii_case("none") =>
                {
                    let _ = page_ids;
                    crate::coordinators::forget_line(db, &coord_key, &done_ref);
                    if let Some(obj) = output.result.as_object_mut() {
                        obj.insert("statusDelivery".to_string(), json!("covered-by-page"));
                    }
                    if worker_scoped {
                        coordinators::note_thread_item_done_delivery(
                            &caller_key,
                            "covered by open Live page in Pings",
                        );
                    }
                }
                other_coverage => {
                    let open_question_pages: Vec<String> = match other_coverage {
                        DonePageCoverage::OpenQuestionPage { page_ids } => page_ids,
                        _ => Vec::new(),
                    };
                    let has_open_question_page = !open_question_pages.is_empty();
                    if has_open_question_page {
                        crate::coordinators::forget_line(db, &coord_key, &done_ref);
                    }
                    match gate_outcome {
                        crate::coordinators::CompletionGateOutcome::HoldMidstep {
                            held_for,
                            parent_ready_to_close,
                        } => {
                            if let Some(parent_ref) = parent_ready_to_close {
                                crate::coordinators::record_coordinator_digest(
                                    db,
                                    &coord_key,
                                    &format!(
                                        "All sub-items of {parent_ref} are done; close {parent_ref} to post the final Finished card."
                                    ),
                                );
                            }
                            let text_of = |key: &str| {
                                output.result[key]
                                    .as_str()
                                    .map(str::trim)
                                    .unwrap_or_default()
                                    .to_string()
                            };
                            crate::coordinators::hold_done_card(
                                db,
                                &coord_key,
                                crate::coordinators::HeldDoneCard {
                                    item: done_item_num,
                                    headline: text_of("doneHeadline"),
                                    note: text_of("doneNote"),
                                    thread: text_of("threadTitle"),
                                },
                            );
                            if let Some(obj) = output.result.as_object_mut() {
                                obj.insert("statusDelivery".to_string(), json!("held-midstep"));
                                obj.insert("heldFor".to_string(), json!(held_for));
                            }
                            if worker_scoped {
                                coordinators::note_thread_item_done_delivery(
                                    &caller_key,
                                    "held mid-step in In progress",
                                );
                            }
                        }
                        gate @ (crate::coordinators::CompletionGateOutcome::PostSingle
                        | crate::coordinators::CompletionGateOutcome::PostConsolidated {
                            ..
                        }) => {
                            let headline = output.result["doneHeadline"]
                                .as_str()
                                .or_else(|| output.result["title"].as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Completed update");
                            let note = output.result["doneNote"]
                                .as_str()
                                .or_else(|| params.get("note").and_then(Value::as_str))
                                .map(str::trim)
                                .unwrap_or_default();
                            let release = output.result["release"]
                                .as_str()
                                .map(str::trim)
                                .unwrap_or_default();
                            let item_ref = output.result["ref"].as_str().unwrap_or_default();
                            let mut links = result_link_urls(&output.result);
                            let (effective_landed, effective_release, consolidated_note) = match gate
                            {
                                crate::coordinators::CompletionGateOutcome::PostConsolidated {
                                    pieces,
                                    best_landed,
                                    best_release,
                                    extra_links,
                                } => {
                                    rolled_up_done_card(
                                        landed,
                                        release,
                                        note,
                                        &pieces,
                                        best_landed,
                                        best_release,
                                        extra_links,
                                        &mut links,
                                    )
                                }
                                _ => (landed.to_string(), release.to_string(), note.to_string()),
                            };
                            let link_purposes =
                                finished_link_purposes(state, &links, &declared_purposes);
                            let mut demoted_pages =
                                demoted_done_page_ids(state, db, &coord_pid, &coord_sid, &links);
                            for id in &open_question_pages {
                                demoted_pages.insert(id.to_ascii_lowercase());
                            }
                            let card = crate::coordinators::build_done_card(
                                headline,
                                summary,
                                &consolidated_note,
                                &effective_landed,
                                &effective_release,
                                item_ref,
                                &links,
                                &link_purposes,
                                &demoted_pages,
                            );
                            let thread_label =
                                output.result["threadTitle"].as_str().unwrap_or_default();
                            let review = crate::session_needs_you::review_what_to_check(
                                params.get("review"),
                            )
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                            // CDXC:Coordinators 2026-12-13 DECISION: after a thread posted four videos to Slack for the user and closed with `--landed none`, the finish was filed quietly in Recent and the user had to ask whether it was posted. The user approved: an outward action done for the user (a Slack or Teams post, an email sent, a file uploaded or shared, a ticket comment) finishes with `--landed posted`, which counts as a real result and posts an unread Finished card labelled "Posted" with the post's link as its button, even right after the user answered the item's ask. Triage, handoffs and answered-page wrap-ups stay `--landed none` and quiet in Recent.
                            let is_landed_none = effective_landed.is_empty()
                                || effective_landed.eq_ignore_ascii_case("none");
                            let explicit_status = params.get("postStatus").and_then(Value::as_bool)
                                == Some(true)
                                || params.get("status").and_then(Value::as_bool) == Some(true)
                                || !review.is_empty();
                            let has_external_link = links.iter().any(|u| {
                                let t = u.trim();
                                (t.starts_with("http://") || t.starts_with("https://"))
                                    && !t.contains("/visual/")
                            });
                            // CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119 `non-code-finished`):
                            // User: "i want to be able to see please when work finishes even if not
                            // code related. i ask for something. i want to see it in finished
                            // please."
                            // Preserve W25 (`--landed posted` always posts unread with Posted pill
                            // and URL priority, while routine `--landed none` triage/handoff/wrap-up
                            // closures with no external link stay quiet in Recent right after the
                            // user answered the item's ask/page). Any outward link or explicit
                            // `--status` always reaches unread Finished even if `--landed none` was
                            // passed.
                            let recently_answered = is_landed_none
                                && !explicit_status
                                && !has_external_link
                                && item_recently_answered_by_user(
                                    state,
                                    db,
                                    worker_scoped,
                                    &caller_key,
                                    &coord_pid,
                                    &coord_sid,
                                    summary,
                                    &output.result,
                                );
                            let pre_seen =
                                has_open_question_page || (recently_answered && !checkpoint);
                            if let Some(status_id) =
                                crate::session_needs_you::add_auto_status_note_with_extras(
                                    state,
                                    db,
                                    repository,
                                    &coord_pid,
                                    &coord_sid,
                                    &card.title,
                                    &card.body,
                                    thread_label,
                                    "done",
                                    item_ref,
                                    crate::session_needs_you::StatusNoteExtras {
                                        availability: card.availability,
                                        details: card.details,
                                        action: card.action,
                                        pre_seen,
                                        allow_same_title: false,
                                        review,
                                        look_only: params.get("lookOnly").and_then(Value::as_bool)
                                            == Some(true),
                                        links,
                                        rating: String::new(),
                                    },
                                )
                            {
                                // Small news of a chat with updates on: a line there, and
                                // Recent (session_needs_you/news.rs).
                                let pre_seen = pre_seen
                                    || crate::session_needs_you::is_filed(
                                        repository, &coord_key, &status_id,
                                    );
                                let delivery_tag = if has_open_question_page {
                                    "recent-side-fix"
                                } else if pre_seen {
                                    "recent"
                                } else {
                                    "status"
                                };
                                if let Some(obj) = output.result.as_object_mut() {
                                    obj.insert("statusId".to_string(), json!(status_id));
                                    obj.insert("statusDelivery".to_string(), json!(delivery_tag));
                                }
                                if worker_scoped {
                                    let digest_label = if has_open_question_page {
                                        format!(
                                            "covered by open Live page in Pings; side fix logged quietly in Recent ({status_id})"
                                        )
                                    } else if pre_seen {
                                        format!("filed quietly in Recent ({status_id})")
                                    } else {
                                        format!("unread in Finished ({status_id})")
                                    };
                                    coordinators::note_thread_item_done_delivery(
                                        &caller_key,
                                        &digest_label,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        // CDXC:Coordinators 2026-12-12 DECISION (Q1102 `smart-match-auto-close`):
        // Log any auto-closed Later twins / superseded older Release items quietly straight into
        // Inbox > Recent (pre_seen = true, zero unread badge, safe audit trail).
        if is_v2 {
            if let Some(closed_arr) = output
                .result
                .get("autoClosedLater")
                .and_then(Value::as_array)
                .filter(|arr| !arr.is_empty())
            {
                use crate::session_needs_you::AUTO_CLOSED;
                let count = closed_arr.len();
                let title = if count == 1 {
                    let item_title = closed_arr[0]
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Later item");
                    format!("{AUTO_CLOSED} from Later: {item_title}")
                } else {
                    format!("{AUTO_CLOSED} {count} covered Later items")
                };
                let body = closed_arr
                    .iter()
                    .filter_map(|row| {
                        let r = row.get("ref")?.as_str()?;
                        let t = row.get("title")?.as_str()?;
                        let why = row.get("reason")?.as_str().unwrap_or_default();
                        Some(format!("- {r} {t}: {why}"))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let item_ref = output.result["ref"].as_str().unwrap_or_default();
                let _ = crate::session_needs_you::add_auto_status_note_with_extras(
                    state,
                    db,
                    repository,
                    &coord_pid,
                    &coord_sid,
                    &title,
                    &body,
                    "",
                    "done",
                    item_ref,
                    crate::session_needs_you::StatusNoteExtras {
                        availability: String::new(),
                        details: String::new(),
                        action: None,
                        pre_seen: true,
                        allow_same_title: false,
                        ..Default::default()
                    },
                );
            }
        }
    }
    // A change that ended the last hold on a finished piece posts its card now
    // (coordinator_held_cards.rs).
    if matches!(
        endpoint_path,
        "/api/coordinatorWork" | "/api/coordinatorBoard"
    ) && params
        .get("op")
        .and_then(Value::as_str)
        .is_some_and(|op| !matches!(op, "read" | "list"))
    {
        let scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
        let text = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let coord_key = if scoped {
            (
                text(output.result.get("coordinatorProjectId")),
                text(output.result.get("coordinatorSessionId")),
            )
        } else {
            (text(params.get("projectId")), text(params.get("sessionId")))
        };
        super::coordinator_held_cards::post_released_done_cards(state, db, repository, &coord_key);
    }
    if matches!(
        params.get("op").and_then(Value::as_str),
        Some("snooze" | "unsnooze")
    ) {
        crate::notification_feed::broadcast_notification_feed_changed(state);
    }
    if owner_caller
        && matches!(
            endpoint_path,
            "/api/coordinatorWork" | "/api/coordinatorBoard"
        )
        && matches!(
            params.get("op").and_then(Value::as_str),
            Some("answer" | "reply")
        )
    {
        note_item_answer(state, db, params, &mut output.result);
    }
    // Active coordinator hooks after `/api/coordinatorWork` (`W181`, Q1119):
    // 1. Scope-version update push + stale review Live page retirement (`scope-version-guard`).
    // 2. Wake coordinator when `delivered`, `drop`, or non-worker `done` unblocks waiting items
    //    (`unowned-pipeline-wake`).
    if endpoint_path == "/api/coordinatorWork" {
        let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
        let worker_scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
        let (coord_pid, coord_sid) = if worker_scoped {
            (
                output.result["coordinatorProjectId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                output.result["coordinatorSessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            (
                params
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        let coord_key = (coord_pid.clone(), coord_sid.clone());
        let coord_is_v2 = !coord_pid.is_empty()
            && !coord_sid.is_empty()
            && crate::coordinators::is_coordinator_v2(db, &coord_key);
        if coord_is_v2 && output.result.get("scopeBumped") == Some(&Value::Bool(true)) {
            let item_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let item_num = output.result["number"].as_i64().unwrap_or(0);
            let title = output.result["title"]
                .as_str()
                .unwrap_or(&item_ref)
                .to_string();
            let scope_ver = output.result["scopeVersion"].as_u64().unwrap_or(2) as u32;
            let scope_note = output.result["scopeNote"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let retire_reviews = output.result["retireReviews"].as_bool().unwrap_or(true);
            let updated_ms = output.result["scopeUpdatedAt"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp_millis())
                .unwrap_or_else(now_ms);
            let mut item_threads: Vec<(Option<String>, String, String)> = Vec::new();
            for t in output.result["threads"].as_array().into_iter().flatten() {
                let pid = t["projectId"].as_str().unwrap_or_default().to_string();
                let sid = t["sessionId"].as_str().unwrap_or_default().to_string();
                let srv = t["serverId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if !pid.is_empty() && !sid.is_empty() {
                    item_threads.push((srv, pid, sid));
                }
            }
            if retire_reviews && !item_threads.is_empty() {
                let published = crate::session_chat_open_questions::read_published_page_ids(
                    db, &coord_pid, &coord_sid,
                );
                let mut stale_ids: Vec<String> = Vec::new();
                for id in published.into_iter().rev().take(40) {
                    let Some(page) = crate::visual_pages::published_page_metadata(
                        &state.paths.root_dir,
                        &id,
                        &coord_pid,
                        &coord_sid,
                    ) else {
                        continue;
                    };
                    if page.retired || page.answered {
                        continue;
                    }
                    let before_scope = page.created_ms.is_none_or(|ms| ms <= updated_ms);
                    let from_item_thread = item_threads.iter().any(|(_, pid, sid)| {
                        coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                    });
                    if before_scope && from_item_thread {
                        stale_ids.push(id);
                    }
                }
                if !stale_ids.is_empty() {
                    let _ = crate::visual_pages::retire_pages(state, &stale_ids);
                    if let Some(obj) = output.result.as_object_mut() {
                        obj.insert("retiredPages".to_string(), json!(stale_ids));
                    }
                }
            }
            let pushed_msg = format!(
                "<ghostex-system>\nScope updated (v{scope_ver}) for {item_ref} (\"{title}\"):\n{scope_note}\n\nStop work on superseded parts immediately, follow the updated criteria, and replace any outdated review before asking the user for approval.\n</ghostex-system>"
            );
            let mut pushed_refs: Vec<String> = Vec::new();
            for (srv, pid, sid) in item_threads {
                let tkey = match &srv {
                    Some(s) => format!("{s}:{pid}:{sid}"),
                    None => format!("{pid}:{sid}"),
                };
                pushed_refs.push(tkey.clone());
                enqueue_active_send(
                    db,
                    PendingActiveSend {
                        target: (pid, sid),
                        remote_server_id: srv,
                        message: pushed_msg.clone(),
                        request_id: format!("scope-update:{item_ref}:v{scope_ver}:{tkey}"),
                        scope_sync: (item_num > 0).then_some((
                            coord_key.clone(),
                            item_num,
                            tkey,
                            scope_ver,
                        )),
                    },
                );
            }
            if !pushed_refs.is_empty() {
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("scopePushedTo".to_string(), json!(pushed_refs));
                }
            }
        }
        if coord_is_v2 && op == "delivered" {
            let kind = output.result["event"].as_str().unwrap_or_default();
            let event_name = output.result["name"].as_str().unwrap_or_default();
            let thread_rows = coordinators::cached_thread_rows(&coord_key);
            let unblocked =
                coordinators::waiters_after_delivered(db, &coord_key, &thread_rows, kind);
            if !unblocked.is_empty() {
                let labels: Vec<String> = unblocked
                    .iter()
                    .map(|(r, t)| format!("{r} (\"{t}\")"))
                    .collect();
                let label = if event_name.is_empty() {
                    kind.to_string()
                } else {
                    format!("{kind} ({event_name})")
                };
                enqueue_active_send(db, PendingActiveSend {
                    target: coord_key.clone(),
                    remote_server_id: None,
                    message: format!(
                        "Ghostex active trigger: {label} delivered. Unblocked items ready to start: {}.",
                        labels.join(", ")
                    ),
                    request_id: format!("delivered-wake:{kind}:{}", now_ms()),
                    scope_sync: None,
                });
            }
        } else if coord_is_v2
            && (op == "drop" || (op == "done" && !worker_scoped))
            && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        {
            let item_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let item_title = output.result["title"]
                .as_str()
                .unwrap_or(&item_ref)
                .to_string();
            let item_landed = output.result["landed"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let item_target = output.result["target"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if !item_ref.is_empty() {
                let thread_rows = coordinators::cached_thread_rows(&coord_key);
                let (unblocked, _) =
                    coordinators::waiters_after_item_done(db, &coord_key, &thread_rows, &item_ref);
                if !unblocked.is_empty() {
                    let all_items =
                        coordinators::list_work_items(db, &coord_key).unwrap_or_default();
                    let labels: Vec<String> = unblocked
                        .iter()
                        .map(|wref| {
                            all_items
                                .iter()
                                .find(|it| it.reference().eq_ignore_ascii_case(wref))
                                .map(|it| format!("{wref} (\"{}\")", it.title))
                                .unwrap_or_else(|| wref.clone())
                        })
                        .collect();
                    enqueue_active_send(db, PendingActiveSend {
                        target: coord_key.clone(),
                        remote_server_id: None,
                        message: format!(
                            "Ghostex active trigger: {item_ref} settled ({op}). Unblocked items ready to start: {}.",
                            labels.join(", ")
                        ),
                        request_id: format!("item-wake:{op}:{item_ref}:{}", now_ms()),
                        scope_sync: None,
                    });
                }
                if op == "done" {
                    let mut triggered: Vec<String> = Vec::new();
                    if item_landed.eq_ignore_ascii_case("main") {
                        if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                            db,
                            &coord_key,
                            coordinators::RuleTrigger::AfterMerge,
                            Some(&item_ref),
                            Some(&item_title),
                            item_target.as_deref(),
                        ) {
                            triggered.push(block);
                        }
                    }
                    if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                        db,
                        &coord_key,
                        coordinators::RuleTrigger::AfterDone,
                        Some(&item_ref),
                        Some(&item_title),
                        None,
                    ) {
                        triggered.push(block);
                    }
                    if !triggered.is_empty() {
                        if let Some(obj) = output.result.as_object_mut() {
                            obj.insert("triggeredRules".to_string(), json!(triggered));
                        }
                    }
                }
            }
        }
        if coord_is_v2
            && op == "done"
            && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        {
            let finished_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if !finished_ref.is_empty() {
                auto_resolve_finished_item_threads(
                    db,
                    repository,
                    &coord_key,
                    &finished_ref,
                    &mut output.changed_sessions,
                );
            }
        }
        if coord_is_v2 && op == "done" {
            let checklist = coordinators::standing_rules::before_done_checklist(db, &coord_key);
            if !checklist.is_empty() {
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("beforeDoneRules".to_string(), json!(checklist));
                }
            }
        }
    }
    for (project_id, session_id) in &output.changed_sessions {
        schedule_presentation_session_delta(state, db, repository, project_id, session_id)?;
    }
    // A board card's tag on a thread is its session's tag, so its sidebar row follows at once.
    if endpoint_path == "/api/coordinatorBoard"
        && params.get("op").and_then(Value::as_str) == Some("tag")
    {
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        if text("threadServerId").is_empty() && !text("threadSessionId").is_empty() {
            schedule_presentation_session_delta(
                state,
                db,
                repository,
                text("threadProjectId"),
                text("threadSessionId"),
            )?;
        }
    }
    // The orchestrator's Threads panel is a cache the supervisor rebuilds every tick; an unlinked
    // thread must leave it now, not on the next tick.
    // A board or work item change shows on the coordinator's chat now too (board.rs, work.rs).
    let board_changed = matches!(
        endpoint_path,
        "/api/coordinatorBoard" | "/api/coordinatorWork"
    ) && params
        .get("op")
        .and_then(Value::as_str)
        .is_some_and(|op| !matches!(op, "read" | "list"));
    if matches!(
        endpoint_path,
        "/api/unlinkCoordinatorThread" | "/api/linkCoordinatorThread"
    ) || board_changed
    {
        for (project_id, session_id) in
            crate::coordinators::refresh_coordinator_panels(db, repository)
        {
            republish_session_chat(state, &project_id, &session_id);
            let _ = schedule_presentation_session_delta(
                state,
                db,
                repository,
                &project_id,
                &session_id,
            );
        }
    }
    Ok(output.result)
}

/// Tells "After your approval" rules what the user answered on a work item, from its card
/// (`/api/coordinatorBoard`, every app) or a request about the item itself.
fn note_item_answer(
    state: &AppState,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
    result: &mut Value,
) {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
    };
    let item = result.get("work").unwrap_or(result);
    let item_ref = item["ref"].as_str().unwrap_or_default();
    let settled = |ask: &&Value| ask["open"] != true && !ask["answered"].is_null();
    let asks = || {
        item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(settled)
    };
    // A request that names no question answered the one settled last.
    let ask = if text("ask").is_empty() {
        asks().max_by_key(|ask| ask["settledAt"].as_str().unwrap_or_default())
    } else {
        asks().find(|ask| {
            ask["tag"]
                .as_str()
                .is_some_and(|tag| tag.eq_ignore_ascii_case(text("ask")))
        })
    };
    let (reference, title) = match ask {
        Some(ask) => (
            format!("{item_ref} {}", ask["tag"].as_str().unwrap_or_default()),
            ask["text"].as_str().unwrap_or_default().to_string(),
        ),
        // The user's own words on an item that asked nothing answer no question.
        None if text("op") == "reply" => return,
        None => (
            item_ref.to_string(),
            item["title"].as_str().unwrap_or(item_ref).to_string(),
        ),
    };
    let said = ask
        .and_then(|ask| ask["answered"].as_str())
        .unwrap_or_else(|| text("answer"));
    // The one recorded with that answer: this request can be a later reply on the same item.
    let note = ask.map_or(text("note"), |ask| {
        ask["answerNote"].as_str().unwrap_or_default()
    });
    let noted = super::after_approval::note_answer(
        state,
        db,
        text("projectId"),
        text("sessionId"),
        super::after_approval::Subject {
            reference: reference.trim(),
            title: &title,
            again: "",
        },
        coordinators::approval_with_note(&title, said, note),
    );
    noted.note_in(result);
}

/// Whether the ask a coordinator just put on its board rings here, and not where its chat or a page
/// asked the question it names (`--tag`).
fn own_ask_rings(db: &rusqlite::Connection, params: &Map<String, Value>) -> bool {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
    };
    let tag = text("tag");
    tag.is_empty()
        || coordinators::list_work_items(
            db,
            &(text("projectId").to_string(), text("sessionId").to_string()),
        )
        .is_ok_and(|items| {
            items
                .iter()
                .flat_map(|item| &item.asks)
                .any(|ask| ask.tag.eq_ignore_ascii_case(tag) && ask.rings_when_asked())
        })
}
