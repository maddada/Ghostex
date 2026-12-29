//! An agent's suggestion on its way into the Inbox (`ghostex needs-you suggest`): its type, how
//! many a thread may send for one task, and whether it is one the project already has.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of a prompt that has agents complain when they finish a task: "I like this prompt in this
//! image. Please, let's do it, but as suggestions ... the worker threads can ... just directly send
//! those suggestions or optimizations, as we said, those complaints, to the inbox of the user so he
//! can just action on them very quickly." A thread sends at most two for a task, straight to its
//! coordinator's Inbox and without waking the coordinator, and nothing starts until the user
//! presses Do it (Queue it since the same day, suggestion_queue.rs), so there is no nightly run. Then, of agents "suggesting the same thing or sharing the same
//! risk multiple times", the recommended way on the page (Q3036): the project has one list of
//! suggestions, and the agent is shown the closest earlier ones and says whether its own is the
//! same, belongs with one, or is new. The same thing is one card (suggestion_cards.rs); what the
//! user dismissed stays away unless the agent says what is different now, which the card shows;
//! what comes up again after its fix is a new card that says so; and what somebody is working on
//! goes to that work.
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! No rule on the words can decide this: strict enough to join nothing wrong, it finds none of the
//! real repeats. The agent that saw the problem can, but shown only "same" or "new" it called most
//! repeats new, because two agents rarely hit exactly the same example. "Belongs with" and knowing
//! that joining loses nothing fixed that. A suggestion is saved before the question, so one whose
//! agent never answers still reaches the user, as new.

use ghostex_gx_protocol::{suggestion_ratings, suggestion_types};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::Arc;

use super::api::{bad, changed, session_of};
use super::store::{self, NeedsYouRecord, StatusNote, RUNTIME_KEY};
use super::suggestion_cards::{Handled, Report};
use super::suggestion_likeness::CLOSE;
use super::suggestion_pool::{self as pool, Known, Place};
use super::{suggestion_answers, suggestion_lines};
use crate::coordinators::SessionKey;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

const MOST_PER_TASK: usize = 2;
/// One line in the Inbox.
const MAX_TITLE_CHARS: usize = 90;
/// How long the agent has to say whether its suggestion is one of the earlier ones.
const ASK_MINUTES: i64 = 3;
/// One the user answered is being worked on: it stays away this long, then it may be back for real.
const ANSWERED_QUIET_DAYS: i64 = 14;
/// From here on one the user dismissed is close enough that a new one says what is different.
const DISMISSED_CLOSE: f64 = 0.3;

/// A suggestion saved but not listed yet: its agent is asked whether the project has it already.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Held {
    pub(crate) until: String,
    /// The dismissed one it is close to, which its card names if the agent never answers.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) dismissed: String,
}

/// What became of a suggestion an agent sent.
enum Outcome {
    /// A card of its own.
    Added(StatusNote),
    /// On another card: the same thing again, or what belongs with it.
    Joined {
        note: StatusNote,
        reference: String,
        related: bool,
    },
    /// The user is done with it; nothing was sent.
    Handled { reference: String, handled: Handled },
    /// Somebody is working on it, and it is a step of that work now.
    Working { reference: String, title: String },
    /// Saved, and the agent is asked about these.
    Asked { id: String, near: Vec<Known> },
    /// Saved, and the agent is asked what is different from the one the user dismissed.
    WhatIsDifferent {
        id: String,
        reference: String,
        handled: Handled,
    },
}

enum Answer<'a> {
    None,
    Same(&'a str),
    Belongs(&'a str),
    /// With what is different now, when it says so.
    New(&'a str),
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
}

/// "12 Dec", as the user's own computer counts days.
fn day(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at).map_or_else(
        |_| "an earlier day".to_string(),
        |at| {
            at.with_timezone(&chrono::Local)
                .format("%-d %b")
                .to_string()
        },
    )
}

fn no_such(reference: &str) -> DomainStateError {
    bad(format!("There is no suggestion {reference} to join."))
}

/// One suggestion being placed.
struct Placing<'a> {
    state: &'a AppState,
    db: &'a rusqlite::Connection,
    repository: &'a DomainRepository<'a>,
    /// Whose Inbox it goes in, and who sent it.
    owner: &'a SessionKey,
    caller: &'a SessionKey,
    record: NeedsYouRecord,
    /// Its card, when it was saved before.
    card: Option<String>,
    /// Its words, with the agent that sent it.
    report: Report,
    /// The thread's name on its card, empty for a chat's own suggestion.
    thread: &'a str,
    now: String,
}

impl Placing<'_> {
    fn save(&self) -> Result<(), DomainStateError> {
        store::write(self.db, &self.owner.0, &self.owner.1, &self.record)?;
        changed(
            self.state,
            self.db,
            self.repository,
            &self.owner.0,
            &self.owner.1,
            &self.record,
        );
        Ok(())
    }

    /// Its card, written now unless it was saved before. `lead` is the line that says what came
    /// before it.
    fn own_card(&mut self, lead: &str, held: Option<Held>) -> Result<StatusNote, DomainStateError> {
        let fresh = self.card.is_none();
        let (id, note) = crate::session_chat_queue::with_write_tx(self.db, |db| {
            // Re-read inside the write transaction when creating a new card so `status_last`
            // cannot collide across processes.
            if fresh {
                let tx_repo = DomainRepository::new(db, self.repository.server_id.as_str());
                let session = session_of(&tx_repo, &self.owner.0, &self.owner.1)?;
                self.record = NeedsYouRecord::of(&session);
            }
            let id = match &self.card {
                Some(id) => id.clone(),
                None => {
                    let word = suggestion_types::parse(&self.report.kind)
                        .map_or("Suggestion", |kind| kind.word);
                    let title = format!("{word}: {}", self.report.title);
                    self.record
                        .add_status_with_kind(
                            &title,
                            &self.report.detail,
                            self.thread,
                            &self.now,
                            "suggestion",
                        )?
                        .id
                }
            };
            let note = self
                .record
                .open_suggestion(&id)
                .ok_or_else(|| bad("The suggestion was not kept."))?;
            if fresh {
                note.reported_by = vec![Report {
                    title: String::new(),
                    detail: String::new(),
                    ..self.report.clone()
                }];
                note.priority = self.report.priority.clone();
            }
            note.held = held;
            if !lead.is_empty() {
                note.detail = format!("{lead}\n\n{}", note.detail).trim().to_string();
            }
            let note = note.clone();
            store::write(db, &self.owner.0, &self.owner.1, &self.record)?;
            Ok((id, note))
        })?;
        self.card = Some(id);
        changed(
            self.state,
            self.db,
            self.repository,
            &self.owner.0,
            &self.owner.1,
            &self.record,
        );
        Ok(note)
    }

    /// Everything it brings to another card; its own card, if it had one, is gone then.
    fn reports(&mut self) -> Vec<Report> {
        let saved = (self.card.take()).and_then(|id| self.record.take_suggestion(&id));
        let mut reports = saved.unwrap_or_else(|| vec![self.report.clone()]);
        // A card from before the reports were kept names nobody.
        if let Some(first) = reports.first_mut().filter(|one| one.session.is_empty()) {
            first.session = self.report.session.clone();
            first.name = self.report.name.clone();
        }
        reports
    }

    /// Puts it on open card `id` of `holder`.
    fn join(
        &mut self,
        holder: &SessionKey,
        id: &str,
        related: bool,
    ) -> Result<StatusNote, DomainStateError> {
        let had_card = self.card.is_some();
        let reports = self.reports();
        if holder == self.owner {
            let note = self
                .record
                .join_suggestion(id, reports, related, &self.now)
                .ok_or_else(|| no_such(id))?;
            self.save()?;
            return Ok(note);
        }
        let session = session_of(self.repository, &holder.0, &holder.1)?;
        let mut record = NeedsYouRecord::of(&session);
        let note = record
            .join_suggestion(id, reports, related, &self.now)
            .ok_or_else(|| no_such(id))?;
        store::write(self.db, &holder.0, &holder.1, &record)?;
        changed(
            self.state,
            self.db,
            self.repository,
            &holder.0,
            &holder.1,
            &record,
        );
        if had_card {
            self.save()?;
        }
        Ok(note)
    }

    /// Takes its card away again: its words stay on the project's list under `reference`.
    fn give_up(&mut self, reference: &str) -> Result<(), DomainStateError> {
        suggestion_lines::keep(
            self.db,
            &pool::main_project(self.db, &self.owner.0),
            self.caller,
            &self.report,
            reference,
        );
        if let Some(id) = self.card.take() {
            self.record.take_suggestion(&id);
            self.save()?;
        }
        Ok(())
    }

    /// A card of its own that also holds report line `id`.
    fn with_line(&mut self, id: i64, related: bool) -> Result<StatusNote, DomainStateError> {
        let main = pool::main_project(self.db, &self.owner.0);
        let line = suggestion_lines::of_project(self.db, &main)
            .into_iter()
            .find(|line| line.id == id);
        let note = self.own_card("", None)?;
        let Some(line) = line else {
            return Ok(note);
        };
        let sent = note.sent_at.clone();
        suggestion_lines::joined(self.db, id, &note.id);
        let joined = self
            .record
            .join_suggestion(&note.id, vec![line.into_report()], related, &self.now)
            .ok_or_else(|| no_such(&note.id))?;
        // The card is new anyway: the earlier line moves it nowhere.
        if let Some(card) = self.record.open_suggestion(&note.id) {
            card.sent_at = sent;
            card.raised_at.clear();
        }
        self.save()?;
        Ok(joined)
    }

    fn same(&mut self, one: &Known) -> Result<Outcome, DomainStateError> {
        match &one.place {
            Place::Card { owner, id } | Place::Queued { owner, id } => {
                let note = self.join(owner, id, false)?;
                Ok(Outcome::Joined {
                    note,
                    reference: one.reference.clone(),
                    related: false,
                })
            }
            Place::Done(handled) => {
                let on = day(&handled.at);
                if !handled.answered && self.report.kind == "risk" && !handled.risk {
                    let lead = format!(
                        "You dismissed \u{201c}{}\u{201d} on {on}. This time it is a risk.",
                        handled.title
                    );
                    return self.own_card(&lead, None).map(Outcome::Added);
                }
                let quiet = chrono::DateTime::parse_from_rfc3339(&handled.at).is_ok_and(|at| {
                    chrono::Utc::now().signed_duration_since(at).num_days() < ANSWERED_QUIET_DAYS
                });
                if handled.answered && !quiet {
                    let lead = format!(
                        "**It came back.** You answered \u{201c}{}\u{201d} on {on}.",
                        handled.title
                    );
                    return self.own_card(&lead, None).map(Outcome::Added);
                }
                self.give_up(&one.reference)?;
                Ok(Outcome::Handled {
                    reference: one.reference.clone(),
                    handled: handled.clone(),
                })
            }
            Place::Work {
                coordinator,
                number,
                finished,
            } => {
                if finished.is_none() && self.tell_work(coordinator, *number) {
                    self.give_up(&one.reference)?;
                    return Ok(Outcome::Working {
                        reference: one.reference.clone(),
                        title: one.title.clone(),
                    });
                }
                let lead = format!(
                    "**Came back after the fix.** \u{201c}{}\u{201d} ({}) was finished on {}.",
                    one.title,
                    one.reference,
                    day(finished.as_deref().unwrap_or(&self.now))
                );
                self.own_card(&lead, None).map(Outcome::Added)
            }
            Place::Line(id) => self.with_line(*id, false).map(Outcome::Added),
        }
    }

    fn belongs(&mut self, one: &Known) -> Result<Outcome, DomainStateError> {
        let lead = match &one.place {
            Place::Card { owner, id } => {
                let note = self.join(owner, id, true)?;
                return Ok(Outcome::Joined {
                    note,
                    reference: one.reference.clone(),
                    related: true,
                });
            }
            Place::Line(id) => return self.with_line(*id, true).map(Outcome::Added),
            // The user has decided on that one, so what comes with it is a decision of its own.
            Place::Queued { .. } => {
                format!(
                    "Belongs with \u{201c}{}\u{201d}, which you queued.",
                    one.title
                )
            }
            Place::Done(handled) => format!(
                "Belongs with \u{201c}{}\u{201d}, which you {} on {}.",
                handled.title,
                if handled.answered {
                    "answered"
                } else {
                    "dismissed"
                },
                day(&handled.at)
            ),
            Place::Work { finished, .. } => format!(
                "Belongs with \u{201c}{}\u{201d} ({}), which {}.",
                one.title,
                one.reference,
                finished.as_ref().map_or_else(
                    || "is being worked on".to_string(),
                    |at| format!("was finished on {}", day(at))
                )
            ),
        };
        self.own_card(&lead, None).map(Outcome::Added)
    }

    /// None of the earlier ones. Near one the user dismissed, it says what is different now.
    fn new_one(&mut self, known: &[Known], different: &str) -> Result<Outcome, DomainStateError> {
        let near = pool::closest(known, &self.report.title, &self.report.detail);
        let done = |least: f64, answered_too: bool| {
            near.iter().find_map(|(score, one)| match &one.place {
                Place::Done(handled) if *score >= least && (answered_too || !handled.answered) => {
                    Some((one.reference.clone(), handled.clone()))
                }
                _ => None,
            })
        };
        if different.is_empty() {
            if let Some((reference, handled)) = done(DISMISSED_CLOSE, false) {
                let held = self.held(handled.title.clone(), Some(&handled.at));
                let id = self.own_card("", Some(held))?.id;
                return Ok(Outcome::WhatIsDifferent {
                    id,
                    reference,
                    handled,
                });
            }
            return self.own_card("", None).map(Outcome::Added);
        }
        let lead = done(CLOSE, true).map_or_else(String::new, |(_, handled)| {
            format!(
                "You {} \u{201c}{}\u{201d} on {}. **What is different now:** {different}",
                if handled.answered {
                    "answered"
                } else {
                    "dismissed"
                },
                handled.title,
                day(&handled.at)
            )
        });
        self.own_card(&lead, None).map(Outcome::Added)
    }

    fn held(&self, dismissed: String, at: Option<&str>) -> Held {
        let until = chrono::Utc::now() + chrono::Duration::minutes(ASK_MINUTES);
        Held {
            until: until.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            dismissed: at.map_or_else(String::new, |at| {
                format!(
                    "You dismissed \u{201c}{dismissed}\u{201d} on {}, and this one is close to it.",
                    day(at)
                )
            }),
        }
    }

    /// Saves it unlisted and asks its agent about the closest ones.
    fn ask(&mut self, near: Vec<(f64, &Known)>) -> Result<Outcome, DomainStateError> {
        let dismissed = near.iter().find_map(|(score, one)| match &one.place {
            Place::Done(handled) if *score >= DISMISSED_CLOSE && !handled.answered => Some(handled),
            _ => None,
        });
        let held = match dismissed {
            Some(handled) => self.held(handled.title.clone(), Some(&handled.at)),
            None => self.held(String::new(), None),
        };
        let id = self.own_card("", Some(held))?.id;
        Ok(Outcome::Asked {
            id,
            near: near.into_iter().map(|(_, one)| one.clone()).collect(),
        })
    }

    /// Makes it a step of open item `number` and tells the thread that is working on it now.
    /// Returns whether the item was still open.
    fn tell_work(&self, coordinator: &SessionKey, number: i64) -> bool {
        let Some(threads) =
            crate::coordinators::report_on_item(self.db, coordinator, number, &self.report)
        else {
            return false;
        };
        let from = if self.report.name.is_empty() {
            "Another chat".to_string()
        } else {
            format!("\"{}\"", self.report.name)
        };
        crate::coordinators::record_coordinator_digest(
            self.db,
            coordinator,
            &format!(
                "W{number} has a new step: {from} came across the same thing (\"{}\")",
                self.report.title
            ),
        );
        for (project_id, session_id) in
            crate::coordinators::refresh_coordinator_panels(self.db, self.repository)
        {
            crate::server::republish_session_chat(self.state, &project_id, &session_id);
        }
        let working = threads.into_iter().find(|(project_id, session_id)| {
            (self.repository.get_session(project_id, session_id))
                .ok()
                .flatten()
                .is_some_and(|session| {
                    crate::session_chat_follower::session_chat_hook_working(&session)
                })
        });
        if let Some((project_id, session_id)) = working {
            let message = format!(
                "{from} came across the same thing as your task W{number}: \"{}\"{} It is a step of W{number} now. Cover it too, or say in your report why not.",
                self.report.title,
                if self.report.detail.is_empty() {
                    ".".to_string()
                } else {
                    format!("\n\n{}\n\n", self.report.detail)
                }
            );
            let request_id = format!("suggestion-step-{}", uuid::Uuid::new_v4());
            suggestion_answers::spawn(move |state| async move {
                let _ = crate::visual_pages::deliver_chat_message(
                    &state, project_id, session_id, message, request_id, false, false,
                )
                .await;
            });
        }
        true
    }
}

/// The suggestion's text: what happened, how to see it again and what it cost.
fn detail_of(params: &Map<String, Value>) -> String {
    [
        ("", text(params, "detail")),
        ("**See it:** ", text(params, "see")),
        ("**Cost:** ", text(params, "cost")),
    ]
    .iter()
    .filter(|(_, words)| !words.is_empty())
    .map(|(label, words)| format!("{label}{words}"))
    .collect::<Vec<_>>()
    .join("\n\n")
}

/// `op: "status"` with `kind: "suggestion"`: `title`, `suggestionType`, `detail`, `see` (how to see
/// it again) and `cost`, or `card` (S715) for one saved before; with the agent's answer in `same`
/// or `belongs` (what it joins) or `isNew` (and `different`). `priority` is its rating, which one
/// that was listed without gets on its own (`card` and `priority` alone). `owner` is the session whose Inbox it
/// goes in, `caller` the one that sent it, `name` its thread's name.
pub(super) fn post(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    owner: &SessionKey,
    caller: &SessionKey,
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
    let kind = kind.map_or("", |kind| kind.id);
    let rating = match text(params, "priority") {
        "" => "",
        named => {
            suggestion_ratings::parse(named)
                .ok_or_else(|| {
                    bad(format!(
                        "\"{named}\" is not a rating. Use one of these:\n{}",
                        suggestion_ratings::guide("  ")
                    ))
                })?
                .id
        }
    };
    let title = suggestion_types::plain_title(
        suggestion_types::plain_title(text(params, "title"), ""),
        kind,
    );
    let card = text(params, "card").to_ascii_uppercase();
    let answer = match (text(params, "same"), text(params, "belongs")) {
        ("", "") if params.get("isNew") == Some(&json!(true)) => {
            Answer::New(text(params, "different"))
        }
        ("", "") => Answer::None,
        (same, "") => Answer::Same(same),
        ("", belongs) => Answer::Belongs(belongs),
        _ => return Err(bad("Give --same or --belongs, not both.")),
    };
    if card.is_empty() && title.is_empty() && !matches!(answer, Answer::Same(_)) {
        return Err(bad("Say what the suggestion is about, as a short title."));
    }
    let only_rated = !card.is_empty() && !rating.is_empty() && matches!(answer, Answer::None);
    if !card.is_empty() && !only_rated && matches!(answer, Answer::None) {
        return Err(bad(format!(
            "Say what {card} is: --same <S…>, --belongs <S…> or --new."
        )));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(bad(format!(
            "Keep the title to one line (under {MAX_TITLE_CHARS} characters) and put the rest in --detail."
        )));
    }
    let from_thread = owner != caller;
    let item = from_thread
        .then(|| crate::coordinators::list_work_items(db, owner).ok())
        .flatten()
        .and_then(|items| crate::coordinators::item_of_thread(&items, &caller.0, &caller.1))
        .unwrap_or_default();
    let own_name = Some(name.to_string())
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let session = repository.get_session(&caller.0, &caller.1).ok()??;
            Some(session.get("title")?.as_str()?.to_string())
        })
        .unwrap_or_default();
    let sender = format!("{}:{}", caller.0, caller.1);
    let now = crate::coordinators::now_iso();
    let _lock = store::write_lock();
    let session = session_of(repository, &owner.0, &owner.1)?;
    let mut record = NeedsYouRecord::of(&session);
    let mut report = Report {
        session: sender.clone(),
        name: own_name,
        item,
        at: now.clone(),
        title: title.to_string(),
        detail: detail_of(params),
        kind: kind.to_string(),
        priority: rating.to_string(),
        ..Report::default()
    };
    if only_rated {
        return rate_own(state, db, repository, owner, &card, &report);
    }
    if rating == "p0" && card.is_empty() {
        needs_reason(&report.detail)?;
    }
    if !card.is_empty() {
        let note = record
            .open_suggestion(&card)
            .filter(|note| {
                // A coordinator's own, taken from its reply, names nobody.
                (note.reported_by.first()).map_or(owner == caller, |one| one.session == sender)
            })
            .ok_or_else(|| {
                bad(format!(
                    "{card} is not an open suggestion of yours. If the user already answered it, there is nothing left to do."
                ))
            })?;
        report.title = note.plain_title().to_string();
        report.detail = note.detail.clone();
        report.kind = note.suggestion_type.clone();
        if rating == "p0" {
            needs_reason(&report.detail)?;
        }
        if !rating.is_empty() {
            note.rate(rating, 0, false);
        }
        report.priority = note.priority.clone();
    }
    let pool = pool::gather(db, owner, caller, &card);
    let known = &pool.known;
    let mut placing = Placing {
        state,
        db,
        repository,
        owner,
        caller,
        record,
        card: Some(card).filter(|card| !card.is_empty()),
        report,
        thread: name,
        now,
    };
    let find = |reference: &str| pool::named(known, reference).ok_or_else(|| no_such(reference));
    let outcome = match answer {
        Answer::Same(reference) => {
            let one = find(reference)?;
            let has_card = matches!(one.place, Place::Card { .. } | Place::Queued { .. });
            if placing.report.title.is_empty() && !has_card {
                placing.report.title = one.title.clone();
            }
            placing.same(one)?
        }
        Answer::Belongs(reference) => placing.belongs(find(reference)?)?,
        Answer::None | Answer::New(_) => {
            // Saved before, it was counted then.
            let same = pool::same_title(known, &placing.report.title)
                .filter(|_| matches!(answer, Answer::None));
            if let Some(one) = same {
                placing.same(one)?
            } else {
                if placing.card.is_none() && from_thread {
                    room_for(&pool, &placing.report)?;
                }
                match answer {
                    Answer::New(different) => placing.new_one(known, different)?,
                    _ => {
                        let near =
                            pool::closest(known, &placing.report.title, &placing.report.detail);
                        if near.is_empty() {
                            Outcome::Added(placing.own_card("", None)?)
                        } else {
                            placing.ask(near)?
                        }
                    }
                }
            }
        }
    };
    if let Outcome::Asked { id, .. } | Outcome::WhatIsDifferent { id, .. } = &outcome {
        show_later(owner.clone(), id.clone(), ASK_MINUTES * 60);
    }
    // One that joined a card has that card's rating.
    let own = !matches!(
        outcome,
        Outcome::Joined { .. } | Outcome::Handled { .. } | Outcome::Working { .. }
    );
    let mut answer = outcome_json(outcome, from_thread);
    if placing.report.priority.is_empty() {
        super::suggestion_rater::soon();
        if own {
            answer["unrated"] = json!(true);
        }
    }
    Ok(answer)
}

fn needs_reason(detail: &str) -> Result<(), DomainStateError> {
    if detail.trim().is_empty() {
        return Err(bad(format!(
            "A P0 says in --detail what is lost, broken or unsafe right now. Add that, or rate it lower:\n{}",
            suggestion_ratings::guide("  ")
        )));
    }
    Ok(())
}

/// The agent rates `card`, which it sent before, also as one of several on it. What the user chose
/// stays. The caller holds the write lock.
fn rate_own(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    owner: &SessionKey,
    card: &str,
    report: &Report,
) -> Result<Value, DomainStateError> {
    let (record, answer, changed_it) = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, &owner.0, &owner.1)?;
        let mut record = NeedsYouRecord::of(&session);
        let own = record.open_suggestion(card).and_then(|note| {
            // A coordinator's own, from before the reports were kept, names nobody.
            let index = match note.reported_by.as_slice() {
                [] => Some(0),
                all => (all.iter()).position(|one| one.session == report.session),
            }?;
            Some((note, index))
        });
        let Some((note, index)) = own else {
            return Err(bad(format!(
                "{card} is not an open suggestion of yours. If the user already answered it, there is nothing left to do."
            )));
        };
        if report.priority == "p0" {
            needs_reason(&note.detail)?;
        }
        let changed_it = note.rate(&report.priority, index, false);
        let answer = json!({
            "outcome": "rated",
            "id": note.id,
            "title": note.title,
            "priority": note.priority,
            "byUser": note.rated_by_user,
            "status": true,
        });
        if changed_it {
            store::write(db, &owner.0, &owner.1, &record)?;
        }
        Ok((record, answer, changed_it))
    })?;
    if changed_it {
        changed(state, db, repository, &owner.0, &owner.1, &record);
    }
    Ok(answer)
}

/// A thread sends [`MOST_PER_TASK`] cards of its own for one task; what joined another card costs
/// it nothing.
fn room_for(pool: &pool::Pool, report: &Report) -> Result<(), DomainStateError> {
    let now = chrono::Utc::now();
    let sent = pool
        .holders
        .iter()
        .flat_map(|holder| &holder.record.statuses)
        .filter_map(|note| note.reported_by.first())
        .filter(|one| {
            one.session == report.session
                && one.item == report.item
                // Outside a work item, a day stands for the task.
                && (!one.item.is_empty()
                    || chrono::DateTime::parse_from_rfc3339(&one.at)
                        .is_ok_and(|at| now.signed_duration_since(at).num_hours() < 24))
        })
        .count();
    if sent >= MOST_PER_TASK {
        return Err(bad(format!(
            "You already sent {MOST_PER_TASK} suggestions for this task, which is the most. Leave this one out."
        )));
    }
    Ok(())
}

/// What the CLI prints from. The coordinator hears of it only once the user queues it or replies. It is also
/// not the thread's report: counted as one (`note_thread_status_posted`), it held back what the
/// thread says next.
fn outcome_json(outcome: Outcome, from_thread: bool) -> Value {
    match outcome {
        Outcome::Added(note) => json!({
            "outcome": "added",
            "id": note.id,
            "title": note.title,
            "kind": note.kind,
            "suggestionType": note.suggestion_type,
            "priority": note.priority,
            "times": note.times(),
            "status": true,
            "coordinator": from_thread,
        }),
        Outcome::Joined {
            note,
            reference,
            related,
        } => json!({
            "outcome": if related { "related" } else { "repeated" },
            "id": reference,
            "title": note.title,
            "times": note.times(),
            "status": true,
            "coordinator": from_thread,
        }),
        Outcome::Handled { reference, handled } => json!({
            "outcome": "handled",
            "id": reference,
            "title": handled.title,
            "answered": handled.answered,
            "on": day(&handled.at),
            "reason": handled.reason,
            "status": false,
        }),
        Outcome::Working { reference, title } => json!({
            "outcome": "working",
            "id": reference,
            "title": title,
            "status": false,
        }),
        Outcome::Asked { id, near } => json!({
            "outcome": "near",
            "id": id,
            "near": near.iter().map(|one| json!({
                "id": one.reference,
                "title": one.title,
                "about": one.about,
                "where": where_of(one),
                "open": matches!(one.place, Place::Card { .. }),
            })).collect::<Vec<_>>(),
            "minutes": ASK_MINUTES,
            "status": false,
        }),
        Outcome::WhatIsDifferent {
            id,
            reference,
            handled,
        } => json!({
            "outcome": "different",
            "id": id,
            "dismissed": reference,
            "title": handled.title,
            "on": day(&handled.at),
            "reason": handled.reason,
            "minutes": ASK_MINUTES,
            "status": false,
        }),
    }
}

/// Where an earlier one is now, for the agent.
fn where_of(one: &Known) -> String {
    match &one.place {
        Place::Card { .. } => "in the Inbox".to_string(),
        Place::Queued { .. } => "queued by the user, not started yet".to_string(),
        Place::Done(handled) => {
            let word = if handled.answered {
                "answered"
            } else {
                "dismissed"
            };
            let reason = if handled.reason.is_empty() {
                String::new()
            } else {
                format!(": \"{}\"", handled.reason)
            };
            format!("{word} by the user on {}{reason}", day(&handled.at))
        }
        Place::Work { finished: None, .. } => "being worked on".to_string(),
        Place::Work {
            finished: Some(at), ..
        } => format!("finished on {}", day(at)),
        Place::Line(_) => format!("in a report on {}", day(&one.at)),
    }
}

/// What became of a coordinator's own suggestion, taken from its reply.
pub(super) enum FromReply {
    /// A card of its own, near these.
    Card(Vec<(String, String)>),
    /// On the list already.
    Known,
}

/// A coordinator's reply suggests something: the very same words join the card another chat made
/// for it, or stay away when its own Inbox has it or the user is done with it. It is never held
/// back for a question, since the user has read the reply. The caller holds the write lock.
pub(super) fn from_reply(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    owner: &SessionKey,
    title: &str,
    detail: &str,
    rating: &str,
) -> FromReply {
    let kind = suggestion_types::of_title(title).map_or("", |kind| kind.id);
    let title = suggestion_types::plain_title(title, kind);
    let pool = pool::gather(db, owner, owner, "");
    let Some(one) = pool::same_title(&pool.known, title) else {
        return FromReply::Card(
            pool::closest(&pool.known, title, detail)
                .into_iter()
                .map(|(_, one)| (one.reference.clone(), one.title.clone()))
                .collect(),
        );
    };
    match &one.place {
        Place::Card { owner: holder, id } if holder != owner => {
            let Ok(session) = session_of(repository, &holder.0, &holder.1) else {
                return FromReply::Card(Vec::new());
            };
            let mut record = NeedsYouRecord::of(&session);
            let now = crate::coordinators::now_iso();
            let report = Report {
                session: format!("{}:{}", owner.0, owner.1),
                name: (repository.get_session(&owner.0, &owner.1).ok().flatten())
                    .and_then(|session| Some(session.get("title")?.as_str()?.to_string()))
                    .unwrap_or_default(),
                at: now.clone(),
                title: title.to_string(),
                detail: detail.to_string(),
                kind: kind.to_string(),
                priority: rating.to_string(),
                ..Report::default()
            };
            if (record.join_suggestion(id, vec![report], false, &now)).is_some()
                && store::write(db, &holder.0, &holder.1, &record).is_ok()
            {
                changed(state, db, repository, &holder.0, &holder.1, &record);
            }
            FromReply::Known
        }
        // Finished work it was made for, or only a report line: it is worth a card.
        Place::Work {
            finished: Some(_), ..
        }
        | Place::Line(_) => FromReply::Card(Vec::new()),
        _ => FromReply::Known,
    }
}

/// Lists suggestion `id` once the time for its agent's answer is over.
fn show_later(owner: SessionKey, id: String, seconds: i64) {
    let wait = std::time::Duration::from_secs(seconds.max(0) as u64 + 1);
    suggestion_answers::spawn(move |state| async move {
        tokio::time::sleep(wait).await;
        let _ = tokio::task::spawn_blocking(move || show(&state, &owner, &id)).await;
    });
}

fn show(state: &AppState, owner: &SessionKey, id: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _lock = store::write_lock();
    let Ok(session) = session_of(&repository, &owner.0, &owner.1) else {
        return;
    };
    let mut record = NeedsYouRecord::of(&session);
    let Some(note) = record.open_suggestion(id) else {
        return;
    };
    // Answered meanwhile, or asked again: its own timer shows it.
    if note.held.is_none() || note.is_held() {
        return;
    }
    let held = note.held.take().unwrap_or_default();
    if !held.dismissed.is_empty() {
        note.detail = format!("{}\n\n{}", held.dismissed, note.detail)
            .trim()
            .to_string();
    }
    if store::write(&db, &owner.0, &owner.1, &record).is_ok() {
        changed(state, &db, &repository, &owner.0, &owner.1, &record);
    }
}

/// At gxserver start: the ones still waiting for their agent's answer.
pub(super) fn resume(state: &Arc<AppState>) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(mut statement) = db.prepare(&format!(
        "SELECT projectId, sessionId, json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}') FROM sessions WHERE instr(runtimeSettingsJson, '\"held\":{{') > 0"
    )) else {
        return;
    };
    let rows = statement.query_map([], |row| {
        Ok((
            (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
            row.get::<_, Option<String>>(2)?,
        ))
    });
    for (owner, raw) in rows.into_iter().flatten().flatten() {
        let Some(record) = raw.and_then(|raw| serde_json::from_str::<NeedsYouRecord>(&raw).ok())
        else {
            continue;
        };
        for note in &record.statuses {
            let Some(held) = note.held.as_ref().filter(|_| note.seen_at.is_empty()) else {
                continue;
            };
            let left = chrono::DateTime::parse_from_rfc3339(&held.until).map_or(0, |until| {
                until
                    .signed_duration_since(chrono::Utc::now())
                    .num_seconds()
            });
            show_later(owner.clone(), note.id.clone(), left);
        }
    }
}
