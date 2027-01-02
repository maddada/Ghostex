//! A chat that opens with its last rows, and gets the older ones of its window after them in small
//! pages (`StartConfig::last_rows_first`, which the phone alone sets; without it nothing here runs).
//!
//! CDXC:SessionChat 2027-01-02 WHY: a chat asked for 300 rows at once and showed none of them before
//! all were there and worked in: 2.6 MB and 4.2 s on a real phone, 2.4 s of it the phone's own work.
//! Now a tail read and a subscribe ask for a few rows, and the rest of the window follows once those
//! stand on the screen, or when something needs it ([`ask`]).
//!
//! What must stay as it was:
//! - Rows that are there stay when a short window comes that overlaps them ([`take_tail`]): it only
//!   says what its own rows are.
//! - In the end the window holds what one read of it holds: the newest turn whole and every older one
//!   folded (`collapse_snapshot_messages` in gxserver), so the saved copy is as long as ever. Until
//!   then the copy that was there is kept ([`copy_to_keep`]).

use std::sync::Arc;

use ghostex_gx_protocol::{ChatMessage, ReadSessionChatResult};
use serde_json::{Map, Value};

use crate::effect::Effect;
use crate::session::assembler::id_collides;
use crate::session::constants::{
    unreachable_retry_delay_ms, INITIAL_LIMIT, TIMER_OLDER_ROWS_RETRY,
};
use crate::session::fold::FoldedSnapshot;
use crate::session::page_numbers::{self, PageSpan};
use crate::session::pagination::{page_has_more, PageBoundary};
use crate::session::reads::arm_read_deadline;
use crate::state::{ChatContext, ChatRow, ChatState, OutstandingRead, ReadKind};
use crate::transcript::turns::opens_turn;
use crate::wire::ChatRpcMethod;

/// How many rows one page looks at: little enough that a message sent meanwhile waits for none.
const PAGE_ROWS: u32 = 60;
/// Pages in a row that failed before they are no longer asked for again by themselves.
const MAX_FAILURES: u32 = 4;

/// What stands above the rows the computer has confirmed since the chat opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Above {
    #[default]
    Nothing,
    /// Rows of an earlier window that end where the confirmed ones begin. They are part of the window.
    Joins,
    /// Rows of an earlier window with others missing in between, for a reader who is there. They are
    /// kept like paged-in history until the missing ones are in.
    Gap,
    /// What opens the turn the confirmed rows are in the middle of.
    TurnStart,
}

/// The page that is on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct OlderPage {
    pub request_id: u64,
    pub before_offset: u64,
    /// The row it ends before. What is confirmed above that row is replaced by it.
    pub until: String,
    /// Only what opens the turn: its rows confirm nothing.
    pub turn_start: bool,
    /// The newest turn's rows, whole.
    pub whole: bool,
    pub limit: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OlderRows {
    /// How many rows a tail read and a subscribe ask for. `None`: the whole window, as ever.
    pub short: Option<u32>,
    /// A tail window was taken in since the chat opened: what is there is the computer's word.
    pub live: bool,
    /// Rows of the window are still to come.
    pub owed: bool,
    /// The first confirmed row, and the cursor of what is before it.
    pub from: String,
    pub cursor: u64,
    /// How many rows of the transcript the confirmed ones stand for.
    pub examined: u32,
    pub above: Above,
    /// They are to come by themselves now.
    pub wanted: bool,
    /// Somebody waits for them: the chat says it is loading.
    pub asked: bool,
    pub page: Option<OlderPage>,
    /// The cursor whose turn start was asked for, so it is asked once.
    pub turn_start_at: Option<u64>,
    pub failures: u32,
    /// The reader is further up than the newest rows.
    pub reader_up: bool,
    /// The rows to put back above a window that doesn't reach them ([`Above::Gap`]).
    gap_rows: Vec<ChatRow>,
    /// The longer window that was there before, which the saved copy stays at while rows are owed.
    kept_copy: Option<Box<FoldedSnapshot>>,
}

/// How many rows a tail read or a subscribe asks for.
pub fn tail_limit(state: &ChatState) -> u32 {
    state.messages.older.short.unwrap_or(state.messages.limit)
}

/// Whether older rows of the window are still to come.
pub fn owed(state: &ChatState) -> bool {
    state.messages.older.owed
}

/// Whether the list begins inside a turn whose prompt is still to come.
pub fn begins_inside_turn(state: &ChatState) -> bool {
    let messages = &state.messages;
    messages.older.owed
        && messages.older.above == Above::Nothing
        && messages.list.first().is_some_and(|row| !opens_turn(row))
}

/// A window of the newest rows with rows before it that were there already.
pub struct Widened {
    pub messages: Vec<ChatMessage>,
    pub before_offset: u64,
    pub has_more: bool,
}

/// How many rows of the transcript `messages` stand for: a folded turn stands for the ones it holds back.
fn rows_behind<'a>(messages: impl Iterator<Item = &'a ChatMessage>) -> u32 {
    messages
        .map(|row| {
            1 + row
                .deferred_work
                .as_ref()
                .map_or(0, |work| work.message_count.min(u64::from(u16::MAX)) as u32)
        })
        .sum()
}

/// A short window often begins inside an older turn. Where that turn is there folded, its loose end stays
/// out: says which row opens the next turn in `messages` and in `held`, and its place in the file.
fn below_folded_turn(
    held: &FoldedSnapshot,
    messages: &[ChatMessage],
    cursor: u64,
) -> Option<(usize, usize, u64)> {
    let opens = messages.iter().position(opens_turn)?;
    let (end, prompt) = (messages.get(opens.checked_sub(1)?)?, &messages[opens]);
    let same = |row: &ChatRow| row.id == prompt.id && !id_collides(row, prompt);
    let at = held.rows.iter().position(same)?;
    let there = |message: &ChatMessage| held.rows[..at].iter().any(|row| row.id == message.id);
    if at == 0 || messages[..opens].iter().all(there) {
        return None;
    }
    Some((opens, at, place_after(end, prompt, cursor)?))
}

/// A tail window is about to be taken in: says what to take in instead when rows that are there stay
/// above it, and notes what is owed from now on. [`after_tail`] belongs after it.
pub fn take_tail(
    state: &mut ChatState,
    messages: &[ChatMessage],
    window: PageBoundary,
    epoch: i64,
) -> Option<Widened> {
    let short = state.messages.older.short?;
    let more = page_has_more(window, None);
    let examined = rows_behind(messages.iter());
    let transcript = &mut state.messages;
    let older = &mut transcript.older;
    let was_live = std::mem::replace(&mut older.live, true);
    // A page on its way belongs to the window before, unless that one goes on below.
    let page = older.page.take();
    let began = older.from.clone();
    if page.as_ref().is_some_and(|page| page.turn_start) {
        older.turn_start_at = None;
    }
    older.failures = 0;
    older.gap_rows = Vec::new();
    let Some(first) = messages.first().filter(|_| more) else {
        // The whole chat, or nothing to go by.
        settle_owed(state);
        return None;
    };
    // As wide as it ever gets: another app has the chat open with the whole window.
    let whole = examined >= INITIAL_LIMIT.saturating_sub(short);
    let held = transcript
        .snapshot
        .as_ref()
        .filter(|held| !held.rows.is_empty());
    let meets = held.and_then(|held| {
        messages.iter().find_map(|message| {
            held.rows
                .iter()
                .position(|row| row.id == message.id)
                .filter(|at| !id_collides(&held.rows[*at], message))
        })
    });
    let (Some(held), Some(at)) = (held, meets.filter(|_| !whole)) else {
        // Nothing of it is there: the older rows are owed, unless they came along.
        let copy = held
            .filter(|held| !whole && meets.is_none() && held.rows.len() > messages.len())
            .map(|held| Box::new(held.clone()));
        let stays = older.reader_up && copy.is_some();
        let gap_rows = if stays {
            transcript.list.clone()
        } else {
            Vec::new()
        };
        older.gap_rows = gap_rows;
        older.above = if stays { Above::Gap } else { Above::Nothing };
        older.from = first.id.clone();
        older.cursor = window.before_offset;
        older.examined = examined;
        older.turn_start_at = None;
        if whole {
            settle_owed(state);
        } else {
            older.owed = true;
            if copy.is_some() {
                older.kept_copy = copy;
            }
        }
        return None;
    };
    let (messages, at, begins) = match below_folded_turn(held, messages, window.before_offset) {
        Some((opens, at, place)) => (&messages[opens..], at, place),
        None => (messages, at, window.before_offset),
    };
    let (first, examined) = (&messages[0], rows_behind(messages.iter()));
    // Paged-in history above the window stays as well, in the new generation too.
    if transcript.history_epoch.is_some() {
        transcript.history_epoch = Some(epoch);
    }
    let confirmed = held.rows.iter().position(|row| row.id == older.from);
    if !was_live {
        // Out of the saved copy: as old as it is, and still to be confirmed.
        older.owed = true;
    }
    if older.owed && (!was_live || confirmed.is_none_or(|from| from > at)) {
        older.from = first.id.clone();
        older.cursor = begins;
        older.examined = examined;
        older.turn_start_at = None;
        if !was_live || older.above == Above::Nothing {
            older.above = if at > 0 { Above::Joins } else { Above::Nothing };
        }
    }
    // The same rows once more, or newer ones below them: the page still ends where it was to end.
    let there = |id: &str| {
        held.rows[..at].iter().any(|row| row.id == id)
            || messages.iter().any(|message| message.id == id)
    };
    let goes_on = was_live && older.from == began && there(&began);
    if let Some(page) = page.filter(|page| goes_on && there(&page.until)) {
        if page.turn_start {
            older.turn_start_at = Some(page.before_offset);
        }
        older.page = Some(page);
    }
    if at == 0 {
        return None;
    }
    let mut widened: Vec<ChatMessage> = held.rows[..at].iter().map(|row| (**row).clone()).collect();
    widened.extend(messages.iter().cloned());
    Some(Widened {
        messages: widened,
        before_offset: held.result.before_offset,
        has_more: held.result.has_more,
    })
}

/// The tail window is in: puts back the rows a reader further up is at.
pub fn after_tail(state: &mut ChatState) {
    let rows = std::mem::take(&mut state.messages.older.gap_rows);
    if rows.is_empty() {
        return;
    }
    let count = rows.len();
    let mut list = rows;
    list.extend(state.messages.list.iter().cloned());
    state.messages.replace_list(&list);
    state.messages.new_composition_identity();
    state.messages.history_epoch = state.messages.position.epoch;
    state.messages.history_prefix_count = count;
    state.messages.has_more = true;
}

/// Nothing is owed any more.
fn settle_owed(state: &mut ChatState) {
    let older = &mut state.messages.older;
    let asked = std::mem::take(&mut older.asked);
    older.owed = false;
    older.wanted = false;
    older.page = None;
    older.above = Above::Nothing;
    older.failures = 0;
    older.kept_copy = None;
    if asked {
        state.messages.loading_earlier = false;
    }
    state.core.timers.cancel(TIMER_OLDER_ROWS_RETRY);
}

/// The longer window the saved copy stays at while this one is short. Nothing for a window without a
/// gap: that one is written as it is.
pub fn copy_to_keep(state: &ChatState) -> Option<&FoldedSnapshot> {
    state.messages.older.kept_copy.as_deref()
}

/// The chat is subscribed anew: what was owed is owed again once its next window is in.
pub fn restarted(state: &mut ChatState) {
    let older = &mut state.messages.older;
    if older.owed {
        older.live = false;
        older.owed = false;
    }
    older.page = None;
    older.asked = false;
    older.above = Above::Nothing;
    older.failures = 0;
    state.core.timers.cancel(TIMER_OLDER_ROWS_RETRY);
}

/// The host wants the older rows now, as the newest ones stand on the screen (`loadOlder`).
pub fn want(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if !owed(state) {
        return Vec::new();
    }
    state.messages.older.wanted = true;
    state.messages.older.failures = 0;
    state.core.timers.cancel(TIMER_OLDER_ROWS_RETRY);
    next_page(state, context)
}

/// Somebody needs more than is there: scrolling up, a search, a jump. `None` when nothing is owed, and
/// history is paged in as ever. While they come, the chat counts as loading earlier rows.
pub fn ask(state: &mut ChatState, context: &ChatContext) -> Option<Vec<Effect>> {
    if !owed(state) {
        return None;
    }
    state.messages.older.asked = true;
    state.messages.loading_earlier = true;
    Some(want(state, context))
}

/// The reader went up, or came back to the newest rows (`readerPlace` on the phone).
pub fn reader_moved(state: &mut ChatState, up: bool, context: &ChatContext) -> Vec<Effect> {
    state.messages.older.reader_up = up;
    if up {
        want(state, context)
    } else {
        Vec::new()
    }
}

/// A message sent before the chat opened may be recorded above the confirmed rows. Without that row it would
/// stand at the end as one that was just sent, and after a while as one that was not sent.
pub fn hides_a_send(state: &ChatState) -> bool {
    let sends = &state.pending.sends;
    if !owed(state) || sends.is_empty() {
        return false;
    }
    let rows = confirmed(state);
    sends.iter().any(|send| {
        send.after_message_id
            .as_ref()
            .is_some_and(|after| !rows.iter().any(|row| row.id == *after))
    })
}

/// Runs after every event, in place of the boundary fill: what opens the turn is asked for by itself, and
/// the rest when it may come or something needs it. `None` when nothing is owed.
///
/// A few rows are often the middle of a long turn: its newest words, or only one line with what the agent
/// does, and nothing that says what was asked.
pub fn advance(state: &mut ChatState, context: &ChatContext) -> Option<Vec<Effect>> {
    if !owed(state) {
        return None;
    }
    let needed = state.messages.older.reader_up || state.extras.search.open || hides_a_send(state);
    let older = &mut state.messages.older;
    // Pages that failed again and again rest until somebody asks anew.
    older.wanted |= needed && older.failures < MAX_FAILURES;
    if older.page.is_some() || state.core.timers.is_armed(TIMER_OLDER_ROWS_RETRY) {
        return Some(Vec::new());
    }
    let (cursor, until) = (older.cursor, older.from.clone());
    let inside = older.above == Above::Nothing
        && older.turn_start_at != Some(cursor)
        && !confirmed(state).iter().any(|row| opens_turn(row));
    if inside {
        state.messages.older.turn_start_at = Some(cursor);
        return Some(vec![issue(state, context, cursor, until, true, false)]);
    }
    Some(next_page(state, context))
}

/// The rows the computer has confirmed, oldest first.
fn confirmed(state: &ChatState) -> &[ChatRow] {
    let messages = &state.messages;
    match messages.index_by_id.get(&messages.older.from) {
        Some(at) => messages.list.get(*at..).unwrap_or_default(),
        None => &[],
    }
}

/// The cursor of what is before `rows[at]`, when its place in the file can be told from the rows around
/// it: a forked chat's rows carry places of two files (`session::persistence`, `newest_rows`).
fn cursor_at(rows: &[ChatRow], at: usize, cursor: u64) -> Option<u64> {
    place_after(&rows[at.checked_sub(1)?], &rows[at], cursor)
}

fn place_after(above: &ChatMessage, here: &ChatMessage, cursor: u64) -> Option<u64> {
    let (above, here) = (above.byte_offset?, here.byte_offset?);
    (cursor <= above && above < here).then_some(here)
}

fn next_page(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let older = &state.messages.older;
    if !older.owed || !older.wanted || older.page.is_some() {
        return Vec::new();
    }
    let rows = confirmed(state);
    let Some(first) = rows.first() else {
        settle_owed(state);
        return Vec::new();
    };
    let cursor = older.cursor;
    let opens = rows.iter().position(|row| opens_turn(row));
    let (before, until, whole) = match opens {
        // Still inside the newest turn, which comes whole.
        None => (cursor, first.id.clone(), true),
        // The rows above the first prompt are the end of an older turn: it comes again, folded.
        Some(at) => match cursor_at(rows, at, cursor) {
            Some(before) => (before, rows[at].id.clone(), false),
            None => (cursor, first.id.clone(), false),
        },
    };
    vec![issue(state, context, before, until, false, whole)]
}

fn issue(
    state: &mut ChatState,
    context: &ChatContext,
    before_offset: u64,
    until: String,
    turn_start: bool,
    whole: bool,
) -> Effect {
    let left = INITIAL_LIMIT.saturating_sub(state.messages.older.examined);
    let limit = if turn_start {
        1
    } else {
        left.clamp(1, PAGE_ROWS)
    };
    let span = PageSpan {
        before_offset,
        limit,
        whole,
    };
    let (request_id, effect) = read_page(state, context, span);
    state.messages.older.page = Some(OlderPage {
        request_id,
        before_offset,
        until,
        turn_start,
        whole,
        limit,
    });
    effect
}

/// Reads one page of older rows.
pub fn read_page(state: &mut ChatState, context: &ChatContext, span: PageSpan) -> (u64, Effect) {
    let PageSpan {
        before_offset,
        limit,
        whole,
    } = span;
    let request_id = state.core.allocate_request_id();
    state.messages.reads.push(OutstandingRead {
        request_id,
        kind: ReadKind::Older,
        generation: state.messages.generation,
        before_offset: Some(before_offset),
        started_at_ms: context.now_ms,
        light: false,
    });
    arm_read_deadline(state, context);
    let cuts = state
        .session
        .boot_config
        .as_ref()
        .is_some_and(|config| config.cut_tool_outputs);
    let mut params = Map::new();
    let mut put = |name: &str, value: Value| params.insert(name.to_string(), value);
    put("projectId", Value::from(state.identity.project_id.clone()));
    put("sessionId", Value::from(state.identity.session_id.clone()));
    put("limit", Value::from(limit));
    if cuts {
        put("cutToolOutputs", Value::Bool(true));
    }
    put("beforeOffset", Value::from(before_offset));
    put(
        "historyMode",
        Value::from(if whole { "detail" } else { "turns" }),
    );
    let effect = Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadSessionChat,
        params: Box::new(Value::Object(params)),
    };
    (request_id, effect)
}

/// A page failed: it is asked for again a few times, and after that only when somebody needs it.
pub fn page_failed(state: &mut ChatState, context: &ChatContext, request_id: u64) {
    if page_numbers::failed(state, context, request_id) {
        return;
    }
    let older = &mut state.messages.older;
    let Some(page) = older.page.take_if(|page| page.request_id == request_id) else {
        return;
    };
    older.failures += 1;
    if page.turn_start {
        older.turn_start_at = None;
    }
    if older.failures < MAX_FAILURES {
        state.core.timers.arm(
            TIMER_OLDER_ROWS_RETRY,
            context.now_ms,
            unreachable_retry_delay_ms(older.failures - 1) as f64,
        );
        return;
    }
    older.wanted = false;
    if page.turn_start {
        older.turn_start_at = Some(page.before_offset);
    }
    if std::mem::take(&mut older.asked) {
        state.messages.loading_earlier = false;
    }
}

/// The timer a failed page armed.
pub fn retry(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    next_page(state, context)
}

/// A page's answer.
pub fn page_settled(
    state: &mut ChatState,
    read: &ReadSessionChatResult,
    request_id: u64,
    context: &ChatContext,
) -> Vec<Effect> {
    if matches!(read.status, ghostex_gx_protocol::ChatStatus::Error) {
        page_failed(state, context, request_id);
        return Vec::new();
    }
    if let Some(effects) = page_numbers::settled(state, read, request_id, context) {
        return effects;
    }
    let Some(page) = state
        .messages
        .older
        .page
        .take_if(|page| page.request_id == request_id)
    else {
        return Vec::new();
    };
    let span = PageSpan {
        before_offset: page.before_offset,
        limit: page.limit,
        whole: page.whole,
    };
    page_numbers::page_came(state, context, span, &read.messages);
    let more = page_has_more(
        PageBoundary {
            message_count: read.messages.len(),
            has_more: read.has_more,
            has_more_exact: read.has_more_exact,
            before_offset: read.before_offset,
        },
        Some(page.before_offset),
    );
    let messages = &state.messages;
    let places = (
        messages.index_by_id.get(&messages.older.from).copied(),
        messages.index_by_id.get(&page.until).copied(),
    );
    let (Some(from), Some(until)) = places else {
        // Its place is gone: the next window says what is owed.
        return Vec::new();
    };
    let below = &messages.list[until..];
    let mut rows: Vec<ChatRow> = read
        .messages
        .iter()
        .filter(|message| {
            !below
                .iter()
                .any(|row| row.id == message.id && !id_collides(row, message))
        })
        .map(crate::session::merge::shown_row)
        .collect();
    let mut cursor = read.before_offset;
    let mut more = more;
    if page.whole {
        // An older turn in it comes folded, with the next page.
        let last = rows.iter().rposition(|row| opens_turn(row));
        if let Some((at, here)) = last.and_then(|at| Some((at, cursor_at(&rows, at, cursor)?))) {
            rows.drain(..at);
            cursor = here;
            more = true;
        }
    }
    if page.turn_start {
        return turn_start_settled(state, rows, cursor, more, context);
    }
    place(state, rows, from, until, cursor, more);
    let older = &mut state.messages.older;
    older.failures = 0;
    let moved = cursor < page.before_offset;
    if !more || !moved || older.examined >= INITIAL_LIMIT {
        finish(state, more);
        return Vec::new();
    }
    next_page(state, context)
}

/// What opens the turn goes above the confirmed rows, like history that was paged in.
fn turn_start_settled(
    state: &mut ChatState,
    rows: Vec<ChatRow>,
    cursor: u64,
    more: bool,
    context: &ChatContext,
) -> Vec<Effect> {
    if state.messages.older.above == Above::Nothing && !rows.is_empty() {
        let prefix = rows.len();
        set_list(state, rows, 0);
        let messages = &mut state.messages;
        messages.history_epoch = messages.position.epoch;
        messages.history_prefix_count += prefix;
        messages.before_offset = cursor;
        messages.has_more = more;
        messages.older.above = Above::TurnStart;
    }
    next_page(state, context)
}

/// Puts `rows` above the list's row at `keep`, in the place of what is there.
fn set_list(state: &mut ChatState, rows: Vec<ChatRow>, keep: usize) {
    let messages = &mut state.messages;
    for row in &rows {
        messages.note_arrival(row, false);
    }
    let before = messages.list.clone();
    let mut list = rows;
    // A row that is there and the same stays the same one.
    for row in &mut list {
        if let Some(there) = messages
            .index_by_id
            .get(&row.id)
            .and_then(|at| before.get(*at))
        {
            if **there == **row {
                *row = Arc::clone(there);
            }
        }
    }
    list.extend(before[keep..].iter().cloned());
    messages.replace_list(&list);
    messages.new_composition_identity();
    let gone: Vec<String> = before
        .iter()
        .filter(|row| !messages.index_by_id.contains_key(&row.id))
        .map(|row| row.id.clone())
        .collect();
    for id in &gone {
        state.transcript_view.projected.remove(id);
    }
}

/// A page's rows take the place of the confirmed ones from `from` to `until`, and of what stood above for
/// the same part of the chat.
fn place(
    state: &mut ChatState,
    rows: Vec<ChatRow>,
    from: usize,
    until: usize,
    cursor: u64,
    more: bool,
) {
    let messages = &state.messages;
    let above = &messages.list[..from];
    let meets = rows.iter().find_map(|row| {
        above
            .iter()
            .position(|there| there.id == row.id)
            .filter(|at| !id_collides(&above[*at], row))
    });
    // With the chat's beginning in, nothing stands above it.
    let stays = if more { meets.unwrap_or(from) } else { 0 };
    let replaced = rows_behind(messages.list[from..until].iter().map(|row| &**row));
    let examined = rows_behind(rows.iter().map(|row| &**row));
    let first = rows
        .first()
        .map_or_else(|| messages.list[until].id.clone(), |row| row.id.clone());
    let mut list: Vec<ChatRow> = above[..stays].to_vec();
    list.extend(rows);
    set_list(state, list, until);
    let messages = &mut state.messages;
    let prefix = messages.history_prefix_count.min(stays);
    messages.history_prefix_count = prefix;
    if prefix == 0 {
        messages.history_epoch = None;
    }
    let older = &mut messages.older;
    older.from = first;
    older.cursor = cursor;
    older.examined = older.examined.saturating_sub(replaced) + examined;
    if meets.is_some() && older.above == Above::Gap {
        // The saved rows join on: they are part of the window again.
        older.above = Above::Joins;
        older.kept_copy = None;
        messages.history_prefix_count = 0;
        messages.history_epoch = None;
    } else if stays == 0 {
        older.above = Above::Nothing;
    }
    // The window begins with what joins on above, or with the page.
    let joined = older.above == Above::Joins && stays > messages.history_prefix_count;
    if !joined && older.above != Above::TurnStart {
        messages.before_offset = cursor;
        messages.has_more = more;
    }
    sync_window(state, (!joined).then_some((cursor, more)));
}

/// The retained window holds the same rows as the list, without paged-in history.
fn sync_window(state: &mut ChatState, begins: Option<(u64, bool)>) {
    let messages = &mut state.messages;
    let Some(window) = messages.snapshot.as_mut() else {
        return;
    };
    window.rows = messages.list[messages.history_prefix_count.min(messages.list.len())..].to_vec();
    if let Some((cursor, more)) = begins {
        window.result.before_offset = cursor;
        window.result.has_more = more;
        window.result.has_more_exact = Some(true);
    }
    messages.authoritative_revision += 1;
}

/// The window is as long as one read of it.
fn finish(state: &mut ChatState, more: bool) {
    let messages = &state.messages;
    if messages.older.above == Above::Gap {
        // They never met: the saved rows end before this window begins, and go as they always did.
        let at = messages.history_prefix_count;
        let cursor = messages.older.cursor;
        set_list(state, Vec::new(), at);
        let messages = &mut state.messages;
        messages.history_prefix_count = 0;
        messages.history_epoch = None;
        messages.before_offset = cursor;
        messages.has_more = more;
    }
    settle_owed(state);
}
