//! "Live page" beside "Send this one": the reader asks the agent that made a page for a Live page
//! about one of its cards (`POST /visual/<id>/card`, `op` `live-page` and `unsend-live-page`).
//!
//! It is no answer. The question stays open; the page's record keeps under `cardPages`, by question
//! key, who was asked and, once it is there, the page that came back (`ghostex show --about`).
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User: "next to the "Send this one," to the left of it, I want a button that says "Live page," ...
//! should send to the coordinator the issue that we're talking about and ask for a live [page] about
//! it with my picks, basically. It should send it, I think, to the actual agent who prepared the
//! triage." It goes where "Send this one" goes, can be unsent until the agent starts on it, and a
//! second press while a page is on its way asks nothing.
//!
//! CDXC:LivePages 2026-12-30 WHY:
//! It waits in the chat's own queue, whatever `chatAnswersWaitForIdle` says: a message typed to a
//! working agent can't be taken back out for certain, a queued one can. The queue row is found by the
//! `ask` id in its text, so nothing else has to be kept in step with it.
//! The message is a `<ghostex-page-card>` with `asks="live-page"`: apps and gxservers that don't know
//! the request already show, strip and break that tag, and it never settles a question. Its first
//! JSON object is all they show of it, so that one holds the reader's request and the card's data
//! comes after it.
//!
//! SEE-ALSO: cards.rs (the route), kit/card_page.js (the button), delivery.rs (the job),
//! packages/gx-chat-core/src/transcript/page_card.rs (reads the message), ghostex_cli/show.rs
//! (`--about`), ghostex_cli/visual_guide.md.

use axum::http::StatusCode;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{paths::GxserverPaths, server::AppState};

use super::{
    cards::{self, Refusal},
    delivery::{self, Delivery},
    questions::{answered_in, stored_page_questions, PageQuestion},
    store::{clip_chars, is_page_id, page_exists, read_record, update_answers_record},
};

pub(super) const RECORD_KEY: &str = "cardPages";
const JOB_PREFIX: &str = "explain-";
/// A page's script reaches the route without a token, so one card can't ask without end.
const MAX_ASKS: u32 = 5;
const MAX_WAITING: usize = 12;
/// After this long without a page the card can ask again.
const LATE_MS: i64 = 60 * 60 * 1000;
const REPLACED_MAX_HOPS: usize = 8;
const TITLE_MAX_CHARS: usize = 300;
const TEXT_MAX_CHARS: usize = 4_000;
const LINK_MAX_CHARS: usize = 500;
const MAX_LINKS: usize = 8;

/// One card a Live page was asked for.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CardPage {
    /// The job that carries the request, and its `ask` id in the message.
    ask: String,
    tag: String,
    title: String,
    /// The agent it went to, and how that chat was then (user_actions.rs `PageTargetInfo`).
    to: String,
    to_state: String,
    at_ms: i64,
    asks: u32,
    /// The page the job is on, when this record took the entry over from one it replaced.
    #[serde(skip_serializing_if = "String::is_empty")]
    origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<MadePage>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MadePage {
    id: String,
    title: String,
}

impl CardPage {
    /// The page its job and message name: the one it was asked on, `id` unless it was carried.
    fn home<'a>(&'a self, id: &'a str) -> &'a str {
        if self.origin.is_empty() {
            id
        } else {
            &self.origin
        }
    }
}

type Entries = Vec<(String, CardPage)>;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn entries_in(record: &Value) -> Entries {
    record
        .get(RECORD_KEY)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, entry)| Some((key.clone(), serde_json::from_value(entry.clone()).ok()?)))
        .collect()
}

/// The questions a Live page was asked about.
pub(super) fn asked_keys(record: &Value) -> Vec<String> {
    entries_in(record).into_iter().map(|(key, _)| key).collect()
}

fn write_entries(record: &mut Value, entries: &Entries) {
    if entries.is_empty() {
        if let Some(fields) = record.as_object_mut() {
            fields.remove(RECORD_KEY);
        }
        return;
    }
    let map: Map<String, Value> = entries
        .iter()
        .map(|(key, entry)| (key.clone(), json!(entry)))
        .collect();
    record[RECORD_KEY] = Value::Object(map);
}

/// Whether an answer job carries a request for a Live page about a card.
pub(super) fn is_job(delivery_id: &str) -> bool {
    delivery_id.starts_with(JOB_PREFIX)
}

fn job_in(record: &Value, ask: &str) -> Option<Delivery> {
    serde_json::from_value(record.get("answerDeliveries")?.get(ask)?.clone()).ok()
}

fn remove_job(record: &mut Value, ask: &str) {
    if let Some(jobs) = record["answerDeliveries"].as_object_mut() {
        jobs.remove(ask);
    }
}

/// The request's row in the chat's queue, while the agent has not started on it.
struct QueueRow {
    project: String,
    session: String,
    prompt: String,
    state: String,
}

fn queue_row(db: &Connection, page: &str, ask: &str) -> Option<QueueRow> {
    let mut rows = db
        .prepare(
            "SELECT projectId, sessionId, promptId, state, text FROM session_chat_queued_prompts
             WHERE instr(text, ?1) > 0 ORDER BY createdAt",
        )
        .ok()?;
    let found = rows
        .query_map(params![format!(" ask=\"{ask}\"")], |row| {
            let text: String = row.get(4)?;
            let row = QueueRow {
                project: row.get(0)?,
                session: row.get(1)?,
                prompt: row.get(2)?,
                state: row.get(3)?,
            };
            Ok((row, text))
        })
        .ok()?
        .filter_map(Result::ok)
        .find(|(_, text)| is_request(text, page, ask));
    found.map(|(row, _)| row)
}

/// Whether a chat message is the request itself, and not one that quotes it or hands it on to
/// another agent (`agents send` puts its sender below the words).
fn is_request(text: &str, page: &str, ask: &str) -> bool {
    let text = text.trim();
    let after = text
        .rsplit_once("</ghostex-page-card>")
        .map(|(_, after)| after.trim_start());
    text.starts_with("<ghostex-page-card ")
        && attribute_of(text, "asks") == Some("live-page")
        && attribute_of(text, "page") == Some(page)
        && attribute_of(text, "ask") == Some(ask)
        && after.is_some_and(|after| after.is_empty() || after.starts_with("<ghostex-system>"))
}

/// The page a link leads to now: the newest version of the one the agent made.
fn newest(root: &std::path::Path, made: &MadePage) -> Option<MadePage> {
    let mut page = made.clone();
    for _ in 0..REPLACED_MAX_HOPS {
        let record = read_record(root, &page.id)?;
        let Some(next) = record["replacedBy"]["id"]
            .as_str()
            .filter(|next| is_page_id(next) && *next != page.id && page_exists(root, next))
        else {
            break;
        };
        page = MadePage {
            id: next.to_string(),
            title: record["replacedBy"]["title"]
                .as_str()
                .unwrap_or(&page.title)
                .to_string(),
        };
    }
    page_exists(root, &page.id).then_some(page)
}

fn shown(entry: &CardPage, state: &str) -> Value {
    json!({"state": state, "to": entry.to, "toState": entry.to_state, "atMs": entry.at_ms})
}

/// The page's requests as its record tells them, for the page as it is served (serve_lane.rs keeps
/// that copy until the record changes); the page asks for the rest right away. Always there, so a
/// page knows that this Ghostex takes such requests.
pub(super) fn served(record: &Value) -> Value {
    let shown: Map<String, Value> = entries_in(record)
        .into_iter()
        .map(|(key, entry)| {
            let mut out = shown(&entry, "asked");
            if let Some(page) = &entry.page {
                out["state"] = json!("ready");
                out["url"] = json!(format!("/visual/{}", page.id));
                out["title"] = json!(page.title);
            }
            (key, out)
        })
        .collect();
    Value::Object(shown)
}

/// The page's requests as they stand now, by question key: `asked` (with `canUnsend`), `working`,
/// `ready` (with `url` and `title`) or `failed` (with `failure`); `late` when none came for long.
pub(super) fn live(state: &AppState, id: &str, record: &Value) -> Value {
    if entries_in(record).is_empty() {
        return json!({});
    }
    let db = crate::storage::open_gxserver_database(&state.paths).ok();
    let mut out = live_in(&state.paths.root_dir, db.as_deref(), id, record);
    if crate::session_chat_notice::screenshot_mode_on_at(&state.paths) {
        super::broadcast_mask::mask_card_pages(&mut out);
    }
    out
}

/// `live` for the page `id`, whose record does not hold its own id.
fn live_in(root: &std::path::Path, db: Option<&Connection>, id: &str, record: &Value) -> Value {
    let entries = entries_in(record);
    let mut out = Map::new();
    for (key, entry) in entries {
        let one = if let Some(made) = &entry.page {
            // Its page was deleted: the card can ask for another.
            let Some(page) = newest(root, made) else {
                continue;
            };
            let mut one = shown(&entry, "ready");
            one["url"] = json!(format!("/visual/{}", page.id));
            one["title"] = json!(page.title);
            one
        } else {
            let origin = (!entry.origin.is_empty())
                .then(|| read_record(root, &entry.origin))
                .flatten();
            let job = job_in(origin.as_ref().unwrap_or(record), &entry.ask);
            let row = db.and_then(|db| queue_row(db, entry.home(id), &entry.ask));
            let mut one = match (&job, &row) {
                // It is in the queue, whatever its job heard of that.
                (_, Some(row)) if row.state == "queued" => {
                    let mut one = shown(&entry, "asked");
                    one["canUnsend"] = json!(true);
                    one
                }
                (Some(job), _) if job.failure.is_some() => {
                    let mut one = shown(&entry, "failed");
                    one["failure"] = json!(job.failure);
                    one
                }
                (Some(job), _) => {
                    let mut one = shown(&entry, "asked");
                    one["canUnsend"] = json!(job.held);
                    one
                }
                (None, Some(row)) if row.state == "failed" => {
                    let mut one = shown(&entry, "failed");
                    one["failure"] = json!("The agent's chat did not take it.");
                    one
                }
                // An agent on another computer: this one can't see when it starts.
                _ if entry.to_state.starts_with("remote") => shown(&entry, "asked"),
                _ => shown(&entry, "working"),
            };
            if one["state"] != "failed" && now_ms() - entry.at_ms > LATE_MS {
                one["late"] = json!(true);
            }
            one
        };
        out.insert(key, one);
    }
    Value::Object(out)
}

/// What the page sent along of the card: its heading, links and text as the reader sees them.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Asked {
    key: String,
    /// The questions on the card.
    keys: Vec<String>,
    title: String,
    text: String,
    links: Vec<String>,
    answers: Map<String, Value>,
    /// The questions whose answer is still the page's own suggestion.
    untouched: Vec<String>,
}

fn one_line(text: &str, max: usize) -> String {
    clip_chars(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// JSON that can't close the message's tag or open another.
fn data(value: &Value) -> String {
    serde_json::to_string_pretty(value)
        .unwrap_or_default()
        .replace('<', "\\u003c")
}

/// One question of the card, with what the reader has on it so far.
fn question_data(question: &PageQuestion, asked: &Asked) -> Value {
    let mut out = json!({"question": question.title});
    if !question.tag.is_empty() {
        out["tag"] = json!(question.tag);
    }
    let choices: Vec<&str> = question
        .choices
        .iter()
        .map(|choice| choice.value.as_str())
        .collect();
    if !choices.is_empty() {
        out["choices"] = json!(choices);
    }
    let own = cards::own_answers(&asked.answers, &question.key, "");
    for (name, value) in own {
        if value == json!(ghostex_gx_visual::questions::SKIPPED) {
            continue;
        }
        let name = if !name.is_empty() {
            format!(
                "note so far{}",
                name.trim_end_matches(ghostex_gx_visual::questions::NOTE_SUFFIX)
            )
        } else if asked.untouched.contains(&question.key) {
            "preselected by you, not picked by the user".to_string()
        } else {
            "picked so far".to_string()
        };
        out[name] = value;
    }
    out
}

/// The message the page's agent gets. `reports` is whether its Ghostex has this page, so that
/// `--about` finds the card.
fn message(
    id: &str,
    page_title: &str,
    ask: &str,
    asked: &Asked,
    questions: &[&PageQuestion],
    open: usize,
    reports: bool,
) -> String {
    let tag = questions
        .first()
        .map(|question| question.tag.trim())
        .filter(|tag| !tag.is_empty() && !tag.contains(char::is_whitespace));
    let tags = tag.map_or(String::new(), |tag| {
        format!(" tags=\"{}\"", cards::escape_attribute(tag))
    });
    let notes: Vec<&str> = asked
        .answers
        .iter()
        .filter(|(key, _)| key.ends_with(ghostex_gx_visual::questions::NOTE_SUFFIX))
        .filter_map(|(_, value)| value.as_str())
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .collect();
    let mut request = Map::new();
    request.insert("Live page about this card".into(), json!(asked.title));
    if !notes.is_empty() {
        request.insert("Note so far".into(), json!(notes.join("\n")));
    }
    let mut card = json!({
        "questions": questions
            .iter()
            .map(|question| question_data(question, asked))
            .collect::<Vec<_>>(),
    });
    if !asked.links.is_empty() {
        card["links"] = json!(asked.links);
    }
    if !asked.text.is_empty() {
        card["text"] = json!(asked.text);
    }
    let about = if reports {
        format!(" --about {id}#{}", tag.unwrap_or(ask))
    } else {
        String::new()
    };
    format!(
        "<ghostex-page-card page=\"{id}\" title=\"{title}\"{tags} open=\"{open}\" asks=\"live-page\" ask=\"{ask}\">\n\
         {request}\n\
         The user wants a Live page about this card. They have not answered it: the question stays open, so don't act on it, and don't retire or replace the page it is on.\n\
         The card:\n\
         {card}\n\
         Explain this one card in plain words: what happens now, what each answer would change, and what you recommend. Show pictures where they help. Leave the question itself on the page it is on.\n\
         Publish it with: ghostex show <file.html>{about}\n\
         </ghostex-page-card>",
        title = cards::escape_attribute(page_title),
        request = data(&Value::Object(request)),
        card = data(&card),
    )
}

const NOT_READ: Refusal = Refusal(StatusCode::BAD_REQUEST, "The card could not be read.");
const STARTED: Refusal = Refusal(
    StatusCode::CONFLICT,
    "The agent already started on this Live page.",
);
const ON_ITS_WAY: Refusal = Refusal(
    StatusCode::CONFLICT,
    "It is just reaching the agent. Try again in a moment.",
);

/// Whether a request can be made for the entry's card again.
fn may_ask_again(shown: &Value) -> bool {
    shown.is_null() || shown["state"] == "failed" || shown["late"] == true
}

/// What follows a press.
pub(super) enum Next {
    Nothing,
    /// The job to start, on this page.
    Start(String),
    /// The job of this page to try once more, as it is.
    Again(String, String),
}

/// Whether the failed request `entry` may have reached its agent all the same (one on another
/// computer that did not answer): it goes once more under its own id then, which a chat takes once.
fn may_be_there(root: &std::path::Path, id: &str, entry: &CardPage) -> bool {
    read_record(root, entry.home(id))
        .and_then(|record| job_in(&record, &entry.ask)?.failure)
        .is_some_and(|reason| delivery::may_have_arrived(&reason))
}

/// `{"op": "live-page", "key", "keys", "title", "links", "text", "answers", "untouched"}`.
fn ask(state: &AppState, id: &str, body: &Value) -> Result<Next, Refusal> {
    let mut asked: Asked = serde_json::from_value(body.clone()).map_err(|_| NOT_READ)?;
    let root = &state.paths.root_dir;
    let record = read_record(root, id).ok_or(cards::GONE)?;
    let all = stored_page_questions(root, id).unwrap_or_default();
    let mine: Vec<&PageQuestion> = all
        .iter()
        .filter(|question| question.key == asked.key || asked.keys.contains(&question.key))
        .collect();
    if !mine.iter().any(|question| question.key == asked.key) {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            "That card isn't on this page.",
        ));
    }
    asked.title = one_line(&asked.title, TITLE_MAX_CHARS);
    asked.links.retain(|link| {
        (link.starts_with("https://") || link.starts_with("http://"))
            && link.chars().count() <= LINK_MAX_CHARS
    });
    asked.links.truncate(MAX_LINKS);
    asked.text = clip_chars(asked.text.trim(), TEXT_MAX_CHARS);
    if crate::session_chat_notice::screenshot_mode_on_at(&state.paths) {
        // The page shows masked words then; the agent has the page's own.
        asked.title = String::new();
        asked.text = String::new();
        asked.links = Vec::new();
    }
    if asked.title.is_empty() {
        asked.title = one_line(&mine[0].title, TITLE_MAX_CHARS);
    }
    let server_id = state.metadata.server_id.as_str();
    let target = crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| super::user_actions::resolve_page_target(&db, server_id, &record))
        .filter(|target| target.can_ask_for_changes)
        .ok_or(Refusal(
            StatusCode::CONFLICT,
            "The chat this page came from is gone, so nobody can make a page about it.",
        ))?;
    let ask = format!("{JOB_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let now = live(state, id, &record);
    let wait = cards::unsend_ms(&state.paths);
    let unsure = entries_in(&record)
        .into_iter()
        .find(|(key, _)| *key == asked.key)
        .map(|(_, entry)| entry)
        .filter(|entry| may_be_there(root, id, entry));
    let mut refused = None;
    let done = update_answers_record(root, id, |record| {
        let outcome = (|| {
            cards::check_page(record)?;
            if mine
                .iter()
                .any(|question| cards::is_sent(record, &question.key))
            {
                return Err(cards::ALREADY_SENT);
            }
            let mut entries = entries_in(record);
            let earlier = entries
                .iter()
                .position(|(key, _)| *key == asked.key)
                .map(|at| entries.remove(at).1);
            if let Some(earlier) = &earlier {
                // `now` was read before the lock: another press may have come first.
                if job_in(record, &earlier.ask).is_some_and(|job| job.failure.is_none())
                    || !may_ask_again(&now[&asked.key])
                {
                    return Err(Refusal(
                        StatusCode::CONFLICT,
                        "A Live page about this card is already on its way.",
                    ));
                }
                if earlier.asks >= MAX_ASKS {
                    return Err(Refusal(
                        StatusCode::CONFLICT,
                        "This card asked too many times. Write to the agent in the chat instead.",
                    ));
                }
            }
            if let Some(earlier) = earlier.as_ref().filter(|earlier| {
                unsure
                    .as_ref()
                    .is_some_and(|unsure| unsure.ask == earlier.ask)
            }) {
                let mut entry = earlier.clone();
                entry.at_ms = now_ms();
                entry.asks += 1;
                entries.push((asked.key.clone(), entry));
                write_entries(record, &entries);
                return Ok(Some(earlier.clone()));
            }
            let waiting = entries
                .iter()
                .filter(|(key, entry)| entry.page.is_none() && !may_ask_again(&now[key]))
                .count();
            if waiting >= MAX_WAITING {
                return Err(Refusal(
                    StatusCode::CONFLICT,
                    "Many Live pages are on their way from this page. Wait for some of them first.",
                ));
            }
            let text = message(
                id,
                cards::page_title(record),
                &ask,
                &asked,
                &mine,
                all.len().saturating_sub(cards::sent_count(record)),
                target.server_id == server_id,
            );
            if super::answers::too_long_for_agent(&text) {
                return Err(Refusal(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    super::answers::ANSWERS_TOO_LONG,
                ));
            }
            entries.push((
                asked.key.clone(),
                CardPage {
                    ask: ask.clone(),
                    tag: mine[0].tag.trim().to_string(),
                    title: asked.title.clone(),
                    to: target.title.clone(),
                    to_state: target.state.clone(),
                    at_ms: now_ms(),
                    asks: earlier.as_ref().map_or(0, |earlier| earlier.asks) + 1,
                    ..CardPage::default()
                },
            ));
            write_entries(record, &entries);
            let mut job = Delivery::new(text, true);
            job.held = true;
            job.next_at = now_ms() + wait;
            record["answerDeliveries"][&ask] = json!(job);
            Ok(earlier)
        })();
        outcome.map_err(|refusal| refused = Some(refusal)).ok()
    });
    if let Some(refusal) = refused {
        return Err(refusal);
    }
    let Some(earlier) = done.ok_or(cards::NOT_SAVED)? else {
        return Ok(Next::Start(ask));
    };
    let home = earlier.home(id).to_string();
    if unsure.is_some_and(|unsure| unsure.ask == earlier.ask) {
        return Ok(Next::Again(home, earlier.ask));
    }
    // The new request takes the place of the failed one, in the chat's queue as well.
    drop_failed_job(state, &home, &earlier.ask);
    if let Some(row) = row_of(state, &home, &earlier.ask).filter(|row| row.state == "failed") {
        drop_row(state, &row);
    }
    Ok(Next::Start(ask))
}

fn row_of(state: &AppState, home: &str, ask: &str) -> Option<QueueRow> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    queue_row(&db, home, ask)
}

/// Takes a request out of the chat's queue; false when the chat has begun with it.
fn drop_row(state: &AppState, row: &QueueRow) -> bool {
    use crate::session_chat_queue::{drop_failed_prompt, drop_queued_prompt};
    let dropped = match row.state.as_str() {
        "queued" => drop_queued_prompt(&state.paths, &row.project, &row.session, &row.prompt),
        "failed" => drop_failed_prompt(&state.paths, &row.project, &row.session, &row.prompt),
        _ => false,
    };
    if dropped {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state,
            &row.project,
            &row.session,
        );
    }
    dropped
}

/// Removes the request's job once it has failed, and its notice.
fn drop_failed_job(state: &AppState, home: &str, ask: &str) -> bool {
    let dropped = update_answers_record(&state.paths.root_dir, home, |record| {
        let job = job_in(record, ask).filter(|job| job.failure.is_some())?;
        remove_job(record, ask);
        Some(job)
    });
    let was = dropped.is_some();
    if was {
        delivery::clear_notice(state, home, ask, dropped);
    }
    was
}

/// Takes the request about the card `key` back while the agent has not started on it.
fn unsend(state: &AppState, id: &str, key: &str) -> Result<(), Refusal> {
    let root = &state.paths.root_dir;
    let record = read_record(root, id).ok_or(cards::GONE)?;
    let Some((_, entry)) = entries_in(&record)
        .into_iter()
        .find(|(known, _)| known == key)
    else {
        return Ok(());
    };
    if entry.page.is_some() {
        return Err(STARTED);
    }
    let home = entry.home(id);
    let mut on_its_way = false;
    let held = update_answers_record(root, home, |record| {
        let job = job_in(record, &entry.ask)?;
        on_its_way = !job.held && job.failure.is_none();
        if !job.held {
            return None;
        }
        remove_job(record, &entry.ask);
        forget_in(record, &entry.ask);
        Some(())
    });
    if on_its_way {
        return Err(ON_ITS_WAY);
    }
    if held.is_none() {
        // It is in the chat's queue, or it failed; both can be true at once.
        let taken = match row_of(state, home, &entry.ask) {
            Some(row) if !drop_row(state, &row) => return Err(STARTED),
            row => row.is_some(),
        };
        if !drop_failed_job(state, home, &entry.ask) && !taken {
            return Err(STARTED);
        }
    }
    forget(root, home, &entry.ask);
    Ok(())
}

fn forget_in(record: &mut Value, ask: &str) -> bool {
    let mut entries = entries_in(record);
    let before = entries.len();
    entries.retain(|(_, entry)| entry.ask != ask);
    if entries.len() == before {
        return false;
    }
    write_entries(record, &entries);
    true
}

/// Runs `change` on the page `id` and every newer version of it, which carry its requests along.
fn on_each_version(
    root: &std::path::Path,
    id: &str,
    mut change: impl FnMut(&mut Value) -> bool,
) -> bool {
    let mut page = Some(id.to_string());
    let mut any = false;
    for _ in 0..REPLACED_MAX_HOPS {
        let Some(at) = page.take() else { break };
        page = read_record(root, &at).and_then(|record| {
            record["replacedBy"]["id"]
                .as_str()
                .filter(|next| is_page_id(next) && *next != at)
                .map(str::to_string)
        });
        any |= update_answers_record(root, &at, |record| change(record).then_some(())).is_some();
    }
    any
}

/// The newer versions of the page `id`, which carry its requests along.
fn newer_versions(root: &std::path::Path, id: &str) -> Vec<(String, Value)> {
    let mut found: Vec<(String, Value)> = Vec::new();
    let mut at = id.to_string();
    let mut record = read_record(root, id);
    while let Some(next) = record
        .as_ref()
        .and_then(|record| record["replacedBy"]["id"].as_str())
        .filter(|next| is_page_id(next) && *next != at && found.len() < REPLACED_MAX_HOPS)
        .map(str::to_string)
    {
        record = read_record(root, &next);
        found.extend(record.clone().map(|record| (next.clone(), record)));
        at = next;
    }
    found
}

/// Whether the reader answered the card of the request `ask` on this version of its page.
fn is_settled(record: &Value, ask: &str) -> bool {
    entries_in(record).iter().any(|(key, entry)| {
        entry.ask == ask && (answered_in(record) || cards::is_sent(record, key))
    })
}

fn forget(root: &std::path::Path, id: &str, ask: &str) {
    on_each_version(root, id, |record| forget_in(record, ask));
}

fn attribute_of<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let head = text.get(..text.find('>')?)?;
    let from = head.find(&format!(" {name}=\""))? + name.len() + 3;
    head[from..].split('"').next()
}

/// A message was removed from a chat's queue by hand: when it was such a request, its card can ask
/// again.
pub(crate) fn note_removed_from_queue(paths: &GxserverPaths, text: &str) {
    let text = text.trim_start();
    if !text.starts_with("<ghostex-page-card ") || attribute_of(text, "asks") != Some("live-page") {
        return;
    }
    if let (Some(page), Some(ask)) = (attribute_of(text, "page"), attribute_of(text, "ask")) {
        if is_page_id(page) {
            forget(&paths.root_dir, page, ask);
        }
    }
}

/// The reader answered cards that still had a request waiting: the agent gets the answer instead of
/// being told that there is none. A page the agent is making already comes all the same.
pub(super) fn settle_answered(state: &AppState, id: &str) {
    let Some(record) = read_record(&state.paths.root_dir, id) else {
        return;
    };
    let answered = answered_in(&record);
    for (key, entry) in entries_in(&record) {
        if entry.page.is_none() && (answered || cards::is_sent(&record, &key)) {
            let _ = unsend(state, id, &key);
        }
    }
}

/// A request reached the chat's queue. A card answered while it was on its way there, on any version
/// of its page, takes it back now.
pub(super) fn settle_delivered(state: &AppState, id: &str) {
    settle_answered(state, id);
    for (page, _) in newer_versions(&state.paths.root_dir, id) {
        settle_answered(state, &page);
    }
}

/// Ends a request's Unsend window: from here on it goes to the chat's queue. Answers whether the
/// record could be written.
pub(super) fn claim(state: &AppState, id: &str, ask: &str) -> bool {
    let root = &state.paths.root_dir;
    let settled_later =
        (newer_versions(root, id).iter()).any(|(_, record)| is_settled(record, ask));
    let claimed = update_answers_record(root, id, |record| {
        let mut job = job_in(record, ask)?;
        if !job.held || job.next_at > now_ms() {
            return Some(());
        }
        let known = entries_in(record).iter().any(|(_, entry)| entry.ask == ask);
        if !known || settled_later || is_settled(record, ask) {
            remove_job(record, ask);
            forget_in(record, ask);
            return Some(());
        }
        job.held = false;
        job.next_at = 0;
        record["answerDeliveries"][ask] = json!(job);
        Some(())
    });
    claimed.is_some() || read_record(root, id).is_none_or(|record| job_in(&record, ask).is_none())
}

/// The route's part for both presses.
pub(super) fn answer(state: &AppState, id: &str, body: &Value) -> Result<Next, Refusal> {
    if body["op"] == "unsend-live-page" {
        let key = body["key"].as_str().ok_or(NOT_READ)?;
        return unsend(state, id, key).map(|()| Next::Nothing);
    }
    ask(state, id, body)
}

pub(super) fn is_op(body: &Map<String, Value>) -> bool {
    matches!(
        body.get("op").and_then(Value::as_str),
        Some("live-page" | "unsend-live-page")
    )
}

/// Copies the requests of a page to the one that replaces it, onto the same questions (`same`, as
/// for sent cards).
pub(super) fn carry(
    old_id: &str,
    old: &Value,
    new: &mut Value,
    same: impl Fn(&str, &str, &str) -> Option<(String, String, String)>,
) -> bool {
    let mut entries = entries_in(new);
    let before = entries.len();
    for (key, entry) in entries_in(old) {
        let Some((new_key, tag, _)) = same(&key, &entry.tag, &entry.title) else {
            continue;
        };
        if entries.iter().any(|(known, _)| *known == new_key) {
            continue;
        }
        let origin = if entry.origin.is_empty() {
            old_id.to_string()
        } else {
            entry.origin.clone()
        };
        entries.push((
            new_key,
            CardPage {
                tag,
                origin,
                ..entry
            },
        ));
    }
    if entries.len() == before {
        return false;
    }
    write_entries(new, &entries);
    true
}

/// `ghostex show --about <page>#<card>`: the page `made` is the one a card asked for. Answers why it
/// could not be put on the card.
pub(super) fn note_made(
    state: &AppState,
    caller: &crate::security::Principal,
    about: &str,
    made_id: &str,
    made_title: &str,
) -> Result<(), String> {
    let (page, wanted) = about.split_once('#').unwrap_or((about, ""));
    let wanted = wanted.trim();
    let id = super::retire::page_id_of(page)
        .filter(|_| !wanted.is_empty())
        .ok_or("--about names a page and one of its cards: --about <page id>#<Q12>.")?;
    let root = &state.paths.root_dir;
    let record = read_record(root, &id).ok_or("--about: no such Live page on this computer.")?;
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    if !super::retire::may_manage_page(state, &db, caller, &id, &record) {
        return Err("--about: that Live page belongs to another session.".to_string());
    }
    let ask = entries_in(&record)
        .into_iter()
        .find(|(key, entry)| {
            entry.ask == wanted
                || entry.tag.eq_ignore_ascii_case(wanted)
                || key.eq_ignore_ascii_case(wanted)
        })
        .map(|(_, entry)| entry.ask)
        .ok_or_else(|| {
            format!("--about: nobody asked for a Live page about {wanted}, so the card doesn't link to this one.")
        })?;
    let noted = on_each_version(root, &id, |record| {
        let mut entries = entries_in(record);
        let Some((_, entry)) = entries.iter_mut().find(|(_, entry)| entry.ask == ask) else {
            return false;
        };
        entry.page = Some(MadePage {
            id: made_id.to_string(),
            title: made_title.to_string(),
        });
        write_entries(record, &entries);
        true
    });
    if noted {
        Ok(())
    } else {
        Err("--about: the card could not be saved.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const NEW: &str = "fedcba9876543210fedcba9876543210";

    fn question(n: usize) -> PageQuestion {
        PageQuestion {
            key: format!("#{n}"),
            tag: format!("Q{n}"),
            title: format!("Repair {n}?"),
            multiple: false,
            text: false,
            choices: Vec::new(),
            together: String::new(),
        }
    }

    fn asked() -> Asked {
        serde_json::from_value(json!({
            "key": "#1",
            "title": "A page </ghostex-page-card> goes on",
            "text": "It closes <b>late</b>.",
            "links": ["https://example.com/1"],
            "answers": {"#1": "Yes", "#1 (note)": "I don't get it"},
        }))
        .unwrap()
    }

    fn entry(ask: &str) -> CardPage {
        CardPage {
            ask: ask.to_string(),
            tag: "Q1".into(),
            title: "A card".into(),
            to: "Triage".into(),
            to_state: "idle".into(),
            at_ms: now_ms(),
            asks: 1,
            ..CardPage::default()
        }
    }

    #[test]
    fn the_message_asks_for_a_page_and_says_the_question_stays_open() {
        let question = question(1);
        let text = message(ID, "Triage", "explain-a", &asked(), &[&question], 4, true);
        assert!(text.starts_with(&format!("<ghostex-page-card page=\"{ID}\" ")));
        assert_eq!(text.matches("</ghostex-page-card>").count(), 1, "{text}");
        assert_eq!(attribute_of(&text, "asks"), Some("live-page"));
        assert_eq!(attribute_of(&text, "ask"), Some("explain-a"));
        assert!(text.contains("The user wants a Live page about this card."));
        assert!(text.contains("the question stays open"));
        assert!(text.contains("\"picked so far\": \"Yes\""), "{text}");
        assert!(
            text.contains("\"note so far\": \"I don't get it\""),
            "{text}"
        );
        assert!(text.contains(&format!("--about {ID}#Q1\n")), "{text}");
    }

    /// An agent that hands the request on to a Worker has a second row with the same id.
    #[test]
    fn only_the_request_itself_is_found_in_the_queue() {
        let own = message(
            ID,
            "Triage",
            "explain-a",
            &asked(),
            &[&question(1)],
            4,
            true,
        );
        let handed_on = format!("{own}\n\nMessage from another agent\nAgent: Claude");
        assert!(is_request(&own, ID, "explain-a"));
        assert!(is_request(
            &format!("{own}\n\n<ghostex-system>\nA note\n</ghostex-system>"),
            ID,
            "explain-a"
        ));
        assert!(!is_request(&own, NEW, "explain-a"));
        assert!(!is_request(&own, ID, "explain-b"));
        assert!(!is_request(&handed_on, ID, "explain-a"));
        assert!(!is_request(
            &format!("Please do this:\n{own}"),
            ID,
            "explain-a"
        ));

        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE session_chat_queued_prompts (promptId TEXT, projectId TEXT, sessionId TEXT, state TEXT, text TEXT, createdAt TEXT)",
        )
        .unwrap();
        let add = |prompt: &str, text: &str, at: &str| {
            db.execute(
                "INSERT INTO session_chat_queued_prompts VALUES (?1, 'P', 'S', 'queued', ?2, ?3)",
                params![prompt, text, at],
            )
            .unwrap();
        };
        add("worker", &handed_on, "2");
        assert!(queue_row(&db, ID, "explain-a").is_none());
        add("own", &own, "1");
        assert_eq!(queue_row(&db, ID, "explain-a").unwrap().prompt, "own");

        // The card says so too, on its page and on the one that replaced it: it waits, and can still
        // be unsent. A page's record holds no id.
        let root = std::path::Path::new("/nonexistent");
        let key = "#9".to_string();
        let mut record = json!({"title": "Triage"});
        write_entries(&mut record, &vec![(key.clone(), entry("explain-a"))]);
        let shown = &live_in(root, Some(&db), ID, &record)[&key];
        assert_eq!(shown["state"], "asked", "{shown}");
        assert_eq!(shown["canUnsend"], true, "{shown}");
        let mut carried = entry("explain-a");
        carried.origin = ID.into();
        write_entries(&mut record, &vec![(key.clone(), carried)]);
        let shown = &live_in(root, Some(&db), NEW, &record)[&key];
        assert_eq!(shown["state"], "asked", "{shown}");
        // Once the chat took the row, the agent has it.
        db.execute("DELETE FROM session_chat_queued_prompts", [])
            .unwrap();
        let shown = &live_in(root, Some(&db), NEW, &record)[&key];
        assert_eq!(shown["state"], "working", "{shown}");
    }

    /// The old page never hears of an answer given on the one that replaced it.
    #[test]
    fn a_request_is_settled_by_an_answer_on_a_newer_page() {
        let mut record = json!({"id": NEW});
        write_entries(&mut record, &vec![("#9".into(), entry("explain-a"))]);
        assert!(!is_settled(&record, "explain-a"));
        record["answeredAt"] = json!("2026-12-30T08:00:00Z");
        assert!(is_settled(&record, "explain-a"));
        assert!(!is_settled(&record, "explain-b"));
        let mut carried = entry("explain-a");
        assert_eq!(carried.home(NEW), NEW);
        carried.origin = ID.into();
        assert_eq!(carried.home(NEW), ID);
    }

    #[test]
    fn a_suggestion_nobody_touched_is_not_the_users_pick() {
        let question = question(1);
        let mut asked = asked();
        asked.untouched = vec!["#1".into()];
        let text = message(ID, "Triage", "explain-a", &asked, &[&question], 4, true);
        assert!(!text.contains("picked so far"), "{text}");
        assert!(text.contains("not picked by the user"), "{text}");
    }

    #[test]
    fn a_card_without_a_tag_is_named_by_its_request_and_another_computer_gets_no_about() {
        let mut question = question(1);
        question.tag = String::new();
        let here = message(ID, "Triage", "explain-a", &asked(), &[&question], 1, true);
        assert!(
            here.contains(&format!("--about {ID}#explain-a\n")),
            "{here}"
        );
        let there = message(ID, "Triage", "explain-a", &asked(), &[&question], 1, false);
        assert!(!there.contains("--about"), "{there}");
    }

    #[test]
    fn a_request_goes_along_to_the_page_that_replaces_its_own_and_can_be_forgotten() {
        let mut old = json!({"id": ID});
        write_entries(&mut old, &vec![("#1".into(), entry("explain-a"))]);
        let mut new = json!({"id": NEW});
        let same = |_: &str, tag: &str, title: &str| {
            Some(("#9".to_string(), tag.to_string(), title.to_string()))
        };
        assert!(carry(ID, &old, &mut new, same));
        assert!(!carry(ID, &old, &mut new, same));
        let carried = entries_in(&new);
        assert_eq!(carried[0].0, "#9");
        assert_eq!(carried[0].1.origin, ID);
        assert!(!forget_in(&mut new, "explain-b"));
        assert!(forget_in(&mut new, "explain-a"));
        assert!(new.get(RECORD_KEY).is_none());
    }

    #[test]
    fn the_served_page_always_says_that_requests_are_taken_and_links_a_page_that_is_there() {
        assert_eq!(served(&json!({"id": ID})), json!({}));
        let mut record = json!({"id": ID});
        let mut one = entry("explain-a");
        one.page = Some(MadePage {
            id: NEW.into(),
            title: "About it".into(),
        });
        write_entries(&mut record, &vec![("#1".into(), one)]);
        let served = served(&record);
        assert_eq!(served["#1"]["state"], "ready");
        assert_eq!(served["#1"]["url"], format!("/visual/{NEW}"));
    }

    #[test]
    fn only_a_failed_or_late_request_is_made_again() {
        assert!(may_ask_again(&Value::Null));
        assert!(may_ask_again(&json!({"state": "failed"})));
        assert!(may_ask_again(&json!({"state": "working", "late": true})));
        assert!(!may_ask_again(&json!({"state": "working"})));
        assert!(!may_ask_again(&json!({"state": "ready"})));
    }
}
