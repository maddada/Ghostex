//! What a finished item still needs: its status page, its links and the user's answers.

use super::*;

/// Where a consolidated Finished card landed, its release and its note, from the pieces it speaks
/// for; their links join `links`.
#[allow(clippy::too_many_arguments)]
pub(in crate::server) fn rolled_up_done_card(
    landed: &str,
    release: &str,
    note: &str,
    pieces: &[crate::coordinators::ConsolidatedPiece],
    best_landed: String,
    best_release: String,
    extra_links: Vec<String>,
    links: &mut Vec<String>,
) -> (String, String, String) {
    for url in extra_links {
        if !links.iter().any(|existing| existing == &url) {
            links.push(url);
        }
    }
    let landed = if landed.is_empty() || landed.eq_ignore_ascii_case("none") {
        best_landed
    } else {
        landed.to_string()
    };
    let release = if release.is_empty() {
        best_release
    } else {
        release.to_string()
    };
    let lines: Vec<String> = pieces
        .iter()
        .map(|piece| {
            if piece.summary.trim().is_empty() {
                format!("- {} {}", piece.reference, piece.title)
            } else {
                format!(
                    "- {} {}: {}",
                    piece.reference,
                    piece.title,
                    piece.summary.trim()
                )
            }
        })
        .collect();
    let rolled = format!(
        "All {} parts completed:\n{}",
        pieces.len(),
        lines.join("\n")
    );
    let note = if note.is_empty() {
        rolled
    } else {
        format!("{note}\n\n{rolled}")
    };
    (landed, release, note)
}

/// How a work item finishing via `item done` is already represented by a Live page in the
/// coordinator's Inbox (`Q1112`-`Q1114`).
pub(super) enum DonePageCoverage {
    /// No active Live page covers this task in the coordinator's Inbox.
    None,
    /// A status/report Live page already represents this task in Inbox > Finished.
    StatusPage,
    /// One or more active, unanswered question Live pages for this task already sit in Pings.
    OpenQuestionPage { page_ids: Vec<String> },
}

/// Classifies whether an `item done` call is already covered by a Live page in the user's Inbox:
/// either a status Live page in Finished (whatever landed), or an active unanswered question Live
/// page in Pings (whatever landed, removing the former `--landed main` bypass that caused W22's
/// S11 + Q24 and W8's S3 + Q14 duplicates).
#[allow(clippy::too_many_arguments)]
pub(super) fn classify_done_page_coverage(
    state: &AppState,
    db: &rusqlite::Connection,
    worker_scoped: bool,
    caller_key: &(String, String),
    coord_pid: &str,
    coord_sid: &str,
    summary: &str,
    result: &Value,
) -> DonePageCoverage {
    if worker_scoped && coordinators::peek_thread_published_status_page(caller_key) {
        return DonePageCoverage::StatusPage;
    }
    if !coord_pid.is_empty()
        && !coord_sid.is_empty()
        && item_has_status_page(
            state,
            db,
            worker_scoped,
            caller_key,
            coord_pid,
            coord_sid,
            result,
        )
    {
        return DonePageCoverage::StatusPage;
    }
    if coord_pid.is_empty() || coord_sid.is_empty() {
        return DonePageCoverage::None;
    }
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut push_unique = |id: String| {
        if !candidate_ids
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&id))
        {
            candidate_ids.push(id);
        }
    };
    if worker_scoped {
        for id in coordinators::peek_thread_published_question_page_ids(caller_key) {
            push_unique(id);
        }
    }
    for link in result_link_urls(result) {
        for id in coordinators::extract_visual_page_ids(&link) {
            push_unique(id);
        }
    }
    for id in coordinators::extract_visual_page_ids(summary) {
        push_unique(id);
    }
    let mut threads: Vec<(String, String)> = Vec::new();
    if worker_scoped {
        threads.push(caller_key.clone());
    }
    for thread in result
        .get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pid = thread["projectId"].as_str().unwrap_or_default();
        let sid = thread["sessionId"].as_str().unwrap_or_default();
        if !pid.is_empty() && !sid.is_empty() && !threads.iter().any(|(p, s)| p == pid && s == sid)
        {
            threads.push((pid.to_string(), sid.to_string()));
        }
    }
    if !threads.is_empty() {
        let floor_ms = result
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
            .unwrap_or_else(|| {
                chrono::Utc::now()
                    .timestamp_millis()
                    .saturating_sub(3 * 60 * 1_000)
            });
        let published =
            crate::session_chat_open_questions::read_published_page_ids(db, coord_pid, coord_sid);
        for id in published.into_iter().rev().take(30) {
            let Some(page) = crate::visual_pages::published_page_summary(
                &state.paths.root_dir,
                &id,
                coord_pid,
                coord_sid,
            ) else {
                continue;
            };
            if page.created_ms.is_some_and(|created| created >= floor_ms)
                && threads.iter().any(|(pid, sid)| {
                    coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                })
            {
                push_unique(id);
            }
        }
    }
    let open_question_ids: Vec<String> = candidate_ids
        .into_iter()
        .filter(|id| {
            coordinators::is_open_question_page_ping(
                &state.paths.root_dir,
                db,
                coord_pid,
                coord_sid,
                id,
            )
        })
        .collect();
    if open_question_ids.is_empty() {
        DonePageCoverage::None
    } else {
        DonePageCoverage::OpenQuestionPage {
            page_ids: open_question_ids,
        }
    }
}

/// Lowercase `/visual/<id>` page ids among `links` that must NOT become a Done card's primary
/// footer action button (`Q1114` `demote-old-page-cta`): any Live page that is already answered,
/// retired, opened, dismissed/removed, or currently open as a Ping in the coordinator's Inbox.
pub(in crate::server) fn demoted_done_page_ids(
    state: &AppState,
    db: &rusqlite::Connection,
    coord_pid: &str,
    coord_sid: &str,
    links: &[String],
) -> std::collections::HashSet<String> {
    let mut demoted = std::collections::HashSet::new();
    if coord_pid.is_empty() || coord_sid.is_empty() || links.is_empty() {
        return demoted;
    }
    let page_ids: Vec<String> = links
        .iter()
        .filter_map(|url| crate::visual_pages::page_id_of(url))
        .collect();
    if page_ids.is_empty() {
        return demoted;
    }
    let removed: std::collections::HashSet<String> =
        crate::session_chat_open_questions::read_removed_page_ids(db, coord_pid, coord_sid)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    let opened: std::collections::HashSet<String> =
        crate::session_chat_open_questions::read_opened_page_ids(db, coord_pid, coord_sid)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    for id in page_ids {
        let lower = id.to_ascii_lowercase();
        let is_handled_or_open_ping = removed.contains(&lower)
            || opened.contains(&lower)
            || crate::visual_pages::is_page_retired(&state.paths.root_dir, &id)
            || crate::visual_pages::page_answered(&state.paths.root_dir, &id)
            || coordinators::is_open_question_page_ping(
                &state.paths.root_dir,
                db,
                coord_pid,
                coord_sid,
                &id,
            );
        if is_handled_or_open_ping {
            demoted.insert(lower);
        }
    }
    demoted
}

/// Whether a report page (a Live page that asks nothing) already tells the user about this work
/// item: one named in the item's links or summary, or one its thread published in the
/// coordinator's chat since the item was created. Then `item done` posts no `Done:` card, whatever
/// landed.
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// User (W243 Q1201 "Only the page"): when a finished piece of work has a report page, Statuses
/// shows only the page, with no Done card; work with no page still gets its Done card. Extends the
/// W186 rule that skipped it only for a page published in the same turn or a question page.
pub(in crate::server) fn item_has_status_page(
    state: &AppState,
    db: &rusqlite::Connection,
    worker_scoped: bool,
    caller_key: &(String, String),
    coord_pid: &str,
    coord_sid: &str,
    result: &Value,
) -> bool {
    let is_report = |id: &str| {
        crate::visual_pages::published_page_summary(&state.paths.root_dir, id, coord_pid, coord_sid)
            .is_some_and(|page| page.tags.is_empty() && !page.retired)
    };
    let mut named: Vec<String> = Vec::new();
    for link in result_link_urls(result) {
        named.extend(coordinators::extract_visual_page_ids(&link));
    }
    if let Some(now_text) = result.get("now").and_then(Value::as_str) {
        named.extend(coordinators::extract_visual_page_ids(now_text));
    }
    if named.iter().any(|id| is_report(id)) {
        return true;
    }
    let mut threads: Vec<(String, String)> = Vec::new();
    if worker_scoped {
        threads.push(caller_key.clone());
    }
    for thread in result
        .get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pid = thread["projectId"].as_str().unwrap_or_default();
        let sid = thread["sessionId"].as_str().unwrap_or_default();
        if !pid.is_empty() && !sid.is_empty() {
            threads.push((pid.to_string(), sid.to_string()));
        }
    }
    if threads.is_empty() {
        return false;
    }
    let Some(floor_ms) = result
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis())
    else {
        return false;
    };
    let published =
        crate::session_chat_open_questions::read_published_page_ids(db, coord_pid, coord_sid);
    published.into_iter().rev().take(40).any(|id| {
        crate::visual_pages::published_page_summary(
            &state.paths.root_dir,
            &id,
            coord_pid,
            coord_sid,
        )
        .is_some_and(|page| {
            page.tags.is_empty()
                && !page.retired
                && page.created_ms.is_some_and(|created| created >= floor_ms)
                && threads.iter().any(|(pid, sid)| {
                    coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                })
        })
    })
}

/// Extracts normalized URLs from a work-item payload's `links` array (rendered as `{url, ...}`
/// objects or plain strings) and legacy single `link` field, deduplicated in order.
pub(super) fn result_link_urls(result: &Value) -> Vec<String> {
    let mut urls = Vec::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !urls.iter().any(|existing| existing == trimmed) {
            urls.push(trimmed.to_string());
        }
    };
    if let Some(entries) = result.get("links").and_then(Value::as_array) {
        for entry in entries {
            if let Some(url) = entry
                .as_str()
                .or_else(|| entry.get("url").and_then(Value::as_str))
            {
                push(url);
            }
        }
    }
    if let Some(url) = result.get("link").and_then(Value::as_str) {
        push(url);
    }
    urls
}

/// The `linkPurposes` an `item done` declared (`[{url, purpose}]`, from `--link-purpose`), with
/// unknown purposes and non-Live-page URLs left out.
pub(super) fn declared_link_purposes(
    params: &Map<String, Value>,
) -> Vec<(String, crate::coordinators::LinkPurpose)> {
    params
        .get("linkPurposes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let url = entry.get("url").and_then(Value::as_str)?.trim();
            let purpose = crate::coordinators::LinkPurpose::parse(entry.get("purpose")?.as_str()?)?;
            crate::coordinators::is_live_page_url(url).then(|| (url.to_string(), purpose))
        })
        .collect()
}

/// What each Live page among a Finished card's `links` is for: the purpose this `item done`
/// declared, else the one its publishing agent stored on the page's record. Pages with neither
/// are left out, so their button stays "Open Live page" (coordinators/link_purpose.rs).
pub(in crate::server) fn finished_link_purposes(
    state: &AppState,
    links: &[String],
    declared: &[(String, crate::coordinators::LinkPurpose)],
) -> Vec<(String, crate::coordinators::LinkPurpose)> {
    links
        .iter()
        .filter(|url| crate::coordinators::is_live_page_url(url))
        .filter_map(|url| {
            let purpose = declared
                .iter()
                .find(|(declared_url, _)| declared_url == url)
                .map(|(_, purpose)| *purpose)
                .or_else(|| {
                    let page_id = crate::visual_pages::page_id_of(url)?;
                    crate::visual_pages::page_purpose(&state.paths.root_dir, &page_id)
                })?;
            Some((url.clone(), purpose))
        })
        .collect()
}

/// Window in which a user's own answer on a work item's ask or Live page suppresses an unread
/// `--landed none --status` echo card (Q1093 `skip-recent-user-answer`).
const RECENT_USER_ANSWER_WINDOW_MS: i64 = 30 * 60 * 1_000;

/// Whether the user recently answered a question ask or Live page belonging to this work item
/// (within [`RECENT_USER_ANSWER_WINDOW_MS`]), so finishing the item with `--landed none` logs
/// quietly to Recent even when `--status` is passed.
#[allow(clippy::too_many_arguments)]
pub(super) fn item_recently_answered_by_user(
    state: &AppState,
    db: &rusqlite::Connection,
    worker_scoped: bool,
    caller_key: &(String, String),
    coord_pid: &str,
    coord_sid: &str,
    summary: &str,
    result: &Value,
) -> bool {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let cutoff_ms = now_ms.saturating_sub(RECENT_USER_ANSWER_WINDOW_MS);
    let is_recent_rfc3339 = |raw: &str| {
        chrono::DateTime::parse_from_rfc3339(raw)
            .ok()
            .is_some_and(|at| at.timestamp_millis() >= cutoff_ms)
    };
    // 1. A work-item ask answered by the user (not withdrawn) within the recent window.
    if let Some(asks) = result.get("asks").and_then(Value::as_array) {
        let answered_recently = asks.iter().any(|ask| {
            ask.get("withdrawn").and_then(Value::as_bool) != Some(true)
                && ask
                    .get("answered")
                    .and_then(Value::as_str)
                    .is_some_and(|ans| !ans.trim().is_empty())
                && ask
                    .get("settledAt")
                    .and_then(Value::as_str)
                    .is_some_and(is_recent_rfc3339)
        });
        if answered_recently {
            return true;
        }
    }
    // 2. An `answer` event recorded in the item's history within the recent window.
    if let Some(history) = result.get("history").and_then(Value::as_array) {
        let answered_in_history = history.iter().any(|ev| {
            ev.get("kind").and_then(Value::as_str) == Some("answer")
                && ev
                    .get("at")
                    .and_then(Value::as_str)
                    .is_some_and(is_recent_rfc3339)
        });
        if answered_in_history {
            return true;
        }
    }
    // 3. A question Live page linked to the item or published by its thread(s) that the user
    //    answered within the recent window.
    if coord_pid.is_empty() || coord_sid.is_empty() {
        return false;
    }
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut push_unique = |id: String| {
        if !candidate_ids.iter().any(|existing| existing == &id) {
            candidate_ids.push(id);
        }
    };
    for link in result_link_urls(result) {
        for id in coordinators::extract_visual_page_ids(&link) {
            push_unique(id);
        }
    }
    for id in coordinators::extract_visual_page_ids(summary) {
        push_unique(id);
    }
    let mut threads: Vec<(String, String)> = Vec::new();
    if worker_scoped {
        threads.push(caller_key.clone());
    }
    for thread in result
        .get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pid = thread["projectId"].as_str().unwrap_or_default();
        let sid = thread["sessionId"].as_str().unwrap_or_default();
        if !pid.is_empty() && !sid.is_empty() {
            threads.push((pid.to_string(), sid.to_string()));
        }
    }
    if !threads.is_empty() {
        let floor_ms = result
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
            .unwrap_or(cutoff_ms);
        let published =
            crate::session_chat_open_questions::read_published_page_ids(db, coord_pid, coord_sid);
        for id in published.into_iter().rev().take(40) {
            let Some(page) = crate::visual_pages::published_page_summary(
                &state.paths.root_dir,
                &id,
                coord_pid,
                coord_sid,
            ) else {
                continue;
            };
            if !page.retired
                && page.created_ms.is_some_and(|created| created >= floor_ms)
                && threads.iter().any(|(pid, sid)| {
                    coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                })
            {
                push_unique(id);
            }
        }
    }
    candidate_ids.iter().any(|id| {
        crate::visual_pages::page_answered_at_ms(&state.paths.root_dir, id)
            .is_some_and(|answered_ms| answered_ms >= cutoff_ms)
    })
}

/// Returns true when a worker thread's final reply signals an unhandled blocker or failure
/// that should still wake the coordinator even if the thread marked its item done.
///
/// CDXC:Coordinators 2026-12-13 FIX (W181, Q1119 `unowned-pipeline-wake`):
/// v2 workers are instructed to write plain headings (`Blocked`, `## Blocked`) without decorative
/// emojis (`brief.rs`). Recognize plain `Blocked` / `## Blocked` headings alongside bold/emoji
/// forms so real blockers always wake the coordinator.
/// Pages `thread` published with `ghostex show` that are not yet forwarded to its coordinator and
/// still wait on the user (not retired or answered).
pub(super) fn unforwarded_published_page_ids(
    state: &AppState,
    thread_project: &str,
    thread_session: &str,
) -> Vec<String> {
    let thread_key = format!("{thread_project}:{thread_session}");
    crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .map(|db| {
            let already = crate::visual_pages::read_forwarded_thread_pages(&db, &thread_key);
            crate::session_chat_open_questions::read_published_page_ids(
                &db,
                thread_project,
                thread_session,
            )
            .into_iter()
            .filter(|id| !already.contains(&id.to_ascii_lowercase()))
            .filter(|id| {
                crate::visual_pages::published_page_summary(
                    &state.paths.root_dir,
                    id,
                    thread_project,
                    thread_session,
                )
                .is_some_and(|summary| !summary.retired && !summary.answered)
            })
            .collect()
        })
        .unwrap_or_default()
}
