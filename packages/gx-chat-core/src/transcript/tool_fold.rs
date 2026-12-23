//! FIFO tool-call/result pairing, the fold of consecutive tool-only messages, and the prose/tool
//! split of one message's blocks.
//!
//! Ported from `packages/core-ui/chat/session-chat-tool-fold.ts`. A result pairs with the call its
//! `callId` names (Claude and Codex record one; their parallel calls finish out of order), and a
//! result without one with the oldest call still unanswered, in document order.

use crate::state::ChatRow;
use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};

/// One call with the result that answered it; either half can be missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolPair<'a> {
    pub call: Option<&'a ChatBlock>,
    pub result: Option<&'a ChatBlock>,
}

impl<'a> ToolPair<'a> {
    /// The call's tool name, or `None` when the pair is an orphan result.
    pub fn call_name(&self) -> Option<&'a str> {
        match self.call {
            Some(ChatBlock::ToolCall { name, .. }) => Some(name),
            _ => None,
        }
    }

    /// The call's arguments.
    pub fn call_input(&self) -> Option<&'a serde_json::Value> {
        match self.call {
            Some(ChatBlock::ToolCall { input, .. }) => Some(input),
            _ => None,
        }
    }

    /// The result's text.
    pub fn result_output(&self) -> Option<&'a str> {
        match self.result {
            Some(ChatBlock::ToolResult { output, .. }) => Some(output),
            _ => None,
        }
    }

    /// Whether the result reported a failure.
    pub fn result_is_error(&self) -> bool {
        matches!(
            self.result,
            Some(ChatBlock::ToolResult {
                is_error: Some(true),
                ..
            })
        )
    }
}

pub fn is_tool_only_message(message: &ChatMessage) -> bool {
    is_tool_only_blocks(&message.blocks, |block| {
        matches!(
            block,
            ChatBlock::ToolCall { .. } | ChatBlock::ToolResult { .. }
        )
    })
}

/// [`is_tool_only_message`] for a row in another shape: every one of `blocks`, and at least one,
/// is a tool call or result, as `is_tool` tells. gxserver reads its own rows with it.
pub fn is_tool_only_blocks<B>(blocks: &[B], is_tool: impl Fn(&B) -> bool) -> bool {
    !blocks.is_empty() && blocks.iter().all(is_tool)
}

/// What a row does to a run of tool calls in [`fold_tool_messages`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolBurstStep {
    /// The fold passes over it: the run goes on past it.
    PassesOver,
    /// A tool-only row: it joins the run, which folds into the row before it when that is an
    /// assistant or reasoning row, and otherwise starts at it.
    Joins,
    /// Any other row ends the run and may start the next one.
    Ends,
}

/// The step `message` takes in [`fold_tool_messages`]; `passes_over` is that fold's
/// `is_transparent` for it.
pub fn tool_burst_step(message: &ChatMessage, passes_over: bool) -> ToolBurstStep {
    tool_burst_step_for(passes_over, is_tool_only_message(message), &message.role)
}

/// [`tool_burst_step`] from the facts it reads: whether the fold passes over the row, whether
/// all of its blocks are tool calls and results ([`is_tool_only_blocks`]), and its role. gxserver
/// reads the same rule on the rows as it holds them, to keep a call with the results the chat
/// pairs with it (`session_chat_history.rs`).
pub fn tool_burst_step_for(passes_over: bool, tool_only: bool, role: &ChatRole) -> ToolBurstStep {
    if passes_over {
        ToolBurstStep::PassesOver
    } else if tool_only && *role != ChatRole::User {
        // A `!` shell command is the user's own turn drawn as a tool card, never the agent's work.
        ToolBurstStep::Joins
    } else {
        ToolBurstStep::Ends
    }
}

/// Whether a run of tool-only rows right after a row of `role` folds into that row; after any
/// other row the run starts at its own first row.
///
/// CDXC:SessionChat 2026-11-08 DECISION: User, of a finished turn showing "Used 1 tool · 1 failed"
/// and "Used 2 tools · 1 failed · 4.0s" back to back: "i dont get why these aren't merged under 1
/// card". The reader typed a message while a call waited and then rejected it, so Claude wrote the
/// message before the rejected call's result: that result opened the new turn as a tool row of its
/// own, the interrupt marker after it is drawn under the turn ("Agent was interrupted"), and the
/// calls that followed could not fold into a tool row, so they made a second card with nothing
/// between the two. A tool row takes the run after it like a reply does, so they are one card.
/// Since 2026-12-23 that late result joins its own call instead (`late_results.rs`).
/// gxserver's history pages read the same rule (`session_chat_history.rs`).
pub fn takes_tool_burst(role: &ChatRole) -> bool {
    matches!(
        role,
        ChatRole::Assistant | ChatRole::Reasoning | ChatRole::Tool
    )
}

/// [`takes_tool_burst`] for the chat's own rows: a background task's end is also drawn as tool
/// calls (`background_rows.rs`), so the calls the agent makes right after it join its card.
///
/// CDXC:SessionChat 2026-11-08 DECISION: User, of a turn a finished background task woke: "Used 1
/// tool" then "Used 2 tools · 49.4s", two cards with nothing between them. The `<task-notification>`
/// row is a user row as written, so the agent's calls after it could not fold into it; it is drawn
/// as the background command's call, and takes the run after it like a tool row does
/// (`background_task_source` keeps those calls after the task's own).
///
/// A thread's Live page put into a coordinator's chat (`published_pages.rs`) is an assistant row,
/// but not the agent's: the calls after it are a row of their own (the user's decision on
/// `late_results.rs`).
pub fn takes_tool_burst_row(message: &ChatMessage) -> bool {
    (takes_tool_burst(&message.role)
        && !crate::transcript::published_pages::is_published_page_row(message))
        || crate::transcript::background_rows::is_background_task_row(message)
}

/// Folds consecutive tool-only messages INTO their preceding assistant or reasoning turn.
///
/// A reasoning summary therefore owns the tool activity that immediately follows it, independent of
/// which agent emitted the transcript. `is_transparent` marks rows that render as their own thing
/// (collapsed harness markers) but must not break a fold run: a system reminder injected between an
/// assistant turn and its tool rows would otherwise strand the tools in a separate bubble.
pub fn fold_tool_messages(
    messages: &[ChatRow],
    is_transparent: &dyn Fn(&ChatMessage) -> bool,
) -> Vec<ChatRow> {
    let mut output: Vec<ChatRow> = Vec::with_capacity(messages.len());
    let mut anchor_index: Option<usize> = None;
    let mut anchor_takes = false;
    for message in messages {
        let passes_over = is_transparent(message);
        if let Some(last) = output.len().checked_sub(1).filter(|last| {
            joins_tool_card(
                message,
                &output[*last],
                passes_over && anchor_takes && anchor_index == Some(*last),
            )
        }) {
            let turned = crate::transcript::background_rows::background_task_source(message);
            std::sync::Arc::make_mut(&mut output[last])
                .blocks
                .extend(turned.blocks.iter().cloned());
            continue;
        }
        let step = tool_burst_step(message, passes_over);
        if step == ToolBurstStep::PassesOver {
            output.push(message.clone());
            continue;
        }
        // Whether the anchor takes the run is read off the row as it arrived, before the calls it
        // took changed its blocks.
        if step == ToolBurstStep::Joins && anchor_takes {
            let index = anchor_index.expect("an anchor that takes a run has an index");
            std::sync::Arc::make_mut(&mut output[index])
                .blocks
                .extend(message.blocks.iter().cloned());
            continue;
        }
        output.push(message.clone());
        anchor_index = Some(output.len() - 1);
        anchor_takes = takes_tool_burst_row(message);
    }
    output
}

/// Whether `message`, a harness `<task-notification>` row, joins the card of `previous`, the row
/// right before it in the fold's output, as the tool calls it reports
/// (`background_rows::background_task_source`): `previous` is another background task's end, or
/// a row of calls alone that `takes_run` (the run's anchor, which the fold would pass the
/// notification over to). Nothing the reader sees stands between them. A row that carries a
/// collapsed section (`deferredWork`) on either side keeps its own place, so a turn's section is
/// never lost; a notification after words or a reply keeps its own card, as before.
///
/// CDXC:SessionChat 2026-11-15 DECISION: User, of an opened Quiet View "Worked" line drawn as five
/// "1 tool call" cards in a row: "Wtf is this why 1 card for each one its super bad". The five
/// were a Monitor's events, each a `<task-notification>` row of its own: the fold passed over each
/// one (a status row that did not wake the agent), so each was projected as a message with one
/// call. Consecutive task ends, and a task end right after a row of calls alone, are now one card
/// counting all of their calls ("5 tool calls"); the desktop, the web build and the phone draw it
/// from the core.
fn joins_tool_card(message: &ChatMessage, previous: &ChatMessage, takes_run: bool) -> bool {
    use crate::transcript::background_rows::is_background_task_row;
    message.role == ChatRole::User
        && message.deferred_work.is_none()
        && previous.deferred_work.is_none()
        && is_background_task_row(message)
        && (is_background_task_row(previous) || (takes_run && is_tool_only_message(previous)))
}

/// Per-message-block-list pairing: by call id when the result names one, else first in first out.
///
/// A result whose id names no call in the list stays an orphan rather than taking another call's
/// slot. Takes an iterator rather than a slice because the file-change split hands back a filtered
/// list of borrowed blocks, which is then paired a second time.
pub fn pair_tool_blocks<'a>(blocks: impl IntoIterator<Item = &'a ChatBlock>) -> Vec<ToolPair<'a>> {
    let mut pairs: Vec<ToolPair<'a>> = Vec::new();
    let mut call_slots: Vec<usize> = Vec::new();
    let mut slots_by_id: std::collections::HashMap<&'a str, usize> = Default::default();
    let mut oldest_open = 0;
    for block in blocks {
        match block {
            ChatBlock::ToolCall { call_id, .. } => {
                if let Some(id) = call_id.as_deref() {
                    // An agent that uses an id again means its newer call, once the older one has
                    // its result.
                    let slot = slots_by_id.entry(id).or_insert(pairs.len());
                    if pairs.get(*slot).is_some_and(|pair| pair.result.is_some()) {
                        *slot = pairs.len();
                    }
                }
                call_slots.push(pairs.len());
                pairs.push(ToolPair {
                    call: Some(block),
                    result: None,
                });
            }
            ChatBlock::ToolResult { call_id, .. } => {
                let slot = match call_id.as_deref() {
                    Some(id) => slots_by_id
                        .get(id)
                        .copied()
                        .filter(|slot| pairs[*slot].result.is_none()),
                    None => {
                        while call_slots
                            .get(oldest_open)
                            .is_some_and(|slot| pairs[*slot].result.is_some())
                        {
                            oldest_open += 1;
                        }
                        call_slots.get(oldest_open).copied()
                    }
                };
                match slot {
                    Some(slot) => pairs[slot].result = Some(block),
                    None => pairs.push(ToolPair {
                        call: None,
                        result: Some(block),
                    }),
                }
            }
            _ => {}
        }
    }
    pairs
}

/// The prose blocks and the tool blocks of one message, each in their original order.
pub fn split_blocks(blocks: &[ChatBlock]) -> (Vec<&ChatBlock>, Vec<&ChatBlock>) {
    let mut prose = Vec::new();
    let mut tools = Vec::new();
    for block in blocks {
        if matches!(
            block,
            ChatBlock::ToolCall { .. } | ChatBlock::ToolResult { .. }
        ) {
            tools.push(block);
        } else {
            prose.push(block);
        }
    }
    (prose, tools)
}
