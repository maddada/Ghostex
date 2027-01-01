//! Everything a new suggestion can be a repeat of: the project's one list. The cards in every
//! chat's Inbox, the ones the user dismissed or answered, what agents wrote only in a report
//! (suggestion_lines.rs), and the work that is going on or was finished lately. A project and its
//! worktrees are one project here.

use std::collections::HashSet;

use rusqlite::{params_from_iter, Connection};

use super::store::{NeedsYouRecord, RUNTIME_KEY};
use super::suggestion_cards::{clipped, Handled};
use super::suggestion_likeness::{closeness, same_words, CLOSE, SHOWN};
use crate::coordinators::{list_work_items, SessionKey, WorkItem};

/// Finished work stays on the list this long: what comes up again after it came back.
const FINISHED_DAYS: i64 = 14;
const MAX_ABOUT_CHARS: usize = 160;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// Open in `owner`'s Inbox.
    Card { owner: SessionKey, id: String },
    /// The user queued it and the agent has not got it yet (suggestion_queue.rs).
    Queued { owner: SessionKey, id: String },
    /// The user is done with it.
    Done(Handled),
    Work {
        coordinator: SessionKey,
        number: i64,
        /// `None` while it is open, else when it was finished.
        finished: Option<String>,
    },
    /// Only in a report so far.
    Line(i64),
}

#[derive(Clone, Debug)]
pub(super) struct Known {
    /// What an agent calls it: `S12`, `G6vgz/S12` in another chat's Inbox, `W7`, `L31`.
    pub(super) reference: String,
    /// The suggestions that became this work.
    aliases: Vec<String>,
    pub(super) place: Place,
    pub(super) title: String,
    pub(super) about: String,
    pub(super) at: String,
    /// Its own words, and those of everything that joined it: the closest of them counts.
    texts: Vec<String>,
    /// Its title and the titles of the same thing in other words.
    titles: Vec<String>,
}

/// The project's list as one agent sees it, and the chats it came from.
pub(super) struct Pool {
    pub(super) known: Vec<Known>,
    pub(super) holders: Vec<Holder>,
}

/// One session of the project with suggestions on its record.
pub(super) struct Holder {
    pub(super) key: SessionKey,
    pub(super) record: NeedsYouRecord,
}

/// The main project of `project_id` (itself unless it is a worktree) and everything beside it.
fn family(db: &Connection, project_id: &str) -> HashSet<String> {
    crate::domain::repository::prompts_appdata::project_family(db, project_id)
        .map(|(_, family)| family)
        .unwrap_or_else(|_| HashSet::from([project_id.to_string()]))
}

pub(super) fn main_project(db: &Connection, project_id: &str) -> String {
    crate::domain::repository::prompts_appdata::project_family(db, project_id)
        .map(|(main, _)| main)
        .unwrap_or_else(|_| project_id.to_string())
}

fn marks(count: usize) -> String {
    vec!["?"; count].join(",")
}

pub(super) fn holders_of(db: &Connection, project_id: &str) -> Vec<Holder> {
    holders(db, &family(db, project_id))
}

/// Every session of the project that has or had a suggestion.
fn holders(db: &Connection, family: &HashSet<String>) -> Vec<Holder> {
    let sql = format!(
        "SELECT projectId, sessionId, json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}') FROM sessions WHERE projectId IN ({}) AND instr(runtimeSettingsJson, 'uggestion') > 0",
        marks(family.len())
    );
    let Ok(mut statement) = db.prepare(&sql) else {
        return Vec::new();
    };
    let rows = statement.query_map(params_from_iter(family), |row| {
        Ok((
            (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
            row.get::<_, Option<String>>(2)?,
        ))
    });
    rows.into_iter()
        .flatten()
        .flatten()
        .filter_map(|(key, raw)| {
            let record: NeedsYouRecord = serde_json::from_str(raw.as_deref()?).ok()?;
            let any = !record.handled_suggestions.is_empty()
                || record.statuses.iter().any(|note| note.is_suggestion());
            any.then_some(Holder { key, record })
        })
        .collect()
}

fn coordinators_of(db: &Connection, family: &HashSet<String>) -> Vec<SessionKey> {
    let sql = format!(
        "SELECT projectId, sessionId FROM coordinators WHERE projectId IN ({})",
        marks(family.len())
    );
    let Ok(mut statement) = db.prepare(&sql) else {
        return Vec::new();
    };
    let rows = statement.query_map(params_from_iter(family), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    });
    rows.into_iter().flatten().flatten().collect()
}

fn days_since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map_or(i64::MAX, |at| {
        chrono::Utc::now().signed_duration_since(at).num_days()
    })
}

/// Whether the user's answer to suggestion `title` is what `item` was made for: the message names
/// it in quotes (suggestion_answers.rs), and the item keeps the user's request.
fn came_from(item: &WorkItem, title: &str) -> bool {
    let quoted = format!("\"{title}\"");
    title.chars().count() > 3
        && item
            .requests
            .iter()
            .any(|request| request.text.contains(&quoted))
}

/// The project's list as one agent sees it. `target` is the session whose Inbox it writes to;
/// `leave_out` its own card that is being compared, and its own work and report lines are no
/// earlier ones either.
pub(super) fn gather(
    db: &Connection,
    target: &SessionKey,
    caller: &SessionKey,
    leave_out: &str,
) -> Pool {
    let family = family(db, &target.0);
    let holders = holders(db, &family);
    let named = |owner: &SessionKey, id: &str| {
        if owner == target {
            id.to_string()
        } else {
            format!("{}/{id}", owner.1)
        }
    };
    let mut work: Vec<Known> = Vec::new();
    let mut items: Vec<(SessionKey, WorkItem)> = Vec::new();
    for coordinator in coordinators_of(db, &family) {
        for item in list_work_items(db, &coordinator).unwrap_or_default() {
            let gone = item.dropped_at.is_some() || item.for_thread;
            if gone || item.has_thread(&caller.0, &caller.1) {
                continue;
            }
            items.push((coordinator.clone(), item));
        }
    }
    let finished_at = |item: &WorkItem| {
        (item.finished_at.is_some() || item.status == "finished").then(|| {
            item.finished_at
                .clone()
                .unwrap_or_else(|| item.updated_at.clone())
        })
    };
    let work_known = |coordinator: &SessionKey, item: &WorkItem| Known {
        reference: named(coordinator, &item.reference()),
        aliases: Vec::new(),
        title: item.title.clone(),
        about: clipped(&item.now, MAX_ABOUT_CHARS),
        at: finished_at(item).unwrap_or_else(|| item.created_at.clone()),
        texts: vec![format!("{}\n{}", item.title, item.now)],
        titles: vec![item.title.clone()],
        place: Place::Work {
            coordinator: coordinator.clone(),
            number: item.number,
            finished: finished_at(item),
        },
    };
    let mut known: Vec<Known> = Vec::new();
    for Holder { key, record } in &holders {
        for note in &record.statuses {
            if !note.is_suggestion()
                || !(note.seen_at.is_empty() || note.is_queued())
                || (key == target && note.id.eq_ignore_ascii_case(leave_out))
            {
                continue;
            }
            let title = note.plain_title().to_string();
            let mut titles = vec![title.clone()];
            let mut texts = vec![format!("{title}\n{}", note.detail)];
            for report in &note.reported_by {
                if !report.title.is_empty() {
                    texts.push(format!("{}\n{}", report.title, report.detail));
                    if !report.related {
                        titles.push(report.title.clone());
                    }
                }
            }
            known.push(Known {
                reference: named(key, &note.id),
                aliases: Vec::new(),
                title,
                about: clipped(&note.detail, MAX_ABOUT_CHARS),
                at: note.sent_at.clone(),
                texts,
                titles,
                place: if note.is_queued() {
                    Place::Queued {
                        owner: key.clone(),
                        id: note.id.clone(),
                    }
                } else {
                    Place::Card {
                        owner: key.clone(),
                        id: note.id.clone(),
                    }
                },
            });
        }
        let queued = |id: &str| {
            (record.statuses.iter())
                .any(|note| note.is_queued() && note.id.eq_ignore_ascii_case(id))
        };
        for handled in &record.handled_suggestions {
            if queued(&handled.id) {
                continue;
            }
            let reference = named(key, &handled.id);
            let mut titles = vec![handled.title.clone()];
            titles.extend(handled.others.iter().cloned());
            let mut texts = vec![format!("{}\n{}", handled.title, handled.about)];
            texts.extend(handled.others.iter().cloned());
            // One the user answered is the work it became, so it is on the list once.
            let became = handled
                .answered
                .then(|| {
                    let from: Vec<&(SessionKey, WorkItem)> = (items.iter())
                        .filter(|(_, item)| came_from(item, &handled.title))
                        .collect();
                    // One message can queue several, each of them its own work.
                    let texts: Vec<String> = (from.iter())
                        .map(|(_, item)| format!("{}\n{}", item.title, item.now))
                        .collect();
                    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                    let near = closeness(&format!("{}\n{}", handled.title, handled.about), &texts);
                    (from.into_iter().zip(near))
                        .max_by(|((_, one), near), ((_, other), nearer)| {
                            near.total_cmp(nearer)
                                .then(
                                    finished_at(one)
                                        .is_none()
                                        .cmp(&finished_at(other).is_none()),
                                )
                                .then(one.number.cmp(&other.number))
                        })
                        .map(|(item, _)| item)
                })
                .flatten();
            if let Some((coordinator, item)) = became {
                let place = work.iter().position(|one| {
                    matches!(&one.place, Place::Work { coordinator: of, number, .. }
                        if of == coordinator && *number == item.number)
                });
                let index = place.unwrap_or_else(|| {
                    work.push(work_known(coordinator, item));
                    work.len() - 1
                });
                work[index].aliases.push(reference);
                work[index].texts.extend(texts);
                work[index].titles.extend(titles);
                continue;
            }
            known.push(Known {
                reference,
                aliases: Vec::new(),
                title: handled.title.clone(),
                about: handled.about.clone(),
                at: handled.at.clone(),
                texts,
                titles,
                place: Place::Done(handled.clone()),
            });
        }
    }
    for (coordinator, item) in &items {
        let there = work.iter().any(|one| {
            matches!(&one.place, Place::Work { coordinator: of, number, .. }
                if of == coordinator && *number == item.number)
        });
        let old = finished_at(item).is_some_and(|at| days_since(&at) > FINISHED_DAYS);
        if !there && !old {
            work.push(work_known(coordinator, item));
        }
    }
    known.extend(work);
    let main = main_project(db, &target.0);
    for line in super::suggestion_lines::of_project(db, &main) {
        if line.session == *caller || !line.card.is_empty() {
            continue;
        }
        known.push(Known {
            reference: format!("L{}", line.id),
            aliases: Vec::new(),
            texts: vec![format!("{}\n{}", line.title, line.detail)],
            titles: vec![line.title.clone()],
            title: line.title,
            about: clipped(&line.detail, MAX_ABOUT_CHARS),
            at: line.at,
            place: Place::Line(line.id),
        });
    }
    Pool { known, holders }
}

/// The one an agent named, in this chat's own words for it (`S12`, `g6vgz/S12`, `W7`, `L31`).
pub(super) fn named<'a>(known: &'a [Known], reference: &str) -> Option<&'a Known> {
    let reference = reference.trim().trim_matches(['"', '`', '\'']);
    known.iter().find(|one| {
        one.reference.eq_ignore_ascii_case(reference)
            || (one.aliases.iter()).any(|alias| alias.eq_ignore_ascii_case(reference))
    })
}

/// One with the very same title, which joins without a question. Work never does: its title says
/// what is being done, not what is wrong.
pub(super) fn same_title<'a>(known: &'a [Known], title: &str) -> Option<&'a Known> {
    known.iter().find(|one| {
        (!matches!(one.place, Place::Work { .. }) || !one.aliases.is_empty())
            && one.titles.iter().any(|other| same_words(title, other))
    })
}

/// How close `title` and `detail` are to each of `known`, 0 to 1.
fn scores(known: &[Known], title: &str, detail: &str) -> Vec<f64> {
    let texts: Vec<&str> = (known.iter())
        .flat_map(|one| one.texts.iter().map(String::as_str))
        .collect();
    let mut each = closeness(&format!("{title}\n{detail}"), &texts).into_iter();
    known
        .iter()
        .map(|one| each.by_ref().take(one.texts.len()).fold(0.0, f64::max))
        .collect()
}

/// The closest ones, closest first, each with its closeness.
pub(super) fn closest<'a>(known: &'a [Known], title: &str, detail: &str) -> Vec<(f64, &'a Known)> {
    let mut found: Vec<(f64, &Known)> = scores(known, title, detail)
        .into_iter()
        .zip(known)
        .filter(|(score, _)| *score >= CLOSE)
        .collect();
    found.sort_by(|left, right| right.0.total_cmp(&left.0));
    found.truncate(SHOWN);
    found
}
