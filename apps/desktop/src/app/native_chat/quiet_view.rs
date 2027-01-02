//! Quiet View's lines (gx-chat-core `transcript/quiet_view.rs`, where the user's decision is): the
//! core names, by row, what each quiet line holds (`quietView.stretches`); this draws the line in
//! the first row's place, nothing for the other rows while it is shut, and, opened, every row as the
//! full view draws it on a thin rail under the line. What stays in view of the row that ends a line
//! (its reply, pages, answers, approvals and messages that were not sent) is drawn after it, open or
//! shut.

use super::completed_work_row::{WorkTail, spaced_tail};
use super::quiet_work::{QuietSegment, line_icon, styled_segments};
use super::{appearance::ChatAppearance, state::NativeChatView};
use ghostex_gx_chat_core::transcript::quiet_view::{
    QuietAnswers, QuietStretch, QuietTail, QuietTurnLook, QuietTurnTail,
};
use ghostex_gx_chat_core::{ProjectedMessage, TranscriptItem};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The lines of one snapshot, indexed by row.
#[derive(Default)]
pub(super) struct QuietLines {
    pub(super) lines: Vec<QuietStretch>,
    /// The line each row belongs to.
    rows: HashMap<usize, usize>,
    /// The work item lines' own line drawn at the end of a reply's row.
    after: HashMap<usize, usize>,
    /// The work item lines the lines hold, which the replies no longer draw.
    cards: HashSet<String>,
    /// How each finished turn row an opened line holds draws, by row (gx-chat-core
    /// `QuietTurnLook`).
    turns: HashMap<usize, QuietTurnLook>,
    /// The answers cards drawn shut as a line of their own, by row id (`<turn id>#questions` for a
    /// turn's answered questions).
    answers: HashMap<String, QuietAnswers>,
    /// The heading over the first row of each day, in a coordinator's chat.
    days: HashMap<usize, String>,
}

/// A day's heading, in the middle of the chat's column.
pub(super) fn day_heading(day: String, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .w_full()
        .text_center()
        .text_size(px(12.0 * s))
        .line_height(px(18.0 * s))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(day)
        .into_any_element()
}

/// The empty space the row above a quiet line ends with: a message's time line has some, a card a
/// thread sent and a day's heading have none.
fn slack_above(above: Option<&TranscriptItem>, day: bool) -> f32 {
    match above {
        _ if day => 0.0,
        Some(TranscriptItem::Message { message })
            if message["delivered"]["card"].is_object()
                || message["suppressed"]["subject"] == "compaction" =>
        {
            0.0
        }
        _ => TIME_ROW_SLACK,
    }
}

impl QuietLines {
    fn of(snapshot: &Value) -> Self {
        let quiet_view = &snapshot["quietView"];
        let lines: Vec<QuietStretch> = quiet_view
            .get("stretches")
            .filter(|value| value.is_array())
            .and_then(|value| serde::Deserialize::deserialize(value).ok())
            .unwrap_or_default();
        let answers: Vec<QuietAnswers> = quiet_view
            .get("answers")
            .filter(|value| value.is_array())
            .and_then(|value| serde::Deserialize::deserialize(value).ok())
            .unwrap_or_default();
        let answers = answers
            .into_iter()
            .map(|card| (card.id.clone(), card))
            .collect();
        let days = quiet_view["days"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|day| {
                let row = day["row"].as_u64()? as usize;
                Some((row, day["text"].as_str()?.to_string()))
            })
            .collect();
        let mut rows = HashMap::new();
        let mut after = HashMap::new();
        let mut cards = HashSet::new();
        let mut turns = HashMap::new();
        for (at, line) in lines.iter().enumerate() {
            for row in line.start..line.end {
                rows.insert(row, at);
            }
            if let Some(row) = line.after {
                after.insert(row, at);
            }
            cards.extend(line.cards.iter().cloned());
            for look in &line.turns {
                turns.insert(look.row, look.clone());
            }
        }
        Self {
            lines,
            rows,
            after,
            cards,
            turns,
            answers,
            days,
        }
    }
}

/// The space between a shut line and the reply that ends it.
const LINE_TO_REPLY: f32 = 8.0;

/// The empty space under the time in a message's time line: the line is as tall as its 24px ⋯ button
/// and the time's 12px type sits in its middle, so the space a reader sees above a quiet line
/// starts that much higher than the line's own gap.
const TIME_ROW_SLACK: f32 = 6.0;

/// The space above the first letters of a message's text: its line height less its type size,
/// halved.
const REPLY_LEADING: f32 =
    (super::chat_text_look::PROSE_LINE_HEIGHT - super::chat_text_look::PROSE_SIZE) / 2.0;

/// The space above what a row draws first: a reply's or another message's words start their line's
/// leading down; a bubble, a card or a quiet line (whose own leading `balanced_line` accounts for on
/// both sides) starts at its edge.
fn top_leading(item: Option<&TranscriptItem>) -> f32 {
    match item {
        Some(TranscriptItem::Message { message }) if message["role"] == "assistant" => {
            REPLY_LEADING
        }
        _ => 0.0,
    }
}

/// `line` moved `shift` (unscaled; up when negative) without changing any row's height, so the
/// space a reader sees above and below a quiet line comes out the same, from the time line of the
/// row above (`TIME_ROW_SLACK`) to the first letters of what follows (`top_leading`), whatever
/// that is: its reply, your next message, another fold, the end of the chat.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User, of a folded "Previous turn · …" line: "space above is bigger than space below this previous turns line please fix", then "just increase space below and reduce it above pls". The line moves toward the larger gap until both are equal; the space it takes, and so every row's height, stays the same, so nothing else in the chat moves.
fn balanced_line(line: AnyElement, shift: f32, p: &ChatAppearance) -> AnyElement {
    if shift == 0.0 {
        return line;
    }
    div()
        .relative()
        .top(px(shift * p.scale))
        .child(line)
        .into_any_element()
}

/// Where a row stands among the lines.
#[derive(Clone, Copy)]
pub(super) struct QuietPlace {
    /// The line the row is one of.
    line: Option<usize>,
    /// The line of work item lines drawn after the row.
    after: Option<usize>,
}

/// The space between the rows on an opened line's rail, between two parts of one row (its work
/// cards and the row) and between one row and the next alike.
///
/// CDXC:SessionChat 2026-11-12 DECISION:
/// User, of an opened "1 report · 1 tool call · 1 item updated" line whose message row sat a row gap above the next row but 8px below the work card: "gap is different, please fix (make it like the small one, not the larger one)". Every gap on the rail is this 8px, on the desktop and the phone (`QuietRow` in apps/mobile/app/src/chat/native/transcript/quietView.tsx).
/// CDXC:SessionChat 2026-11-12 DECISION: User, of an opened "3 items updated" line whose "Work item finished" cards sat a row gap apart while an opened "1 report · 1 tool call" line's cards sat close: the gap between stacked cards in an opened line is "ALWAYS small". The work item cards on the rail are this 8px apart too, not the row gap one-line cards keep elsewhere (`work_card_stack`; the phone's `WorkCardStack` gets the same `gap`).
/// CDXC:SessionChat 2026-12-05 DECISION: User, picking C1 "slim" for the cards under "Working" (the decision on `SingleLineCard::shell`, cards.rs): the items sit 4px apart instead of about 9px. Every gap on the rail stays this one value, now 4px, superseding the 8px above; the phone's `QuietRow` and `WorkCardStack` match.
const RAIL_ROW_GAP: f32 = 4.0;

/// `item` without what of it stays in view after its line.
/// Whether a workflow card id is an Antigravity helpers card's (the core's `is_helpers_card_id`).
fn is_helpers_card_id(id: &Value) -> bool {
    ghostex_gx_chat_core::transcript::workflow_card::is_helpers_card_id(id)
}

fn fold_part(item: &TranscriptItem, tail: &QuietTail) -> TranscriptItem {
    let mut item = item.clone();
    let trim = |turn: &QuietTurnTail,
                artifacts: &mut Vec<ProjectedMessage>,
                questions: &mut Vec<Value>,
                plans: &mut Vec<Value>,
                workflows: &mut Vec<Value>,
                sent: &mut Vec<Value>,
                reply: &mut Option<ProjectedMessage>| {
        artifacts.retain(|row| {
            !row["id"]
                .as_str()
                .is_some_and(|id| turn.artifacts.iter().any(|kept| kept == id))
        });
        if turn.questions {
            questions.clear();
        }
        if turn.plans {
            plans.clear();
        }
        // Antigravity's helpers cards stay in view after the line (the core's `helpers`).
        if turn.helpers {
            workflows.retain(|id| !is_helpers_card_id(id));
        }
        let mut at = 0usize;
        sent.retain(|_| {
            let keep = !turn.sends.contains(&at);
            at += 1;
            keep
        });
        if turn.reply {
            *reply = None;
        }
    };
    match &mut item {
        TranscriptItem::CompletedWork {
            artifacts,
            questions,
            plans,
            workflows,
            sent_messages,
            final_message,
            ..
        } => {
            for turn in &tail.turns {
                trim(
                    turn,
                    artifacts,
                    questions,
                    plans,
                    workflows,
                    sent_messages,
                    final_message,
                );
            }
        }
        TranscriptItem::GroupedWork { turns, .. } => {
            for turn in &tail.turns {
                if let Some(grouped) = turns.get_mut(turn.turn) {
                    trim(
                        turn,
                        &mut grouped.artifacts,
                        &mut grouped.questions,
                        &mut grouped.plans,
                        &mut grouped.workflows,
                        &mut grouped.sent_messages,
                        &mut grouped.final_message,
                    );
                }
            }
        }
        _ => {}
    }
    item
}

/// What one turn of `item` keeps in view: (its `work:` key, rows, questions, plans, unsent,
/// reply, helpers cards).
type KeptTurn = (
    String,
    Vec<ProjectedMessage>,
    Vec<Value>,
    Vec<Value>,
    Vec<Value>,
    Option<ProjectedMessage>,
    Vec<Value>,
);

fn kept_parts(item: &TranscriptItem, tail: &QuietTail) -> Vec<KeptTurn> {
    let take = |turn: &QuietTurnTail,
                id: &str,
                artifacts: &[ProjectedMessage],
                questions: &[Value],
                plans: &[Value],
                workflows: &[Value],
                sent: &[Value],
                reply: &Option<ProjectedMessage>| {
        (
            format!("work:{id}"),
            artifacts
                .iter()
                .filter(|row| {
                    row["id"]
                        .as_str()
                        .is_some_and(|id| turn.artifacts.iter().any(|kept| kept == id))
                })
                .cloned()
                .collect(),
            if turn.questions {
                questions.to_vec()
            } else {
                Vec::new()
            },
            if turn.plans {
                plans.to_vec()
            } else {
                Vec::new()
            },
            turn.sends
                .iter()
                .filter_map(|at| sent.get(*at).cloned())
                .collect(),
            reply.clone().filter(|_| turn.reply),
            if turn.helpers {
                workflows
                    .iter()
                    .filter(|id| is_helpers_card_id(id))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            },
        )
    };
    match item {
        TranscriptItem::CompletedWork {
            id,
            artifacts,
            questions,
            plans,
            workflows,
            sent_messages,
            final_message,
            ..
        } => tail
            .turns
            .iter()
            .map(|turn| {
                take(
                    turn,
                    id,
                    artifacts,
                    questions,
                    plans,
                    workflows,
                    sent_messages,
                    final_message,
                )
            })
            .collect(),
        TranscriptItem::GroupedWork { turns, .. } => tail
            .turns
            .iter()
            .filter_map(|turn| {
                let grouped = turns.get(turn.turn)?;
                Some(take(
                    turn,
                    &grouped.id,
                    &grouped.artifacts,
                    &grouped.questions,
                    &grouped.plans,
                    &grouped.workflows,
                    &grouped.sent_messages,
                    &grouped.final_message,
                ))
            })
            .collect(),
        _ => Vec::new(),
    }
}

impl NativeChatView {
    /// The current snapshot's lines, read once per snapshot.
    pub(super) fn quiet_lines(&self) -> Rc<QuietLines> {
        // CDXC:SessionChat 2026-11-11 WHY: keyed by the snapshot it was read from, held weakly
        // (as message_actions.rs `is_final_reply`): a bare address can be taken by a later
        // snapshot once the old one is freed (off the main thread since 2026-11-10, state.rs
        // `drop_off_main_thread`), and would then hand back the old snapshot's lines.
        let current = std::sync::Arc::as_ptr(&self.snapshot);
        let mut cache = self.quiet_lines_cache.borrow_mut();
        if let Some((built_from, lines)) = cache.as_ref()
            && built_from.as_ptr() == current
        {
            return Rc::clone(lines);
        }
        let lines = Rc::new(QuietLines::of(&self.snapshot));
        *cache = Some((std::sync::Arc::downgrade(&self.snapshot), Rc::clone(&lines)));
        lines
    }

    /// The rail an opened line's rows sit on, as an opened Reduced line's steps do (quiet_work.rs).
    #[allow(clippy::too_many_arguments)]
    fn quiet_rail(
        &self,
        key: &str,
        part: impl Into<String>,
        row: Option<usize>,
        rows: Vec<AnyElement>,
        bottom: f32,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.closing_rail(
            p,
            key.to_string(),
            part,
            row,
            6.0,
            23.0,
            RAIL_ROW_GAP,
            bottom,
            rows,
            cx,
        )
    }

    /// Draws again the rows of every quiet line whose extent changed with this snapshot.
    ///
    /// CDXC:SessionChat 2026-11-20 DECISION:
    /// User, of an opened "Reports" group: the rail down its left was two pieces with a gap between, and the lower piece did not close the group when clicked. Each row of an opened line draws its own piece of the rail, and a row that is not the line's last carries it on through the gap below (`quiet_row_bottom`, `rail`'s `bottom`). Whether a row is the last one is in the snapshot's `quietView`, not in the row's own item, so when a report or a turn joined a line that was drawn open, the core's splice only held the new rows; the row that used to end the line was not in it, and the list kept it as drawn (the desktop's list holds rows whose item did not change, as `remeasure_on_look_change` and `rowDetails` also have to answer for), so its piece of the rail stopped at its last card with the row gap under it. The web build lays every row out each frame, so it never showed this. The rows of a line whose first row, end, tail or work item lines changed are measured and drawn again, the same way a change of the chat look is.
    ///
    /// CDXC:SessionChat 2026-11-26 WHY:
    /// Profiled on the user's Mac: on an 8,307-message chat the UI thread froze 4 to 10 seconds per burst of updates, once 41.5s, inside this function. It deserialized both snapshots' stretches on every frame and compared them with `contains` scans, O(N^2) in the number of lines, even when nothing changed. It now reads the JSON in place, matches lines by key (O(N)), and `pump` calls it once per drained batch against the snapshot drawn before it, not once per frame.
    pub(super) fn remeasure_changed_quiet_rows(&mut self, before: &Value) {
        self.remeasure_joined_bubbles();
        fn stretches(snapshot: &Value) -> &[Value] {
            snapshot["quietView"]["stretches"]
                .as_array()
                .map_or(&[], Vec::as_slice)
        }
        fn key(line: &Value) -> &str {
            line["key"].as_str().unwrap_or_default()
        }
        fn index(line: &Value, field: &str) -> Option<usize> {
            line[field].as_u64().map(|at| at as usize)
        }
        // Held so the lines can be read while the rail's state changes.
        let snapshot = std::sync::Arc::clone(&self.snapshot);
        let (old, new) = (stretches(before), stretches(&snapshot));
        // The rail of a line that is gone or shut forgets its hover and press.
        let open: HashSet<&str> = new
            .iter()
            .filter(|next| {
                next["empty"] != true
                    && (self.is_expanded(key(next), next["open"] == true)
                        || self.held_quiet_lines.contains(key(next)))
            })
            .map(key)
            .collect();
        for line in old {
            if !open.contains(key(line)) {
                self.closing_rail.clear_key(key(line));
            }
        }
        // The days' headings that came, went, moved or read differently ("Today" at midnight).
        fn days(snapshot: &Value) -> &[Value] {
            snapshot["quietView"]["days"]
                .as_array()
                .map_or(&[], Vec::as_slice)
        }
        let (old_days, new_days) = (days(before), days(&snapshot));
        if old == new && old_days == new_days {
            return;
        }
        // The lines in only one of the two snapshots, matched by key; a key held twice keeps
        // every line under it.
        fn by_key(lines: &[Value]) -> HashMap<&str, Vec<&Value>> {
            let mut map: HashMap<&str, Vec<&Value>> = HashMap::with_capacity(lines.len());
            for line in lines {
                map.entry(key(line)).or_default().push(line);
            }
            map
        }
        let (old_by_key, new_by_key) = (by_key(old), by_key(new));
        let missing_from = |lines: &HashMap<&str, Vec<&Value>>, line: &Value| {
            !lines
                .get(key(line))
                .is_some_and(|same| same.iter().any(|other| *other == line))
        };
        let count = self.list.item_count();
        let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
        for day in old_days
            .iter()
            .filter(|day| !new_days.contains(day))
            .chain(new_days.iter().filter(|day| !old_days.contains(day)))
        {
            if let Some(row) = index(day, "row").filter(|row| *row < count) {
                spans.push(row..row + 1);
            }
        }
        for line in old
            .iter()
            .filter(|line| missing_from(&new_by_key, line))
            .chain(new.iter().filter(|line| missing_from(&old_by_key, line)))
        {
            let (Some(line_start), Some(line_end)) = (index(line, "start"), index(line, "end"))
            else {
                continue;
            };
            let after = index(line, "after");
            let start = line_start.min(after.unwrap_or(line_start)).min(count);
            let end = line_end.max(after.map_or(0, |after| after + 1)).min(count);
            if start < end {
                spans.push(start..end);
            }
        }
        if spans.is_empty() {
            return;
        }
        spans.sort_unstable_by_key(|span| (span.start, span.end));
        let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(spans.len());
        for span in spans {
            if let Some(prev) = merged.last_mut()
                && span.start <= prev.end
            {
                prev.end = prev.end.max(span.end);
            } else {
                merged.push(span);
            }
        }
        for span in merged {
            self.list.remeasure_items(span);
        }
    }

    /// The main-list row span of quiet stretch `key` (`start..end`, including any `after` row),
    /// or `None` when `key` is not a quiet stretch in the current snapshot.
    pub(super) fn quiet_stretch_span(&self, key: &str) -> Option<std::ops::Range<usize>> {
        let lines = self.quiet_lines();
        let line = lines.lines.iter().find(|line| line.key == key)?;
        let start = line.start.min(line.after.unwrap_or(line.start));
        let end = line.end.max(line.after.map_or(0, |after| after + 1));
        (start < end).then_some(start..end)
    }

    /// The heading over row `index`, the first of its day.
    pub(super) fn quiet_day(&self, index: usize) -> Option<String> {
        self.quiet_lines().days.get(&index).cloned()
    }

    /// Whether a work item line under a reply moved into a quiet line.
    pub(super) fn quiet_holds_card(&self, card: &Value) -> bool {
        card["key"]
            .as_str()
            .is_some_and(|key| self.quiet_lines().cards.contains(key))
    }

    /// Where row `index` stands among the lines, `None` for a row they leave alone.
    pub(super) fn quiet_row(&self, index: usize) -> Option<QuietPlace> {
        let lines = self.quiet_lines();
        let place = QuietPlace {
            line: lines.rows.get(&index).copied(),
            after: lines.after.get(&index).copied(),
        };
        (place.line.is_some() || place.after.is_some()).then_some(place)
    }

    fn quiet_open(&self, line: &QuietStretch) -> bool {
        !line.empty
            && (self.is_expanded(&line.key, line.open)
                || self.held_quiet_lines.contains(line.key.as_str()))
    }

    /// The running line's key while it is shut and nothing in the chat follows it.
    pub(super) fn running_line_at_end(&self) -> Option<String> {
        let lines = self.quiet_lines();
        let line = &lines.lines[*lines.rows.get(&self.items.len().checked_sub(1)?)?];
        let last = line.running && !line.hidden && line.tail.is_none() && line.kept.is_empty();
        (last && !self.quiet_open(line)).then(|| line.key.clone())
    }

    /// Whether row `index` is inside a shut line and nothing of it stays in view.
    pub(super) fn quiet_draws_nothing(&self, index: usize) -> bool {
        let lines = self.quiet_lines();
        lines.rows.get(&index).is_some_and(|at| {
            let line = &lines.lines[*at];
            (index != line.start || line.hidden)
                && line.tail_at(index).is_none()
                && !self.quiet_open(line)
        })
    }

    /// Whether what row `index` ends with is in view: all of it, or what a line keeps of it.
    pub(super) fn quiet_row_shows_its_end(&self, index: usize) -> bool {
        let lines = self.quiet_lines();
        !lines.after.contains_key(&index)
            && (lines.rows.get(&index)).is_none_or(|at| lines.lines[*at].tail_at(index).is_some())
    }

    /// The gap row `index` keeps below it when a line changes it (transcript.rs): none on an opened
    /// line's rail, which runs on to the next row; a shut line's own small gap above the reply that
    /// ends it.
    pub(super) fn quiet_row_bottom(&self, index: usize, p: &ChatAppearance) -> Option<f32> {
        let lines = self.quiet_lines();
        let line = &lines.lines[*lines.rows.get(&index)?];
        let tail_row = line.tail.as_ref().map(|tail| tail.row);
        if self.quiet_open(line) || self.disclosure_moving(&line.key) {
            (line.tail_at(index).is_none() && index + 1 < line.end).then_some(0.0)
        } else {
            (index == line.start && tail_row.is_some_and(|row| row > index))
                .then(|| LINE_TO_REPLY * p.scale)
        }
    }

    /// Row `index` under Quiet View, or `None` when a shut line draws nothing for it.
    pub(super) fn quiet_row_content(
        &mut self,
        items: &[TranscriptItem],
        index: usize,
        place: QuietPlace,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let lines = self.quiet_lines();
        let item = &items[index];
        let next = items.get(index + 1);
        let mut parts: Vec<(AnyElement, f32)> = Vec::new();
        match place.line.map(|at| &lines.lines[at]) {
            None => parts.push((self.item_content(item, next, true, p, window, cx), 0.0)),
            Some(line) => {
                let open = self.quiet_open(line);
                // CDXC:SessionChat 2026-11-12 DECISION: User, of an opened Quiet View line and the
                // "2 tool calls" card under it: "make expand / collapse of this and all similar
                // ones animate please". The line's rows ease open and shut with the chat's one
                // fold motion (disclosure_motion.rs), each row's part clipped to the same frame.
                let frame = self.disclosure_frame(&line.key, open, cx);
                let shown = open || frame.is_some();
                if index == line.start && (shown || !line.hidden) {
                    // Midway between the time line of the row above and what follows the line: its
                    // reply, or the next row (`balanced_line`).
                    let below = if line.tail.is_some() {
                        LINE_TO_REPLY + REPLY_LEADING
                    } else {
                        p.row_gap() + top_leading(items.get(line.end))
                    };
                    let above = slack_above(
                        index.checked_sub(1).and_then(|above| items.get(above)),
                        lines.days.contains_key(&index),
                    );
                    let shift = (below - (above + p.row_gap())) / 2.0;
                    // Opening it reads back the rows of the turns it draws straight on its rail
                    // (gx-chat-core `QuietStretch::loads`); serialized lazily on click inside
                    // `toggle_quiet_line` so scrolling never allocates `loadWork` JSON per row.
                    let drawn = self.quiet_view_line(line, open, Vec::new(), p, cx);
                    parts.push((balanced_line(drawn, shift, p), 0.0));
                }
                let tail = line.tail_at(index);
                // A bubble the line goes on past is a row of its own, off the rail.
                let bubble = tail.is_some_and(|tail| tail.turns.is_empty());
                if bubble {
                    parts.push((self.item_content(item, next, true, p, window, cx), 0.0));
                }
                if shown && !bubble {
                    let mut nested: Vec<AnyElement> = Vec::new();
                    if index == line.start {
                        let cards = self.quiet_cards(line);
                        if let Some(stack) =
                            self.work_card_stack(&cards, Some(RAIL_ROW_GAP * s), p, cx)
                        {
                            nested.push(stack);
                        }
                    }
                    self.quiet_boxed = true;
                    self.quiet_working = line.running;
                    self.quiet_turn = lines.turns.get(&index).cloned();
                    let content = match tail {
                        Some(tail) => {
                            let folded = fold_part(item, tail);
                            self.item_content(&folded, next, true, p, window, cx)
                        }
                        None => self.item_content(item, next, true, p, window, cx),
                    };
                    self.quiet_boxed = false;
                    self.quiet_working = false;
                    self.quiet_turn = None;
                    nested.push(content);
                    // The rail runs on to the next row of the line, as far below as its parts sit
                    // apart.
                    let bottom = if tail.is_none() && index + 1 < line.end {
                        RAIL_ROW_GAP
                    } else {
                        0.0
                    };
                    let gap = if index == line.start { 4.0 } else { 0.0 };
                    let drawn = self.quiet_rail(
                        &line.key,
                        index.to_string(),
                        Some(index),
                        nested,
                        bottom,
                        p,
                        cx,
                    );
                    let ends = tail.is_some() || index + 1 >= line.end;
                    let drawn = self.disclosure_part_motion(
                        &line.key,
                        &index.to_string(),
                        frame,
                        gap * s,
                        drawn,
                        ends,
                    );
                    parts.push((drawn, gap));
                }
                if let Some(tail) = tail.filter(|_| !bubble) {
                    let kept = kept_parts(item, tail);
                    let mut drawn: Vec<(AnyElement, bool)> = Vec::new();
                    self.hide_file_changes = true;
                    for (key, artifacts, questions, plans, sent, reply, helpers) in &kept {
                        // The turn's answered questions are drawn shut as a line of their own.
                        let turn = key.strip_prefix("work:").unwrap_or(key);
                        let answers = self
                            .quiet_lines()
                            .answers
                            .get(&format!("{turn}#questions"))
                            .cloned();
                        let questions: &[Value] = match &answers {
                            Some(card) if !questions.is_empty() => {
                                let open = self.is_expanded(&card.key, card.open);
                                let frame = self.disclosure_frame(&card.key, open, cx);
                                let mut part = vec![self.quiet_answers_line(card, open, p, cx)];
                                if (open || frame.is_some())
                                    && let Some(cards) =
                                        self.question_exchange_cards(key, questions, p, cx)
                                {
                                    let cards =
                                        div().pt(px(4.0 * s)).child(cards).into_any_element();
                                    part.push(
                                        self.disclosure_body_motion(&card.key, frame, 0.0, cards),
                                    );
                                }
                                drawn.push((
                                    div()
                                        .flex()
                                        .flex_col()
                                        .w_full()
                                        .children(part)
                                        .into_any_element(),
                                    false,
                                ));
                                &[]
                            }
                            _ => questions,
                        };
                        drawn.extend(self.work_tail_parts(
                            WorkTail {
                                key,
                                artifacts,
                                questions,
                                sent_messages: sent,
                                gbot_cards: &[],
                                workflows: helpers,
                                plans,
                                final_message: reply.as_ref(),
                            },
                            p,
                            window,
                            cx,
                        ));
                    }
                    self.hide_file_changes = false;
                    let gap = if parts.is_empty() {
                        0.0
                    } else if shown {
                        p.row_gap()
                    } else {
                        LINE_TO_REPLY
                    };
                    let mut first = true;
                    for (part, above) in spaced_tail(drawn, false, None, self.card_stack_gap(p), p)
                    {
                        let above = if std::mem::take(&mut first) {
                            gap
                        } else {
                            above
                        };
                        parts.push((part, above));
                    }
                }
            }
        }
        let after = place.after.map(|at| &lines.lines[at]);
        if let Some(line) = after.filter(|line| !line.hidden) {
            let open = self.quiet_open(line);
            // Under its reply's time line, 8px below it and a row gap above the next row: midway
            // between the two.
            let drawn = self.quiet_view_line(line, open, Vec::new(), p, cx);
            let below = p.row_gap() + top_leading(items.get(index + 1));
            let shift = (below - (TIME_ROW_SLACK + LINE_TO_REPLY)) / 2.0;
            parts.push((balanced_line(drawn, shift, p), LINE_TO_REPLY));
            let frame = self.disclosure_frame(&line.key, open, cx);
            if open || frame.is_some() {
                let cards = self.quiet_cards(line);
                if let Some(stack) = self.work_card_stack(&cards, Some(RAIL_ROW_GAP * s), p, cx) {
                    let drawn =
                        self.quiet_rail(&line.key, "after", Some(index), vec![stack], 0.0, p, cx);
                    let drawn = self.disclosure_part_motion(
                        &line.key,
                        "after",
                        frame,
                        4.0 * s,
                        drawn,
                        true,
                    );
                    parts.push((drawn, 4.0));
                }
            }
        }
        if parts.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .children(
                    parts
                        .into_iter()
                        .map(|(part, gap)| div().w_full().min_w_0().pt(px(gap * s)).child(part)),
                )
                .into_any_element(),
        )
    }

    /// "Then · 22s" over a turn an opened line draws straight on its rail after another one
    /// (gx-chat-core `QuietTurnMark`): the count pills' small type in the muted tone, then a
    /// hairline to the column's end.
    pub(super) fn quiet_turn_mark(&self, text: &str, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        let card = &*super::cards::SINGLE_LINE_CARD;
        div()
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(px(8.0 * s))
            .text_size(px(card.pill_text_size() * s))
            .text_color(p.muted)
            .child(div().flex_shrink_0().child(text.to_string()))
            .child(div().flex_1().h(px(s)).bg(card.hairline(p)))
            .into_any_element()
    }

    /// Whether the tool calls drawn now sit in the "Message to" card's shell: in an opened Quiet
    /// View line's rows, but not in a finished turn's log under its "Worked for" card (already a
    /// card) nor as quiet steps.
    pub(super) fn quiet_boxed_here(&self) -> bool {
        self.quiet_boxed && !self.in_work_fold && !self.quiet_steps
    }

    /// Whether the rows drawn now sit directly inside an opened Quiet View Working line (the
    /// running stretch, where thoughts draw as single-line cards like plain tool-call groups).
    pub(super) fn quiet_working_here(&self) -> bool {
        self.quiet_boxed_here() && self.quiet_working
    }

    /// The space between two one-line cards drawn now: the rail's `RAIL_ROW_GAP` in an opened
    /// Quiet View line's rows, the transcript's (`SINGLE_LINE_CARD.stack_gap`) elsewhere.
    ///
    /// CDXC:SessionChat 2026-11-15 WHY: a row's "1 tool call" card with its "Message to" card under it sat a row gap apart on the rail while every other card there sat 8px apart (the user's red arrow: "make the spacing even"); the 2026-11-12 decision on `RAIL_ROW_GAP` covers the cards inside one row too.
    pub(super) fn card_stack_gap(&self, p: &ChatAppearance) -> f32 {
        if self.quiet_boxed {
            RAIL_ROW_GAP
        } else {
            super::cards::SINGLE_LINE_CARD.stack_gap(p)
        }
    }

    /// `SINGLE_LINE_CARD.gap_above` with `card_stack_gap` between two cards: the space above a
    /// part, the rail's gap when it and the part above it are both one-line cards on an opened
    /// Quiet View line.
    pub(super) fn card_gap_above(
        &self,
        above_is_card: bool,
        is_card: bool,
        gap: f32,
        p: &ChatAppearance,
    ) -> f32 {
        if above_is_card && is_card {
            self.card_stack_gap(p)
        } else {
            gap
        }
    }

    /// The work item lines a line holds, as the dock's card JSON.
    /// Borrowed from the snapshot, as every work card stack takes its cards (work_cards/).
    fn quiet_cards(&self, line: &QuietStretch) -> Vec<&Value> {
        if line.cards.is_empty() {
            return Vec::new();
        }
        self.snapshot["workCards"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|card| {
                card["key"]
                    .as_str()
                    .is_some_and(|key| line.cards.iter().any(|held| held == key))
            })
            .collect()
    }

    /// The quiet line itself: an icon (the messages icon on a line reports came in on, else the
    /// clock; the turning loader alone while the turn runs), its counts, its time,
    /// and the chevron that shows on hover or while it is open.
    fn quiet_view_line(
        &self,
        line: &QuietStretch,
        open: bool,
        actions: Vec<Value>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        // One mark: a finished line its own 13px icon, a running line its turning loader.
        //
        // CDXC:SessionChat 2026-11-12 DECISION: User, of "Working · 1 message sent · 3 tool calls so
        // far": "Show just the spinner not spinner + icon."; then, of finished lines ("1 item
        // updated", "You answered …", "Worked for 19s · …"): "remove check mark from all these no
        // need". Quiet View lines never fail, so no mark is lost. The phone does the same
        // (quietView.tsx).
        let lead = if !line.time.is_empty() {
            "titlebar/messages.svg"
        } else {
            "titlebar/clock.svg"
        };
        let icons = if line.running {
            // The chat's one sign of life: on this line while it is the chat's last, else on the
            // status row under it (status_row.rs).
            if !open && self.running_line_carries_status(&line.key) {
                vec![self.status_mark(&format!("{}:mark", line.key), p, cx.reduce_motion())]
            } else {
                vec![line_icon("titlebar/clock.svg", 13.0, p)]
            }
        } else {
            vec![line_icon(lead, 13.0, p)]
        };
        // An open line drops its counts: its rows show them (gx-chat-core `quiet_view.rs`,
        // CDXC:SessionChat 2026-11-13).
        let text = if open && !line.open_text.is_empty() {
            line.open_text.clone()
        } else {
            line.text.clone()
        };
        let mut segments: Vec<QuietSegment> = vec![(text, None)];
        if !line.time.is_empty() {
            segments.push((format!("\u{2002}{}", line.time), None));
        }
        let mut spoken = segments
            .iter()
            .map(|(piece, _)| piece.as_str())
            .collect::<String>();
        if !open && !line.calls.is_empty() {
            spoken = format!("{spoken}, {}", line.calls);
        }
        // The running turn's calls so far, small and muted at the column's right end: the words are
        // cut before them (gx-chat-core `running_words`, CDXC:SessionChat 2026-12-28).
        let calls = (!open && !line.calls.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .ml_auto()
                .pl(px(10.0 * p.scale))
                .text_size(px(super::cards::SINGLE_LINE_CARD.pill_text_size() * p.scale))
                .text_color(p.quiet_dim())
                .child(line.calls.clone())
                .into_any_element()
        });
        self.quiet_line_with(
            line.key.clone(),
            spoken,
            icons,
            styled_segments(segments),
            open,
            !line.empty,
            line.arrow,
            line.open_inner.clone(),
            actions,
            calls.into_iter().collect(),
            p,
            cx,
        )
    }

    /// The answers card `card` stands for, under Quiet View, when the row `id` is one.
    pub(super) fn quiet_answers(&self, id: &str) -> Option<QuietAnswers> {
        self.quiet_lines().answers.get(id).cloned()
    }

    /// An answers card drawn shut as its own line (gx-chat-core `transcript/quiet_view.rs`
    /// `QuietAnswers` has the user's words): the question card's icon, "You answered “…”" and its count,
    /// the chevron and, for a page, the button that opens it again; opened, the card follows it.
    pub(super) fn quiet_answers_line(
        &self,
        card: &QuietAnswers,
        open: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut segments: Vec<QuietSegment> = vec![(card.text.clone(), None)];
        if !card.count.is_empty() {
            segments.push((format!(" \u{b7} {}", card.count), None));
        }
        let spoken = segments
            .iter()
            .map(|(piece, _)| piece.as_str())
            .collect::<String>();
        let icon = if card.outside {
            let green = super::page_answers::answered_color(p);
            gpui::svg()
                .path("titlebar/user.svg")
                .size(px(13.0 * p.scale))
                .flex_shrink_0()
                .text_color(green)
                .into_any_element()
        } else {
            line_icon("titlebar/chat-card-checklist.svg", 13.0, p)
        };
        let open_page = card
            .page
            .is_object()
            .then(|| self.answers_open_page(&card.page, &card.key, true, p, cx));
        self.quiet_line_with(
            card.key.clone(),
            spoken,
            // The question card's own icon (or emerald user mark for outside shared-link answers).
            vec![icon],
            styled_segments(segments),
            open,
            true,
            false,
            None,
            Vec::new(),
            open_page.into_iter().collect(),
            p,
            cx,
        )
    }
}
