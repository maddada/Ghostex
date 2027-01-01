//! What an opened Quiet View line would show (`quiet_view.rs`): whether the line holds anything at
//! all, and which of its finished turns do. A line with nothing inside never opens.
//!
//! CDXC:SessionChat 2026-12-23 DECISION: User, of an opened "Worked for 2s" line with a second "Worked for 2s" bar and nothing else inside it: "wtf is this why we show this twice?". A turn's time is said once: a line with nothing to show inside (no calls, no thoughts, no notes, no folded cards) has no arrow and does not open, not even in Detailed view (`QuietStretch::empty`), and a turn whose calls cannot title its card puts its rows straight on the line's rail instead of behind a card that repeats the line's time (`quiet_view::turn_looks`). Extends the 2026-11-14 decision on `QuietTurnLook`.

use serde_json::Value;

use crate::document::{GroupedTurn, ProjectedMessage, TranscriptItem};
use crate::transcript::quiet_view::{QuietStretch, QuietTail, QuietTurnTail};

/// Everything an agent's row can draw besides its words.
const DRAWN_LISTS: [&str; 10] = [
    "tools",
    "files",
    "images",
    "sounds",
    "mediaFiles",
    "questions",
    "sentMessages",
    "gbotCards",
    "workflows",
    "plans",
];
const DRAWN_CARDS: [&str; 5] = [
    "toolCard",
    "systemCard",
    "apiError",
    "suppressed",
    "sideQuestion",
];

/// Whether `row` draws anything. Only an agent's row can be blank; one still waiting for its
/// projection (`pending`) counts, since what it holds is not known yet.
pub(super) fn row_draws(row: &Value) -> bool {
    !matches!(row["role"].as_str(), Some("assistant" | "reasoning"))
        || row["pending"] == true
        || row["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
        || DRAWN_LISTS
            .iter()
            .any(|key| row[*key].as_array().is_some_and(|list| !list.is_empty()))
        || DRAWN_CARDS.iter().any(|key| row[*key].is_object())
}

/// The parts of a finished turn that a line may draw inside it.
struct TurnParts<'a> {
    work: &'a [ProjectedMessage],
    /// Its rows are still on the server.
    unread: bool,
    artifacts: &'a [ProjectedMessage],
    questions: &'a [Value],
    sent: &'a [Value],
    gbot_cards: &'a [Value],
    workflows: &'a [Value],
    plans: &'a [Value],
    reply: Option<&'a ProjectedMessage>,
}

impl TurnParts<'_> {
    /// Whether any of it is drawn inside the line, `kept` being what stays in view after it.
    fn draws(&self, kept: Option<&QuietTurnTail>) -> bool {
        let artifact_kept = |row: &Value| {
            kept.is_some_and(|kept| {
                row["id"]
                    .as_str()
                    .is_some_and(|id| kept.artifacts.iter().any(|known| known == id))
            })
        };
        self.unread
            || self.work.iter().any(|row| row_draws(row))
            || self
                .artifacts
                .iter()
                .any(|row| !artifact_kept(row) && row_draws(row))
            || (!self.questions.is_empty() && !kept.is_some_and(|kept| kept.questions))
            || self.sent.iter().enumerate().any(|(at, sent)| {
                sent["card"].is_object() && !kept.is_some_and(|kept| kept.sends.contains(&at))
            })
            || !self.gbot_cards.is_empty()
            || self.workflows.iter().any(|id| {
                !(kept.is_some_and(|kept| kept.helpers)
                    && crate::transcript::workflow_card::is_helpers_card_id(id))
            })
            || (!self.plans.is_empty() && !kept.is_some_and(|kept| kept.plans))
            || self
                .reply
                .is_some_and(|row| row_draws(row) && !kept.is_some_and(|kept| kept.reply))
    }
}

/// For each finished turn `item` holds, whether an opened line shows anything of it; `tail` is what
/// of the row stays in view after the line.
pub(super) fn turns_drawn(item: &TranscriptItem, tail: Option<&QuietTail>) -> Vec<bool> {
    let kept = |turn: usize| tail.and_then(|tail| tail.turns.iter().find(|kept| kept.turn == turn));
    match item {
        TranscriptItem::CompletedWork {
            files,
            work,
            questions,
            sent_messages,
            gbot_cards,
            workflows,
            plans,
            artifacts,
            final_message,
            tally,
            ..
        } => {
            let parts = TurnParts {
                work,
                unread: tally.unread,
                artifacts,
                questions,
                sent: sent_messages,
                gbot_cards,
                workflows,
                plans,
                reply: final_message.as_ref(),
            };
            vec![!files.is_empty() || parts.draws(kept(0))]
        }
        TranscriptItem::GroupedWork {
            files, work, turns, ..
        } => {
            let mut drawn: Vec<bool> = turns
                .iter()
                .enumerate()
                .map(|(at, turn)| {
                    let end = turns.get(at + 1).map_or(work.len(), |next| next.work_start);
                    grouped_parts(turn, work.get(turn.work_start..end).unwrap_or_default())
                        .draws(kept(at))
                })
                .collect();
            // The merged turns' one file card follows the last turn's steps.
            if let Some(last) = drawn.last_mut() {
                *last |= !files.is_empty();
            }
            drawn
        }
        _ => Vec::new(),
    }
}

/// Whether a finished turn's row holds rows still on the server.
pub(super) fn unread(item: &TranscriptItem) -> bool {
    match item {
        TranscriptItem::CompletedWork { tally, .. } => tally.unread,
        TranscriptItem::GroupedWork { turns, .. } => turns.iter().any(|turn| turn.unread),
        _ => false,
    }
}

fn grouped_parts<'a>(turn: &'a GroupedTurn, work: &'a [ProjectedMessage]) -> TurnParts<'a> {
    TurnParts {
        work,
        unread: turn.unread,
        artifacts: &turn.artifacts,
        questions: &turn.questions,
        sent: &turn.sent_messages,
        gbot_cards: &turn.gbot_cards,
        workflows: &turn.workflows,
        plans: &turn.plans,
        reply: turn.final_message.as_ref(),
    }
}

/// Whether opening `line` would show nothing.
pub(super) fn is_empty(line: &QuietStretch, items: &[&TranscriptItem]) -> bool {
    line.cards.is_empty()
        && (line.start..line.end.min(items.len())).all(|row| match items[row] {
            TranscriptItem::Message { message } => {
                line.tail_at(row).is_some() || !row_draws(message)
            }
            item @ (TranscriptItem::CompletedWork { .. } | TranscriptItem::GroupedWork { .. }) => {
                let tail = line.tail_at(row);
                !turns_drawn(item, tail).contains(&true)
            }
            TranscriptItem::Unknown(_) => false,
        })
}
