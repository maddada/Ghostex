//! Broadcast mode's detector for the phone (`gx_screen_mask`, `gx_set_known_values`): the same
//! screen mask the computer runs (gx-chat-core `screen_mask`), with offsets in UTF-16 code units
//! because the phone's JavaScript indexes strings that way.

use ghostex_gx_chat_core::screen_mask::{
    apply_spans, known_values_generation, real_text_of, screen_spans, set_known_values, KnownValue,
    MaskStyle,
};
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
    let mut masked = Vec::with_capacity(texts.len());
    let mut all_spans = Vec::with_capacity(texts.len());
    for text in texts {
        let text = text.as_str().unwrap_or_default();
        let spans = screen_spans(text);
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

/// The real text behind pieces of masked chat text (`gx_real_text_of`): each `texts` entry back as
/// the real text when the chat core masked it (a code block, an inline command, a table's source
/// cut out of a masked message), else as it came.
pub(crate) fn real(arguments: &str) -> String {
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return error("Arguments are not JSON.");
    };
    let Some(texts) = arguments["texts"].as_array() else {
        return error("texts must be a list of strings.");
    };
    let texts: Vec<String> = texts
        .iter()
        .map(|text| {
            let text = text.as_str().unwrap_or_default();
            real_text_of(text).unwrap_or_else(|| text.to_string())
        })
        .collect();
    json!({ "ok": { "texts": texts } }).to_string()
}
