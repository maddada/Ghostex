//! What changed in a Control panel, who changed it and what was there before, so each change can
//! count at once and be undone.
//!
//! CDXC:CoordinatorControl 2027-01-02 DECISION:
//! User (Q4410, when a change in the Control panel should count): "At once, with Undo", for models,
//! rules and texts too, not only for the switches. So there is no Apply button to record a change
//! at: every save compares what was there with what is there now. Each difference is an [`Edit`]
//! with both, and Undo puts back what was there, as long as nothing changed it since. What changes
//! together (a loaded profile, Use Settings for everything) is one edit, undone as a whole.
//! The switches keep their own record (control_direct.rs), which also says what the coordinator may
//! change itself. Both count their numbers together and are one list, Latest changes.
//! Notes the coordinator keeps by itself (`ghostex coordinator remember`) are not in it: there are
//! too many of them, and the Memory page has them all.
//! SEE-ALSO: server/src/coordinators/control.rs (save, undo), apps/desktop/src/app/window/coordinator_control.rs and the phone's CoordinatorControl.tsx (Latest changes).

use super::{
    control::Draft,
    control_direct as direct, kinds,
    playbook::{read_metadata, write_metadata},
    records::{now_iso, SessionKey},
};
use crate::domain::DomainStateError as Error;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, Error>;

const EDITS_KEPT: usize = 30;
/// Both sides of a long text are kept, and a playbook can be a long one.
const EDITS_CHARS: usize = 400_000;
/// How much of a rule or a note the list shows.
const WORDS_SHOWN: usize = 90;

/// How the values of one part of the panel are told apart.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// One value.
    One,
    /// Values by name.
    Map,
    /// A list of things with an `id`.
    Rows,
    /// A list of texts.
    Texts,
}

/// The page of the panel a change is on.
const OVERVIEW: &str = "overview";
const MODELS: &str = "models";
const MEMORY: &str = "memory";
const PLAYBOOK: &str = "playbook";

/// Everything in a [`Draft`] but the switches (`direct::SWITCHES`) and the profile's name, which
/// says nothing by itself.
const PARTS: [(&str, Shape, &str); 16] = [
    ("/goal", Shape::One, OVERVIEW),
    ("/instructions", Shape::One, OVERVIEW),
    ("/config/work", Shape::Rows, MODELS),
    ("/config/lowUsage", Shape::One, MODELS),
    ("/config/computerRules", Shape::Map, MODELS),
    ("/standingRules", Shape::Rows, MEMORY),
    ("/sharedStandingRules", Shape::Rows, MEMORY),
    ("/memory", Shape::Texts, MEMORY),
    ("/sharedMemory", Shape::Texts, MEMORY),
    ("/config/mode", Shape::One, PLAYBOOK),
    ("/config/sections", Shape::Map, PLAYBOOK),
    ("/config/extraRules", Shape::One, PLAYBOOK),
    ("/config/customPrompt", Shape::One, PLAYBOOK),
    ("/config/workerRules", Shape::One, PLAYBOOK),
    ("/config/continueWorkers", Shape::One, PLAYBOOK),
    ("/config/closeFinished", Shape::One, PLAYBOOK),
];
const PROFILE: &str = "/config/profile";

/// One difference: what was there, and what is there now. Null where there was or is nothing, or
/// where the coordinator goes by Settings.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Piece {
    /// A JSON pointer into the draft.
    part: String,
    /// Which one of a list or of named values.
    #[serde(skip_serializing_if = "String::is_empty")]
    id: String,
    from: Value,
    to: Value,
    /// Its place in the list.
    at: usize,
}

/// One change, as Latest changes lists it.
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Edit {
    number: u64,
    at: String,
    by: String,
    /// What the list says.
    text: String,
    page: String,
    /// The coordinator's suggestion, which the user applied.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    suggested: bool,
    pieces: Vec<Piece>,
    undone_at: String,
    undone_by: String,
}

/// Why a whole save happened at once, so it is one change.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Together<'a> {
    Profile(&'a str),
    Settings,
}

/// Who made a change.
#[derive(Clone, Copy)]
pub(super) struct Author {
    pub own: bool,
    /// Its coordinator asked for it, and the user applied it.
    pub suggested: bool,
}

fn bad(message: impl Into<String>) -> Error {
    Error::bad_request(message.into())
}

fn shape(part: &str) -> Shape {
    PARTS
        .iter()
        .find(|(path, ..)| *path == part)
        .map_or(Shape::One, |(_, shape, _)| *shape)
}

/// `draft` with everything it holds, said also where it is empty ([`Config`] leaves that out).
pub(super) fn whole(draft: &Draft) -> Value {
    let mut all = json!(draft);
    let config = &draft.config;
    all["config"]["work"] = json!(config.work);
    all["config"]["lowUsage"] = json!(config.low_usage);
    all["config"]["computerRules"] = json!(config.computer_rules);
    all["config"]["continueWorkers"] = json!(config.continue_workers);
    all["config"]["closeFinished"] = json!(config.close_finished);
    all["config"]["cloudSubworkers"] = json!(config.cloud_subworkers);
    all["config"]["stepLines"] = json!(config.step_lines);
    all
}

/// The draft again, checked as an edit of the user's would be.
fn draft_of(all: Value) -> Result<Draft> {
    let mut draft: Draft =
        serde_json::from_value(all).map_err(|error| bad(format!("Could not undo it: {error}")))?;
    draft.config.settle()?;
    Ok(draft)
}

/// What a value says, without what Ghostex adds to it: the names of its models and the card a rule
/// waits with change by themselves.
fn said(value: &Value) -> Value {
    match value {
        Value::Object(map) => map
            .iter()
            .filter(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "agentLabel"
                        | "modelLabel"
                        | "effortLabel"
                        | "confirmTag"
                        | "confirmSessionId"
                        | "createdAt"
                        | "confirmedAt"
                )
            })
            .map(|(key, value)| (key.clone(), said(value)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(rows) => rows.iter().map(said).collect(),
        other => other.clone(),
    }
}

fn same(one: &Value, two: &Value) -> bool {
    said(one) == said(two)
}

/// A rule that waits for the user's yes does nothing yet, so it isn't there yet.
fn counts(row: &Value) -> bool {
    row["confirmed"] != json!(false)
}

fn rows(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn row_at<'a>(list: &'a [Value], id: &str) -> Option<(usize, &'a Value)> {
    list.iter()
        .enumerate()
        .find(|(_, row)| row["id"].as_str() == Some(id))
}

/// Every difference between two drafts, the switches and the profile's name left out.
fn differences(before: &Value, after: &Value) -> Vec<Piece> {
    PARTS
        .iter()
        .flat_map(|(part, shape, _)| {
            differences_in(part, *shape, before.pointer(part), after.pointer(part))
        })
        .collect()
}

fn differences_in(
    part: &str,
    shape: Shape,
    before: Option<&Value>,
    after: Option<&Value>,
) -> Vec<Piece> {
    let piece = |id: &str, from: Option<&Value>, to: Option<&Value>, at: usize| {
        let (from, to) = (
            from.cloned().unwrap_or_default(),
            to.cloned().unwrap_or_default(),
        );
        (!same(&from, &to)).then(|| Piece {
            part: part.to_string(),
            id: id.to_string(),
            from,
            to,
            at,
        })
    };
    match shape {
        Shape::One => piece("", before, after, 0).into_iter().collect(),
        Shape::Map => {
            let map = |value: Option<&Value>| {
                value
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default()
            };
            let (before, after) = (map(before), map(after));
            let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
            names
                .into_iter()
                .filter_map(|name| piece(name, before.get(name), after.get(name), 0))
                .collect()
        }
        Shape::Rows => {
            let (before, after) = (rows(before), rows(after));
            let mut found: Vec<Piece> = Vec::new();
            for (at, row) in before.iter().enumerate().filter(|(_, row)| counts(row)) {
                let id = row["id"].as_str().unwrap_or_default();
                let now = row_at(after, id).map(|(_, now)| now).filter(|r| counts(r));
                found.extend(piece(id, Some(row), now, at));
            }
            for (at, row) in after.iter().enumerate().filter(|(_, row)| counts(row)) {
                let id = row["id"].as_str().unwrap_or_default();
                if !row_at(before, id).is_some_and(|(_, was)| counts(was)) {
                    found.extend(piece(id, None, Some(row), at));
                }
            }
            found
        }
        Shape::Texts => {
            let (before, after) = (rows(before), rows(after));
            let mut gone: Vec<(usize, &Value)> = before
                .iter()
                .enumerate()
                .filter(|(_, text)| !after.contains(text))
                .collect();
            let mut found: Vec<Piece> = Vec::new();
            let fresh = || {
                after
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| !before.contains(t))
            };
            for (at, text) in fresh() {
                // In the place of one that is gone, it is that one rewritten.
                let was = gone
                    .iter()
                    .position(|(place, _)| *place == at && before.len() == after.len())
                    .map(|found| gone.remove(found).1);
                found.extend(piece("", was, Some(text), at));
            }
            for (at, text) in gone {
                found.extend(piece("", Some(text), None, at));
            }
            found
        }
    }
}

/// Puts `want` in the place of `have`; says whether it did. Where `have` isn't there any more,
/// only if `always`.
fn swap(draft: &mut Value, piece: &Piece, have: &Value, want: &Value, always: bool) -> bool {
    let Some(slot) = draft.pointer_mut(&piece.part) else {
        return false;
    };
    match shape(&piece.part) {
        Shape::One => {
            if !always && !same(slot, have) {
                return false;
            }
            if always {
                // When usage runs low is several choices in one.
                take_over(slot, have, want);
            } else {
                *slot = want.clone();
            }
        }
        Shape::Map => {
            let Some(map) = slot.as_object_mut() else {
                return false;
            };
            let now = map.get(&piece.id).cloned().unwrap_or_default();
            if !always && !same(&now, have) {
                return false;
            }
            if want.is_null() {
                map.remove(&piece.id);
            } else {
                map.insert(piece.id.clone(), want.clone());
            }
        }
        Shape::Rows => {
            let Some(list) = slot.as_array_mut() else {
                return false;
            };
            let now = row_at(list, &piece.id).map(|(at, row)| (at, row.clone()));
            let here = now
                .as_ref()
                .map(|(_, row)| row.clone())
                .filter(counts)
                .unwrap_or_default();
            if !always && !same(&here, have) {
                return false;
            }
            match (now, want.is_null()) {
                (Some((at, _)), true) => drop(list.remove(at)),
                (Some((at, _)), false) if always => take_over(&mut list[at], have, want),
                (Some((at, _)), false) => list[at] = want.clone(),
                (None, true) => {}
                (None, false) => list.insert(piece.at.min(list.len()), want.clone()),
            }
        }
        Shape::Texts => {
            let Some(list) = slot.as_array_mut() else {
                return false;
            };
            let found = list.iter().position(|text| !have.is_null() && text == have);
            match (found, want.is_null()) {
                (Some(at), true) => drop(list.remove(at)),
                (Some(at), false) => list[at] = want.clone(),
                (None, false) if (have.is_null() || always) && !list.contains(want) => {
                    list.insert(piece.at.min(list.len()), want.clone())
                }
                _ => return false,
            }
        }
    }
    true
}

/// What differs between `have` and `want`, put into `row`. The rest of it stays as it is: the user
/// may have changed that since the coordinator suggested this.
fn take_over(row: &mut Value, have: &Value, want: &Value) {
    let (Some(row), Some(want)) = (row.as_object_mut(), want.as_object()) else {
        *row = want.clone();
        return;
    };
    let none = Map::new();
    let have = have.as_object().unwrap_or(&none);
    for key in have.keys().chain(want.keys()) {
        match (have.get(key), want.get(key)) {
            (from, Some(to)) if from != Some(to) => {
                row.insert(key.clone(), to.clone());
            }
            (Some(_), None) => {
                row.remove(key);
            }
            _ => {}
        }
    }
}

/// The coordinator's suggestion on top of what is saved now. Every change in the panel counts at
/// once, so one that waited would be out of date after the next note otherwise. One without a
/// `base`, from before this existed, stays as it is; nothing is left of one that is there already.
pub(super) fn on_top(pending: &Value, current: &Draft, revision: &str) -> Value {
    if !pending["base"].is_object() {
        return pending.clone();
    }
    let mut shown = pending.clone();
    if let Some(map) = shown.as_object_mut() {
        map.remove("base");
    }
    if pending["revision"] == revision {
        return shown;
    }
    let now = whole(current);
    let mut next = now.clone();
    let asked = differences(&pending["base"], &pending["draft"]);
    for piece in asked.iter().chain(&switches(pending)) {
        swap(&mut next, piece, &piece.from, &piece.to, true);
    }
    let Ok(draft) = draft_of(next) else {
        return pending.clone();
    };
    let next = whole(&draft);
    if said(&next) == said(&now) {
        return json!({});
    }
    shown["draft"] = next;
    shown["revision"] = json!(revision);
    shown
}

/// The switches a suggestion changes.
fn switches(pending: &Value) -> Vec<Piece> {
    switches_between(&pending["base"], &pending["draft"])
}

fn switches_between(before: &Value, after: &Value) -> Vec<Piece> {
    direct::SWITCHES
        .iter()
        .flat_map(|switch| {
            let part = format!("/config/{}", switch.key);
            differences_in(
                &part,
                Shape::One,
                before.pointer(&part),
                after.pointer(&part),
            )
        })
        .collect()
}

/// `pending` with what it would change, as Latest changes would say it, and the new words of a text.
pub(super) fn told(mut pending: Value, current: &Draft, defaults: &Value) -> Value {
    if pending["id"].is_null() {
        return pending;
    }
    let now = whole(current);
    let next = match serde_json::from_value::<Draft>(pending["draft"].clone()) {
        Ok(draft) => whole(&draft),
        Err(_) => pending["draft"].clone(),
    };
    let mut told: Vec<Value> = Vec::new();
    for piece in differences(&now, &next) {
        let mut row = json!({ "text": sentence(&piece, defaults), "page": page(&piece) });
        if matches!(page(&piece), MODELS | MEMORY) {
            row["from"] = alone(&piece, &piece.from);
            row["to"] = alone(&piece, &piece.to);
        }
        if shape(&piece.part) != Shape::Rows && shape(&piece.part) != Shape::Texts {
            if let Some(words) = piece.to.as_str().filter(|_| piece.part != "/config/mode") {
                row["words"] = json!(words);
            }
        }
        told.push(row);
    }
    for piece in switches_between(&now, &next) {
        let switch = direct::SWITCHES
            .iter()
            .find(|switch| piece.part.ends_with(&format!("/{}", switch.key)));
        let label = switch.map_or("", |switch| switch.label);
        told.push(json!({ "text": switched(label, &piece.to), "page": PLAYBOOK }));
    }
    pending["changes"] = json!(told);
    pending
}

/// A draft with nothing but this row of `piece`: the clients say with it what was there and what
/// comes, in the user's language.
fn alone(piece: &Piece, value: &Value) -> Value {
    let held = match (shape(&piece.part), value.is_null()) {
        (Shape::Rows | Shape::Texts, true) => json!([]),
        (Shape::Rows | Shape::Texts, false) => json!([value]),
        (Shape::Map, true) => json!({}),
        (Shape::Map, false) => Map::from_iter([(piece.id.clone(), value.clone())]).into(),
        (Shape::One, _) => value.clone(),
    };
    let keys = piece.part.trim_start_matches('/').rsplit('/');
    keys.fold(held, |inner, key| json!({ key: inner }))
}

fn switched(name: &str, to: &Value) -> String {
    match to.as_bool() {
        Some(true) => format!("{name} turned on"),
        Some(false) => format!("{name} turned off"),
        None => format!("{name} as in Settings again"),
    }
}

/// A new kind, rule, note or text, in as many words as the list shows.
fn words(value: &Value) -> String {
    let text = value
        .as_str()
        .or_else(|| value["text"].as_str())
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() <= WORDS_SHOWN {
        return text;
    }
    let cut: String = text.chars().take(WORDS_SHOWN - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Translated where it is shown, so each sentence is on the list in packages/i18n/src/sent.rs.
fn sentence(piece: &Piece, defaults: &Value) -> String {
    let (from, to) = (&piece.from, &piece.to);
    let changed = |name: &str| {
        let none = |value: &Value| value.is_null() || value == "";
        if to.is_null() {
            format!("{name} as in Settings again")
        } else if none(to) {
            format!("{name} removed")
        } else if none(from) && !piece.part.starts_with("/config/") {
            format!("{name} added")
        } else {
            format!("{name} changed")
        }
    };
    let listed = |name: &str| {
        let what = match (from.is_null(), to.is_null()) {
            (true, _) => "added",
            (_, true) => "removed",
            _ => "changed",
        };
        format!(
            "{name} {what}: {}",
            words(if to.is_null() { from } else { to })
        )
    };
    match piece.part.as_str() {
        "/goal" => changed("Goal"),
        "/instructions" => changed("Instructions"),
        "/config/work" => work_sentence(piece),
        "/config/lowUsage" => {
            if to
                .as_object()
                .is_some_and(|rows| rows.values().all(Value::is_null))
            {
                "When usage runs low as in Settings again".to_string()
            } else {
                "When usage runs low changed".to_string()
            }
        }
        "/config/computerRules" => {
            let name = [to, from]
                .iter()
                .find_map(|row| row["name"].as_str().filter(|name| !name.is_empty()))
                .unwrap_or("Another computer");
            if to.is_null() {
                format!("Threads on {name} as in Settings again")
            } else {
                format!("Threads on {name} changed")
            }
        }
        "/standingRules" | "/sharedStandingRules" => listed("Rule"),
        "/memory" | "/sharedMemory" => listed("Note"),
        "/config/mode" => match to.as_str() {
            Some("custom") => "Your own playbook is used".to_string(),
            Some("ghostex") => "Ghostex's playbook is used".to_string(),
            _ => "Playbook as in Settings again".to_string(),
        },
        "/config/sections" => {
            let label = rows(Some(&defaults["sections"]))
                .iter()
                .find(|section| section["id"].as_str() == Some(&piece.id))
                .and_then(|section| section["label"].as_str())
                .unwrap_or("A section");
            changed(&format!("Playbook: {label}"))
        }
        "/config/extraRules" => changed("Extra rules"),
        "/config/customPrompt" => changed("Your own playbook"),
        "/config/workerRules" => changed("What every thread is told"),
        "/config/continueWorkers" => switched("Continue worker threads after Ghostex closes", to),
        "/config/closeFinished" => switched("Close finished workers", to),
        _ => "Control panel changed".to_string(),
    }
}

fn work_sentence(piece: &Piece) -> String {
    let (from, to) = (&piece.from, &piece.to);
    let row = if to.is_null() { from } else { to };
    let name = match kinds::fixed_index(row["id"].as_str().unwrap_or_default()) {
        Some(index) => kinds::FIXED_NAMES[index],
        None => row["name"].as_str().unwrap_or_default(),
    };
    let only = row["only"] == true;
    let first = |kind: &Value| said(&kind["models"][0]);
    if only && from.is_null() {
        format!("Kind of work added: {name}")
    } else if only && to.is_null() {
        format!("Kind of work removed: {name}")
    } else if to.is_null() {
        format!("{name} as in Settings again")
    } else if to["unused"] == true {
        format!("{name} is not used here")
    } else if !to["models"][0].is_null() && first(from) != first(to) {
        let model = super::copy_from::pick_label(&to["models"][0]);
        format!("{name} now starts with {model}")
    } else {
        format!("Kind of work changed: {name}")
    }
}

fn page(piece: &Piece) -> &'static str {
    PARTS
        .iter()
        .find(|(part, ..)| *part == piece.part)
        .map_or(OVERVIEW, |(.., page)| page)
}

fn read_edits(db: &Connection, k: &SessionKey) -> Result<Vec<Edit>> {
    Ok(read_metadata(db, &direct::changes_key(k))?
        .get("edits")
        .cloned()
        .and_then(|rows| serde_json::from_value(rows).ok())
        .unwrap_or_default())
}

fn write_edits(db: &Connection, k: &SessionKey, mut edits: Vec<Edit>) -> Result<()> {
    let too_long = |edits: &[Edit]| {
        edits.len() > EDITS_KEPT || json!(edits).to_string().chars().count() > EDITS_CHARS
    };
    while edits.len() > 1 && too_long(&edits) {
        edits.remove(0);
    }
    let key = direct::changes_key(k);
    let mut row = read_metadata(db, &key)?;
    row["edits"] = json!(edits);
    write_metadata(db, &key, &row)
}

/// The record of changes for a coordinator that goes from one project to another. What it changed
/// for all of the old project's coordinators stays there: Undo would write it into the new one's.
pub(super) fn for_project(mut row: Value, from: &SessionKey, to: &SessionKey) -> Value {
    if from.0 != to.0 {
        drop_shared_changes(&mut row);
    }
    row
}

/// Takes out of a record of changes what was changed for all of a project's coordinators.
pub(crate) fn drop_shared_changes(row: &mut Value) {
    if let Some(edits) = row.get_mut("edits").and_then(Value::as_array_mut) {
        edits.retain_mut(|edit| {
            edit["pieces"].as_array_mut().is_some_and(|pieces| {
                pieces.retain(|piece| {
                    piece["part"]
                        .as_str()
                        .is_some_and(|part| !part.starts_with("/shared"))
                });
                !pieces.is_empty()
            })
        });
    }
}

/// Writes down what is different between `before` and `after`, both as they are saved.
pub(super) fn note(
    db: &Connection,
    k: &SessionKey,
    before: &Draft,
    after: &Draft,
    defaults: &Value,
    author: Author,
    together: Option<Together<'_>>,
) -> Result<()> {
    let (was, is) = (whole(before), whole(after));
    let mut pieces = differences(&was, &is);
    let Some(together) = together else {
        for piece in pieces {
            note_one(db, k, piece, defaults, author)?;
        }
        return Ok(());
    };
    for part in direct::SWITCHES
        .iter()
        .map(|switch| format!("/config/{}", switch.key))
        .chain([PROFILE.to_string()])
    {
        let (was, is) = (was.pointer(&part), is.pointer(&part));
        pieces.extend(differences_in(&part, Shape::One, was, is));
    }
    if pieces.iter().all(|piece| piece.part == PROFILE) {
        return Ok(());
    }
    let text = match together {
        Together::Profile(name) => format!("Profile {name} loaded"),
        Together::Settings => "Everything as in Settings again".to_string(),
    };
    push(db, k, text, OVERVIEW, author, pieces)
}

/// A change that puts back exactly what the one before it changed takes that one back: the list
/// says Undone there, not the same thing twice.
fn note_one(
    db: &Connection,
    k: &SessionKey,
    piece: Piece,
    defaults: &Value,
    author: Author,
) -> Result<()> {
    let mut edits = read_edits(db, k)?;
    let last = edits.iter_mut().rev().find(|edit| {
        edit.undone_at.is_empty()
            && edit.pieces.iter().any(|old| {
                old.part == piece.part && old.id == piece.id && same(&old.to, &piece.from)
            })
    });
    if let Some(last) = last.filter(|last| {
        matches!(&last.pieces[..], [old] if same(&old.from, &piece.to) && old.id == piece.id)
    }) {
        last.undone_at = now_iso();
        last.undone_by = direct::author(author.own).into();
        return write_edits(db, k, edits);
    }
    let (text, page) = (sentence(&piece, defaults), page(&piece));
    push(db, k, text, page, author, vec![piece])
}

fn push(
    db: &Connection,
    k: &SessionKey,
    text: String,
    page: &str,
    author: Author,
    pieces: Vec<Piece>,
) -> Result<()> {
    let mut edits = read_edits(db, k)?;
    edits.push(Edit {
        number: direct::next_number(db, k)?,
        at: now_iso(),
        by: direct::author(author.own).into(),
        text,
        page: page.into(),
        suggested: author.suggested,
        pieces,
        ..Edit::default()
    });
    write_edits(db, k, edits)
}

fn taken_back(edit: &Edit, current: &Value) -> Option<Value> {
    let mut next = current.clone();
    let mut done = false;
    for piece in &edit.pieces {
        done |= swap(&mut next, piece, &piece.to, &piece.from, false);
    }
    done.then_some(next)
}

/// Every change, newest first: what the list says, and whether Undo still applies.
pub(super) fn view(db: &Connection, k: &SessionKey, current: &Draft) -> Result<Value> {
    let now = whole(current);
    let mut list: Vec<Value> = read_edits(db, k)?
        .iter()
        .map(|edit| {
            let mut row = json!({
                "number": edit.number,
                "at": edit.at,
                "by": edit.by,
                "text": edit.text,
                "page": edit.page,
                "undoneAt": edit.undone_at,
                "undoneBy": edit.undone_by,
                "canUndo": edit.undone_at.is_empty() && taken_back(edit, &now).is_some(),
            });
            if edit.suggested {
                row["suggested"] = json!(true);
            }
            row
        })
        .collect();
    for change in rows(Some(&direct::changes_view(db, k, &current.config)?)) {
        let label = change["label"].as_str().unwrap_or_default();
        let text = switched(label, &change["to"]);
        let mut row = json!({ "text": text, "page": PLAYBOOK });
        for key in [
            "number",
            "at",
            "by",
            "undoneAt",
            "undoneBy",
            "canUndo",
            "suggested",
        ] {
            if let Some(value) = change.get(key) {
                row[key] = value.clone();
            }
        }
        list.push(row);
    }
    list.sort_by_key(|row| std::cmp::Reverse(row["number"].as_u64()));
    Ok(json!(list))
}

/// What undoing an edit leaves, before the caller saves it.
pub(super) struct Undone {
    pub draft: Draft,
    pub number: u64,
    pub text: String,
}

/// The change Undo takes back: the one with this number, or the user's newest that still applies.
/// `None` when that is one of a switch (control_direct.rs).
pub(super) fn undo(
    db: &Connection,
    k: &SessionKey,
    current: &Draft,
    params: &Map<String, Value>,
    own: bool,
) -> Result<Option<Undone>> {
    let number = match params.get("number").and_then(Value::as_u64) {
        Some(number) => number,
        // What a coordinator takes back without a number is its own last switch.
        None if !own => return Ok(None),
        None => {
            let list = view(db, k, current)?;
            let newest = rows(Some(&list)).iter().find(|row| row["canUndo"] == true);
            match newest.and_then(|row| row["number"].as_u64()) {
                Some(number) => number,
                None => return Ok(None),
            }
        }
    };
    let edits = read_edits(db, k)?;
    let Some(edit) = edits.iter().find(|edit| edit.number == number) else {
        return Ok(None);
    };
    if !own {
        return Err(bad(format!(
            "Only the user can undo change {number}, in Control panel > Overview."
        )));
    }
    let next = Some(edit)
        .filter(|edit| edit.undone_at.is_empty())
        .and_then(|edit| taken_back(edit, &whole(current)))
        .ok_or_else(|| {
            bad("This was already undone, or something changed it since. Look at what it says now.")
        })?;
    Ok(Some(Undone {
        draft: draft_of(next)?,
        number,
        text: edit.text.clone(),
    }))
}

pub(super) fn mark_undone(db: &Connection, k: &SessionKey, number: u64) -> Result<()> {
    let mut edits = read_edits(db, k)?;
    for edit in edits.iter_mut().filter(|edit| edit.number == number) {
        edit.undone_at = now_iso();
        edit.undone_by = direct::author(true).into();
    }
    write_edits(db, k, edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(value: Value) -> Value {
        let parsed: Draft = serde_json::from_value(value).expect("draft");
        whole(&parsed)
    }

    #[test]
    fn what_was_changed_for_a_whole_project_stays_in_it() {
        let key = |project: &str| -> SessionKey { (project.to_string(), "G1".to_string()) };
        let row = json!({ "changes": [{ "number": 1 }], "edits": [
            { "number": 2, "pieces": [{ "part": "/sharedMemory" }] },
            { "number": 3, "pieces": [{ "part": "/memory" }, { "part": "/sharedStandingRules" }] },
        ] });
        let same_project = for_project(row.clone(), &key("P1"), &key("P1"));
        assert_eq!(same_project, row);
        let moved = for_project(row, &key("P1"), &key("P2"));
        assert_eq!(
            moved,
            json!({ "changes": [{ "number": 1 }], "edits": [
                { "number": 3, "pieces": [{ "part": "/memory" }] },
            ] })
        );
    }

    #[test]
    fn each_note_is_told_apart() {
        let before = draft(json!({ "memory": ["a", "b", "c"] }));
        let found = |after: Value| {
            differences(&before, &draft(json!({ "memory": after })))
                .into_iter()
                .map(|piece| (piece.from, piece.to, piece.at))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            found(json!(["a", "B", "c"])),
            vec![(json!("b"), json!("B"), 1)]
        );
        assert_eq!(found(json!(["a", "c"])), vec![(json!("b"), Value::Null, 1)]);
        assert_eq!(
            found(json!(["a", "b", "c", "d"])),
            vec![(Value::Null, json!("d"), 3)]
        );
        assert!(found(json!(["a", "b", "c"])).is_empty());
    }

    #[test]
    fn undo_puts_back_only_what_nothing_changed_since() {
        let was = draft(json!({
            "memory": ["a", "b"], "goal": "Old",
            "config": { "sections": { "x": "Mine" }, "extraRules": null },
        }));
        let is = draft(json!({
            "memory": ["b"], "goal": "New",
            "config": { "sections": {}, "extraRules": "More" },
        }));
        let edit = Edit {
            pieces: differences(&was, &is),
            ..Edit::default()
        };
        assert_eq!(edit.pieces.len(), 4);
        assert_eq!(taken_back(&edit, &is), Some(was.clone()));
        let mut later = is.clone();
        later["goal"] = json!("Newer");
        later["memory"] = json!(["b", "c"]);
        let back = taken_back(&edit, &later).expect("the rest");
        assert_eq!(back["goal"], "Newer");
        assert_eq!(back["memory"], json!(["a", "b", "c"]));
        assert_eq!(back["config"]["sections"]["x"], "Mine");
        assert_eq!(taken_back(&edit, &was), None);
    }

    #[test]
    fn a_waiting_rule_is_not_there_yet() {
        let rule =
            |confirmed: bool| json!([{ "id": "SR1", "text": "Try it", "confirmed": confirmed }]);
        let rules = |value: Value| draft(json!({ "standingRules": value }));
        assert!(differences(&rules(rule(false)), &rules(json!([]))).is_empty());
        let kept = differences(&rules(rule(false)), &rules(rule(true)));
        assert!(kept[0].from.is_null());
        assert_eq!(sentence(&kept[0], &json!({})), "Rule added: Try it");
    }
}
