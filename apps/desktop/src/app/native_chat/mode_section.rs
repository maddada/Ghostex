//! The permission mode, which lives in the model list, or behind its own button after the model pill
//! while the chat asks (`has_button`; mode_button.rs): its glyph, the words
//! its row says and the rows it opens. The merged model pop-up draws it as its Mode row
//! (option_menu/model_menu/mode_row.rs); an agent with a plain model menu gets it as that menu's
//! first row (`model_rows_with_mode`). The rows are the core's `optionMenus.mode`.
//! The user's decision is in `packages/gx-chat-core/src/composer/layout.rs` (2026-12-23); the
//! phone's copy is `ModelMenuSheet.tsx` and `modeLook` in `OptionPills.tsx`.

use serde_json::{Value, json};

/// The core's id of the first row of every mode list.
const MODE_HEADING_ID: &str = "mode-heading";
/// The Mode row this side adds to a plain model menu.
const MODE_ROW_ID: &str = "mode-section";

/// The glyph and colour of a mode. Codex's permission modes take the colour of the Claude mode
/// closest to them, and a mode not read yet keeps the grey pause glyph, as on the phone.
fn mode_look(value: &str) -> (&'static str, u32) {
    match value {
        "accept-edits" | "auto-edits" => ("titlebar/mode-advance.svg", 0xd3bff8),
        "auto" | "approve-for-me" => ("titlebar/mode-advance.svg", 0xf6daa0),
        "bypass" | "full-access" => ("titlebar/mode-advance.svg", 0xffb6c5),
        "plan" | "read-only" => ("titlebar/mode-pause.svg", 0xa6ddd8),
        _ => ("titlebar/mode-pause.svg", 0xd2d4dc),
    }
}

/// [`mode_look`]'s colour as a menu row's `iconColor`, which the menu darkens on a light theme.
fn mode_hex(value: &str) -> String {
    format!("#{:06x}", mode_look(value).1)
}

pub(super) fn mode_icon(value: &str) -> &'static str {
    mode_look(value).0
}

pub(super) fn mode_color(value: &str, light: bool) -> gpui::Rgba {
    let mut color = gpui::rgb(mode_look(value).1);
    if light {
        color.r *= 0.525;
        color.g *= 0.525;
        color.b *= 0.525;
    }
    color
}

/// CDXC:SessionChat 2026-10-27 WHY: Codex's permission mode can stay unknown until its next turn (a `/clear` wipes the line that named it), so an unread mode still has its row and its list, whose rows are known, instead of waiting on a reading that may not come.
/// The Mode row's content from the chat's snapshot, or null when the agent has no modes: `label`
/// (the current mode, empty while it is unread), `value`, `note` (what a waiting restart waits on,
/// CDXC:SessionChat 2026-12-07 in gx-chat-core menus/mode_restart.rs) and `rows`, whose picks leave
/// the model list open so it shows the mode just chosen.
pub(super) fn mode_view(snapshot: &Value) -> Value {
    if snapshot["optionMenus"]["mode"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        return Value::Null;
    }
    let labels = &snapshot["optionLabels"];
    let note = labels["modeNote"].as_str();
    let label = labels["mode"].as_str().unwrap_or_default();
    // While a restart waits the core's label is the mode and the note in one line, or the note alone.
    let label = match note {
        Some(note) => label
            .strip_suffix(note)
            .map_or(label, |mode| mode.trim_end_matches(" · ")),
        None => label,
    };
    let rows: Vec<Value> = mode_button_rows(snapshot)
        .into_iter()
        .map(|mut row| {
            // "For all chats…" goes to Settings, so it closes the lists.
            if row["command"].is_object() && row["id"] != "mode-for-all" {
                row["keepOpen"] = true.into();
            }
            row
        })
        .collect();
    json!({"label": label, "value": labels["modeValue"], "note": note, "rows": rows})
}

/// Whether the mode has its own button after the model pill, which its row then leaves (the core
/// decides: `shows_mode_button` in gx-chat-core menus/options.rs).
pub(super) fn has_button(snapshot: &Value) -> bool {
    snapshot["optionLabels"]["modeButton"] == true
}

/// [`mode_view`] for the model list: null while the mode has its own button.
pub(super) fn mode_row_view(snapshot: &Value) -> Value {
    if has_button(snapshot) {
        return Value::Null;
    }
    mode_view(snapshot)
}

/// The levels, as the mode's own button lists them. Each one's line is read whole: its end says
/// what Skip permissions does with delete commands.
pub(super) fn mode_button_rows(snapshot: &Value) -> Vec<Value> {
    let mut rows = snapshot["optionMenus"]["mode"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for row in rows.iter_mut().filter(|row| row["description"].is_string()) {
        row["wrap"] = json!(true);
    }
    rows
}

/// Whether `rows` are a mode list.
pub(super) fn is_mode_list(rows: &[Value]) -> bool {
    rows.first().is_some_and(|row| row["id"] == MODE_HEADING_ID)
}

/// Whether `rows` are a plain model menu with the Mode row in it.
pub(super) fn has_mode_row(rows: &[Value]) -> bool {
    rows.first().is_some_and(|row| row["id"] == MODE_ROW_ID)
}

/// A mode list's width: Codex's modes say what each one allows under its name.
pub(super) fn mode_list_width(rows: &[Value]) -> f32 {
    if rows
        .iter()
        .any(|row| row["description"].is_string() && row["heading"] != true)
    {
        400.0
    } else {
        240.0
    }
}

/// A plain model menu's rows (an agent without the merged model picker), led by the Mode row. It
/// is first because such a list can be long enough to scroll, which would hide it at the end.
pub(super) fn model_rows_with_mode(snapshot: &Value) -> Vec<Value> {
    let rows = snapshot["optionMenus"]["model"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mode = mode_row_view(snapshot);
    if !mode.is_object() {
        return rows;
    }
    let value = mode["value"].as_str().unwrap_or_default();
    let mut row = json!({
        "id": MODE_ROW_ID,
        "label": "Mode",
        "detail": mode["label"].as_str().filter(|label| !label.is_empty()).unwrap_or("Choose…"),
        "iconPath": mode_icon(value),
        "iconColor": mode_hex(value),
        "children": mode["rows"],
    });
    if mode["note"].is_string() {
        row["description"] = mode["note"].clone();
    }
    [
        row,
        json!({"id": "mode-section-separator", "separator": true}),
    ]
    .into_iter()
    .chain(rows)
    .collect()
}
