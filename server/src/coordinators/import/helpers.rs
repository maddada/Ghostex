//! Import classification, legacy conversion and summary rendering.
use super::*;
pub(super) fn session_display_title(session: &Value, fallback: &str) -> String {
    let projected = project_session_title(session);
    projected
        .get("title")
        .and_then(Value::as_str)
        .or_else(|| session.get("title").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| fallback.to_string())
}

pub(super) fn thread_state_label(state: ThreadState) -> &'static str {
    match state {
        ThreadState::Waiting => "waiting",
        ThreadState::Working => "working",
        ThreadState::Finished => "finished",
        ThreadState::Sleeping => "sleeping",
        ThreadState::Closed => "closed",
        ThreadState::Done => "done",
    }
}

pub(super) fn normalize_title(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .trim_end_matches(['.', ':', ';'])
        .to_ascii_lowercase()
}

/// The same open to-do in both coordinators. A title alone does not say so: two threads ask "Merge
/// it?" about different things.
pub(super) fn asks_the_same(left: &NeedsYouItem, right: &NeedsYouItem) -> bool {
    let mut left = left.clone();
    // What says when and how it was asked, not what it asks.
    left.tag.clone_from(&right.tag);
    left.asked_at.clone_from(&right.asked_at);
    left.snoozed_until.clone_from(&right.snoozed_until);
    left.kind.clone_from(&right.kind);
    left.notified = right.notified;
    left == *right
}

pub(super) fn is_hex_page_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn build_dest_tag_state(
    root_dir: &Path,
    db: &Connection,
    dest_key: &SessionKey,
    cancel_restore: bool,
) -> Result<TransferTagState, DomainStateError> {
    let mut state = TransferTagState::default();
    let mut add = |raw: &str| {
        if let Some(num) = TransferTagState::parse_q_number(raw) {
            state.taken.insert(format!("Q{num}"));
            state.floor = state.floor.max(num);
        }
    };
    for item in list_work_items(db, dest_key)? {
        if cancel_restore && item.dropped_at.is_some() {
            continue;
        }
        for ask in &item.asks {
            if cancel_restore && !ask.is_open() {
                continue;
            }
            add(&ask.tag);
        }
    }
    for tag in crate::session_needs_you::todo_tags(db, dest_key) {
        add(&tag);
    }
    // The chat's own reading below is in memory only: gone after a start, until its first sweep.
    for entry in crate::session_chat_resources::read_entries(db, &dest_key.0, &dest_key.1) {
        if cancel_restore && entry.status != "waiting" {
            continue;
        }
        entry.tags.iter().for_each(|tag| add(tag));
    }
    if !cancel_restore {
        for tag in crate::session_chat_open_questions::asked_question_tags(&dest_key.0, &dest_key.1)
            .into_keys()
        {
            add(&tag);
        }
    }
    for tag in
        crate::session_chat_open_questions::published_page_tags(root_dir, db, dest_key).into_keys()
    {
        add(&tag);
    }
    state.floor = state
        .floor
        .max(crate::session_needs_you::highest_tag(db, dest_key));
    Ok(state)
}

/// The pages the chat counts as over, also those without an answer of their own: answered in words,
/// or with every question withdrawn. Lowercased ids.
pub(super) fn settled_pages(
    resources: &[ghostex_gx_chat_core::questions::resource_index::ResourceEntry],
) -> HashSet<String> {
    resources
        .iter()
        .filter(|entry| entry.kind == "page")
        .filter(|entry| matches!(entry.status.as_str(), "answered" | "withdrawn"))
        .map(|entry| entry.id.to_ascii_lowercase())
        .collect()
}

/// Whether page `id` waits in one of the threads that move, which published it itself.
pub(super) fn moved_threads_page(root_dir: &Path, id: &str, moved_threads: &[Value]) -> bool {
    let publisher = crate::visual_pages::page_session_ref(root_dir, id);
    publisher.is_some_and(|publisher| {
        (moved_threads.iter()).any(|thread| thread["ref"].as_str() == Some(publisher.as_str()))
    }) && crate::visual_pages::another_sessions_page_waits(root_dir, id, ("", ""))
}

/// When what is snoozed in this chat comes back (epoch ms), whatever it is.
pub(super) fn snooze_ends(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Vec<i64> {
    let session = repository.get_session(&key.0, &key.1).ok().flatten();
    let todos = session
        .map(|session| NeedsYouRecord::of(&session).open)
        .unwrap_or_default();
    let items = list_work_items(db, key).unwrap_or_default();
    let written = (todos.into_iter().map(|todo| todo.snoozed_until))
        .chain((items.into_iter().flat_map(|item| item.asks)).map(|ask| ask.snoozed_until))
        .flatten()
        .filter_map(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
        .map(|at| at.timestamp_millis());
    crate::session_chat_open_questions::put_offs(db, &key.0, &key.1)
        .into_iter()
        .filter_map(|put_off| put_off.until)
        .chain(written)
        .filter(|end| *end > chrono::Utc::now().timestamp_millis())
        .collect()
}

/// Discovers active (unanswered, unretired, unremoved) Live pages owned by `source_key` from the
/// union of `sessionChatPublishedPages`, `sessionChatOpenQuestions.ids`, and waiting entries in
/// `session_chat_resources`, deduplicating by id and keeping only the newest copy per `sourcePath`.
pub(super) fn discover_active_pages(
    root_dir: &Path,
    db: &Connection,
    source_key: &SessionKey,
    source_removed: &HashSet<String>,
    source_retired: &HashSet<String>,
    source_resources: &[ghostex_gx_chat_core::questions::resource_index::ResourceEntry],
    source_open_ids: &[String],
) -> (Vec<crate::visual_pages::ImportPageRecord>, Vec<String>) {
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // A cover goes along for a section of it that still waits.
    let mut settled = settled_pages(source_resources);
    for entry in (source_resources.iter()).filter(|entry| entry.status == "waiting") {
        if let Some(cover) = &entry.linked_from {
            settled.remove(&cover.to_ascii_lowercase());
        }
    }
    let mut push_id = |id: &str| {
        let trimmed = id.trim();
        if !is_hex_page_id(trimmed) {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        if source_removed.contains(&lower)
            || source_retired.contains(&lower)
            || settled.contains(&lower)
        {
            return;
        }
        if seen.insert(lower) {
            candidate_ids.push(trimmed.to_string());
        }
    };
    for id in crate::session_chat_open_questions::read_published_page_ids(
        db,
        &source_key.0,
        &source_key.1,
    ) {
        push_id(&id);
    }
    for id in source_open_ids {
        push_id(id);
    }
    for entry in source_resources {
        if entry.kind == "page" && entry.status == "waiting" {
            push_id(&entry.id);
        }
    }

    let mut records: Vec<crate::visual_pages::ImportPageRecord> = Vec::new();
    for id in candidate_ids {
        let Some(rec) = crate::visual_pages::read_import_page_record(root_dir, &id) else {
            continue;
        };
        if rec.answered || rec.retired {
            continue;
        }
        if rec.linked_from.is_some() {
            // Cover-linked section pages ride along with their parent cover page.
            continue;
        }
        if !rec.session_ref.is_empty() {
            let (pid, sid) =
                crate::agent_hooks::probing::parse_global_session_ref(&rec.session_ref);
            if pid.as_deref() != Some(source_key.0.as_str())
                || sid.as_deref() != Some(source_key.1.as_str())
            {
                continue;
            }
        }
        records.push(rec);
    }

    // Sort oldest -> newest, then drop superseded earlier copies sharing the same `sourcePath`.
    records.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut newest_by_source: HashMap<String, usize> = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        if let Some(ref sp) = rec.source_path {
            newest_by_source.insert(crate::visual_pages::source_key_of(sp), idx);
        }
    }
    let mut kept = Vec::new();
    let mut superseded = Vec::new();
    for (idx, rec) in records.into_iter().enumerate() {
        let is_newest = match rec.source_path.as_deref() {
            Some(sp) => newest_by_source.get(&crate::visual_pages::source_key_of(sp)) == Some(&idx),
            None => true,
        };
        if is_newest {
            kept.push(rec);
        } else {
            superseded.push(rec.id);
        }
    }
    (kept, superseded)
}

/// Conservative classifier distinguishing reminder-type memory notes (deferred ideas/tasks the user
/// asked to revisit later) from standing rules, preferences, and "how to work" instructions.
pub fn is_reminder_memory_note(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    const EXPLICIT_PREFIXES: &[&str] = &[
        "reminder for the user:",
        "reminder for user:",
        "reminder:",
        "remind the user:",
        "remind the user ",
        "remind me:",
        "remind me ",
        "todo:",
        "to-do:",
        "to do:",
        "follow up:",
        "follow-up:",
        "revisit later:",
        "decide later:",
        "deferred:",
        "deferred task:",
        "later idea:",
        "later:",
    ];
    if EXPLICIT_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    const RULE_PREFIXES: &[&str] = &[
        "never ",
        "always ",
        "don't ",
        "do not ",
        "rules ",
        "rule:",
        "user rule",
        "my pm rules",
        "briefs:",
        "handovers:",
        "bullets:",
        "agent choice",
        "only the orchestrator",
        "only the coordinator",
        "before pushing",
        "after every ",
        "self-heal:",
        "usage windows",
        "lasting notes",
        "outside contributors",
        "smoke tests",
        "worker threads ",
        "thread models:",
        "commit message",
    ];
    if RULE_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return false;
    }
    const REMINDER_PHRASES: &[&str] = &[
        "remind me later",
        "remind the user later",
        "asked to be reminded",
        "ask me again later",
        "check back later",
        "revisit this later",
    ];
    REMINDER_PHRASES.iter().any(|p| lower.contains(p))
}

pub(super) fn reminder_title_from_note(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    const STRIP_PREFIXES: &[&str] = &[
        "reminder for the user:",
        "reminder for user:",
        "reminder:",
        "remind the user:",
        "remind the user to ",
        "remind me:",
        "remind me to ",
        "todo:",
        "to-do:",
        "to do:",
        "follow up:",
        "follow-up:",
        "revisit later:",
        "deferred task:",
        "deferred:",
        "later idea:",
        "later:",
    ];
    let mut body = trimmed;
    for prefix in STRIP_PREFIXES {
        if lower.starts_with(prefix) {
            body = trimmed[prefix.len()..].trim();
            break;
        }
    }
    // Prefer the leading clause before a long parenthetical when building the short title; full
    // verbatim text stays on the work item's `now` line so nothing is lost.
    let head = body
        .split_once(" (")
        .map(|(before, _)| before.trim())
        .filter(|before| before.chars().count() >= 16)
        .unwrap_or(body)
        .trim_end_matches(['.', ';', ':'])
        .trim();
    let capitalized = capitalize_first(head);
    clip_chars(&capitalized, LATER_TITLE_MAX_CHARS)
}

pub(super) fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(s.len());
    for ch in first.to_uppercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out
}

pub(super) fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut clipped: String = s.chars().take(max.saturating_sub(1)).collect();
    if let Some(space) = clipped.rfind(' ') {
        if space > max / 2 {
            clipped.truncate(space);
        }
    }
    clipped = clipped.trim_end_matches([' ', ',', ';', ':']).to_string();
    clipped.push('…');
    clipped
}

pub(super) fn classify_coordinator_memories(
    source: &CoordinatorRecord,
) -> (Vec<PlannedLaterItem>, usize) {
    let mut reminders = Vec::new();
    let mut rules_skipped = 0usize;
    for (idx, note) in source.memory.iter().enumerate() {
        if is_reminder_memory_note(&note.text) {
            let title = reminder_title_from_note(&note.text);
            if !title.is_empty() {
                reminders.push(PlannedLaterItem {
                    title,
                    detail: note.text.trim().to_string(),
                    source_kind: "reminder",
                    source_label: format!("memory #{}", idx + 1),
                });
                continue;
            }
        }
        rules_skipped += 1;
    }
    (reminders, rules_skipped)
}

/// Turns an open Suggestion `StatusNote` into one or more Later work-item plans. When Ghostex
/// bundled multiple suggestions into one `"Suggestion: X and N more"` card whose detail lines are
/// all `- **Title:** body`, each bullet becomes its own clean Later item.
pub(super) fn expand_suggestion_note(
    note: &StatusNote,
    source_title: &str,
) -> Vec<PlannedLaterItem> {
    let title_lower = note.title.trim().to_ascii_lowercase();
    // What joined it from other chats comes along whole.
    let is_grouped = title_lower.contains(" and ")
        && title_lower.ends_with(" more")
        && note.reported_by.len() < 2;
    if is_grouped && !note.detail.trim().is_empty() {
        let lines: Vec<&str> = note
            .detail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let parsed: Vec<(String, String)> = lines
            .iter()
            .filter_map(|line| parse_bold_bullet(line))
            .collect();
        if !parsed.is_empty() && parsed.len() == lines.len() {
            return parsed
                .into_iter()
                .map(|(sub_title, sub_body)| PlannedLaterItem {
                    title: clip_chars(&capitalize_first(&sub_title), LATER_TITLE_MAX_CHARS),
                    detail: if sub_body.is_empty() {
                        format!("Imported suggestion from {source_title} ({}).", note.id)
                    } else {
                        sub_body
                    },
                    source_kind: "suggestion",
                    source_label: note.id.clone(),
                })
                .collect();
        }
    }
    let clean_title = note.plain_title();
    let whole = note.whole_detail();
    let detail = if whole.is_empty() {
        format!("Imported suggestion from {source_title} ({}).", note.id)
    } else {
        whole
    };
    vec![PlannedLaterItem {
        title: clip_chars(&capitalize_first(clean_title), LATER_TITLE_MAX_CHARS),
        detail,
        source_kind: "suggestion",
        source_label: note.id.clone(),
    }]
}

pub(super) fn parse_bold_bullet(line: &str) -> Option<(String, String)> {
    let rest = line
        .strip_prefix("- **")
        .or_else(|| line.strip_prefix("* **"))?;
    let end = rest.find("**")?;
    let head = rest[..end].trim().trim_end_matches(':').trim();
    if head.is_empty() {
        return None;
    }
    let tail = rest[end + 2..]
        .trim_start()
        .strip_prefix(':')
        .unwrap_or(rest[end + 2..].trim_start())
        .trim();
    Some((head.to_string(), tail.to_string()))
}

pub(super) fn clamp_attributed_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

pub(super) struct SkippedPolicyContext<'a> {
    pub(super) source: &'a CoordinatorRecord,
    pub(super) source_key: &'a SessionKey,
    pub(super) memory_rules_skipped: usize,
    pub(super) goal_moved: bool,
    pub(super) instructions_moved: bool,
    pub(super) standing_rules_moved: bool,
    pub(super) control_settings_moved: bool,
    pub(super) item_outcomes_skipped: usize,
    pub(super) work_numbers_reset: bool,
    pub(super) finished_work_left_behind: usize,
    pub(super) automations_on_source: &'a [(String, String)],
    pub(super) automations_move_on_commit: bool,
    pub(super) model_fallback: Option<&'a super::super::v2_rollout::ModelFallbackInfo>,
    pub(super) approval_not_raised: Option<&'a str>,
    pub(super) v2_full_handoff: bool,
}

pub(super) fn build_skipped_policy(db: &Connection, ctx: &SkippedPolicyContext<'_>) -> Value {
    let raw_playbooks: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            params![PLAYBOOKS_METADATA_KEY],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let parsed_pb: Value = raw_playbooks
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| json!({}));
    let global_overrides_chars = if ctx.v2_full_handoff {
        0
    } else {
        parsed_pb
            .pointer("/overrides/text")
            .and_then(Value::as_str)
            .map(|s| s.trim().chars().count())
            .unwrap_or(0)
    };
    let global_section_overrides = if ctx.v2_full_handoff {
        0
    } else {
        parsed_pb
            .get("sectionOverrides")
            .and_then(Value::as_object)
            .map(Map::len)
            .unwrap_or(0)
    };
    let project_section_overrides = if ctx.v2_full_handoff {
        0
    } else {
        parsed_pb
            .pointer(&format!("/projectSectionOverrides/{}", ctx.source_key.0))
            .and_then(Value::as_object)
            .map(Map::len)
            .unwrap_or(0)
    };
    let legacy_copy_present = !ctx.v2_full_handoff
        && (parsed_pb
            .pointer(&format!("/projects/{}/text", ctx.source_key.0))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
            || parsed_pb
                .pointer("/all/text")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()));

    let goal_skipped = !ctx.goal_moved && !ctx.source.goal.trim().is_empty();
    let instructions_chars_skipped = if ctx.instructions_moved {
        0
    } else {
        ctx.source.instructions.trim().chars().count()
    };
    let standing_rules_skipped = if ctx.standing_rules_moved {
        0
    } else {
        super::super::standing_rules::read_standing_rules(db, ctx.source_key).len()
    };
    let control_settings_skipped =
        !ctx.control_settings_moved && super::super::control::has_custom_config(db, ctx.source_key);
    let automations_left_behind: Vec<Value> = if ctx.automations_move_on_commit {
        Vec::new()
    } else {
        ctx.automations_on_source
            .iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect()
    };
    let automations_moving_on_commit: Vec<Value> = if ctx.automations_move_on_commit {
        ctx.automations_on_source
            .iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect()
    } else {
        Vec::new()
    };

    let mut lines: Vec<String> = Vec::new();
    if goal_skipped {
        lines.push("Coordinator goal".to_string());
    }
    if instructions_chars_skipped > 0 {
        lines.push(format!(
            "Standing instructions ({instructions_chars_skipped} chars)"
        ));
    }
    if ctx.memory_rules_skipped > 0 {
        lines.push(format!(
            "Memory notes/rules ({})",
            plural(ctx.memory_rules_skipped, "note")
        ));
    }
    if standing_rules_skipped > 0 {
        lines.push(format!(
            "Coordinator standing rules ({})",
            plural(standing_rules_skipped, "rule")
        ));
    }
    if control_settings_skipped {
        lines.push("Control panel settings".to_string());
    }
    if ctx.item_outcomes_skipped > 0 {
        lines.push(format!(
            "Work item targets and \"done when\" criteria ({})",
            plural(ctx.item_outcomes_skipped, "item")
        ));
    }
    if ctx.work_numbers_reset {
        lines.push("Work item numbers start again at W1".to_string());
    }
    if ctx.finished_work_left_behind > 0 {
        lines.push(format!(
            "Finished work stays in the old chat ({})",
            plural(ctx.finished_work_left_behind, "item")
        ));
    }
    let section_overrides = global_section_overrides + project_section_overrides;
    if global_overrides_chars > 0 || section_overrides > 0 || legacy_copy_present {
        lines.push(format!(
            "Playbook overrides ({global_overrides_chars} chars, {section_overrides} section overrides)"
        ));
    }
    if !automations_left_behind.is_empty() {
        let names: Vec<&str> = ctx
            .automations_on_source
            .iter()
            .map(|(_, name)| name.as_str())
            .collect();
        lines.push(format!(
            "Automations reporting to the old chat ({}): {}",
            names.len(),
            names.join(", ")
        ));
    }
    if let Some(desc) = ctx.model_fallback.and_then(|fb| fb.describe()) {
        lines.push(desc);
    }
    if let Some(notice) = ctx.approval_not_raised {
        lines.push(notice.to_string());
    }

    let mut out = json!({
        "goalSkipped": goal_skipped,
        "instructionsCharsSkipped": instructions_chars_skipped,
        "memoryRulesSkipped": ctx.memory_rules_skipped,
        "playbookOverridesCharsSkipped": global_overrides_chars,
        "sectionOverridesSkipped": section_overrides,
        "legacyPlaybookCopySkipped": legacy_copy_present,
        "standingRulesSkipped": standing_rules_skipped,
        "controlSettingsSkipped": control_settings_skipped,
        "itemOutcomesSkipped": ctx.item_outcomes_skipped,
        "workNumbersReset": ctx.work_numbers_reset,
        "finishedWorkLeftBehind": ctx.finished_work_left_behind,
        "automationsLeftBehind": automations_left_behind,
        "automationsMovingOnCommit": automations_moving_on_commit,
        "lines": lines,
    });
    if let Some(fb) = ctx.model_fallback {
        out["modelFallback"] = json!(fb);
    }
    if let Some(notice) = ctx.approval_not_raised {
        out["approvalNotRaised"] = json!(notice);
    }
    out
}

/// Fallback for ancient v1 databases that still contain open `coordinator_board_items` rows not
/// present in `coordinator_work_items`.
#[allow(clippy::too_many_arguments)]
pub(super) fn migrate_legacy_board_items(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    dry_run: bool,
    dry_run_offset: i64,
    existing_open_titles: &mut HashSet<String>,
    attached_threads: &mut HashSet<(String, String, String)>,
    now: &str,
) -> Result<Vec<Value>, DomainStateError> {
    let mut stmt = match db.prepare(
        "SELECT itemNumber, title, boardGroup, note, link, release, untested, tag, \
                threadServerId, threadProjectId, threadSessionId, createdAt \
         FROM coordinator_board_items \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
           AND doneAt IS NULL AND removedAt IS NULL \
           AND itemNumber NOT IN ( \
             SELECT itemNumber FROM coordinator_work_items \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
           ) \
         ORDER BY itemNumber",
    ) {
        Ok(s) => s,
        Err(_) => return Ok(Vec::new()),
    };
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        i64,
        String,
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
    )> = stmt
        .query_map(params![source_key.0, source_key.1], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(6)?.unwrap_or(0),
                row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                row.get::<_, Option<String>>(10)?.unwrap_or_default(),
                row.get::<_, Option<String>>(11)?.unwrap_or_default(),
            ))
        })
        .map_err(sql_error)?
        .filter_map(Result::ok)
        .collect();
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut next_num = if dry_run {
        next_item_number(db, dest_key)? + dry_run_offset
    } else {
        next_item_number(db, dest_key)?
    };
    let mut out = Vec::new();
    for (old_num, title, group, note, link, release, untested, tag, tsrv, tpid, tsid, created_at) in
        rows
    {
        let title_trimmed = title.trim();
        if title_trimmed.is_empty() {
            continue;
        }
        let norm = normalize_title(title_trimmed);
        if existing_open_titles.contains(&norm) {
            continue;
        }
        existing_open_titles.insert(norm);
        let (status, reason) = match group.trim().to_ascii_lowercase().as_str() {
            "in-progress" | "moving" => ("moving", ""),
            "on-hold" | "waiting" => ("waiting", ""),
            "blocked" => ("blocked", ""),
            "needs-you" | "needs" => ("needs", ""),
            "next" => ("later", "next"),
            "held" => ("later", "held"),
            "parked" => ("later", "parked"),
            _ => ("later", "backlog"),
        };
        let mut threads = Vec::new();
        if !tpid.trim().is_empty() && !tsid.trim().is_empty() {
            attached_threads.insert((tsrv.clone(), tpid.clone(), tsid.clone()));
            threads.push(WorkThread {
                server_id: tsrv,
                project_id: tpid,
                session_id: tsid.clone(),
            });
        }
        let links = if link.trim().is_empty() {
            Vec::new()
        } else {
            vec![link.trim().to_string()]
        };
        let new_ref = if !dry_run {
            let mut item = WorkItem {
                number: 0,
                title: title_trimmed.to_string(),
                status: status.to_string(),
                reason: reason.to_string(),
                now: note.trim().to_string(),
                link: link.trim().to_string(),
                links: links.clone(),
                release,
                untested: untested != 0,
                tag,
                threads,
                history: vec![WorkEvent {
                    at: now.to_string(),
                    kind: "transfer".to_string(),
                    text: format!(
                        "Imported legacy board card B{old_num} from {}",
                        source_key.1
                    ),
                    status: status.to_string(),
                }],
                created_at: if created_at.is_empty() {
                    now.to_string()
                } else {
                    created_at
                },
                updated_at: now.to_string(),
                ..WorkItem::default()
            };
            let new_num = insert_new_work_item_in_tx(db, dest_key, &mut item)?;
            db.execute(
                "UPDATE coordinator_board_items SET removedAt = ?4, updatedAt = ?4 \
                 WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
                params![source_key.0, source_key.1, old_num, now],
            )
            .map_err(sql_error)?;
            format!("W{new_num}")
        } else {
            let new_num = next_num;
            next_num += 1;
            format!("W{new_num}")
        };
        out.push(json!({
            "from": format!("B{old_num}"),
            "to": new_ref,
            "title": title_trimmed,
            "status": status,
            "requests": 0,
            "steps": 0,
            "links": links.len(),
            "linkUrls": links,
            "asks": [],
            "threads": if tsid.is_empty() { Vec::<String>::new() } else { vec![tsid] },
            "legacyBoard": true,
        }));
    }
    Ok(out)
}

pub(super) fn plural(n: usize, singular: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {singular}s")
    }
}

pub(super) fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn is_safe_href(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_import_summary_html(
    page_title: &str,
    source_title: &str,
    source_ref: &str,
    source_version: &str,
    work_items: &[Value],
    threads: &[Value],
    approvals: &[Value],
    todos: &[Value],
    forms: &[Value],
    pages: &[Value],
    coming_pages: &[Value],
    suggestions: &[Value],
    reminders: &[Value],
    scheduled_reminders: &[Value],
    skipped_scheduled_reminders: &[Value],
    statuses: &[Value],
    skipped_sleeping: &[Value],
    left_resolved_or_closed: usize,
    skipped_policy: &Value,
    v2_state_moved: Option<&Value>,
    merged_from_v2: Option<&Value>,
    warnings: &[String],
) -> String {
    let mut chips = Vec::new();
    if !work_items.is_empty() {
        chips.push(plural(work_items.len(), "work item"));
    }
    if !threads.is_empty() {
        chips.push(plural(threads.len(), "thread"));
    }
    if !approvals.is_empty() {
        chips.push(plural(approvals.len(), "approval"));
    }
    let ping_count = todos.len() + forms.len();
    if ping_count > 0 {
        chips.push(plural(ping_count, "open ping"));
    }
    if !pages.is_empty() {
        chips.push(plural(pages.len(), "Live page"));
    }
    if !coming_pages.is_empty() {
        chips.push(plural(coming_pages.len(), "coming page"));
    }
    if !suggestions.is_empty() {
        chips.push(plural(suggestions.len(), "suggestion"));
    }
    if !reminders.is_empty() {
        chips.push(plural(reminders.len(), "reminder"));
    }
    if !scheduled_reminders.is_empty() {
        chips.push(plural(scheduled_reminders.len(), "scheduled reminder"));
    }
    if v2_state_moved.is_some() {
        chips.push("v2 settings moved".to_string());
    } else if merged_from_v2.is_some() {
        chips.push("merged into main".to_string());
    } else {
        chips.push("0 rules copied".to_string());
    }

    let mut sections = String::new();

    if let Some(moved_v2) = v2_state_moved {
        let mut items = Vec::new();
        if moved_v2["goal"] == true {
            items.push("Coordinator goal".to_string());
        }
        if moved_v2["instructions"] == true {
            items.push("Standing instructions".to_string());
        }
        let notes = moved_v2["memoryNotes"].as_u64().unwrap_or(0) as usize;
        if notes > 0 {
            items.push(format!("Memory notes ({})", plural(notes, "note")));
        }
        let rules = moved_v2["standingRules"].as_u64().unwrap_or(0) as usize;
        if rules > 0 {
            items.push(format!("Standing rules ({})", plural(rules, "rule")));
        }
        if moved_v2["controlSettings"] == true {
            items.push("Control panel settings".to_string());
        }
        let outcomes = moved_v2["itemOutcomes"].as_u64().unwrap_or(0) as usize;
        if outcomes > 0 {
            items.push(format!(
                "Item targets and \"done when\" criteria ({})",
                plural(outcomes, "item")
            ));
        }
        if moved_v2["numbersPreserved"] == true && !work_items.is_empty() {
            items.push("Work item numbers preserved".to_string());
        }
        if let Some(autos) = skipped_policy["automationsMovingOnCommit"]
            .as_array()
            .filter(|a| !a.is_empty())
        {
            let names: Vec<&str> = autos.iter().filter_map(|a| a["name"].as_str()).collect();
            if !names.is_empty() {
                items.push(format!(
                    "Automations moving on commit ({}): {}",
                    names.len(),
                    names.join(", ")
                ));
            }
        }
        if !items.is_empty() {
            sections.push_str(
                "  <section class=\"imp-sec\">\n    <h2>Coordinator state moved</h2>\n    <ul class=\"imp-list\">\n",
            );
            for line in &items {
                sections.push_str(&format!("      <li>{}</li>\n", esc_html(line)));
            }
            sections.push_str("    </ul>\n  </section>\n");
        }
    }

    if let Some(merged) = merged_from_v2 {
        let mut items = Vec::new();
        if merged["goalAdded"] == true {
            items.push(format!("Goal from {source_title} (added with attribution)"));
        }
        if merged["instructionsAdded"] == true {
            items.push(format!(
                "Standing instructions from {source_title} (added with attribution)"
            ));
        }
        let notes = merged["memoryNotesAdded"].as_u64().unwrap_or(0) as usize;
        if notes > 0 {
            items.push(format!(
                "Memory notes from {source_title} ({}, each attributed)",
                plural(notes, "note")
            ));
        }
        let rules = merged["standingRulesAdded"].as_u64().unwrap_or(0) as usize;
        if rules > 0 {
            items.push(format!(
                "Standing rules from {source_title} ({}, unconfirmed stay unconfirmed)",
                plural(rules, "rule")
            ));
        }
        let outcomes = merged["itemOutcomesMoved"].as_u64().unwrap_or(0) as usize;
        if outcomes > 0 {
            items.push(format!(
                "Item targets and \"done when\" criteria ({})",
                plural(outcomes, "item")
            ));
        }
        if !items.is_empty() {
            sections.push_str(&format!(
                "  <section class=\"imp-sec\">\n    <h2>Merged from {}</h2>\n    <ul class=\"imp-list\">\n",
                esc_html(source_title)
            ));
            for line in &items {
                sections.push_str(&format!("      <li>{}</li>\n", esc_html(line)));
            }
            sections.push_str("    </ul>\n  </section>\n");
        }
    }

    if !work_items.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Work items ({})</h2>\n    <ul class=\"imp-list\">\n",
            work_items.len()
        ));
        for item in work_items {
            let to = item["to"].as_str().unwrap_or("");
            let from = item["from"].as_str().unwrap_or("");
            let title = item["title"].as_str().unwrap_or("");
            let status = item["status"].as_str().unwrap_or("");
            let mut meta_parts = vec![format!("{to} (was {from})"), status.to_string()];
            if let Some(asks) = item["asks"].as_array().filter(|a| !a.is_empty()) {
                let tags: Vec<String> = asks
                    .iter()
                    .filter_map(|a| {
                        let t = a["tag"].as_str()?;
                        match a["fromTag"].as_str() {
                            Some(old) => Some(format!("{t} (was {old})")),
                            None => Some(t.to_string()),
                        }
                    })
                    .collect();
                if !tags.is_empty() {
                    meta_parts.push(format!("asks: {}", tags.join(", ")));
                }
            }
            let links_html = item["linkUrls"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|u| {
                            if is_safe_href(u) {
                                format!(
                                    " <a href=\"{}\" target=\"_blank\" rel=\"noopener\">{}</a>",
                                    esc_html(u),
                                    esc_html(u)
                                )
                            } else {
                                format!(" <code>{}</code>", esc_html(u))
                            }
                        })
                        .collect::<String>()
                })
                .unwrap_or_default();
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{}</span>{}</li>\n",
                esc_html(title),
                esc_html(&meta_parts.join(" · ")),
                links_html,
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !threads.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Threads relinked ({})</h2>\n    <ul class=\"imp-list\">\n",
            threads.len()
        ));
        for th in threads {
            let title = th["title"].as_str().unwrap_or("");
            let tref = th["ref"].as_str().unwrap_or("");
            let st = th["state"].as_str().unwrap_or("");
            let mut extra = vec![st.to_string()];
            if th["remote"].as_bool() == Some(true) {
                extra.push("remote".to_string());
            }
            if th["unreported"].as_bool() == Some(true) {
                extra.push("unreported".to_string());
            }
            if th["needsApproval"].as_bool() == Some(true) {
                extra.push("waiting on approval".to_string());
            }
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · <code>{}</code></span></li>\n",
                esc_html(title),
                esc_html(&extra.join(" · ")),
                esc_html(tref),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !todos.is_empty() || !forms.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Open asks and pings ({})</h2>\n    <ul class=\"imp-list\">\n",
            todos.len() + forms.len()
        ));
        for td in todos {
            let tag = td["tag"].as_str().unwrap_or("");
            let title = td["title"].as_str().unwrap_or("");
            let label = match td["fromTag"].as_str() {
                Some(old) => format!("{tag} (was {old})"),
                None => tag.to_string(),
            };
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{}</span></li>\n",
                esc_html(title),
                esc_html(&label),
            ));
        }
        for form in forms {
            let tag = form["tag"].as_str().unwrap_or("");
            let title = form["title"].as_str().unwrap_or("");
            let name = match form["url"].as_str() {
                Some(url) => format!("<a href=\"{}\">{}</a>", esc_html(url), esc_html(title)),
                None => format!("<b>{}</b>", esc_html(title)),
            };
            sections.push_str(&format!(
                "      <li>{name} <span class=\"imp-meta\">{} · inline form</span></li>\n",
                esc_html(tag),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !pages.is_empty() || !coming_pages.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Live pages ({})</h2>\n    <ul class=\"imp-list\">\n",
            pages.len() + coming_pages.len()
        ));
        for pg in pages {
            let title = pg["title"].as_str().unwrap_or("");
            let url = pg["url"].as_str().unwrap_or("");
            let kind = pg["kind"].as_str().unwrap_or("status");
            let mut tags_label = if kind == "questions" {
                let tags: Vec<&str> = pg["tags"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                if tags.is_empty() {
                    "question page".to_string()
                } else {
                    format!("questions: {}", tags.join(", "))
                }
            } else {
                "unread status".to_string()
            };
            if let Some(remapped) = pg["retagged"].as_array().filter(|r| !r.is_empty()) {
                let pairs: Vec<String> = remapped
                    .iter()
                    .filter_map(|r| {
                        Some(format!("{} -> {}", r["from"].as_str()?, r["to"].as_str()?))
                    })
                    .collect();
                if !pairs.is_empty() {
                    tags_label.push_str(&format!(" · retagged {}", pairs.join(", ")));
                }
            }
            sections.push_str(&format!(
                "      <li><a href=\"{}\">{}</a> <span class=\"imp-meta\">{}</span></li>\n",
                esc_html(url),
                esc_html(title),
                esc_html(&tags_label),
            ));
        }
        for cp in coming_pages {
            let title = cp["title"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">coming page · moved to In progress</span></li>\n",
                esc_html(title),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !suggestions.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Suggestions added to Later ({})</h2>\n    <ul class=\"imp-list\">\n",
            suggestions.len()
        ));
        for sg in suggestions {
            let to = sg["to"].as_str().unwrap_or("");
            let from = sg["from"].as_str().unwrap_or("");
            let title = sg["title"].as_str().unwrap_or("");
            let detail = sg["detail"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · from {}</span><div class=\"imp-detail\">{}</div></li>\n",
                esc_html(title),
                esc_html(to),
                esc_html(from),
                esc_html(detail),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !reminders.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Reminders added to Later ({})</h2>\n    <ul class=\"imp-list\">\n",
            reminders.len()
        ));
        for rm in reminders {
            let to = rm["to"].as_str().unwrap_or("");
            let from = rm["from"].as_str().unwrap_or("");
            let title = rm["title"].as_str().unwrap_or("");
            let detail = rm["detail"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · from {}</span><div class=\"imp-detail\">{}</div></li>\n",
                esc_html(title),
                esc_html(to),
                esc_html(from),
                esc_html(detail),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !scheduled_reminders.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Scheduled reminders moved ({})</h2>\n    <ul class=\"imp-list\">\n",
            scheduled_reminders.len()
        ));
        for rm in scheduled_reminders {
            let tag = rm["tag"].as_str().unwrap_or("");
            let message = rm["message"].as_str().unwrap_or("");
            let due_at = rm["dueAt"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · due {}</span></li>\n",
                esc_html(message),
                esc_html(tag),
                esc_html(due_at),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !skipped_scheduled_reminders.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Scheduled reminders left on old coordinator ({})</h2>\n    <ul class=\"imp-list\">\n",
            skipped_scheduled_reminders.len()
        ));
        for rm in skipped_scheduled_reminders {
            let tag = rm["tag"].as_str().unwrap_or("");
            let message = rm["message"].as_str().unwrap_or("");
            let due_at = rm["dueAt"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · due {} · stayed on old coordinator</span></li>\n",
                esc_html(message),
                esc_html(tag),
                esc_html(due_at),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !statuses.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Unread statuses moved ({})</h2>\n    <ul class=\"imp-list\">\n",
            statuses.len()
        ));
        for st in statuses {
            let to = st["to"].as_str().unwrap_or("");
            let title = st["title"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{}</span></li>\n",
                esc_html(title),
                esc_html(to),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    // Left behind
    let mut left_lines: Vec<String> = skipped_policy["lines"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if left_resolved_or_closed > 0 {
        left_lines.push(format!(
            "Resolved or closed threads left on {}: {}",
            source_title, left_resolved_or_closed
        ));
    }
    if !skipped_sleeping.is_empty() {
        left_lines.push(format!(
            "Unattached sleeping threads left on {}: {} (re-run with --include-sleeping to move them too)",
            source_title,
            skipped_sleeping.len()
        ));
    }
    if !left_lines.is_empty() {
        sections.push_str("  <section class=\"imp-sec imp-muted-sec\">\n    <h2>Left behind</h2>\n    <ul class=\"imp-list\">\n");
        for line in &left_lines {
            sections.push_str(&format!("      <li>{}</li>\n", esc_html(line)));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !warnings.is_empty() {
        sections.push_str(
            "  <section class=\"imp-sec\">\n    <h2>Notes</h2>\n    <ul class=\"imp-list\">\n",
        );
        for w in warnings {
            sections.push_str(&format!("      <li>{}</li>\n", esc_html(w)));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    let chips_html: String = chips
        .iter()
        .map(|c| format!("<span class=\"gx-chip\">{}</span>", esc_html(c)))
        .collect();
    let lede = if v2_state_moved.is_some() {
        format!(
            "Moved coordinator settings and open work from {source_title} ({source_ref}, Coordinator {source_version}). Finished work stays in the old chat."
        )
    } else if merged_from_v2.is_some() {
        format!(
            "Merged open work, goal, instructions, memory notes, and standing rules from {source_title} ({source_ref}, Coordinator {source_version}) into the main coordinator (which kept its own goal and Control panel settings)."
        )
    } else {
        format!(
            "Moved open work from {source_title} ({source_ref}, Coordinator {source_version}). See Left behind below for everything that stayed in the old chat."
        )
    };

    format!(
        "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta name=\"ghostex-page\" content=\"v2\">
<meta name=\"generator\" content=\"ghostex-coordinator-import\">
<title>{title}</title>
<style>
  .imp-sec {{ border-top: 1px solid var(--gx-line); padding-top: 14px; margin-top: 16px; }}
  .imp-sec h2 {{ font-size: 15px; margin: 0 0 8px; color: var(--gx-fg); }}
  .imp-list {{ margin: 0; padding-left: 20px; }}
  .imp-list li + li {{ margin-top: 6px; }}
  .imp-meta {{ color: var(--gx-muted); font-size: 12.5px; margin-left: 4px; }}
  .imp-detail {{ color: var(--gx-muted); font-size: 13px; margin-top: 2px; white-space: pre-wrap; }}
  .imp-muted-sec li {{ color: var(--gx-muted); }}
</style>
</head>
<body>
<gx-page>
  <header>
    <span class=\"gx-eyebrow\">Coordinator import</span>
    <h1>{title}</h1>
    <p class=\"gx-lede\">{lede}</p>
    <div class=\"gx-chips\">{chips_html}</div>
  </header>
{sections}</gx-page>
</body>
</html>
",
        title = esc_html(page_title),
        lede = esc_html(&lede),
    )
}
