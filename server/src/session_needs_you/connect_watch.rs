//! Looks whether the connections the user was asked for work (connect.rs), tells their cards how
//! far they are (`needsYou.connections` on the chat frame), and settles the row once one works, so
//! nobody has to press Done.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ghostex_gx_chat_core::extras::connect_card::{GithubToClaude, Step, GITHUB_CLAUDE_COMMAND};
use serde_json::{json, Map, Value};

use super::store::NeedsYouRecord;
use crate::claude_cloud::{repository_access, RepoAccess};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

const TICK: Duration = Duration::from_secs(2);
/// After a page was opened the user is at it, so the card should move on at once.
const LOOK_OPENED: Duration = Duration::from_secs(4);
const OPENED_FOR: Duration = Duration::from_secs(10 * 60);
/// The user can connect it without the card's buttons too.
const LOOK_WAITING: Duration = Duration::from_secs(2 * 60);
const LOOK_OLD: Duration = Duration::from_secs(10 * 60);
const OLD_AFTER: Duration = Duration::from_secs(60 * 60);
/// How long a page is open before the card says what is still missing.
const MISSING_AFTER: Duration = Duration::from_secs(90);
/// Looks without an answer in a row before the card says it can't check.
const UNKNOWN_AFTER: u32 = 3;
/// The open rows are read again this often, for one that moved, closed or was answered.
const FIND_ROWS: Duration = Duration::from_secs(60);
/// The user sees that it is connected before the card goes.
const DONE_SHOWS: Duration = Duration::from_millis(1_500);

/// Rows may have changed: read them on the next tick.
static WAKE: AtomicBool = AtomicBool::new(true);

pub(super) fn wake() {
    WAKE.store(true, Ordering::Relaxed);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    /// The chat whose Inbox shows it: the coordinator's for an ask of its thread.
    chat: (String, String),
    /// The coordinator's item it is on.
    item: Option<String>,
    tag: String,
}

struct Card {
    connection: GithubToClaude,
    account: String,
    rows: Vec<Row>,
    /// What is still to do, as last seen.
    step: Option<Step>,
    unknown_looks: u32,
    done: bool,
    opened: Option<Instant>,
    found: Instant,
    looked: Option<Instant>,
    /// What the chats were last told.
    told: Value,
}

impl Card {
    fn new(connection: GithubToClaude, account: String) -> Self {
        Self {
            connection,
            account,
            rows: Vec::new(),
            step: None,
            unknown_looks: 0,
            done: false,
            opened: None,
            found: Instant::now(),
            looked: None,
            told: Value::Null,
        }
    }

    fn phase(&self) -> &'static str {
        match self.opened.map(|at| at.elapsed()) {
            Some(open) if open < MISSING_AFTER => "waiting",
            _ if self.unknown_looks >= UNKNOWN_AFTER
                || (self.step.is_none() && self.looked.is_some()) =>
            {
                "unknown"
            }
            Some(_) => "missing",
            None => "ask",
        }
    }

    fn value(&self) -> Value {
        json!({
            "account": self.account,
            "step": if self.done { "done" } else { self.step.map_or("", Step::as_str) },
            "phase": self.phase(),
        })
    }

    fn is_due(&self) -> bool {
        let every = match self.opened {
            Some(at) if at.elapsed() < OPENED_FOR => LOOK_OPENED,
            _ if self.found.elapsed() > OLD_AFTER => LOOK_OLD,
            _ => LOOK_WAITING,
        };
        !self.done && self.looked.is_none_or(|at| at.elapsed() >= every)
    }

    /// Takes what a look found.
    fn saw(&mut self, access: RepoAccess) {
        self.looked = Some(Instant::now());
        let step = match access {
            RepoAccess::Readable => {
                self.done = true;
                return;
            }
            RepoAccess::NoGithub => Step::Github,
            RepoAccess::NoApp => Step::Repository,
            RepoAccess::Unknown => {
                self.unknown_looks += 1;
                return;
            }
        };
        self.unknown_looks = 0;
        // The page that was opened was the last step's.
        if self.step.is_some_and(|before| before != step) {
            self.opened = None;
        }
        self.step = Some(step);
    }
}

fn cards() -> MutexGuard<'static, BTreeMap<String, Card>> {
    static CARDS: Mutex<BTreeMap<String, Card>> = Mutex::new(BTreeMap::new());
    CARDS.lock().unwrap_or_else(|error| error.into_inner())
}

/// The connections `needsYou`'s cards of this chat wait for, by their row's command, or `None`.
/// `items` are the chat's open to-dos, which wake the watch for one it does not know yet.
pub(super) fn of_chat(project_id: &str, session_id: &str, items: &Value) -> Option<Value> {
    let cards = cards();
    let unknown = items.as_array().into_iter().flatten().any(|item| {
        item["command"].as_str().is_some_and(|command| {
            command.starts_with(GITHUB_CLAUDE_COMMAND) && !cards.contains_key(command)
        })
    });
    if unknown {
        wake();
    }
    let found: Map<String, Value> = cards
        .iter()
        .filter(|(_, card)| {
            card.rows
                .iter()
                .any(|row| row.chat.0 == project_id && row.chat.1 == session_id)
        })
        .map(|(command, card)| (command.clone(), card.value()))
        .collect();
    (!found.is_empty()).then_some(Value::Object(found))
}

/// The user opened the page of `command`'s next step.
pub(super) fn opened(state: &AppState, command: &str) {
    let chats = {
        let mut cards = cards();
        let Some(card) = cards.get_mut(command) else {
            return wake();
        };
        card.opened = Some(Instant::now());
        card.told = card.value();
        chats_of(card)
    };
    republish(state, chats);
}

fn chats_of(card: &Card) -> Vec<(String, String)> {
    let mut chats: Vec<_> = card.rows.iter().map(|row| row.chat.clone()).collect();
    chats.sort();
    chats.dedup();
    chats
}

fn republish(state: &AppState, chats: Vec<(String, String)>) {
    for (project_id, session_id) in chats {
        crate::server::republish_session_chat(state, &project_id, &session_id);
    }
}

pub(crate) fn start(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut found_at: Option<Instant> = None;
        loop {
            tokio::time::sleep(TICK).await;
            let woken = WAKE.swap(false, Ordering::Relaxed);
            let waiting = !cards().is_empty();
            let find = woken || (waiting && found_at.is_none_or(|at| at.elapsed() >= FIND_ROWS));
            if !find && !waiting {
                continue;
            }
            if find {
                found_at = Some(Instant::now());
            }
            let looker = state.clone();
            let done = tokio::task::spawn_blocking(move || {
                if find {
                    find_rows(&looker);
                }
                look(&looker)
            })
            .await
            .unwrap_or_default();
            if done.is_empty() {
                continue;
            }
            tokio::time::sleep(DONE_SHOWS).await;
            for row in done {
                settle(&state, row).await;
            }
            wake();
        }
    });
}

/// Looks at every connection that is due, and tells the chats what changed. The rows of those that
/// work now are answered. Blocking.
fn look(state: &AppState) -> Vec<Row> {
    let due: Vec<(String, GithubToClaude)> = cards()
        .iter()
        .filter(|(_, card)| card.is_due())
        .map(|(command, card)| (command.clone(), card.connection.clone()))
        .collect();
    for (command, connection) in due {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            break;
        };
        let access = repository_access(
            &state.paths.home_dir,
            &db,
            &connection.account,
            &connection.repo,
        );
        if let Some(card) = cards().get_mut(&command) {
            card.saw(access);
        }
    }
    let mut changed = Vec::new();
    let mut done = Vec::new();
    for card in cards().values_mut() {
        let value = card.value();
        if card.told != value {
            card.told = value;
            changed.extend(chats_of(card));
            if card.done {
                done.extend(card.rows.iter().cloned());
            }
        }
    }
    changed.sort();
    changed.dedup();
    republish(state, changed);
    done
}

/// Reads the open rows that ask for a connection. Blocking.
fn find_rows(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return wake();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let chats = |sql: &str| -> Vec<(String, String)> {
        db.prepare(sql)
            .and_then(|mut statement| {
                statement
                    .query_map([GITHUB_CLAUDE_COMMAND], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut found: BTreeMap<String, (GithubToClaude, Vec<Row>)> = BTreeMap::new();
    let mut add = |title: &str, command: &str, row: Row| {
        if title != GithubToClaude::TITLE {
            return;
        }
        if let Some(connection) = GithubToClaude::parse(command) {
            found
                .entry(connection.command())
                .or_insert_with(|| (connection, Vec::new()))
                .1
                .push(row);
        }
    };
    for chat in chats(
        "SELECT projectId, sessionId FROM sessions WHERE instr(runtimeSettingsJson, ?1) > 0 AND lifecycleState != 'stopped'",
    ) {
        let Ok(Some(session)) = repository.get_session(&chat.0, &chat.1) else {
            continue;
        };
        for item in NeedsYouRecord::of(&session).open {
            let row = Row {
                chat: chat.clone(),
                item: None,
                tag: item.tag.clone(),
            };
            add(&item.title, &item.command, row);
        }
    }
    for chat in chats(
        "SELECT DISTINCT coordinatorProjectId, coordinatorSessionId FROM coordinator_work_items WHERE droppedAt IS NULL AND instr(asksJson, ?1) > 0",
    ) {
        for item in crate::coordinators::list_work_items(&db, &chat).unwrap_or_default() {
            for ask in item
                .asks
                .iter()
                .filter(|ask| item.dropped_at.is_none() && ask.is_open())
            {
                let row = Row {
                    chat: chat.clone(),
                    item: Some(item.reference()),
                    tag: ask.tag.clone(),
                };
                add(&ask.text, &ask.command, row);
            }
        }
    }
    let mut cards = cards();
    cards.retain(|command, _| found.contains_key(command));
    for (command, (connection, rows)) in found {
        let card = cards.entry(command).or_insert_with(|| {
            let account = super::connect::account_label(&db, &connection.account);
            Card::new(connection, account)
        });
        // A chat that just got the card is told how far it is, and a row that is still open long
        // after its connection worked is settled again.
        let unsettled = card.done && card.looked.is_some_and(|at| at.elapsed() >= FIND_ROWS);
        if card.rows != rows || unsettled {
            card.rows = rows;
            card.told = Value::Null;
            card.looked = card.looked.map(|_| Instant::now());
        }
    }
}

/// Settles the row of a connection that works: its agent reads Done and goes on. A cloud chat has
/// no agent that could read it before it runs, so its own start is tried again.
async fn settle(state: &Arc<AppState>, row: Row) {
    let (project_id, session_id) = row.chat.clone();
    if row.item.is_none() {
        let (state, tag) = (state.clone(), row.tag.clone());
        let chat = row.chat.clone();
        let restarted =
            tokio::task::spawn_blocking(move || restart_cloud_chat(&state, &chat, &tag))
                .await
                .unwrap_or(false);
        if restarted {
            return;
        }
    }
    super::runner::finish_elsewhere(
        state,
        &project_id,
        &session_id,
        row.item.as_deref(),
        &row.tag,
    )
    .await;
}

/// Whether the row was on a cloud chat, which is settled and started again then. Blocking.
fn restart_cloud_chat(state: &AppState, chat: &(String, String), tag: &str) -> bool {
    {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return false;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let Ok(Some(session)) = repository.get_session(&chat.0, &chat.1) else {
            return false;
        };
        if crate::claude_cloud::session_cloud_record(&session).is_none() {
            return false;
        }
        let params = json!({
            "projectId": chat.0,
            "sessionId": chat.1,
            "op": "done",
            "tag": tag,
        });
        let _ = super::api::handle_needs_you_request_with_window(
            state,
            &crate::security::Principal::LocalAgent,
            &db,
            &repository,
            params.as_object().unwrap_or(&Map::new()),
            None,
        );
    }
    crate::claude_cloud::start_again(state, &chat.0, &chat.1);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Card {
        Card::new(
            GithubToClaude::new("claude-1", "maddada/Ghostex").unwrap(),
            "me@example.com".to_string(),
        )
    }

    /// Only a clear yes settles the row: a wrong one tells the agent to go on without access.
    #[test]
    fn a_connection_is_done_only_when_the_repository_can_be_read() {
        let mut card = card();
        for access in [RepoAccess::NoGithub, RepoAccess::NoApp, RepoAccess::Unknown] {
            card.saw(access);
            assert!(!card.done, "{access:?}");
        }
        assert_eq!(card.step, Some(Step::Repository));
        card.saw(RepoAccess::Readable);
        assert!(card.done);
        assert_eq!(card.value()["step"], "done");
        assert!(!card.is_due());
    }

    #[test]
    fn the_next_step_asks_again_after_the_first_one() {
        let mut card = card();
        card.saw(RepoAccess::NoGithub);
        assert_eq!(card.phase(), "ask");
        card.opened = Some(Instant::now());
        assert_eq!(card.phase(), "waiting");
        card.saw(RepoAccess::NoApp);
        assert_eq!((card.phase(), card.step), ("ask", Some(Step::Repository)));
        // One look without an answer is no reason to hand the check to the user.
        card.saw(RepoAccess::Unknown);
        assert_eq!(card.phase(), "ask");
        card.saw(RepoAccess::Unknown);
        card.saw(RepoAccess::Unknown);
        assert_eq!(card.phase(), "unknown");
    }
}
