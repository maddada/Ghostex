//! What a coordinator's threads sent that asks nothing: it goes straight under Recent, and its line
//! in the coordinator's chat says it (coordinators/step_lines.rs, where the user's decision is).
//! What the user should look at or answer stands in Review or Pings, and goes under Recent by itself
//! once a merge settled it. A chat with "Updates in the chat" off keeps its unread Finished cards,
//! and so does every chat that is no coordinator's.

use serde::{Deserialize, Serialize};

use super::review;
use super::store::{NeedsYouRecord, StatusNote};
use crate::coordinators::SessionKey;

/// How the title of the note about covered Later items starts, which is no card of the work itself.
pub(crate) const AUTO_CLOSED: &str = "Auto-closed";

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

impl StatusNote {
    /// Whether a newer card of `item`, which names `links`, may take this unread one's place though
    /// its title is another: not while the user still has to look at it, and only with the pull
    /// requests it waits for.
    pub(super) fn gives_way(&self, item: &str, links: &[String]) -> bool {
        self.item.eq_ignore_ascii_case(item)
            && !self.is_suggestion()
            && self.review.is_empty()
            && self.review_why != "page"
            && if self.pull_requests.is_empty() {
                self.review_why.is_empty() && !self.awaits_merge
            } else {
                self.pull_requests.iter().all(|link| links.contains(link))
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
    fn a_card_the_user_should_look_at_never_gives_way() {
        let card = |review: &str, why: &str, pull_requests: &[&str]| StatusNote {
            item: "W1".to_string(),
            review: review.to_string(),
            review_why: why.to_string(),
            pull_requests: pull_requests.iter().map(|link| link.to_string()).collect(),
            ..Default::default()
        };
        let (one, two) = (
            "https://github.com/bikes/shop/pull/990001",
            "https://github.com/bikes/shop/pull/990002",
        );
        assert!(card("", "", &[]).gives_way("w1", &[]));
        assert!(!card("", "", &[]).gives_way("W2", &[]));
        assert!(!card("Check the colours", "asked", &[]).gives_way("W1", &[]));
        assert!(!card("", "page", &[]).gives_way("W1", &[]));
        assert!(card("", "notMerged", &[one]).gives_way("W1", &[one.to_string()]));
        assert!(!card("", "notMerged", &[one]).gives_way("W1", &[two.to_string()]));
        // Merged, but its Live page still waits.
        assert!(!card("", "page", &[one]).gives_way("W1", &[one.to_string()]));
    }

    #[test]
    fn what_the_user_marked_unread_stays_unread() {
        let mut quiet = record(StatusNote {
            news: News::Quiet,
            ..Default::default()
        });
        file(&mut quiet);
        assert!(quiet.set_status_seen("S1", None, ""));
        file(&mut quiet);
        assert!(quiet.statuses[0].seen_at.is_empty());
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
