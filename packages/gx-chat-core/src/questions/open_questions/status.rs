//! What a row says about its question: open, answered, over or never opened.

use super::*;

/// A page that asks nothing and has not been opened yet: it wants a look, not an answer, so it sits
/// with everything else in the list and is not counted.
///
/// CDXC:SessionChat 2026-12-24 WHY:
/// User, of a coordinator's Chat Resources reading "82 unanswered": "why do i see so many unasnwered". Only 17 of them asked anything; 64 were status pages, 59 of those already opened, which wait to be marked Seen and so counted as waiting. The Inbox and gxserver's count already left them out (`Asker::seen_only`, `later::seen_on_open`); the list and its header now do too. Neither status is `SEEN_STATUS`, which means marked Seen: a page's card reads that as settled.
pub const UNREAD_STATUS: &str = "unread";

/// The same page once the reader opened it, still not marked Seen.
pub const OPENED_STATUS: &str = "opened";

/// How a page that asks nothing and still waits to be looked at reads in the list.
pub(super) fn look_status(id: &str, opened: &std::collections::BTreeSet<String>) -> &'static str {
    if opened.contains(&id.to_ascii_lowercase()) {
        OPENED_STATUS
    } else {
        UNREAD_STATUS
    }
}

/// Why page `id`'s question is over, when gxserver took it out of Pings by itself.
pub fn over_because(state: &ChatState, id: &str) -> Option<String> {
    state
        .session
        .resource_index
        .view()
        .page_by_id_ignore_ascii_case(id)?
        .over_because
        .clone()
}

/// Where an asker stands (`QuestionListRow::status`), or `None` for one this chat does not list (an
/// unanswered question inherited from the session this one was forked from).
pub(super) fn status_of(
    asker: &Asker,
    waiting: &std::collections::HashSet<&str>,
    later: &std::collections::BTreeSet<String>,
    removed: &std::collections::BTreeSet<String>,
    opened: &std::collections::BTreeSet<String>,
    on_the_way: &[String],
    withdrawn_by_index: bool,
) -> Option<&'static str> {
    if waiting.contains(asker.id.as_str()) {
        return Some(if later.contains(&asker.id) {
            "later"
        } else if asker.seen_only {
            look_status(&asker.id, opened)
        } else {
            "waiting"
        });
    }
    if asker.answered || on_the_way.contains(&asker.id) {
        return Some(if asker.seen_only {
            SEEN_STATUS
        } else {
            "answered"
        });
    }
    if asker.inherited {
        return None;
    }
    // A page that only waited to be seen and was cleared (Seen, Clear Inbox, or Archive before
    // 2026-11-25) reads Seen; one its agent replaced or retired reads withdrawn, as its card says
    // Replaced. It never reads Canceled (`SEEN_STATUS`).
    if asker.seen_only && removed.contains(&asker.id) {
        return Some(if asker.replaced || asker.obsolete {
            "withdrawn"
        } else {
            SEEN_STATUS
        });
    }
    // Neither waiting nor answered: canceled (removed by the reader), withdrawn by the agent, asked again
    // later, or a form whose answers are on their way (answered, as the pill counts it).
    if removed.contains(&asker.id) {
        Some("canceled")
    } else if asker.obsolete || withdrawn_by_index {
        Some("withdrawn")
    } else if asker.seen_only {
        Some(SEEN_STATUS)
    } else {
        Some("answered")
    }
}
