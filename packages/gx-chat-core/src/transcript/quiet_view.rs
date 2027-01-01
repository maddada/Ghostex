//! Quiet View: a chat that reads as the conversation. Everything between two things the user reads
//! (reports from threads, messages sent to them, tool calls, the line that says which work items a
//! turn changed, turns that ended without a reply) becomes ONE quiet line, however many turns it
//! took, which says what it holds in counts ("3 reports · 1 message sent · 3 tool calls · 1 item
//! updated") and opens on a click onto all of it, in order, as the full view draws it.
//!
//! The line folds the rows the full view already has: the transcript list is not rebuilt, so the
//! "Worked for" rows, Agent work Reduced's lines, Find, the minimap and every row index stay as
//! they are. The document's `quietView.stretches` names, by row index, the rows each line holds
//! (`start..end`) and, for the row that ends one, the parts of it that stay in view (`tail`); the
//! renderers draw the line in the first row's place, nothing for the rows under a closed line, and
//! the stretch's rows on a thin rail under an opened one.
//!
//! CDXC:SessionChat 2026-11-29 DECISION:
//! The user picked on the coordinator quiet page: option B, "one line between two replies": everything that happens between two things the user reads becomes one quiet line, however many turns it took, saying what it holds in counts, and opening on a click to show all of it in order as the full view would. A running turn (option A) is one line that counts up while the agent works ("Working · 3 reports · 1 message sent · 3 tool calls so far"); its cards do not pile up live, and when the turn ends it becomes part of the quiet line. Never hidden (option A, exactly this list): the user's own messages, the agent's replies, Ghostex pages and forms, questions and asks, the user's answers, approval cards waiting on him, errors, "Not sent" cards and the Plan card. Later the same night the user changed that for his answers: an answers card (to a page, a form, or a question or ask) is drawn shut as one small line of its own and opens on a click (`QuietAnswers`, where his words are); his typed messages stay fully shown. The line that says which work items a turn changed folds into the quiet line. Where it applies, his words: "can be applied on all chats from the view menu but it's applied for coordinators by default unless user toggles this off. for other threads they can apply this as Quiet View. Also let's add a toggle in settings to expand the last turn in quiet view. also we need a toggle to let people apply this view by default for regular threads if they want." So a chat's View menu has Quiet View for any chat, and the chat remembers its own choice over the defaults; coordinator chats start in it (`chatQuietViewCoordinators`, on), other chats when `chatQuietViewChats` is on (off), and `chatQuietViewExpandLast` (off) shows the newest stretch (after the last reply, or the running turn) open until a newer reply folds it. Of the pill: "no need for this pill except when the default is something different", so the chat box's row shows a "Quiet view" or "Full view" chip only while the chat's view differs from its default, and a click on it goes back to the default. On 2026-11-29 the user added the Plan card to that list (Q141, "Yes, the Plan card never folds"): a plan Claude proposed stays in view, and a finished turn keeps its Plan card after its line (`reads`, `QuietTurnTail::plans`, `plan_card.rs`).
//!
//! CDXC:SessionChat 2026-11-11 WHY:
//! How it sits with the other looks. Summary view draws the same lines (2026-12-28, `reply_folds.rs`): it is this list with the older replies shut as well. Agent work Default and Reduced draw inside an opened line exactly as they draw without it. Agent work Quiet draws as Reduced while Quiet View is on (`TranscriptViewState::effective_chat_look`): its reply button and its hidden running work would hold the same work a second time, and hiding the running rows would leave the counting line nothing to count. Nothing on the never-hidden list is decided by those looks here: a row is judged on what it holds, so two looks at once never fold one of them away.
//!
//! CDXC:SessionChat 2026-11-11 WHY:
//! Only a chat with Quiet View settings gets the new shape: the desktop and the web build send their own, and the phone takes the computer's from each chat read (`apply_from_read`; gxserver's `quietView`). A computer that sends none (older than this) leaves the settings unset, so the core keeps Quiet View off and publishes no `quietView`, and the phone keeps its full view there.
//!
//! CDXC:SessionChat 2026-11-11 SEE-ALSO:
//! apps/desktop/src/app/native_chat/quiet_view.rs (desktop and web draw the lines), apps/desktop/src/app/gx_chat/boot.rs (the settings), packages/settings-catalog/src/general/chat.rs (the rows), server/src/session_chat_history.rs (`deferredWork.toolCallCount`, the counts of a turn still on the server), `extras/transcript_search.rs` (Find skips a closed line's rows). apps/mobile/app/src/chat/native/transcript/quietView.tsx (the phone draws the lines), apps/mobile/app/src/chat/native/composer/menus.ts (its View menu row), server/src/session_chat_read.rs (the settings ride every read).

//! CDXC:SessionChat 2026-11-13 DECISION:
//! The user answered the chat view modes page: Q2771 "default on", Quiet View stays its own setting but starts on for every chat (`chatQuietViewChats` on, for new users and anyone who never saved it; Normal, the full view, stays for those who turn it off); Q2776 "on", Expand the last turn in Quiet View starts on (`chatQuietViewExpandLast`). And of an opened line: "if we expand then don't say the numbers for reports, tool calls etc on the expanded header of the quiet view row, since it's visible anyway so it's redundant." So an open line's header says `openText` ("Working", "Worked for 2m 5s", "Previous turn", "Reports"), and a shut line keeps its counts in `text`; the desktop, the web build and the phone draw the same.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::TranscriptItem;
use crate::state::{ChatContext, ChatState};
use crate::transcript::chat_look::{asks_in_words, waits_on_approval};

/// What the host says about the quiet lines; a chat that has it folds the work between replies.
///
/// CDXC:SessionChat 2026-12-30 DECISION:
/// User, of the View menu with Always use this view in it: "maybe we should remove queite view?", then on the page: Q3785 "Remove the switch", Q3802 "Keep it" of Expand the last turn, Q3803 "Remove it" of Calm. So every chat folds the work between two replies: the View menu's Quiet View, the chip, Coordinators and Other chats open in Quiet View and Calm Quiet View are gone, and whoever turned one of them on or off gets the lines as everyone has them. Supersedes, below and at the top of this file, that a chat or a setting can turn the lines off (2026-11-29 and Q2771, 2026-11-13) and Calm (Q3280, 2026-11-15).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietViewSettings {
    /// The running turn's newest stretch shows open (`chatQuietViewExpandLast`, off since
    /// 2026-12-28, [`running_words`]), until the agent stops ([`last_stays_open`]).
    #[serde(default)]
    pub expand_last: bool,
    /// The host draws a thread's rows as bubbles that stay in view while a line goes on past them
    /// ([`QuietStretch::kept`]). An app that doesn't know them gets a line before each one.
    #[serde(default)]
    pub bubbles: bool,
}

/// The document's `quietView`: absent where the host sends no settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietViewDocument {
    /// The lines, oldest first.
    /// Shared with the lines a core keeps between documents (`document_kept`), so a document that
    /// changed no line copies none.
    #[serde(default, skip_serializing_if = "shared_is_empty")]
    pub stretches: std::sync::Arc<Vec<QuietStretch>>,
    /// The cards of the user's answers, each drawn shut as its own small line.
    #[serde(default, skip_serializing_if = "shared_is_empty")]
    pub answers: std::sync::Arc<Vec<QuietAnswers>>,
    /// Where each day starts, in a coordinator's chat ([`day_headings`]).
    #[serde(default, skip_serializing_if = "shared_is_empty")]
    pub days: std::sync::Arc<Vec<QuietDay>>,
}

/// A day's heading, drawn above what `row` draws first (its line, when a line starts there).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietDay {
    pub row: usize,
    pub text: String,
}

fn shared_is_empty<T>(list: &std::sync::Arc<Vec<T>>) -> bool {
    list.is_empty()
}

/// One answers card under Quiet View: a page's or a form's answers row (`id` is the row's), or a
/// finished turn's answered questions (`id` is `<turn id>#questions`), drawn shut as one line of
/// its own, "You answered “Sidebar picks”" and a short count, that opens onto the card.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User, of the full "You answered …" card listing every answer to a page under a quiet line: "let's hide this in quiet mode also fam (under a small section by itself basically, can expand it to see this)". In Quiet View an answers card (to a Ghostex page, a form, or a question or ask) is drawn shut as one small line of its own, never merged into the line of machinery since it is something he said: the answered mark, "You answered “<title>”" and a short count ("7 answers", "7 skipped" when all were skipped, or the one answer when there is only one and it is short); a click opens the card in place and another shuts it. His typed messages stay fully shown. Supersedes, for answers cards only, the 2026-11-11 pick that his answers are never hidden. The full view is unchanged.
///
/// CDXC:SessionChat 2026-12-21 DECISION:
/// User, picking Q2219 B "Checklist" for the receipts: "let's please make it collapsed by default when i answer and not expanded. i don't like when it's expanded and i answered a bunch of questions then it's too large in the transcript". The newest answers line no longer opens with Expand the last turn; only Expand all opens it. The line carries the page's open button (`page`) like the full view's card. Supersedes the 2026-11-11 "With Expand the last turn on, the newest one shows open".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietAnswers {
    pub id: String,
    /// The line's disclosure key, `quiet-answers:<id>`.
    pub key: String,
    /// "You answered “Sidebar picks”".
    pub text: String,
    /// "7 answers", "7 skipped", "4 answers · 1 skipped · 1 note" or the one short answer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub count: String,
    /// Starts open (Expand all only).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// The answered page to open again (`{url, title, file?}`, the card's `page`), for one page.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub page: Value,
    /// True when submitted by an outside person via a shared Live page link.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
}

/// The longest single answer the shut line says in full.
const SHORT_ANSWER: usize = 40;

fn clip(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most {
        text
    } else {
        let cut: String = text.chars().take(most.saturating_sub(1)).collect();
        format!("{}\u{2026}", cut.trim_end())
    }
}

/// A finished turn's short count after the title: the one short answer, "N skipped" when every
/// one was, else "N answers".
fn answers_count(values: &[String], total: usize) -> String {
    if let Some(only) = values
        .first()
        .filter(|only| total == 1 && !only.is_empty() && only.chars().count() <= SHORT_ANSWER)
    {
        return only.clone();
    }
    if total > 0
        && values.len() == total
        && values
            .iter()
            .all(|value| value == "Skipped" || value == "Not answered")
    {
        return format!("{total} skipped");
    }
    plural(total, "answer", "answers")
}

/// A page's or a form's count, from its card's rows (gx-chat-core `transcript/page_answers.rs`):
/// the one short answer, else what it holds, "4 answers · 1 skipped", "9 skipped · 1 note".
///
/// CDXC:SessionChat 2026-11-17 DECISION:
/// A form of 9 skipped questions and a note read "10 answers": the reader's own notes box
/// ("Anything else?", the row marked `extra`) is not a question, and a skipped question is no
/// answer. The count names answers, skipped questions and notes, leaving out what is none
/// (`more`, the rows past the card's limit, count as answers).
fn page_answers_count(rows: &[&Value], more: usize) -> String {
    let is_skipped = |row: &&&Value| {
        row["skipped"] == true || matches!(row["value"].as_str(), Some("Skipped" | "Not answered"))
    };
    let questions: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| row["extra"] != true)
        .collect();
    let notes = rows.len() - questions.len();
    let skipped = questions.iter().filter(is_skipped).count();
    let answered = questions.len() - skipped + more;
    let mut parts = Vec::new();
    if answered > 0 {
        let only = (questions.len() + more == 1)
            .then(|| questions.first())
            .flatten()
            .and_then(|row| row["value"].as_str())
            .filter(|only| !only.is_empty() && only.chars().count() <= SHORT_ANSWER);
        parts.push(only.map_or_else(|| plural(answered, "answer", "answers"), str::to_string));
    }
    if skipped > 0 {
        parts.push(format!("{skipped} skipped"));
    }
    if notes > 0 {
        parts.push(plural(notes, "note", "notes"));
    }
    parts.join(" \u{b7} ")
}

/// A page's or a form's answers row, unless the user wrote words of his own with it.
fn page_answers(row: &Value) -> Option<QuietAnswers> {
    if row["role"] != "user" {
        return None;
    }
    let cards: Vec<&Value> = crate::transcript::page_answers::row_page_answers(row).collect();
    let first = *cards.first()?;
    if first["withText"] == true {
        return None;
    }
    let id = row["id"].as_str()?.to_string();
    let mut entries: Vec<&Value> = Vec::new();
    let mut more = 0usize;
    let mut titles = Vec::with_capacity(cards.len());
    for card in &cards {
        entries.extend(card["rows"].as_array().into_iter().flatten());
        more += card["more"].as_u64().unwrap_or(0) as usize;
        titles.push(card["title"].as_str().unwrap_or("the page"));
    }
    let outside = first["outside"] == true;
    let who = first["by"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Visitor");
    let text = match titles.as_slice() {
        [only] if outside => format!(
            "{who} answered \u{201c}{}\u{201d} via share link",
            clip(only, 60)
        ),
        [only] => format!("You answered \u{201c}{}\u{201d}", clip(only, 60)),
        many => {
            let summary = many
                .iter()
                .map(|title| format!("\u{201c}{}\u{201d}", clip(title, 36)))
                .collect::<Vec<_>>()
                .join(", ");
            if outside {
                format!("{who} answered {summary} via share link")
            } else {
                format!("You answered {summary}")
            }
        }
    };
    // A Live page's answers say when, left of the words (CDXC:LivePages 2026-12-26 in page_answers.rs).
    let text = match first["answeredTime"].as_str() {
        Some(time) if !time.is_empty() => format!("{time} \u{b7} {text}"),
        _ => text,
    };
    Some(QuietAnswers {
        key: format!("quiet-answers:{id}"),
        text,
        count: page_answers_count(&entries, more),
        id,
        open: false,
        outside,
        page: if cards.len() == 1 {
            first["page"].clone()
        } else {
            Value::Null
        },
    })
}

/// A finished turn's answered questions (`completed-work` `questions`).
fn turn_answers(turn: &str, questions: &[Value]) -> Option<QuietAnswers> {
    let first = questions.first()?;
    let asked: Vec<&Value> = questions
        .iter()
        .flat_map(|exchange| exchange["questions"].as_array().into_iter().flatten())
        .collect();
    let values: Vec<String> = questions
        .iter()
        .flat_map(|exchange| exchange["answers"].as_array().into_iter().flatten())
        .map(|answer| match answer {
            Value::String(text) => text.clone(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            Value::Null => "Skipped".to_string(),
            other => other["text"]
                .as_str()
                .or_else(|| other["label"].as_str())
                .unwrap_or_default()
                .to_string(),
        })
        .collect();
    let title = first["questions"][0]["question"]
        .as_str()
        .or_else(|| first["questions"][0]["header"].as_str())
        .unwrap_or("the question");
    let id = format!("{turn}#questions");
    Some(QuietAnswers {
        key: format!("quiet-answers:{id}"),
        text: format!("You answered \u{201c}{}\u{201d}", clip(title, 60)),
        count: answers_count(&values, asked.len().max(values.len())),
        id,
        open: false,
        outside: false,
        page: Value::Null,
    })
}

/// One quiet line and the rows it holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietStretch {
    /// The line's disclosure key, `quiet:<first row's id>`.
    pub key: String,
    /// The rows it holds, `start..end` of the transcript list.
    pub start: usize,
    pub end: usize,
    /// A line that holds only the work item lines under a reply (`cards`) and no row: it is drawn
    /// at the end of this row, the reply's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<usize>,
    /// "3 reports · 1 message sent · 3 tool calls · 1 item updated".
    pub text: String,
    /// What the line says while it is open, without the counts its rows now show: "Working",
    /// "Worked for 2m 5s", "Previous turn", "Reports" or "Worked".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_text: String,
    /// "1:08 to 1:09 AM" on a line that reports came in on; empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub time: String,
    /// The turn still runs: the line counts up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub running: bool,
    /// How many tool calls the running line holds so far, "8 calls": drawn small and muted at the
    /// right end of the shut line, where its words never push it out ([`running_words`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub calls: String,
    /// The line starts open (`chatQuietViewExpandLast`, the newest stretch).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Opening the line would show nothing (`quiet_contents.rs`, where the user's decision is): it
    /// has no arrow and stays shut whatever was pressed before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty: bool,
    /// The line isn't drawn while it is shut: it holds older compactions and nothing else, and only
    /// the newest one stands in the chat ([`is_compaction`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The parts of the last row that stay in view after the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<QuietTail>,
    /// Rows inside the line that stay in view while it goes on past them: what threads sent, placed
    /// among the coordinator's work by its time. One without `turns` is a row of its own, which an
    /// opened line leaves off its rail too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<QuietTail>,
    /// The keys of the work item lines (`workCards`, `turnLine`) the line holds, drawn at the top
    /// of the opened line instead of under the reply before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<String>,
    /// How the finished turns the line holds draw once it is open ([`QuietTurnLook`]); empty when
    /// they draw as in the full view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<QuietTurnLook>,
    /// The reads opening the line sends (`{type: 'loadWork', id, work}` each): the rows still on
    /// the server of the turns it draws straight on its rail (`QuietTurnLook::flat`), or of the
    /// deferred turn card `open_inner` opens with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<QuietLoad>,
    /// The disclosure key of the last collapsible inner group this line holds, opened alongside
    /// the line when the user expands it (`quiet_inner.rs`, CDXC:SessionChat 2026-11-24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_inner: Option<String>,
}

impl QuietStretch {
    /// What of `row` stays in view while the line is shut.
    pub fn tail_at(&self, row: usize) -> Option<&QuietTail> {
        self.tail
            .iter()
            .chain(&self.kept)
            .find(|tail| tail.row == row)
    }
}

/// One read of a turn's rows still on the server: `id` is the owner a finished turn's card reads
/// it by (the turn's id) or, for a Reduced line's turn, its section's prompt (`startId`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuietLoad {
    pub id: String,
    pub work: Value,
}

/// How one finished turn's row (`completed-work`, or a Reduced `grouped-work` line) draws on an
/// opened line's rail.
///
/// CDXC:SessionChat 2026-11-14 DECISION:
/// The user, of an opened Quiet View line "Worked for 48s" whose only row was the turn's own "Worked for 48s · 4 tool calls" card: "I don't like seeing worked for 48 twice". From the options page (docs/2026-11-14/worked-for-twice/page.html) he picked Q16 C, "the card inside drops its time": when the line names the turn's time (one finished turn, no reports), the turn's card inside is titled by its calls ("4 tool calls", `title`) and that count leaves its pills; a Reduced line inside says "4 tool calls · …" the same way. And Q17 B, "all calls on the rail, a small mark between turns": when a line holds two or more finished turns, no turn draws its card or Reduced line; their calls sit straight on the line's rail, with a small "Then · 22s" mark (`marks`) where the agent picked up again. The full view is unchanged. The desktop, the web build and the phone draw the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietTurnLook {
    /// The row, an index into the transcript list.
    pub row: usize,
    /// The card's (or Reduced line's) title in place of "Worked for 48s": "4 tool calls".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The `kind` of the stat `title` names, which the pills then leave out.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title_kind: String,
    /// The title while the card is open, when it differs from `title`: a turn of one call says
    /// what kind of call it was ("Read 1 file", `simple::calls_open_label`), its row says which.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_title: String,
    /// The row draws its calls straight on the rail, with no card or line of its own; opening the
    /// Quiet View line reads back its rows still on the server. Every turn of a line that holds
    /// several, and a line's only turn when no count can title its card (thoughts or notes alone),
    /// whose card would say the line's time again (2026-12-23, `quiet_contents.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flat: bool,
    /// The marks before each turn that shows something and is not the line's first to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<QuietTurnMark>,
}

/// "Then · 22s" before the turn whose rows start at `at` in the row's `work` (0 for a
/// `completed-work` row).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietTurnMark {
    pub at: usize,
    pub text: String,
}

/// A finished turn row the lines may hold: its index, the title its calls give it, and each turn
/// it holds as (where its rows start in `work`, its own label).
struct TurnRow {
    row: usize,
    title: Option<(String, String)>,
    /// The card's title while it is open, when a turn of one call reads otherwise
    /// ([`one_call_title`]).
    open_title: String,
    turns: Vec<(usize, String)>,
    /// The disclosure key of its card or line.
    key: String,
    /// Its rows still on the server, as opening its card or line would read them.
    loads: Vec<QuietLoad>,
}

impl TurnRow {
    fn of(row: usize, item: &TranscriptItem, worker: bool) -> Option<Self> {
        let section = |deferred: &Option<Value>| deferred.clone().filter(Value::is_object);
        let (id, tally, stats, work, turns, loads) = match item {
            TranscriptItem::CompletedWork {
                id,
                label,
                stats,
                deferred,
                work,
                tally,
                ..
            } => (
                id,
                tally,
                stats,
                work,
                vec![(0, label.clone())],
                section(deferred)
                    .map(|work| QuietLoad {
                        id: id.clone(),
                        work,
                    })
                    .into_iter()
                    .collect(),
            ),
            TranscriptItem::GroupedWork {
                id,
                stats,
                turns,
                work,
                tally,
                ..
            } => (
                id,
                tally,
                stats,
                work,
                turns
                    .iter()
                    .map(|turn| (turn.work_start, turn.label.clone()))
                    .collect(),
                turns
                    .iter()
                    .filter_map(|turn| {
                        let work = section(&turn.deferred)?;
                        let id = work["startId"].as_str().unwrap_or(&turn.id).to_string();
                        Some(QuietLoad { id, work })
                    })
                    .collect(),
            ),
            _ => return None,
        };
        let kind = |stat: &Value| stat["kind"].as_str().unwrap_or_default().to_string();
        // The tool calls name the turn. While some are still on the server that is gxserver's count
        // alone, which holds the ones here too, as the line's own words read it (`Counts::turn`).
        // Failing those, the first count of what its card holds: not the files (a Reduced line says
        // them after the counts, with their line counts), nor what stays in view after the line
        // (the reader's answers and, in a worker thread, its messages).
        let held: usize = tally.held.iter().map(|(_, calls)| calls).sum();
        let outside = |stat: &Value| {
            stat["kind"] == "files"
                || stat["kind"] == "answers"
                || (worker && stat["kind"] == "messages")
        };
        let mut open_title = String::new();
        let title = stats
            .iter()
            .find(|stat| held == 0 && stat["kind"] == "tools")
            .and_then(|stat| Some((stat["label"].as_str()?.to_string(), kind(stat))))
            .or_else(|| {
                (held > 0).then(|| {
                    (
                        crate::transcript::simple::tool_count_label(held),
                        "tools".to_string(),
                    )
                })
            })
            .or_else(|| {
                let stat = stats.iter().find(|stat| !outside(stat))?;
                Some((stat["label"].as_str()?.to_string(), kind(stat)))
            })
            .map(|(title, kind)| match one_call_title(&title, &kind, work) {
                Some((shut, open)) => {
                    open_title = open;
                    (shut, kind)
                }
                None => (title, kind),
            });
        Some(Self {
            row,
            title,
            open_title,
            turns,
            key: format!("work:{id}"),
            loads,
        })
    }
}

/// A turn's card titled "1 tool call" says what the call did instead, as a group of one call
/// does (`simple::calls_label`), when the turn's rows are here to read it: the one call among
/// its rows that the count counts (not an answered question or a message sent). `None` keeps the
/// count's own title, as for a turn whose rows are still on the server. Its second half is the
/// title while the card is open, which says what kind of call it was (`simple::calls_open_label`).
fn one_call_title(
    title: &str,
    kind: &str,
    work: &[crate::document::ProjectedMessage],
) -> Option<(String, String)> {
    if kind != "tools" || title != crate::transcript::simple::tool_count_label(1) {
        return None;
    }
    let calls: Vec<&Value> = work
        .iter()
        .flat_map(|row| row["tools"].as_array().into_iter().flatten())
        .filter(|tool| {
            tool["hasCall"] == true && tool["exchange"] != true && tool["sentMessage"] != true
        })
        .collect();
    (calls.len() == 1).then(|| {
        (
            crate::transcript::simple::calls_label(&calls),
            crate::transcript::simple::calls_open_label(&calls),
        )
    })
}

/// The looks of the finished turns `line` holds (see [`QuietTurnLook`]) and the reads opening it
/// sends. `names_time`: the line's open header is the turn's own "Worked for 48s" or "Previous
/// turn".
fn turn_looks(
    line: &mut QuietStretch,
    rows: &[TurnRow],
    items: &[&TranscriptItem],
    names_time: bool,
) {
    let from = rows.partition_point(|turn| turn.row < line.start);
    let to = rows.partition_point(|turn| turn.row < line.end);
    let held = &rows[from..to];
    let count: usize = held.iter().map(|turn| turn.turns.len()).sum();
    if count >= 2 {
        // One read per section: several wake-up turns can share their prompt's section.
        for load in held.iter().flat_map(|turn| &turn.loads) {
            if !line.loads.iter().any(|seen| seen.work == load.work) {
                line.loads.push(load.clone());
            }
        }
        // A turn with nothing inside gets no mark, which would stand over nothing.
        let mut first = true;
        let tails: Vec<QuietTail> = line.tail.iter().chain(&line.kept).cloned().collect();
        line.turns = held
            .iter()
            .map(|turn| QuietTurnLook {
                row: turn.row,
                flat: true,
                marks: turn
                    .turns
                    .iter()
                    .zip(crate::transcript::quiet_contents::turns_drawn(
                        items[turn.row],
                        tails.iter().find(|tail| tail.row == turn.row),
                    ))
                    .filter(|(_, drawn)| *drawn && !std::mem::take(&mut first))
                    .map(|((at, label), _)| QuietTurnMark {
                        at: *at,
                        text: match crate::transcript::grouped_work::short_time(label) {
                            Some(time) => format!("Then \u{b7} {time}"),
                            None => "Then".to_string(),
                        },
                    })
                    .collect(),
                ..QuietTurnLook::default()
            })
            .collect();
        return;
    }
    let [turn] = held else {
        return;
    };
    if !names_time {
        return;
    }
    let look = match &turn.title {
        Some((title, kind)) => QuietTurnLook {
            row: turn.row,
            title: title.clone(),
            title_kind: kind.clone(),
            open_title: turn.open_title.clone(),
            ..QuietTurnLook::default()
        },
        None => {
            line.loads.extend(turn.loads.iter().cloned());
            // Rows read back may hold calls an older gxserver did not count, which then title a
            // card: it is already open.
            if !turn.loads.is_empty() {
                line.open_inner = Some(turn.key.clone());
            }
            QuietTurnLook {
                row: turn.row,
                flat: true,
                ..QuietTurnLook::default()
            }
        }
    };
    line.turns = vec![look];
}

/// What of a stretch's last row stays in view: a finished turn's (or each merged turn's) reply,
/// its rows that hold a page, a form, a picture, an answer or an approval, its answered questions
/// and the messages it could not send.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietTail {
    pub row: usize,
    pub turns: Vec<QuietTurnTail>,
}

/// One turn's part of [`QuietTail`]: `turn` is its place in a `grouped-work` row's `turns` (0 for
/// a `completed-work` row).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietTurnTail {
    pub turn: usize,
    /// The ids of its `artifacts` that stay in view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// Its answered questions stay in view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub questions: bool,
    /// Its plan cards stay in view (`plan_card.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plans: bool,
    /// Its Antigravity helpers cards stay in view (`workflow_card.rs`): the card is the only
    /// place the chat shows those helpers, so the line never folds it away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub helpers: bool,
    /// The places in its `sentMessages` of the messages that were not sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<usize>,
    /// Its reply stays in view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply: bool,
}

/// The host's own settings (the desktop and the web build), which a read's never replace.
pub fn apply_from_host(state: &mut ChatState, mut settings: QuietViewSettings) {
    settings.bubbles |= state.transcript_view.draws_bubbles;
    state.transcript_view.quiet_view_from_host = true;
    apply_settings(state, settings);
}

/// The computer's settings as a chat read carries them, for a host that sends none of its own
/// (the phone).
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User: "i dont see queit for coordinator chat applied by default like it is on dekstop". The phone draws Quiet View (apps/mobile/app/src/chat/native/transcript/quietView.tsx) and follows the computer's three Quiet View settings, which every chat read carries (`quietView`), so a coordinator's chat opens in Quiet View on the phone as on the desktop. A computer that sends no settings keeps the phone in the full view, as before.
pub fn apply_from_read(
    state: &mut ChatState,
    settings: &ghostex_gx_protocol::ChatQuietViewSettings,
) {
    if state.transcript_view.quiet_view_from_host {
        return;
    }
    let next = QuietViewSettings {
        expand_last: settings.expand_last.unwrap_or_default(),
        bubbles: state.transcript_view.draws_bubbles,
    };
    if state.transcript_view.quiet_view_settings != Some(next) {
        apply_settings(state, next);
        state.core.request_publish();
    }
}

/// Adopts the settings.
pub fn apply_settings(state: &mut ChatState, settings: QuietViewSettings) {
    state.transcript_view.quiet_view_settings = Some(settings);
    sync(state);
}

/// Whether this chat is a coordinator's.
fn coordinator(state: &ChatState) -> bool {
    crate::extras::coordinator_threads::is_coordinator(state.session.coordinator_threads.as_deref())
}

/// Whether this chat is a Coordinator v2 session (`coordinatorThreads.v2Upgrade.version == "v2"`).
fn coordinator_v2(state: &ChatState) -> bool {
    state
        .session
        .coordinator_threads
        .as_deref()
        .and_then(|threads| threads.get("v2Upgrade"))
        .and_then(|v2| v2.get("version"))
        .and_then(Value::as_str)
        == Some("v2")
}

/// The chat is a coordinator's worker thread (`extras::agent_message_bubbles`).
fn worker(state: &ChatState) -> bool {
    crate::extras::agent_message_bubbles::is_worker_thread(
        &state.transcript_view.session_directory,
        &state.identity.project_id,
        &state.identity.session_id,
    )
}

/// Whether the chat is in Detailed view, which is Quiet View with every line open.
///
/// CDXC:SessionChat 2026-11-13 DECISION:
/// The user answered the chat view modes page, Q2772 "rebuild": Detailed becomes Quiet View with every line open, so switching views only opens or shuts lines. A chat in Detailed draws the quiet lines, each starting open (`Inputs::all_open`), over the rows Detailed already projects; a line the reader shuts stays shut. Normal draws them shut (since 2026-12-30 in every chat, [`QuietViewSettings`]), and Summary is Normal with the older replies shut (2026-12-28, `reply_folds.rs`).
fn detailed(state: &ChatState) -> bool {
    crate::transcript::view_level::view_level(&state.transcript_view)
        == crate::transcript::view_level::DETAILED
}

/// Sets `quiet_view_on`: on wherever the host sent its settings. Throws the cached rows away when
/// that changes how Agent work Quiet projects.
pub fn sync(state: &mut ChatState) {
    let on = state.transcript_view.quiet_view_settings.is_some();
    let view = &mut state.transcript_view;
    if on != view.quiet_view_on {
        view.quiet_view_on = on;
        if view.chat_look.agent_work == crate::transcript::chat_look::AgentWork::Quiet {
            view.invalidate();
        }
    }
}

/// The document's `quietView`.
pub fn document(
    state: &ChatState,
    context: &ChatContext,
    work_cards: &Value,
    approvals: &Value,
) -> Option<QuietViewDocument> {
    let until = crate::transcript::reply_folds::document(state, context, approvals, &mut None)
        .map(|folds| folds.until);
    document_kept(state, context, work_cards, approvals, until, &mut None)
}

/// The lines as last built, with everything they were built from: the rows (the projection's own
/// list, which is a new one whenever a row changed), what [`Inputs`] holds, and the day and
/// timezone their times were written in.
#[derive(Clone, Debug)]
pub struct KeptQuiet {
    items: std::sync::Arc<crate::transcript::items::TranscriptItems>,
    inputs: Inputs,
    utc_offset_minutes: i32,
    clock_format: crate::state::ClockFormat,
    local_day: i64,
    lines: QuietViewDocument,
}

/// [`document`], reusing the lines `kept` holds while the rows and everything else they read are
/// the ones they were built from.
///
/// CDXC:SessionChat 2026-11-11 WHY:
/// User: "why is the chat engine busy, it used to be so fast". Every document walked every row of
/// the transcript again for these lines, and a core builds two documents an event: a sample of
/// his app showed a fifth of the chat engine's thread here on a long coordinator chat, for events
/// that changed no row (a keystroke, a session's activity). The lines read the rows, a few flags
/// and the day, so they are built again only when one of those moved.
///
/// `summary_until` is `replyFolds.until`, the row the newest reply is in, in the Summary view.
pub fn document_kept(
    state: &ChatState,
    context: &ChatContext,
    work_cards: &Value,
    approvals: &Value,
    summary_until: Option<usize>,
    kept: &mut Option<KeptQuiet>,
) -> Option<QuietViewDocument> {
    state.transcript_view.quiet_view_settings?;
    let agents_until = agents_until(state, summary_until);
    let lines = if state.transcript_view.quiet_view_on || agents_until.is_some() {
        let items = crate::transcript::rows::rows_shared(state, context);
        let inputs = Inputs::of(state, approvals, turn_lines(work_cards), agents_until);
        let local_day = crate::transcript::message_time::civil(
            context.now_millis(),
            context.utc_offset_minutes,
        )
        .local_day;
        match kept.as_ref().filter(|kept| {
            std::sync::Arc::ptr_eq(&kept.items, &items)
                && kept.inputs == inputs
                && kept.utc_offset_minutes == context.utc_offset_minutes
                && kept.clock_format == context.clock_format
                && kept.local_day == local_day
        }) {
            Some(kept) => kept.lines.clone(),
            None => {
                let (stretches, answers) = stretches(items.iter(), &inputs, context);
                let days = if inputs.coordinator && inputs.agents_until.is_none() {
                    day_headings(items.iter(), &stretches, context)
                } else {
                    Vec::new()
                };
                let lines = QuietViewDocument {
                    stretches: std::sync::Arc::new(stretches),
                    answers: std::sync::Arc::new(answers),
                    days: std::sync::Arc::new(days),
                };
                *kept = Some(KeptQuiet {
                    items,
                    inputs,
                    utc_offset_minutes: context.utc_offset_minutes,
                    clock_format: context.clock_format,
                    local_day,
                    lines: lines.clone(),
                });
                lines
            }
        }
    } else {
        *kept = None;
        Default::default()
    };
    Some(lines)
}

/// When what `item` draws first happened.
fn starts_at(item: &TranscriptItem) -> Option<i64> {
    match item {
        TranscriptItem::Message { message } => message["timestamp"].as_i64(),
        TranscriptItem::CompletedWork { tally, .. } | TranscriptItem::GroupedWork { tally, .. } => {
            tally.started_ms.or(tally.ended_ms)
        }
        TranscriptItem::Unknown(_) => None,
    }
}

fn holds_only_a_compaction(item: &TranscriptItem) -> bool {
    matches!(item, TranscriptItem::Message { message } if is_compaction(message))
}

/// The headings of the days a coordinator's chat went through.
///
/// CDXC:Coordinators 2026-12-30 DECISION:
/// User, picking `dates: days` for what threads deliver to the Inbox: a heading for each day, and each delivery then says only its time ("yesterday at 9:12 AM" on every card of a day reads as noise). Coordinators' chats alone, which run for days and are read as a log; every other chat keeps the day in its times.
fn day_headings<'a>(
    items: impl Iterator<Item = &'a TranscriptItem>,
    lines: &[QuietStretch],
    context: &ChatContext,
) -> Vec<QuietDay> {
    let mut lines = lines
        .iter()
        .filter(|line| line.after.is_none() && line.end > line.start)
        .peekable();
    let items: Vec<&TranscriptItem> = items.collect();
    let mut days: Vec<QuietDay> = Vec::new();
    let mut last = i64::MIN;
    for (row, item) in items.iter().enumerate() {
        while lines.next_if(|line| line.end <= row).is_some() {}
        let line = lines.peek().filter(|line| line.start <= row);
        if line.is_some_and(|line| line.start < row || line.hidden) {
            continue;
        }
        // An older compaction folds into the line after it, which doesn't say so: one from the
        // evening before must not date the morning's work.
        let shown = line
            .and_then(|line| items.get(row..line.end))
            .and_then(|held| held.iter().find(|item| !holds_only_a_compaction(item)))
            .unwrap_or(item);
        let Some(at) = starts_at(shown) else {
            continue;
        };
        let at = crate::transcript::message_time::civil(at, context.utc_offset_minutes);
        if at.local_day > last {
            last = at.local_day;
            days.push(QuietDay {
                row,
                text: crate::transcript::message_time::day_heading(at, context),
            });
        }
    }
    days
}

/// What the lines are built from besides the rows.
#[derive(Clone, Debug, PartialEq)]
struct Inputs {
    coordinator: bool,
    /// Coordinator v2 (`coordinatorThreads.v2Upgrade.version == "v2"`): plain assistant narration
    /// emitted after an internal wake folds quietly into the internal-wake line (SAF-4).
    coordinator_v2: bool,
    /// A coordinator's worker thread (`extras::agent_message_bubbles`): its messages from other
    /// agents and its own sends are the conversation, so they stay in view.
    worker: bool,
    working: bool,
    /// The newest turn stands still for the user ([`crate::session::working::turn_waits_on_user`]).
    waits: bool,
    expand_last: bool,
    /// A coordinator's chat in an app that draws bubbles ([`QuietViewSettings::bubbles`]).
    bubbles: bool,
    /// Detailed view: every line and answers card starts open ([`detailed`]).
    all_open: bool,
    /// Agent work is Reduced or Quiet (`effective_chat_look`).
    quiet_style: bool,
    /// The rows an open relayed approval sits under (`relayedApprovals` `anchorId`).
    approvals: BTreeSet<String>,
    /// The work item lines under replies.
    cards: Vec<TurnCard>,
    /// The Summary view of a chat whose computer sends no settings ([`agents_until`]): only the lines before
    /// this row that hold messages to or from other agents are drawn, and no answers line.
    agents_until: Option<usize>,
}

impl Inputs {
    fn of(
        state: &ChatState,
        approvals: &Value,
        cards: Vec<TurnCard>,
        agents_until: Option<usize>,
    ) -> Self {
        Self {
            coordinator: coordinator(state),
            coordinator_v2: coordinator_v2(state),
            worker: worker(state),
            working: crate::transcript::foreign::is_working(state),
            waits: crate::session::working::turn_waits_on_user(state),
            expand_last: state
                .transcript_view
                .quiet_view_settings
                .is_some_and(|settings| settings.expand_last),
            bubbles: coordinator(state)
                && (state.transcript_view.quiet_view_settings)
                    .is_some_and(|settings| settings.bubbles),
            all_open: detailed(state),
            quiet_style: state.transcript_view.effective_chat_look().agent_work
                != crate::transcript::chat_look::AgentWork::Default,
            approvals: open_approval_anchors(approvals),
            cards,
            agents_until,
        }
    }
}

/// Where the lines of the Summary view end in a chat whose computer sends no settings: the row of the
/// newest reply, so the older messages between agents still fold (the 2026-10-27 decision in
/// `reply_folds.rs`) and nothing from there on differs from Normal. `None` in every other view,
/// and under Agent work Quiet, which draws no turn rows a line could stand for.
fn agents_until(state: &ChatState, summary_until: Option<usize>) -> Option<usize> {
    let view = &state.transcript_view;
    summary_until.filter(|_| {
        crate::transcript::view_level::is_summary(view)
            && !view.quiet_view_on
            && !view.hidden_work()
    })
}

pub(crate) fn open_approval_anchors(approvals: &Value) -> BTreeSet<String> {
    approvals
        .as_array()
        .into_iter()
        .flatten()
        .filter(|card| card["open"] == true)
        .filter_map(|card| card["anchorId"].as_str())
        .filter(|anchor| !anchor.is_empty())
        .map(str::to_string)
        .collect()
}

/// A work item line under a reply: the reply's id, the line's key, how many items it names and how
/// many of them the turn finished.
#[derive(Clone, Debug, PartialEq)]
struct TurnCard {
    anchor: String,
    key: String,
    items: usize,
    finished: usize,
}

fn turn_lines(work_cards: &Value) -> Vec<TurnCard> {
    work_cards
        .as_array()
        .into_iter()
        .flatten()
        .filter(|card| card["kind"] == "turnLine")
        .filter_map(|card| {
            let count = |field: &str| card[field].as_u64().map(|count| count as usize);
            Some(TurnCard {
                anchor: card["anchorId"].as_str()?.to_string(),
                key: card["key"].as_str()?.to_string(),
                items: count("items").unwrap_or(1),
                finished: count("finishedItems").unwrap_or(0),
            })
        })
        .collect()
}

fn has(row: &Value, key: &str) -> bool {
    row[key].as_array().is_some_and(|list| !list.is_empty())
}

/// A message from another session: a thread's report, a subagent's, any agent's (an agent message
/// card, `systemCard` `agent-message`, included).
fn is_report(row: &Value) -> bool {
    (row["role"] == "user"
        && (row["interAgentMessage"].is_object() || row["agentMessage"].is_object()))
        || row["systemCard"]["kind"] == "agent-message"
}

/// An internal Ghostex wake delivered to a coordinator (thread report, thread note, active
/// pipeline check, version upgrade note, resume/offline note, or `<ghostex-system>`-only prompt).
/// Never matches ordinary user messages or user answers.
///
/// CDXC:Coordinators 2026-12-18 DECISION (Q1125 `hide-internal-turns`):
/// User picked hiding `ok` and silent internal-wake turns on coordinators so internal traffic
/// collapses cleanly into Quiet View's counted line instead of leaving visible bubbles in chat.
fn is_internal_coordinator_wake(row: &Value, inputs: &Inputs) -> bool {
    if is_report(row) {
        return true;
    }
    if !inputs.coordinator || row["role"] != "user" {
        return false;
    }
    let Some(raw) = row["text"].as_str() else {
        return false;
    };
    super::internal_wake::is_drawn_wake_text(raw)
}

/// Short internal acknowledgement text a coordinator emits when a wake needs no chat reply
/// (`ok`, `ok.`, `okay`, `noted`, `noted.`, `got it`).
fn is_quiet_ack_text(text: &str) -> bool {
    let trimmed = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_ascii_lowercase();
    matches!(trimmed.as_str(), "ok" | "okay" | "noted" | "got it")
}

/// Whether `row`, the agent's, holds nothing but such an acknowledgement.
fn is_bare_ack(row: &Value) -> bool {
    row["text"].as_str().is_some_and(is_quiet_ack_text)
        && !has(row, "images")
        && !has(row, "questions")
        && !asks_or_pages(row)
}

/// Whom the agent's next words answer, as the rows are walked: the user, or only an internal wake
/// (a thread's report).
///
/// CDXC:SessionChat 2026-12-29 WHY: the newest user row alone decided this, so a report delivered while the agent worked on the user's own message took that turn over: on Coordinator v2 the answer then folded as narration of the report (SAF-4), and the user saw "3 reports" under their message and no reply. The user's message is owed a reply until a turn ends with one in view, whatever arrives meanwhile (a real reply is never hidden, the 2026-11-18 decision in `session/appended_notes.rs`); what answers a report alone folds as before.
#[derive(Default)]
struct Answering {
    /// The compaction that stays in view; the ones before it fold.
    newest_compaction: Option<String>,
    /// The newest user row is an internal wake.
    wake: bool,
    /// The user's newest message has no reply yet.
    owed: bool,
    /// The agent wrote to the user since, in words without work around them ("Started: the lake
    /// page."), which end no turn's row.
    wrote: bool,
}

impl Answering {
    /// Whether the work that begins now is on the user's message.
    fn works_for_the_user(&self) -> bool {
        self.owed && !self.wrote
    }

    fn older_compaction(&self, message: &Value) -> bool {
        is_compaction(message) && self.newest_compaction.as_deref() != message["id"].as_str()
    }

    /// Takes in a row that is not the agent's: a message, or a marker.
    fn message(&mut self, row: &Value, inputs: &Inputs) {
        if !inputs.coordinator {
            return;
        }
        let suppressed = &row["suppressed"];
        // No reply is coming: the user stopped the turn, a command printed its own answer, or a
        // hook refused the message.
        if suppressed["divider"] == true
            || matches!(suppressed["subject"].as_str(), Some("command" | "hook"))
        {
            self.owed = false;
        }
        if row["role"] == "user" {
            self.wake = is_internal_coordinator_wake(row, inputs);
            let asks = !self.wake && suppressed.is_null() && awaits_a_reply(row);
            self.owed |= asks;
            self.wrote &= !asks;
        } else if row["role"] == "assistant" && !is_bare_ack(row) {
            self.wrote |= row["text"].as_str().is_some_and(|text| !text.is_empty())
                && !row["id"].as_str().is_some_and(is_placed);
        }
    }

    /// Takes in a finished turn's end. Words the agent worked on after are not its reply: a report
    /// cut the turn there, and the reply is still to come. Neither is a bare "ok": Ghostex sends a
    /// coordinator back that left the user with one (server `coordinators/stop_guard.rs`), and what
    /// it says then is the reply.
    fn turn_ended(&mut self, replied: bool, worked_on: bool) {
        self.owed &= !replied || worked_on;
    }

    /// Whether `row`, the agent's, answers a report alone and says nothing the user has to read.
    fn folds(&self, row: &Value, inputs: &Inputs) -> bool {
        !self.owed && is_quiet_coordinator_ack(row, inputs, self.wake)
    }
}

/// Whether the agent answers `row`, which the chat draws as the user's message: not `/compact` or
/// a `!` command, which the agent's program runs by itself, nor a reminder the agent set.
fn awaits_a_reply(row: &Value) -> bool {
    row["shellCommand"] != true
        && !row["text"].as_str().is_some_and(|text| {
            (text.starts_with('/') && super::noise::is_compaction_user_text(text))
                || super::internal_wake::is_reminder(text)
        })
}

/// Whether `row` is an assistant message that carries only a quiet acknowledgement (`ok`/`noted`)
/// or (on Coordinator v2, SAF-4) plain internal-wake narration with no visible cards, waits,
/// questions, pages, images, plans, or failed sends.
fn is_quiet_coordinator_ack(row: &Value, inputs: &Inputs, after_internal_wake: bool) -> bool {
    if !inputs.coordinator || !after_internal_wake || row["role"] != "assistant" {
        return false;
    }
    // Ghostex's own update for the user, not the agent's words about the report above it.
    if row["id"]
        .as_str()
        .is_some_and(super::step_lines::is_step_line_id)
    {
        return false;
    }
    let waits = waits_on_approval(row)
        || row["id"]
            .as_str()
            .is_some_and(|id| inputs.approvals.contains(id))
        || has(row, "questions")
        || asks_or_pages(row);
    if waits
        || has(row, "images")
        || has(row, "sounds")
        || has(row, "mediaFiles")
        || has(row, "plans")
        || asks_in_words(row)
        || ["apiError", "systemCard", "suppressed", "sideQuestion"]
            .iter()
            .any(|key| row[*key].is_object())
        || not_sent(row).next().is_some()
    {
        return false;
    }
    if inputs.coordinator_v2 {
        return row["text"].as_str().is_some_and(|text| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return false;
            }
            // Keep any plain-text question, failure, blocker, or negation visible even after an
            // internal wake so the user never misses a question or failed step.
            if trimmed.contains('?') {
                return false;
            }
            let lower = trimmed.replace('\u{2019}', "'").to_ascii_lowercase();
            const KEEP_VISIBLE_PHRASES: &[&str] =
                &["need your ", "needs your ", "could not ", "please "];
            if KEEP_VISIBLE_PHRASES
                .iter()
                .any(|needle| lower.contains(needle))
            {
                return false;
            }
            const KEEP_VISIBLE_WORDS: &[&str] = &[
                "failed", "fail", "failing", "failure", "error", "errors", "errored", "blocked",
                "blocker", "stopped", "unable", "broken", "crash", "crashed", "denied", "refused",
                "rejected", "missing", "cannot", "can't", "couldn't", "won't", "didn't", "don't",
                "doesn't", "isn't", "aren't", "wasn't", "weren't", "not", "urgent", "warning",
                "stuck", "offline", "timeout", "timed", "abort", "aborted",
            ];
            let has_alert_word = lower
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '\'')
                .any(|word| KEEP_VISIBLE_WORDS.contains(&word));
            !has_alert_word
        });
    }
    row["text"].as_str().is_some_and(is_quiet_ack_text)
}

/// Whether a row's words hold a form, one-click answers or a page: what asks something of the
/// user, unlike a picture.
fn asks_or_pages(row: &Value) -> bool {
    use crate::transcript::inline_answers::ANSWERS_OPEN;
    use crate::transcript::native_markdown::{NATIVE_QUESTIONS_OPEN, NATIVE_VISUAL_OPEN};
    row["text"].as_str().is_some_and(|text| {
        [NATIVE_QUESTIONS_OPEN, ANSWERS_OPEN, NATIVE_VISUAL_OPEN]
            .iter()
            .any(|mark| text.contains(mark))
    })
}

/// Whether a row is something the user reads, which never folds: his own messages and answers, the
/// agent's words, pages, forms and questions, pictures, a call waiting on his approval or a relayed
/// approval under it, errors and notices, a message that was not sent and a plan Claude proposed
/// (its plan card, `plan_card.rs`, which a finished turn keeps after its line too). A kind this
/// does not know stays in view.
///
/// CDXC:SessionChat 2026-11-11 WHY: a message from another agent folds whatever else it holds, whether it starts a turn or lands in one: a thread's report that linked a picture (the chat draws a link to a local picture as one) was kept in view as if it were the user's, under the line that already counted it. It stays in view only for what waits on the user: a relayed approval under it, a call waiting on an approval, a question, a form or a page.
fn reads(row: &Value, inputs: &Inputs) -> bool {
    let waits = waits_on_approval(row)
        || row["id"]
            .as_str()
            .is_some_and(|id| inputs.approvals.contains(id))
        || has(row, "questions")
        || asks_or_pages(row);
    if is_report(row) {
        return waits || (inputs.worker && is_agents_message(row));
    }
    if is_internal_coordinator_wake(row, inputs) {
        return waits;
    }
    if waits
        || has(row, "images")
        || has(row, "sounds")
        || has(row, "mediaFiles")
        || has(row, "plans")
        || asks_in_words(row)
        || ["apiError", "systemCard", "suppressed", "sideQuestion"]
            .iter()
            .any(|key| row[*key].is_object())
        || not_sent(row).next().is_some()
        || (inputs.worker && sent_count(list(row, "sentMessages")) > 0)
    {
        return true;
    }
    match row["role"].as_str() {
        Some("user") => true,
        Some("assistant") => row["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        Some("reasoning" | "tool") => false,
        _ => true,
    }
}

/// A message another session's agent sent this one (not a subagent's reply): what a worker
/// thread keeps in view.
///
/// CDXC:SessionChat 2026-12-09 DECISION:
/// User, on a coordinator's worker threads: "we need to expand these messages and reports expanded by default so we can see the convo since no user messages there. for regular threads and coordinator threads then we don't do expand them by default we keep same behavor as now exactly pls". In a worker thread's Quiet View a message from another agent (a thread report too) and every message the thread sent stay in view like the user's own messages instead of folding into the counted line; every other chat folds them as before (the decision is on `extras::agent_message_bubbles`).
fn is_agents_message(row: &Value) -> bool {
    row["role"] == "user"
        && row["interAgentMessage"].is_object()
        && row["interAgentMessage"]["subagent"] != true
}

/// The places of the messages a list sent that drew a card.
fn drawn_sends(cards: &[Value]) -> impl Iterator<Item = usize> + '_ {
    cards
        .iter()
        .enumerate()
        .filter(|(_, card)| card["card"].is_object())
        .map(|(at, _)| at)
}

/// The places of a row's messages that were not sent.
fn not_sent(row: &Value) -> impl Iterator<Item = usize> + '_ {
    failed_sends(
        row["sentMessages"]
            .as_array()
            .map_or(&[][..], Vec::as_slice),
    )
}

fn failed_sends(cards: &[Value]) -> impl Iterator<Item = usize> + '_ {
    cards
        .iter()
        .enumerate()
        .filter(|(_, card)| card["failed"] == true)
        .map(|(at, _)| at)
}

/// The messages a list sent that drew a card and went out.
fn sent_count(cards: &[Value]) -> usize {
    cards
        .iter()
        .filter(|card| card["card"].is_object() && card["failed"] != true)
        .count()
}

fn list<'a>(row: &'a Value, key: &str) -> &'a [Value] {
    row[key].as_array().map_or(&[][..], Vec::as_slice)
}

/// What a line counts.
///
/// CDXC:SessionChat 2026-11-12 WHY: a call that sent another agent a message (`coordinator start-thread`, `agents send`, `SendMessage`) is drawn as its "Message to …" card, so the line counts it once, as a message sent, and not also as a tool call: a turn that only started a thread read "1 message sent · 1 tool call". The full view's "Worked for" fold still lists the call's row, so its own count keeps it.
#[derive(Default)]
struct Counts {
    reports: usize,
    sent: usize,
    tools: usize,
    files: BTreeSet<String>,
    /// Sections still on the server, counted once each: (prompt id, tool calls).
    held: Vec<(String, usize)>,
    /// The finished turns' first start and latest end, for "Worked for".
    worked: Option<(Option<i64>, Option<i64>)>,
    /// A turn whose time the working card shows: the line says its fold's heading instead,
    /// "Previous turn", or "Worked" in a one-turn chat (`rows::without_worked_time`).
    previous_turn: Option<&'static str>,
    first_at: Option<i64>,
    last_at: Option<i64>,
    /// The work items its cards name, and how many of them were finished.
    items: usize,
    finished: usize,
    /// The older compactions it holds, which it names only when it holds nothing else.
    compactions: usize,
}

impl Counts {
    fn cards(&mut self, card: &TurnCard) {
        self.items += card.items;
        self.finished += card.finished;
    }

    fn row(&mut self, row: &Value) {
        if is_report(row) {
            self.reports += 1;
        }
        self.sent += sent_count(list(row, "sentMessages"));
        self.tools += list(row, "tools")
            .iter()
            .filter(|tool| tool["sentMessage"] != true)
            .count();
        for file in list(row, "files") {
            if crate::transcript::simple::file_call_status_of(file)
                == crate::transcript::simple::FileCallStatus::Done
            {
                if let Some(path) = file["path"].as_str() {
                    self.files.insert(path.to_string());
                }
            }
        }
        self.at(row["timestamp"].as_i64());
    }

    fn at(&mut self, at: Option<i64>) {
        if let Some(at) = at {
            self.first_at = Some(self.first_at.map_or(at, |first| first.min(at)));
            self.last_at = Some(self.last_at.map_or(at, |last| last.max(at)));
        }
    }

    fn turn(&mut self, label: &str, tally: &crate::document::WorkTally) {
        if tally.held.is_empty() {
            self.tools += tally.tool_calls - tally.sent_calls;
        }
        for section in &tally.held {
            if !self.held.iter().any(|(start, _)| *start == section.0) {
                self.held.push(section.clone());
            }
        }
        self.files.extend(tally.changed.iter().cloned());
        let timed =
            matches!((tally.started_ms, tally.ended_ms), (Some(start), Some(end)) if end > start);
        if label == "Previous turn" {
            self.previous_turn = Some("Previous turn");
        } else if label == "Worked" && timed && self.previous_turn.is_none() {
            self.previous_turn = Some("Worked");
        }
        self.worked = Some(match self.worked {
            None => (tally.started_ms, tally.ended_ms),
            Some((started, ended)) => (started, ended.max(tally.extends_to_ms)),
        });
        self.at(tally.started_ms);
        self.at(tally.ended_ms);
    }

    /// The part of one turn's rows that stays out of the fold: its reports and the messages it
    /// sent count; what of it stays in view is returned.
    fn turn_tail(
        &mut self,
        turn: usize,
        artifacts: &[crate::document::ProjectedMessage],
        questions: &[Value],
        plans: &[Value],
        workflows: &[Value],
        sent: &[Value],
        reply: Option<&crate::document::ProjectedMessage>,
        worked_on: bool,
        inputs: &Inputs,
        answering: &mut Answering,
    ) -> Option<QuietTurnTail> {
        let mut kept = Vec::new();
        for row in artifacts {
            if is_report(row) {
                self.reports += 1;
            }
            answering.message(row, inputs);
            self.sent += sent_count(list(row, "sentMessages"));
            if answering.older_compaction(row) {
                self.compactions += 1;
            } else if reads(row, inputs) {
                if let Some(id) = row["id"].as_str() {
                    kept.push(id.to_string());
                }
            }
        }
        self.sent += sent_count(sent);
        let reply = reply.filter(|reply| reply.is_object());
        if let Some(reply) = reply {
            self.sent += sent_count(list(reply, "sentMessages"));
        }
        let reply_visible = reply.is_some_and(|row| !answering.folds(row, inputs));
        answering.turn_ended(reply.is_some_and(|row| !is_bare_ack(row)), worked_on);
        let tail = QuietTurnTail {
            turn,
            artifacts: kept,
            questions: !questions.is_empty(),
            plans: !plans.is_empty(),
            helpers: workflows
                .iter()
                .any(crate::transcript::workflow_card::is_helpers_card_id),
            sends: if inputs.worker {
                drawn_sends(sent).collect()
            } else {
                failed_sends(sent).collect()
            },
            reply: reply_visible,
        };
        (!tail.artifacts.is_empty()
            || tail.questions
            || tail.plans
            || tail.helpers
            || !tail.sends.is_empty()
            || tail.reply)
            .then_some(tail)
    }
}

/// How one row of the list takes part.
enum Place {
    /// It is read: it ends the line before it.
    Reads,
    /// It folds into the line.
    Folds,
    /// It folds into the line and ends it, with what of it stays in view after the line.
    Ends(Vec<QuietTurnTail>),
    /// It stays in view, or these parts of it do, and the line goes on ([`QuietStretch::kept`]).
    Stays(Vec<QuietTurnTail>),
}

fn is_placed(id: &str) -> bool {
    crate::transcript::inbox_deliveries::is_placed_row_id(id)
}

/// Whether all that stays in view of a finished turn is what threads sent while it ran.
fn keeps_only_bubbles(tails: &[QuietTurnTail]) -> bool {
    tails.iter().all(|tail| {
        tail.artifacts.iter().all(|id| is_placed(id))
            && !tail.questions
            && !tail.plans
            && !tail.helpers
            && !tail.reply
            && tail.sends.is_empty()
    })
}

/// Whether a thread's row stands in `item`.
fn holds_a_bubble(item: &TranscriptItem) -> bool {
    let any = |rows: &[crate::document::ProjectedMessage]| {
        rows.iter()
            .any(|row| row["id"].as_str().is_some_and(is_placed))
    };
    match item {
        TranscriptItem::Message { message } => any(std::slice::from_ref(message)),
        TranscriptItem::CompletedWork { artifacts, .. } => any(artifacts),
        TranscriptItem::GroupedWork { turns, .. } => turns.iter().any(|turn| any(&turn.artifacts)),
        TranscriptItem::Unknown(_) => false,
    }
}

/// Whether a row only says the chat was compacted. One the user can still undo, or whose change
/// failed, says more.
///
/// CDXC:SessionChat 2026-12-30 DECISION:
/// User, of a coordinator's chat that showed nothing but "Compacted" cards, picking `latest`: only the newest compaction stands in the chat. The ones before it fold into the line of the work around them, where opening the line shows them.
fn is_compaction(message: &Value) -> bool {
    let suppressed = &message["suppressed"];
    suppressed["subject"] == "compaction"
        && !suppressed["compaction"]["undo"].is_object()
        && suppressed["compaction"]["failed"] != true
}

/// The id of the chat's newest compaction, between two turns or inside one. Also one that says more
/// ([`is_compaction`]): turning automatic compaction off on it must not bring the one before it back.
fn newest_compaction(items: &[&TranscriptItem]) -> Option<String> {
    let last = |rows: &[crate::document::ProjectedMessage]| {
        let row = rows
            .iter()
            .rev()
            .find(|row| row["suppressed"]["subject"] == "compaction")?;
        row["id"].as_str().map(str::to_string)
    };
    items.iter().rev().find_map(|item| match item {
        TranscriptItem::Message { message } => last(std::slice::from_ref(message)),
        TranscriptItem::CompletedWork { artifacts, .. } => last(artifacts),
        TranscriptItem::GroupedWork { turns, .. } => {
            turns.iter().rev().find_map(|turn| last(&turn.artifacts))
        }
        TranscriptItem::Unknown(_) => None,
    })
}

fn place(
    item: &TranscriptItem,
    counts: &mut Counts,
    inputs: &Inputs,
    answering: &mut Answering,
) -> Place {
    match item {
        TranscriptItem::Message { message } => {
            answering.message(message, inputs);
            if answering.older_compaction(message) {
                counts.compactions += 1;
                return Place::Folds;
            }
            if answering.folds(message, inputs) {
                counts.row(message);
                return Place::Folds;
            }
            if reads(message, inputs) {
                if inputs.bubbles && message["id"].as_str().is_some_and(is_placed) {
                    return Place::Stays(Vec::new());
                }
                Place::Reads
            } else {
                counts.row(message);
                Place::Folds
            }
        }
        TranscriptItem::CompletedWork {
            label,
            tally,
            artifacts,
            questions,
            plans,
            workflows,
            sent_messages,
            final_message,
            ..
        } => {
            counts.turn(label, tally);
            match counts.turn_tail(
                0,
                artifacts,
                questions,
                plans,
                workflows,
                sent_messages,
                final_message.as_ref(),
                tally.worked_on,
                inputs,
                answering,
            ) {
                Some(tail) => ends(vec![tail], inputs),
                None => Place::Folds,
            }
        }
        TranscriptItem::GroupedWork {
            label,
            tally,
            turns,
            ..
        } => {
            counts.turn(label, tally);
            let tails: Vec<QuietTurnTail> = turns
                .iter()
                .enumerate()
                .filter_map(|(at, turn)| {
                    counts.turn_tail(
                        at,
                        &turn.artifacts,
                        &turn.questions,
                        &turn.plans,
                        &turn.workflows,
                        &turn.sent_messages,
                        turn.final_message.as_ref(),
                        turn.worked_on,
                        inputs,
                        answering,
                    )
                })
                .collect();
            if tails.is_empty() {
                Place::Folds
            } else {
                ends(tails, inputs)
            }
        }
        TranscriptItem::Unknown(_) => Place::Reads,
    }
}

fn ends(tails: Vec<QuietTurnTail>, inputs: &Inputs) -> Place {
    if inputs.bubbles && keeps_only_bubbles(&tails) {
        Place::Stays(tails)
    } else {
        Place::Ends(tails)
    }
}

/// The id a row is known by, for its line's key.
fn row_id(item: &TranscriptItem) -> String {
    crate::transcript::presentation::message_id(item)
}

/// The ids of the replies a row draws, which work item lines sit under.
fn reply_ids(item: &TranscriptItem) -> Vec<String> {
    let id = |row: &crate::document::ProjectedMessage| row["id"].as_str().map(str::to_string);
    match item {
        TranscriptItem::Message { message } => id(message).into_iter().collect(),
        TranscriptItem::CompletedWork { final_message, .. } => {
            final_message.iter().filter_map(id).collect()
        }
        TranscriptItem::GroupedWork { turns, .. } => turns
            .iter()
            .filter_map(|turn| turn.final_message.as_ref())
            .filter_map(id)
            .collect(),
        _ => Vec::new(),
    }
}

/// A line being gathered.
struct Open {
    start: usize,
    key: String,
    counts: Counts,
    kept: Vec<QuietTail>,
    /// The user's message had no reply yet when the work began, so it is work on that message.
    owed: bool,
}

/// The lines over `items` (see the module).
fn stretches<'a>(
    items: impl Iterator<Item = &'a TranscriptItem>,
    inputs: &Inputs,
    context: &ChatContext,
) -> (Vec<QuietStretch>, Vec<QuietAnswers>) {
    let mut built: Vec<(QuietStretch, Counts)> = Vec::new();
    // The lines of the coordinator's own work, by key: nobody wrote before it.
    let mut own_work: BTreeSet<String> = BTreeSet::new();
    // The answers cards, with the row each is drawn in.
    let mut answers: Vec<(QuietAnswers, usize)> = Vec::new();
    let mut open: Option<Open> = None;
    // The row each reply id is drawn in.
    let mut replies: Vec<(String, usize)> = Vec::new();
    let mut length = 0usize;
    let mut turn_rows: Vec<TurnRow> = Vec::new();
    let mut answering = Answering::default();
    let all_items: Vec<&'a TranscriptItem> = items.collect();
    answering.newest_compaction = newest_compaction(&all_items);
    // While the agent works its line stands under the newest bubble, so that one ends the line
    // before it.
    let newest_bubble = (inputs.bubbles && inputs.working)
        .then(|| all_items.iter().rposition(|item| holds_a_bubble(item)))
        .flatten();
    for (at, item) in all_items.iter().copied().enumerate() {
        length = at + 1;
        turn_rows.extend(TurnRow::of(at, item, inputs.worker));
        for id in reply_ids(item) {
            replies.push((id, at));
        }
        answers.extend(answers_in(item).into_iter().map(|card| (card, at)));
        // A row read changes no count, so the counts below are the open line's either way.
        let mut counts = open
            .as_mut()
            .map(|open| std::mem::take(&mut open.counts))
            .unwrap_or_default();
        let owed = answering.works_for_the_user();
        let placed = match place(item, &mut counts, inputs, &mut answering) {
            Place::Stays(turns) if turns.is_empty() && open.is_none() => Place::Reads,
            Place::Stays(turns) if newest_bubble == Some(at) => {
                if turns.is_empty() {
                    Place::Reads
                } else {
                    Place::Ends(turns)
                }
            }
            placed => placed,
        };
        let begun = |open: Option<Open>| {
            open.unwrap_or_else(|| Open {
                start: at,
                key: format!("quiet:{}", row_id(item)),
                counts: Counts::default(),
                kept: Vec::new(),
                owed,
            })
        };
        let mut build = |open: Open, end: usize, tail: Option<QuietTail>, counts: Counts| {
            if inputs.bubbles && !open.owed {
                own_work.insert(open.key.clone());
            }
            let mut line = stretch(open.key, open.start, end, tail);
            line.kept = open.kept;
            built.push((line, counts));
        };
        match placed {
            Place::Reads => {
                if let Some(open) = open.take() {
                    build(open, at, None, counts);
                }
            }
            Place::Folds => {
                open = Some(Open {
                    counts,
                    ..begun(open.take())
                });
            }
            Place::Stays(turns) => {
                let mut line = begun(open.take());
                line.kept.push(QuietTail { row: at, turns });
                open = Some(Open { counts, ..line });
            }
            Place::Ends(turns) => {
                let tail = QuietTail { row: at, turns };
                build(begun(open.take()), at + 1, Some(tail), counts);
            }
        }
    }
    // The stretch after the last thing read: the running turn while the agent works.
    let mut trailing: Option<usize> = None;
    if let Some(Open {
        start,
        key,
        counts,
        kept,
        owed,
    }) = open.take()
    {
        if inputs.bubbles && !owed {
            own_work.insert(key.clone());
        }
        let mut line = stretch(key, start, length, None);
        line.kept = kept;
        line.running = inputs.working;
        built.push((line, counts));
        trailing = Some(built.len() - 1);
    }
    if let Some(until) = inputs.agents_until {
        built.retain(|(line, counts)| line.end <= until && counts.reports + counts.sent > 0);
        answers.clear();
        trailing = None;
    }
    // The work item lines under a reply join the line of the work that led to it, else the line
    // right after it, or make one of their own.
    //
    // CDXC:SessionChat 2026-12-30 DECISION:
    // User, picking `merge-items`: "Work item finished" and "2 items updated" said nothing by themselves under a reply, so the line above it says them with the rest of the work ("27 reports · 1 item finished"), in every chat that folds its work, on the desktop and the phone.
    for card in &inputs.cards {
        let Some((_, row)) = replies.iter().rev().find(|(id, _)| *id == card.anchor) else {
            continue;
        };
        let (row, after) = (*row, row + 1);
        let holds = |line: &QuietStretch| line.after.is_none() && line.end > line.start;
        let joined = built
            .iter()
            .position(|(line, _)| {
                // A reply with rows of its turn folded into its line ends that line itself.
                holds(line)
                    && match &line.tail {
                        Some(tail) => tail.row == row,
                        None => (line.start..=line.end).contains(&row),
                    }
            })
            .or_else(|| {
                built
                    .iter()
                    .position(|(line, _)| holds(line) && line.start == after)
            })
            .or_else(|| built.iter().position(|(line, _)| line.after == Some(row)));
        let joined = joined.unwrap_or_else(|| {
            let mut line = stretch(format!("quiet-cards:{}", card.anchor), after, after, None);
            line.after = Some(row);
            // "2 items updated" under a reply says nothing the bubbles don't.
            line.hidden = inputs.bubbles;
            built.push((line, Counts::default()));
            built.len() - 1
        });
        let (line, counts) = &mut built[joined];
        line.cards.push(card.key.clone());
        counts.cards(card);
    }
    built.sort_by_key(|(line, _)| (line.start, line.after.is_none()));
    // The stretch of the running turn, which Expand the last turn shows open.
    let newest = trailing.filter(|_| last_stays_open(inputs)).and_then(|_| {
        built
            .iter()
            .rposition(|(line, _)| line.end == length && line.tail.is_none())
    });
    let turn_loads: Vec<(usize, Vec<QuietLoad>)> = turn_rows
        .iter()
        .filter(|turn| !turn.loads.is_empty())
        .map(|turn| (turn.row, turn.loads.clone()))
        .collect();
    let inner_ctx = crate::transcript::quiet_inner::InnerContext {
        simple: !inputs.all_open,
        quiet_style: inputs.quiet_style,
    };
    let lines: Vec<QuietStretch> = built
        .into_iter()
        .enumerate()
        .map(|(at, (mut line, counts))| {
            let own_work = own_work.contains(&line.key);
            if crate::transcript::quiet_contents::is_empty(&line, &all_items) {
                line.empty = true;
                words(&mut line, counts, inputs, context);
                // "Worked for 2s" with nothing in it, and nobody had written.
                line.hidden |= own_work && !line.running;
                bubble_words(&mut line, own_work, inputs);
                return line;
            }
            line.open = inputs.all_open || Some(at) == newest;
            let names_time = !line.running && counts.reports == 0 && counts.worked.is_some();
            turn_looks(&mut line, &turn_rows, &all_items, names_time);
            // Rows are read back only on the click that opens a line, so one that opened by itself
            // (Detailed view) onto turns still on the server would stand open over nothing.
            line.open &= !line.turns.iter().any(|look| {
                look.flat && crate::transcript::quiet_contents::unread(all_items[look.row])
            });
            crate::transcript::quiet_inner::fill_stretch(
                &mut line,
                &all_items,
                &turn_loads,
                inner_ctx,
            );
            words(&mut line, counts, inputs, context);
            bubble_words(&mut line, own_work, inputs);
            if line.running {
                running_words(&mut line, &all_items);
            }
            line
        })
        .collect();
    // Answers lines start shut whatever Expand the last turn says (2026-12-21 DECISION on
    // `QuietAnswers`); Expand all opens them.
    let answers = answers
        .into_iter()
        .map(|(mut card, _)| {
            card.open = inputs.all_open;
            card
        })
        .collect();
    (lines, answers)
}

/// Whether the newest stretch, the running turn, shows open.
///
/// CDXC:SessionChat 2026-12-28 DECISION:
/// User, of a "Working" section still open in a chat whose agent was idle: "when it finishes, even if there's no reply, like a text from the agent after it, we should still close it if the agent stops ... right now it's filling the screen and then it's staying open even though the agent is idle. If the agent is idle, we should just close this working section here, like we do for the other places in the chat transcript." So Expand the last turn opens the newest line only while the agent works; once it stops (done, stopped by the user, an error, a usage limit) the line is one shut line like every other, in a chat opened later too. It stays open while the turn waits on an approval or a question, and a line the user opened by hand stays as they left it. The work item line under the newest reply starts shut for the same reason. Supersedes, for a turn that stopped, the 2026-11-29 rule that the newest stretch stays open "until a newer reply folds it" and Q2776's (2026-11-13) "on" for it.
/// SEE-ALSO: apps/desktop/src/app/native_chat/quiet_view_hold.rs, which keeps a line open under a reader who scrolled up into it until they are back at the end.
fn last_stays_open(inputs: &Inputs) -> bool {
    inputs.expand_last && (inputs.working || inputs.waits)
}

/// The answers cards a row draws (`QuietAnswers`).
fn answers_in(item: &TranscriptItem) -> Vec<QuietAnswers> {
    match item {
        TranscriptItem::Message { message } => page_answers(message).into_iter().collect(),
        TranscriptItem::CompletedWork {
            id,
            artifacts,
            questions,
            ..
        } => artifacts
            .iter()
            .filter_map(|row| page_answers(row))
            .chain(turn_answers(id, questions))
            .collect(),
        TranscriptItem::GroupedWork { turns, .. } => turns
            .iter()
            .flat_map(|turn| {
                turn.artifacts
                    .iter()
                    .filter_map(|row| page_answers(row))
                    .chain(turn_answers(&turn.id, &turn.questions))
                    .collect::<Vec<_>>()
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Cuts a document's lines for a renderer that keeps only the chat's newest rows, from about
/// `first` on (the desktop's `native_chat/last_picture.rs`), and returns the row to cut the rows
/// at. That is the start of the line `first` is in: a shut line is drawn by its first row, and
/// without it all the line holds would be blank. What is left counts its rows from there.
pub fn keep_rows_from(document: &mut Value, first: usize) -> usize {
    let Some(lines) = document
        .get_mut("quietView")
        .and_then(|quiet| quiet.get_mut("stretches"))
        .and_then(Value::as_array_mut)
    else {
        return first;
    };
    let number = |line: &Value, field: &str| line[field].as_u64().map(|row| row as usize);
    let from = lines
        .iter()
        .filter(|line| number(line, "end") > Some(first))
        .filter_map(|line| number(line, "start"))
        .fold(first, usize::min);
    lines.retain(|line| match number(line, "after") {
        Some(row) => row >= from,
        None => number(line, "end") > Some(from),
    });
    let shift = |holder: &mut Value, field: &str| {
        if let Some(row) = number(holder, field) {
            holder[field] = row.saturating_sub(from).into();
        }
    };
    for line in lines {
        for field in ["start", "end", "after"] {
            shift(line, field);
        }
        if let Some(tail) = line.get_mut("tail") {
            shift(tail, "row");
        }
        let kept = line.get_mut("kept").and_then(Value::as_array_mut);
        for kept in kept.into_iter().flatten() {
            shift(kept, "row");
        }
        let turns = line.get_mut("turns").and_then(Value::as_array_mut);
        for turn in turns.into_iter().flatten() {
            shift(turn, "row");
        }
    }
    if let Some(days) = document
        .get_mut("quietView")
        .and_then(|quiet| quiet.get_mut("days"))
        .and_then(Value::as_array_mut)
    {
        days.retain(|day| number(day, "row") >= Some(from));
        for day in days {
            shift(day, "row");
        }
    }
    from
}

fn stretch(key: String, start: usize, end: usize, tail: Option<QuietTail>) -> QuietStretch {
    QuietStretch {
        key,
        start,
        end,
        tail,
        ..QuietStretch::default()
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The words of a line between bubbles, without the counts ("1 report \u{b7} 4 tool calls"), which
/// say nothing to the user: how long the work on their message took, or whose work it was when
/// nobody had written. What it holds shows once it is open.
fn bubble_words(line: &mut QuietStretch, own_work: bool, inputs: &Inputs) {
    if !inputs.bubbles || line.running || line.open_text.starts_with("Compacted") {
        return;
    }
    if own_work {
        line.open_text = OWN_WORK.to_string();
        line.time.clear();
    } else if line.open_text == "Reports" {
        line.open_text = "Worked".to_string();
    }
    line.text = line.open_text.clone();
}

const OWN_WORK: &str = "Coordinator\u{2019}s own work";

/// The line's words and time.
fn words(line: &mut QuietStretch, counts: Counts, inputs: &Inputs, context: &ChatContext) {
    let (first_at, last_at, reports) = (counts.first_at, counts.last_at, counts.reports);
    if line.running {
        // At the line's right end, so its words leave them out.
        let calls = counts.tools + counts.held.iter().map(|(_, calls)| calls).sum::<usize>();
        if calls > 0 {
            line.calls = plural(calls, "call", "calls");
        }
    }
    count_words(line, counts, inputs);
    if reports > 0 && !line.running {
        line.time = time_range(first_at, last_at, context);
    }
}

/// The line's words: what it holds, in counts.
fn count_words(line: &mut QuietStretch, counts: Counts, inputs: &Inputs) {
    let tools = counts.tools + counts.held.iter().map(|(_, calls)| calls).sum::<usize>();
    // A running line says its calls at its right end (`QuietStretch::calls`).
    let tools = if line.running { 0 } else { tools };
    let mut parts: Vec<String> = Vec::new();
    if counts.reports > 0 {
        parts.push(if inputs.coordinator {
            plural(counts.reports, "report", "reports")
        } else {
            plural(counts.reports, "message received", "messages received")
        });
    }
    if counts.sent > 0 {
        parts.push(plural(counts.sent, "message sent", "messages sent"));
    }
    if tools > 0 {
        parts.push(plural(tools, "tool call", "tool calls"));
    }
    if !counts.files.is_empty() {
        parts.push(plural(counts.files.len(), "file edited", "files edited"));
    }
    if counts.finished > 0 {
        parts.push(plural(counts.finished, "item finished", "items finished"));
    }
    if counts.items > counts.finished {
        let updated = counts.items - counts.finished;
        parts.push(plural(updated, "item updated", "items updated"));
    }
    // Compactions alone, between two things the user reads.
    if parts.is_empty() && counts.worked.is_none() && !line.running && counts.compactions > 0 {
        line.text = match counts.compactions {
            1 => "Compacted".to_string(),
            many => format!("Compacted {many} times"),
        };
        line.open_text = line.text.clone();
        line.hidden = line.tail.is_none();
        return;
    }
    let joined = parts.join(" \u{b7} ");
    line.open_text = if line.running {
        "Working".to_string()
    } else if counts.reports == 0 && counts.worked.is_some() {
        if let Some(heading) = counts.previous_turn {
            heading.to_string()
        } else {
            let (started, ended) = counts.worked.unwrap_or_default();
            crate::transcript::turns::worked_duration_label(started, ended)
        }
    } else if counts.reports > 0 {
        if inputs.coordinator {
            "Reports".to_string()
        } else {
            "Messages received".to_string()
        }
    } else {
        "Worked".to_string()
    };
    line.text = if line.running {
        if joined.is_empty() {
            "Working".to_string()
        } else {
            format!("Working \u{b7} {joined}")
        }
    } else if counts.reports == 0 && counts.worked.is_some() {
        let lead = if let Some(heading) = counts.previous_turn {
            heading.to_string()
        } else {
            let (started, ended) = counts.worked.unwrap_or_default();
            crate::transcript::turns::worked_duration_label(started, ended)
        };
        if joined.is_empty() {
            lead
        } else {
            format!("{lead} \u{b7} {joined}")
        }
    } else if joined.is_empty() {
        "Worked".to_string()
    } else {
        joined
    };
}

/// The longest thought a running line carries. The renderers cut it to the width there is; this
/// only keeps an agent that thinks in one long paragraph from sending all of it at every step.
const THOUGHT_MOST: usize = 240;

/// The running line's words: "Working \u{b7} " and the agent's newest thought, on one line. Until it
/// had one, the reports and messages it counted stand there ([`count_words`]).
///
/// CDXC:SessionChat 2026-12-28 DECISION:
/// User, picking Q3332 A on the page "The working section while an agent runs", "One line that says what the agent is thinking": "put the number of calls so far on the right but subtle ... make sure we take care of long thinking lines case". So while the agent works the turn is one shut line, "Working" and its newest thought, and the number of calls so far stands at the right end in the small muted type (`QuietStretch::calls`). A long thought is cut with an ellipsis before the number: the line never wraps and never pushes the number out. A click opens every step, and what waits on the user stays in view under it. Expand the last turn in Quiet View now starts off and still shows every step for whoever turns it on. Supersedes the 2026-11-29 option A line that counts up ("Working \u{b7} 3 reports \u{b7} 1 message sent \u{b7} 3 tool calls so far") and Q2776's (2026-11-13) "on".
fn running_words(line: &mut QuietStretch, items: &[&TranscriptItem]) {
    if let Some(thought) = newest_thought(&items[line.start..line.end]) {
        line.text = format!("Working \u{b7} {thought}");
    }
}

/// The newest thought of the turn that is running, as its own row's line says it: the finished
/// lines of the one being written, else the one before it. A turn before this one has none to give.
fn newest_thought(items: &[&TranscriptItem]) -> Option<String> {
    for item in items.iter().rev() {
        let TranscriptItem::Message { message } = item else {
            return None;
        };
        if message["role"] == "user" {
            return None;
        }
        let thought = ["thinkingCard", "thinkingRow"].iter().find_map(|field| {
            message[*field]["preview"]
                .as_str()
                .filter(|line| !line.trim().is_empty())
        });
        // A live thought with no finished line yet has a `thinkingRow` cut mid-word.
        let writing =
            message["thinkingCard"]["live"] == true && message["thinkingCard"]["preview"] == "";
        if let Some(thought) = thought.filter(|_| !writing) {
            return Some(clip(thought, THOUGHT_MOST));
        }
    }
    None
}

/// "1:08 AM", or "1:08 to 1:09 AM" when the line spans two times.
fn time_range(first: Option<i64>, last: Option<i64>, context: &ChatContext) -> String {
    let label = |at: i64| {
        crate::transcript::message_time::message_time(Some(at), context)["label"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let (from, to) = (label(first), label(last));
    if from == to || from.is_empty() {
        return to;
    }
    for suffix in [" AM", " PM"] {
        if let (Some(from), true) = (from.strip_suffix(suffix), to.ends_with(suffix)) {
            if !from.contains(' ') {
                return format!("{from} to {to}");
            }
        }
    }
    format!("{from} to {to}")
}

/// The rows Find leaves out: those of each line the reader has not opened, but the row whose
/// reply or pages stay in view after it (`extras::transcript_search` searches only what the reader
/// can see).
pub fn closed_rows(
    state: &ChatState,
    context: &ChatContext,
    folds: &crate::extras::transcript_search::SearchFolds,
) -> Vec<std::ops::Range<usize>> {
    let until = folds.replies.as_ref().map(|replies| replies.until);
    let agents_until = agents_until(state, until);
    if !state.transcript_view.quiet_view_on && agents_until.is_none() {
        return Vec::new();
    }
    let approvals = crate::extras::relayed_approvals::project(state, context);
    let items = crate::transcript::rows::rows_shared(state, context);
    let inputs = Inputs::of(state, &approvals, Vec::new(), agents_until);
    stretches(items.iter(), &inputs, context)
        .0
        .into_iter()
        .filter(|line| line.empty || !folds.open(&line.key, line.open))
        .map(|line| {
            let end = match &line.tail {
                Some(tail) => tail.row,
                None => line.end,
            };
            line.start..end
        })
        .filter(|rows| !rows.is_empty())
        .collect()
}

#[cfg(test)]
mod v2_quiet_tests {
    use super::*;
    use serde_json::json;

    fn v2_inputs() -> Inputs {
        Inputs {
            coordinator: true,
            coordinator_v2: true,
            worker: false,
            working: false,
            waits: false,
            expand_last: false,
            bubbles: false,
            all_open: false,
            quiet_style: false,
            approvals: BTreeSet::new(),
            cards: Vec::new(),
            agents_until: None,
        }
    }

    #[test]
    fn v2_quiet_view_keeps_failures_and_mid_sentence_questions_visible() {
        let inputs = v2_inputs();
        let msg = |text: &str| json!({ "id": "m1", "role": "assistant", "text": text });

        // Routine internal-wake narration still folds quietly.
        assert!(is_quiet_coordinator_ack(&msg("ok"), &inputs, true));
        assert!(is_quiet_coordinator_ack(
            &msg("Updated W12 and started the follow-up thread."),
            &inputs,
            true
        ));

        // Failure/stop notices and questions anywhere in the text stay visible.
        assert!(!is_quiet_coordinator_ack(
            &msg("The release failed on Windows, I stopped it."),
            &inputs,
            true
        ));
        assert!(!is_quiet_coordinator_ack(
            &msg("Shall I merge? I'd wait."),
            &inputs,
            true
        ));
        assert!(!is_quiet_coordinator_ack(
            &msg("I did not merge it yet."),
            &inputs,
            true
        ));
        assert!(!is_quiet_coordinator_ack(
            &msg("Blocked waiting on credentials."),
            &inputs,
            true
        ));
        // Curly apostrophe contractions stay visible too.
        assert!(!is_quiet_coordinator_ack(
            &msg("I can\u{2019}t merge this yet."),
            &inputs,
            true
        ));
        assert!(!is_quiet_coordinator_ack(
            &msg("It couldn\u{2019}t build on Windows."),
            &inputs,
            true
        ));
    }
}
