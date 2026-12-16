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
    model_menu: Option<(crate::document::SharedValue, crate::document::SharedValue)>,
}

/// Masks the whole document for drawing, by default: every string of every part, except the
/// parts and keys no renderer draws as words ([`UNDRAWN_PARTS`], [`PART_KEEPS`], `kept_key`, typed
/// action objects), each masked string with its `real<Field>` twin beside it. The transcript rows
/// are masked as they are projected, and the work cards and dock as they are built.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: this listed the parts to mask, and six review rounds each
/// found a drawn part the list had missed (the queue, the Resources chart, the History pill, the
/// workflow cards, Catch me up, the Background pill, Boosts, the API error card). The list is now of
/// what is NOT drawn, so a new or forgotten part is masked rather than shown. A key that a part
/// acts on as it is (a draft a form sends, the picked filter, an answer) is kept by name per part.
/// Typed parts read back through their own shape, which keeps only the twins of their `Value`
/// fields: a typed field's copy then copies what is drawn.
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
    let shared = |slot: &mut Option<(SharedValue, SharedValue)>,
                  part: &mut Tri<SharedValue>,
                  keep: &[&str]| {
        let Tri::Value(value) = part else {
            return;
        };
        let masked = match slot {
            Some((from, masked)) if from.same(value) => masked.clone(),
            _ => {
                let mut copy = (**value).clone();
                mask_model_keeping(&mut copy, keep);
                let masked = SharedValue::from(copy);
                *slot = Some((value.clone(), masked.clone()));
                masked
            }
        };
        *part = Tri::Value(masked);
    };
    shared(
        &mut kept.question_states,
        &mut document.question_states,
        &[],
    );
    shared(&mut kept.board, &mut document.coordinator_board, &[]);
    // The model menu's search box and the picks it sends.
    shared(
        &mut kept.model_menu,
        &mut document.model_menu,
        &["query", "tab", "effort", "value"],
    );
    if let Some(card) = document.model_hold_card.as_mut() {
        let mut copy = (**card).clone();
        mask_model(&mut copy);
        *card = std::sync::Arc::new(copy);
    }
    // The shared parts above, and the work cards and dock (masked as they are built), keep their
    // allocations: they are taken out of the pass below and put back.
    let question_forms = std::mem::take(&mut document.question_forms);
    let question_states = std::mem::take(&mut document.question_states);
    let coordinator_board = std::mem::take(&mut document.coordinator_board);
    let model_menu = std::mem::take(&mut document.model_menu);
    let model_hold_card = document.model_hold_card.take();
    let work_cards = std::mem::take(&mut document.work_cards);
    let work_ask_tags = std::mem::take(&mut document.work_ask_tags);
    let work_dock = std::mem::take(&mut document.work_dock);
    let deferred_work = std::mem::take(&mut document.deferred_work);
    mask_rest(document);
    document.question_forms = question_forms;
    document.question_states = question_states;
    document.coordinator_board = coordinator_board;
    document.model_menu = model_menu;
    document.model_hold_card = model_hold_card;
    document.work_cards = work_cards;
    document.work_ask_tags = work_ask_tags;
    document.work_dock = work_dock;
    document.deferred_work = deferred_work;
}

/// The document's parts (wire names) no renderer draws as words, or that hold what the reader
/// types (the chat box masks its own text as it draws it), left as they are.
const UNDRAWN_PARTS: &[&str] = &[
    // Taken out of the pass and masked on their own (`mask_document`).
    "questionForms",
    "questionStates",
    "coordinatorBoard",
    "modelMenu",
    "modelHoldCard",
    "workCards",
    "workAskTags",
    "workDock",
    "deferredWork",
    // What the reader types and edits, sent as it is (the chat box masks its own text as it draws
    // it; the agent note is an editor).
    "draft",
    "incomingDraft",
    "note",
    // Ids, page lists and the words the renderers compare.
    "answeredPages",
    "answersBelow",
    "laterQuestions",
    "starredPages",
    "sendsTaken",
    "withdrawnPages",
    "pageOpenQuestions",
    "savedPrompts",
    "approvalInDock",
    "viewLevel",
    "loadingStage",
    "operationErrorCode",
    "operationErrorResend",
    "workAsksSettled",
    "composerOverflow",
    "composerRow",
    "chatLook",
    "issueLinkBase",
    "sideChat",
    "queueTakeBackHotkey",
];

/// Keys a part sends back or puts in an editor as they are, by part: kept real wherever they sit
/// in it (with what they hold).
const PART_KEEPS: &[(&str, &[&str])] = &[
    // Which question is newest, where a jump lands, the picked filter.
    ("openQuestions", &["newest", "target", "question", "filter"]),
    ("terminalTail", &["readiness"]),
    // The reader's typed answers, which seed the fields whose text is sent.
    ("prompt", &["drafts", "tool"]),
    ("questionCard", &["drafts"]),
    ("asyncQuestions", &["draft"]),
    // What a terminal row's press sends back, a dialog's typed value and its picker's search,
    // the sign-in page and when it was seen.
    (
        "terminalNotice",
        &[
            "answer",
            "inputValue",
            "query",
            "input",
            "page",
            "detectedAt",
        ],
    ),
    // Its folder is what Open its folder opens; the button draws no path.
    ("gbotDesk", &["folder", "face", "colorHex"]),
    // The searches the reader types, and what a History row puts back in the chat box.
    ("transcriptSearch", &["query"]),
    ("sentHistory", &["query", "draft"]),
    ("filesLinks", &["query"]),
    // The Save to Markdown sheet's folder and name boxes.
    ("saveMarkdown", &["folder", "fileName"]),
    // The picks the option pills and menus send.
    ("selectedOptions", &["value"]),
    ("optionLabels", &["modeValue"]),
    ("runLocation", &["selected", "runLocation"]),
    ("accountPanel", &["policy", "provider"]),
    ("accountSwitchCard", &["provider"]),
    ("gbotCardStates", &["pauseOp"]),
    ("chiefWelcome", &["fill", "card"]),
    ("chatExtensionSlots", &["extension"]),
    ("coordinatorThreadsPanel", &["activeAt"]),
    ("workingCard", &["pills", "labelKind"]),
    ("nativeSwitch", &["family", "agentName"]),
    ("approvalPending", &["card"]),
    ("compactBeforeSend", &["choice"]),
    ("hostActions", &["hotkey", "group"]),
    ("announcement", &["politeness"]),
    ("ghostexSkills", &["name"]),
    ("chatPills", &["waiting", "count"]),
    ("composerChrome", &["stashBadge"]),
    ("readAloud", &["autoReadHeld"]),
    ("forkBranches", &["dot"]),
    ("agentTasksPanel", &["group"]),
    ("quietView", &["titleKind"]),
    ("boosts", &["category"]),
];

/// The document's parts outside [`UNDRAWN_PARTS`] masked through its wire shape.
fn mask_rest(document: &mut crate::document::Document) {
    let Ok(Value::Object(original)) = serde_json::to_value(&*document) else {
        return;
    };
    let mut masked = original.clone();
    let mut twins: Vec<(String, Value)> = Vec::new();
    for (name, entry) in masked.iter_mut() {
        if UNDRAWN_PARTS.contains(&name.as_str()) || kept_key(name) {
            continue;
        }
        let keep = PART_KEEPS
            .iter()
            .find(|(part, _)| part == name)
            .map_or(&[][..], |(_, keep)| *keep);
        match entry {
            Value::String(text) => {
                if let Cow::Owned(text_masked) = mask_chat_text(text) {
                    let real = std::mem::replace(text, text_masked);
                    twins.push((real_twin_key(name), Value::String(real)));
                }
            }
            _ => mask_value(entry, Some(name), keep),
        }
    }
    for (twin, real) in twins {
        masked.entry(twin).or_insert(real);
    }
    if masked == original {
        return;
    }
    if let Ok(read) = serde_json::from_value(Value::Object(masked.clone())) {
        *document = read;
        return;
    }
    // A masked value a typed part cannot read back (a word of a fixed list that is also a private
    // value): the parts are taken one at a time, and a part that cannot be read masked stays as
    // it is.
    let mut current = original;
    for (name, value) in masked {
        if current.get(&name) == Some(&value) {
            continue;
        }
        let mut next = current.clone();
        next.insert(name, value);
        if serde_json::from_value::<crate::document::Document>(Value::Object(next.clone())).is_ok()
        {
            current = next;
        }
    }
    if let Ok(read) = serde_json::from_value(Value::Object(current)) {
        *document = read;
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
                if keep.contains(&name.as_str()) {
                    continue;
                }
                // A kept name keeps its words; an object under it (an error card's `status`
                // with its label) is still walked.
                if kept_key(name) && !holds_objects(entry) {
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

/// An object, or a list holding one.
fn holds_objects(entry: &Value) -> bool {
    match entry {
        Value::Object(_) => true,
        Value::Array(items) => items.iter().any(holds_objects),
        _ => false,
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
/// from the front of the text and the end's from its back ([`mask_shortened`]); the flattened
/// `previewText` is built again from the masked runs.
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
            } else {
                // Not where the whole text has it: no words of it are drawn.
                run["text"] = Value::String(whole_mask(&text, &spans, style));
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

/// A shortened display's runs (start, gap, end): the runs that read as the front of `full_text`
/// take their part of its masks from there and the runs that read as its back from there. The
/// shortener adds a space or a line break beside its gap, which is let through. When any run with
/// words is neither front nor back, the whole shortened text is masked, gap included.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: a run that could not be placed used to be masked as text of
/// its own; the end of a key cut at the gap has no prefix the detector knows, so its tail half was
/// drawn as it is. Placing a run is now all or nothing, and nothing placed draws no words.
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
    let is_gap = |index: usize| runs[index].get("kind").and_then(Value::as_str) == Some("gap");
    // Where each placed run's words start in `full_text`, and the words (without the
    // shortener's own space or line break).
    let mut placed: Vec<Option<(usize, Range<usize>)>> = vec![None; runs.len()];
    let mut front = 0;
    let mut first_unplaced = runs.len();
    for (index, text) in texts.iter().enumerate() {
        if is_gap(index) {
            first_unplaced = index;
            break;
        }
        if full_text.get(front..front + text.len()) == Some(text.as_str()) {
            placed[index] = Some((front, 0..text.len()));
            front += text.len();
            continue;
        }
        let words = text.trim_end();
        if !words.is_empty() && full_text.get(front..front + words.len()) == Some(words) {
            placed[index] = Some((front, 0..words.len()));
            front += words.len();
        }
        first_unplaced = index + 1;
        break;
    }
    let mut back = full_text.len();
    for index in (first_unplaced..runs.len()).rev() {
        if is_gap(index) {
            break;
        }
        let text = &texts[index];
        if let Some(start) = back
            .checked_sub(text.len())
            .filter(|start| *start >= front && full_text.get(*start..back) == Some(text.as_str()))
        {
            placed[index] = Some((start, 0..text.len()));
            back = start;
            continue;
        }
        let words = text.trim_start();
        if let Some(start) = back
            .checked_sub(words.len())
            .filter(|start| *start >= front && !words.is_empty())
            .filter(|start| full_text.get(*start..back) == Some(words))
        {
            placed[index] = Some((start, text.len() - words.len()..text.len()));
        }
        break;
    }
    let aligned = (0..runs.len())
        .all(|index| placed[index].is_some() || is_gap(index) || texts[index].trim().is_empty());
    for (index, run) in runs.iter_mut().enumerate() {
        let text = &texts[index];
        let masked = if !aligned {
            Some(whole_mask(text, spans, style))
        } else {
            placed[index].clone().and_then(|(at, words)| {
                match mask_piece(spans, at, &text[words.clone()], style) {
                    Cow::Owned(masked) => Some(format!(
                        "{}{masked}{}",
                        &text[..words.start],
                        &text[words.end..]
                    )),
                    Cow::Borrowed(_) => None,
                }
            })
        };
        if let Some(masked) = masked {
            run["text"] = Value::String(masked);
        }
    }
}

/// `text` drawn as one mask, for a run whose place in the whole text is not known.
fn whole_mask(text: &str, spans: &[MaskSpan], style: MaskStyle) -> String {
    let Some(kind) = spans.first().map(|span| span.kind) else {
        return text.to_string();
    };
    if text.trim().is_empty() {
        return text.to_string();
    }
    apply_spans(
        text,
        &[MaskSpan {
            start: 0,
            end: text.len(),
            keep: 0,
            kind,
        }],
        style,
    )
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

/// A key whose strings no renderer draws as words ([`kept_key`]), so a selection is never cut out
/// of them.
pub fn is_kept_string_key(key: &str) -> bool {
    kept_key(key)
}

/// Keys whose strings are not drawn as words: ids, copy text, paths, links, kinds and styles.
fn kept_key(key: &str) -> bool {
    key == "id"
        || is_real_twin(key)
        || key.ends_with("Icon")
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
                // Fixed words a renderer compares or sends (`dialogAction`, a Reconnect action, a
                // card's stage and phase), never private text.
                | "action"
                | "actions"
                | "phase"
                | "stage"
                | "mode"
                | "selector"
                | "transport"
        )
}
