//! Moves what the reader typed on a Live page onto the page that replaces it, so a newer version
//! of a page never opens blank while the reader's answers sit on the old one.
//!
//! A draft (drafts.rs) lives on one page's record, and every publish makes a new page id with an
//! empty draft. Here gxserver carries the reader's own edits (picks that differ from the page's
//! prefill, notes and typed answers; never untouched Recommended picks) from an old page to its
//! replacement, matching each question by tag, then by key or title, then by the issue number in
//! its title (`#812`), so a Triage page that was renumbered still lands every note on its row.
//! Whatever finds no question on the new page goes into its "Anything else?" box, so no word is
//! dropped. The new page records `draftCarried` (where from, how many, and the draft it had
//! before) for the page's quiet Undo bar (theme.rs `PAGE_API`), and the old one `replacedBy` for
//! its Replaced banner. A draft that reaches the old page after it was replaced (a window left
//! open, an offline phone or laptop catching up) is forwarded the same way, newer edits winning.
//!
//! CDXC:SessionChat 2026-12-10 DECISION:
//! User approved Option F (Q1185 to Q1189) after losing every typed answer when a newer Triage page replaced the one they were answering: carry unsent edits across replacements and onto overlapping questions of a new page in the same chat, open the new page filled in with a quiet Undo bar, never retire a page that holds unsent typed answers (it stays in the Inbox), show a "Replaced" banner with "Open newest" inside an old page, refresh drafts when a page window comes back, and forward drafts that reach a replaced page (even after being offline) to its replacement.
//! CDXC:SessionChat 2026-12-10 WHY:
//! Only real edits move: the kit saves the whole form on the first click, Recommended picks included, so a value equal to the old page's prefill is the page's suggestion, not the reader's, and must not override the new page's updated recommendation.
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User, asked whether picks they cleared (kit/clear_picks.js, or one by one) should stay cleared when an agent sends a new version of the page (Q3795): "Yes, stay cleared", which was put to them for questions whose choices are the same; a new or changed question still comes with its Recommended pick. Extends the 2026-12-10 WHY above: a pick taken off is an edit too.

use std::path::Path;

use serde_json::{json, Map, Value};

use super::questions::{stored_page_questions, PageQuestion};
use super::store::{read_record, record_created_at, update_record};

/// The kit's answer values that are not a pick (kit.rs `SKIPPED`, `OTHER`, `LEGACY_OTHER`).
const SKIPPED: &str = "skipped";
const OTHER: &str = "Other";
const LEGACY_OTHER: &str = "Other / none of these";
/// The kit's free note box key (kit.rs `NOTES`), and a page that waits to be marked seen's.
const NOTES: &str = "Additional notes";
const SEEN_REPLY: &str = "reply";
/// What starts the lines carried into the notes box for questions the new page no longer asks.
const LEFTOVER_HEADING: &str = "From the earlier version of this page:";
/// How far back a page in the same chat can lend its draft to a new page that names the same
/// questions without replacing it.
const OVERLAP_MAX_AGE_DAYS: i64 = 7;
/// How many of the chat's most recent pages are looked at for that.
const OVERLAP_MAX_PAGES: usize = 40;
/// How many replacements a late draft follows to reach the newest page.
const FORWARD_MAX_HOPS: usize = 8;

/// One answer the reader really gave on a question.
#[derive(Clone, Debug, PartialEq)]
enum Answer {
    Picks(Vec<String>),
    Text(String),
    Menus(Value),
}

#[derive(Clone, Debug)]
struct Edit {
    tag: String,
    key: String,
    title: String,
    answer: Option<Answer>,
    note: Option<String>,
}

/// How a draft may land on the page it goes to.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// A replacement: fill what the reader has not answered on the new page yet.
    Replace,
    /// Questions of another page in the same chat that the new page asks too; strong matches only
    /// (tag or issue number), and the other page's free notes stay there.
    Overlap,
    /// A draft that reached the old page after it was replaced: its edits win.
    Forward,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn string_of(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// What the kit picks on its own when the page opens: the Recommended choice (the first one for a
/// single-pick question). Choices marked `picked` are read as edits, which only ever carries a
/// default the author set, never loses a reader's pick.
fn prefill(question: &PageQuestion) -> Vec<String> {
    let mut picks: Vec<String> = question
        .choices
        .iter()
        .filter(|choice| choice.recommended)
        .map(|choice| choice.value.clone())
        .collect();
    if !question.multiple {
        picks.truncate(1);
    }
    picks
}

fn picks_of(value: &Value) -> Vec<String> {
    let all: Vec<String> = match value {
        Value::String(one) => vec![one.clone()],
        Value::Array(many) => many
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    all.into_iter()
        .filter(|pick| pick != SKIPPED && pick != OTHER && pick != LEGACY_OTHER)
        .collect()
}

fn same_set(a: &[String], b: &[String]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort();
    b.sort();
    a == b
}

/// The reader's own edits in a kit draft, and its free notes (every key no question owns).
fn edits_in(kit: &Map<String, Value>, questions: &[PageQuestion]) -> (Vec<Edit>, Vec<String>) {
    let mut edits = Vec::new();
    let mut owned: Vec<String> = vec!["seen".to_string()];
    for question in questions {
        let note_key = format!("{} (note)", question.key);
        owned.push(question.key.clone());
        owned.push(note_key.clone());
        let note = string_of(kit.get(&note_key));
        let answer = match kit.get(&question.key) {
            None => None,
            Some(Value::String(text)) if text == SKIPPED => None,
            Some(Value::Object(menus)) => note
                .as_ref()
                .map(|_| Answer::Menus(Value::Object(menus.clone()))),
            Some(Value::String(text)) if question.choices.is_empty() => {
                Some(Answer::Text(text.trim().to_string())).filter(|_| !text.trim().is_empty())
            }
            Some(value) => {
                let picks = picks_of(value);
                (!picks.is_empty() && !same_set(&picks, &prefill(question)))
                    .then_some(Answer::Picks(picks))
            }
        };
        if answer.is_some() || note.is_some() {
            edits.push(Edit {
                tag: question.tag.trim().to_ascii_uppercase(),
                key: question.key.clone(),
                title: question.title.clone(),
                answer,
                note,
            });
        }
    }
    let notes = kit
        .iter()
        .filter(|(key, _)| !owned.iter().any(|own| own == *key))
        .filter_map(|(_, value)| string_of(Some(value)))
        .filter(|text| text != SKIPPED)
        .collect();
    (edits, notes)
}

/// The questions of a kit draft the reader changed: an answer that is not the page's suggestion, a
/// suggestion they cleared, or a note on one of the question's rows.
pub(super) fn own_answer_keys(kit: &Map<String, Value>, questions: &[PageQuestion]) -> Vec<String> {
    let edits = edits_in(kit, questions).0;
    questions
        .iter()
        .filter(|question| {
            let cleared = kit.get(&question.key).and_then(Value::as_str) == Some(SKIPPED)
                && has_suggestion(question);
            cleared
                || edits.iter().any(|edit| edit.key == question.key)
                || kit.iter().any(|(key, value)| {
                    *key != question.key
                        && super::cards::belongs_to(key, &question.key)
                        && string_of(Some(value)).is_some()
                })
        })
        .map(|question| question.key.clone())
        .collect()
}

/// Whether the question opens with a suggested pick.
pub(super) fn has_suggestion(question: &PageQuestion) -> bool {
    !prefill(question).is_empty()
}

/// The one issue number a title names (`#812 · Fix reconnect spinner`), if exactly one.
fn issue_of(title: &str) -> Option<String> {
    let mut found: Vec<String> = Vec::new();
    let bytes = title.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        if *byte != b'#' {
            continue;
        }
        let digits: String = title[at + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if !digits.is_empty() && !found.contains(&digits) {
            found.push(digits);
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

fn normal(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The question of the new page an edit belongs to: same tag, else (not for an overlap) same key
/// or title, else the same issue number when only one question of each page names it.
fn match_question(
    edit: &Edit,
    old_questions: &[PageQuestion],
    new_questions: &[PageQuestion],
    mode: Mode,
) -> Option<usize> {
    if !edit.tag.is_empty() {
        if let Some(at) = new_questions
            .iter()
            .position(|q| q.tag.trim().eq_ignore_ascii_case(&edit.tag))
        {
            return Some(at);
        }
    }
    if mode != Mode::Overlap {
        if let Some(at) = new_questions
            .iter()
            .position(|q| normal(&q.key) == normal(&edit.key))
            .or_else(|| {
                (!edit.title.trim().is_empty())
                    .then(|| {
                        new_questions
                            .iter()
                            .position(|q| normal(&q.title) == normal(&edit.title))
                    })
                    .flatten()
            })
        {
            return Some(at);
        }
    }
    let issue = issue_of(&edit.title)?;
    let unique = |questions: &[PageQuestion]| {
        let mut at = questions
            .iter()
            .enumerate()
            .filter(|(_, q)| issue_of(&q.title).as_deref() == Some(issue.as_str()))
            .map(|(at, _)| at);
        let first = at.next();
        first.filter(|_| at.next().is_none())
    };
    unique(old_questions)?;
    unique(new_questions)
}

/// Whether a question got a new tag, which is how an agent asks one anew (visual_guide.md, "One card
/// on its own"): the answer sent to the earlier one is no answer to it.
fn asked_anew(old_tag: &str, new_tag: &str) -> bool {
    let (old_tag, new_tag) = (old_tag.trim(), new_tag.trim());
    !old_tag.is_empty() && !new_tag.is_empty() && !old_tag.eq_ignore_ascii_case(new_tag)
}

/// The new page's question that a sent card of the old page belongs to.
fn same_question<'a>(
    old: &PageQuestion,
    old_questions: &[PageQuestion],
    new_questions: &'a [PageQuestion],
    mode: Mode,
) -> Option<&'a PageQuestion> {
    let edit = Edit {
        tag: old.tag.trim().to_ascii_uppercase(),
        key: old.key.clone(),
        title: old.title.clone(),
        answer: None,
        note: None,
    };
    match_question(&edit, old_questions, new_questions, mode)
        .map(|at| &new_questions[at])
        .filter(|question| !asked_anew(&old.tag, &question.tag))
}

/// The question of the page that replaces an earlier one that is still the same question.
pub(super) fn question_on_replacement<'a>(
    old: &PageQuestion,
    old_questions: &[PageQuestion],
    new_questions: &'a [PageQuestion],
) -> Option<&'a PageQuestion> {
    same_question(old, old_questions, new_questions, Mode::Replace)
}

fn describe(edit: &Edit, old_question: Option<&PageQuestion>) -> String {
    let label = |value: &str| {
        old_question
            .and_then(|q| q.choices.iter().find(|choice| choice.value == value))
            .map_or_else(|| value.to_string(), |choice| choice.label.clone())
    };
    let mut parts: Vec<String> = Vec::new();
    match &edit.answer {
        Some(Answer::Picks(picks)) => parts.push(
            picks
                .iter()
                .map(|p| label(p))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Some(Answer::Text(text)) => parts.push(text.clone()),
        Some(Answer::Menus(_)) | None => {}
    }
    if let Some(note) = &edit.note {
        parts.push(note.clone());
    }
    let name = if edit.title.trim().is_empty() {
        edit.key.as_str()
    } else {
        edit.title.trim()
    };
    format!("- {name}: {}", parts.join(" — "))
}

/// Whether the page lists the answer to `key` as the reader's own (kit/setup.js `touched`), so it is
/// not one the page opened with.
fn touched_by_reader(record: &Value, key: &str) -> bool {
    record
        .pointer("/draft/touched")
        .and_then(Value::as_array)
        .is_some_and(|touched| touched.iter().any(|own| own == key))
}

/// Whether two questions offer the same choices, in any order.
fn same_choices(a: &PageQuestion, b: &PageQuestion) -> bool {
    let values = |question: &PageQuestion| -> Vec<String> {
        question.choices.iter().map(|c| c.value.clone()).collect()
    };
    a.multiple == b.multiple && same_set(&values(a), &values(b))
}

/// The key of the new page's free note box, as the kit picks it (kit/setup.js `notesKey`).
pub(super) fn notes_key(record: &Value, questions: &[PageQuestion]) -> String {
    if record.get("awaitsSeen").and_then(Value::as_bool) == Some(true) {
        return SEEN_REPLY.to_string();
    }
    let mut key = NOTES.to_string();
    let mut copy = 2;
    while questions
        .iter()
        .any(|q| q.key == key || format!("{} (note)", q.key) == key)
    {
        key = format!("{NOTES} ({copy})");
        copy += 1;
    }
    key
}

/// Whether the page's record holds something the reader typed or picked and has not sent.
pub(crate) fn has_unsent_edits(gxserver_state_dir: &Path, id: &str) -> bool {
    let Some(record) = read_record(gxserver_state_dir, id) else {
        return false;
    };
    record_has_unsent_edits(gxserver_state_dir, id, &record)
}

pub(super) fn record_has_unsent_edits(gxserver_state_dir: &Path, id: &str, record: &Value) -> bool {
    if super::questions::answered_in(record) {
        return false;
    }
    // A replaced page handed its draft on (and forwards late ones), so its answers wait on the
    // replacement, not here.
    if record
        .get("replacedBy")
        .and_then(|by| by.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|by| super::store::page_exists(gxserver_state_dir, by))
    {
        return false;
    }
    // An answer that was taken back is the reader's to send again, whatever it says.
    if super::take_back::taken_back_at(record).is_some() {
        return true;
    }
    // A change request that could not be sent waits in the page's box.
    if super::change_send::unsent_words(record).is_some() {
        return true;
    }
    let Some(draft) = record.get("draft").and_then(Value::as_object) else {
        return false;
    };
    if draft.get("page").is_some_and(|page| !page.is_null())
        || draft
            .get("fields")
            .and_then(Value::as_object)
            .is_some_and(|fields| !fields.is_empty())
    {
        return true;
    }
    let questions = stored_page_questions(gxserver_state_dir, id).unwrap_or_default();
    // A card sent on its own is with the agent, unless the reader opened it again to change it.
    let (edits, notes) = edits_in(&super::cards::draft_left(record), &questions);
    edits
        .iter()
        .any(|edit| !super::cards::is_sent(record, &edit.key))
        || super::cards::has_unsent_change(record)
        || !notes.is_empty()
}

/// Carries the reader's draft from `from` onto `to`. Returns how many answers landed.
fn carry(gxserver_state_dir: &Path, from: &str, to: &str, mode: Mode) -> usize {
    let Some(old) = read_record(gxserver_state_dir, from) else {
        return 0;
    };
    if super::questions::answered_in(&old) {
        return 0;
    }
    let Some(old_draft) = old.get("draft").and_then(Value::as_object).cloned() else {
        return 0;
    };
    let old_questions = stored_page_questions(gxserver_state_dir, from).unwrap_or_default();
    let new_questions = stored_page_questions(gxserver_state_dir, to).unwrap_or_default();
    // Cards already sent on their own go along as sent (`carry_sent_cards`), never as answers still
    // to send.
    let old_kit = super::cards::draft_left(&old);
    let (edits, old_notes) = edits_in(&old_kit, &old_questions);
    let from_title = old
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Live page")
        .to_string();
    let old_edited_at = old.get("draftEditedAt").and_then(Value::as_u64);

    update_record(gxserver_state_dir, to, |record| {
        if super::questions::answered_in(record) {
            return None;
        }
        if mode == Mode::Forward {
            // An older copy of the old page's draft never replaces what the reader did here since.
            let here = record.get("draftEditedAt").and_then(Value::as_u64);
            if let (Some(old_at), Some(here)) = (old_edited_at, here) {
                if old_at <= here {
                    return None;
                }
            }
        }
        let own = mode == Mode::Overlap || holds_own_edits(record);
        let before = record.get("draft").cloned().unwrap_or(Value::Null);
        let mut draft = before.as_object().cloned().unwrap_or_default();
        let mut kit = draft
            .get("kit")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let (answered_here, _) = edits_in(&kit, &new_questions);
        let mut count = 0;
        let mut leftover: Vec<String> = Vec::new();
        let mut used: Vec<usize> = Vec::new();
        let mut landed: Vec<&str> = Vec::new();
        let mut answered: Vec<&str> = Vec::new();
        for edit in &edits {
            let old_question = old_questions.iter().find(|q| q.key == edit.key);
            let Some(at) = match_question(edit, &old_questions, &new_questions, mode)
                .filter(|at| !used.contains(at))
            else {
                if mode != Mode::Overlap {
                    leftover.push(describe(edit, old_question));
                }
                continue;
            };
            used.push(at);
            let question = &new_questions[at];
            if mode != Mode::Forward && answered_here.iter().any(|done| done.key == question.key) {
                continue;
            }
            let note_key = format!("{} (note)", question.key);
            let mut note = edit.note.clone();
            match &edit.answer {
                Some(Answer::Picks(picks)) if !question.choices.is_empty() => {
                    let valid: Vec<String> = picks
                        .iter()
                        .filter(|pick| question.choices.iter().any(|c| &c.value == *pick))
                        .cloned()
                        .collect();
                    if valid.is_empty() {
                        leftover.push(describe(edit, old_question));
                        continue;
                    }
                    kit.insert(
                        question.key.clone(),
                        if question.multiple {
                            json!(valid)
                        } else {
                            json!(valid[0])
                        },
                    );
                    answered.push(question.key.as_str());
                }
                Some(Answer::Text(text)) if question.choices.is_empty() => {
                    kit.insert(question.key.clone(), json!(text));
                    answered.push(question.key.as_str());
                }
                Some(Answer::Menus(menus)) if question.choices.is_empty() => {
                    kit.insert(question.key.clone(), menus.clone());
                    answered.push(question.key.as_str());
                }
                Some(Answer::Picks(_)) | Some(Answer::Text(_)) => {
                    // The question changed kind: what was given becomes its note.
                    let given = describe(
                        &Edit {
                            note: None,
                            ..edit.clone()
                        },
                        old_question,
                    );
                    let given = given
                        .split_once(": ")
                        .map_or(given.clone(), |(_, v)| v.to_string());
                    note = Some(match note {
                        Some(note) => format!("{given} — {note}"),
                        None => given,
                    });
                }
                Some(Answer::Menus(_)) | None => {}
            }
            if let Some(note) = note {
                if question.choices.is_empty() && !kit.contains_key(&question.key) {
                    kit.insert(question.key.clone(), json!(note));
                } else {
                    kit.insert(note_key, json!(note));
                }
            }
            // Whose answer it is on a shared page (kit/people.js) stays known.
            if let Some(from) = old_draft
                .get("taken")
                .and_then(|taken| taken.get(&edit.key))
            {
                draft.entry("taken").or_insert_with(|| json!({}))[&question.key] = from.clone();
            }
            landed.push(question.key.as_str());
            count += 1;
        }
        // A sent card the reader had open for a change stays open for it, also when the change went
        // back to the page's own suggestion, which `edits_in` leaves out.
        for old_question in old_questions.iter() {
            if mode == Mode::Overlap || !super::cards::is_reopened(&old, &old_question.key) {
                continue;
            }
            let Some(question) = same_question(old_question, &old_questions, &new_questions, mode)
            else {
                continue;
            };
            // An answer already waiting here (from another earlier page) is that change then.
            let here =
                mode != Mode::Forward && answered_here.iter().any(|done| done.key == question.key);
            if !here && !landed.contains(&question.key.as_str()) {
                let own = super::cards::own_answers(&old_kit, &old_question.key, &question.key);
                let fits = own.get(&question.key).is_none_or(|value| {
                    question.choices.is_empty()
                        || picks_of(value)
                            .iter()
                            .all(|pick| question.choices.iter().any(|c| &c.value == pick))
                });
                if !fits {
                    continue;
                }
                kit.extend(own);
            }
            let open = draft.entry("reopened").or_insert_with(|| json!([]));
            if let Some(open) = open.as_array_mut() {
                if !open.iter().any(|key| key == question.key.as_str()) {
                    open.push(json!(question.key));
                    count += 1;
                }
            }
        }
        // A pick the reader took off stays off where the question and its choices are the same.
        let mut cleared = 0;
        for old_question in old_questions.iter().filter(|_| mode != Mode::Overlap) {
            // Matched like an unsent answer: every version numbers its questions anew.
            let asked = Edit {
                tag: old_question.tag.trim().to_ascii_uppercase(),
                key: old_question.key.clone(),
                title: old_question.title.clone(),
                answer: None,
                note: None,
            };
            let Some(question) = match_question(&asked, &old_questions, &new_questions, mode)
                .map(|at| &new_questions[at])
                .filter(|question| {
                    // A tag can stay while what it asks is new.
                    normal(&old_question.title) == normal(&question.title)
                        && same_choices(old_question, question)
                })
                .filter(|question| !answered.contains(&question.key.as_str()))
            else {
                continue;
            };
            if !touched_by_reader(&old, &old_question.key)
                || super::cards::is_reopened(&old, &old_question.key)
                || super::cards::is_sent(record, &question.key)
                || (mode != Mode::Forward
                    && answered_here.iter().any(|done| done.key == question.key))
            {
                continue;
            }
            let here = kit.get(&question.key);
            if has_suggestion(old_question)
                && old_kit
                    .get(&old_question.key)
                    .is_some_and(|was| was == SKIPPED)
            {
                if here.is_some_and(|here| mode != Mode::Forward || here == SKIPPED) {
                    continue;
                }
                kit.insert(question.key.clone(), json!(SKIPPED));
                // The next version, or the Inbox's count, may read this before the page is opened.
                draft.entry("touched").or_insert_with(|| json!([]));
                if !landed.contains(&question.key.as_str()) {
                    landed.push(question.key.as_str());
                }
                cleared += 1;
            } else if mode == Mode::Forward && here.is_some_and(|here| here == SKIPPED) {
                // Picked again on the old page after it was handed on without the pick.
                let picks = old_kit
                    .get(&old_question.key)
                    .map(picks_of)
                    .unwrap_or_default();
                if !picks.is_empty() {
                    let pick = if question.multiple {
                        json!(picks)
                    } else {
                        json!(picks[0])
                    };
                    kit.insert(question.key.clone(), pick);
                    if !landed.contains(&question.key.as_str()) {
                        landed.push(question.key.as_str());
                        count += 1;
                    }
                }
            }
        }
        // Where this page already lists the reader's own answers (kit/setup.js `touched`), the
        // carried ones join it, or its count would leave them out.
        if let Some(touched) = draft.get_mut("touched").and_then(Value::as_array_mut) {
            for key in landed {
                if !touched.iter().any(|here| here == key) {
                    touched.push(json!(key));
                }
            }
        }
        // Free notes, and what found no question, go into the new page's note box.
        let mut carried_notes = String::new();
        if mode != Mode::Overlap {
            carried_notes = old_notes.join("\n\n");
            if !leftover.is_empty() {
                if !carried_notes.is_empty() {
                    carried_notes.push_str("\n\n");
                }
                carried_notes.push_str(LEFTOVER_HEADING);
                carried_notes.push('\n');
                carried_notes.push_str(&leftover.join("\n"));
            }
        }
        let previous_carried = record
            .get("draftCarried")
            .and_then(|carried| carried.get("notes"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if !carried_notes.is_empty() {
            let key = notes_key(record, &new_questions);
            let here = string_of(kit.get(&key)).unwrap_or_default();
            let merged = if here.is_empty()
                || (mode == Mode::Forward && previous_carried.as_deref() == Some(here.as_str()))
            {
                Some(carried_notes.clone())
            } else if here.contains(&carried_notes) {
                None
            } else {
                Some(format!("{here}\n\n{carried_notes}"))
            };
            if let Some(merged) = merged {
                kit.insert(key, json!(merged));
                count += 1;
            }
        }
        // The page's own saved state and its named fields outside the kit.
        if mode != Mode::Overlap {
            if let Some(page) = old_draft.get("page").filter(|page| !page.is_null()) {
                if mode == Mode::Forward || draft.get("page").is_none_or(Value::is_null) {
                    draft.insert("page".into(), page.clone());
                    count += 1;
                }
            }
            if let Some(fields) = old_draft.get("fields").and_then(Value::as_object) {
                let mut here = draft
                    .get("fields")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let mut moved = false;
                for (key, value) in fields {
                    if mode == Mode::Forward || !here.contains_key(key) {
                        here.insert(key.clone(), value.clone());
                        moved = true;
                    }
                }
                if moved {
                    draft.insert("fields".into(), Value::Object(here));
                    count += 1;
                }
            }
        }
        if count + cleared == 0 {
            return None;
        }
        // Small copies of pasted pictures, so the carried notes still show their thumbnails.
        if let Some(thumbs) = old_draft.get("thumbs").and_then(Value::as_object) {
            let mut here = draft
                .get("thumbs")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (key, value) in thumbs {
                here.entry(key.clone()).or_insert_with(|| value.clone());
            }
            draft.insert("thumbs".into(), Value::Object(here));
        }
        draft.insert("kit".into(), Value::Object(kit));
        let edited_at = record
            .get("draftEditedAt")
            .and_then(Value::as_u64)
            .map_or(now_ms(), |at| now_ms().max(at + 1));
        // Undo puts back what the page had before the first carry, never an in-between state.
        let undo_to = record
            .get("draftCarried")
            .and_then(|carried| carried.get("before"))
            .cloned()
            .unwrap_or(before);
        record["draft"] = Value::Object(draft);
        record["draftEditedAt"] = json!(edited_at);
        record["draftCarried"] = json!({
            "from": from,
            "fromTitle": from_title,
            "count": count,
            "cleared": cleared,
            "at": edited_at,
            "before": undo_to,
            "notes": carried_notes,
            "own": own,
        });
        Some(count + cleared)
    })
    .unwrap_or(0)
}

/// Keeps the cards the reader already sent on their own sent on the page that replaces theirs
/// (cards.rs), matched like the draft's answers.
fn carry_sent_cards(gxserver_state_dir: &Path, from: &str, to: &str) {
    let Some(old) = read_record(gxserver_state_dir, from) else {
        return;
    };
    let asked = old.get(super::card_pages::RECORD_KEY).is_some();
    if super::cards::sent_count(&old) == 0 && !asked && !super::cards::has_sent_words(&old) {
        return;
    }
    let old_questions = stored_page_questions(gxserver_state_dir, from).unwrap_or_default();
    let new_questions = stored_page_questions(gxserver_state_dir, to).unwrap_or_default();
    update_record(gxserver_state_dir, to, |record| {
        let same = |key: &str, tag: &str, title: &str| {
            let edit = Edit {
                tag: tag.to_ascii_uppercase(),
                key: key.to_string(),
                title: title.to_string(),
                answer: None,
                note: None,
            };
            match_question(&edit, &old_questions, &new_questions, Mode::Replace)
                .map(|at| &new_questions[at])
                .filter(|question| !asked_anew(tag, &question.tag))
                .map(|question| {
                    (
                        question.key.clone(),
                        question.tag.trim().to_string(),
                        question.title.clone(),
                    )
                })
        };
        let sent = super::cards::carry_sent(&old, record, same);
        let asked = super::card_pages::carry(from, &old, record, same);
        let words =
            super::cards::carry_sent_words(&old, record, &old_questions, &new_questions, same);
        (sent || asked || words).then_some(())
    });
}

/// Marks `old` replaced by `new`, for its Replaced banner and for forwarding late drafts.
fn note_replaced(gxserver_state_dir: &Path, old: &str, new: &str) {
    let title = read_record(gxserver_state_dir, new)
        .and_then(|record| {
            record
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Live page".to_string());
    let unsent = update_record(gxserver_state_dir, old, |record| {
        record["replacedBy"] = json!({"id": new, "title": title});
        let fields = record.as_object_mut()?;
        fields.remove("changeRequest");
        Some(fields.remove("changeUnsent"))
    });
    super::user_actions::forget_active_change_request(gxserver_state_dir, old, None);
    if let Some(words) = unsent.flatten() {
        super::change_send::add_unsent(gxserver_state_dir, new, old, words);
    }
}

/// Before `old` pages are retired because `newest` replaces them: their drafts move onto it and
/// each is marked replaced by it.
pub(super) fn carry_to_replacement(gxserver_state_dir: &Path, old: &[String], newest: &str) {
    for id in old {
        if id == newest || !super::store::is_page_id(id) {
            continue;
        }
        // A page already replaced handed its draft on then; later drafts follow that line.
        let replaced_elsewhere = read_record(gxserver_state_dir, id)
            .and_then(|record| {
                record
                    .get("replacedBy")?
                    .get("id")?
                    .as_str()
                    .map(str::to_string)
            })
            .is_some_and(|other| {
                other != newest && super::store::page_exists(gxserver_state_dir, &other)
            });
        if replaced_elsewhere {
            continue;
        }
        carry(gxserver_state_dir, id, newest, Mode::Replace);
        // From here on the old page takes no more cards, so the ones that go along are all of them.
        note_replaced(gxserver_state_dir, id, newest);
        carry_sent_cards(gxserver_state_dir, id, newest);
        super::take_back::carry(gxserver_state_dir, id, newest);
        super::outside_carry::carry(gxserver_state_dir, id, newest);
        discard_draft(gxserver_state_dir, id);
    }
}

/// Drops a page's unsent draft: after it moved to the replacement, or when the agent retires the
/// page with `ghostex page retire --discard-answers`.
///
/// CDXC:SessionChat 2026-12-17 WHY:
/// Issue #1751: replaced pages kept their full draft (and the `draftCarried` they had received), so `page retire` called them "Kept" forever while `show --replaces` said they were retired. The draft lives on the replacement now.
pub(super) fn discard_draft(gxserver_state_dir: &Path, id: &str) {
    update_record(gxserver_state_dir, id, |record| {
        let object = record.as_object_mut()?;
        let had = object.remove("draft").is_some() | object.remove("draftCarried").is_some();
        had.then_some(())
    });
}

/// A new page in a chat that asks some of the same questions (same tag or issue number) as
/// another unsent page of that chat opens with the reader's answers to them. `candidates` are the
/// chat's published pages, oldest first.
pub(super) fn carry_overlapping(gxserver_state_dir: &Path, candidates: &[String], newest: &str) {
    if stored_page_questions(gxserver_state_dir, newest)
        .is_none_or(|questions| questions.is_empty())
    {
        return;
    }
    let oldest_allowed = chrono::Utc::now() - chrono::Duration::days(OVERLAP_MAX_AGE_DAYS);
    for id in candidates.iter().rev().take(OVERLAP_MAX_PAGES) {
        if id == newest {
            continue;
        }
        let Some(record) = read_record(gxserver_state_dir, id) else {
            continue;
        };
        if record.get("replacedBy").is_some()
            || record_created_at(&record).is_none_or(|created| created < oldest_allowed)
            || !record_has_unsent_edits(gxserver_state_dir, id, &record)
        {
            continue;
        }
        carry(gxserver_state_dir, id, newest, Mode::Overlap);
    }
}

/// A draft just saved on `id`: when that page was replaced, the newest page in its line gets it
/// too, newer edits winning. Runs after every draft save, so a window left open on an old page
/// or an offline phone or laptop that catches up never strands what it typed.
pub(super) fn forward_late_draft(gxserver_state_dir: &Path, id: &str) {
    if let Some(target) = newest_replacement(gxserver_state_dir, id) {
        carry(gxserver_state_dir, id, &target, Mode::Forward);
    }
}

/// The newest page in the line of pages that replaced `id`, if any did.
pub(super) fn newest_replacement(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    let mut from = id.to_string();
    let mut target = None;
    for _ in 0..FORWARD_MAX_HOPS {
        let Some(next) = read_record(gxserver_state_dir, &from).and_then(|record| {
            record
                .get("replacedBy")?
                .get("id")?
                .as_str()
                .map(str::to_string)
        }) else {
            break;
        };
        if next == id {
            break;
        }
        target = Some(next.clone());
        from = next;
    }
    target
}

/// The page that takes the answers sent from `id`: the newest version of it when that one came right
/// after it, asks exactly the same and nobody has touched it, else `id` itself.
///
/// CDXC:LivePages 2026-12-30 WHY:
/// An open page learns that a newer version replaced it only when it looks again (up to 30 s, theme.rs `refresh`), and what it sends first waits out its Undo (held.rs). Answers sent in between settled the replaced page alone, so the user was asked the same thing again on the new one. Only the plain case moves along: being asked twice is better than losing something the user did on the new version, or answering a question with one other word for them.
pub(super) fn page_to_answer(gxserver_state_dir: &Path, id: &str) -> String {
    newest_replacement(gxserver_state_dir, id)
        .filter(|newest| takes_answers_of(gxserver_state_dir, id, newest))
        .unwrap_or_else(|| id.to_string())
}

/// Whether `newest` takes the answers sent from `id` ([`page_to_answer`]). Asked once more while the
/// answers are stored (answers.rs), as the reader may have done something there meanwhile.
pub(super) fn takes_answers_of(gxserver_state_dir: &Path, id: &str, newest: &str) -> bool {
    let read = |id| read_record(gxserver_state_dir, id);
    let (Some(old), Some(new)) = (read(id), read(newest)) else {
        return false;
    };
    let agent = |record: &Value| {
        let reply_to = super::store::reply_session_ref(record).map(str::to_string);
        (record["sessionRef"].clone(), reply_to)
    };
    if !is_untouched(&old)
        || !is_untouched(&new)
        || !new["retiredAt"].is_null()
        // What was done on a version in between can't be seen on the newest.
        || old["replacedBy"]["id"] != json!(newest)
        || holds_own_edits(&new)
        || agent(&old) != agent(&new)
    {
        return false;
    }
    let asked = asked_words(gxserver_state_dir, id);
    asked.is_some() && asked == asked_words(gxserver_state_dir, newest)
}

/// Whether nothing was sent from the page, asked of its agent or taken back, whole or in part.
fn is_untouched(record: &Value) -> bool {
    [
        "answeredAt",
        "outsideAnswers",
        "changeRequest",
        // Also of a request that ended without a new version.
        "changeIds",
        "changeUnsent",
        "withdrawn",
        super::cards::RECORD_KEY,
        super::cards::SEND_IDS,
        super::card_pages::RECORD_KEY,
        super::take_back::RECORD_KEY,
    ]
    .iter()
    .all(|field| record[*field].is_null())
        && !super::cards::has_sent_words(record)
}

/// Whether the page's draft holds more than what came over from the page it replaced: something
/// the reader changed or cleared here, also when a late draft of the old page joined it since.
fn holds_own_edits(record: &Value) -> bool {
    let (carried, edited_at) = (&record["draftCarried"], &record["draftEditedAt"]);
    carried["own"] == json!(true)
        || record[super::store::DRAFT_UNDATED] == json!(true)
        || if edited_at.is_null() {
            // Saved before `DRAFT_UNDATED` was noted.
            !record["draft"].is_null()
        } else {
            *edited_at != carried["at"]
        }
}

/// Everything the page's questions say, as written, without their tags: `tag="auto"` gets another
/// number with every version. `None` when it asks nothing, has choices elsewhere on the page, or
/// shows something in a question that its markup doesn't say.
fn asked_words(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    let html = super::store::read_page(gxserver_state_dir, id)?;
    let html = String::from_utf8_lossy(&html);
    let markup = super::markup::rendered_markup(&html);
    let elsewhere = ["<gx-pick", "data-pick", "data-choice"];
    if elsewhere
        .iter()
        .any(|choice| super::markup::find_ignoring_case(&markup, 0, choice).is_some())
    {
        return None;
    }
    // `rendered_markup` leaves these out, and the reader sees what is in them.
    let unread = ["textarea", "iframe", "script", "xmp"];
    if super::markup::tokens(super::questions::question_form(&html)).any(|token| {
        matches!(token, super::markup::Token::Start(tag) if unread.contains(&tag.name.as_str()))
    }) {
        return None;
    }
    let form = super::questions::question_form(&markup);
    let mut words = String::new();
    let mut copied = 0;
    for token in super::markup::tokens(form) {
        let super::markup::Token::Start(tag) = token else {
            continue;
        };
        if tag.name != "gx-question" {
            continue;
        }
        let attributes = super::autofix::parse_attributes(tag.head);
        if let Some(number) = attributes.iter().find(|attribute| attribute.name == "tag") {
            let head_at = tag.start + 1 + tag.name.len();
            words.push_str(&form[copied..head_at + number.value_start]);
            copied = head_at + number.value_end;
        }
    }
    words.push_str(&form[copied..]);
    (!words.trim().is_empty()).then_some(words)
}

/// What the page is told about a replacement and a carried draft (serve.rs and drafts.rs):
/// `replacedBy` `{id, title}` for its banner, `carried` `{count, cleared, fromTitle}` for its Undo bar
/// while the reader has not dismissed it.
pub(super) fn page_notices(record: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(replaced) = record.get("replacedBy").filter(|value| value.is_object()) {
        out.insert("replacedBy".into(), replaced.clone());
    }
    if let Some(carried) = record.get("draftCarried").and_then(Value::as_object) {
        if carried.get("seen").and_then(Value::as_bool) != Some(true) {
            out.insert(
                "carried".into(),
                json!({
                    "count": carried.get("count").cloned().unwrap_or(json!(0)),
                    "cleared": carried.get("cleared").cloned().unwrap_or(json!(0)),
                    "fromTitle": carried.get("fromTitle").cloned().unwrap_or(Value::Null),
                    "before": carried.get("before").cloned().unwrap_or(Value::Null),
                }),
            );
        }
    }
    out
}

/// The reader dismissed the Undo bar, or pressed Undo: it shows no more.
pub(super) fn note_carried_seen(gxserver_state_dir: &Path, id: &str) -> bool {
    update_record(gxserver_state_dir, id, |record| {
        let carried = record.get_mut("draftCarried")?.as_object_mut()?;
        carried.insert("seen".into(), json!(true));
        Some(())
    })
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1";
    const NEW: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa2";
    const NEWEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa3";

    fn page(dir: &Path, id: &str, tag: &str, path: &[&str], record: Value) {
        let choices: String = path
            .iter()
            .map(|choice| format!("<gx-choice>{choice}</gx-choice>"))
            .collect();
        let ask = |title: &str, choices: &str| {
            format!("<gx-question tag=\"{tag}{title}\" title=\"{title}\">{choices}</gx-question>")
        };
        let html = format!(
            "<gx-questions>{}{}{}</gx-questions>",
            ask(
                "Shed",
                "<gx-choice recommended>Green</gx-choice><gx-choice>White</gx-choice>"
            ),
            ask(
                "Path",
                &format!("<gx-choice recommended>Gravel</gx-choice>{choices}")
            ),
            ask(
                "Bench",
                "<gx-choice recommended>Tree</gx-choice><gx-choice>Pond</gx-choice>"
            ),
        );
        let pages = super::super::store::visual_pages_dir(dir);
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(pages.join(format!("{id}.html")), html).unwrap();
        std::fs::write(pages.join(format!("{id}.json")), record.to_string()).unwrap();
    }

    /// A cleared pick that came back would be sent as an answer the reader never gave. It stays
    /// cleared where the question and its choices are the same, also in the version after that,
    /// which nobody opened in between. A question with other choices, and one the reader only never
    /// touched, open with the page's pick.
    #[test]
    fn picks_the_reader_cleared_stay_cleared_in_every_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let draft = json!({"title": "Garden", "draftEditedAt": 5, "draft": {
            "kit": {"Shed": "skipped", "Path": "skipped", "Bench": "skipped"},
            "touched": ["Shed", "Path"],
        }});
        page(dir.path(), OLD, "Q1", &["Stone"], draft);
        page(
            dir.path(),
            NEW,
            "Q2",
            &["Stone", "Brick"],
            json!({"title": "Garden"}),
        );
        page(
            dir.path(),
            NEWEST,
            "Q3",
            &["Stone", "Brick"],
            json!({"title": "Garden"}),
        );

        carry_to_replacement(dir.path(), &[OLD.to_string()], NEW);
        let record = read_record(dir.path(), NEW).unwrap();
        assert_eq!(record["draft"]["kit"], json!({"Shed": "skipped"}));
        assert_eq!(record["draftCarried"]["count"], json!(0));
        assert_eq!(record["draftCarried"]["cleared"], json!(1));

        carry_to_replacement(dir.path(), &[NEW.to_string()], NEWEST);
        let record = read_record(dir.path(), NEWEST).unwrap();
        assert_eq!(record["draft"]["kit"], json!({"Shed": "skipped"}));
    }

    /// The kit saves its whole form at every change, so a window left open on the old page hands on
    /// the page's own picks too. Only one the reader made again there replaces a cleared pick.
    #[test]
    fn a_late_draft_brings_back_only_a_pick_the_reader_made_again() {
        let late = |touched: Value| {
            let dir = tempfile::tempdir().unwrap();
            let old = json!({"title": "Garden", "draftEditedAt": 9, "draft": {
                "kit": {"Shed": "Green", "Path": "Gravel", "Bench": "Tree", "Bench (note)": "Oak"},
                "touched": touched,
            }});
            let new = json!({"title": "Garden", "draftEditedAt": 5, "draft": {
                "kit": {"Shed": "skipped", "Path": "Gravel", "Bench": "Tree"},
                "touched": ["Shed"],
            }});
            page(dir.path(), OLD, "Q1", &["Stone"], old);
            page(dir.path(), NEW, "Q2", &["Stone"], new);
            note_replaced(dir.path(), OLD, NEW);
            forward_late_draft(dir.path(), OLD);
            let kit = read_record(dir.path(), NEW).unwrap()["draft"]["kit"].clone();
            assert_eq!(kit["Bench (note)"], json!("Oak"));
            kit["Shed"].clone()
        };
        assert_eq!(late(json!(["Bench"])), json!("skipped"));
        assert_eq!(late(json!(["Bench", "Shed"])), json!("Green"));
    }

    /// A cleared pick that also has a note on the same question ("None of these, use oak") stays
    /// cleared in the new version alongside its note, and a late re-pick of the recommended choice
    /// with a note restores both.
    #[test]
    fn a_cleared_pick_with_a_note_stays_cleared_and_late_repick_with_note_restores_both() {
        let dir = tempfile::tempdir().unwrap();
        let draft = json!({"title": "Garden", "draftEditedAt": 5, "draft": {
            "kit": {"Shed": "skipped", "Shed (note)": "Oak instead"},
            "touched": ["Shed"],
        }});
        page(dir.path(), OLD, "Q1", &["Stone"], draft);
        page(
            dir.path(),
            NEW,
            "Q2",
            &["Stone"],
            json!({"title": "Garden"}),
        );

        carry_to_replacement(dir.path(), &[OLD.to_string()], NEW);
        let record = read_record(dir.path(), NEW).unwrap();
        assert_eq!(
            record["draft"]["kit"],
            json!({"Shed": "skipped", "Shed (note)": "Oak instead"})
        );
        assert_eq!(record["draft"]["touched"], json!(["Shed"]));
        assert_eq!(record["draftCarried"]["count"], json!(1));
        assert_eq!(record["draftCarried"]["cleared"], json!(1));

        // Now the reader re-picks the recommended choice on the old page and changes the note.
        let dir = tempfile::tempdir().unwrap();
        let old = json!({"title": "Garden", "draftEditedAt": 9, "draft": {
            "kit": {"Shed": "Green", "Shed (note)": "Green fits", "Path": "Gravel", "Bench": "Tree"},
            "touched": ["Shed"],
        }});
        let new = json!({"title": "Garden", "draftEditedAt": 5, "draft": {
            "kit": {"Shed": "skipped", "Path": "Gravel", "Bench": "Tree"},
            "touched": ["Shed"],
        }});
        page(dir.path(), OLD, "Q1", &["Stone"], old);
        page(dir.path(), NEW, "Q2", &["Stone"], new);
        note_replaced(dir.path(), OLD, NEW);
        forward_late_draft(dir.path(), OLD);
        let record = read_record(dir.path(), NEW).unwrap();
        assert_eq!(record["draft"]["kit"]["Shed"], json!("Green"));
        assert_eq!(record["draft"]["kit"]["Shed (note)"], json!("Green fits"));
    }

    /// A question under the same tag that asks something else opens with its own suggestion.
    #[test]
    fn a_question_that_asks_something_else_is_not_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let ask = |id: &str, title: &str, record: Value| {
            page(dir.path(), id, "Q1", &[], record);
            let html = format!("<gx-questions><gx-question tag=\"Q1\" title=\"{title}\"><gx-choice recommended>Yes</gx-choice><gx-choice>No</gx-choice></gx-question></gx-questions>");
            let pages = super::super::store::visual_pages_dir(dir.path());
            std::fs::write(pages.join(format!("{id}.html")), html).unwrap();
        };
        let draft = json!({"kit": {"Paint it?": "skipped"}, "touched": ["Paint it?"]});
        ask(
            OLD,
            "Paint it?",
            json!({"draftEditedAt": 5, "draft": draft}),
        );
        ask(NEW, "Tear it down?", json!({"title": "Garden"}));
        carry_to_replacement(dir.path(), &[OLD.to_string()], NEW);
        assert!(read_record(dir.path(), NEW).unwrap().get("draft").is_none());
    }
}
