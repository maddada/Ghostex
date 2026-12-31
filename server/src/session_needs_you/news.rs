//! What a coordinator's threads sent that asks nothing: it goes straight under Recent, and its line
//! in the coordinator's chat says it (coordinators/step_lines.rs, where the user's decision is).
//! What the user should look at or answer stands in Review or Pings, and goes under Recent by itself
//! once a merge settled it. A chat with "Updates in the chat" off keeps its unread Finished cards,
//! and so does every chat that is no coordinator's.

use serde::{Deserialize, Serialize};

use super::review;
use super::store::{NeedsYouRecord, StatusNote};
use crate::coordinators::SessionKey;

/// What a status of a chat with updates on is to the user. Additive: an older gxserver drops it, and
/// the status stays unread under Finished there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum News {
    /// Nothing known: it stays where the user finds it.
    #[default]
    No,
    /// Asks nothing so far, though its pull request may not be read yet.
    Quiet,
    /// It stood in Review or Pings.
    Waited,
}

impl News {
    pub(super) fn is_no(&self) -> bool {
        *self == News::No
    }
}

/// Where a status stands for the line about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stands {
    /// In Review or Pings, now or before.
    WithUser,
    /// Its pull request was not read yet.
    Unknown,
    /// Under Recent, or read.
    Filed,
}

fn waits_for_the_user(note: &StatusNote, record: &NeedsYouRecord) -> bool {
    !note.review_why.is_empty()
        || note.awaits_merge
        || (record.open.iter())
            .filter_map(|item| item.merge.as_ref())
            .any(|ask| ask.status == note.id)
}

impl StatusNote {
    pub(crate) fn stands(&self, record: &NeedsYouRecord) -> Stands {
        if self.is_suggestion()
            || self.news == News::Waited
            || (self.seen_at.is_empty() && waits_for_the_user(self, record))
        {
            Stands::WithUser
        } else if self.seen_at.is_empty() && review::awaits_pull_request(self) {
            Stands::Unknown
        } else {
            Stands::Filed
        }
    }
}

/// Marks the new status `id` as news when `key`'s chat gets updates, and files it if nothing about
/// it waits. Goes before the record is saved.
pub(super) fn note(
    db: &rusqlite::Connection,
    key: &SessionKey,
    record: &mut NeedsYouRecord,
    id: &str,
) {
    if !crate::coordinators::updates_on(db, key) {
        return;
    }
    let new = (record.statuses.iter_mut()).find(|note| note.id == id && note.seen_at.is_empty());
    let Some(new) = new.filter(|note| !note.is_suggestion() && !note.is_held()) else {
        return;
    };
    new.news = News::Quiet;
    file(record);
}

/// Puts the news nothing waits for any more under Recent.
pub(super) fn file(record: &mut NeedsYouRecord) {
    let waits: Vec<bool> = (record.statuses.iter())
        .map(|note| waits_for_the_user(note, record))
        .collect();
    let mut filed = false;
    for (note, waits) in record.statuses.iter_mut().zip(waits) {
        if note.news == News::No || !note.seen_at.is_empty() {
            continue;
        }
        if waits {
            note.news = News::Waited;
        } else if !review::awaits_pull_request(note) {
            note.seen_at = match note.news {
                News::Waited => crate::coordinators::now_iso(),
                _ => note.sent_at.clone(),
            };
            filed = true;
        }
    }
    if filed {
        record.prune_seen_statuses();
    }
}

/// Whether the status `id` of `key`'s chat is under Recent.
pub(crate) fn is_filed(
    repository: &crate::domain::DomainRepository<'_>,
    key: &SessionKey,
    id: &str,
) -> bool {
    super::api::session_of(repository, &key.0, &key.1).is_ok_and(|session| {
        (NeedsYouRecord::of(&session).statuses.iter())
            .any(|note| note.id == id && !note.seen_at.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(note: StatusNote) -> NeedsYouRecord {
        NeedsYouRecord {
            statuses: vec![StatusNote {
                id: "S1".to_string(),
                title: "The map loads again".to_string(),
                sent_at: "2027-01-01T10:00:00.000Z".to_string(),
                ..note
            }],
            ..Default::default()
        }
    }

    #[test]
    fn what_asks_nothing_goes_under_recent_and_never_arrived() {
        let mut quiet = record(StatusNote {
            news: News::Quiet,
            ..Default::default()
        });
        file(&mut quiet);
        assert_eq!(quiet.statuses[0].seen_at, quiet.statuses[0].sent_at);
        assert_eq!(quiet.statuses[0].stands(&quiet), Stands::Filed);
    }

    #[test]
    fn a_card_from_before_or_without_updates_stays_unread() {
        let mut old = record(StatusNote::default());
        file(&mut old);
        assert!(old.statuses[0].seen_at.is_empty());
    }

    #[test]
    fn what_the_user_should_look_at_waits_and_leaves_when_it_is_settled() {
        let mut waits = record(StatusNote {
            news: News::Quiet,
            review_why: "notMerged".to_string(),
            ..Default::default()
        });
        file(&mut waits);
        assert!(waits.statuses[0].seen_at.is_empty());
        assert_eq!(waits.statuses[0].stands(&waits), Stands::WithUser);
        // Merged: under Recent from now on, and its row in the chat says so.
        waits.statuses[0].review_why.clear();
        file(&mut waits);
        assert!(waits.statuses[0].seen_at > waits.statuses[0].sent_at);
        assert_eq!(waits.statuses[0].stands(&waits), Stands::WithUser);
    }

    #[test]
    fn a_pull_request_nobody_read_yet_keeps_it_open() {
        let mut unread = record(StatusNote {
            news: News::Quiet,
            pull_requests: vec!["https://github.com/bikes/shop/pull/990001".to_string()],
            ..Default::default()
        });
        file(&mut unread);
        assert!(unread.statuses[0].seen_at.is_empty());
        assert_eq!(unread.statuses[0].stands(&unread), Stands::Unknown);
    }
}
