//! Live page "Ask for changes…": the agent still receives the full `<ghostex-page-change ...>`
//! tag, while every human-facing chat surface (bubble, Quiet View, Inbox preview, queued prompt,
//! Sent History, minimap, delivery notice, and message search/reference text) shows the user's
//! own words plus a quiet page label or chip.

use std::collections::HashMap;
use std::sync::Arc;

use ghostex_gx_chat_core::composer::sent_history;
use ghostex_gx_chat_core::extras::being_built;
use ghostex_gx_chat_core::extras::being_built_reading;
use ghostex_gx_chat_core::extras::minimap;
use ghostex_gx_chat_core::session::appended_notes::{is_system_only, without_notes};
use ghostex_gx_chat_core::state::{ChatContext, ChatRow, ChatState, PendingPageUpdate};
use ghostex_gx_chat_core::transcript::delivery_notice::short_first_line;
use ghostex_gx_chat_core::transcript::line_breaks::AgentLineBreaks;
use ghostex_gx_chat_core::transcript::message_numbers::shown_text;
use ghostex_gx_chat_core::transcript::page_change;
use ghostex_gx_chat_core::transcript::presentation::project_message;
use ghostex_gx_chat_core::transcript::quiet_view::{self, QuietViewSettings};
use ghostex_gx_chat_core::{assemble, TranscriptItem};
use ghostex_gx_protocol::chat::ChatMessage;
use serde_json::{json, Value};

const PAGE_ID: &str = "0123456789abcdef0123456789abcdef";

fn change_envelope(title: &str, note: &str, with_picks: bool) -> String {
    let mut body = serde_json::Map::new();
    body.insert("change".to_string(), json!(note));
    if with_picks {
        body.insert(
            "picked so far".to_string(),
            json!({ "Q1": "Option A", "Q2": "Yes" }),
        );
    }
    let payload = serde_json::to_string_pretty(&Value::Object(body)).unwrap();
    let keep = if with_picks {
        "\nKeep the picks above where the new page asks the same question."
    } else {
        ""
    };
    format!(
        "<ghostex-page-change page=\"{PAGE_ID}\" title=\"{title}\">\n{payload}\nPublish the new version with: ghostex show <file.html> --replaces {PAGE_ID}{keep}\n</ghostex-page-change>"
    )
}

fn chat_msg(id: &str, role: &str, text: &str, ts: i64) -> ChatMessage {
    serde_json::from_value(json!({
        "id": id,
        "role": role,
        "source": "transcript",
        "timestamp": ts,
        "blocks": [{ "type": "text", "text": text }],
    }))
    .unwrap()
}

fn page_msg(ts: i64) -> ChatMessage {
    let block = format!(
        "```visual\n{{\"page\":{{\"url\":\"http://127.0.0.1:58744/visual/{PAGE_ID}\",\"title\":\"Pricing options\"}}}}\n```"
    );
    chat_msg("m-page", "assistant", &block, ts)
}

#[test]
fn chat_bubble_projects_user_words_and_quiet_page_chip_without_raw_tag() {
    let raw = change_envelope(
        "Pricing options",
        "Make option B clearer and add annual pricing",
        true,
    );
    let page = Arc::new(page_msg(1_800_000_000_000));
    let mut user = chat_msg("m-change", "user", &raw, 1_800_000_005_000);
    user.message_number = Some(4);
    user.message_ref = Some("G1abc.M4".to_string());
    let rows: Vec<ChatRow> = vec![Arc::clone(&page), Arc::new(user.clone())];
    let context = ChatContext::default();

    let projected = project_message(
        &user,
        &std::cell::OnceCell::new(),
        &rows,
        "",
        None,
        AgentLineBreaks::Every,
        &context,
        &HashMap::new(),
        &[],
        true,
        false,
        false,
    );

    let text = projected["text"].as_str().unwrap_or_default();
    let copy_text = projected["copyText"].as_str().unwrap_or_default();
    assert!(text.contains("Make option B clearer and add annual pricing"));
    assert!(!text.contains("<ghostex-page-change"));
    assert!(!text.contains("Publish the new version with:"));
    assert_eq!(copy_text, "Make option B clearer and add annual pricing");
    assert!(!projected["referencePill"]
        .as_str()
        .unwrap_or_default()
        .contains("<ghostex-page-change"));

    let chip = &projected["pageChange"];
    assert!(chip.is_object(), "expected pageChange chip metadata");
    assert_eq!(chip["pageId"], PAGE_ID);
    assert_eq!(chip["title"], "Pricing options");
    assert_eq!(chip["label"], "Changes to \u{201c}Pricing options\u{201d}");
    assert_eq!(chip["pickedCount"], 2);
    assert_eq!(
        chip["page"]["url"],
        format!("http://127.0.0.1:58744/visual/{PAGE_ID}")
    );
}

#[test]
fn quiet_view_keeps_page_change_visible_with_clean_text_and_chip() {
    let raw = change_envelope("Pricing options", "Drop tier C", false);
    let mut state = ChatState::default();
    state.transcript_view.quiet_view_settings = Some(QuietViewSettings {
        chats: true,
        coordinators: true,
        expand_last: false,
        calm: false,
    });
    quiet_view::sync(&mut state);
    let msgs = vec![
        Arc::new(page_msg(1_800_000_000_000)),
        Arc::new(chat_msg("m-change", "user", &raw, 1_800_000_005_000)),
        Arc::new(chat_msg(
            "m-reply",
            "assistant",
            "Updated the page.",
            1_800_000_010_000,
        )),
    ];
    state.messages.list = msgs.clone();
    state.messages.composed = msgs;
    let context = ChatContext::default();
    let doc =
        quiet_view::document(&state, &context, &Value::Null, &Value::Null).expect("quiet view doc");
    assert!(doc.on);
    // The user's change request is a real visible row, never collapsed into a stretch or answers line.
    assert!(doc.answers.is_empty());
    let rows = ghostex_gx_chat_core::transcript::rows::rows_shared(&state, &context);
    let user_idx = rows
        .iter()
        .position(|item| match item {
            TranscriptItem::Message { message } => message["id"] == "m-change",
            _ => false,
        })
        .expect("user change row present in transcript");
    for stretch in doc.stretches.iter() {
        assert!(
            !(stretch.start..stretch.end).contains(&user_idx),
            "user pageChange row must stay visible in Quiet View, not folded in {stretch:?}"
        );
    }
    if let Some(TranscriptItem::Message { message }) = rows.iter().nth(user_idx) {
        assert_eq!(message["text"], "Drop tier C");
        assert_eq!(
            message["pageChange"]["label"],
            "Changes to \u{201c}Pricing options\u{201d}"
        );
    } else {
        panic!("expected user message at user_idx");
    };
}

#[test]
fn previews_history_queue_inbox_minimap_and_delivery_notice_never_show_raw_tag() {
    let raw = change_envelope("Pricing options", "Add annual tier", true);
    let user = chat_msg("m-change", "user", &raw, 1_800_000_005_000);
    let context = ChatContext::default();

    // 1. Sent History card
    let card = sent_history::card(&user).expect("sent card");
    let item = sent_history::item(&card, &context);
    assert_eq!(item.preview, "Add annual tier");
    assert_eq!(item.copy_text, "Add annual tier");
    assert_eq!(item.draft, "Add annual tier");
    assert_eq!(item.answered.len(), 1);
    assert_eq!(
        item.answered[0].label,
        "Changes to \u{201c}Pricing options\u{201d}"
    );
    assert_eq!(item.answered[0].id, PAGE_ID);
    assert!(sent_history::matches(
        &card,
        "pricing",
        sent_history::SentFilter::All
    ));
    assert!(sent_history::matches(
        &card,
        "annual",
        sent_history::SentFilter::All
    ));
    assert!(!sent_history::matches(
        &card,
        "ghostex-page-change",
        sent_history::SentFilter::All
    ));

    // 2. Queued prompt preview & expanded detail
    let mut state = ChatState::default();
    *state.session.queue_prompts = Some(vec![json!({
        "id": "q-1",
        "text": raw,
        "state": "queued",
        "createdAt": "2026-12-22T01:00:00Z",
        "updatedAt": "2026-12-22T01:00:00Z",
    })]);
    let queued = assemble(&state, &context).queue.prompts;
    assert_eq!(queued.len(), 1);
    assert!(!queued[0].preview.contains("<ghostex-page-change"));
    assert!(queued[0].preview.contains("Add annual tier"));
    assert!(queued[0].preview.contains("Pricing options"));
    assert_eq!(
        queued[0].detail_title,
        "Changes to \u{201c}Pricing options\u{201d}"
    );
    assert_eq!(queued[0].detail_text, "Add annual tier");

    // 3. Inbox In progress (Updating) row & Read message panel
    state.extras.panels.pending_page_updates.insert(
        PAGE_ID.to_string(),
        PendingPageUpdate {
            id: PAGE_ID.to_string(),
            title: "Pricing options".to_string(),
            note: "Add annual tier".to_string(),
            target_title: "Claude".to_string(),
            target_state: "sent".to_string(),
            computer_name: None,
            requested_at_ms: 1_800_000_005_000,
            from_page: false,
            in_flight: false,
        },
    );
    let dock = being_built::dock_value(&state, &context);
    let first_entry = &dock["panel"]["entries"][0];
    assert_eq!(first_entry["title"], "Updating \u{b7} Pricing options");
    assert_eq!(first_entry["ask"], "Add annual tier");

    let fake_page = json!({
        "id": "bb-1",
        "title": "Pricing options",
        "request": {
            "id": "m-change",
            "timestamp": 1_800_000_005_000i64,
            "blocks": [{ "type": "text", "text": raw }],
        }
    });
    let reading =
        being_built_reading::reading_value(&state, &context, &fake_page, "asked now".into())
            .expect("reading value");
    assert_eq!(reading["message"]["text"], "Add annual tier");
    assert_eq!(
        reading["message"]["pageChange"]["label"],
        "Changes to \u{201c}Pricing options\u{201d}"
    );

    // 4. Minimap hover preview
    let reply = chat_msg("m-reply", "assistant", "Done.", 1_800_000_010_000);
    let minimap_rows =
        minimap::minimap_rows(&[(&user, Some(&reply))], &[("m-change".to_string(), 0)]);
    assert_eq!(minimap_rows.len(), 1);
    assert!(!minimap_rows[0].prompt.contains("ghostex-page-change"));
    assert!(minimap_rows[0].prompt.contains("Add annual tier"));
    assert!(minimap_rows[0].prompt.contains("Pricing options"));

    // 5. Delivery notice single-line preview & message_numbers::shown_text (chat search)
    let notice_line = short_first_line(&raw, 120);
    assert_eq!(
        notice_line,
        "Add annual tier \u{b7} Changes to \u{201c}Pricing options\u{201d}"
    );
    let indexed = shown_text(&user);
    assert_eq!(
        indexed,
        "Add annual tier \u{b7} Changes to \u{201c}Pricing options\u{201d}"
    );
    assert_eq!(page_change::plain_text(&raw), "Add annual tier");

    // 6. Bare `<ghostex-page-withdrawn>` stays hidden
    let withdrawn = format!(
        "<ghostex-page-withdrawn page=\"{PAGE_ID}\" title=\"Old\">\nThe user withdrew this page.\n</ghostex-page-withdrawn>"
    );
    let withdrawn_msg = chat_msg("m-w", "user", &withdrawn, 1_800_000_015_000);
    assert!(is_system_only(&withdrawn_msg));
    assert_eq!(without_notes(&withdrawn), "");
}
