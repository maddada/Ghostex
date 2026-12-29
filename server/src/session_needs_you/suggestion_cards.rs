//! A suggestion's card in the Inbox once more than one agent came across the same thing: what it
//! keeps of each of them, what joins it, and what the user takes out again.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, on the page with the ways to stop repeats, picked the recommended one (Q3036): the same
//! thing is one card that says how often it came up and keeps the words of each agent, and one that
//! belongs with it stands with it. Then: "but ples somehow we should always have each item be 1
//! line, the \"belongs with\" has to be inside it basically not separate row in inbox etc". So
//! whatever joins a card is inside it, never a row of its own, and both can be taken out again.
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! Joining must never hide a new risk: a Risk that joins makes the whole card a Risk, and it or
//! anything that only belongs with the card moves the card to the top again, also out of Later.

use ghostex_gx_protocol::{suggestion_ratings, suggestion_types};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::store::{NeedsYouRecord, StatusNote};
use super::suggestion_likeness::same_words;

const RISK: &str = "risk";
const HANDLED_KEEP: usize = 200;
/// How much of a joined one's words its card keeps, and of a handled one's to find it again.
const MAX_JOINED_CHARS: usize = 900;
const MAX_ABOUT_CHARS: usize = 240;
/// Beyond this the card only counts on: nobody reads the words of the 13th.
const WORDS_KEPT: usize = 12;
/// How long a card offers to put back what was taken out of it.
const PUT_BACK_MINUTES: i64 = 10;

/// One agent that came across a card's suggestion, or what belongs with it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Report {
    /// `r2`: its place on the card, so the user can take it out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) id: String,
    /// `<project>:<session>`.
    pub(crate) session: String,
    pub(crate) name: String,
    /// The work item it was on, empty for none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) item: String,
    pub(crate) at: String,
    /// Its own words. The first report's are the card's, so it carries none; one from before they
    /// were kept has none either.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) detail: String,
    /// Its type (gx-protocol `suggestion_types`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) kind: String,
    /// Its agent's rating (gx-protocol `suggestion_ratings`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) priority: String,
    /// Not the same thing, but one fix or one decision covers both.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) related: bool,
}

/// The card a suggestion was taken out of, so it can go back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Apart {
    pub(crate) card: String,
    pub(crate) related: bool,
    pub(crate) at: String,
}

/// A suggestion the user is done with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Handled {
    pub(crate) id: String,
    pub(crate) title: String,
    /// The start of its text, which finds it again in other words.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) about: String,
    /// The titles of what had joined it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) others: Vec<String>,
    /// Queue it or a reply, else dismissed.
    pub(crate) answered: bool,
    /// The user's words: why they dismissed it, or their reply.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) reason: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) risk: bool,
    pub(crate) at: String,
}

impl Handled {
    fn of(note: &StatusNote, answered: bool, reason: &str, at: &str) -> Self {
        Self {
            id: note.id.clone(),
            title: note.plain_title().to_string(),
            about: clipped(&note.detail, MAX_ABOUT_CHARS),
            others: note
                .reported_by
                .iter()
                .filter(|report| !report.title.is_empty())
                .map(|report| report.title.clone())
                .take(8)
                .collect(),
            answered,
            reason: clipped(reason, MAX_ABOUT_CHARS),
            risk: note.is_risk(),
            at: at.to_string(),
        }
    }

    pub(super) fn dismissed(note: &StatusNote, reason: &str, at: &str) -> Self {
        Self::of(note, false, reason, at)
    }

    pub(super) fn answered(note: &StatusNote, reason: &str, at: &str) -> Self {
        Self::of(note, true, reason, at)
    }
}

pub(super) fn clipped(text: &str, most: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(most - 1).collect();
    cut.push('\u{2026}');
    cut
}

fn word_of(kind: &str) -> &'static str {
    suggestion_types::parse(kind).map_or("Suggestion", |kind| kind.word)
}

fn age_minutes(at: &str) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    Some(chrono::Utc::now().signed_duration_since(at).num_minutes())
}

impl StatusNote {
    /// The suggestion's words without its type (or "Suggestion:") in front.
    pub(crate) fn plain_title(&self) -> &str {
        suggestion_types::plain_title(&self.title, &self.suggestion_type)
    }

    pub(super) fn is_risk(&self) -> bool {
        self.suggestion_type == RISK
    }

    /// Whether it waits for its agent to say if it is one of the earlier ones it was shown
    /// (suggestions.rs `ask`); clients don't list it until then.
    pub(crate) fn is_held(&self) -> bool {
        self.held.as_ref().is_some_and(|held| {
            chrono::DateTime::parse_from_rfc3339(&held.until)
                .is_ok_and(|until| until > chrono::Utc::now())
        })
    }

    /// How many agents came across the same thing.
    pub(super) fn times(&self) -> usize {
        self.reported_by
            .iter()
            .filter(|report| !report.related)
            .count()
            .max(1)
    }

    /// The card as one report with its own words, and everything else on it.
    fn into_reports(self) -> Vec<Report> {
        let (title, detail) = (self.plain_title().to_string(), self.detail.clone());
        let mut reports = self.reported_by;
        if reports.is_empty() {
            reports.push(Report {
                name: self.thread,
                at: self.sent_at,
                kind: self.suggestion_type,
                priority: self.priority.clone(),
                ..Report::default()
            });
        }
        reports[0].title = title;
        reports[0].detail = detail;
        if self.rated_by_user {
            reports[0].priority = self.priority;
        }
        reports
    }

    /// The agent of report `index` sent the same thing again, as `report`.
    fn add_words(&mut self, index: usize, report: &Report) {
        let words = report.words();
        let first = index == 0;
        let (title, detail) = if first {
            (self.plain_title().to_string(), &mut self.detail)
        } else {
            let one = &mut self.reported_by[index];
            (one.title.clone(), &mut one.detail)
        };
        let known = same_words(&title, &report.title)
            && (report.detail.is_empty() || detail.contains(report.detail.trim()));
        if !known && !words.is_empty() && detail.chars().count() < MAX_JOINED_CHARS {
            *detail = format!("{detail}\n\n{}", clipped(&words, MAX_JOINED_CHARS))
                .trim()
                .to_string();
        }
        if report.kind == RISK {
            self.reported_by[index].kind = RISK.to_string();
        }
        let one = &mut self.reported_by[index];
        one.priority = suggestion_ratings::higher(&one.priority, &report.priority).to_string();
    }

    /// Its rating after something joined it or left it: the highest one its agents gave, unless the
    /// user chose one.
    fn settle_rating(&mut self) {
        if self.rated_by_user || self.reported_by.is_empty() {
            return;
        }
        self.priority = (self.reported_by.iter())
            .fold("", |highest, report| {
                suggestion_ratings::higher(highest, &report.priority)
            })
            .to_string();
    }

    /// Rates it `rating`, as the user (`by_user`) or for the agent of its report `index`. Returns
    /// whether it changed: no agent changes what the user chose.
    pub(super) fn rate(&mut self, rating: &str, index: usize, by_user: bool) -> bool {
        let before = (self.priority.clone(), self.rated_by_user);
        if by_user {
            self.priority = rating.to_string();
            self.rated_by_user = true;
        } else if let Some(report) = self.reported_by.get_mut(index) {
            report.priority = rating.to_string();
            self.settle_rating();
        } else if !self.rated_by_user {
            // One from before the reports were kept.
            self.priority = rating.to_string();
        }
        before != (self.priority.clone(), self.rated_by_user)
    }

    /// Its type and the word in front of its title after something joined it or left it: the first
    /// one's own, and Risk as soon as one of them is. Its rating too.
    fn settle_type(&mut self) {
        self.settle_rating();
        let title = self.plain_title().to_string();
        let own = self
            .reported_by
            .first()
            .map(|report| report.kind.clone())
            .unwrap_or_default();
        self.suggestion_type = if self.reported_by.iter().any(|report| report.kind == RISK) {
            RISK.to_string()
        } else {
            own
        };
        self.title = format!("{}: {title}", word_of(&self.suggestion_type));
    }

    /// Everything the card says, for whoever gets one text: an older app or phone, Catch up, the
    /// all-projects Inbox and the agent that starts the work.
    pub(crate) fn whole_detail(&self) -> String {
        let list = |related: bool| -> Vec<String> {
            self.reported_by
                .iter()
                .skip(1)
                .filter(|report| report.related == related && !report.words().is_empty())
                .map(|report| {
                    let words = report.words().replace('\n', " ");
                    if related && !report.kind.is_empty() {
                        format!("- **{}:** {words}", word_of(&report.kind))
                    } else {
                        format!("- {words}")
                    }
                })
                .collect()
        };
        let mut parts = vec![self.detail.trim().to_string()];
        for (head, lines) in [
            ("**Others wrote:**", list(false)),
            ("**Belongs with it:**", list(true)),
        ] {
            if !lines.is_empty() {
                parts.push(format!("{head}\n{}", lines.join("\n")));
            }
        }
        parts.retain(|part| !part.is_empty());
        parts.join("\n\n")
    }

    /// The parts of the card a client draws one by one (`reports`), when it has more than its own
    /// words. `apart` is what the user just took out of it.
    pub(super) fn reports_json(&self, all: &[StatusNote]) -> Option<Value> {
        let apart: Vec<Value> = all
            .iter()
            .filter(|note| note.seen_at.is_empty())
            .filter_map(|note| {
                let from = note.apart_from.as_ref()?;
                (from.card == self.id
                    && age_minutes(&from.at).is_some_and(|minutes| minutes < PUT_BACK_MINUTES))
                .then(|| json!({ "id": note.id, "title": note.plain_title() }))
            })
            .collect();
        if self.reported_by.len() < 2 && apart.is_empty() {
            return None;
        }
        let list: Vec<Value> = self
            .reported_by
            .iter()
            .enumerate()
            .map(|(index, report)| {
                let mut value = json!({ "at": report.at, "name": report.name });
                // Only one with words of its own can stand alone.
                if index > 0 && !report.title.is_empty() {
                    value["id"] = json!(report.id);
                    value["title"] = json!(report.title);
                    value["detail"] = json!(report.detail);
                    value["suggestionType"] = json!(report.kind);
                }
                if report.related {
                    value["related"] = json!(true);
                }
                value
            })
            .collect();
        Some(json!({ "list": list, "apart": apart }))
    }
}

impl Report {
    /// Its title and text as one line of words.
    fn words(&self) -> String {
        let title = self.title.trim();
        match (title.is_empty(), self.detail.trim()) {
            (_, "") => title.to_string(),
            (true, detail) => detail.to_string(),
            (false, detail) if title.ends_with(['.', '?', '!']) => format!("{title} {detail}"),
            (false, detail) => format!("{title}. {detail}"),
        }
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

    pub(super) fn open_suggestion(&mut self, id: &str) -> Option<&mut StatusNote> {
        self.statuses.iter_mut().find(|note| {
            note.is_suggestion() && note.seen_at.is_empty() && note.id.eq_ignore_ascii_case(id)
        })
    }

    /// One something can join: open, or queued and not sent yet.
    fn joinable(&mut self, id: &str) -> Option<&mut StatusNote> {
        self.statuses.iter_mut().find(|note| {
            note.is_suggestion()
                && (note.seen_at.is_empty() || note.is_queued())
                && note.id.eq_ignore_ascii_case(id)
        })
    }

    /// Takes suggestion `id` off the Inbox, to put it on another card.
    pub(super) fn take_suggestion(&mut self, id: &str) -> Option<Vec<Report>> {
        let index = self
            .statuses
            .iter()
            .position(|note| note.is_suggestion() && note.id.eq_ignore_ascii_case(id))?;
        Some(self.statuses.remove(index).into_reports())
    }

    /// Puts `reports` on open card `id`: the same thing again, or (`related`) what belongs with it.
    pub(super) fn join_suggestion(
        &mut self,
        id: &str,
        reports: Vec<Report>,
        related: bool,
        at: &str,
    ) -> Option<StatusNote> {
        let note = self.joinable(id)?;
        if note.reported_by.is_empty() {
            note.reported_by.push(Report {
                name: note.thread.clone(),
                at: note.sent_at.clone(),
                kind: note.suggestion_type.clone(),
                priority: note.priority.clone(),
                ..Report::default()
            });
        }
        if note.reported_by[0].kind.is_empty() && note.reported_by.len() == 1 {
            note.reported_by[0].kind = note.suggestion_type.clone();
        }
        let was_risk = note.is_risk();
        for mut report in reports {
            report.related |= related;
            // The same agent saying the same again is no second one, but what it adds stays.
            let again = (!report.related && !report.session.is_empty())
                .then(|| {
                    (note.reported_by.iter())
                        .position(|one| !one.related && one.session == report.session)
                })
                .flatten();
            if let Some(index) = again {
                note.add_words(index, &report);
                continue;
            }
            let next = note
                .reported_by
                .iter()
                .filter_map(|report| report.id.strip_prefix('r')?.parse::<u64>().ok())
                .max()
                .unwrap_or(1)
                + 1;
            report.id = format!("r{next}");
            if note.reported_by.len() >= WORDS_KEPT && !report.related && report.kind != RISK {
                report.title.clear();
                report.detail.clear();
            } else {
                report.detail = clipped(&report.detail, MAX_JOINED_CHARS);
            }
            if !report.related && !report.name.is_empty() && report.at >= note.sent_at {
                note.thread = report.name.clone();
            }
            note.reported_by.push(report);
        }
        note.settle_type();
        if related || (note.is_risk() && !was_risk) {
            note.sent_at = at.to_string();
            note.raised_at = at.to_string();
        }
        Some(note.clone())
    }

    /// The agent's `needs-you drop S3`: a status goes, and so does a suggestion only it sent. On a
    /// card with others it takes back its own report alone, and the card goes on in the words of the
    /// next one. `clears` for the chat whose Inbox it is. `None` when there is no such status,
    /// `false` when it is somebody else's.
    pub(super) fn withdraw(&mut self, id: &str, session: &str, clears: bool) -> Option<bool> {
        let note = (self.statuses.iter_mut()).find(|note| note.id.eq_ignore_ascii_case(id))?;
        if note.reported_by.len() < 2 {
            return Some(self.drop_status(id));
        }
        let Some(index) = (note.reported_by.iter()).position(|one| one.session == session) else {
            return Some(clears && self.drop_status(id));
        };
        note.reported_by.remove(index);
        if index == 0 {
            let with_words = |related: bool| {
                (note.reported_by.iter())
                    .position(|one| one.related == related && !one.title.is_empty())
            };
            if let Some(next) = with_words(false).or_else(|| with_words(true)) {
                let mut own = note.reported_by.remove(next);
                note.title = std::mem::take(&mut own.title);
                note.detail = std::mem::take(&mut own.detail);
                own.related = false;
                own.id.clear();
                note.suggestion_type.clear();
                note.reported_by.insert(0, own);
            }
        }
        note.settle_type();
        Some(true)
    }

    /// Takes report `report` out of card `id`: it is a suggestion of its own again.
    pub(super) fn take_out(&mut self, id: &str, report: &str, at: &str) -> Option<StatusNote> {
        let note = self.open_suggestion(id)?;
        let index = note
            .reported_by
            .iter()
            .skip(1)
            .position(|one| one.id.eq_ignore_ascii_case(report) && !one.title.is_empty())?
            + 1;
        let mut out = note.reported_by.remove(index);
        note.settle_type();
        let card = note.id.clone();
        self.status_last += 1;
        let related = std::mem::take(&mut out.related);
        let own = StatusNote {
            id: format!("S{}", self.status_last),
            title: format!("{}: {}", word_of(&out.kind), out.title),
            detail: std::mem::take(&mut out.detail),
            sent_at: out.at.clone(),
            thread: out.name.clone(),
            kind: "suggestion".to_string(),
            suggestion_type: out.kind.clone(),
            priority: out.priority.clone(),
            apart_from: Some(Apart {
                card,
                related,
                at: at.to_string(),
            }),
            reported_by: vec![Report {
                id: String::new(),
                title: String::new(),
                ..out
            }],
            ..StatusNote::default()
        };
        self.statuses.push(own.clone());
        Some(own)
    }

    /// Puts suggestion `id` back on the card it was taken out of.
    pub(super) fn put_back(&mut self, id: &str, at: &str) -> Option<StatusNote> {
        let from = self.open_suggestion(id)?.apart_from.clone()?;
        let card = self.open_suggestion(&from.card)?;
        let before = (card.sent_at.clone(), card.raised_at.clone());
        let reports = self.take_suggestion(id)?;
        self.join_suggestion(&from.card, reports, from.related, at)?;
        // Undoing brings nothing new, so the card keeps its place.
        let card = self.open_suggestion(&from.card)?;
        (card.sent_at, card.raised_at) = before;
        Some(card.clone())
    }
}

/// Joining must lose nothing: neither words nor a risk, and it can be undone.
#[cfg(test)]
mod tests {
    use super::*;

    const NOON: &str = "2026-12-26T12:00:00.000Z";
    const LATER: &str = "2026-12-26T15:00:00.000Z";

    fn report(session: &str, title: &str, kind: &str) -> Report {
        Report {
            session: session.to_string(),
            name: format!("Chat {session}"),
            at: NOON.to_string(),
            title: title.to_string(),
            detail: format!("What happened to {session}."),
            kind: kind.to_string(),
            ..Report::default()
        }
    }

    /// One card (S1) that chat `a` sent.
    fn one_card() -> NeedsYouRecord {
        let mut record = NeedsYouRecord::default();
        record
            .add_status_with_kind(
                "Bug: The menu fails",
                "It says no.",
                "Chat a",
                NOON,
                "suggestion",
            )
            .expect("a card");
        record.open_suggestion("S1").expect("open").reported_by = vec![Report {
            title: String::new(),
            detail: String::new(),
            ..report("a", "", "bug")
        }];
        record
    }

    #[test]
    fn a_risk_that_joins_raises_the_card_and_keeps_every_word() {
        let mut record = one_card();
        let again = vec![report("b", "The menu is dead in the browser", "bug")];
        let note = record.join_suggestion("S1", again, false, LATER).unwrap();
        assert_eq!((note.times(), note.sent_at.as_str()), (2, NOON));
        let risk = vec![report("c", "Snooze can lose a card", "risk")];
        let note = record.join_suggestion("S1", risk, true, LATER).unwrap();
        assert_eq!((note.times(), note.sent_at.as_str()), (2, LATER));
        assert_eq!(note.title, "Risk: The menu fails");
        let whole = note.whole_detail();
        for words in [
            "It says no.",
            "menu is dead",
            "to b.",
            "**Risk:** Snooze can",
            "to c.",
        ] {
            assert!(whole.contains(words), "{words} is missing from {whole}");
        }
        assert_eq!(record.statuses.len(), 1);
    }

    #[test]
    fn taking_out_and_undo_bring_back_what_was_there() {
        let mut record = one_card();
        let risk = vec![report("c", "Snooze can lose a card", "risk")];
        record.join_suggestion("S1", risk, true, LATER).unwrap();
        let before = record.open_suggestion("S1").unwrap().clone();
        let own = record.take_out("S1", "r2", LATER).unwrap();
        assert_eq!(own.title, "Risk: Snooze can lose a card");
        assert_eq!(own.detail, "What happened to c.");
        assert_eq!(
            record.open_suggestion("S1").unwrap().title,
            "Bug: The menu fails"
        );
        let back = record
            .put_back(&own.id, "2026-12-26T16:00:00.000Z")
            .unwrap();
        assert_eq!(back, before);
        assert_eq!(record.statuses.len(), 1);
    }

    #[test]
    fn a_card_takes_the_highest_rating_until_the_user_chooses_one() {
        let rated = |session: &str, rating: &str| Report {
            priority: rating.to_string(),
            ..report(session, &format!("The menu fails for {session}"), "bug")
        };
        let mut record = one_card();
        let card = record.open_suggestion("S1").unwrap();
        assert!(card.rate("p3", 0, false));
        let note = record.join_suggestion("S1", vec![rated("b", "p1")], false, LATER);
        assert_eq!(note.unwrap().priority, "p1");
        // Out and back again.
        let own = record.take_out("S1", "r2", LATER).unwrap();
        assert_eq!(own.priority, "p1");
        assert_eq!(record.open_suggestion("S1").unwrap().priority, "p3");
        assert_eq!(record.put_back(&own.id, LATER).unwrap().priority, "p1");
        // The user's own choice stays, whatever agents say after it.
        assert!(record.open_suggestion("S1").unwrap().rate("p2", 0, true));
        let note = record.join_suggestion("S1", vec![rated("c", "p0")], false, LATER);
        assert_eq!(note.unwrap().priority, "p2");
        let card = record.open_suggestion("S1").unwrap();
        assert!(!card.rate("p0", 0, false));
        let stored = serde_json::to_string(&record).unwrap();
        let read: NeedsYouRecord = serde_json::from_str(&stored).unwrap();
        assert_eq!(read.statuses[0].priority, "p2");
        assert!(read.statuses[0].rated_by_user);
    }

    #[test]
    fn the_same_agent_twice_counts_once_but_its_words_and_risk_stay() {
        let mut record = one_card();
        let more = vec![report("a", "The menu fails on the phone too", "risk")];
        let note = record.join_suggestion("S1", more, false, LATER).unwrap();
        assert_eq!((note.times(), note.is_risk()), (1, true));
        assert!(note.detail.contains("on the phone too"));
        assert_eq!(note.sent_at, LATER);
    }

    #[test]
    fn dropping_takes_back_only_its_own_report() {
        let mut record = one_card();
        let again = vec![report("b", "The menu is dead", "bug")];
        record.join_suggestion("S1", again, false, LATER).unwrap();
        assert_eq!(record.withdraw("S1", "stranger", false), Some(false));
        assert_eq!(record.withdraw("S1", "a", false), Some(true));
        let left = record.open_suggestion("S1").unwrap();
        assert_eq!(
            (left.title.as_str(), left.times()),
            ("Bug: The menu is dead", 1)
        );
        assert_eq!(left.detail, "What happened to b.");
    }
}
