//! Interactive v1 -> v2 Import Live page builder and deterministic answer applicator.
//!
//! When a v1 coordinator is converted to v2, the new v2 coordinator starts completely blank with
//! zero chat handover. Standing instructions are always copied automatically. This page lists:
//! - Standing instructions (already kept automatically)
//! - Suggested to import (pre-checked): coordinator goal, lasting memory notes, unfinished work
//!   items, and open asks
//! - Suggested to skip (unchecked, with a plain one-line reason): v1 workflow/workaround memory
//!   notes handled automatically in v2, finished work items, and old waiting Live pages
//!
//! Works identically on desktop, GPUI web, and phone through the standard Live page viewer and
//! `POST /visual/<id>/answers`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::records::{
    now_iso, read_coordinator, write_coordinator, CoordinatorMemoryNote, CoordinatorRecord,
    SessionKey, COORDINATOR_MEMORY_MAX_NOTES,
};
use super::v2_rollout::{GREETING_TEXT, SILENCED_V1_REMINDER};
use super::work::{handle_work_request, list_work_items, WorkItem};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

pub const IMPORT_PAGE_TITLE: &str = "Import from v1 coordinator";
pub const IMPORT_PAGE_MARK: &str = "coordinatorV2Import";
const MAX_FINISHED_SKIPPED: usize = 15;
const MAX_PAGES_SKIPPED: usize = 10;

/// Patterns in v1 memory notes that describe manual v1 bookkeeping or workarounds that
/// Coordinators v2 handles programmatically.
const V1_WORKAROUND_PATTERNS: &[&str] = &[
    "item add",
    "item done",
    "item page",
    "re-paste",
    "repaste",
    "re-publish",
    "republish",
    "forward page",
    "forward live page",
    "paste visual",
    "```visual",
    "next-tag",
    "ghostex show",
    "resolve thread",
    "manual status",
    "finished since you looked",
    "wake coordinator",
    "coordinator note",
    "status page fallback",
    "ping badge",
    "being built manually",
];

fn is_v1_workaround_memory(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    V1_WORKAROUND_PATTERNS
        .iter()
        .any(|pattern| lower.contains(pattern))
}

fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn clip(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

#[derive(Clone, Debug)]
struct ImportChoice {
    id: String,
    label: String,
    detail: String,
    candidate_json: Value,
}

fn collect_candidates(
    state: &AppState,
    db: &Connection,
    old_key: &SessionKey,
    old_session: &Value,
    old_record: &CoordinatorRecord,
) -> (Vec<ImportChoice>, Vec<ImportChoice>) {
    let mut suggested: Vec<ImportChoice> = Vec::new();
    let mut skipped: Vec<ImportChoice> = Vec::new();

    // 1. Coordinator goal (suggested when present).
    let goal = old_record.goal.trim();
    if !goal.is_empty() {
        suggested.push(ImportChoice {
            id: "goal".to_string(),
            label: "Coordinator goal".to_string(),
            detail: clip(goal, 220),
            candidate_json: json!({
                "id": "goal",
                "kind": "goal",
                "text": goal,
                "suggested": true,
            }),
        });
    }

    // 2. Memory notes: lasting notes suggested; v1 workaround/bookkeeping notes suggested to skip.
    for (idx, note) in old_record.memory.iter().enumerate() {
        let text = note.text.trim();
        if text.is_empty() {
            continue;
        }
        let id = format!("mem:{idx}");
        let headline = clip(text.lines().next().unwrap_or(text), 90);
        if is_v1_workaround_memory(text) {
            skipped.push(ImportChoice {
                id: id.clone(),
                label: format!("Memory: {headline}"),
                detail: "Suggested skip: handled automatically in v2.".to_string(),
                candidate_json: json!({
                    "id": id,
                    "kind": "memory",
                    "text": text,
                    "suggested": false,
                    "reason": "Handled automatically in v2.",
                }),
            });
        } else {
            suggested.push(ImportChoice {
                id: id.clone(),
                label: format!("Memory: {headline}"),
                detail: clip(text, 220),
                candidate_json: json!({
                    "id": id,
                    "kind": "memory",
                    "text": text,
                    "suggested": true,
                }),
            });
        }
    }

    // 3. Work items: open/unfinished suggested; finished suggested to skip.
    let items: Vec<WorkItem> = list_work_items(db, old_key).unwrap_or_default();
    let mut finished_items: Vec<&WorkItem> = Vec::new();
    for item in &items {
        if item.dropped_at.is_some() || item.for_thread {
            continue;
        }
        let title = item.title.trim();
        if title.is_empty() {
            continue;
        }
        if item.finished_at.is_some() {
            finished_items.push(item);
            continue;
        }
        let id = format!("item:{}", item.number);
        let status = if item.status.trim().is_empty() {
            "later"
        } else {
            item.status.trim()
        };
        let now_text = item.now.trim();
        let detail = if now_text.is_empty() {
            format!("Unfinished item from v1 ({status}). Carry on with it in v2.")
        } else {
            format!("{} (v1 status: {status}).", clip(now_text, 180))
        };
        suggested.push(ImportChoice {
            id: id.clone(),
            label: format!("Open item: {}", clip(title, 90)),
            detail,
            candidate_json: json!({
                "id": id,
                "kind": "workItem",
                "title": title,
                "now": now_text,
                "status": if matches!(status, "later" | "waiting" | "blocked" | "needs") { status } else { "later" },
                "link": item.link.trim(),
                "suggested": true,
            }),
        });
    }
    finished_items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    for item in finished_items.into_iter().take(MAX_FINISHED_SKIPPED) {
        let title = item.title.trim();
        let id = format!("item:{}", item.number);
        skipped.push(ImportChoice {
            id: id.clone(),
            label: format!("Finished item: {}", clip(title, 90)),
            detail: "Suggested skip: already finished; still viewable on your v1 backup."
                .to_string(),
            candidate_json: json!({
                "id": id,
                "kind": "workItem",
                "title": title,
                "now": item.now.trim(),
                "status": "later",
                "link": item.link.trim(),
                "suggested": false,
                "reason": "Already finished; still viewable on your v1 backup.",
            }),
        });
    }

    // 4. Open asks (Needs you to-dos on v1) -> suggested so user can carry on in v2.
    let needs_you = crate::session_needs_you::NeedsYouRecord::of(old_session);
    for ask in &needs_you.open {
        let title = ask.title.trim();
        if title.is_empty() {
            continue;
        }
        let tag = ask.tag.trim();
        let id = format!("ask:{}", if tag.is_empty() { title } else { tag });
        let detail = if ask.detail.trim().is_empty() {
            "Open ask left on your v1 backup. Select to carry it into v2.".to_string()
        } else {
            clip(&ask.detail, 200)
        };
        suggested.push(ImportChoice {
            id: id.clone(),
            label: format!("Open ask: {}", clip(title, 90)),
            detail,
            candidate_json: json!({
                "id": id,
                "kind": "ask",
                "title": title,
                "detail": ask.detail.trim(),
                "suggested": true,
            }),
        });
    }

    // 5. Waiting unanswered Live pages on old v1 -> suggested to skip.
    let page_ids =
        crate::session_chat_open_questions::read_published_page_ids(db, &old_key.0, &old_key.1);
    let mut seen_pages = 0usize;
    for page_id in page_ids.into_iter().rev() {
        if seen_pages >= MAX_PAGES_SKIPPED {
            break;
        }
        let Some(summary) = crate::visual_pages::published_page_summary(
            &state.paths.root_dir,
            &page_id,
            &old_key.0,
            &old_key.1,
        ) else {
            continue;
        };
        if summary.answered || summary.retired {
            continue;
        }
        let id = format!("page:{page_id}");
        skipped.push(ImportChoice {
            id: id.clone(),
            label: format!("Waiting Live page: {}", clip(&summary.title, 85)),
            detail: "Suggested skip: still viewable on your v1 backup.".to_string(),
            candidate_json: json!({
                "id": id,
                "kind": "pageRef",
                "pageId": page_id,
                "title": summary.title,
                "suggested": false,
                "reason": "Still viewable on your v1 backup.",
            }),
        });
        seen_pages += 1;
    }

    (suggested, skipped)
}

fn render_import_html(
    old_title: &str,
    instructions: &str,
    suggested: &[ImportChoice],
    skipped: &[ImportChoice],
) -> String {
    let instructions_block = if instructions.trim().is_empty() {
        "<p class=\"imp-muted\">No standing instructions were saved on your v1 coordinator.</p>"
            .to_string()
    } else {
        format!(
            "<pre class=\"imp-pre\">{}</pre>",
            html_escape(&clip(instructions, 2_000))
        )
    };

    let mut questions_html = String::new();
    let mut tag_num = 1u32;

    if !suggested.is_empty() {
        questions_html.push_str(&format!(
            "<gx-question tag=\"Q{tag_num}\" name=\"import_suggested\" multiple title=\"Suggested to import\">\n\
             <p>Pre-checked items worth carrying forward into your blank v2 coordinator. Uncheck anything you want to leave behind.</p>\n"
        ));
        for choice in suggested {
            questions_html.push_str(&format!(
                "<gx-choice value=\"{}\" picked>{}<small>{}</small></gx-choice>\n",
                html_escape(&choice.id),
                html_escape(&choice.label),
                html_escape(&choice.detail),
            ));
        }
        questions_html.push_str("</gx-question>\n");
        tag_num += 1;
    }

    if !skipped.is_empty() {
        questions_html.push_str(&format!(
            "<gx-question tag=\"Q{tag_num}\" name=\"import_skipped\" multiple preselect=\"false\" title=\"Suggested to skip\">\n\
             <p>Unchecked by default so old v1 workarounds and finished work do not clutter your new v2 coordinator. Check any item only if you truly want it.</p>\n"
        ));
        for choice in skipped {
            questions_html.push_str(&format!(
                "<gx-choice value=\"{}\">{}<small>{}</small></gx-choice>\n",
                html_escape(&choice.id),
                html_escape(&choice.label),
                html_escape(&choice.detail),
            ));
        }
        questions_html.push_str("</gx-question>\n");
    }

    if suggested.is_empty() && skipped.is_empty() {
        questions_html.push_str(
            "<gx-question tag=\"Q1\" name=\"confirm_blank\" title=\"Nothing extra found on your v1 coordinator\">\n\
             <p>Your v1 coordinator had no extra goal, memory notes, or work items to pick from.</p>\n\
             <gx-choice value=\"start-blank\" picked>Start blank in v2<small>Any standing instructions are already kept automatically.</small></gx-choice>\n\
             </gx-question>\n",
        );
    }

    let safe_old = html_escape(old_title);
    let safe_greeting = html_escape(GREETING_TEXT);
    let safe_reminder = html_escape(SILENCED_V1_REMINDER);

    format!(
        r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="ghostex-page" content="v2">
  <title>{IMPORT_PAGE_TITLE}</title>
  <style>
    .imp-card {{
      padding: 14px 16px;
      border-radius: 12px;
      border: 1px solid var(--gx-line);
      background: var(--gx-surface);
      margin-bottom: 16px;
    }}
    .imp-head {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 6px 10px;
      margin-bottom: 8px;
    }}
    .imp-head strong {{
      font-size: 14px;
      font-weight: 600;
      color: var(--gx-fg);
    }}
    .imp-pill {{
      font-size: 11.5px;
      font-weight: 500;
      color: var(--gx-muted);
      border: 1px solid var(--gx-line-strong, var(--gx-line));
      border-radius: 999px;
      padding: 2px 9px;
      white-space: nowrap;
      flex: none;
    }}
    .imp-muted {{
      margin: 0;
      font-size: 13px;
      line-height: 1.5;
      color: var(--gx-muted);
    }}
    .imp-pre {{
      margin: 0;
      white-space: pre-wrap;
      word-break: break-word;
      font-family: inherit;
      font-size: 13px;
      line-height: 1.5;
      color: var(--gx-fg);
      background: var(--gx-bg);
      border: 1px solid var(--gx-line);
      border-radius: 8px;
      padding: 10px 12px;
    }}
    .imp-notice {{
      margin-top: 18px;
      padding: 12px 14px;
      border-radius: 10px;
      border: 1px solid var(--gx-line);
      background: var(--gx-bg);
      font-size: 13px;
      line-height: 1.5;
      color: var(--gx-muted);
    }}
  </style>
</head>
<body>
  <gx-page>
    <header style="margin-bottom:18px;">
      <h1 style="margin:0 0 6px 0;">{safe_greeting}</h1>
      <p class="imp-muted">Upgrading from {safe_old}. Your new v2 coordinator starts completely blank with no chat handover.</p>
    </header>
    <div class="imp-card">
      <div class="imp-head">
        <strong>Standing instructions</strong>
        <span class="imp-pill">Kept automatically</span>
      </div>
      {instructions_block}
    </div>

    <gx-questions submit="Import selected">
      {questions_html}
    </gx-questions>

    <div class="imp-notice">
      <p style="margin:0 0 6px 0;">Old chat history and thread transcripts are never imported, so old v1 habits stay out of your new coordinator.</p>
      <p style="margin:0;">{safe_reminder}</p>
    </div>
  </gx-page>
</body>
</html>
"##
    )
}

/// Builds and publishes the v1 -> v2 Import Live page directly onto the new v2 coordinator.
pub(crate) fn publish_import_page(
    state: &Arc<AppState>,
    db: &Connection,
    old_key: &SessionKey,
    old_title: &str,
    old_session: &Value,
    old_record: &CoordinatorRecord,
    new_key: &SessionKey,
    new_global_ref: &str,
) -> Result<(String, usize, usize), DomainStateError> {
    let (suggested, skipped) = collect_candidates(state, db, old_key, old_session, old_record);
    let raw_html = render_import_html(old_title, &old_record.instructions, &suggested, &skipped);
    let prepared =
        crate::visual_pages::prepare_page(&raw_html, Path::new(".")).map_err(|error| {
            DomainStateError {
                code: "internalError",
                message: format!("Could not prepare import Live page: {error}"),
            }
        })?;
    let mut candidates: Vec<Value> = Vec::with_capacity(suggested.len() + skipped.len());
    for item in &suggested {
        candidates.push(item.candidate_json.clone());
    }
    for item in &skipped {
        candidates.push(item.candidate_json.clone());
    }
    let meta = json!({
        "version": 1,
        "fromProjectId": old_key.0,
        "fromSessionId": old_key.1,
        "fromTitle": old_title,
        "toProjectId": new_key.0,
        "toSessionId": new_key.1,
        "suggestedCount": suggested.len(),
        "skippedCount": skipped.len(),
        "candidates": candidates,
    });
    let id = crate::visual_pages::publish_system_page(
        state,
        IMPORT_PAGE_TITLE,
        &prepared.html,
        Some(new_global_ref),
        &[(IMPORT_PAGE_MARK, meta)],
    )
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not store import Live page: {error}"),
    })?;
    crate::session_chat_open_questions::note_published_page(state, db, new_key, &id);
    Ok((id, suggested.len(), skipped.len()))
}

fn extract_selected_ids(answers: &Value) -> HashSet<String> {
    let mut selected = HashSet::new();
    let Some(map) = answers.as_object() else {
        return selected;
    };
    for key in ["import_suggested", "import_skipped"] {
        let Some(value) = map.get(key) else {
            continue;
        };
        collect_string_picks(value, &mut selected);
    }
    selected
}

fn collect_string_picks(value: &Value, out: &mut HashSet<String>) {
    match value {
        Value::String(s) => {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                out.insert(trimmed.to_string());
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_string_picks(item, out);
            }
        }
        Value::Object(map) => {
            for field in ["values", "picks", "value", "selected"] {
                if let Some(inner) = map.get(field) {
                    collect_string_picks(inner, out);
                }
            }
        }
        _ => {}
    }
}

/// Applies the user's submitted choices from a v1 -> v2 Import Live page directly onto the new v2
/// coordinator record, idempotently. Returns a concise summary string when this page was an import
/// page so the delivered answers message informs the coordinator of what was already applied.
pub(crate) fn apply_import_answers(
    state: &Arc<AppState>,
    page_id: &str,
    record: &Value,
    answers: &Value,
) -> Option<String> {
    let meta = record.get(IMPORT_PAGE_MARK)?.as_object()?;
    let to_pid = meta.get("toProjectId")?.as_str()?.trim().to_string();
    let to_sid = meta.get("toSessionId")?.as_str()?.trim().to_string();
    if to_pid.is_empty() || to_sid.is_empty() {
        return None;
    }
    let to_key = (to_pid.clone(), to_sid.clone());
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());

    let first_time =
        super::v2_rollout::mark_import_completed(&db, &to_key, page_id).unwrap_or(false);
    if !first_time {
        return Some(
            "Import was already applied earlier; no duplicate items were added.".to_string(),
        );
    }

    let selected = extract_selected_ids(answers);
    let candidates = meta
        .get("candidates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut coord = read_coordinator(&db, &to_pid, &to_sid).ok().flatten()?;
    let mut coord_dirty = false;
    let mut imported_goal = false;
    let mut imported_memory = 0usize;
    let mut imported_items = 0usize;
    let mut imported_asks = 0usize;
    let mut imported_page_refs = 0usize;
    let existing_memory: HashSet<String> = coord.memory.iter().map(|m| m.text.clone()).collect();
    let mut added_memory: HashSet<String> = HashSet::new();
    let now = now_iso();

    for candidate in &candidates {
        let id = candidate
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !selected.contains(id) {
            continue;
        }
        let kind = candidate
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "goal" => {
                let text = candidate
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if !text.is_empty() {
                    coord.goal = text.to_string();
                    coord_dirty = true;
                    imported_goal = true;
                }
            }
            "memory" => {
                let text = candidate
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if !text.is_empty()
                    && !existing_memory.contains(text)
                    && added_memory.insert(text.to_string())
                    && coord.memory.len() < COORDINATOR_MEMORY_MAX_NOTES
                {
                    coord.memory.push(CoordinatorMemoryNote {
                        text: text.to_string(),
                        created_at: now.clone(),
                    });
                    coord_dirty = true;
                    imported_memory += 1;
                }
            }
            "workItem" => {
                let title = candidate
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if title.is_empty() {
                    continue;
                }
                let status = candidate
                    .get("status")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("later");
                let now_line = candidate
                    .get("now")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let link = candidate
                    .get("link")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let mut params = Map::new();
                params.insert("op".to_string(), json!("add"));
                params.insert("title".to_string(), json!(title));
                params.insert("status".to_string(), json!(status));
                if !now_line.is_empty() {
                    params.insert("now".to_string(), json!(now_line));
                }
                if !link.is_empty() {
                    params.insert("link".to_string(), json!(link));
                }
                let ask_floor = crate::session_needs_you::highest_tag(&db, &to_key);
                let empty_tags: HashMap<String, bool> = HashMap::new();
                if handle_work_request(&db, &to_key, &[], &params, ask_floor, &empty_tags).is_ok() {
                    imported_items += 1;
                }
            }
            "ask" => {
                let title = candidate
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if title.is_empty() {
                    continue;
                }
                let detail = candidate
                    .get("detail")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                // The older coordinator's open ask, filed again here: only a reminder of it.
                if crate::session_needs_you::add_ghostex_reminder(
                    state,
                    &db,
                    &repository,
                    &to_pid,
                    &to_sid,
                    title,
                    detail,
                )
                .is_ok()
                {
                    imported_asks += 1;
                }
            }
            "pageRef" => {
                let ref_id = candidate
                    .get("pageId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let title = candidate
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("Live page");
                if !ref_id.is_empty() && coord.memory.len() < COORDINATOR_MEMORY_MAX_NOTES {
                    let note_text = format!(
                        "Imported reference from v1 backup: \"{title}\" (/visual/{ref_id})"
                    );
                    if !existing_memory.contains(&note_text)
                        && added_memory.insert(note_text.clone())
                    {
                        coord.memory.push(CoordinatorMemoryNote {
                            text: note_text,
                            created_at: now.clone(),
                        });
                        coord_dirty = true;
                        imported_page_refs += 1;
                    }
                }
            }
            _ => {}
        }
    }

    if coord_dirty {
        let _ = write_coordinator(&db, &coord);
    }

    for (pid, sid) in super::panel::refresh_coordinator_panels(&db, &repository) {
        crate::server::republish_session_chat(state, &pid, &sid);
    }
    crate::session_chat_open_questions::refresh(state, &to_pid, &to_sid, None);

    let mut parts: Vec<String> = Vec::new();
    if imported_goal {
        parts.push("goal".to_string());
    }
    if imported_memory > 0 {
        parts.push(format!(
            "{imported_memory} memory {}",
            if imported_memory == 1 {
                "note"
            } else {
                "notes"
            }
        ));
    }
    if imported_items > 0 {
        parts.push(format!(
            "{imported_items} work {}",
            if imported_items == 1 { "item" } else { "items" }
        ));
    }
    if imported_asks > 0 {
        parts.push(format!(
            "{imported_asks} open {}",
            if imported_asks == 1 { "ask" } else { "asks" }
        ));
    }
    if imported_page_refs > 0 {
        parts.push(format!(
            "{imported_page_refs} page {}",
            if imported_page_refs == 1 {
                "reference"
            } else {
                "references"
            }
        ));
    }
    if parts.is_empty() {
        Some("Ghostex applied the import checklist: started blank (standing instructions kept; no extra items selected).".to_string())
    } else {
        Some(format!(
            "Ghostex already imported the selected items into this v2 coordinator: {}. Do not re-add them.",
            parts.join(", ")
        ))
    }
}
