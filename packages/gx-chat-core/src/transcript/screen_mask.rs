//! Broadcast mode in the chat: each projected row's words are masked while it is on, so every
//! renderer (the desktop, the web build and the phone, which all draw this document) shows dots
//! where a key, an email, an IP or a private value was.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! The mask runs on the projected model, after the projection, not on the message before it: the message's own text feeds Copy (`copyText` and the other `copy*` keys), the agent's prompt and the actions (paths, links, ids), which keep the real text (Broadcast mode is display only). Only words a renderer draws are masked; ids, copy text, paths, links and action payloads are left alone. The key is part of every cache the rows are kept in (`ProjectedMessage::screen_mask`, `ProjectionInputs::screen_mask`), so turning the switch rebuilds the chat at once.
//! SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector), apps/desktop/src/app/screenshot_mode.rs (the switch), event.rs `ChatSettings::screenshot_mode` (how a host turns it on, the phone included).

use serde_json::Value;

use crate::screen_mask::{known_values_generation, mask_text_remembered as mask_text};
use crate::state::ChatState;

/// `Some` (with the private values' generation) while Broadcast mode is on, which is what every
/// cached row is compared on.
pub fn mask_key(state: &ChatState) -> Option<u64> {
    state.core.screenshot_mode.then(known_values_generation)
}

/// Masks every drawn string of a projected row in place.
pub fn mask_model(model: &mut Value) {
    mask_value(model, None, &[]);
}

/// The keys of the work cards and the dock that an action uses as they are: a mention and a
/// reference (put in the chat box as a link).
pub const WORK_ACTION_KEYS: &[&str] = &["mention", "reference"];

/// Where the real text of a masked `command` goes, for Copy and Paste.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: a command is drawn in many places (a work card's strip, the
/// Recent drawer's handled approvals, a running command's line, an approval row), so it is masked
/// like any drawn text. Keeping it real for the Copy button left those draws unmasked on every
/// client; the real text rides beside it instead, as a `copy*` key (never masked), and only while
/// the mask changed it. The Run button never reads either: it sends its own action.
pub const COPY_COMMAND_KEY: &str = "copyCommand";

/// [`mask_model`], leaving the values under `keep` as they are (a form's typed drafts and notes,
/// which seed the fields whose text is sent; a work card's [`WORK_ACTION_KEYS`]).
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: these are kept only in the parts whose actions use them.
/// Kept everywhere, a shell card's command and a file-change card's folder (drawn, never run)
/// showed in full.
pub fn mask_model_keeping(model: &mut Value, keep: &[&str]) {
    mask_value(model, None, keep);
}

/// What one document kept between documents while Broadcast mode is on: each shared part's
/// masked copy beside the allocation it was masked from, so an unchanged part keeps its identity
/// and the renderers, which compare shared parts by allocation, draw nothing again.
#[derive(Clone, Debug, Default)]
pub struct MaskedParts {
    forms: Option<(crate::document::SharedForms, crate::document::SharedForms)>,
    question_states: Option<(crate::document::SharedValue, crate::document::SharedValue)>,
    board: Option<(crate::document::SharedValue, crate::document::SharedValue)>,
}

/// Masks the document's parts outside the transcript rows (which are masked as they are projected)
/// and the work cards and dock (masked as they are built): the question forms, the question states,
/// the Previous question list, the failed-message cards, the coordinator board, the side chats,
/// the relayed approvals, the working strip, the terminal tail, Quiet View and the Grok Bot desk.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: these parts are drawn by every renderer (desktop, web
/// build, phone) like the rows, and agent or user text reaches each of them. A form's typed
/// `drafts` and `notes` are kept: they seed the fields whose text is sent as the answer, and
/// choices are sent by their index, so masking the drawn words changes no answer.
pub fn mask_document(document: &mut crate::document::Document, kept: &mut MaskedParts) {
    use crate::document::{SharedForms, SharedValue};
    use ghostex_gx_protocol::Tri;
    let forms = &document.question_forms;
    document.question_forms = match &kept.forms {
        Some((from, masked)) if std::sync::Arc::ptr_eq(&from.0, &forms.0) => masked.clone(),
        _ => {
            let mut map = (*forms.0).clone();
            for form in map.values_mut() {
                mask_model_keeping(form, &["drafts", "notes"]);
            }
            let masked = SharedForms::from(map);
            kept.forms = Some((forms.clone(), masked.clone()));
            masked
        }
    };
    let shared = |slot: &mut Option<(SharedValue, SharedValue)>, part: &mut Tri<SharedValue>| {
        let Tri::Value(value) = part else {
            return;
        };
        let masked = match slot {
            Some((from, masked)) if from.same(value) => masked.clone(),
            _ => {
                let mut copy = (**value).clone();
                mask_model(&mut copy);
                let masked = SharedValue::from(copy);
                *slot = Some((value.clone(), masked.clone()));
                masked
            }
        };
        *part = Tri::Value(masked);
    };
    shared(&mut kept.question_states, &mut document.question_states);
    shared(&mut kept.board, &mut document.coordinator_board);
    for card in document.delivery_cards.values_mut() {
        mask_model(card);
    }
    for part in [
        &mut document.side_chats_panel,
        &mut document.side_chat_of,
        &mut document.relayed_approvals,
    ] {
        if let Tri::Value(value) = part {
            mask_model(value);
        }
    }
    // Fields the renderers act on, not words they draw: which question is newest, where a jump
    // lands, the picked filter, the strip's phase and the tail's readiness. A private value that
    // happens to match one would otherwise change what they mean.
    mask_typed_keeping(
        &mut document.open_questions,
        &["newest", "target", "question", "filter"],
    );
    mask_typed_keeping(&mut document.working_strip, &["phase"]);
    // The agent's question or approval and its card (an approval's command and detail): drawn on
    // every client like the rows. Options are answered by index and resolved from the core's own
    // state; the reader's typed `drafts` stay real, as a form's do.
    if let Tri::Value(prompt) = &mut document.prompt {
        mask_model_keeping(prompt, &["drafts"]);
    }
    mask_typed_keeping(&mut document.question_card, &["drafts"]);
    mask_typed_keeping(&mut document.terminal_tail, &["readiness"]);
    if let Some(quiet) = document.quiet_view.as_mut() {
        mask_typed(quiet);
    }
    if let Some(desk) = document.gbot_desk.as_mut() {
        // Its folder is what Open its folder opens; the button draws no path.
        mask_typed_keeping(desk, &["folder", "face", "colorHex"]);
    }
}

/// Masks a typed document part through its own wire shape. The masked words are strings in place
/// of strings, so the shape always reads back; ids, kinds and states are kept keys.
fn mask_typed<T: serde::Serialize + serde::de::DeserializeOwned>(part: &mut T) {
    mask_typed_keeping(part, &[]);
}

fn mask_typed_keeping<T: serde::Serialize + serde::de::DeserializeOwned>(
    part: &mut T,
    keep: &[&str],
) {
    let Ok(mut value) = serde_json::to_value(&*part) else {
        return;
    };
    mask_value(&mut value, None, keep);
    if let Ok(masked) = serde_json::from_value(value) {
        *part = masked;
    }
}

/// The key a masked field's real text rides under: `copyCommand` for `command` (the name the
/// contract gave it first), `real<Field>` for every other field (`text` → `realText`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: Broadcast mode is display only (OrcDev's decision: Copy
/// copies the real text, agents get the real text), but the renderers act on the same strings they
/// draw: a reply's inline commands and code blocks (Copy, Paste in terminal, Run in terminal) are
/// read out of its masked Markdown, a shell card copies its `fullCommand`, a plan card its text.
/// Run or Paste with dots would even run the wrong command. So wherever the mask changes a string
/// (or a list of strings), the real value rides beside it under this key, which is never masked
/// (`kept_key`): a renderer draws the field and acts on its twin when there is one. The masked
/// Markdown keeps its structure (fences, backticks, table pipes and line breaks are never masked),
/// so the n-th code block or inline command of `realText` is the n-th one drawn.
pub fn real_twin_key(key: &str) -> String {
    if key == "command" {
        return COPY_COMMAND_KEY.to_string();
    }
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => format!("real{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => "real".to_string(),
    }
}

/// A twin made by [`real_twin_key`] (`realText`, not a word such as `really`).
fn is_real_twin(key: &str) -> bool {
    key.strip_prefix("real")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|first| first.is_ascii_uppercase())
}

fn mask_value(value: &mut Value, key: Option<&str>, keep: &[&str]) {
    match value {
        Value::String(text) => {
            if key.is_some_and(kept_key) {
                return;
            }
            if let std::borrow::Cow::Owned(masked) = mask_text(text) {
                *text = masked;
            }
        }
        Value::Array(items) => {
            for item in items {
                mask_value(item, key, keep);
            }
        }
        Value::Object(entries) => {
            let mut twins: Vec<(String, Value)> = Vec::new();
            for (name, entry) in entries.iter_mut() {
                // An action's payload is sent back to the core or the host, never drawn.
                if entry.is_object() && matches!(name.as_str(), "command" | "action" | "payload") {
                    continue;
                }
                if keep.contains(&name.as_str()) || kept_key(name) {
                    continue;
                }
                match entry {
                    Value::String(text) => {
                        if let std::borrow::Cow::Owned(masked) = mask_text(text) {
                            let real = std::mem::replace(text, masked);
                            twins.push((real_twin_key(name), Value::String(real)));
                        }
                    }
                    Value::Array(items) if items.iter().all(Value::is_string) => {
                        let real = items.clone();
                        let mut changed = false;
                        for item in items.iter_mut() {
                            if let Value::String(text) = item {
                                if let std::borrow::Cow::Owned(masked) = mask_text(text) {
                                    *text = masked;
                                    changed = true;
                                }
                            }
                        }
                        if changed {
                            twins.push((real_twin_key(name), Value::Array(real)));
                        }
                    }
                    _ => mask_value(entry, Some(name), keep),
                }
            }
            for (twin, real) in twins {
                entries.entry(twin).or_insert(real);
            }
        }
        _ => {}
    }
}

/// Keys whose strings are not drawn as words: ids, copy text, paths, links, kinds and styles.
fn kept_key(key: &str) -> bool {
    key == "id"
        || is_real_twin(key)
        || key.ends_with("Id")
        || key.ends_with("Ids")
        || key.starts_with("copy")
        || matches!(
            key,
            "path"
                | "filePath"
                | "absolutePath"
                | "url"
                | "href"
                | "src"
                | "kind"
                | "type"
                | "role"
                | "icon"
                | "iconPath"
                | "tone"
                | "status"
                | "state"
                | "agent"
                | "language"
                | "lang"
                | "digest"
                | "hash"
                | "key"
                | "time"
                | "timestamp"
                | "createdAt"
                | "updatedAt"
                | "color"
        )
}
