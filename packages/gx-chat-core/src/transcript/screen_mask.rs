//! Broadcast mode in the chat: each projected row's words are masked while it is on, so every
//! renderer (the desktop, the web build and the phone, which all draw this document) shows dots
//! where a key, an email, an IP or a private value was.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! The mask runs on the projected model, after the projection, not on the message before it: the message's own text feeds Copy (`copyText` and the other `copy*` keys), the agent's prompt and the actions (paths, links, ids), which keep the real text (Broadcast mode is display only). Only words a renderer draws are masked; ids, copy text, paths, links and action payloads are left alone. The key is part of every cache the rows are kept in (`ProjectedMessage::screen_mask`, `ProjectionInputs::screen_mask`), so turning the switch rebuilds the chat at once.
//! SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector), apps/desktop/src/app/screenshot_mode.rs (the switch), event.rs `ChatSettings::screenshot_mode` (how a host turns it on, the phone included).

use serde_json::Value;

use crate::screen_mask::{known_values_generation, mask_text};
use crate::state::ChatState;

/// `Some` (with the private values' generation) while Broadcast mode is on, which is what every
/// cached row is compared on.
pub fn mask_key(state: &ChatState) -> Option<u64> {
    state.core.screenshot_mode.then(known_values_generation)
}

/// Masks every drawn string of a projected row in place.
pub fn mask_model(model: &mut Value) {
    mask_value(model, None);
}

fn mask_value(value: &mut Value, key: Option<&str>) {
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
                mask_value(item, key);
            }
        }
        Value::Object(entries) => {
            for (name, entry) in entries.iter_mut() {
                // An action's payload is sent back to the core or the host, never drawn.
                if entry.is_object() && matches!(name.as_str(), "command" | "action" | "payload") {
                    continue;
                }
                mask_value(entry, Some(name));
            }
        }
        _ => {}
    }
}

/// Keys whose strings are not drawn as words: ids, copy text, paths, links, kinds and styles.
fn kept_key(key: &str) -> bool {
    key == "id"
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
