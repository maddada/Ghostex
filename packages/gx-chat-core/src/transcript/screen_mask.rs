//! Broadcast mode in the chat: each projected row's words are masked while it is on, so every
//! renderer (the desktop, the web build and the phone, which all draw this document) shows dots
//! where a key, an email, an IP or a private value was.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! The mask runs on the projected model, after the projection, not on the message before it: the message's own text feeds Copy (`copyText` and the other `copy*` keys), the agent's prompt and the actions (paths, links, ids), which keep the real text (Broadcast mode is display only). Only words a renderer draws are masked; ids, copy text, paths, links and action payloads are left alone. The key is part of every cache the rows are kept in (`ProjectedMessage::screen_mask`, `ProjectionInputs::screen_mask`), so turning the switch rebuilds the chat at once.
//! SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector), apps/desktop/src/app/screenshot_mode.rs (the switch), event.rs `ChatSettings::screenshot_mode` (how a host turns it on, the phone included).

use serde_json::Value;

use std::borrow::Cow;
use std::ops::Range;

use crate::screen_mask::{
    apply_spans, known_values_generation, mask_piece, screen_spans, MaskSpan, MaskStyle,
};
use crate::state::ChatState;
use crate::transcript::native_markdown::NATIVE_MARK;
use crate::transcript::run_command::{RUN_COMMAND_HREF_PREFIX, SHAPE_COMMAND_HREF_PREFIX};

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
/// the relayed approvals, the agent's question or approval and its card, the terminal's notice,
/// the working strip, the terminal tail, Quiet View and the Grok Bot desk.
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
    // The terminal's own card: an approval's command and its folded lines, a dialog's body, the
    // screen above the prompt, the detail and a plan, all drawn on every client. A row's `answer`
    // is what its press sends back.
    if let Tri::Value(notice) = &mut document.terminal_notice {
        mask_model_keeping(notice, &["answer"]);
    }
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
/// draw: a shell card copies its `fullCommand`, a plan card its text, a reply's code block its
/// code. So wherever the mask changes a string (or a list of strings), the real value rides beside
/// it under this key, which is never masked (`kept_key`): a renderer draws the field and acts on
/// its twin. A piece cut out of a drawn field (a code block, a table, a selection) is found in the
/// twin of that same field only, by structure or position (`real_selection.rs`), never by looking
/// its masked text up anywhere else.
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
            if let Cow::Owned(masked) = mask_chat_text(text) {
                *text = masked;
            }
        }
        Value::Array(items) => {
            for item in items {
                mask_value(item, key, keep);
            }
        }
        Value::Object(entries) => {
            if is_display(entries) {
                mask_display(entries);
                return;
            }
            let mut twins: Vec<(String, Value)> = Vec::new();
            for (name, entry) in entries.iter_mut() {
                if is_action_payload(name, entry) {
                    continue;
                }
                if keep.contains(&name.as_str()) || kept_key(name) {
                    continue;
                }
                match entry {
                    Value::String(text) => {
                        if let Cow::Owned(masked) = mask_chat_text(text) {
                            let real = std::mem::replace(text, masked);
                            twins.push((real_twin_key(name), Value::String(real)));
                        }
                    }
                    Value::Array(items) if items.iter().all(Value::is_string) => {
                        let real = items.clone();
                        let mut changed = false;
                        for item in items.iter_mut() {
                            if let Value::String(text) = item {
                                if let Cow::Owned(masked) = mask_chat_text(text) {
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

/// An action's payload, sent back to the core or the host and never drawn: an `action` or
/// `payload` object, and a `command` object that names what it does (`type`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: every object under `command` used to be skipped, which also
/// skipped what a card draws under that name (`approvalDisplay.command`, an approval's command as
/// text runs). A command an action sends always carries its `type`.
fn is_action_payload(name: &str, entry: &Value) -> bool {
    match name {
        "action" | "payload" => entry.is_object(),
        "command" => entry.get("type").is_some_and(Value::is_string),
        _ => false,
    }
}

/// The drawn runs of a text with hidden characters shown (`questions::approval_text::ApprovalDisplay`:
/// an approval's command, path, reason, a dialog's body), wherever it sits in the document.
fn is_display(entries: &serde_json::Map<String, Value>) -> bool {
    entries.get("full").is_some_and(Value::is_array)
        && entries.get("fullText").is_some_and(Value::is_string)
}

/// Masks a display's runs as parts of its whole text: the masks are found on `fullText` and each
/// run of `full` takes its part of them; the shortened `short` and `compact` take the start's part
/// from the front of the text and the end's from its back, with their gap left as it is; the
/// flattened `previewText` is built again from the masked runs.
fn mask_display(entries: &mut serde_json::Map<String, Value>) {
    let full_text = entries
        .get("fullText")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let spans = chat_spans(&full_text);
    if spans.is_empty() {
        return;
    }
    let style = MaskStyle::Fixed;
    let masked_full_text = apply_spans(&full_text, &spans, style);
    if let Some(Value::Array(runs)) = entries.get_mut("full") {
        let mut at = 0;
        for run in runs.iter_mut() {
            let Some(text) = run.get("text").and_then(Value::as_str).map(str::to_string) else {
                continue;
            };
            if full_text.get(at..at + text.len()) == Some(text.as_str()) {
                if let Cow::Owned(masked) = mask_piece(&spans, at, &text, style) {
                    run["text"] = Value::String(masked);
                }
            } else if let Cow::Owned(masked) = mask_chat_text(&text) {
                run["text"] = Value::String(masked);
            }
            at += text.len();
        }
    }
    for field in ["short", "compact"] {
        if let Some(Value::Array(runs)) = entries.get_mut(field) {
            mask_shortened(runs, &full_text, &spans, style);
        }
    }
    let preview = match entries.get("short").and_then(Value::as_array) {
        Some(runs) => runs
            .iter()
            .filter_map(|run| run.get("text").and_then(Value::as_str))
            .collect::<String>(),
        None => masked_full_text.clone(),
    };
    entries.insert("previewText".to_string(), Value::String(preview));
    entries.insert("fullText".to_string(), Value::String(masked_full_text));
}

/// A shortened display's runs: the ones that read as the front of `full_text` take their part of
/// its masks from there, the ones after the gap from its back. A run that is neither (the gap, a
/// note gxserver wrote) is masked as text of its own.
fn mask_shortened(runs: &mut [Value], full_text: &str, spans: &[MaskSpan], style: MaskStyle) {
    let texts: Vec<String> = runs
        .iter()
        .map(|run| {
            run.get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    let mut placed: Vec<Option<usize>> = vec![None; runs.len()];
    let mut front = 0;
    let mut first_after = runs.len();
    for (index, text) in texts.iter().enumerate() {
        if full_text.get(front..front + text.len()) == Some(text.as_str()) {
            placed[index] = Some(front);
            front += text.len();
        } else {
            first_after = index + 1;
            break;
        }
    }
    if first_after < runs.len() {
        let back: usize = texts[first_after..].iter().map(String::len).sum();
        if let Some(mut at) = full_text
            .len()
            .checked_sub(back)
            .filter(|start| full_text.get(*start..) == Some(texts[first_after..].concat().as_str()))
        {
            for (index, text) in texts.iter().enumerate().skip(first_after) {
                placed[index] = Some(at);
                at += text.len();
            }
        }
    }
    for ((run, text), at) in runs.iter_mut().zip(&texts).zip(placed) {
        let masked = match at {
            Some(at) => mask_piece(spans, at, text, style),
            None => mask_chat_text(text),
        };
        if let Cow::Owned(masked) = masked {
            run["text"] = Value::String(masked);
        }
    }
}

/// The masks of a chat string: the screen detector's, without the parts no renderer draws and
/// whose text an action runs (an inline command's `ghostex-run:` address, a fence header's `run`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: Run in terminal, Paste in terminal and an inline command's
/// Copy act on those addresses, and the label the reader sees is masked on its own. Masking the
/// addresses too made each renderer turn dots back into a command by looking the masked text up
/// in every string the core had masked, which could hand one message's key to another. They are
/// action payloads, like a card's `command` object, so they keep the real command.
pub fn chat_spans(text: &str) -> Vec<MaskSpan> {
    let spans = screen_spans(text);
    if spans.is_empty() {
        return spans;
    }
    let kept = action_ranges(text);
    if kept.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        let mut start = span.start;
        let mut keep = span.keep;
        for range in kept
            .iter()
            .filter(|range| range.start < span.end && range.end > span.start)
        {
            if range.start > start {
                out.push(MaskSpan {
                    start,
                    end: range.start,
                    keep: keep.min(range.start - start),
                    kind: span.kind,
                });
            }
            start = start.max(range.end);
            keep = 0;
        }
        if start < span.end {
            out.push(MaskSpan {
                start,
                keep,
                ..span
            });
        }
    }
    out
}

/// A chat string masked for drawing ([`chat_spans`], fixed-width masks). Borrowed when nothing is
/// masked.
pub fn mask_chat_text(text: &str) -> Cow<'_, str> {
    let spans = chat_spans(text);
    if spans.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(apply_spans(text, &spans, MaskStyle::Fixed))
    }
}

/// Where the commands a reply's Markdown carries for its buttons sit: the address of each
/// `[label](ghostex-run:…)` link and the `run` of each fence header the core wrote
/// (`native_markdown::fence_header`, a `NATIVE_MARK` and its JSON on the fence line).
fn action_ranges(text: &str) -> Vec<Range<usize>> {
    fn encoded(text: &str, start: usize) -> Range<usize> {
        let len = text[start..]
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'%')
            })
            .count();
        start..start + len
    }
    let mut ranges = Vec::new();
    for prefix in [RUN_COMMAND_HREF_PREFIX, SHAPE_COMMAND_HREF_PREFIX] {
        let opener = format!("]({prefix}");
        for (at, _) in text.match_indices(&opener) {
            ranges.push(encoded(text, at + opener.len()));
        }
    }
    const RUN_KEY: &str = "\"run\":\"";
    for (at, _) in text.match_indices(NATIVE_MARK) {
        let header_start = at + NATIVE_MARK.len_utf8();
        let header = &text[header_start..];
        if !header.starts_with('{') {
            continue;
        }
        let header = &header[..header.find('\n').unwrap_or(header.len())];
        if let Some(run) = header.find(RUN_KEY) {
            ranges.push(encoded(text, header_start + run + RUN_KEY.len()));
        }
    }
    ranges.sort_by_key(|range| range.start);
    ranges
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
                // A message's reference (Copy reference, Reference in chat): put in the clipboard
                // or the chat box, never drawn.
                | "referenceLink"
                | "referencePill"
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
