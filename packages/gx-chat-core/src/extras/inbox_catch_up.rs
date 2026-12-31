//! Catch up follows the Inbox: Pings first, then what is under Review (Read is Seen there, or Merge,
//! `inbox_review`), then unread statuses under Finished. Answering a
//! ping moves on by itself, and the answer waits a few seconds behind an Undo (`held.rs`). Read (→)
//! marks a status seen, Later (←) keeps it in the Inbox. A reader who opened an item further down
//! goes on below it; at the end of the list the pause card says what still waits above.
//! The end card counts what was read, answered and kept,
//! lists what was kept, and closes itself two seconds after it shows (once nothing can be undone).
//!
//! Where it stands is worked out from the Inbox each time, not stored step by step: the session
//! keeps what it went through and what the reader pressed. What comes in meanwhile joins it, and a
//! status read or an ask answered anywhere else (another computer, the phone, the chat) drops out
//! of what is left, unless it is the card on screen (`arrivals.rs`).
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User, on the Catch up mockups (swipe through statuses): a Catch up button in the Inbox header,
//! there even while the Inbox is folded and covering the asks too (Q649 B); one card per status
//! (Q650 A); right reads, left keeps for later, with Undo (Q651 A); a pause card between the last
//! status and the first ask with Go to the asks or Stop here (Q652 A); an ask opens full size with
//! a thin Catch up strip (Q653 A); the end shows what was read, answered and kept, with the kept
//! ones listed (Q654 A), and "close after 2 seconds of showing".
//! CDXC:Coordinators 2026-12-10 DECISION: User, asked "for the catch up i want to show it in a
//! better way" and shown six places, picked Q1146 A "Inbox bar play button": `catchUpButton` is a
//! small ▶ with its `count` (statuses and asks) in the Inbox bar, before ⋯, there open or folded,
//! on desktop, web and phone. Supersedes Q649 B's wide button and Q776 C's first row of the open
//! Inbox and ⋯ menu item (moved there because the wide button took too much of the bar).
//! CDXC:Coordinators 2026-12-08 DECISION: User, of the Catch up card docked above the Inbox: "please
//! show this catch up in the center of the screen instead of what you're showing also we need to
//! show the cards for next previews top of the bar of live pages", and of "Open page" sending the
//! page to a new tab: "this is not good". The run draws centered over the window, a Live page (a
//! status, or an ask that is a page) shows as itself inside it, large, to read and answer there, and
//! a strip of the next cards (`queue`) runs along its top, the current one marked; clicking one
//! jumps to it (`jump`). Popping the page out into its own window stays as a secondary button.
//! CDXC:Coordinators 2026-12-09 DECISION: User, of the centered card: "doesn't work right now,
//! sometimes big sometimes small and it doesn't show the actions easily at the bottom like it should
//! (snooze, etc)", picking Q1008 B "List and card": one card of a fixed size for every step, the
//! list of everything the run goes through beside it (`list`: current, left, read, answered,
//! later, snoozed, dismissed), every ask drawn inside the card (`ask.row`; no separate panel), and
//! a bar fixed at the card's bottom with Later, Snooze, Dismiss (`ask.snooze`, `ask.dismiss`,
//! both noted through `settle`), Pop out and the card's next step. The phone keeps its full screen
//! card with the same bar and no list. Supersedes the 2026-12-08 strip along the top and Q653 A's
//! ask opened in its own panel.
//! CDXC:Coordinators 2026-12-23 DECISION: User, on the Catch up page, kept "List and card"
//! and picked all ten small improvements: a thread's approval is answered inside (`ask.approval`,
//! no longer only Open approval); every item can be snoozed, finished ones and approvals too
//! (`row_snooze.rs`); answers can be undone (`held.rs`); the counts use the list's words, "3 pings,
//! 3 finished"; one Reply and one Read for a Live page, in the bar, with the page's own reply box
//! and Seen button gone here; the words that led to an item and its thread's name (`why.rs`); keys
//! 1 to 4 for the answers, which stand right above the bar with their numbers (`ask.answers`);
//! Mark all finished as read, with Undo (`readAll`); a hotkey that opens Catch up; and no work item
//! number on the bar.
//! CDXC:Coordinators 2026-12-26 DECISION: User (W1067), after Seen on an item opened from the middle
//! of the list: "it took me up to review the first item review. This is wrong. It should just keep
//! me where I am and show me the next one after, please." The run has a place in the list
//! (`CatchUpState::at`): whatever is done with an item, the next one is the first one left below it,
//! through the sections under it, never one above. What was passed over stays in the list, and the
//! pause card at the end of it says so, with a way to start from the top. Catch up itself still
//! starts at the top.
//! CDXC:Coordinators 2026-12-26 DECISION: User (W1063): "blockers and suggestions can be at first",
//! then on the page with the choices "Suggestions after review: only blocked ones come first", "the
//! same everywhere". Catch up is two (`Part`, the dock's `catchUpParts`): the main one goes through
//! what an agent has stopped for, the other pings, what is for review, then the suggestions; what
//! finished has a quieter one of its own on its header, which the end of the main one offers.
//! `catchUpButton` stays for phones from before that, which get everything in one run.
//! SEE-ALSO: apps/desktop/src/app/native_chat/inbox_catch_up.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/InboxCatchUp.tsx (the phone).

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

mod answers;
pub(crate) mod arrivals;
mod cards;
pub(crate) mod elsewhere;
pub(crate) mod held;
pub mod items;
mod looking;
pub(crate) mod pages;
mod seats;
mod solo;
mod steps;
mod why;

use held::Place;
pub(super) use looking::reopens;
pub use looking::Past;
pub(crate) use looking::{reopened, taken_back};
use steps::Step;

/// How long the end card shows before Catch up closes by itself (the user's note on Q654).
pub const END_CLOSES_AFTER_MS: u64 = 2_000;

/// The most next cards the strip along the run's top lists; `queueMore` counts the rest.
pub const QUEUE_SHOWN: usize = 12;

/// What the run's last step did, for its Undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// Read (Seen or Merge in Review), on one finished item or on a whole section.
    Read,
    /// Later on a finished item.
    Later,
    /// Later on a ping.
    AskLater,
    /// An answer, Reply, Snooze or Dismiss still waiting to go out (`held.rs`).
    Held,
    /// The answers to a page, taken back to change them (`looking::taken_back`).
    TakenBack,
    /// A page sent from its card (`pages.rs`).
    Page,
}

/// What a run goes through. A client that splits Catch up in two starts it with a `part`
/// (the dock's `catchUpParts`); one that does not gets everything in one run, as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Everything,
    /// What an agent has stopped for, the other pings, what is for review, then the suggestions.
    Main,
    /// What finished, on its own.
    Finished,
}

impl Part {
    fn takes_status(self, row: &Value) -> bool {
        match self {
            Part::Everything => true,
            Part::Main => super::inbox_review::is_review(row),
            Part::Finished => !super::inbox_review::is_review(row),
        }
    }

    fn takes_ask(self, row: &Value) -> bool {
        match self {
            Part::Everything => !is_suggestion(row),
            Part::Main => true,
            Part::Finished => false,
        }
    }
}

/// One Catch up run in this chat, while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatchUpState {
    pub open: bool,
    pub part: Part,
    /// The unread statuses in Inbox order when it started: `(page id, thread name)`.
    pub statuses: Vec<(String, String)>,
    /// The asks when it started (dock row keys), in the Inbox's order.
    pub asks: Vec<String>,
    /// Statuses marked read here, with the name their Seen was recorded under (for Undo).
    pub read: Vec<(String, String)>,
    /// Statuses kept for later.
    pub later: Vec<String>,
    /// Asks kept for later.
    pub kept: Vec<String>,
    /// Where the reader is in the list: the item opened from it, or the last one done. The card is
    /// the first one left from there on; `None` is the top.
    pub at: Option<String>,
    /// What was done, newest last; Undo takes the newest back.
    pub steps: Vec<Step>,
    /// The answers waiting out their Undo, oldest first. Kept when the run closes, like the rest
    /// down to `cancels` ([`CatchUpState::closed`]).
    pub held: Vec<held::Held>,
    /// The answers given in the Inbox of every project, while they are on their way. Kept as well.
    pub elsewhere: Vec<elsewhere::Elsewhere>,
    /// What Undo gave back with a row, until it is answered again.
    pub given_back: Vec<held::GivenBack>,
    /// The Live pages sent from their cards that can still be taken back.
    pub pages: Vec<pages::SentPage>,
    /// Answers that went out and are not settled yet. Kept when the run closes, like the next one.
    pub sent: Vec<held::Sent>,
    /// The calls that only keep or drop gxserver's copy of a held answer.
    pub hold_requests: Vec<u64>,
    /// The copies being dropped, until gxserver says so.
    pub cancels: Vec<held::Cancel>,
    /// Set while a held answer goes out, so it is not held again.
    pub sending: bool,
    /// The ask on the card and when it was shown: its answers take no click right away.
    pub shown: Option<(String, i64)>,
    /// The rows of everything kept, as they read when kept, for the end card's list.
    pub kept_rows: Vec<Value>,
    /// The asks that were open when it started and are gone now (answered) are counted from
    /// `asks`; this counts how many asks it opened, so the end says "answered" only for those.
    pub opened_asks: Vec<String>,
    /// Items answered, snoozed or dismissed here, with which (`answered`, `snoozed`,
    /// `dismissed`): asks by key, statuses by id.
    pub settled: Vec<(String, String)>,
    /// The list's Done section is open (`showRead`), showing what was gone through.
    pub show_read: bool,
    /// The list's sections that are folded ([`SECTIONS`]). The run goes past what is in them,
    /// except the card it is on.
    pub folded: std::collections::BTreeSet<String>,
    /// The list in original Inbox order, independent of jumps (a status's row by page id, an ask's dock row by
    /// key), so the card it is on can still be drawn after its agent retires or replaces it.
    pub rows: Vec<(String, Value)>,
    /// What came in while it was open and was not on screen yet.
    pub fresh: Vec<String>,
    /// The end of the list went back up for those: only they come from here on, so what was passed
    /// over above does not come along with them. A row opened, or Start from the top, ends it.
    pub back: bool,
    /// The card on screen, as the last document drew it.
    pub on: Option<String>,
    /// That card was answered here, in a way the run does not hold (a page's own Submit).
    pub acted: bool,
    /// The renderer says when a page was sent from its card (`sent`), so a page that leaves the
    /// Inbox without that was answered somewhere else. A renderer that doesn't goes on by itself.
    pub hears_pages: bool,
    /// The done item opened again from the list; the card goes back to the run's own after it.
    pub looking: Option<String>,
    /// One notice opened from its row (`open`, `solo.rs`), not a run through the Inbox.
    pub solo: bool,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// The dock rows Catch up goes through: every ping still open in the Inbox (asks, to-dos,
/// decisions, approvals, finished lines of work), not one already settled.
///
/// CDXC:Coordinators 2026-12-15 DECISION:
/// User (W510): "The catch up only shows pages, it should also show all other things in the
/// pings/finished please (even the floating card ones should be shown there pls". Catch up walks
/// every row of Pings, approvals and rows that need no answer included, and every status under
/// Finished, to-do style ones included ([`caught_up_statuses`]); a row that is not a page draws
/// with its floating card's content and buttons. Supersedes the 2026-12-06 rule that walked only
/// the statuses that are pages and left approvals to their cards. Suggestions keep their own
/// section, which the main Catch up of a client that splits it in two walks last (2026-12-26 in the
/// file's header).
fn ask_rows(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .filter(|row| row["settled"] != true && !text(row, "key").is_empty())
        .collect()
}

/// A status's id in the run: its page's id, or a to-do style status's row key
/// (`status-note:<id>`).
pub(super) fn status_id(row: &Value) -> &str {
    match text(row, "pageId") {
        "" => text(row, "key"),
        page => page,
    }
}

/// The to-do style status a run id names (`status-note:<id>`), if it is one.
fn note_status_id(id: &str) -> Option<&str> {
    id.strip_prefix("status-note:")
}

/// The statuses Catch up goes through: everything under Review, then everything under Finished,
/// pages and to-do style statuses alike, in the order the Inbox lists them.
pub fn caught_up_statuses(statuses: &[Value]) -> Vec<Value> {
    [
        super::inbox_review::REVIEW.0,
        super::inbox_statuses::FINISHED.0,
    ]
    .into_iter()
    .flat_map(|kind| {
        statuses
            .iter()
            .filter(move |row| super::inbox_statuses::kind_of(row) == kind)
    })
    .filter(|row| !status_id(row).is_empty())
    .cloned()
    .collect()
}

pub(super) fn is_suggestion(row: &Value) -> bool {
    super::inbox_statuses::kind_of(row) == "suggestions" && !status_id(row).is_empty()
}

/// The suggestions as pings, for the run that goes through them: Queue it is the answer above the
/// bar, its Dismiss the bar's, and Reply stands beside it.
pub fn suggestion_asks(statuses: &[Value]) -> Vec<Value> {
    statuses
        .iter()
        .filter(|row| is_suggestion(row))
        .map(|row| {
            let own = &row["suggestion"];
            let mut ask = row.clone();
            if own.is_object() {
                ask["buttons"] = json!([own["doIt"]]);
                ask["dismiss"] = own["notNow"]["command"].clone();
                ask["dismissLabel"] = own["notNow"]["label"].clone();
                ask["reply"] = own["reply"].clone();
                ask["comment"] = own["comment"].clone();
            }
            ask
        })
        .collect()
}

/// The two Catch ups of a client that splits them: `main` and `finished`, each `{label, count,
/// hint, command}` or `null` with nothing to go through.
pub fn parts(rows: &[Value], statuses: &[Value], suggestions: usize) -> Value {
    let review = review_count(statuses.iter());
    let finished = statuses.len() - review;
    let start = |part: &str| json!({ "type": "inboxCatchUp", "op": "start", "part": part });
    let pings = ask_rows(rows).len();
    let count = pings + review + suggestions;
    json!({
        "main": if count == 0 {
            Value::Null
        } else {
            json!({
                "label": "Catch up",
                "count": count,
                "hint": main_counts(pings, review, suggestions),
                "command": start("main"),
            })
        },
        "finished": if finished == 0 {
            Value::Null
        } else {
            json!({
                "label": "Go through what finished",
                "count": finished,
                "hint": finished_words(finished),
                "command": start("finished"),
            })
        },
    })
}

fn finished_words(count: usize) -> String {
    format!("{count} finished")
}

/// "3 pings, 2 to review, 1 suggestion", in the order they come.
fn main_counts(pings: usize, review: usize, suggestions: usize) -> String {
    [
        (pings > 0).then(|| plural(pings, "ping", "pings")),
        (review > 0).then(|| format!("{review} to review")),
        (suggestions > 0).then(|| plural(suggestions, "suggestion", "suggestions")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// The Inbox bar's Catch up button (▶ and its `count`), `null` when there is nothing to go through.
pub fn button(rows: &[Value], statuses: &[Value]) -> Value {
    let asks = ask_rows(rows).len();
    if asks == 0 && statuses.is_empty() {
        return Value::Null;
    }
    json!({
        "label": "Catch up",
        "count": statuses.len() + asks,
        "hint": counts(asks, review_count(statuses.iter()), statuses.len()),
        "command": { "type": "inboxCatchUp", "op": "start" },
    })
}

/// "3 pings, 2 to review, 3 finished": the list's own words, in its order. `statuses` counts both
/// what is for review and what is finished.
fn counts(pings: usize, review: usize, statuses: usize) -> String {
    let finished = statuses - review;
    let words: Vec<String> = [
        (pings > 0).then(|| plural(pings, "ping", "pings")),
        (review > 0).then(|| format!("{review} to review")),
        (finished > 0).then(|| format!("{finished} finished")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if words.is_empty() {
        return plural(0, "ping", "pings");
    }
    words.join(", ")
}

fn review_count<'a>(rows: impl Iterator<Item = &'a Value>) -> usize {
    rows.filter(|row| super::inbox_review::is_review(row))
        .count()
}

/// Whether the run's item `id` is for review: as the Inbox has it now, else as it last had it. A done
/// one stays as it was, or the reader, who stands there, would move with it to another section.
fn is_review(run: &CatchUpState, statuses: &[Value], id: &str) -> bool {
    let listed = || statuses.iter().find(|row| status_id(row) == id);
    let row = if run.is_done(id) {
        started_row(run, id).or_else(listed)
    } else {
        listed().or_else(|| started_row(run, id))
    };
    row.is_some_and(super::inbox_review::is_review)
}

/// Whether its button is a Merge (`inbox_review::merges`).
fn merges(run: &CatchUpState, statuses: &[Value], id: &str) -> bool {
    (statuses.iter().find(|row| status_id(row) == id))
        .or_else(|| started_row(run, id))
        .is_some_and(super::inbox_review::merges)
}

impl CatchUpState {
    /// How an item was settled here, if it was.
    fn settled_as(&self, id: &str) -> Option<&str> {
        self.settled
            .iter()
            .find(|(settled, _)| settled == id)
            .map(|(_, how)| how.as_str())
    }

    /// Whether something was done with `id` here.
    fn is_done(&self, id: &str) -> bool {
        self.settled_as(id).is_some()
            || self.read.iter().any(|(read, _)| read == id)
            || self.later.iter().chain(&self.kept).any(|kept| kept == id)
    }

    /// What is left of it once it closes: the answers still waiting or on their way.
    fn closed(&mut self) -> Self {
        let before = std::mem::take(self);
        Self {
            held: before.held,
            elsewhere: before.elsewhere,
            given_back: before.given_back,
            pages: before.pages,
            sent: before.sent,
            hold_requests: before.hold_requests,
            cancels: before.cancels,
            ..Self::default()
        }
    }

    /// The reader is at `id` now, if the run has it.
    fn stand_at(&mut self, id: &str) {
        if self.rows.iter().any(|(known, _)| known == id) {
            self.at = Some(id.to_string());
        }
    }
}

/// Where the run stands, worked out from the Inbox as it is now.
struct Now<'a> {
    /// Everything still to go through, in the list's order.
    left: Vec<&'a str>,
    /// The item on the card, one of `left`; `None` once nothing is left from where the reader is on.
    current: Option<&'a str>,
    /// The statuses of `left`.
    statuses_left: Vec<&'a (String, String)>,
    /// Those of `left` in a folded section, which only a press on the list opens.
    folded: Vec<&'a str>,
    /// The asks of `left` (still in the Inbox, not kept), with their rows.
    asks_left: Vec<&'a Value>,
    /// The asks it started with that left the Inbox (answered or dismissed).
    answered: usize,
    /// `current` left the Inbox, by its agent or somewhere else, and is drawn from the row the run
    /// has of it.
    gone: bool,
}

impl Now<'_> {
    fn status(&self) -> Option<&(String, String)> {
        let current = self.current?;
        (self.statuses_left.iter().copied()).find(|(id, _)| id == current)
    }

    fn ask(&self) -> Option<&Value> {
        let current = self.current?;
        (self.asks_left.iter().copied()).find(|row| text(row, "key") == current)
    }
}

/// The ids of everything the run started with, as the list shows them: Pings, Review, Finished,
/// Suggestions.
fn in_order<'a>(run: &'a CatchUpState, statuses: &[Value]) -> Vec<&'a str> {
    let ids = in_sections(run, statuses).into_iter();
    ids.map(|(_, id)| id).collect()
}

/// The list's sections by id, in their order.
const SECTIONS: [&str; 4] = ["pings", "review", "finished", "suggestions"];

/// [`in_order`] with the place of each one's section in [`SECTIONS`].
fn in_sections<'a>(run: &'a CatchUpState, statuses: &[Value]) -> Vec<(usize, &'a str)> {
    let mut ids: Vec<(usize, &str)> = run
        .rows
        .iter()
        .map(|(id, row)| {
            let section = if is_suggestion(row) {
                3
            } else if row["kind"] != "status" {
                0
            } else if is_review(run, statuses, id) {
                1
            } else {
                2
            };
            (section, id.as_str())
        })
        .collect();
    ids.sort_by_key(|(section, _)| *section);
    ids
}

/// The pages their agents retired or replaced, lower case (gxserver's `retiredPageIds`).
fn retired_ids(state: &ChatState) -> std::collections::BTreeSet<String> {
    state
        .session
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect()
}

/// The row the run started with for `id` (a status's page id or an ask's key).
fn started_row<'a>(run: &'a CatchUpState, id: &str) -> Option<&'a Value> {
    run.rows
        .iter()
        .find(|(known, _)| known == id)
        .map(|(_, row)| row)
}

/// CDXC:Coordinators 2026-12-10 DECISION:
/// Issue #1549 (the user's brief W280): "When the user is reading a Live page and it gets retired or
/// replaced, keep it in view, marked "Retired" or "Replaced" (with a way to open the new one),
/// instead of it vanishing." Catch up worked out its card from what is still in the Inbox, so an
/// agent's `ghostex page retire` (or a newer copy) took the page being read away and the run jumped
/// to the next card on its own. The card the run is on stays, drawn from the row it started with,
/// until the reader moves on (Read, Later, Next or Stop); retired cards it has not reached yet still
/// drop out, and a status read or an ask answered anywhere else still moves on as before.
fn now<'a>(
    run: &'a CatchUpState,
    rows: &'a [Value],
    statuses: &[Value],
    retired: &std::collections::BTreeSet<String>,
) -> Now<'a> {
    let unread: std::collections::BTreeSet<&str> = statuses.iter().map(status_id).collect();
    let is_retired = |id: &str| retired.contains(&id.to_ascii_lowercase());
    let open = ask_rows(rows);
    let order = in_sections(run, statuses);
    let from = (run.at.as_deref())
        .and_then(|at| order.iter().position(|(_, id)| *id == at))
        .unwrap_or(0);
    let mut now = Now {
        left: Vec::new(),
        current: None,
        statuses_left: Vec::new(),
        folded: Vec::new(),
        asks_left: Vec::new(),
        answered: 0,
        gone: false,
    };
    for (place, (section, id)) in order.into_iter().enumerate() {
        // The card on screen stays when its own section folds.
        let folded_away = run.folded.contains(SECTIONS[section])
            && [&run.at, &run.on]
                .iter()
                .all(|on| on.as_deref() != Some(id));
        // Only the card the reader is on can be one whose page was retired under them.
        let may_be_gone = place >= from
            && now.current.is_none()
            && !folded_away
            && (!run.back
                || run.at.as_deref() == Some(id)
                || run.fresh.iter().any(|new| new == id));
        let stays = |page: bool| {
            is_retired(id)
                || (run.on.as_deref() == Some(id) && !run.acted && (!page || run.hears_pages))
        };
        let gone;
        if let Some(status) = run.statuses.iter().find(|(status, _)| status == id) {
            let done = run.later.iter().any(|later| later == id)
                || run.settled_as(id).is_some()
                || run.read.iter().any(|(read, _)| read == id);
            gone = !unread.contains(id);
            if done || (gone && !(may_be_gone && stays(note_status_id(id).is_none()))) {
                continue;
            }
            now.statuses_left.push(status);
        } else {
            if run.kept.iter().any(|kept| kept == id) || run.settled_as(id).is_some() {
                continue;
            }
            let row = open.iter().copied().find(|row| text(row, "key") == id);
            gone = row.is_none();
            let row = row.or_else(|| {
                started_row(run, id).filter(|row| {
                    let page = &row["open"]["page"];
                    may_be_gone
                        && (is_retired(text(page, "pageId")) || stays(page["url"].is_string()))
                })
            });
            let Some(row) = row else {
                continue;
            };
            now.asks_left.push(row);
        }
        now.left.push(id);
        if folded_away {
            now.folded.push(id);
        }
        if may_be_gone {
            now.current = Some(id);
            now.gone = gone;
        }
    }
    // The end of the list: what came in above and was not on screen yet comes before the end.
    if now.current.is_none() {
        now.current = (now.left.iter().copied())
            .filter(|id| !now.folded.contains(id))
            .find(|id| run.fresh.iter().any(|new| new == id));
    }
    now.answered = run
        .opened_asks
        .iter()
        .filter(|key| !run.kept.contains(key))
        .filter(|key| run.settled_as(key).is_none())
        .filter(|key| !open.iter().any(|row| text(row, "key") == key.as_str()))
        .filter(|key| !(now.gone && now.current == Some(key.as_str())))
        .count();
    now
}

/// What the card says when its page was taken back: Replaced, with Open newest, when this chat
/// knows a newer page from the same file; Retired otherwise (a page replaced from another file
/// says so itself, with its own Open newest, `visual_pages/theme.rs`).
fn gone_notice(state: &ChatState, page_id: &str) -> Value {
    let view = state.session.resource_index.view();
    if view.is_withdrawn_by_user(page_id)
        || state
            .extras
            .panels
            .pending_page_withdrawals
            .contains_key(&page_id.to_ascii_lowercase())
    {
        return json!({
            "label": "Withdrawn",
            "line": "You withdrew this page. It stays here until you move on.",
            "newest": Value::Null,
        });
    }
    if let Some(rep) = view.replaced_by_page(page_id) {
        let url = rep
            .url
            .clone()
            .or_else(|| crate::questions::open_questions::page_url(state, &rep.id))
            .or_else(|| {
                view.page_by_id_ignore_ascii_case(&rep.id)
                    .and_then(|e| e.url.clone())
            });
        let command = match url {
            Some(url) => json!({
                "type": "openResource",
                "id": rep.id,
                "page": { "url": url, "title": rep.title, "pageId": rep.id },
            }),
            None => json!({ "type": "openResource", "id": rep.id }),
        };
        return json!({
            "label": "Replaced",
            "line": "A newer version replaced this page. It stays here until you move on.",
            "newest": { "label": "Open newest", "command": command },
        });
    }
    let records = view.records();
    let retired = retired_ids(state);
    let newest = records
        .iter()
        .find(|entry| entry.id.eq_ignore_ascii_case(page_id))
        .and_then(|old| {
            old.source
                .clone()
                .filter(|source| !source.trim().is_empty())
        })
        .and_then(|source| {
            records
                .iter()
                .filter(|entry| {
                    entry.kind == "page"
                        && !entry.id.eq_ignore_ascii_case(page_id)
                        && entry.source.as_deref() == Some(source.as_str())
                        && !retired.contains(&entry.id.to_ascii_lowercase())
                })
                .max_by_key(|entry| entry.at_ms.unwrap_or(0))
        });
    match newest {
        Some(entry) => {
            let url = crate::questions::open_questions::page_url(state, &entry.id)
                .or_else(|| entry.url.clone());
            let command = match url {
                Some(url) => json!({
                    "type": "openResource",
                    "id": entry.id,
                    "page": { "url": url, "title": entry.title, "pageId": entry.id },
                }),
                None => json!({ "type": "openResource", "id": entry.id }),
            };
            json!({
                "label": "Replaced",
                "line": "A newer version replaced this page. It stays here until you move on.",
                "newest": { "label": "Open newest", "command": command },
            })
        }
        None => json!({
            "label": "Retired",
            "line": "Its agent took this page back. It stays here until you move on.",
            "newest": Value::Null,
        }),
    }
}

/// What the card says when its item was answered, seen or closed somewhere else. `elsewhere` marks
/// it for the bar, which then has only Next.
fn elsewhere_notice() -> Value {
    json!({
        "label": "Done",
        "line": "This was answered somewhere else. It stays here until you move on.",
        "newest": Value::Null,
        "elsewhere": true,
    })
}

/// The open run as the renderers draw it, `null` while closed: `{phase, title, counts, progress,
/// close, card | pause | ask | end, seats, undo, done}`. `phase` is `status`, `pause`, `ask` or
/// `end`, `seats` the bar under any of them.
pub fn value(
    state: &ChatState,
    context: &ChatContext,
    rows: &[Value],
    statuses: &[Value],
    past: &Past,
) -> Value {
    let mut out = drawn(state, context, rows, statuses, past);
    if out.is_object() {
        out["seats"] = seats::of(&out);
    }
    out
}

fn drawn(
    state: &ChatState,
    context: &ChatContext,
    rows: &[Value],
    statuses: &[Value],
    past: &Past,
) -> Value {
    let run = &state.extras.panels.inbox_catch_up;
    if !run.open {
        return Value::Null;
    }
    let now = now(run, rows, statuses, &retired_ids(state));
    if run.solo {
        return solo::value(state, context, &now);
    }
    let close = json!({ "type": "inboxCatchUp", "op": "close" });
    let approved = run
        .read
        .iter()
        .filter(|(id, _)| started_row(run, id).is_some_and(super::inbox_review::merges))
        .count();
    let read = run.read.len() - approved;
    let later = run.later.len();
    // The progress bar, in the list's order: the phone puts a gap after the pings.
    let suggested =
        |rows: &mut dyn Iterator<Item = &Value>| rows.filter(|row| is_suggestion(row)).count();
    let suggestions = suggested(&mut run.rows.iter().map(|(_, row)| row));
    let suggestions_left = suggested(&mut now.asks_left.iter().copied());
    let pings = run.asks.len() - suggestions;
    let segments = |kind: &'static str, all: usize, left: usize| {
        (0..all).map(move |index| json!({ "kind": kind, "done": index < all - left }))
    };
    let progress: Vec<Value> = segments("ask", pings, now.asks_left.len() - suggestions_left)
        .chain(segments(
            "status",
            run.statuses.len(),
            now.statuses_left.len(),
        ))
        .chain(segments("suggestion", suggestions, suggestions_left))
        .collect();
    let steps = steps::standing(state);
    let typed = (steps.last())
        .filter(|step| step.took == Took::Held)
        .and_then(|step| {
            let row = step.ids.first()?;
            Some((row.as_str(), held::typed_for(state, row)?))
        });
    let (undo, done) = steps::values(steps, &run.settled, typed, past, context.now_millis());
    let mut out = json!({
        "title": "Catch up",
        "close": close,
        "progress": progress,
        "undo": undo,
        "done": done,
        "statusesSplit": pings,
        "counts": counts(
            now.asks_left.len(),
            now.statuses_left
                .iter()
                .filter(|(id, _)| is_review(run, statuses, id))
                .count(),
            now.statuses_left.len(),
        ),
    });
    if run.part != Part::Everything {
        let left = now.statuses_left.len();
        out["counts"] = if run.part == Part::Main {
            json!(main_counts(
                now.asks_left.len() - suggestions_left,
                left,
                suggestions_left
            ))
        } else {
            json!(finished_words(left))
        };
    }
    out["part"] = match run.part {
        Part::Everything => Value::Null,
        Part::Main => json!("main"),
        Part::Finished => json!("finished"),
    };
    out["queue"] = json!(queue(run, &now, statuses));
    let list = list(run, &now, statuses, past);
    out["listView"] = list_view(run, &now, &list);
    out["list"] = json!(list);
    out["queueMore"] =
        json!((now.statuses_left.len() + now.asks_left.len()).saturating_sub(QUEUE_SHOWN));
    let here = (now.left.iter()).position(|id| Some(*id) == now.current);
    out["toCome"] = json!((now.left.iter().enumerate())
        .filter(|(_, id)| !now.folded.contains(id))
        .filter(|(place, id)| match here {
            Some(here) if *place > here && !run.back => true,
            Some(here) => *place != here && run.fresh.iter().any(|new| new == *id),
            None => false,
        })
        .count());
    if let Some(id) = looking::on(run, &now) {
        looking::draw(&mut out, state, context, run, id, past);
        return out;
    }
    if let Some((id, _)) = now.status() {
        let row = statuses
            .iter()
            .find(|row| status_id(row) == id.as_str())
            .or_else(|| started_row(run, id))
            .cloned()
            .unwrap_or(Value::Null);
        let stand = cards::Stand::of(state, now.gone, id);
        out["phase"] = json!("status");
        out["card"] = cards::status(state, run, id, &row, &stand);
        return out;
    }
    if let Some(row) = now.ask() {
        let page_id = text(&row["open"]["page"], "pageId");
        let stand = cards::Stand::of(state, now.gone, page_id);
        // Counted by how many are through, so an ask jumped to reads as the next one.
        let place = run.asks.len() - now.asks_left.len() + 1;
        out["phase"] = json!("ask");
        out["ask"] = cards::ask(state, context, row, place, &stand);
        return out;
    }
    let answered = now.answered;
    let settled = |how: &str| {
        run.settled
            .iter()
            .filter(|(_, settled)| settled == how)
            .count()
    };
    let chips = chips(&[
        (approved, "approved"),
        (read, "seen"),
        (answered + settled("answered"), "answered"),
        (later + run.kept.len(), "skipped"),
        (settled("snoozed"), "snoozed"),
        (settled("dismissed"), "discarded"),
    ]);
    // Only an item opened further down can leave some above it when the list ends.
    if !now.left.is_empty() {
        let all_folded = now.folded.len() == now.left.len();
        let waits = text(&out, "counts");
        let line = if all_folded {
            format!("Still waiting in folded sections: {waits}.")
        } else if !now.folded.is_empty() {
            let folded = now.folded.len();
            format!("Still waiting: {waits}, {folded} of them in folded sections.")
        } else {
            format!("Still waiting above: {waits}.")
        };
        let (go, short, go_hint) = if all_folded {
            (
                "Open what you folded",
                "Open them",
                "Go on with what is in them",
            )
        } else {
            (
                "Start from the top",
                "To the top",
                "Go to the first one that still waits",
            )
        };
        out["phase"] = json!("pause");
        out["pause"] = json!({
            "title": "That\u{2019}s the end of the list",
            "chips": chips,
            "line": line,
            "go": {
                "label": go,
                "short": short,
                "hint": go_hint,
                "command": { "type": "inboxCatchUp", "op": "top" },
            },
            "stop": {
                "label": "Stop here",
                "hint": "Close. They stay in your Inbox.",
                "command": close,
            },
        });
        return out;
    }
    let undo_left = if steps::took_many(&run.steps) {
        Some(super::actions::quiet_undo_ms(context) as u64)
    } else {
        let now = context.now_millis();
        let page = (run.pages.last()).map(|sent| (sent.until_ms - now).max(0));
        (held::left_ms(state, now).into_iter().chain(page).max()).map(|left| left as u64)
    };
    let mut kept_rows = run.kept_rows.clone();
    kept_rows.retain(|kept| {
        let id = text(kept, "id");
        statuses.iter().any(|row| status_id(row) == id)
            || rows.iter().any(|row| text(row, "key") == id)
    });
    for kept in &mut kept_rows {
        // The age as it reads now.
        if let Some(at) = kept["at"].as_i64() {
            kept["age"] = json!(super::inbox_statuses::sent_label(at, context));
        }
    }
    out["phase"] = json!("end");
    out["counts"] = json!("Done");
    out["end"] = json!({
        // The Catch up over what finished says nothing about the other one.
        "title": if run.part == Part::Finished { "That was everything" } else { "All caught up" },
        "chips": chips,
        "kept": kept_rows,
        "note": if run.later.is_empty() && run.kept.is_empty() { "" } else { "What you skipped stays in your Inbox." },
        "back": { "label": "Back to the chat", "command": close },
        // The last answer can still be undone here, so the card waits for that first. One press that took many keeps its Undo as long as it does outside Catch up (CDXC:Inbox 2026-12-26 on `clear_button` in apps/desktop/src/app/native_inbox/parts.rs).
        "closeAfterMs": undo_left.map_or(END_CLOSES_AFTER_MS, |left| END_CLOSES_AFTER_MS.max(left)),
    });
    let finished = statuses.len() - review_count(statuses.iter());
    if run.part == Part::Main && finished > 0 {
        // It offers the other Catch up, so it stays until the reader picks.
        out["end"]["closeAfterMs"] = Value::Null;
        out["end"]["next"] = json!({
            "line": format!("{finished} finished to look at"),
            "label": "Look at them",
            "command": { "type": "inboxCatchUp", "op": "start", "part": "finished" },
        });
        out["end"]["answers"] = answers::numbered(std::iter::once(out["end"]["next"].clone()));
    }
    out
}

/// A Snooze menu's lengths, each noted by the run first (`settle`); `null` for no menu.
fn settling(id: &str, how: &str, mut lengths: Value) -> Value {
    for length in lengths.as_array_mut().into_iter().flatten() {
        if length["command"].is_object() {
            length["command"] = json!({ "type": "inboxCatchUp", "op": "settle", "key": id, "how": how, "command": length["command"] });
        }
    }
    lengths
}

/// The strip of cards along the run's top: what is left, in the order it comes, the current one
/// marked, each jumping there when clicked. What waits above the current one comes last.
fn queue(run: &CatchUpState, now: &Now, statuses: &[Value]) -> Vec<Value> {
    let at = (now.current)
        .and_then(|current| now.left.iter().position(|id| *id == current))
        .unwrap_or(0);
    let (above, below) = now.left.split_at(at);
    below
        .iter()
        .chain(above)
        .take(QUEUE_SHOWN)
        .map(|id| {
            let id = *id;
            let mut item = if let Some((_, thread)) =
                now.statuses_left.iter().find(|(status, _)| status == id)
            {
                let row = statuses
                    .iter()
                    .find(|row| status_id(row) == id)
                    .or_else(|| started_row(run, id))
                    .unwrap_or(&Value::Null);
                json!({
                    "kind": "status",
                    "label": "Status",
                    "title": row["title"],
                    "thread": thread,
                    "page": note_status_id(id).is_none(),
                })
            } else {
                let row = (now.asks_left.iter().copied())
                    .find(|row| text(row, "key") == id)
                    .unwrap_or(&Value::Null);
                json!({
                    "kind": if row["needs"] == true { "ask" } else { "ping" },
                    "label": "Ping",
                    "title": row["title"],
                    "thread": row["thread"],
                    "page": row["open"]["page"]["url"].is_string(),
                })
            };
            item["id"] = json!(id);
            item["command"] = json!({ "type": "inboxCatchUp", "op": "jump", "id": id });
            item["current"] = json!(now.current == Some(id));
            item
        })
        .collect()
}

/// The list beside the card (Q1008 B): everything the run started with, in that order, each
/// `current`, `left` (a jump), `read`, `answered`, `later`, `snoozed` or `dismissed`.
fn list(run: &CatchUpState, now: &Now, statuses: &[Value], past: &Past) -> Vec<Value> {
    let looked = looking::on(run, now);
    run.rows
        .iter()
        .map(|(id, row)| {
            let kind = if is_suggestion(row) {
                "suggestion"
            } else if row["kind"] == "status" {
                "status"
            } else if row["needs"] == true {
                "ask"
            } else {
                "ping"
            };
            let state = if now.current == Some(id.as_str()) && looked.is_none() {
                "current"
            } else if kind == "status" {
                if now.statuses_left.iter().any(|(left, _)| left == id) {
                    "left"
                } else if run.later.contains(id) {
                    "later"
                } else {
                    run.settled_as(id).unwrap_or("read")
                }
            } else if run.kept.contains(id) {
                "later"
            } else if now
                .asks_left
                .iter()
                .any(|row| text(row, "key") == id.as_str())
            {
                "left"
            } else if let Some(how) = run.settled_as(id) {
                how
            } else {
                "answered"
            };
            let mut item = json!({
                "id": id,
                "kind": kind,
                "review": kind == "status" && is_review(run, statuses, id),
                "rowKey": row["key"],
                "title": row["title"],
                "thread": row["thread"],
                "page": if kind == "status" { note_status_id(id).is_none() } else { row["open"]["page"]["url"].is_string() },
                "state": state,
                // It came in while Catch up was open and was not on screen yet.
                "fresh": state == "left" && run.fresh.contains(id),
                "command": if state == "left" {
                    json!({ "type": "inboxCatchUp", "op": "jump", "id": id })
                } else {
                    Value::Null
                },
            });
            if !matches!(state, "current" | "left") {
                looking::offer(&mut item, run, id, state, past);
                item["looked"] = json!(looked == Some(id.as_str()));
            }
            item
        })
        .collect()
}

/// CDXC:Coordinators 2026-12-21 DECISION:
/// User (W768): "Pings first, then Finished ... the same sort inside each section". Keep the
/// dock's order for both the first card and the list. This replaces the 2026-12-10 grouping
/// by thread, which could pull a later item above an earlier one. Done stays folded as before.
fn list_view(run: &CatchUpState, now: &Now, list: &[Value]) -> Value {
    let mut pings = Vec::new();
    let mut review = Vec::new();
    let mut finished = Vec::new();
    let mut suggestions = Vec::new();
    let mut done = Vec::new();
    for item in list {
        if !matches!(text(item, "state"), "current" | "left") {
            done.push(item);
        } else if item["review"] == true {
            review.push(item);
        } else if item["kind"] == "status" {
            finished.push(item);
        } else if item["kind"] == "suggestion" {
            suggestions.push(item);
        } else {
            pings.push(item);
        }
    }
    let sections = [
        (("pings", super::work_panel::ASKS_GROUP_NAME), pings),
        (super::inbox_review::REVIEW, review),
        (super::inbox_statuses::FINISHED, finished),
        (("suggestions", "Suggestions"), suggestions),
    ];
    json!({
        "sections": sections.into_iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|((id, label), items)| {
                let read_all = if matches!(id, "pings" | "suggestions") { Value::Null } else { read_all(now, id, &items) };
                json!({
                    "id": id,
                    "label": label,
                    "items": items,
                    "readAll": read_all,
                    "folded": run.folded.contains(id),
                    "fold": { "type": "inboxCatchUp", "op": "fold", "section": id },
                })
            })
            .collect::<Vec<_>>(),
        "done": if done.is_empty() {
            Value::Null
        } else {
            json!({
                "label": "Done",
                "count": done.len(),
                "shown": run.show_read,
                "toggle": if run.show_read { "Hide" } else { "Show" },
                "command": { "type": "inboxCatchUp", "op": "showRead" },
                "items": if run.show_read { json!(done) } else { json!([]) },
            })
        },
    })
}

/// Mark all seen on the list's Review header and Clear all on its Finished one, `null` when the bar's own Read already says the
/// same (one item left, and it is the one shown).
fn read_all(now: &Now, section: &str, items: &[&Value]) -> Value {
    if now.statuses_left.is_empty() || (items.len() == 1 && items[0]["state"] == "current") {
        return Value::Null;
    }
    let (label, hint) = if section == super::inbox_review::REVIEW.0 {
        (
            super::inbox_review::MARK_ALL_SEEN,
            super::inbox_hints::REVIEW_SEEN,
        )
    } else {
        ("Clear all", super::inbox_hints::FINISHED_CLEAR)
    };
    json!({
        "label": label,
        "hint": hint,
        "command": { "type": "inboxCatchUp", "op": "readAll", "section": section },
    })
}

fn chips(counts: &[(usize, &str)]) -> Value {
    json!(counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| json!({ "count": count, "label": label }))
        .collect::<Vec<_>>())
}

/// The Inbox's own rows and its Finished ones, as the dock lists them now.
fn inbox(state: &ChatState, context: &ChatContext) -> (Vec<Value>, Vec<Value>) {
    rows_of(&super::work_cards::dock(state, context))
}

/// The asks, suggestions among them, and the statuses of `dock`.
fn rows_of(dock: &Value) -> (Vec<Value>, Vec<Value>) {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let (mut rows, statuses) = (list(&dock["rows"]), list(&dock["statuses"]["rows"]));
    // A run walks only the rows it started with, so one that leaves suggestions out never sees them.
    rows.extend(suggestion_asks(&statuses));
    (rows, statuses)
}

/// The item on the card: its run id, its row and whether it is a finished one.
fn current(state: &ChatState, context: &ChatContext) -> Option<(String, Value, bool)> {
    let run = &state.extras.panels.inbox_catch_up;
    let (rows, statuses) = inbox(state, context);
    let now = now(run, &rows, &statuses, &retired_ids(state));
    if let Some((id, _)) = now.status() {
        let row = statuses
            .iter()
            .find(|row| status_id(row) == id.as_str())
            .or_else(|| started_row(run, id))?;
        return Some((id.clone(), row.clone(), true));
    }
    let row = now.ask()?;
    Some((text(row, "key").to_string(), row.clone(), false))
}

/// The row of `id` as it reads now, else as the run started with it.
fn row_of(state: &ChatState, context: &ChatContext, id: &str) -> Option<Value> {
    let (rows, statuses) = inbox(state, context);
    rows.into_iter()
        .find(|row| text(row, "key") == id)
        .or_else(|| statuses.into_iter().find(|row| status_id(row) == id))
        .or_else(|| started_row(&state.extras.panels.inbox_catch_up, id).cloned())
}

/// The title of the Inbox row `id`.
pub(super) fn title_of(state: &ChatState, context: &ChatContext, id: &str) -> Option<String> {
    row_of(state, context, id).map(|row| text(&row, "title").to_string())
}

/// Whether the Inbox still lists `id`.
pub(super) fn is_listed(state: &ChatState, context: &ChatContext, id: &str) -> bool {
    let (rows, statuses) = inbox(state, context);
    rows.iter().any(|row| text(row, "key") == id) || statuses.iter().any(|row| status_id(row) == id)
}

/// An answer pressed or written while Catch up shows its item, from whichever control sent it (the
/// numbered answers, a Choices menu, the Reply box, a form inside the card), or on a row of the
/// Inbox: held behind its Undo instead of going out. `None` for every other command, which runs as
/// usual.
pub fn intercept(
    state: &mut ChatState,
    action: &crate::action::UserAction,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    if state.extras.panels.inbox_catch_up.sending {
        return None;
    }
    in_run(state, action, context)
        // Tapped in the chat itself, with Tapping an answer set to the chat box.
        .or_else(|| crate::questions::box_answers::take(state, action, context))
        .or_else(|| super::inbox_undo::hold(state, context, action))
}

fn in_run(
    state: &mut ChatState,
    action: &crate::action::UserAction,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    if !state.extras.panels.inbox_catch_up.open {
        return None;
    }
    if !answers::may_answer(&action.kind) {
        // A secret is saved or declined for good: its request leaves because of that.
        if action.kind == crate::action::ActionKind::AnswerSecretRequest {
            state.extras.panels.inbox_catch_up.acted = true;
        }
        return None;
    }
    let (id, row, status) = current(state, context)?;
    if !answers::answers_row(state, context, action, &row) {
        return None;
    }
    // The second click of a double click, or one meant for the card before this one, never answers
    // the card that just came in under the pointer.
    if !status {
        let card = answers::approval_id(&row);
        let now_ms = context.now_millis();
        match &state.extras.panels.inbox_catch_up.shown {
            Some((shown, at)) if *shown == card => {
                if now_ms - at < held::SHOWN_GUARD_MS {
                    return Some(Vec::new());
                }
            }
            // An approval no renderer has shown yet takes no answer at all.
            _ if answers::is_approval(&action.kind) => {
                state.extras.panels.inbox_catch_up.shown = Some((card, now_ms));
                return Some(Vec::new());
            }
            _ => {}
        }
    }
    if answers::goes_at_once(&action.kind) {
        // Its question leaves because of that, not because it was answered somewhere else.
        state.extras.panels.inbox_catch_up.acted = true;
        return None;
    }
    // Words on a finished page answer it: it is read once they went out.
    let read_after = (status && note_status_id(&id).is_none()).then(|| id.clone());
    let answer = held::Answer {
        item: &id,
        title: text(&row, "title"),
        how: "answered",
        action,
        read_after,
        from: if state.extras.panels.inbox_catch_up.solo {
            Place::Notice
        } else {
            Place::Run
        },
    };
    held::hold(state, context, answer)
}

/// Marks finished items read, a page through its Seen and a to-do style status through its own.
fn read_statuses(state: &mut ChatState, ids: Vec<String>) -> Vec<Effect> {
    let mut effects = Vec::new();
    for id in ids {
        let name = if let Some(note) = note_status_id(&id).map(str::to_string) {
            let request_id = state.core.allocate_request_id();
            effects.extend(super::inbox_statuses::mark_note_seen(
                state, &note, true, request_id,
            ));
            String::new()
        } else {
            let (sent, cleared) = crate::questions::later::mark_seen(state, &[id.as_str()]);
            effects.extend(sent);
            cleared
                .into_iter()
                .find(|(cleared, _)| cleared.eq_ignore_ascii_case(&id))
                .map(|(_, name)| name)
                .unwrap_or_default()
        };
        state.extras.panels.inbox_catch_up.read.push((id, name));
    }
    effects
}

/// Merges items of Review, all in one message to the agent (`inbox_review`). Returns the
/// approval's id with the calls.
fn approve_statuses(
    state: &mut ChatState,
    context: &ChatContext,
    ids: &[String],
) -> (Vec<Effect>, String) {
    let mut effects = Vec::new();
    let mut approved = Vec::new();
    for id in ids {
        if let Some(note) = note_status_id(id).map(str::to_string) {
            let request_id = state.core.allocate_request_id();
            effects.extend(super::inbox_statuses::mark_note_approved(
                state, &note, request_id,
            ));
            approved.push(note);
        } else {
            effects.extend(crate::questions::later::mark_approved(state, &[id.as_str()]).0);
            approved.push(id.clone());
        }
        let run = &mut state.extras.panels.inbox_catch_up;
        run.read.push((id.clone(), String::new()));
    }
    if approved.is_empty() {
        return (effects, String::new());
    }
    let request_id = state.core.allocate_request_id();
    let (sent, approval) = super::inbox_review::approve(state, context, &approved, request_id);
    effects.push(sent);
    (effects, approval)
}

/// Whether a Seen, Merge or Later was pressed on another card than the one the run is at now. A
/// second quick press would otherwise approve the next item unread. One that names no card
/// (a renderer of before 2026-12-26) is for the card on screen.
fn names_another(state: &ChatState, context: &ChatContext, key: &str) -> bool {
    let (rows, statuses) = inbox(state, context);
    let run = &state.extras.panels.inbox_catch_up;
    !key.is_empty() && now(run, &rows, &statuses, &retired_ids(state)).current != Some(key)
}

/// `inboxCatchUp {op}`: `start`, `read {key}` (Merge on an item of Review that waits for it), `readAll {section}` (every
/// item of that section left), `later {key}`, `undo`,
/// `top` (Start from the top), `askLater {key}`, `opened {key}` (a renderer opened that ask), `settle
/// {key, how, command}` (Snooze or Dismiss), `pass {key, how}` (Next on an item that left the Inbox
/// while it was open here), `hearsPages` (this renderer tells when a page is sent) and `sent` (the
/// page on the card was), `open {key}` (one notice of the Inbox on its own, `solo.rs`), `showRead` (fold or open the list's Done section), `fold {section}` (the same for one of its other sections), `jump {id}` (an item in the list: a
/// status's page id or an ask's key is shown, and the run goes on below it) and `close`.
pub fn handle(
    state: &mut ChatState,
    context: &ChatContext,
    params: &serde_json::Map<String, Value>,
) -> Vec<Effect> {
    let field = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let op = field("op");
    if op == "open" {
        return solo::open(state, context, &field("key"));
    }
    // The toast's Undo, also once Catch up is closed.
    if op == "undoHeld" {
        let id = params.get("id").and_then(Value::as_u64).unwrap_or_default();
        return held::undo_press(state, context, id);
    }
    if op == "undoPage" {
        let reopen = !state.extras.panels.inbox_catch_up.open;
        return pages::undo(state, context, &field("page"), reopen);
    }
    if op == "start" {
        let (rows, statuses) = inbox(state, context);
        let part = match field("part").as_str() {
            "main" => Part::Main,
            "finished" => Part::Finished,
            _ => Part::Everything,
        };
        let status_rows: Vec<Value> = caught_up_statuses(&statuses)
            .into_iter()
            .filter(|row| part.takes_status(row))
            .collect();
        let statuses: Vec<(String, String)> = status_rows
            .iter()
            .map(|row| (status_id(row).to_string(), text(row, "thread").to_string()))
            .collect();
        let mut walked: Vec<&Value> = ask_rows(&rows)
            .into_iter()
            .filter(|row| part.takes_ask(row))
            .collect();
        if part == Part::Main {
            // Stable: after them the Inbox's own order stays.
            walked.sort_by_key(|row| !items::is_urgent(state, row));
        }
        // The hotkey starts it whatever the Inbox holds; there is nothing to show for an empty one.
        if walked.is_empty() && statuses.is_empty() {
            return vec![Effect::Toast {
                level: "info".to_string(),
                message: "You're all caught up".to_string(),
            }];
        }
        let asks: Vec<String> = walked
            .iter()
            .map(|row| text(row, "key").to_string())
            .collect();
        // Both slices are already sorted by the Inbox (including approvals and requested pages).
        let started = walked
            .into_iter()
            .map(|row| (text(row, "key").to_string(), row.clone()))
            .chain(
                status_rows
                    .into_iter()
                    .map(|row| (status_id(&row).to_string(), row)),
            )
            .collect();
        let run = &mut state.extras.panels.inbox_catch_up;
        *run = CatchUpState {
            open: true,
            part,
            statuses,
            asks,
            rows: started,
            hears_pages: run.hears_pages,
            ..run.closed()
        };
        state.core.request_publish();
        return Vec::new();
    }
    if !state.extras.panels.inbox_catch_up.open {
        return Vec::new();
    }
    if matches!(op.as_str(), "read" | "later") && names_another(state, context, &field("key")) {
        state.core.request_publish();
        return Vec::new();
    }
    let mut effects = Vec::new();
    // Every step goes on from the run's own card.
    if !matches!(
        op.as_str(),
        "look" | "restore" | "showRead" | "fold" | "hearsPages" | "sent" | "opened"
    ) {
        state.extras.panels.inbox_catch_up.looking = None;
    }
    match op.as_str() {
        "look" => looking::look(state, field("id")),
        "back" => {}
        "restore" => effects.extend(looking::restore(state, context, &field("id"))),
        "close" => {
            let run = &mut state.extras.panels.inbox_catch_up;
            *run = run.closed();
        }
        "top" => {
            let (rows, statuses) = inbox(state, context);
            let retired = retired_ids(state);
            let run = &mut state.extras.panels.inbox_catch_up;
            let now = now(run, &rows, &statuses, &retired);
            if now.folded.len() == now.left.len() {
                run.folded.clear();
            }
            run.at = None;
            run.back = false;
        }
        // A section's chevron.
        "fold" => {
            let run = &mut state.extras.panels.inbox_catch_up;
            let section = field("section");
            if !run.folded.remove(&section) {
                run.folded.insert(section);
            }
        }
        "showRead" => {
            let run = &mut state.extras.panels.inbox_catch_up;
            run.show_read = !run.show_read;
        }
        "read" | "later" | "readAll" => {
            let (rows, statuses) = inbox(state, context);
            let run = &state.extras.panels.inbox_catch_up;
            let now = now(run, &rows, &statuses, &retired_ids(state));
            let on = now.current.map(str::to_string);
            // One that was seen or approved somewhere else is only on screen until Next.
            let past = on
                .clone()
                .filter(|id| now.gone && !retired_ids(state).contains(&id.to_ascii_lowercase()));
            let left: Vec<String> = (now.statuses_left.iter().map(|(id, _)| id.clone()))
                .filter(|id| past.as_ref() != Some(id))
                .collect();
            // Read and Later are for the status on the card.
            let one = (now.status().map(|(id, _)| id.clone()))
                .filter(|id| past.as_ref() != Some(id))
                .or_else(|| left.first().filter(|_| op == "readAll").cloned());
            let Some(id) = one else {
                return effects;
            };
            let title = statuses
                .iter()
                .find(|row| status_id(row) == id.as_str())
                .or_else(|| started_row(run, &id))
                .map(|row| text(row, "title").to_string())
                .unwrap_or_default();
            if op == "later" {
                let kept = statuses
                    .iter()
                    .find(|row| status_id(row) == id.as_str())
                    .map(|row| {
                        json!({ "id": id, "kind": "status", "title": row["title"], "at": row["at"] })
                    });
                let run = &mut state.extras.panels.inbox_catch_up;
                run.later.push(id.clone());
                run.kept_rows.extend(kept);
                let step = Step::new(Took::Later, vec![id], "Skipped", &title);
                steps::note(state, context, step.from(on.clone()));
            } else {
                // A section's own button clears that section only.
                let review = match field("section").as_str() {
                    "" => is_review(run, &statuses, &id),
                    section => section == super::inbox_review::REVIEW.0,
                };
                // Only its own Merge is a yes, never a press on the whole section.
                let approve = op == "read" && merges(run, &statuses, &id);
                let ids: Vec<String> = if op == "readAll" {
                    left.into_iter()
                        .filter(|id| is_review(run, &statuses, id) == review)
                        .filter(|id| !merges(run, &statuses, id))
                        .collect()
                } else {
                    vec![id]
                };
                if ids.is_empty() {
                    return effects;
                }
                let what = match (approve, ids.len()) {
                    (true, count) => super::actions::approved_label(count),
                    (false, 1) => "Read".to_string(),
                    (false, count) => format!("Marked {count} seen"),
                };
                let named = if ids.len() == 1 { title.as_str() } else { "" };
                let mut step = Step::new(Took::Read, ids.clone(), &what, named).from(on.clone());
                if approve {
                    let (sent, approval) = approve_statuses(state, context, &ids);
                    effects.extend(sent);
                    step.approval = approval;
                } else {
                    effects.extend(read_statuses(state, ids));
                }
                steps::note(state, context, step);
            }
            if let Some(on) = on {
                state.extras.panels.inbox_catch_up.stand_at(&on);
            }
        }
        "undo" => {
            let standing = steps::standing(state).len();
            state.extras.panels.inbox_catch_up.steps.truncate(standing);
            let run = &state.extras.panels.inbox_catch_up;
            let out = run.steps.last().filter(|step| step.is_out());
            if out.is_some_and(|step| {
                (step.ids.iter()).any(|id| items::restores(state, context, id).is_none())
            }) {
                return Vec::new();
            }
            let Some(step) = steps::take(state, context) else {
                return Vec::new();
            };
            if let Some(from) = &step.from {
                let run = &mut state.extras.panels.inbox_catch_up;
                run.stand_at(from);
                for id in &step.fresh {
                    if id != from && !run.fresh.contains(id) {
                        run.fresh.push(id.clone());
                    }
                }
                run.back = step.back;
            }
            match step.took {
                Took::Held if step.is_out() => {
                    for id in &step.ids {
                        effects.extend(looking::restore(state, context, id));
                    }
                }
                Took::Held => {
                    for id in &step.ids {
                        effects.extend(held::undo_item(state, context, id));
                    }
                }
                Took::Page => {
                    for id in &step.ids {
                        effects.extend(pages::undo_item(state, context, id));
                    }
                }
                Took::TakenBack => {
                    for id in &step.ids {
                        let put_back = json!({ "type": "putAnswerBack", "id": id });
                        if let Ok(action) = serde_json::from_value(put_back) {
                            effects.extend(held::run_now(state, &action, context));
                        }
                    }
                }
                Took::Read => {
                    let request_id = state.core.allocate_request_id();
                    effects.extend(super::inbox_review::undo_approve(
                        state,
                        &step.approval,
                        request_id,
                    ));
                    for id in step.ids {
                        let run = &mut state.extras.panels.inbox_catch_up;
                        let name = run
                            .read
                            .iter()
                            .position(|(read, _)| *read == id)
                            .map(|at| run.read.remove(at).1);
                        if let Some(note) = note_status_id(&id).map(str::to_string) {
                            let request_id = state.core.allocate_request_id();
                            effects.extend(super::inbox_statuses::mark_note_seen(
                                state, &note, false, request_id,
                            ));
                        } else {
                            effects.extend(crate::questions::later::restore(
                                state,
                                &id,
                                name.as_deref(),
                            ));
                        }
                    }
                }
                Took::Later | Took::AskLater => {
                    let run = &mut state.extras.panels.inbox_catch_up;
                    let ids: Vec<String> = step.ids.clone();
                    for id in ids {
                        looking::take_out_of_later(run, &id);
                    }
                }
            }
        }
        "askLater" => {
            let key = field("key");
            if key.is_empty() {
                return effects;
            }
            let row = row_of(state, context, &key).unwrap_or(Value::Null);
            let run = &mut state.extras.panels.inbox_catch_up;
            if !run.kept.contains(&key) {
                run.kept.push(key.clone());
                run.kept_rows.push(json!({ "id": key, "kind": "ask", "askKind": row["kind"], "title": row["title"], "at": row["at"], "age": row["age"] }));
                run.stand_at(&key);
                let title = text(&row, "title");
                let step = Step::new(Took::AskLater, vec![key.clone()], "Skipped", title);
                steps::note(state, context, step.from(Some(key)));
            }
        }
        "jump" => {
            let id = field("id");
            let run = &mut state.extras.panels.inbox_catch_up;
            if !run.rows.iter().any(|(known, _)| *known == id) {
                return Vec::new();
            }
            looking::take_out_of_later(run, &id);
            run.at = Some(id);
            run.back = false;
        }
        // Snooze or Dismiss from the card's bar: noted so the list says so (not "answered"),
        // then the row's own command runs as it would from the Inbox, once its Undo ran out.
        "settle" => {
            let key = field("key");
            let how = field("how");
            let Some(command) = params.get("command").cloned().and_then(|command| {
                serde_json::from_value::<crate::action::UserAction>(command).ok()
            }) else {
                return Vec::new();
            };
            // A Custom… end that has passed snoozes nothing, so the run stays on this ask.
            if let Some(Err(message)) = (how == "snoozed")
                .then(|| SnoozeFor::from_params(&command.params))
                .flatten()
                .map(|length| length.ends_at(context.now_millis()))
            {
                return vec![super::actions::snooze_refused(message)];
            }
            if key.is_empty() {
                return Vec::new();
            }
            let title = row_of(state, context, &key)
                .map(|row| text(&row, "title").to_string())
                .unwrap_or_default();
            let solo = state.extras.panels.inbox_catch_up.solo;
            let answer = held::Answer {
                item: &key,
                title: &title,
                how: &how,
                action: &command,
                read_after: None,
                from: if solo { Place::Notice } else { Place::Run },
            };
            if let Some(held) = held::hold(state, context, answer) {
                return held;
            }
            if solo {
                return held::run_now(state, &command, context);
            }
            let run = &mut state.extras.panels.inbox_catch_up;
            run.stand_at(&key);
            if run.settled_as(&key).is_none() {
                run.settled.push((key, how));
            }
            effects.extend(crate::dispatch::actions::dispatch(state, &command, context));
        }
        // Next on an item that left the Inbox while it was open here (#1549, W1083): the run goes
        // on, and the list counts it with what was dismissed, or what was answered or seen.
        "pass" => {
            let key = field("key");
            let how = match field("how") {
                how if how.is_empty() => "dismissed".to_string(),
                how => how,
            };
            let run = &mut state.extras.panels.inbox_catch_up;
            if !key.is_empty() && run.settled_as(&key).is_none() {
                run.stand_at(&key);
                run.settled.push((key, how));
            }
        }
        "hearsPages" => state.extras.panels.inbox_catch_up.hears_pages = true,
        "sent" => state.extras.panels.inbox_catch_up.acted = true,
        "opened" => {
            let key = field("key");
            let shown = row_of(state, context, &key).map(|row| answers::approval_id(&row));
            let run = &mut state.extras.panels.inbox_catch_up;
            if let Some(shown) = shown {
                if run.shown.as_ref().is_none_or(|(known, _)| *known != shown) {
                    run.shown = Some((shown, context.now_millis()));
                }
            }
            if !key.is_empty() && !run.opened_asks.contains(&key) {
                run.opened_asks.push(key);
            }
        }
        _ => return Vec::new(),
    }
    state.core.request_publish();
    effects
}
