//! The search over everything: what it asks for, what came back, and the order it shows. Names are
//! matched here on each key press (names.rs); the words said in chats come from each computer's own
//! chat index (`/api/searchChats`). The rows are built in search_rows.rs.
//!
//! CDXC:QuickAccess 2026-12-25 DECISION:
//! User: "yo i like something about t3code which is that their cmd + k searches everything. can we please implement something like this? I hate how ours is split between different things ... it even searches in messages so u can jump to thread easily. please also i want the agent that handles this to make it as performant as possible". Of the choices shown the user took: the commands before anything is typed, one list with a heading per kind (names first, messages in a group of their own), and a preview at the right on Space.
//!
//! CDXC:QuickAccess 2026-12-25 WHY:
//! No key press waits on a timer. Each computer has at most one message search running; the newest
//! query goes out when its answer lands. So a slow computer never holds up another one, and typing
//! fast never queues searches nobody will read.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{json, Value};

use super::controller::{QuickAccessContext, QuickAccessController, QuickAccessEffect};
use super::names::{parse_history_id, ComputerNames};
use super::pages::PageSearch;
use super::preview::PreviewState;
use super::wire::QuickAccessGroup;
use crate::sidebar_view::text::js_trim;
use crate::{is_pending_session_id, SessionKey};

/// Chats with matching messages asked of each computer, the most gxserver answers.
const MESSAGE_HITS: u64 = 50;

/// Why a computer's messages are not in the results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsearched {
    Offline,
    /// Its Ghostex is older than the search.
    Old,
    Failed,
}

impl Unsearched {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "offline" => Self::Offline,
            "old" => Self::Old,
            _ => Self::Failed,
        }
    }
}

/// One computer's message search.
#[derive(Clone, Debug, Default)]
pub(crate) struct MessageSearch {
    /// The request out now: its id and query.
    running: Option<(String, String)>,
    /// The query `hits` answer.
    pub(crate) query: String,
    pub(crate) hits: Vec<Value>,
    unsearched: Option<Unsearched>,
    /// Chats read so far and in all, while its index is still being built.
    building: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SearchState {
    /// By machine id, `""` for this computer.
    pub(crate) names: BTreeMap<String, ComputerNames>,
    names_requests: BTreeMap<String, String>,
    pub(crate) messages: BTreeMap<String, MessageSearch>,
    pub(crate) pages: BTreeMap<String, PageSearch>,
    /// The closed chats (history ids) opened again or deleted since the search opened: they leave
    /// the list before their computer's next answer does.
    pub(crate) gone: BTreeSet<String>,
    /// Each group's rows as last shown.
    shown: Vec<(String, Vec<String>)>,
    /// Full row keys, so an ID shared by two computers never collapses their chats.
    pub(crate) exact: Vec<String>,
    /// An outstanding command can outlive the hit, even across a settings change.
    pub(crate) id_hits: Arc<BTreeSet<String>>,
    /// CDXC:QuickAccess 2026-12-29 DECISION:
    /// A preview issued for an ID hit keeps that chat alongside the visible rows even
    /// when it now matches only by name, below the display or preparation limit.
    pub(crate) previewed: BTreeSet<String>,
    /// Losing a chosen result is not the deliberate advance after Cmd+Enter.
    pub(crate) lost_choice: bool,
    /// The rows the user is moving over, which later answers must not move.
    held: Option<Vec<(String, Vec<String>)>>,
    pub(crate) preview: PreviewState,
}

impl SearchState {
    /// The window opened: nothing asked for before it counts.
    pub(crate) fn opened(&mut self) {
        self.names_requests.clear();
        self.messages.clear();
        self.pages.clear();
        self.gone.clear();
        self.shown.clear();
        self.id_hits = Arc::default();
        self.release_order();
        self.preview = PreviewState::default();
    }

    /// The query, kind or a filter changed: the list starts over.
    pub(crate) fn release_order(&mut self) {
        self.lost_choice = false;
        self.exact.clear();
        self.previewed.clear();
        self.held = None;
    }

    /// The user chose a row, so the ones on screen stay where they are.
    pub(crate) fn hold_order(&mut self) {
        self.lost_choice = false;
        if self.held.is_none() {
            self.held = Some(self.shown.clone());
        }
    }

    /// The key of the row after `key` on screen, or the one before when it is the last.
    pub(crate) fn next_row(&self, key: &str) -> String {
        let keys: Vec<&String> = self.shown.iter().flat_map(|(_, rows)| rows).collect();
        keys.iter()
            .position(|shown| shown.as_str() == key)
            .and_then(|at| keys.get(at + 1).or_else(|| keys.get(at.checked_sub(1)?)))
            .map(|key| key.to_string())
            .unwrap_or_default()
    }

    /// The keys of the rows after and before `key` on screen.
    pub(crate) fn rows_beside(&self, key: &str) -> [Option<&str>; 2] {
        let keys: Vec<&str> = self
            .shown
            .iter()
            .flat_map(|(_, rows)| rows)
            .map(String::as_str)
            .collect();
        let at = keys.iter().position(|shown| *shown == key);
        [
            at.and_then(|at| keys.get(at + 1).copied()),
            at.and_then(|at| keys.get(at.checked_sub(1)?).copied()),
        ]
    }

    /// `groups` in the held order, at most `cap` rows each. Rows that arrived since are added
    /// under a heading of their own at the end.
    pub(crate) fn arrange(
        &mut self,
        groups: Vec<(QuickAccessGroup, usize)>,
        had_ids: bool,
    ) -> Vec<QuickAccessGroup> {
        // CDXC:QuickAccess 2026-12-29 DECISION:
        // After a choice a late exact ID leads the names without evicting any of them.
        // A repeated Chats heading still has just one count of hidden chats.
        let chats = groups.iter().find(|(g, _)| g.key == "chats");
        let total = chats.map_or(0, |(g, cap)| g.rows.len().min(*cap) + g.more as usize);
        if let (Some(held), Some((names, _))) = (&mut self.held, chats) {
            if had_ids && self.exact.is_empty() {
                // Reset only the ordering of chats. A promoted title can still match by name.
                for (group, keys) in held.iter_mut() {
                    if group.strip_suffix(LATE).unwrap_or(group) == "chats" {
                        keys.sort_by_cached_key(|key| {
                            names.rows.iter().position(|row| row.key() == key)
                        });
                    }
                }
            } else if !self.exact.is_empty() {
                for (_, keys) in held.iter_mut() {
                    keys.retain(|key| !self.exact.contains(key));
                }
                if let Some((_, keys)) = held.iter_mut().find(|(k, _)| k == "chats") {
                    keys.splice(..0, self.exact.iter().cloned());
                } else {
                    held.push(("chats".into(), self.exact.clone()));
                }
            }
        }
        let mut arranged = match &self.held {
            None => groups
                .into_iter()
                .map(|(mut group, cap)| {
                    group.rows.truncate(cap);
                    group
                })
                .collect(),
            Some(held) => arrange_held(held, groups, &self.previewed),
        };
        self.note_shown(&arranged);
        self.previewed
            .retain(|key| self.shown.iter().any(|(_, rows)| rows.contains(key)));
        self.exact
            .retain(|key| self.shown.iter().any(|(_, rows)| rows.contains(key)));
        for key in &self.exact {
            if !self.id_hits.contains(key) {
                Arc::make_mut(&mut self.id_hits).insert(key.clone());
            }
        }
        if let Some(held) = self.held.take() {
            if !self.exact.is_empty() || !self.previewed.is_empty() {
                let mut chats = arranged
                    .iter_mut()
                    .filter(|g| g.key.strip_suffix(LATE).unwrap_or(&g.key) == "chats");
                if let Some(first) = chats.next() {
                    let shown = first.rows.len() + chats.map(|g| g.rows.len()).sum::<usize>();
                    first.more = total.saturating_sub(shown) as u64;
                }
            }
            self.held = Some(self.with_reopening(held));
        }
        arranged
    }

    /// The rows shown, and the place of every chat that was reopened and is not back yet as an open
    /// one: it returns to where it was.
    fn with_reopening(&self, held: Vec<(String, Vec<String>)>) -> Vec<(String, Vec<String>)> {
        let mut next = self.shown.clone();
        for (place, (group, keys)) in held.iter().enumerate() {
            for (at, key) in keys.iter().enumerate() {
                let Some(history_id) = chat_row(key).and_then(|chat| chat.strip_prefix("closed:"))
                else {
                    continue;
                };
                if !self.gone.contains(history_id) {
                    continue;
                }
                match next.iter_mut().find(|(shown, _)| shown == group) {
                    Some((_, rows)) => {
                        match rows
                            .iter_mut()
                            .find(|row| reopened_as(row, history_id, &held))
                        {
                            // The sidebar's stand-in while the chat reopens keeps the place for it.
                            Some(row) if is_stand_in(row) => *row = key.clone(),
                            Some(_) => {}
                            None => rows.insert(at.min(rows.len()), key.clone()),
                        }
                    }
                    None => next.insert(place.min(next.len()), (group.clone(), vec![key.clone()])),
                }
            }
        }
        next
    }

    pub(crate) fn note_shown(&mut self, groups: &[QuickAccessGroup]) {
        self.shown = groups
            .iter()
            .map(|group| {
                (
                    group.key.clone(),
                    group.rows.iter().map(|row| row.key().to_string()).collect(),
                )
            })
            .collect();
    }
}

/// The chat of a row that is one, not of a message in it (those stay as they are).
fn chat_row(row: &str) -> Option<&str> {
    QuickAccessController::chat_of_row(row)
        .filter(|(message_id, _)| message_id.is_empty())
        .map(|(_, chat)| chat)
}

/// Whether `row` is what became of the closed chat `history_id`: an open chat of its project that
/// was not there when the order was held. Reopening gives a chat a new id.
fn reopened_as(row: &str, history_id: &str, held: &[(String, Vec<String>)]) -> bool {
    let open = chat_row(row)
        .and_then(|chat| chat.strip_prefix("open:"))
        .and_then(SessionKey::parse_sidebar_session_id);
    let (Some(open), Some(closed)) = (open, parse_history_id(history_id)) else {
        return false;
    };
    open.machine == closed.machine
        && open.project_id == closed.project_id
        && !held
            .iter()
            .any(|(_, keys)| keys.iter().any(|key| key == row))
}

fn is_stand_in(row: &str) -> bool {
    chat_row(row)
        .and_then(|chat| chat.strip_prefix("open:"))
        .and_then(SessionKey::parse_sidebar_session_id)
        .is_some_and(|session| is_pending_session_id(&session.session_id))
}

fn arrange_held(
    held: &[(String, Vec<String>)],
    groups: Vec<(QuickAccessGroup, usize)>,
    previewed: &BTreeSet<String>,
) -> Vec<QuickAccessGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut headers: BTreeMap<String, QuickAccessGroup> = BTreeMap::new();
    let mut rows = BTreeMap::new();
    let mut fresh: Vec<(String, String)> = Vec::new();
    for (mut group, cap) in groups {
        for (at, row) in std::mem::take(&mut group.rows).into_iter().enumerate() {
            let key = row.key().to_string();
            if at < cap || previewed.contains(&key) {
                fresh.push((group.key.clone(), key.clone()));
            }
            rows.insert(key, row);
        }
        order.push(group.key.clone());
        headers.insert(group.key.clone(), group);
    }
    let mut arranged: Vec<QuickAccessGroup> = Vec::new();
    for (key, keys) in held {
        let mut kept = keys
            .iter()
            .filter_map(|key| {
                rows.remove(key).or_else(|| {
                    let history_id = chat_row(key)?.strip_prefix("closed:")?;
                    let open = rows
                        .keys()
                        .find(|row| reopened_as(row, history_id, held))?
                        .clone();
                    rows.remove(&open)
                })
            })
            .collect::<Vec<_>>();
        if kept.is_empty() {
            continue;
        }
        // A group held twice (its late rows got a second heading) shows its "more" once.
        let home = key.strip_suffix(LATE).unwrap_or(key);
        let Some(header) = headers.get_mut(home) else {
            continue;
        };
        let mut group = header.clone();
        header.more = 0;
        group.key = key.clone();
        group.rows.append(&mut kept);
        arranged.push(group);
    }
    for home in &order {
        let mut late: Vec<_> = fresh
            .iter()
            .filter(|(group, _)| group == home)
            .filter_map(|(_, key)| rows.remove(key))
            .collect();
        if late.is_empty() {
            continue;
        }
        let late_key = format!("{home}{LATE}");
        if let Some(last) = arranged
            .last_mut()
            .filter(|last| last.key == *home || last.key == late_key)
        {
            last.rows.append(&mut late);
            continue;
        }
        let Some(header) = headers.get(home) else {
            continue;
        };
        let mut group = header.clone();
        group.key = if arranged.iter().any(|group| group.key == *home) {
            late_key
        } else {
            home.clone()
        };
        group.rows = late;
        arranged.push(group);
    }
    arranged
}

/// Ends the key of a group's second part, whose rows arrived while the order was held.
const LATE: &str = "\u{1f}late";

impl QuickAccessController {
    /// Asks every reachable computer for the names that changed since they were last read.
    pub(crate) fn request_names(
        &mut self,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        for machine in searched_machines(context) {
            if self.search.names_requests.contains_key(&machine) {
                continue;
            }
            let request_id = self.next_request_id("search-names", context.clock);
            let known = self
                .search
                .names
                .get(&machine)
                .map_or_else(|| json!({}), ComputerNames::known);
            self.search
                .names_requests
                .insert(machine.clone(), request_id.clone());
            effects.push(QuickAccessEffect::Post(for_machine(
                json!({
                    "known": known,
                    "requestId": request_id,
                    "type": "requestSearchNames",
                    "work": true,
                }),
                &machine,
            )));
        }
    }

    /// `searchNamesResult`. Returns whether the list may have changed.
    pub(crate) fn receive_names(&mut self, message: &Value) -> bool {
        let machine = message["machineId"].as_str().unwrap_or("").to_string();
        if self.search.names_requests.get(&machine).map(String::as_str)
            != message["requestId"].as_str()
        {
            return false;
        }
        self.search.names_requests.remove(&machine);
        let names = self.search.names.entry(machine).or_default();
        let before = names.known();
        names.receive(message);
        before != names.known()
    }

    /// Sends the query to every computer not already searching.
    pub(crate) fn request_messages(
        &mut self,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        let query = js_trim(&self.query).to_string();
        if query.is_empty() || !self.searches_chats() {
            return;
        }
        for machine in searched_machines(context) {
            let search = self.search.messages.entry(machine.clone()).or_default();
            if search.running.is_some() || search.query == query {
                continue;
            }
            let request_id = self.next_request_id("chat-search", context.clock);
            if let Some(search) = self.search.messages.get_mut(&machine) {
                search.running = Some((request_id.clone(), query.clone()));
            }
            effects.push(QuickAccessEffect::Post(for_machine(
                json!({
                    "limit": MESSAGE_HITS,
                    "query": query,
                    "requestId": request_id,
                    "type": "requestChatSearch",
                }),
                &machine,
            )));
        }
    }

    /// `chatSearchResult`: the hits, or why there are none (`error`: `offline`, `old`, `failed`).
    pub(crate) fn receive_messages(
        &mut self,
        message: &Value,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) -> bool {
        let machine = message["machineId"].as_str().unwrap_or("");
        let Some(search) = self.search.messages.get_mut(machine) else {
            return false;
        };
        let Some((_, query)) = search
            .running
            .take_if(|(id, _)| Some(id.as_str()) == message["requestId"].as_str())
        else {
            return false;
        };
        search.query = query;
        search.hits = message["results"].as_array().cloned().unwrap_or_default();
        search.unsearched = message["error"].as_str().map(Unsearched::parse);
        let index = &message["index"];
        search.building = (index["ready"] == Value::Bool(false)).then(|| {
            (
                index["checkedSessions"].as_u64().unwrap_or(0),
                index["totalSessions"].as_u64().unwrap_or(0),
            )
        });
        self.request_messages(context, effects);
        true
    }

    /// Whether an answer for the query on screen is still to come.
    pub(crate) fn messages_loading(&self) -> bool {
        self.search
            .messages
            .values()
            .any(|search| search.running.is_some())
    }

    /// Lines under the results: the computers whose messages are not in them, and why.
    ///
    /// CDXC:QuickAccess 2026-12-28 DECISION:
    /// User, on the lines "<computer> is offline. Its messages are not searched.": "maybe hide these". An offline computer is left out of the search without a word.
    pub(crate) fn search_notes(&self, context: &QuickAccessContext<'_>) -> Vec<String> {
        if js_trim(&self.query).is_empty() || !self.searches_chats() {
            return self.page_notes(context);
        }
        let mut notes = Vec::new();
        for machine in &context.data.machines {
            if !machine.online {
                continue;
            }
            let why = self
                .search
                .messages
                .get(&machine.id)
                .and_then(|search| search.unsearched);
            let name = &machine.name;
            match why {
                Some(Unsearched::Old) => notes.push(format!(
                    "{name} needs a newer Ghostex before its messages can be searched."
                )),
                Some(Unsearched::Failed) => notes.push(format!(
                    "{name} did not answer. Its messages are not searched."
                )),
                Some(Unsearched::Offline) | None => {}
            }
        }
        let here = self.search.messages.get("");
        if here.is_some_and(|search| search.unsearched.is_some()) {
            notes.push("The messages on this computer could not be searched.".to_string());
        }
        if let Some((checked, total)) = here
            .and_then(|search| search.building)
            .filter(|(_, total)| *total > 0)
        {
            notes.push(format!(
                "Still reading your older chats ({checked} of {total}). Some messages are not found yet."
            ));
        }
        notes
    }
}

/// This computer (`""`) and the connected ones that are reachable.
pub(crate) fn searched_machines(context: &QuickAccessContext<'_>) -> Vec<String> {
    std::iter::once(String::new())
        .chain(
            context
                .data
                .machines
                .iter()
                .filter(|machine| machine.online)
                .map(|machine| machine.id.clone()),
        )
        .collect()
}

/// `message` for the host to ask of `machine`.
pub(crate) fn for_machine(mut message: Value, machine: &str) -> Value {
    if !machine.is_empty() {
        message["machineId"] = json!(machine);
    }
    message
}
