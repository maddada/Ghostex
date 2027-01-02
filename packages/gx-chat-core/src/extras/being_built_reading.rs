//! "Read message" on a Being built row: the user's whole message the page was asked in, shown in
//! the Inbox's floating panel (the desktop's dock_ask_modal.rs, a sheet on the phone) with Mention,
//! Jump to message and the ⋯ of a History card.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User, of Read message drawing a bubble squeezed into the right half of the Work panel: they picked a floating panel over the chat (Q800 A), with "why would we do reply for a user's own message? I think we should say "Mention" and then open the floating reply button that we already have also we should be able to copy the reference of this message same stuff that we have in the history pill already ... in the more options menu of that bring it here also should have button to jump to the message", then (Q802) "make the buttons bottom right aligned make this chat message pop up very similar to other floating popups we have in the inbox". So the message opens in the Inbox's own floating panel, Mention opens the Reply box pings use with the message's reference put before the words, Jump to message scrolls the chat to it and flashes it, and the ⋯ holds a History card's rows (built from the same `SentItem`). Its pictures sit on lines of their own, so they draw as the chat's picture strip at a size that reads, each where it was written.
//! SEE-ALSO: apps/desktop/src/app/native_chat/being_built_panel.rs (the panel), apps/desktop/src/app/native_chat/sent_history.rs (the ⋯ rows), apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx (the phone's sheet).

use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState};
use crate::transcript::native_markdown::{NATIVE_IMAGE_OPEN, NATIVE_MARK};

/// How much of a message without a number Mention quotes.
const QUOTE_CHARS: usize = 400;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The message page `page` was asked in: the one in the loaded chat when it is there (it carries
/// its message number, which Copy reference and Mention name), else gxserver's copy of it.
fn request_message(state: &ChatState, page: &Value) -> Option<ChatMessage> {
    let request = &page["request"];
    let blocks = request["blocks"].as_array()?;
    if blocks.is_empty() {
        return None;
    }
    let id = text(request, "id");
    if !id.is_empty() {
        if let Some(found) =
            crate::state::messages_of(&state.messages.list).find(|message| message.id == id)
        {
            return Some(found.clone());
        }
    }
    let id = if id.is_empty() {
        format!("being-built:{}", text(page, "id"))
    } else {
        id.to_string()
    };
    serde_json::from_value(json!({
        "id": id,
        "role": "user",
        "blocks": request["blocks"],
        "timestamp": request["timestamp"],
        "source": "transcript",
    }))
    .ok()
}

/// `marked` (a projected message's text) with every picture on a line of its own, apart from the
/// words around it, and `images` (the pictures its words do not name) first, so the renderers draw
/// them as the picture strip (their `strips` Markdown) instead of 48pt thumbnails inside sentences.
/// Lines inside a fenced code block stay as they are.
pub fn pictures_on_their_own_lines(images: &[Value], marked: &str) -> String {
    let marker = |image: &Value| format!("{NATIVE_IMAGE_OPEN}{image}{NATIVE_MARK}");
    let mut out = String::new();
    if !images.is_empty() {
        out.push_str(&images.iter().map(marker).collect::<Vec<_>>().join(" "));
        out.push_str("\n\n");
    }
    let mut fenced = false;
    for line in marked.split('\n') {
        let lead = line.trim_start();
        if lead.starts_with("```") || lead.starts_with("~~~") {
            fenced = !fenced;
        }
        if fenced || !line.contains(NATIVE_IMAGE_OPEN) {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let mut parts: Vec<String> = Vec::new();
        let mut pictures: Vec<&str> = Vec::new();
        let mut rest = line;
        while let Some(start) = rest.find(NATIVE_IMAGE_OPEN) {
            let after = &rest[start + NATIVE_IMAGE_OPEN.len()..];
            let Some(end) = after.find(NATIVE_MARK) else {
                break;
            };
            let words = rest[..start].trim().trim_end_matches('\\').trim();
            if !words.is_empty() {
                if !pictures.is_empty() {
                    parts.push(pictures.join(" "));
                    pictures.clear();
                }
                parts.push(words.to_string());
            }
            let stop = start + NATIVE_IMAGE_OPEN.len() + end + NATIVE_MARK.len_utf8();
            pictures.push(&rest[start..stop]);
            rest = &rest[stop..];
        }
        if !pictures.is_empty() {
            parts.push(pictures.join(" "));
        }
        let words = rest.trim().trim_end_matches('\\').trim();
        if !words.is_empty() {
            parts.push(words.to_string());
        }
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str(&parts.join("\n\n"));
        out.push_str("\n\n");
    }
    out.trim_end().to_string()
}

/// What Mention puts before the reader's words: the message's pill (as Reference in chat writes
/// it), or a quote of its words when it has no number yet.
fn mention_prefix(state: &ChatState, message: &ChatMessage, item: Option<&Value>) -> String {
    if let Some(pill) = item.and_then(|item| item["referencePill"].as_str()) {
        return format!("{pill} ");
    }
    let words = crate::transcript::message_numbers::shown_text(message);
    let cut: String = words.trim().chars().take(QUOTE_CHARS).collect();
    crate::composer::quote_pills::quote_draft_text(
        &cut,
        Some(message.id.clone()),
        state.session.quote_pills,
    )
}

/// The open message's panel: `{id, title, age, close, message, mention, jump, item}`. `message` is
/// drawn as the chat draws a sent message (`project_message`), whole, with its pictures on lines
/// of their own; `item` is a History card's (`sent_history::item`), which the ⋯ is built from.
pub fn reading_value(
    state: &ChatState,
    context: &ChatContext,
    page: &Value,
    asked: String,
) -> Option<Value> {
    let id = text(page, "id");
    let mut message = request_message(state, page)?;
    if crate::session::appended_notes::is_system_only(&message) {
        return None;
    }
    if let Some(shown) = crate::session::appended_notes::shown_message(&message) {
        message = shown;
    }
    let mut projected = crate::transcript::presentation::project_message(
        &message,
        &std::cell::OnceCell::new(),
        &[],
        "",
        None,
        crate::transcript::presentation::line_breaks(state),
        context,
        &std::collections::HashMap::new(),
        &[],
        false,
        false,
        false,
    );
    projected["collapsedText"] = Value::Null;
    let images = projected["images"].as_array().cloned().unwrap_or_default();
    projected["text"] = json!(pictures_on_their_own_lines(
        &images,
        text(&projected, "text")
    ));
    projected["images"] = json!([]);
    let item = crate::composer::sent_history::card(&message)
        .map(|card| crate::composer::sent_history::item(&card, context))
        .and_then(|item| serde_json::to_value(item).ok());
    // Only a message the chat can find has a place to jump to.
    let in_chat = !text(&page["request"], "id").is_empty();
    let words = crate::transcript::message_numbers::shown_text(&message);
    let name = crate::transcript::item_references::reference_label(&words, "your message");
    let command = |op: &str| json!({ "type": "beingBuilt", "op": op, "id": id });
    Some(json!({
        "id": id,
        "title": text(page, "title"),
        "age": asked,
        "close": command("back"),
        "message": projected,
        "mention": {
            "label": "Mention",
            // The Reply box pings use (`send`: its words go through this command), with what it
            // names said in its hint and put before the words by Add to prompt (`pill`).
            "reply": {
                "tag": "",
                "name": format!("\u{201c}{name}\u{201d}"),
                "send": command("mention"),
                "pill": mention_prefix(state, &message, item.as_ref()),
            },
        },
        "jump": if in_chat {
            json!({ "label": "Jump to message", "command": command("jump") })
        } else {
            Value::Null
        },
        "item": item.unwrap_or(Value::Null),
    }))
}

/// Mention's send: the message's reference, then the reader's words, as a message to this chat.
/// The panel closes as it goes. `None` when the page or its message is gone, or no words came.
pub fn mention(
    state: &mut ChatState,
    context: &ChatContext,
    page: &Value,
    words: &str,
) -> Option<String> {
    let words = words.trim();
    if words.is_empty() {
        return None;
    }
    let message = request_message(state, page)?;
    let item = crate::composer::sent_history::card(&message)
        .map(|card| crate::composer::sent_history::item(&card, context))
        .and_then(|item| serde_json::to_value(item).ok());
    let prefix = mention_prefix(state, &message, item.as_ref());
    Some(format!("{prefix}{words}"))
}

/// Jump to message: the chat scrolls to the message and flashes it, as a quote pill's jump does;
/// one not loaded yet is paged in first (History's Jump to message).
pub fn jump(
    state: &mut ChatState,
    context: &ChatContext,
    page: &Value,
) -> Vec<crate::effect::Effect> {
    let request = &page["request"];
    let message_id = text(request, "id").to_string();
    if message_id.is_empty() {
        return Vec::new();
    }
    if crate::questions::open_questions::jump_to_row(state, context, &message_id, "message", None) {
        return Vec::new();
    }
    let timestamp = request["timestamp"].as_i64();
    crate::composer::sent_history::jump(state, context, &message_id, timestamp, false)
}
