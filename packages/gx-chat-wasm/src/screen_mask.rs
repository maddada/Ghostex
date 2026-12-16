//! Broadcast mode's detector for the phone (`gx_screen_mask`, `gx_set_known_values`): the same
//! screen mask the computer runs (gx-chat-core `screen_mask`), with offsets in UTF-16 code units
//! because the phone's JavaScript indexes strings that way.

use ghostex_gx_chat_core::screen_mask::{
    apply_spans, known_values_generation, screen_spans, set_known_values, KnownValue, MaskStyle,
};
use ghostex_gx_chat_core::transcript::real_selection::real_selection;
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

/// The real text behind a selection in one masked chat field (`gx_real_selection`): `{"shown":
/// the field as drawn, "real": its `real<Field>` twin, "selected": the selection}` in,
/// `{"ok": {"text", "mapped"}}` out. `text` is the real selection when it maps exactly inside that
/// field (`transcript::real_selection`), else the selection as drawn (`mapped` false).
pub(crate) fn real(arguments: &str) -> String {
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return error("Arguments are not JSON.");
    };
    let (Some(shown), Some(selected)) =
        (arguments["shown"].as_str(), arguments["selected"].as_str())
    else {
        return error("shown and selected must be strings.");
    };
    let real = arguments["real"].as_str().unwrap_or(shown);
    let mapped = real_selection(shown, real, selected);
    json!({ "ok": { "mapped": mapped.is_some(), "text": mapped.as_deref().unwrap_or(selected) } })
        .to_string()
}
