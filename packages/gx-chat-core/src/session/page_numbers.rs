//! The numbers (M1, M2, …) of the user's messages that a page of older rows came without
//! (`session::older_rows`).
//!
//! CDXC:SessionChat 2027-01-02 WHY: gxserver numbers a chat's messages when it first reads them, answers that
//! read without waiting, and sends the numbers with the next window (server `chat_message_numbers.rs`). A
//! window of a few rows doesn't hold what came by a page, so over a slow line, where the rest isn't read, the
//! message that opens a long turn had no Copy reference until the chat was opened again. Nothing the computer
//! sends tells that the numbers are there, so the page is read once more after a moment.

use std::sync::Arc;

use ghostex_gx_protocol::{ChatMessage, ReadSessionChatResult};

use crate::effect::Effect;
use crate::session::assembler::id_collides;
use crate::session::constants::{unreachable_retry_delay_ms, TIMER_PAGE_NUMBERS};
use crate::state::{ChatContext, ChatRow, ChatState};
use crate::transcript::message_numbers::is_own_prompt;

/// Numbering takes a few ms, and longer while the computer's database is busy.
const NUMBERED_AFTER_MS: f64 = 2_000.0;
/// Reads in a row that failed before the numbers wait for the next opening.
const MAX_FAILURES: u32 = 3;

/// Which rows a page is: what it takes to read it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageSpan {
    pub before_offset: u64,
    pub limit: u32,
    /// Every row of it, not one pair a turn.
    pub whole: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Unnumbered {
    span: PageSpan,
    ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageNumbers {
    /// Newest first, as the pages came.
    pages: Vec<Unnumbered>,
    read: Option<u64>,
    failures: u32,
}

fn waits_for_number(message: &ChatMessage) -> bool {
    message.message_number.is_none() && is_own_prompt(message)
}

/// A page is in.
pub fn page_came(
    state: &mut ChatState,
    context: &ChatContext,
    span: PageSpan,
    messages: &[ChatMessage],
) {
    let ids: Vec<String> = messages
        .iter()
        .filter(|message| waits_for_number(message))
        .map(|message| message.id.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    let numbers = &mut state.messages.page_numbers;
    numbers.pages.push(Unnumbered { span, ids });
    if numbers.read.is_none() && !state.core.timers.is_armed(TIMER_PAGE_NUMBERS) {
        ask_after(state, context, NUMBERED_AFTER_MS);
    }
}

fn ask_after(state: &mut ChatState, context: &ChatContext, ms: f64) {
    state
        .core
        .timers
        .arm(TIMER_PAGE_NUMBERS, context.now_ms, ms);
}

/// The timer: the newest page that still has a message without its number is read again. Rows the chat
/// doesn't have yet go first.
pub fn due(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if state.messages.older.page.is_some() {
        ask_after(state, context, NUMBERED_AFTER_MS);
        return Vec::new();
    }
    let messages = &mut state.messages;
    let (list, index) = (&messages.list, &messages.index_by_id);
    let numbers = &mut messages.page_numbers;
    numbers.pages.retain(|page| {
        let row = |id: &String| index.get(id).and_then(|at| list.get(*at));
        page.ids
            .iter()
            .filter_map(row)
            .any(|row| waits_for_number(row))
    });
    let Some(span) = numbers.pages.first().map(|page| page.span) else {
        return Vec::new();
    };
    let (request_id, effect) = crate::session::older_rows::read_page(state, context, span);
    state.messages.page_numbers.read = Some(request_id);
    vec![effect]
}

/// A page's second answer: only its numbers are taken. `None` when `request_id` is no such read.
///
/// The computer numbers a chat's messages back to the first it ever numbered, so when the newest of them
/// still has none, no older one gets any: they are from before messages had numbers.
pub fn settled(
    state: &mut ChatState,
    read: &ReadSessionChatResult,
    request_id: u64,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    let numbers = &mut state.messages.page_numbers;
    numbers.read.take_if(|id| *id == request_id)?;
    numbers.failures = 0;
    let numbered = |message: &ChatMessage| message.message_number.is_some();
    if !read.messages.iter().any(numbered) {
        state.messages.page_numbers.pages.clear();
        return Some(Vec::new());
    }
    take_numbers(state, &read.messages);
    state.messages.page_numbers.pages.remove(0);
    Some(due(state, context))
}

/// Whether `request_id` was such a read. It is tried again a few times.
pub fn failed(state: &mut ChatState, context: &ChatContext, request_id: u64) -> bool {
    let numbers = &mut state.messages.page_numbers;
    if numbers.read.take_if(|id| *id == request_id).is_none() {
        return false;
    }
    numbers.failures += 1;
    if numbers.failures < MAX_FAILURES {
        let delay = unreachable_retry_delay_ms(numbers.failures - 1) as f64;
        ask_after(state, context, delay.max(NUMBERED_AFTER_MS));
    } else {
        *numbers = PageNumbers::default();
    }
    true
}

/// The chat is subscribed anew, and no read from before is answered any more.
pub fn restarted(state: &mut ChatState, context: &ChatContext) {
    let numbers = &mut state.messages.page_numbers;
    numbers.read = None;
    numbers.failures = 0;
    if !numbers.pages.is_empty() {
        ask_after(state, context, NUMBERED_AFTER_MS);
    }
}

fn take_numbers(state: &mut ChatState, numbered: &[ChatMessage]) {
    let number = |row: &ChatRow| {
        let from = numbered.iter().find(|from| {
            from.message_number.is_some() && from.id == row.id && !id_collides(row, from)
        })?;
        let mut row = (**row).clone();
        row.message_number = from.message_number;
        row.message_ref = from.message_ref.clone();
        Some(Arc::new(row))
    };
    let give = |rows: &mut [ChatRow]| {
        let mut any = false;
        for row in rows.iter_mut().filter(|row| waits_for_number(row)) {
            if let Some(with) = number(row) {
                *row = with;
                any = true;
            }
        }
        any
    };
    let messages = &mut state.messages;
    let mut list = messages.list.to_vec();
    if !give(&mut list) {
        return;
    }
    messages.replace_list(&list);
    messages.new_composition_identity();
    // The saved copy has them too.
    if let Some(window) = messages.snapshot.as_mut() {
        give(&mut window.rows);
    }
    messages.authoritative_revision += 1;
}
