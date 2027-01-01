//! Published pages whose link never reached a reply.

use super::*;

/// Grace period after publishing while a session is idle before an unpasted page is auto-surfaced
/// into Needs you on the periodic sweep (turn end surfaces immediately after `SETTLE_DELAY`).
pub(crate) const UNPASTED_IDLE_GRACE_MS: i64 = 2_000;
/// Grace period while a session is still marked working before an unpasted page is auto-surfaced.
const UNPASTED_WORKING_GRACE_MS: i64 = 5 * 60 * 1_000;
/// Marker stored in `ResourceEntry::linked_from` for a `ghostex show` page surfaced into Needs you
/// because no reply held its ```visual block. Existing desktop, web and phone clients already lift
/// `linked_from` entries into Needs you (`resource_index::add_linked_pages`).
const UNPASTED_LINKED_MARKER: &str = "published";

pub(super) fn unpasted_past_grace(
    created_ms: Option<i64>,
    working: bool,
    on_turn_end: bool,
    now: i64,
) -> bool {
    // A finished turn always surfaces immediately, even if a queued message already flipped
    // `working` back to true during `SETTLE_DELAY` (Q673).
    if on_turn_end {
        return true;
    }
    let Some(created) = created_ms else {
        return !working;
    };
    let age = now.saturating_sub(created);
    if working {
        age >= UNPASTED_WORKING_GRACE_MS
    } else {
        age >= UNPASTED_IDLE_GRACE_MS
    }
}

/// Whether a page is titled as an agent's own task ("Task: … (READ-ONLY)"): the first line of a
/// thread's brief, which the long-reply fallback (coordinators/report_page.rs) or an agent's stray
/// `ghostex show` takes as the title. Such a page restates what the agent was told to do.
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// Issue #1549 (the user's brief W280): "an agent's own task page shows up in Needs you; it should
/// not." A page whose ```visual block was never pasted is added to Needs you on its own; one titled
/// as an agent's task is left out of that, so it never lands in the Inbox as an item of its own.
pub(crate) fn is_agent_task_page(title: &str) -> bool {
    title
        .trim_start()
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("task:"))
}

#[derive(Default)]
pub(super) struct ReadOpenFlags {
    pub(super) deferred_by_grace: bool,
    pub(super) summary_read_failed_ids: HashSet<String>,
    pub(super) resource_store_failed: bool,
}

impl ReadOpenFlags {
    pub(super) fn needs_retry(&self) -> bool {
        !self.summary_read_failed_ids.is_empty() || self.resource_store_failed
    }
}

/// Pages published by `(project_id, session_id)` via `ghostex show` whose ```visual block never
/// appeared in a reply, past the mid-turn grace window. Surfaced into Needs you via the existing
/// `linked_from` resource-index entry so every client (desktop, web, installed phones) shows them.
pub(super) fn unpasted_published_pages(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    read: &[ResourceEntry],
    on_turn_end: bool,
    tag_times: &TranscriptTagTimes,
    cli_withdrawn: &HashMap<String, i64>,
    mut flags: Option<&mut ReadOpenFlags>,
) -> (Vec<OpenAsker>, Vec<ResourceEntry>) {
    let Some(project_id) = session.get("projectId").and_then(Value::as_str) else {
        return (Vec::new(), Vec::new());
    };
    let Some(session_id) = session.get("sessionId").and_then(Value::as_str) else {
        return (Vec::new(), Vec::new());
    };
    let ids = read_published_page_ids(db, project_id, session_id);
    if ids.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let pasted: HashSet<&str> = read
        .iter()
        .filter(|entry| entry.kind == "page" && entry.linked_from.is_none())
        .map(|entry| entry.id.as_str())
        .collect();
    let base_url = read
        .iter()
        .find_map(|entry| entry.url.as_deref())
        .and_then(|url| url.find("/visual/").map(|at| url[..at].to_string()))
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", state.metadata.port));
    let working = crate::session_chat_follower::session_chat_hook_working(session);
    let now = now_ms();
    let mut summaries = Vec::with_capacity(ids.len());
    for (idx, id) in ids.into_iter().enumerate() {
        let summary = match crate::visual_pages::read_published_page_summary(
            &state.paths.root_dir,
            &id,
            project_id,
            session_id,
        ) {
            crate::visual_pages::PublishedPageSummaryRead::Found(summary) => summary,
            crate::visual_pages::PublishedPageSummaryRead::NotApplicable => continue,
            crate::visual_pages::PublishedPageSummaryRead::ReadFailed => {
                if let Some(flags) = flags.as_deref_mut() {
                    flags
                        .summary_read_failed_ids
                        .insert(id.to_ascii_lowercase());
                }
                continue;
            }
        };
        if summary.retired {
            continue;
        }
        summaries.push((idx, id, summary));
    }
    // When the same file was republished in quick succession (before async cross-chat retirement
    // finishes), keep only the newest unretired copy waiting so Pings never flashes duplicates.
    let mut newest_by_source: HashMap<String, (i64, usize)> = HashMap::new();
    for (idx, _, summary) in &summaries {
        if let Some(src) = summary.source_path.as_deref() {
            let rank = (summary.created_ms.unwrap_or(i64::MIN), *idx);
            let slot = newest_by_source.entry(src.to_string()).or_insert(rank);
            if rank > *slot {
                *slot = rank;
            }
        }
    }
    let twins = published_again(
        &state.paths.root_dir,
        db,
        project_id,
        session_id,
        &summaries,
    );
    let is_v2_coordinator = crate::coordinators::is_coordinator_v2(
        db,
        &(project_id.to_string(), session_id.to_string()),
    );
    let mut open = Vec::new();
    let mut entries = Vec::new();
    let mut simple_tags: HashMap<String, bool> = HashMap::new();
    for (idx, id, summary) in summaries {
        let rank = (summary.created_ms.unwrap_or(i64::MIN), idx);
        let superseded = summary
            .source_path
            .as_deref()
            .and_then(|src| newest_by_source.get(src))
            .is_some_and(|&best| best != rank)
            || twins.contains(&id);
        let anchor_ms = summary.imported_ms.or(summary.created_ms);
        let mut remaining_tags: Vec<String> = Vec::new();
        let mut any_answered_in_words = false;
        let mut any_withdrawn_or_superseded = false;
        if !summary.answered && !summary.tags.is_empty() {
            for tag in &summary.tags {
                match published_tag_status(tag, anchor_ms, tag_times, cli_withdrawn) {
                    PublishedTagStatus::Open => {
                        remaining_tags.push(tag.clone());
                        if !superseded {
                            simple_tags.insert(tag.to_ascii_uppercase(), false);
                        }
                    }
                    PublishedTagStatus::AnsweredInWords => {
                        any_answered_in_words = true;
                        if !superseded {
                            simple_tags.insert(tag.to_ascii_uppercase(), true);
                        }
                    }
                    PublishedTagStatus::Withdrawn | PublishedTagStatus::Superseded => {
                        any_withdrawn_or_superseded = true;
                        if !superseded {
                            simple_tags.insert(tag.to_ascii_uppercase(), true);
                        }
                    }
                }
            }
        } else if !superseded {
            for tag in &summary.tags {
                simple_tags.insert(tag.to_ascii_uppercase(), summary.answered);
            }
        }
        if pasted.contains(id.as_str()) || is_agent_task_page(&summary.title) {
            continue;
        }
        let thread_ref = summary.from_thread.as_ref().and_then(|from| {
            let title = from.get("title")?.as_str()?.trim();
            let pid = from.get("projectId")?.as_str()?.trim();
            let sid = from.get("sessionId")?.as_str()?.trim();
            (!title.is_empty() && !pid.is_empty() && !sid.is_empty()).then(|| {
                ghostex_gx_chat_core::questions::resource_index::ThreadRef {
                    title: title.to_string(),
                    project_id: pid.to_string(),
                    session_id: sid.to_string(),
                    agent: String::new(),
                }
            })
        });
        let source = summary
            .source_path
            .as_deref()
            .map(crate::visual_pages::source_key_of);
        let url = format!("{base_url}/visual/{id}");
        if superseded {
            entries.push(ResourceEntry {
                id,
                kind: "page".to_string(),
                title: summary.title,
                tags: summary.tags,
                at_ms: summary.created_ms,
                status: "withdrawn".to_string(),
                url: Some(url),
                source,
                from_thread: thread_ref,
                linked_from: Some(UNPASTED_LINKED_MARKER.to_string()),
                awaits_seen: summary.awaits_seen,
                untagged_questions: summary.untagged_questions,
                requested: summary.requested,
                has_pictures: summary.has_pictures,
                ..ResourceEntry::default()
            });
            continue;
        }
        let all_tags_settled =
            !summary.answered && !summary.tags.is_empty() && remaining_tags.is_empty();
        if all_tags_settled {
            let status = if any_answered_in_words && !any_withdrawn_or_superseded {
                "answered"
            } else {
                "withdrawn"
            };
            entries.push(ResourceEntry {
                id,
                kind: "page".to_string(),
                title: summary.title,
                tags: summary.tags,
                at_ms: summary.created_ms,
                status: status.to_string(),
                url: Some(url),
                source,
                from_thread: thread_ref,
                linked_from: Some(UNPASTED_LINKED_MARKER.to_string()),
                awaits_seen: summary.awaits_seen,
                untagged_questions: summary.untagged_questions,
                requested: summary.requested,
                has_pictures: summary.has_pictures,
                ..ResourceEntry::default()
            });
            continue;
        }
        let direct_surface =
            summary.immediate_surface || summary.from_thread.is_some() || is_v2_coordinator;
        if !summary.answered
            && !direct_surface
            && !unpasted_past_grace(summary.created_ms, working, on_turn_end, now)
        {
            if let Some(flags) = flags.as_deref_mut() {
                flags.deferred_by_grace = true;
            }
            continue;
        }
        let active_tags = if !summary.answered && !summary.tags.is_empty() {
            remaining_tags
        } else {
            summary.tags
        };
        if !summary.answered {
            let waiting = crate::visual_pages::page_question_counts(&state.paths.root_dir, &id)
                .map(|(answered, total)| {
                    let base = total.saturating_sub(answered);
                    if !active_tags.is_empty() {
                        base.min(active_tags.len()).max(1)
                    } else {
                        base.max(1)
                    }
                })
                .unwrap_or_else(|| active_tags.len().max(1));
            open.push(OpenAsker {
                id: id.clone(),
                kind: AskerKind::Page,
                form: None,
                waiting,
                latest_turn: true,
                tags: active_tags.clone(),
                at: summary.created_ms,
                seen_only: summary.awaits_seen
                    || (active_tags.is_empty() && !summary.untagged_questions),
                unpasted_published: true,
            });
        }
        entries.push(ResourceEntry {
            id,
            kind: "page".to_string(),
            title: summary.title,
            tags: active_tags,
            at_ms: summary.created_ms,
            status: if summary.answered {
                "answered"
            } else {
                "waiting"
            }
            .to_string(),
            url: Some(url),
            source,
            from_thread: thread_ref,
            linked_from: Some(UNPASTED_LINKED_MARKER.to_string()),
            awaits_seen: summary.awaits_seen,
            untagged_questions: summary.untagged_questions,
            requested: summary.requested,
            has_pictures: summary.has_pictures,
            ..ResourceEntry::default()
        });
    }
    if let Ok(mut cache) = published_tags_cache().lock() {
        let key = (project_id.to_string(), session_id.to_string());
        if simple_tags.is_empty() {
            cache.remove(&key);
        } else {
            cache.insert(key, simple_tags);
        }
    }
    (open, entries)
}

/// Of `summaries` (a chat's published pages), the unanswered ones published again later with the
/// very same content: the newer copy is the page, answered or not.
///
/// CDXC:SessionChat 2026-12-24 WHY: a page published from standard input records no file, so the
/// `sourcePath` rule cannot tell its second copy from a new page: a coordinator's "Weekly Churn"
/// page was published twice in 14 seconds, the user answered the second, and the first went on
/// waiting for three days. Only byte for byte copies count, never the title alone, and never one that
/// holds answers not sent yet.
fn published_again(
    root_dir: &Path,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    summaries: &[(usize, String, crate::visual_pages::PublishedPageSummary)],
) -> HashSet<String> {
    let open: Vec<_> = summaries
        .iter()
        .filter(|(_, _, page)| !page.answered && page.source_path.is_none())
        .collect();
    if open.is_empty() {
        return HashSet::new();
    }
    // The index too: an answered copy leaves the published list (`note_published_page`'s trim).
    let indexed = crate::session_chat_resources::read_entries(db, project_id, session_id);
    let copies: Vec<(&str, &str, i64)> = summaries
        .iter()
        .filter_map(|(_, id, page)| Some((id.as_str(), page.title.as_str(), page.created_ms?)))
        .chain(
            indexed
                .iter()
                .filter(|entry| {
                    entry.kind == "page"
                        && matches!(entry.status.as_str(), "waiting" | "answered" | "seen")
                })
                .filter_map(|entry| Some((entry.id.as_str(), entry.title.as_str(), entry.at_ms?))),
        )
        .collect();
    open.into_iter()
        .filter(|(_, id, page)| {
            !crate::visual_pages::has_unsent_edits(root_dir, id)
                && page.created_ms.is_some_and(|created| {
                    copies.iter().any(|&(newer, title, at)| {
                        !newer.eq_ignore_ascii_case(id)
                            && at > created
                            && title == page.title
                            && crate::visual_pages::same_page_content(root_dir, id, newer)
                    })
                })
        })
        .map(|(_, id, _)| id.clone())
        .collect()
}

/// One unretired, unanswered `ghostex show` page whose ```visual block is not pasted in chat.
pub(crate) struct UnpastedPage {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) tags: Vec<String>,
    /// True when the page was published during the session's current working turn (still waiting
    /// for this reply to paste it), false when it was published in an earlier turn or while idle.
    pub(crate) current_turn: bool,
}

/// Start time (epoch ms) of the session's current working turn, if known from the session's
/// activity record or coordinator turn starts.
fn current_turn_start_ms(
    db: &rusqlite::Connection,
    session: Option<&Value>,
    key: &(String, String),
) -> Option<i64> {
    let from_session = session.and_then(|session| {
        session
            .pointer("/activity/workingStartedAt")
            .or_else(|| session.pointer("/runtimeSettings/workingStartedAt"))
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
    });
    let from_turns = crate::coordinators::read_turn_starts(db)
        .remove(&format!("{}:{}", key.0, key.1))
        .and_then(|(_, current)| chrono::DateTime::parse_from_rfc3339(&current).ok())
        .map(|at| at.timestamp_millis());
    match (from_session, from_turns) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Unretired, unanswered `ghostex show` pages published by `key` that have not been pasted as a
/// ```visual block in chat, split by whether each belongs to the current working turn or an
/// earlier turn (Q677: avoids hiding freshly missed pages behind the 5-minute working grace).
pub(crate) fn list_unpasted_pages(
    root_dir: &Path,
    db: &rusqlite::Connection,
    key: &(String, String),
) -> Vec<UnpastedPage> {
    if crate::coordinators::is_coordinator_v2(db, key) {
        return Vec::new();
    }
    let ids = read_published_page_ids(db, &key.0, &key.1);
    if ids.is_empty() {
        return Vec::new();
    }
    let session = DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten();
    let working = session
        .as_ref()
        .is_some_and(crate::session_chat_follower::session_chat_hook_working);
    let turn_start_ms = working
        .then(|| current_turn_start_ms(db, session.as_ref(), key))
        .flatten();
    let removed = read_removed_ids(db, &key.0, &key.1);
    let pasted: HashSet<String> = crate::session_chat_resources::read_entries(db, &key.0, &key.1)
        .into_iter()
        .filter(|entry| entry.kind == "page" && entry.linked_from.is_none())
        .map(|entry| entry.id)
        .collect();
    // The user took its answer back: the agent hears about the page when it is sent again.
    let taken_back = crate::visual_pages::taken_back_pages(root_dir);
    let now = now_ms();
    let mut out = Vec::new();
    for id in ids {
        if pasted.contains(&id)
            || removed.iter().any(|r| r == &id)
            || taken_back.contains(&id.to_ascii_lowercase())
        {
            continue;
        }
        let Some(summary) =
            crate::visual_pages::published_page_summary(root_dir, &id, &key.0, &key.1)
        else {
            continue;
        };
        if summary.retired
            || summary.answered
            || summary.immediate_surface
            || summary.from_thread.is_some()
        {
            continue;
        }
        let current_turn = if working {
            match (turn_start_ms, summary.created_ms) {
                (Some(turn_start), Some(created)) => created >= turn_start,
                _ => !unpasted_past_grace(summary.created_ms, true, false, now),
            }
        } else {
            if !unpasted_past_grace(summary.created_ms, false, false, now) {
                continue;
            }
            false
        };
        out.push(UnpastedPage {
            id: summary.id,
            title: summary.title,
            tags: summary.tags,
            current_turn,
        });
    }
    out
}

/// The pages opened through links on this session's cover pages (`note_linked_page`), as the
/// open list's askers (those still waiting) and as resource index entries (all of them, so an
/// answered one reads answered). A page's address is its cover's, with its own id, or this
/// gxserver's own when no reply holds the cover.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// User, of a page's row in Pings on the phone: "When I click on it, I see this notice. It says this question is not in the chat anymore." Its cover was published straight into the coordinator's Inbox by a thread, so no reply held the cover, the section was listed with no address, and every client's tap gave up.
pub(super) fn linked_pages(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    read: &[ResourceEntry],
    tag_times: &TranscriptTagTimes,
    cli_withdrawn: &HashMap<String, i64>,
) -> (Vec<OpenAsker>, Vec<ResourceEntry>) {
    let ids = read_id_list(db, project_id, session_id, LINKED_KEY);
    if ids.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut open = Vec::new();
    let mut entries = Vec::new();
    for id in ids {
        let summary = crate::visual_pages::linked_page_summary(
            &state.paths.root_dir,
            &id,
            project_id,
            session_id,
        );
        let Some(summary) = summary else {
            continue;
        };
        let url = read
            .iter()
            .find(|entry| entry.id == summary.cover)
            .and_then(|entry| entry.url.as_deref())
            .and_then(|url| url.find("/visual/").map(|at| url[..at].to_string()))
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", state.metadata.port));
        let url = Some(format!("{url}/visual/{id}"));
        // Its questions settle as a published page's do: answered in the reader's own words, or
        // withdrawn by the agent.
        let states: Vec<PublishedTagStatus> = summary
            .tags
            .iter()
            .map(|tag| published_tag_status(tag, summary.created_ms, tag_times, cli_withdrawn))
            .collect();
        let status = if summary.answered {
            "answered"
        } else if states.is_empty() || states.contains(&PublishedTagStatus::Open) {
            "waiting"
        } else if states
            .iter()
            .all(|state| *state == PublishedTagStatus::AnsweredInWords)
        {
            "answered"
        } else {
            "withdrawn"
        };
        let tags: Vec<String> = if status == "waiting" {
            summary
                .tags
                .iter()
                .zip(&states)
                .filter(|(_, state)| **state == PublishedTagStatus::Open)
                .map(|(tag, _)| tag.clone())
                .collect()
        } else {
            summary.tags.clone()
        };
        if status == "waiting" {
            open.push(OpenAsker {
                id: id.clone(),
                kind: AskerKind::Page,
                form: None,
                waiting: crate::visual_pages::page_question_counts(&state.paths.root_dir, &id)
                    .map_or(1, |(answered, total)| total.saturating_sub(answered))
                    .min(if tags.is_empty() {
                        usize::MAX
                    } else {
                        tags.len()
                    })
                    .max(1),
                latest_turn: false,
                tags: tags.clone(),
                at: summary.created_ms,
                seen_only: summary.awaits_seen,
                unpasted_published: false,
            });
        }
        entries.push(ResourceEntry {
            id,
            kind: "page".to_string(),
            title: summary.title,
            untagged_questions: !summary.awaits_seen && tags.is_empty(),
            tags,
            at_ms: summary.created_ms,
            status: status.to_string(),
            url,
            linked_from: Some(summary.cover),
            awaits_seen: summary.awaits_seen,
            ..ResourceEntry::default()
        });
    }
    (open, entries)
}
