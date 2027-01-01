//! A pull request that is ready asks the user under Pings, as a to-do with Merge and Not yet
//! ([`Ask`] on [`store::NeedsYouItem`]). The status it came with (`S18`) waits behind its question:
//! it leaves Review while the question is open, and is under Finished once the work is in.
//!
//! CDXC:Inbox 2026-12-30 DECISION:
//! Issue #3467: an agent's card said another team merges that pull request, its button said Approve, and pressing it told the agent to merge. The user first picked to split Merge from a plain Approve, wrote "Maybe we need both options, like merge and scene or something. Give me better than this", and then picked "merges move to pings" (Q3967): Pings holds everything that needs their yes, with Merge and Not yet, and Review is only for looking, so all of it says Seen and never starts work. Supersedes "approving means go ahead" of 2026-12-24 (Q2485) and "it stands first in Review" of 2026-12-28.
//!
//! Only a pull request that is ready and that this user may merge asks (`review.rs` `is_ready`), and never one its agent marked `--look-only`. What the agent hears is written here, never by a client, so an old phone app says the same.
//! SEE-ALSO: packages/gx-chat-core/src/extras/inbox_dismiss_all.rs (Merge everything).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;
use crate::server::AppState;

use super::review;
use super::store::{self, NeedsYouRecord, NewItem, StatusNote};

/// Why no agent answers one or takes it back.
pub(super) const ONLY_THE_USER: &str = "Ghostex asked this about your pull request, so only the user answers it or puts it away. It goes away by itself once the pull request is merged or closed. To take it back, drop its status (`ghostex needs-you drop S<n>`).";
pub(super) const MERGE: &str = "Merge";
pub(super) const NOT_YET: &str = "Not yet";
const NOT_YET_SAID: &str = "The user said Not yet to merging ";
const REPLIED: &str = "The user did not say to merge ";
const WITH_A_CONDITION: &str = "The user picked Merge, with words of their own, for ";

/// What a merge question is about.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Ask {
    /// The status it came with (`S18`).
    pub(crate) status: String,
    /// The pull requests a Merge is for: the ones that were ready when it was asked.
    pub(crate) pull_requests: Vec<String>,
    /// The commit each was at then. It never moves with the branch: the user's yes is to what was
    /// there when they were asked.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) commits: BTreeMap<String, String>,
    /// The thread that sent the status, by name and as `<project>:<session>`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) thread: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) thread_ref: String,
}

/// Whether `text` is one of the messages below that says no: an answer, so a coordinator logs no
/// new request for it.
pub(super) fn is_message(text: &str) -> bool {
    [NOT_YET_SAID, REPLIED, WITH_A_CONDITION]
        .iter()
        .any(|start| text.starts_with(start))
}

fn number_of(link: &str) -> Option<u64> {
    crate::work_mode::repo_and_number_of_url(link).map(|(_, number)| number)
}

/// "pull request 412 (commit 1a2b3c4d5e)", "pull requests 412 and 415".
fn named(ask: &Ask) -> String {
    let numbers: Vec<String> = (ask.pull_requests.iter())
        .filter_map(|link| {
            let number = number_of(link)?;
            Some(match ask.commits.get(link) {
                Some(commit) => {
                    let commit: String = commit.chars().take(10).collect();
                    format!("{number} (commit {commit})")
                }
                None => number.to_string(),
            })
        })
        .collect();
    match numbers.as_slice() {
        [] => "its pull request".to_string(),
        [one] => format!("pull request {one}"),
        [first @ .., last] => format!("pull requests {} and {last}", first.join(", ")),
    }
}

/// The status as the user's question about it: its words, then the pull request to open.
fn question_of(note: &StatusNote, ready: Vec<String>) -> (String, String, Ask) {
    let links = (ready.iter())
        .map(|link| {
            let name = number_of(link).map_or("Pull request".to_string(), |number| {
                format!("Pull request {number}")
            });
            format!("[{name}]({link})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let check = (!note.review.is_empty()).then(|| format!("**What to check:** {}", note.review));
    // The link stays whole: what is cut is the status's own words.
    let tail = [check.unwrap_or_default(), links]
        .into_iter()
        .filter(|words| !words.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let detail = [
        store::shortened_detail_beside(note.whole_detail().trim(), tail.chars().count() + 2),
        tail,
    ]
    .into_iter()
    .filter(|words| !words.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    let ask = Ask {
        status: note.id.clone(),
        pull_requests: ready,
        commits: BTreeMap::new(),
        thread: note.thread.clone(),
        thread_ref: note.thread_ref.clone(),
    };
    (note.title.clone(), detail, ask)
}

/// The words of every question the agents asked themselves that a choice of merges, open now.
fn asked_by_agents(
    db: &rusqlite::Connection,
    key: &SessionKey,
    record: &NeedsYouRecord,
) -> Vec<String> {
    use ghostex_gx_chat_core::extras::row_asks::merges;
    let own = (record.open.iter())
        .filter(|item| item.merge.is_none() && item.answers.iter().any(|answer| merges(answer)))
        .map(|item| format!("{} {}", item.title, item.detail));
    let of_work = crate::coordinators::list_work_items(db, key)
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.dropped_at.is_none())
        .flat_map(|item| item.asks)
        .filter(|ask| {
            let mut answers = ask.answers.split(',');
            ask.is_open() && answers.any(|answer| merges(answer.trim().trim_end_matches('*')))
        })
        .map(|ask| format!("{} {}", ask.text, ask.detail));
    own.chain(of_work).collect()
}

/// Whether `words` name pull request `link`: its address, or its number as `#412` or `PR 412`.
fn names(words: &str, link: &str) -> bool {
    let Some(number) = number_of(link) else {
        return false;
    };
    let words = words.to_lowercase();
    ["pull/", "#", "pr ", "pull request "].iter().any(|before| {
        let wanted = format!("{before}{number}");
        words.match_indices(&wanted).any(|(at, found)| {
            !words[at + found.len()..].starts_with(|next: char| next.is_ascii_digit())
        })
    })
}

/// Settles the pull requests of what is unread in `record` against what is known of them now, and
/// its merge questions with them: one is asked for each status that is ready, and one whose status
/// is no longer ready, or was merged, goes away unanswered. Returns whether anything changed.
pub(super) fn settle(
    db: &rusqlite::Connection,
    key: &SessionKey,
    record: &mut NeedsYouRecord,
) -> bool {
    let before = record.clone();
    for note in &mut record.statuses {
        if note.seen_at.is_empty() && !note.pull_requests.is_empty() {
            review::settle_why(note);
        }
    }
    let agents = asked_by_agents(db, key, record);
    let floor = || super::api::tag_floor(db, key);
    ask(record, &agents, floor, review::is_ready, |link| {
        crate::work_mode::cached_work_pull_request("", link)?.head_commit
    });
    super::news::file(record);
    *record != before
}

/// Asks what waits for a merge, and takes back what no longer does. `is_ready` says it of one pull
/// request, `None` while that is not known.
///
/// CDXC:Inbox 2026-12-30 WHY: a question's tag never comes to stand for a pull request that was not
/// in it when it was asked. A status with two of them asked about the first, and the second got
/// ready while a Merge waited out its Undo or was on its way: under the same tag that Merge would
/// have been for both. Fewer is fine; with one more it is a new question.
fn ask(
    record: &mut NeedsYouRecord,
    agents: &[String],
    floor: impl Fn() -> u64,
    is_ready: impl Fn(&str) -> Option<bool>,
    commit_of: impl Fn(&str) -> Option<String>,
) {
    let answered: Vec<(i64, Vec<String>)> = (record.settled.iter())
        .filter_map(|item| {
            Some((
                store::at_ms(&item.at),
                item.merge.as_ref()?.pull_requests.clone(),
            ))
        })
        .collect();
    let open: Vec<(Ask, Option<String>)> = (record.open.iter())
        .filter_map(|item| Some((item.merge.clone()?, item.snoozed_until.clone())))
        .collect();
    let mut wanted: Vec<(String, (String, String, Ask))> = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    // Newest first: of two statuses about one pull request, the later one asks.
    for note in record.statuses.iter_mut().rev() {
        if !note.seen_at.is_empty() || !note.awaits_merge {
            continue;
        }
        let asked = open.iter().find(|(ask, _)| ask.status == note.id);
        let mut ready: Vec<String> = (note.pull_requests.iter())
            .filter(|link| {
                // What was asked stays asked until a read says otherwise.
                is_ready(link).unwrap_or_else(|| {
                    asked.is_some_and(|(ask, _)| ask.pull_requests.contains(*link))
                })
            })
            .cloned()
            .collect();
        if ready.is_empty() {
            continue;
        }
        let sent = store::at_ms(&note.sent_at);
        ready.retain(|link| {
            // Its agent asked itself, or the user answered about it since: one question about it
            // is enough.
            !agents.iter().any(|words| names(words, link))
                && !taken.contains(link)
                && !(answered.iter()).any(|(at, links)| *at >= sent && links.contains(link))
        });
        if ready.is_empty() {
            note.awaits_merge = false;
            continue;
        }
        taken.extend(ready.iter().cloned());
        wanted.push((note.id.clone(), question_of(note, ready)));
    }
    wanted.reverse();
    record.open.retain(|item| {
        item.merge.as_ref().is_none_or(|ask| {
            wanted.iter().any(|(id, (_, _, now))| {
                *id == ask.status
                    && (now.pull_requests.iter()).all(|link| ask.pull_requests.contains(link))
            })
        })
    });
    for (id, (title, detail, ask)) in wanted {
        let same = (record.open.iter_mut())
            .find(|item| item.merge.as_ref().is_some_and(|ask| ask.status == id));
        if let Some(item) = same {
            item.title = title;
            item.detail = detail;
            let mut ask = ask;
            ask.commits = (item.merge.take().unwrap_or_default().commits.into_iter())
                .filter(|(link, _)| ask.pull_requests.contains(link))
                .collect();
            item.merge = Some(ask);
            continue;
        }
        let new = NewItem {
            title,
            detail,
            answers: vec![MERGE.to_string(), NOT_YET.to_string()],
            ..NewItem::default()
        };
        // Past the most one chat holds, its status keeps its own Merge under Review.
        let Ok(added) = store::add(record, new, floor(), &crate::coordinators::now_iso()) else {
            continue;
        };
        let note = (record.statuses.iter_mut()).find(|note| note.id == id);
        let asked_before = note.is_some_and(|note| std::mem::replace(&mut note.merge_asked, true));
        if let Some(item) = record.open.iter_mut().find(|item| item.tag == added.tag) {
            let mut ask = ask;
            ask.commits = (ask.pull_requests.iter())
                .filter_map(|link| Some((link.clone(), commit_of(link)?)))
                .collect();
            item.merge = Some(ask);
            // Checks that fail and pass again make no second sound.
            item.notified = asked_before;
            item.snoozed_until = (open.iter())
                .find(|(ask, _)| ask.status == id)
                .and_then(|(_, until)| until.clone());
        }
    }
}

/// Whether the user's answer to the settled question `item` reached its agent as anything but a no,
/// so it is never asked again: a second Merge would tell the agent to merge twice.
pub(super) fn stays_done(item: &store::SettledItem) -> bool {
    item.merge.is_some()
        && item.outcome == "answered"
        && !item.answer.trim().eq_ignore_ascii_case(NOT_YET)
}

/// Alerts the user of a question that came up while the chat was quiet; a working one alerts when
/// its turn ends, as any to-do.
pub(super) fn alert(state: &AppState, repository: &DomainRepository<'_>, key: &SessionKey) {
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return;
    };
    let working = session
        .pointer("/runtimeSettings/agentActivity/activity")
        .and_then(Value::as_str)
        == Some("working");
    if !working {
        super::api::turn_ended(state, &key.0, &key.1, false);
    }
}

/// After the user settled the question `item`: its status is seen too, so the
/// two never stand in the Inbox at once.
pub(super) fn note_settled(record: &mut NeedsYouRecord, item: &Ask, at: &str) {
    if let Some(note) = record.status_mut(&item.status) {
        note.seen_at = at.to_string();
    }
}

/// After a settled question was put back: its status waits behind it again.
pub(super) fn note_restored(record: &mut NeedsYouRecord, tag: &str) {
    let ask = (record.open.iter())
        .find(|item| item.tag.eq_ignore_ascii_case(tag))
        .and_then(|item| item.merge.clone());
    if let Some(note) = ask.and_then(|ask| record.status_mut(&ask.status)) {
        note.seen_at = String::new();
    }
}

/// How the agent knows it: `S18 "Faster photo upload" (from thread "Uploads", https://…/pull/412)`,
/// as `review.rs` names one, which the chip of the message is read from.
fn described(title: &str, ask: &Ask) -> String {
    let clean = |words: &str| {
        words
            .replace('"', "'")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut about = Vec::new();
    if !ask.thread.is_empty() {
        about.push(format!("from thread \"{}\"", clean(&ask.thread)));
    }
    about.extend(ask.pull_requests.iter().cloned());
    format!("{} \"{}\" ({})", ask.status, clean(title), about.join(", "))
}

/// What the agent hears of the user's `answer` to the question `title`, with what they wrote beside
/// it. A note that is no yes itself ("not before Friday") holds the merge back, as with work that
/// waits for an approval (coordinators/clear_yes.rs).
pub(super) fn message_for(title: &str, ask: &Ask, answer: &str, note: &str) -> String {
    let what = described(title, ask);
    let which = named(ask);
    // An update from the base branch is what merging often needs first, so it asks nothing.
    let since = if ask.commits.is_empty() {
        ""
    } else {
        " Bringing its base branch into it is fine. If anything else in it changed since that commit, don't merge: send a new status, so the user is asked again."
    };
    let pass_on = if ask.thread.is_empty() {
        ""
    } else {
        " Pass it on to the thread it came from."
    };
    let merges = answer.eq_ignore_ascii_case(MERGE);
    if merges && !crate::coordinators::note_agrees(note) {
        let note = note.trim();
        return format!("{WITH_A_CONDITION}{what}. They wrote: \"{note}\". Merge only when those words allow it, and only {which}.{since}{pass_on}");
    }
    let said = if merges {
        format!(
            "{}{what}. {} That is only {which}.{since}{pass_on}",
            review::APPROVED,
            review::GO_AHEAD_START
        )
    } else if answer.eq_ignore_ascii_case(NOT_YET) {
        format!("{NOT_YET_SAID}{what}. Don't merge it. Leave it open, and ask again when something changed.{pass_on}")
    } else {
        format!("{REPLIED}{what}. They answered: \"{answer}\". Merge it only if those words say so.{pass_on}")
    };
    match note.trim() {
        "" => said,
        note => format!("{said}\n\nThey added: \"{note}\""),
    }
}

/// What the agent learns with its next message of one the user put away.
pub(super) fn dismissed_name(item_title: &str, ask: &Ask) -> String {
    let title: String = item_title.replace('"', "'").chars().take(80).collect();
    format!(
        "{} \"{}\" (question to merge {}, put away: no yes to merge)",
        ask.status,
        title.trim(),
        named(ask)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "https://github.com/acme/web/pull/10";
    const SECOND: &str = "https://github.com/acme/web/pull/11";

    fn status(id: &str, sent_at: &str, links: &[&str]) -> StatusNote {
        StatusNote {
            id: id.to_string(),
            title: "Faster photo upload".to_string(),
            sent_at: sent_at.to_string(),
            awaits_merge: true,
            pull_requests: links.iter().map(|link| link.to_string()).collect(),
            ..StatusNote::default()
        }
    }

    fn asks(record: &NeedsYouRecord) -> Vec<(String, Vec<String>)> {
        (record.open.iter())
            .filter_map(|item| Some((item.tag.clone(), item.merge.as_ref()?.pull_requests.clone())))
            .collect()
    }

    fn commit(_: &str) -> Option<String> {
        Some("1a2b3c4d5e6f7a8b".to_string())
    }

    /// Nobody sees this fault: the same row would merge one more than it said.
    #[test]
    fn a_tag_never_comes_to_mean_one_more_pull_request() {
        let mut record = NeedsYouRecord::default();
        (record.statuses).push(status("S1", "2026-12-30T10:00:00Z", &[FIRST, SECOND]));
        let only_first = |link: &str| Some(link == FIRST);
        ask(&mut record, &[], || 0, only_first, commit);
        let before = asks(&record);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].1, [FIRST]);

        // Not known after a start: it stands as it was.
        ask(&mut record, &[], || 0, |_| None, commit);
        assert_eq!(asks(&record), before);

        ask(&mut record, &[], || 0, |_| Some(true), commit);
        let grown = asks(&record);
        assert_eq!(grown.len(), 1);
        assert_eq!(grown[0].1, [FIRST, SECOND]);
        assert_ne!(grown[0].0, before[0].0);

        ask(&mut record, &[], || 0, only_first, commit);
        assert_eq!(
            asks(&record),
            [(grown[0].0.clone(), vec![FIRST.to_string()])]
        );
    }

    /// Nor this one: the agent would hear Merge twice.
    #[test]
    fn two_statuses_about_one_pull_request_ask_once() {
        let mut record = NeedsYouRecord::default();
        (record.statuses).push(status("S1", "2026-12-30T10:00:00Z", &[FIRST]));
        (record.statuses).push(status("S2", "2026-12-30T11:00:00Z", &[FIRST]));
        ask(&mut record, &[], || 0, |_| Some(true), commit);
        assert_eq!(asks(&record).len(), 1);
        let item = record.open[0].clone();
        assert_eq!(
            item.merge.as_ref().map(|ask| ask.status.as_str()),
            Some("S2")
        );

        let at = "2026-12-30T12:00:00Z";
        record.settle(&item.tag, "answered", MERGE, at);
        note_settled(&mut record, item.merge.as_ref().unwrap(), at);
        assert!(record.settled_of(&item.tag).is_some_and(stays_done));
        record.statuses[0].awaits_merge = true;
        ask(&mut record, &[], || 0, |_| Some(true), commit);
        assert!(asks(&record).is_empty());

        // Sent after that answer, it asks again.
        (record.statuses).push(status("S3", "2026-12-30T13:00:00Z", &[FIRST]));
        ask(&mut record, &[], || 0, |_| Some(true), commit);
        assert_eq!(asks(&record).len(), 1);
    }

    /// Nor this: a yes tied to something would merge at once.
    #[test]
    fn a_note_beside_merge_holds_it_back() {
        let asked = Ask {
            status: "S1".to_string(),
            pull_requests: vec![FIRST.to_string()],
            commits: BTreeMap::from([(FIRST.to_string(), "1a2b3c4d5e6f7a8b".to_string())]),
            ..Ask::default()
        };
        let plain = message_for("Uploads", &asked, MERGE, "");
        assert!(plain.contains(review::GO_AHEAD_START));
        assert!(plain.contains("That is only pull request 10 (commit 1a2b3c4d5e)."));
        assert!(message_for("Uploads", &asked, MERGE, "yes").contains(review::GO_AHEAD_START));
        for held in [
            message_for("Uploads", &asked, MERGE, "not before Friday"),
            message_for("Uploads", &asked, NOT_YET, ""),
            message_for("Uploads", &asked, "later", ""),
        ] {
            assert!(!held.contains(review::GO_AHEAD_START), "{held}");
            assert!(is_message(&held), "{held}");
        }
    }
}
