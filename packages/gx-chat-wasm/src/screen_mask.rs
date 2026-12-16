//! Broadcast mode's detector for the phone (`gx_screen_mask`, `gx_set_known_values`): the same
//! screen mask the computer runs (gx-chat-core `screen_mask`), with offsets in UTF-16 code units
//! because the phone's JavaScript indexes strings that way.

use ghostex_gx_chat_core::screen_mask::{
    apply_spans, known_values_generation, screen_spans, set_known_values, KnownValue, MaskStyle,
};
use ghostex_gx_chat_core::transcript::real_selection::{real_selection, real_selection_in_scope};
use ghostex_gx_chat_core::transcript::screen_mask::chat_spans;
use serde_json::{json, Value};

fn error(message: &str) -> String {
    json!({ "error": { "code": "badArguments", "message": message } }).to_string()
}

/// The UTF-16 offset of byte `index` in `text`.
fn utf16_at(text: &str, index: usize) -> usize {
    text[..index].encode_utf16().count()
}

pub(crate) fn mask(arguments: &str) -> String {
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return error("Arguments are not JSON.");
    };
    let Some(texts) = arguments["texts"].as_array() else {
        return error("texts must be a list of strings.");
    };
    let style = match arguments["style"].as_str() {
        Some("cells") => MaskStyle::Cells,
        _ => MaskStyle::Fixed,
    };
    // Chat Markdown (`"chat": true`) keeps the commands its buttons carry real, as the core's own
    // chat mask does (`chat_spans`); labels and rows use the plain screen rule.
    let chat = arguments["chat"] == true;
    let mut masked = Vec::with_capacity(texts.len());
    let mut all_spans = Vec::with_capacity(texts.len());
    for text in texts {
        let text = text.as_str().unwrap_or_default();
        let spans = if chat {
            chat_spans(text)
        } else {
            screen_spans(text)
        };
        all_spans.push(
            spans
                .iter()
                .map(|span| {
                    json!({
                        "start": utf16_at(text, span.start),
                        "end": utf16_at(text, span.end),
                        "keep": utf16_at(text, span.start + span.keep) - utf16_at(text, span.start),
                        "kind": format!("{:?}", span.kind),
                    })
                })
                .collect::<Vec<_>>(),
        );
        masked.push(if spans.is_empty() {
            text.to_string()
        } else {
            apply_spans(text, &spans, style)
        });
    }
    json!({ "ok": { "texts": masked, "spans": all_spans } }).to_string()
}

pub(crate) fn known(arguments: &str) -> String {
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return error("Arguments are not JSON.");
    };
    let Some(values) = arguments["values"].as_array() else {
        return error("values must be a list.");
    };
    set_known_values(values.iter().filter_map(|value| {
        let text = value["text"].as_str()?;
        Some(match value["kind"].as_str() {
            Some("homeFolder") => KnownValue::home_folder(text),
            _ => KnownValue::value(text),
        })
    }));
    json!({ "ok": { "generation": known_values_generation() } }).to_string()
}

/// The real text behind a selection the phone made in one message or card (`gx_real_selection`):
/// `{"scope": the message or card as the document has it, "selected"}`, or for one field
/// `{"shown": the field as drawn, "real": its `real<Field>` twin, "selected"}`, in;
/// `{"ok": {"text", "mapped"}}` out. `text` is the real selection only when it maps exactly
/// (`transcript::real_selection`), else the selection as drawn (`mapped` false).
pub(crate) fn real(arguments: &str) -> String {
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return error("Arguments are not JSON.");
    };
    let Some(selected) = arguments["selected"].as_str() else {
        return error("selected must be a string.");
    };
    let mapped = if let Some(scope) = arguments.get("scope").filter(|scope| !scope.is_null()) {
        real_selection_in_scope(scope, selected)
    } else {
        let Some(shown) = arguments["shown"].as_str() else {
            return error("shown or scope is needed.");
        };
        real_selection(shown, arguments["real"].as_str().unwrap_or(shown), selected)
    };
    json!({ "ok": { "mapped": mapped.is_some(), "text": mapped.as_deref().unwrap_or(selected) } })
        .to_string()
}
