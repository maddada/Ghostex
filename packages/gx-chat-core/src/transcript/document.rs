//! Family b's part of the document: the transcript modes, the per-turn deferred work, the rewind
//! sheet and the saved-prompt marks.
//!
//! The producers were `publish` in `packages/shared/session-chat-controller/native-host.ts` (the
//! eight keys below) and `NativeChatMessageActions.projection` in `native-message-actions.ts` (the
//! rewind sheet).

use ghostex_gx_protocol::Tri;
use serde_json::{json, Value};

use crate::document::Document;
use crate::state::{ChatContext, ChatState, RewindRequest};
use crate::transcript::presentation::session_supports_rewind;
use crate::transcript::{presentation, rows};

const PREVIEW_LINE_LIMIT: usize = 3;

/// The first few lines of the prompt, so the quote stays a glance and not a re-read.
fn prompt_preview(prompt: &str) -> String {
    let trimmed = crate::transcript::jsstr::js_trim_end(prompt);
    let lines = crate::transcript::jsstr::split_newlines(trimmed);
    let head = lines
        .iter()
        .take(PREVIEW_LINE_LIMIT)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > PREVIEW_LINE_LIMIT {
        format!("{head}\n\u{2026}")
    } else {
        head
    }
}

/*
CDXC:SessionChat 2026-09-18 SEE-ALSO:
The transcript's per-message actions for GPUI chat: Rewind (the confirmation in front of
`/api/rewindSessionChat`, ported from React's session-chat-rewind-dialog.tsx) and Save prompt
(ported from React's session-chat-save-prompt-button.tsx). The wording, the refusal handling, and
the "put the prompt back in the composer" rule came from those two files; only the rendering
differs.
*/
/// CDXC:SessionChat 2026-11-24 DECISION:
/// User, of the rewind sheet's "Rewind the conversation to this point and put this message back in the composer for editing. Files stay as they are.": "please remove this text". Native Claude Code and Codex chats, Terminal Codex and OpenCode send no description, and the desktop (`native_chat/rewind.rs`) and phone (`RewindDialog.tsx`) sheets draw no line, and no gap, for an empty one.
fn rewind_projection(request: &RewindRequest) -> Value {
    json!({
        "messageId": request.message_id,
        "preview": prompt_preview(&request.prompt),
        "description": if request.native || matches!(request.agent.as_str(), "opencode" | "codex") {
            ""
        } else {
            "We only rewind using \"Restore conversation\" in the Chat View currently. Switch to Terminal View and use /rewind to resume using another option."
        },
        "busy": request.busy,
        "completed": request.completed,
        "synchronizationPending": request.synchronization_pending,
        "error": request.error,
        "submitLabel": if request.synchronization_pending {
            if request.busy { "Synchronizing" } else { "Retry synchronization" }
        } else if request.busy {
            "Rewinding"
        } else {
            "Rewind"
        },
        "cancelLabel": if request.completed || request.synchronization_pending { "Close" } else { "Cancel" },
    })
}

/// Cached `withdrawn_pages` (before retired-page overlay) and `answers_below` for the projected
/// transcript rows, reused while `transcript_view.items` is the exact same `Arc` allocation and
/// `transcript_view.askers` keeps the same `Stamped` stamp.
#[derive(Clone, Debug)]
pub struct KeptTranscript {
    items: std::sync::Arc<crate::transcript::items::TranscriptItems>,
    askers_stamp: u64,
    withdrawn_pages:
        std::collections::BTreeMap<String, crate::transcript::open_questions::WithdrawnPage>,
    answers_below: Vec<String>,
}

/// Writes family b's keys into `into`.
pub fn document(state: &ChatState, context: &ChatContext, into: &mut Document) {
    document_with(state, context, into, &mut None);
}

/// [`document`], reusing `kept` for `withdrawn_pages` and `answers_below` while the projected
/// items and askers hold.
pub fn document_with(
    state: &ChatState,
    context: &ChatContext,
    into: &mut Document,
    kept: &mut Option<KeptTranscript>,
) {
    let view = &state.transcript_view;
    into.summary_mode = crate::transcript::view_level::is_summary(view);
    into.view_level = crate::transcript::view_level::view_level(view).to_string();
    into.collapse_page_cards = crate::transcript::view_level::collapse_page_cards(view);
    into.verbose_override = view.verbose_override;
    into.simple_override = view.simple_override;
    // The projection's askers are only read for the withdrawn pages, so the held ones are not
    // copied for it.
    (
        into.final_ids,
        into.answered_pages,
        into.withdrawn_pages,
        into.answers_below,
    ) = if view.items.is_empty() {
        *kept = None;
        let projection = presentation::build(state, context);
        (
            projection.final_ids,
            projection.answered_pages,
            crate::transcript::open_questions::withdrawn_pages(&projection.askers),
            crate::transcript::page_answers::answers_below(
                projection.items.iter(),
                &projection.askers,
            ),
        )
    } else {
        let askers_stamp = view.askers.stamp();
        let (withdrawn_pages, answers_below) = match kept.as_ref().filter(|entry| {
            std::sync::Arc::ptr_eq(&entry.items, &view.items) && entry.askers_stamp == askers_stamp
        }) {
            Some(entry) => (entry.withdrawn_pages.clone(), entry.answers_below.clone()),
            None => {
                let withdrawn_pages =
                    crate::transcript::open_questions::withdrawn_pages(&view.askers);
                let answers_below =
                    crate::transcript::page_answers::answers_below(view.items.iter(), &view.askers);
                *kept = Some(KeptTranscript {
                    items: std::sync::Arc::clone(&view.items),
                    askers_stamp,
                    withdrawn_pages: withdrawn_pages.clone(),
                    answers_below: answers_below.clone(),
                });
                (withdrawn_pages, answers_below)
            }
        };
        (
            view.final_ids.clone(),
            view.answered_pages.clone(),
            withdrawn_pages,
            answers_below,
        )
    };
    into.page_answered_at = crate::transcript::page_answers::answered_times(
        &into.answered_pages,
        state.session.resource_index.view(),
        context,
    );
    into.page_answer = crate::extras::page_menu::answers_of(state, &into.answered_pages);
    into.page_sent_at =
        crate::transcript::page_answers::sent_times(state.session.resource_index.view(), context);
    // Separate Replaced (with its newer version link), Withdrawn (user or agent retired without a
    // replacement), and Updating (active "Ask for changes…") on chat page cards.
    let index_view = state.session.resource_index.view();
    let records = index_view.records();
    let retired_set: std::collections::HashSet<String> = state
        .session
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    // Pre-index the newest unretired page per source in one O(N) pass so retired-page lookups
    // stay O(1) instead of rescanning all resource records per retired page.
    let mut newest_by_source: std::collections::HashMap<&str, (usize, Option<usize>)> =
        std::collections::HashMap::new();
    for (idx, e) in records.iter().enumerate() {
        if e.kind != "page" || retired_set.contains(&e.id.to_ascii_lowercase()) {
            continue;
        }
        let Some(source) = e.source.as_deref().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let at = e.at_ms.unwrap_or(0);
        newest_by_source
            .entry(source)
            .and_modify(|(best, second)| {
                let best_at = records[*best].at_ms.unwrap_or(0);
                let same_as_best = e.id.eq_ignore_ascii_case(&records[*best].id);
                if at >= best_at {
                    if !same_as_best {
                        *second = Some(*best);
                    }
                    *best = idx;
                } else if !same_as_best
                    && second.is_none_or(|s| at >= records[s].at_ms.unwrap_or(0))
                {
                    *second = Some(idx);
                }
            })
            .or_insert((idx, None));
    }
    let find_replacement_ref = |page_id: &str| -> Option<Value> {
        if let Some(rep) = index_view.replaced_by_page(page_id) {
            let url = rep
                .url
                .clone()
                .or_else(|| crate::questions::open_questions::page_url(state, &rep.id))
                .or_else(|| {
                    index_view
                        .page_by_id_ignore_ascii_case(&rep.id)
                        .and_then(|e| e.url.clone())
                });
            let mut out = serde_json::json!({ "id": rep.id, "title": rep.title });
            if let Some(url) = url {
                out["url"] = serde_json::json!(url);
            }
            return Some(out);
        }
        // Fallback: same-source newer unretired page in resource_index.
        let source = index_view
            .page_by_id_ignore_ascii_case(page_id)
            .and_then(|e| e.source.as_deref())
            .filter(|s| !s.trim().is_empty())?;
        let &(best, second) = newest_by_source.get(source)?;
        let newest = if !records[best].id.eq_ignore_ascii_case(page_id) {
            &records[best]
        } else {
            let s = second?;
            if records[s].id.eq_ignore_ascii_case(page_id) {
                return None;
            }
            &records[s]
        };
        let url = crate::questions::open_questions::page_url(state, &newest.id)
            .or_else(|| newest.url.clone());
        let mut out = serde_json::json!({ "id": newest.id, "title": newest.title });
        if let Some(url) = url {
            out["url"] = serde_json::json!(url);
        }
        Some(out)
    };
    // Attach `replacedBy` onto any same-file replaced entry already derived from askers.
    let existing_replaced_ids: Vec<String> = into
        .withdrawn_pages
        .iter()
        .filter(|(_, entry)| entry.replaced && entry.replaced_by.is_none())
        .map(|(id, _)| id.clone())
        .collect();
    for id in existing_replaced_ids {
        if let Some(rep) = find_replacement_ref(&id) {
            if let Some(entry) = into.withdrawn_pages.get_mut(&id) {
                entry.replaced_by = Some(rep);
            }
        }
    }
    for id in &state.session.retired_page_ids {
        let entry = into.withdrawn_pages.entry(id.clone()).or_default();
        if index_view.is_withdrawn_by_user(id) {
            entry.withdrawn_by_user = true;
            entry.replaced = false;
        } else if let Some(rep) = find_replacement_ref(id) {
            entry.replaced = true;
            entry.replaced_by = Some(rep);
        } else if !entry.replaced {
            entry.retired = true;
        }
    }
    for (lower, pending) in &state.extras.panels.pending_page_withdrawals {
        let key = into
            .withdrawn_pages
            .keys()
            .find(|k| k.eq_ignore_ascii_case(lower))
            .cloned()
            .unwrap_or_else(|| pending.id.clone());
        let entry = into.withdrawn_pages.entry(key).or_default();
        entry.withdrawn_by_user = true;
        entry.replaced = false;
        entry.updating = false;
    }
    for &idx in index_view.updating_page_indices() {
        let rec = &records[idx];
        if state
            .extras
            .panels
            .pending_page_withdrawals
            .contains_key(&rec.id.to_ascii_lowercase())
        {
            continue;
        }
        if let Some(upd) = &rec.updating {
            let entry = into.withdrawn_pages.entry(rec.id.clone()).or_default();
            if !entry.replaced && !entry.withdrawn_by_user && !entry.retired {
                entry.updating = true;
                entry.updating_target = if upd.target_state == "waiting_computer" {
                    upd.computer_name.clone().or_else(|| {
                        (!upd.target_title.is_empty()).then(|| upd.target_title.clone())
                    })
                } else {
                    (!upd.target_title.is_empty()).then(|| upd.target_title.clone())
                };
            }
        }
    }
    for (lower, pending) in &state.extras.panels.pending_page_updates {
        if state
            .extras
            .panels
            .pending_page_withdrawals
            .contains_key(lower)
        {
            continue;
        }
        let entry = into.withdrawn_pages.entry(pending.id.clone()).or_default();
        if !entry.replaced && !entry.withdrawn_by_user && !entry.retired {
            entry.updating = true;
            entry.updating_target =
                (!pending.target_title.is_empty()).then(|| pending.target_title.clone());
        }
    }
    into.deferred_work = crate::document::Shared(std::sync::Arc::clone(&view.deferred_work));
    into.workflow_cards = crate::transcript::workflow_card::workflow_cards(state, context).0;
    into.gbot_card_states = crate::transcript::gbot_cards::card_states(state);
    into.api_error_card = crate::transcript::api_errors::api_error_card(state, context);
    /*
    The user rail's own actions. `rewindAvailable` is React's `rewindToMessage` gate (a host that can
    reach `/api/rewindSessionChat` and an agent whose rewind Ghostex drives); `rewindEnabled` is its
    live `canRewind` gate, the same condition that lets the composer send, because the daemon types
    the rewind into that same pane.
    */
    into.rewind_available = session_supports_rewind(
        state.session.agent.as_deref(),
        state.session.session_agent_id.as_deref(),
        state.session.is_native(),
    );
    into.fork_from_message_available =
        crate::transcript::presentation::agent_supports_fork_from_message(
            state.session.agent.as_deref(),
        );
    // `rewindEnabled: sendBlockedReason(state) === null`. That is family d's rule, and
    // `document::assemble` runs family b first, so it is read off the state family d's settle
    // cached it on rather than out of a half-built document.
    into.rewind_enabled = state.composer.send_blocked_reason.is_none();
    into.rewind = match &view.rewind {
        Some(request) => Tri::Value(rewind_projection(request)),
        None => Tri::Null,
    };
    into.saved_prompts = view
        .saved_prompts
        .iter()
        .map(|(id, status)| (id.clone(), Value::String(status.clone())))
        .collect();
    into.marked_heading_strength = state.core.marked_heading_strength;
    into.chat_text_strength = state.core.chat_text_strength;
    into.chat_look = state.transcript_view.effective_chat_look().published();
    into.reply_sender = crate::transcript::chat_look::reply_sender(state);
    let _ = rows::rows;
}
