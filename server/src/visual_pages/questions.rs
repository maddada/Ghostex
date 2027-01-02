//! The questions a published page asks, read from its `<gx-questions>` markup the way the page's
//! question kit (`kit.rs`) reads it in the browser: each `<gx-question>`'s answer key (its `name`,
//! else its title, numbered when repeated), tag, kind and choices (each choice's `value`, else its
//! label without its `<small>` detail). gxserver's voice agent lists and answers them from here
//! (server/src/voice_agent/question_forms.rs), and the answers go through the page's own route.
//!
//! CDXC:SessionChat 2026-10-20 SEE-ALSO:
//! `question()` and `choice()` in kit.rs's script decide the same keys and values in the browser; change them together.

use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::SystemTime,
};

use super::markup::{elements, find_ignoring_case, rendered_markup, Element};
use super::store::{is_page_id, read_record_shared, visual_pages_dir};

/// One choice of a page question.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageChoice {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) recommended: bool,
}

/// One `<gx-question>` of a page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageQuestion {
    /// What the answers are keyed by.
    pub(crate) key: String,
    pub(crate) tag: String,
    pub(crate) title: String,
    pub(crate) multiple: bool,
    pub(crate) text: bool,
    pub(crate) choices: Vec<PageChoice>,
    /// Questions with the same word here are answered and sent together (cards.rs); empty for a
    /// question that stands on its own.
    pub(crate) together: String,
}

/// The questions read from one stored page, kept while its `<id>.html` keeps the length and
/// modification time it had when it was read.
struct CachedQuestions {
    len: u64,
    modified: Option<SystemTime>,
    /// When it was last asked for (a counter), so the least used goes first when the cache is full.
    used: u64,
    questions: Arc<Vec<PageQuestion>>,
    /// The page's own script sends answers (`ghostex.submit`), so it asks with no question kit.
    submits: bool,
}

#[derive(Default)]
struct QuestionsCache {
    pages: HashMap<String, CachedQuestions>,
    clock: u64,
}

/// More than the pages a computer keeps for the 90 days before they are deleted (store.rs
/// `PAGE_MAX_AGE`); each entry is only the parsed questions, a few hundred bytes.
const QUESTIONS_CACHE_LIMIT: usize = 4096;

fn questions_cache() -> &'static Mutex<QuestionsCache> {
    static CACHE: std::sync::OnceLock<Mutex<QuestionsCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The questions of the stored page `id` (empty for a page that asks nothing), `None` when its
/// `<id>.html` is not there. A page is read and parsed once per version of its file: a later call
/// costs a `stat`.
///
/// CDXC:SessionChat 2026-12-08 WHY:
/// The 10-second open-questions sweep, the Inbox, `readVisualPageSource` and the coordinator panels read every published page's whole HTML (inline images included, up to 8 MB) and parsed its questions on every call: about 330 MB read per sweep on the user's computer, held under a session's ledger lock, which stalled `sessionNeedsYou` for 6 to 13 s. A page's HTML only changes when it is published or refreshed (store.rs `write_page`, `replace_page_html`), each of which gives the file a new length or modification time, so the parse is kept per file version here instead.
pub(super) fn stored_page_questions(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<Arc<Vec<PageQuestion>>> {
    read_stored_page(gxserver_state_dir, id).map(|(questions, _)| questions)
}

/// Whether the stored page `id` asks something: it has questions, or a script of its own that sends
/// answers (`ghostex.submit`), as `ghostex show` decides `awaitsSeen` (show.rs
/// `page_question_tags`). `None` when it cannot be read.
pub(crate) fn stored_page_asks(gxserver_state_dir: &Path, id: &str) -> Option<bool> {
    read_stored_page(gxserver_state_dir, id)
        .map(|(questions, submits)| submits || !questions.is_empty())
}

/// Whether the stored page `id` offers to merge: a choice of one of its questions says so.
pub(super) fn stored_page_asks_to_merge(gxserver_state_dir: &Path, id: &str) -> bool {
    stored_page_questions(gxserver_state_dir, id).is_some_and(|questions| {
        questions
            .iter()
            .flat_map(|question| &question.choices)
            .any(|choice| ghostex_gx_chat_core::extras::row_asks::merges(&choice.label))
    })
}

fn read_stored_page(gxserver_state_dir: &Path, id: &str) -> Option<(Arc<Vec<PageQuestion>>, bool)> {
    if !is_page_id(id) {
        return None;
    }
    let path = visual_pages_dir(gxserver_state_dir).join(format!("{id}.html"));
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::NotFound {
                if let Ok(mut cache) = questions_cache().lock() {
                    cache.pages.remove(id);
                }
            }
            return None;
        }
    };
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    if let Ok(mut cache) = questions_cache().lock() {
        cache.clock += 1;
        let clock = cache.clock;
        if let Some(entry) = cache.pages.get_mut(id) {
            if entry.len == len && entry.modified == modified {
                entry.used = clock;
                return Some((Arc::clone(&entry.questions), entry.submits));
            }
        }
    }
    // Read after the stat: a file replaced in between is newer than the stamp kept with it, so the
    // next call reads it again rather than keeping an old parse.
    let bytes = fs::read(&path).ok()?;
    let (questions, submits) = {
        let html = String::from_utf8_lossy(&bytes);
        (
            Arc::new(parse_questions(&html)),
            html.contains("ghostex.submit("),
        )
    };
    drop(bytes);
    if let Ok(mut cache) = questions_cache().lock() {
        if cache.pages.len() >= QUESTIONS_CACHE_LIMIT && !cache.pages.contains_key(id) {
            let oldest = cache
                .pages
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                cache.pages.remove(&oldest);
            }
        }
        let used = cache.clock;
        cache.pages.insert(
            id.to_string(),
            CachedQuestions {
                len,
                modified,
                used,
                questions: Arc::clone(&questions),
                submits,
            },
        );
    }
    Some((questions, submits))
}

/// The title on a page's record ("Live page" when it has none), without reading its HTML.
pub(crate) fn page_title(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    let record = read_record_shared(gxserver_state_dir, id)?;
    Some(record_title(&record))
}

fn record_title(record: &serde_json::Value) -> String {
    record
        .get("title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Live page")
        .to_string()
}

/// A page's title and questions, when it is a page gxserver published.
pub(crate) fn page_questions(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<(String, Vec<PageQuestion>)> {
    let record = read_record_shared(gxserver_state_dir, id)?;
    let questions = stored_page_questions(gxserver_state_dir, id)?;
    Some((record_title(&record), questions.as_ref().clone()))
}

/// The question tags a page's `<gx-questions>` markup asks (`Q12`), uppercased, in order.
pub(crate) fn page_tags(html: &str) -> Vec<String> {
    tags_of(&parse_questions(html))
}

/// Checked variant of [`stored_page_tags`]: returns `None` when `<id>.html` cannot be statted or
/// read, and `Some(Vec::new())` when the page HTML was read successfully and asks no questions.
pub(crate) fn stored_page_tags_checked(gxserver_state_dir: &Path, id: &str) -> Option<Vec<String>> {
    stored_page_questions(gxserver_state_dir, id).map(|questions| tags_of(&questions))
}

/// [`page_tags`] of the stored page `id`, read through [`stored_page_questions`]; empty when it
/// has no HTML.
pub(crate) fn stored_page_tags(gxserver_state_dir: &Path, id: &str) -> Vec<String> {
    stored_page_tags_checked(gxserver_state_dir, id).unwrap_or_default()
}

pub(super) fn tags_of(questions: &[PageQuestion]) -> Vec<String> {
    let mut tags: Vec<String> = questions
        .iter()
        .map(|question| question.tag.trim().to_ascii_uppercase())
        .filter(|tag| {
            tag.strip_prefix('Q').is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            })
        })
        .collect();
    tags.dedup();
    tags
}

/// Whether a question on the page still has no answer in the reader's draft: its kit writes every
/// question's key into the draft (`collect()` in kit/setup.js), as `"skipped"` while a question has no
/// pick and no text, so a key that is missing or skipped is a question left. False once the page
/// was sent, and for a page with no questions unless it waits to be marked seen. The desktop's page window reads it for the dot on a
/// hidden page's tab in the chat header (apps/desktop/src/app/visual_page_hidden.rs).
///
/// Takes the page's record already read and its questions (`None` when its HTML is not there).
pub(crate) fn questions_left_in(
    record: &serde_json::Value,
    questions: Option<&[PageQuestion]>,
) -> bool {
    if answered_in(record) {
        return false;
    }
    // A page that asks nothing but waits to be marked seen (publish.rs) is left until it is.
    if record
        .get("awaitsSeen")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let Some(questions) = questions else {
        return false;
    };
    let draft = draft_kit(record);
    questions.iter().any(|question| {
        !super::cards::is_sent(record, &question.key)
            && match draft.and_then(|draft| draft.get(&question.key)) {
                None => true,
                Some(serde_json::Value::String(value)) => value == "skipped",
                Some(_) => false,
            }
    })
}

/// What the reader's draft holds for the page's kit (`draft.kit` on the record).
fn draft_kit(record: &serde_json::Value) -> Option<&serde_json::Value> {
    record.get("draft")?.get("kit")
}

/// How many of the page's questions the reader's draft answers, and how many it asks:
/// `(answered, total)`, a question counting as answered once its key in the draft has a pick or
/// text (anything but missing or `"skipped"`, as `questions_left_in` reads it) and the reader
/// touched it or one after it: the kit saves the whole form on the first change, its suggested
/// picks included, and lists the reader's own answers in `draft.touched` (kit/setup.js; for a draft
/// without the list, from an older page, they are the ones that differ from the page's
/// suggestions, `draft_carry::own_answer_keys`). `None` for a page
/// with no questions or one gxserver does not have. A draft answered on the page but not sent
/// yet counts; once the page is sent every question counts as answered.
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// User, of a page row in the dock: "also show (10/16 answered) or (14 questions) next to the
/// page name to know how many i need to answer" (gx-chat-core work_cards/questions.rs `page_count`).
///
/// CDXC:SessionChat 2026-12-24 SEE-ALSO: suggested picks below the last touched question do not
/// count, as in the page's own count (the DECISIONs on kit/setup.js `countText`), or the page's
/// pill would read "22/22" beside its "1 answered · 21 suggested".
pub(crate) fn page_question_counts(gxserver_state_dir: &Path, id: &str) -> Option<(usize, usize)> {
    let record = read_record_shared(gxserver_state_dir, id)?;
    let questions = stored_page_questions(gxserver_state_dir, id)?;
    question_counts_in(&record, &questions)
}

/// [`page_question_counts`] from a record already read and the page's questions.
pub(crate) fn question_counts_in(
    record: &serde_json::Value,
    questions: &[PageQuestion],
) -> Option<(usize, usize)> {
    if questions.is_empty() {
        return None;
    }
    if answered_in(record) {
        return Some((questions.len(), questions.len()));
    }
    let draft = draft_kit(record);
    let touched = record
        .get("draft")
        .and_then(|draft| draft.get("touched"))
        .and_then(serde_json::Value::as_array);
    let own: Vec<String> = match touched {
        Some(keys) => keys
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_string)
            .collect(),
        None => draft
            .and_then(serde_json::Value::as_object)
            .map(|kit| super::draft_carry::own_answer_keys(kit, questions))
            .unwrap_or_default(),
    };
    // How far down the page the reader got: the questions up to the last one they touched or sent.
    let reached = questions
        .iter()
        .rposition(|question| {
            own.contains(&question.key) || super::cards::is_sent(record, &question.key)
        })
        .map_or(0, |last| last + 1);
    let answered = questions[..reached]
        .iter()
        .filter(|question| {
            super::cards::is_sent(record, &question.key)
                || match draft.and_then(|draft| draft.get(&question.key)) {
                    // A draft carried from an earlier version holds only the reader's own
                    // answers; the page keeps its suggestions for the rest.
                    None => super::draft_carry::has_suggestion(question),
                    Some(serde_json::Value::String(value)) => value != "skipped",
                    Some(_) => true,
                }
        })
        .count();
    Some((answered, questions.len()))
}

/// Whether the page's answers were already sent (they may still wait in the session's queue), also
/// once the page is deleted.
pub(crate) fn page_answered(gxserver_state_dir: &Path, id: &str) -> bool {
    super::gone::record_or_note(gxserver_state_dir, id).is_some_and(|record| answered_in(&record))
}

/// Whether the page still stands in the user's Inbox: one with questions until it is answered, one
/// that asks nothing until it is marked Seen (which also sets `answeredAt`).
pub(crate) fn page_waits(gxserver_state_dir: &Path, id: &str) -> bool {
    super::store::read_record_shared(gxserver_state_dir, id).is_some_and(|record| {
        !answered_in(&record)
            && record.get("retiredAt").is_none()
            && (record["awaitsSeen"] == true
                || !stored_page_tags(gxserver_state_dir, id).is_empty())
    })
}

/// [`page_answered`] of a record already read.
pub(crate) fn answered_in(record: &serde_json::Value) -> bool {
    record.get("answeredAt").is_some_and(|at| !at.is_null())
}

/// What the quote of a pointed-at Live page and `ghostex question show` say of a page: its title,
/// when it was published, the file it came from, its questions and the answers sent from it.
pub(crate) struct PageOverview {
    pub(crate) title: String,
    /// RFC 3339, from the page's record.
    pub(crate) created_at: Option<String>,
    pub(crate) source_path: Option<String>,
    pub(crate) answered_at: Option<String>,
    pub(crate) retired_at: Option<String>,
    pub(crate) questions: Vec<PageQuestion>,
    /// The answers sent from the page, by question key (`Null` until sent).
    pub(crate) answers: serde_json::Value,
}

/// The [`PageOverview`] of a page gxserver published; `None` for one it does not have.
pub(crate) fn page_overview(gxserver_state_dir: &Path, id: &str) -> Option<PageOverview> {
    let record = read_record_shared(gxserver_state_dir, id)?;
    let text = |key: &str| {
        record
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (title, questions) = page_questions(gxserver_state_dir, id).unwrap_or_else(|| {
        (
            text("title").unwrap_or_else(|| "Live page".into()),
            Vec::new(),
        )
    });
    Some(PageOverview {
        title,
        created_at: text("createdAt"),
        source_path: text("sourcePath"),
        answered_at: text("answeredAt"),
        retired_at: text("retiredAt"),
        questions,
        answers: record
            .get("answers")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    })
}

pub(super) fn parse_questions(html: &str) -> Vec<PageQuestion> {
    let markup = rendered_markup(html);
    let mut questions = read_questions(question_form(&markup));
    // Rows are read from the whole page, as the kit's `rowNodes` reads the whole document.
    add_row_choices(&mut questions, &page_rows(&markup));
    questions
}

/// The page's questions with only the `<gx-choice>` lines the author wrote, no rows added: what
/// `ghostex visual check` judges a question's own list by (ghostex_cli/visual_choice_mix.rs).
pub(crate) fn written_questions(html: &str) -> Vec<PageQuestion> {
    read_questions(question_form(&rendered_markup(html)))
}

/// What is inside the page's first `<gx-questions>` (to its own closing tag, else the end), the one
/// element the kit's `init()` turns into the form and reads `<gx-question>`s from; empty when the
/// page has none. A `<gx-question>` outside it is never asked in the browser, so it is not here.
pub(crate) fn question_form(markup: &str) -> &str {
    elements(markup, "gx-questions")
        .into_iter()
        .next()
        .map_or("", |form| form.inner)
}

/// [`written_questions`] of markup [`rendered_markup`] already cleaned.
fn read_questions(markup: &str) -> Vec<PageQuestion> {
    let mut questions = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for Element { head, inner: body } in elements(markup, "gx-question") {
        let title = decode(attribute(head, "title").unwrap_or_default().trim());
        let mut key = decode(attribute(head, "name").unwrap_or_default().trim());
        if key.is_empty() {
            key = if title.is_empty() {
                format!("Question {}", questions.len() + 1)
            } else {
                title.clone()
            };
        }
        let base = key.clone();
        let mut copy = 2;
        while used.contains(&key) {
            key = format!("{base} ({copy})");
            copy += 1;
        }
        used.push(key.clone());
        // A menus question (kit.rs `question`) has no choices to list either: its answer is the
        // value of each of its named menus.
        let text = attribute(head, "type").is_some_and(|kind| {
            kind.eq_ignore_ascii_case("text") || kind.eq_ignore_ascii_case("menus")
        });
        questions.push(PageQuestion {
            key,
            tag: decode(attribute(head, "tag").unwrap_or_default().trim()),
            title,
            multiple: has_attribute(head, "multiple"),
            text,
            together: decode(attribute(head, "together").unwrap_or_default().trim()),
            choices: if text {
                Vec::new()
            } else {
                parse_choices(body)
            },
        });
    }
    questions
}

/// One pickable row of a page (`<gx-pick value>` or an element with `data-pick`), as the kit's
/// `rowNodes` / `rowAsks` / `rowValue` / `rowLabel` read it.
#[derive(Debug)]
struct PageRow {
    asked: String,
    value: String,
    label: String,
    recommended: bool,
}

/// Each row becomes a choice of the question it names (by key, title or tag) unless the question
/// lists it already, and the question's choices go in the rows' order with the others after them,
/// as the kit's `addRowChoices` and `inVariantOrder` do in the browser.
fn add_row_choices(questions: &mut [PageQuestion], rows: &[PageRow]) {
    for question in questions.iter_mut().filter(|question| !question.text) {
        let mine: Vec<&PageRow> = rows
            .iter()
            .filter(|row| {
                row.asked == question.key
                    || row.asked == question.title
                    || (!question.tag.is_empty() && row.asked == question.tag)
            })
            .collect();
        if mine.is_empty() {
            continue;
        }
        let mut ordered = Vec::with_capacity(question.choices.len() + mine.len());
        for row in &mine {
            let written = question.choices.iter().position(|choice| {
                choice.value == row.value || choice.label == row.label || choice.label == row.value
            });
            ordered.push(match written {
                Some(index) => question.choices.remove(index),
                None => PageChoice {
                    label: row.label.clone(),
                    value: row.value.clone(),
                    recommended: row.recommended,
                },
            });
        }
        ordered.append(&mut question.choices);
        question.choices = ordered;
    }
}

/// The page's rows, read with a small tag scanner that follows which `data-question` each row sits
/// under; rows inside a `<gx-question>`, inside another row, or in raw-text elements are skipped.
fn page_rows(html: &str) -> Vec<PageRow> {
    const VOID: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source",
        "track", "wbr",
    ];
    const RAW: &[&str] = &["script", "style", "textarea", "pre", "template", "title"];
    // Open elements: tag name, the data-question they carry, and whether they are a row.
    let mut open: Vec<(String, Option<String>, bool)> = Vec::new();
    let mut rows = Vec::new();
    let mut at = 0;
    while let Some(lt) = html[at..].find('<').map(|found| at + found) {
        if html[lt..].starts_with("<!--") {
            at = html[lt..]
                .find("-->")
                .map_or(html.len(), |end| lt + end + 3);
            continue;
        }
        let Some(gt) = html[lt..].find('>').map(|found| lt + found) else {
            break;
        };
        let tag = &html[lt + 1..gt];
        at = gt + 1;
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_ascii_lowercase();
            if let Some(index) = open.iter().rposition(|(open_name, ..)| *open_name == name) {
                open.truncate(index);
            }
            continue;
        }
        let name: String = tag
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        if RAW.contains(&name.as_str()) {
            at = find_ignoring_case(html, at, &format!("</{name}")).unwrap_or(html.len());
            continue;
        }
        let head = &tag[name.len()..];
        let is_row = name == "gx-pick" || has_attribute(head, "data-pick");
        let inside = open
            .iter()
            .any(|(open_name, _, row)| *row || open_name == "gx-question");
        if is_row && !inside {
            let asked = attribute(head, "question")
                .or_else(|| attribute(head, "data-question"))
                .or_else(|| open.iter().rev().find_map(|(_, asked, _)| asked.clone()))
                .map(|asked| decode(asked.trim()))
                .unwrap_or_default();
            let label = row_label(&html[at..]);
            let value = decode(
                if name == "gx-pick" {
                    attribute(head, "value")
                } else {
                    attribute(head, "data-pick")
                }
                .unwrap_or_default()
                .trim(),
            );
            if !asked.is_empty() {
                rows.push(PageRow {
                    asked,
                    value: if value.is_empty() {
                        label.clone()
                    } else {
                        value
                    },
                    label,
                    recommended: has_attribute(head, "recommended")
                        || has_attribute(head, "data-recommended"),
                });
            }
        }
        if !VOID.contains(&name.as_str()) && !tag.trim_end().ends_with('/') {
            open.push((name, attribute(head, "data-question"), is_row));
        }
    }
    rows
}

/// A row's label: its first heading when the row starts with one, else its text (80 characters).
fn row_label(after_start: &str) -> String {
    let trimmed = after_start.trim_start();
    let heading = trimmed.len() > 3
        && trimmed.as_bytes()[0] == b'<'
        && matches!(trimmed.as_bytes()[1], b'h' | b'H')
        && (b'1'..=b'6').contains(&trimmed.as_bytes()[2]);
    if heading {
        let level = &trimmed[1..3].to_ascii_lowercase();
        if let Some(end) = find_ignoring_case(trimmed, 0, &format!("</{level}")) {
            let inner = trimmed[..end]
                .find('>')
                .map_or("", |gt| &trimmed[gt + 1..end]);
            return label_text(inner);
        }
    }
    let text = label_text(&after_start[..after_start.floor_char_boundary(4000)]);
    if text.chars().count() > 80 {
        text.chars().take(79).collect::<String>() + "\u{2026}"
    } else {
        text
    }
}

fn parse_choices(body: &str) -> Vec<PageChoice> {
    let mut choices = Vec::new();
    for Element { head, inner } in elements(body, "gx-choice") {
        let label = label_text(inner);
        let value = decode(attribute(head, "value").unwrap_or_default().trim());
        choices.push(PageChoice {
            value: if value.is_empty() {
                label.clone()
            } else {
                value
            },
            label,
            recommended: has_attribute(head, "recommended"),
        });
    }
    choices
}

/// The choice's text the kit shows as its label: its content without `<small>` details or tags,
/// whitespace collapsed.
pub(super) fn label_text(inner: &str) -> String {
    let mut text = String::new();
    let mut rest = inner;
    while let Some(at) = rest.find("<small") {
        text.push_str(&rest[..at]);
        rest = rest[at..]
            .find("</small>")
            .map_or("", |end| &rest[at + end + "</small>".len()..]);
    }
    text.push_str(rest);
    let mut plain = String::new();
    let mut in_tag = false;
    for character in text.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => plain.push(character),
            _ => {}
        }
    }
    decode(&plain.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn decode(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// An attribute's value in a start tag's text (`tag="Q1"` or `tag='Q1'`).
pub(super) fn attribute(head: &str, name: &str) -> Option<String> {
    let mut search = head;
    while let Some(at) = search.find(name) {
        let before = search[..at].chars().next_back();
        let after = search[at + name.len()..].trim_start();
        search = &search[at + name.len()..];
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let Some(value) = after.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value
            .chars()
            .next()
            .filter(|quote| *quote == '"' || *quote == '\'')?;
        let value = &value[1..];
        return Some(value[..value.find(quote)?].to_string());
    }
    None
}

/// Whether a start tag carries a bare or valued attribute.
fn has_attribute(head: &str, name: &str) -> bool {
    head.split(|character: char| character.is_whitespace())
        .any(|word| word == name || word.starts_with(&format!("{name}=")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE: &str = "<gx-questions>\
        <gx-question name=\"a\" title=\"A\"><gx-choice value=\"x\" recommended>X</gx-choice><gx-choice value=\"y\">Y</gx-choice></gx-question>\
        <gx-question name=\"b\" title=\"B\"><gx-choice value=\"x\" recommended>X</gx-choice><gx-choice value=\"y\">Y</gx-choice></gx-question>\
        <gx-question name=\"c\" title=\"C\"><gx-choice value=\"x\" recommended>X</gx-choice><gx-choice value=\"y\">Y</gx-choice></gx-question>\
        <gx-question name=\"d\" title=\"D\"><gx-choice value=\"x\" recommended>X</gx-choice><gx-choice value=\"y\">Y</gx-choice></gx-question>\
        </gx-questions>";

    /// Suggested picks count only up to the last question the reader touched.
    #[test]
    fn suggested_picks_count_once_the_reader_went_past_them() {
        let questions = parse_questions(PAGE);
        let count = |draft: serde_json::Value| {
            question_counts_in(&json!({ "draft": draft }), &questions).expect("counts")
        };
        let kept = json!({ "a": "x", "b": "x", "c": "x", "d": "x" });
        assert_eq!(count(json!({ "kit": kept, "touched": [] })), (0, 4));
        assert_eq!(count(json!({ "kit": kept, "touched": ["a"] })), (1, 4));
        assert_eq!(count(json!({ "kit": kept, "touched": ["c"] })), (3, 4));
        let blank = json!({ "a": "x", "b": "skipped", "c": "y", "d": "x" });
        assert_eq!(count(json!({ "kit": blank, "touched": ["c"] })), (2, 4));

        // A draft saved before the page listed the touched questions.
        assert_eq!(count(json!({ "kit": kept })), (0, 4));
        let mut noted = kept.clone();
        noted["b (note)"] = json!("why?");
        assert_eq!(count(json!({ "kit": noted })), (2, 4));
        let mut row_noted = kept.clone();
        row_noted["b \u{b7} x (note)"] = json!("why?");
        assert_eq!(count(json!({ "kit": row_noted })), (2, 4));
        let mut cleared = kept.clone();
        cleared["b"] = json!("skipped");
        assert_eq!(count(json!({ "kit": cleared })), (1, 4));

        // One carried from an earlier version holds only the reader's own answers.
        assert_eq!(count(json!({ "kit": { "c": "y" } })), (3, 4));
    }
}
