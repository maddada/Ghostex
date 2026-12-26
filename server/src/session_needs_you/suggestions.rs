//! An agent's suggestion on its way into the Inbox (`ghostex needs-you suggest`): its type, how
//! many a thread may send for one task, and the same thing said twice.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of a prompt that has agents complain when they finish a task: "I like this prompt in this
//! image. Please, let's do it, but as suggestions ... the worker threads can ... just directly send
//! those suggestions or optimizations, as we said, those complaints, to the inbox of the user so he
//! can just action on them very quickly." A thread sends at most two for a task, straight to its
//! coordinator's Inbox and without waking the coordinator; the same thing from several threads is
//! one card that says how often it came up; one the user dismissed is not sent again; and nothing
//! starts until the user presses Do it (no nightly run).
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! Two threads never word the same thing alike, and a rule loose enough to join them on its own
//! would also hide a different suggestion the user never saw. So only the same words join by
//! themselves; anything near is shown to the agent, which says whether it is the same (`--same
//! S12`) or not (`--new`).

use std::collections::BTreeSet;

use ghostex_gx_protocol::suggestion_types;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::api::{bad, changed, session_of};
use super::store::{self, NeedsYouRecord, StatusNote};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

const MOST_PER_TASK: usize = 2;
/// One line in the Inbox.
const MAX_TITLE_CHARS: usize = 90;
const HANDLED_KEEP: usize = 200;
/// One the user answered is being worked on: it stays away this long, then it may be back for real.
const ANSWERED_QUIET_DAYS: i64 = 14;
/// How many near ones the agent is shown.
const NEAR_SHOWN: usize = 3;

/// One thread that sent a suggestion.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Report {
    /// `<project>:<session>`.
    pub(crate) session: String,
    pub(crate) name: String,
    /// The work item it was on, empty for none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) item: String,
    pub(crate) at: String,
}

/// A suggestion the user is done with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Handled {
    pub(crate) id: String,
    pub(crate) title: String,
    /// The file and command names its text held, which find it again in other words.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) names: BTreeSet<String>,
    /// Do it or a reply, else dismissed.
    pub(crate) answered: bool,
    pub(crate) at: String,
}

impl Handled {
    fn of(note: &StatusNote, answered: bool, at: &str) -> Self {
        Self {
            id: note.id.clone(),
            title: note.plain_title().to_string(),
            names: names_in(&format!("{} {}", note.title, note.detail))
                .into_iter()
                .take(12)
                .collect(),
            answered,
            at: at.to_string(),
        }
    }

    pub(super) fn dismissed(note: &StatusNote, at: &str) -> Self {
        Self::of(note, false, at)
    }

    pub(super) fn answered(note: &StatusNote, at: &str) -> Self {
        Self::of(note, true, at)
    }

    fn stays_away(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        !self.answered
            || chrono::DateTime::parse_from_rfc3339(&self.at)
                .is_ok_and(|at| now.signed_duration_since(at).num_days() < ANSWERED_QUIET_DAYS)
    }
}

impl StatusNote {
    /// The suggestion's words without its type (or "Suggestion:") in front.
    pub(crate) fn plain_title(&self) -> &str {
        suggestion_types::plain_title(&self.title, &self.suggestion_type)
    }
}

impl NeedsYouRecord {
    pub(super) fn keep_handled(&mut self, handled: Handled) {
        self.forget_handled(&handled.id.clone());
        self.handled_suggestions.push(handled);
        let extra = self.handled_suggestions.len().saturating_sub(HANDLED_KEEP);
        self.handled_suggestions.drain(..extra);
    }

    pub(super) fn forget_handled(&mut self, id: &str) {
        self.handled_suggestions
            .retain(|handled| !handled.id.eq_ignore_ascii_case(id));
    }
}

/// The words a title is about: no filler, no plural or verb ending.
fn words_in(text: &str) -> BTreeSet<String> {
    const FILLER: [&str; 32] = [
        "a", "an", "the", "is", "are", "was", "be", "of", "to", "in", "on", "at", "for", "from",
        "with", "and", "or", "it", "its", "that", "this", "when", "then", "still", "always", "has",
        "have", "by", "as", "every", "all", "you",
    ];
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !FILLER.contains(word))
        .map(|word| {
            let cut = ["ing", "ed", "es", "s"]
                .iter()
                .find_map(|end| word.strip_suffix(end).filter(|stem| stem.len() >= 3))
                .unwrap_or(word);
            cut.strip_suffix('e').unwrap_or(cut).to_string()
        })
        .collect()
}

/// The file, function and setting names in a text (`notice.test.tsx`, `add_card`, `chatTabQueues`).
fn names_in(text: &str) -> BTreeSet<String> {
    text.split(|c: char| c.is_whitespace() || "`\"'()[]<>,;".contains(c))
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .filter(|word| {
            let inner = word.chars().skip(1).any(|c| matches!(c, '.' | '_'));
            let humps = word
                .chars()
                .zip(word.chars().skip(1))
                .any(|(left, right)| left.is_lowercase() && right.is_uppercase());
            word.len() >= 6 && word.chars().any(char::is_alphabetic) && (inner || humps)
        })
        .map(str::to_lowercase)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Likeness {
    Same,
    Near,
    Other,
}

fn likeness(
    title: &str,
    names: &BTreeSet<String>,
    other: &str,
    other_names: &BTreeSet<String>,
) -> Likeness {
    let (words, others) = (words_in(title), words_in(other));
    if title.trim().eq_ignore_ascii_case(other.trim()) || (words.len() > 1 && words == others) {
        return Likeness::Same;
    }
    let shared = words.intersection(&others).count();
    let shorter = words.len().min(others.len());
    if (shared >= 2 && shared * 5 >= shorter * 3) || !names.is_disjoint(other_names) {
        return Likeness::Near;
    }
    Likeness::Other
}

/// A suggestion already known: open in the Inbox, or one the user is done with.
struct Known {
    id: String,
    title: String,
    /// `None` while it is open, else whether the user answered it.
    answered: Option<bool>,
    likeness: Likeness,
}

fn known(
    record: &NeedsYouRecord,
    title: &str,
    detail: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Known> {
    let names = names_in(&format!("{title} {detail}"));
    let open = record
        .statuses
        .iter()
        .filter(|note| note.is_suggestion() && note.seen_at.is_empty())
        .map(|note| Known {
            id: note.id.clone(),
            title: note.plain_title().to_string(),
            answered: None,
            likeness: likeness(
                title,
                &names,
                note.plain_title(),
                &names_in(&format!("{} {}", note.title, note.detail)),
            ),
        });
    let handled = record
        .handled_suggestions
        .iter()
        .filter(|handled| handled.stays_away(now))
        .map(|handled| Known {
            id: handled.id.clone(),
            title: handled.title.clone(),
            answered: Some(handled.answered),
            likeness: likeness(title, &names, &handled.title, &handled.names),
        });
    open.chain(handled)
        .filter(|known| known.likeness != Likeness::Other)
        .collect()
}

/// Whether the same suggestion waits in the Inbox or was dismissed or answered (a coordinator's
/// own, taken from its reply, is not asked about: it only stays away).
pub(super) fn is_known(record: &NeedsYouRecord, title: &str, detail: &str) -> bool {
    let kind = suggestion_types::of_title(title).map_or("", |kind| kind.id);
    let title = suggestion_types::plain_title(title, kind);
    known(record, title, detail, chrono::Utc::now())
        .iter()
        .any(|known| known.likeness == Likeness::Same)
}

/// What became of a suggestion an agent sent.
enum Outcome {
    Added(StatusNote),
    /// It was there: the card now says how often it came up.
    Repeated(StatusNote),
    /// The user is done with it; nothing was sent.
    Handled(Known),
    /// Maybe there already; nothing was sent until the agent says so.
    Near(Vec<Known>),
}

struct New<'a> {
    title: &'a str,
    detail: &'a str,
    kind: Option<&'static suggestion_types::SuggestionType>,
    /// The one it says this is (`--same S12`).
    same: &'a str,
    /// It looked at the near ones (`--new`).
    is_new: bool,
    report: Report,
    /// Sent by a coordinator's thread, which may send [`MOST_PER_TASK`].
    from_thread: bool,
}

fn place(record: &mut NeedsYouRecord, new: New<'_>) -> Result<Outcome, DomainStateError> {
    let now = chrono::Utc::now();
    let mut found = if new.same.is_empty() {
        known(record, new.title, new.detail, now)
    } else {
        let open = record
            .statuses
            .iter()
            .find(|note| note.is_suggestion() && note.id.eq_ignore_ascii_case(new.same))
            .filter(|note| note.seen_at.is_empty())
            .map(|note| (note.id.clone(), note.plain_title().to_string(), None));
        let handled = || {
            (record.handled_suggestions.iter())
                .find(|handled| handled.id.eq_ignore_ascii_case(new.same))
                .map(|one| (one.id.clone(), one.title.clone(), Some(one.answered)))
        };
        let (id, title, answered) = open
            .or_else(handled)
            .ok_or_else(|| bad(format!("There is no suggestion {}.", new.same)))?;
        vec![Known {
            id,
            title,
            answered,
            likeness: Likeness::Same,
        }]
    };
    if let Some(index) = found.iter().position(|one| one.likeness == Likeness::Same) {
        let same = found.swap_remove(index);
        if same.answered.is_some() {
            return Ok(Outcome::Handled(same));
        }
        let note = record
            .statuses
            .iter_mut()
            .find(|note| note.id == same.id)
            .ok_or_else(|| bad(format!("There is no suggestion {}.", same.id)))?;
        if !(note.reported_by.iter()).any(|report| report.session == new.report.session) {
            if !new.report.name.is_empty() {
                note.thread = new.report.name.clone();
            }
            note.reported_by.push(new.report);
        }
        if note.detail.is_empty() {
            note.detail = new.detail.to_string();
        }
        return Ok(Outcome::Repeated(note.clone()));
    }
    if new.from_thread {
        let sent = record
            .statuses
            .iter()
            .flat_map(|note| &note.reported_by)
            .filter(|report| {
                report.session == new.report.session
                    && report.item == new.report.item
                    // Outside a work item, a day stands for the task.
                    && (!report.item.is_empty()
                        || chrono::DateTime::parse_from_rfc3339(&report.at)
                            .is_ok_and(|at| now.signed_duration_since(at).num_hours() < 24))
            })
            .count();
        if sent >= MOST_PER_TASK {
            return Err(bad(format!(
                "You already sent {MOST_PER_TASK} suggestions for this task, which is the most. Leave this one out."
            )));
        }
    }
    if !found.is_empty() && !new.is_new {
        found.truncate(NEAR_SHOWN);
        return Ok(Outcome::Near(found));
    }
    let word = new.kind.map_or("Suggestion", |kind| kind.word);
    let note = record.add_status_with_kind(
        &format!("{word}: {}", new.title),
        new.detail,
        &new.report.name,
        &new.report.at,
        "suggestion",
    )?;
    let stored = record
        .statuses
        .iter_mut()
        .find(|stored| stored.id == note.id)
        .ok_or_else(|| bad("The suggestion was not kept."))?;
    stored.reported_by = vec![new.report];
    Ok(Outcome::Added(stored.clone()))
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
}

/// `op: "status"` with `kind: "suggestion"`: `title`, `suggestionType`, `detail`, `see` (how to see
/// it again), `cost`, `same` (S12) and `isNew`. `owner` is the session whose Inbox it goes in,
/// `caller` the one that sent it, `name` its thread's name.
pub(super) fn post(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    owner: &(String, String),
    caller: &(String, String),
    name: &str,
) -> Result<Value, DomainStateError> {
    let named = text(params, "suggestionType");
    let kind = if named.is_empty() {
        suggestion_types::of_title(text(params, "title"))
    } else {
        Some(suggestion_types::parse(named).ok_or_else(|| {
            bad(format!(
                "\"{named}\" is not a type of suggestion. Use {}.",
                suggestion_types::names()
            ))
        })?)
    };
    let title = suggestion_types::plain_title(
        suggestion_types::plain_title(text(params, "title"), ""),
        kind.map_or("", |kind| kind.id),
    );
    let same = text(params, "same");
    if same.is_empty() && title.is_empty() {
        return Err(bad("Say what the suggestion is about, as a short title."));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(bad(format!(
            "Keep the title to one line (under {MAX_TITLE_CHARS} characters) and put the rest in --detail."
        )));
    }
    let detail = [
        ("", text(params, "detail")),
        ("**See it:** ", text(params, "see")),
        ("**Cost:** ", text(params, "cost")),
    ]
    .iter()
    .filter(|(_, words)| !words.is_empty())
    .map(|(label, words)| format!("{label}{words}"))
    .collect::<Vec<_>>()
    .join("\n\n");
    let from_thread = owner != caller;
    let item = from_thread
        .then(|| crate::coordinators::list_work_items(db, owner).ok())
        .flatten()
        .and_then(|items| crate::coordinators::item_of_thread(&items, &caller.0, &caller.1))
        .unwrap_or_default();
    let _lock = store::write_lock();
    let session = session_of(repository, &owner.0, &owner.1)?;
    let mut record = NeedsYouRecord::of(&session);
    let outcome = place(
        &mut record,
        New {
            title,
            detail: &detail,
            kind,
            same,
            is_new: params.get("isNew") == Some(&json!(true)),
            report: Report {
                session: format!("{}:{}", caller.0, caller.1),
                name: name.to_string(),
                item,
                at: crate::coordinators::now_iso(),
            },
            from_thread,
        },
    )?;
    let (word, note) = match &outcome {
        Outcome::Added(note) => ("added", note),
        Outcome::Repeated(note) => ("repeated", note),
        Outcome::Handled(one) => {
            return Ok(json!({
                "outcome": "handled",
                "id": one.id,
                "title": one.title,
                "answered": one.answered,
                "status": false,
            }));
        }
        Outcome::Near(near) => {
            return Ok(json!({
                "outcome": "near",
                "near": near.iter().map(|one| json!({
                    "id": one.id,
                    "title": one.title,
                    "open": one.answered.is_none(),
                })).collect::<Vec<_>>(),
                "status": false,
            }));
        }
    };
    store::write(db, &owner.0, &owner.1, &record)?;
    changed(state, db, repository, &owner.0, &owner.1, &record);
    // The coordinator hears of it only through Do it or a reply. It is also not the thread's
    // report: counted as one (`note_thread_status_posted`), it held back what the thread says next.
    Ok(json!({
        "outcome": word,
        "id": note.id,
        "title": note.title,
        "kind": note.kind,
        "suggestionType": note.suggestion_type,
        "times": note.reported_by.len(),
        "status": true,
        "coordinator": from_thread,
    }))
}
