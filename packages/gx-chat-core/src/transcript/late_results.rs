//! Tool results that reached the chat after another row had come between them and their calls.
//!
//! Several calls run at once, and their results are recorded as each one ends. Whatever arrives in
//! the meantime (a thread's Live page, a message, words the agent wrote) is drawn in its own place
//! and ends the run of calls (`tool_fold.rs`), so a result after it no longer sat in the same row
//! as its call.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User, of two bare "Result" rows and a command drawn inside "From Free computers for agents (build):", a thread's Live page that arrived while three commands ran: "We are grouping those results, tool calls, and the terminal command there under "from free computers for agents build," which doesn't make sense. These are not related to that message that we got, right?" A message holds only what it brought; the chat's own calls stay rows of its own work, and a result joins its call by id wherever it arrives, so no bare "Result" row is left for a call the chat has. The call's row stays where the call was made; what the agent starts after the message is drawn after it (`tool_fold::takes_tool_burst_row`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::state::ChatRow;
use crate::transcript::tool_fold::{is_tool_only_message, tool_burst_step_for, ToolBurstStep};
use crate::transcript::turns::{is_omp_wake_kind, is_settled_reply, is_subagent_report};
use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};

/// A result and the call it answers, with some row that is not a call or result between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LateResult {
    pub call_row: usize,
    pub result_row: usize,
    pub result_block: usize,
}

fn in_a_run(message: &ChatMessage) -> bool {
    tool_burst_step_for(false, is_tool_only_message(message), &message.role) == ToolBurstStep::Joins
}

/// Every late result of `rows`, in order. A result pairs with the newest call of its id; one whose
/// call is not here, or already has a result, stays where it is.
pub(crate) fn late_results(rows: &[ChatRow]) -> Vec<LateResult> {
    struct Call {
        row: usize,
        run: usize,
        answered: bool,
    }
    let mut calls: HashMap<&str, Call> = HashMap::new();
    let mut late = Vec::new();
    let mut run = 0;
    for (at, row) in rows.iter().enumerate() {
        // The reader's own `!` command holds its call and output in one user row.
        if !in_a_run(row) {
            run += 1;
        }
        if row.role == ChatRole::User {
            continue;
        }
        for (index, block) in row.blocks.iter().enumerate() {
            match block {
                ChatBlock::ToolCall {
                    call_id: Some(id), ..
                } => {
                    calls.insert(
                        id,
                        Call {
                            row: at,
                            run,
                            answered: false,
                        },
                    );
                }
                ChatBlock::ToolResult {
                    call_id: Some(id), ..
                } => {
                    let Some(call) = calls.get_mut(id.as_str()).filter(|call| !call.answered)
                    else {
                        continue;
                    };
                    call.answered = true;
                    if call.run != run {
                        late.push(LateResult {
                            call_row: call.row,
                            result_row: at,
                            result_block: index,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    late
}

/// Puts every late result right after its call, in the call's own row, which keeps its id, time and
/// place; a row left with nothing goes.
///
/// CDXC:SessionChat 2026-12-23 WHY: a harness row (a background task's end, a subagent's report) wakes the agent only when the row before it is a finished reply (`turns::wakes_settled_agent`). Words the agent wrote while a call ran are commentary, which the result after them says; taking that result away would read them as a reply the harness row woke the agent from. So there the call comes down to its result instead.
pub(crate) fn join_late_results(rows: Vec<ChatRow>) -> Vec<ChatRow> {
    let late = late_results(&rows);
    if late.is_empty() {
        return rows;
    }
    let mut taken: HashMap<usize, Vec<usize>> = HashMap::new();
    // What goes in after the block of a row, in the order it arrived.
    let mut added: HashMap<(usize, usize), Vec<ChatBlock>> = HashMap::new();
    for result in &late {
        let id = call_id(&rows[result.result_row].blocks[result.result_block]);
        let call_block = rows[result.call_row]
            .blocks
            .iter()
            .rposition(|block| matches!(block, ChatBlock::ToolCall { .. }) && call_id(block) == id)
            .expect("a late result's call is in its row");
        let (from, to) = if keeps_words_commentary(&rows, result.result_row) {
            (
                (result.call_row, call_block),
                (result.result_row, result.result_block),
            )
        } else {
            (
                (result.result_row, result.result_block),
                (result.call_row, call_block),
            )
        };
        taken.entry(from.0).or_default().push(from.1);
        added
            .entry(to)
            .or_default()
            .push(rows[from.0].blocks[from.1].clone());
    }
    rows.into_iter()
        .enumerate()
        .filter_map(|(at, mut row)| {
            let gone = taken.get(&at);
            if gone.is_none() && !added.keys().any(|(to, _)| *to == at) {
                return Some(row);
            }
            let message = Arc::make_mut(&mut row);
            let blocks = std::mem::take(&mut message.blocks);
            for (index, block) in blocks.into_iter().enumerate() {
                if gone.is_some_and(|gone| gone.contains(&index)) {
                    continue;
                }
                let joined = added.remove(&(at, index)).unwrap_or_default();
                // A call that came down goes before its result.
                if matches!(block, ChatBlock::ToolResult { .. }) {
                    message.blocks.extend(joined);
                    message.blocks.push(block);
                } else {
                    message.blocks.push(block);
                    message.blocks.extend(joined);
                }
            }
            (!message.blocks.is_empty() || message.deferred_work.is_some()).then_some(row)
        })
        .collect()
}

/// `kept`, the rows of a turn a collapsed chat holds in view, without the calls and results that
/// `loaded`, the joined rows of its opened fold, holds together: those are drawn from there, so
/// neither half shows a second time.
pub(crate) fn without_answers_of(kept: &[ChatRow], loaded: &[ChatRow]) -> Vec<ChatRow> {
    let answered: HashSet<&str> = loaded
        .iter()
        .flat_map(|row| {
            row.blocks.iter().filter_map(|block| match block {
                ChatBlock::ToolResult { .. } => {
                    call_id(block).filter(|id| row.blocks.iter().any(|call| is_call_of(call, id)))
                }
                _ => None,
            })
        })
        .collect();
    let here: HashSet<&str> = loaded.iter().map(|row| row.id.as_str()).collect();
    kept.iter()
        .filter_map(|row| {
            let twice = |block: &ChatBlock| call_id(block).is_some_and(|id| answered.contains(id));
            if row.role == ChatRole::User || !row.blocks.iter().any(twice) {
                return Some(row.clone());
            }
            // The loaded copy of the same row has all of it.
            if here.contains(row.id.as_str()) {
                return None;
            }
            let mut row = row.clone();
            Arc::make_mut(&mut row).blocks.retain(|block| !twice(block));
            (!row.blocks.is_empty()).then_some(row)
        })
        .collect()
}

fn is_call_of(block: &ChatBlock, id: &str) -> bool {
    matches!(block, ChatBlock::ToolCall { .. }) && call_id(block) == Some(id)
}

fn call_id(block: &ChatBlock) -> Option<&str> {
    match block {
        ChatBlock::ToolCall { call_id, .. } | ChatBlock::ToolResult { call_id, .. } => {
            call_id.as_deref()
        }
        _ => None,
    }
}

/// Whether the result at `at` is what keeps the words before it from reading as a finished reply a
/// harness row right after it woke the agent from.
fn keeps_words_commentary(rows: &[ChatRow], at: usize) -> bool {
    let before = rows[..at].iter().rev().find(|row| !in_a_run(row));
    let after = rows[at + 1..].iter().find(|row| !in_a_run(row));
    before.is_some_and(|row| is_settled_reply(row))
        && after.is_some_and(|row| {
            is_omp_wake_kind(row)
                || is_subagent_report(row)
                || (row.role == ChatRole::User
                    && crate::transcript::noise::suppressed_turn_label(row).is_some())
        })
}

/// The ids of the calls in `rows` that have no result there, which a later row may bring.
pub(crate) fn unanswered_calls(rows: &[ChatRow]) -> Vec<String> {
    let mut open: Vec<&str> = Vec::new();
    for row in rows.iter().filter(|row| row.role != ChatRole::User) {
        for block in &row.blocks {
            match block {
                ChatBlock::ToolCall {
                    call_id: Some(id), ..
                } => open.push(id),
                ChatBlock::ToolResult {
                    call_id: Some(id), ..
                } => open.retain(|open| open != id),
                _ => {}
            }
        }
    }
    open.into_iter().map(str::to_string).collect()
}

/// Whether some result in `rows` answers a call that is not among them but in `open`.
pub(crate) fn answers_earlier_call(rows: &[ChatRow], open: &[&str]) -> bool {
    if open.is_empty() {
        return false;
    }
    let mut here: Vec<&str> = Vec::new();
    rows.iter()
        .filter(|row| row.role != ChatRole::User)
        .flat_map(|row| row.blocks.iter())
        .any(|block| match block {
            ChatBlock::ToolCall {
                call_id: Some(id), ..
            } => {
                if open.contains(&id.as_str()) {
                    here.push(id);
                }
                false
            }
            ChatBlock::ToolResult {
                call_id: Some(id), ..
            } => open.contains(&id.as_str()) && !here.contains(&id.as_str()),
            _ => false,
        })
}
