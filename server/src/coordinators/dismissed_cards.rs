//! The threads' cards the user dismissed in their coordinator's chat (relay.rs builds the cards).
//!
//! CDXC:Coordinators 2026-12-27 DECISION:
//! User, of a thread's usage limit card in a coordinator's chat: "i need to have option to get rid
//! of this question in my transcript pls" and "pls allow me to dismiss etc". Every card a thread's
//! wait puts in its coordinator's chat can be dismissed there. That answers nothing: the thread goes
//! on waiting, an approval is neither given nor refused, and the thread's own chat keeps the card.
//! It is kept here, with the coordinator, so the card is gone on every computer and phone and stays
//! gone after a restart, until the thread asks for something else. Only the user can dismiss one.
//!
//! CDXC:Coordinators 2026-12-27 WHY:
//! A card read off a thread's screen gets a new key whenever gxserver starts again (its
//! `detectedAt` is kept in memory only), so the key alone would bring every dismissed one back.
//! `same_wait` says what such a card asks; it counts as the dismissed one until the thread has run
//! again, which is the only way for it to ask the same thing a second time. A card that merely
//! disappears (a restart, a computer that did not answer) forgets nothing. A stored prompt's key
//! survives a restart, so that kind goes by its key alone: the same command asked again is new.
//! SEE-ALSO: packages/gx-chat-core/src/extras/relayed_approvals.rs (`dismiss`, the quiet line),
//! server/src/secret_requests/store.rs (`put_away`: a thread's secret, which ends with gxserver).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::records::SessionKey;
use crate::domain::DomainStateError;
use crate::server::AppState;

/// The dismissed cards, in the coordinator session's runtime settings.
const RUNTIME_KEY: &str = "sessionChatDismissedCards";
/// The `answerSessionChatPrompt` kind that dismisses a card and brings it back.
pub(crate) const DISMISS_CARD_KIND: &str = "dismissCard";
/// How the chat core names a thread's secret request beside the cards' own keys.
const SECRET_KEY: &str = "secret:";
/// Dismissals kept per coordinator, the newest.
const KEPT: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DismissedCard {
    /// The thread's computer, empty for this one.
    #[serde(default)]
    server_id: String,
    project_id: String,
    session_id: String,
    key: String,
    /// What the card asks ([`same_wait`]); empty for one that goes by its key alone.
    #[serde(default)]
    same: String,
    at: String,
}

impl DismissedCard {
    fn is_of(&self, value: &Value) -> bool {
        self.server_id == text(value, "serverId")
            && self.project_id == text(value, "projectId")
            && self.session_id == text(value, "sessionId")
    }

    fn is(&self, card: &Value) -> bool {
        self.is_of(card)
            && (self.key == text(card, "key")
                || !self.same.is_empty() && self.same == same_wait(card))
    }

    /// A usage limit's own episode names it for as long as it lasts, so a thread that tries again
    /// in between and stops at the same limit has asked nothing new.
    fn outlives_a_run(&self) -> bool {
        self.same.starts_with(LIMIT)
    }
}

const LIMIT: &str = "limit:";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// What a card built from a thread's screen asks, whatever key it has now; empty for a stored
/// prompt's, whose key stays.
fn same_wait(card: &Value) -> String {
    let notice = &card["notice"];
    if card.get("prompt").is_some_and(Value::is_object) || !notice.is_object() {
        return String::new();
    }
    let kind = text(card, "kind");
    let wait = &notice["accountWait"];
    if kind == "account" && !text(wait, "since").is_empty() {
        return format!("{LIMIT}{}:{}", text(wait, "provider"), text(wait, "since"));
    }
    let labels: Vec<&str> = notice["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|choice| text(choice, "label"))
        .collect();
    // A limit's detail counts down to its reset.
    let detail = if kind == "account" {
        ""
    } else {
        text(notice, "detail")
    };
    super::relay::short_hash(
        &json!([
            kind,
            text(notice, "kind"),
            text(notice, "title"),
            detail,
            text(notice, "command"),
            labels,
        ])
        .to_string(),
    )
}

/// The dismissals `session` (a coordinator's row) holds.
pub(super) fn stored(session: Option<&Value>) -> Vec<DismissedCard> {
    session
        .and_then(|session| session.pointer(&format!("/runtimeSettings/{RUNTIME_KEY}")))
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// Tells a client that this gxserver keeps a Dismiss of the open `card`.
pub(super) fn can_be_dismissed(card: &mut Value) {
    card["canDismiss"] = json!(true);
}

/// Marks the open `cards` that were dismissed (`dismissedAt`), and every open one as dismissible
/// (`canDismiss`, which tells a client this gxserver keeps a Dismiss). Returns the dismissals that
/// are left when some are over: their thread has run again, or its card was answered.
pub(super) fn mark(
    dismissed: &[DismissedCard],
    cards: &mut Value,
    rows: &[Value],
) -> Option<Vec<DismissedCard>> {
    let mut left = dismissed.to_vec();
    left.retain(|gone| {
        let ran = !gone.outlives_a_run()
            && rows
                .iter()
                .any(|row| gone.is_of(row) && row["state"] == "working");
        let answered = cards.as_array().into_iter().flatten().any(|card| {
            gone.is_of(card)
                && gone.key == text(card, "key")
                && (card["status"] == "answeredHere"
                    || card["status"] == "answeredInThread" && !text(card, "answer").is_empty())
        });
        !ran && !answered
    });
    for card in cards.as_array_mut().into_iter().flatten() {
        if card["status"] != "open" {
            continue;
        }
        can_be_dismissed(card);
        if let Some(gone) = left.iter_mut().find(|gone| gone.is(card)) {
            card["dismissedAt"] = json!(gone.at);
            // Its key of now, so it goes by that too from here on.
            gone.key = text(card, "key").to_string();
        }
    }
    (left != dismissed).then_some(left)
}

pub(super) fn save(
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
    dismissed: &[DismissedCard],
) -> rusqlite::Result<()> {
    if dismissed.is_empty() {
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{RUNTIME_KEY}') \
                 WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![coordinator.0, coordinator.1],
        )?;
    } else {
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{RUNTIME_KEY}', json(?3)) \
                 WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![coordinator.0, coordinator.1, json!(dismissed).to_string()],
        )?;
    }
    Ok(())
}

/// The threads whose card on show is dismissed, by the computer and session of the thread (no
/// computer for this one): who dismissed it, and the card's key.
///
/// CDXC:SessionStatus 2026-12-27 DECISION:
/// User picked "Merge, and quiet the number too": a dismissed card's thread no longer counts in the
/// red number on its coordinator in the sidebar, as a snoozed one does not. It goes out as the same
/// `waitSnoozed` (session_snoozed_waits.rs), beside an unchanged `awaitingApproval`: the thread still
/// waits, and the next thing it asks has another key, so that shows at once. A thread on another
/// computer is quiet there: its coordinator's gxserver names the card in its own read of the thread
/// ([`DISMISSED_CARD_PARAM`]), a call no agent can make (connected_computers/relay.rs
/// `relay_forwards`). An older one ignores it and keeps its red dot.
fn quiet() -> MutexGuard<'static, Quiet> {
    static QUIET: OnceLock<Mutex<Quiet>> = OnceLock::new();
    QUIET
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

static DISMISSED_CARDS_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic in-process generation bumped whenever coordinator-dismissed wait cards change.
pub(crate) fn dismissed_cards_generation() -> u64 {
    DISMISSED_CARDS_GEN.load(Ordering::Acquire)
}

#[derive(Default)]
struct Quiet {
    threads: HashMap<(String, SessionKey), (String, String)>,
    /// Threads of this computer whose sidebar row has to go out again.
    changed: Vec<SessionKey>,
}

/// What a coordinator's gxserver adds to its read of a thread on another computer.
pub(crate) const DISMISSED_CARD_PARAM: &str = "dismissedCard";

impl Quiet {
    fn set(&mut self, computer: &str, thread: SessionKey, by: &str, card: Option<&str>) {
        let id = (computer.to_string(), thread);
        let before = self.threads.get(&id);
        let changed = match card {
            Some(card) => before.is_none_or(|(_, held)| held != card),
            None => before.is_some_and(|(held_by, _)| held_by == by),
        };
        if !changed {
            return;
        }
        if computer.is_empty() {
            self.changed.push(id.1.clone());
        }
        match card {
            Some(card) => {
                self.threads.insert(id, (by.to_string(), card.to_string()));
            }
            None => {
                self.threads.remove(&id);
            }
        }
        DISMISSED_CARDS_GEN.fetch_add(1, Ordering::AcqRel);
    }
}

/// Notes which open `cards` of `coordinator` are dismissed ([`mark`] has said so on each).
pub(super) fn note_quiet(coordinator: &SessionKey, cards: &Value) {
    let by = format!("{}:{}", coordinator.0, coordinator.1);
    let thread_of = |card: &Value| {
        (
            text(card, "serverId").to_string(),
            (
                text(card, "projectId").to_string(),
                text(card, "sessionId").to_string(),
            ),
        )
    };
    let dismissed: HashMap<_, _> = (cards.as_array().into_iter().flatten())
        .filter(|card| card["status"] == "open" && card["dismissedAt"].is_string())
        .map(|card| {
            // A card of another computer goes by the key it has there (remote_relay.rs).
            let theirs = Some(text(card, "peerKey")).filter(|key| !key.is_empty());
            let key = theirs.unwrap_or_else(|| text(card, "key"));
            (thread_of(card), key.to_string())
        })
        .collect();
    let mut quiet = quiet();
    let over: Vec<_> = (quiet.threads.iter())
        .filter(|(id, (held_by, _))| *held_by == by && !dismissed.contains_key(*id))
        .map(|(id, _)| id.clone())
        .collect();
    for (computer, thread) in over {
        quiet.set(&computer, thread, &by, None);
    }
    for ((computer, thread), card) in dismissed {
        quiet.set(&computer, thread, &by, Some(&card));
    }
}

/// What the coordinator's computer `sender` said of `thread` here, with its read of it.
pub(super) fn note_peer(sender: &str, thread: &SessionKey, params: &Map<String, Value>) {
    let card =
        (params.get(DISMISSED_CARD_PARAM).and_then(Value::as_str)).filter(|card| !card.is_empty());
    quiet().set("", thread.clone(), &format!("computer:{sender}"), card);
}

/// The dismissed card of a thread on another computer, for its gxserver.
pub(crate) fn dismissed_remote_card(
    thread: &super::remote_threads::RemoteThreadKey,
) -> Option<String> {
    let id = (thread.0.clone(), (thread.1.clone(), thread.2.clone()));
    quiet().threads.get(&id).map(|(_, card)| card.clone())
}

/// The kind of the card `session` waits on, when it is one its coordinator's user dismissed.
pub(crate) fn dismissed_wait(session: &Value) -> Option<String> {
    let id = (
        String::new(),
        (
            text(session, "projectId").to_string(),
            text(session, "sessionId").to_string(),
        ),
    );
    let (_, dismissed) = quiet().threads.get(&id).cloned()?;
    let card = super::relay::relay_card(session)?;
    (text(&card, "key") == dismissed).then(|| text(&card, "kind").to_string())
}

/// The threads here whose card was dismissed or brought back since the last call.
pub(crate) fn take_quiet_changes() -> Vec<SessionKey> {
    std::mem::take(&mut quiet().changed)
}

/// Whoever sent `params` may not dismiss a card: like its answer, that is the user's alone, so no
/// agent can hide what waits for them.
pub(crate) fn refuse_dismissal(
    caller: Option<&crate::security::Principal>,
    params: &Map<String, Value>,
) -> Option<DomainStateError> {
    (params.contains_key("agentCaller") || caller.is_some_and(|caller| !caller.is_owner_device()))
        .then(|| DomainStateError {
            code: "forbidden",
            message: "Only the user can dismiss what waits for them.".to_string(),
        })
}

/// Dismisses the open card `key` in the chat of `coordinator`, or brings it back. Blocking.
pub(crate) fn set_dismissed(
    state: &AppState,
    coordinator: &SessionKey,
    key: &str,
    dismiss: bool,
) -> Result<(), DomainStateError> {
    let failed = |message: String| DomainStateError {
        code: "internalError",
        message,
    };
    let gone = || DomainStateError {
        code: "invalidState",
        message: "That card is no longer waiting.".to_string(),
    };
    if let Some(id) = key.strip_prefix(SECRET_KEY) {
        if !crate::secret_requests::put_away(id, coordinator, dismiss) {
            return Err(gone());
        }
        crate::server::republish_session_chat(state, &coordinator.0, &coordinator.1);
        if let Some((owner, _)) = crate::secret_requests::sessions_of(id) {
            quiet().changed.push(owner);
            super::card_wake::thread_card_changed();
        }
        return Ok(());
    }
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| failed(error.to_string()))?;
    let card = super::relay::open_card_in(&db, coordinator, key)?;
    {
        // One press at a time, also against the panels' own pruning (`save_pruned`).
        let _guard = lock();
        let session = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(&coordinator.0, &coordinator.1)?;
        let mut dismissed = stored(session.as_ref());
        dismissed
            .retain(|held| held.key != key && !card.as_ref().is_some_and(|card| held.is(card)));
        if dismiss {
            let card = card.ok_or_else(gone)?;
            dismissed.push(DismissedCard {
                server_id: text(&card, "serverId").to_string(),
                project_id: text(&card, "projectId").to_string(),
                session_id: text(&card, "sessionId").to_string(),
                key: key.to_string(),
                same: same_wait(&card),
                at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            });
            let excess = dismissed.len().saturating_sub(KEPT);
            dismissed.drain(..excess);
        }
        save(&db, coordinator, &dismissed).map_err(|error| failed(error.to_string()))?;
    }
    // The panels' next pass, at once, marks the card and sends the chat's frame.
    super::card_wake::thread_card_changed();
    Ok(())
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps `left` in place of `before`, unless a press changed the list since it was read.
pub(super) fn save_pruned(
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
    before: &[DismissedCard],
    left: &[DismissedCard],
) {
    let _guard = lock();
    let now = db
        .query_row(
            &format!(
                "SELECT json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}') FROM sessions \
                 WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![coordinator.0, coordinator.1],
            |row| row.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
        .and_then(|stored| serde_json::from_str::<Vec<DismissedCard>>(&stored).ok())
        .unwrap_or_default();
    if now == before {
        let _ = save(db, coordinator, left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread_row(state: &str) -> Value {
        json!({ "projectId": "P1", "sessionId": "G1", "state": state })
    }

    fn limit(key: &str, since: &str) -> Value {
        json!([{
            "key": key, "kind": "account", "status": "open", "projectId": "P1", "sessionId": "G1",
            "notice": {
                "kind": "usageLimit", "title": "Out of room",
                "accountWait": { "since": since, "provider": "claude" },
            },
        }])
    }

    fn dialog(key: &str, title: &str) -> Value {
        json!([{
            "key": key, "kind": "dialog", "status": "open", "projectId": "P1", "sessionId": "G1",
            "serverId": "S2",
            "notice": { "kind": "dialog", "title": title, "choices": [{ "label": "Yes" }] },
        }])
    }

    fn dismissed(card: &Value) -> Vec<DismissedCard> {
        vec![DismissedCard {
            server_id: text(card, "serverId").to_string(),
            project_id: "P1".to_string(),
            session_id: "G1".to_string(),
            key: text(card, "key").to_string(),
            same: same_wait(card),
            at: "2026-12-27T10:00:00.000Z".to_string(),
        }]
    }

    fn is_dismissed(cards: &Value) -> bool {
        cards[0]["dismissedAt"].is_string()
    }

    /// Two computers and a restart each give the same wait a new key; only a run in between makes
    /// it a new question.
    #[test]
    fn a_dismissed_card_stays_dismissed_under_a_new_key_until_its_thread_runs() {
        let first = dialog("k1", "Update now?");
        let gone = dismissed(&first[0]);
        let mut after_restart = dialog("k2", "Update now?");
        let left = mark(&gone, &mut after_restart, &[]).expect("its new key is kept");
        assert!(is_dismissed(&after_restart));
        assert_eq!(left[0].key, "k2");

        // The computer did not answer for a while: nothing is forgotten.
        assert!(mark(&left, &mut json!([]), &[]).is_none());

        let mut other = dialog("k3", "Delete the folder?");
        assert!(mark(&left, &mut other, &[]).is_none());
        assert!(!is_dismissed(&other), "another question shows at once");

        let mut row = thread_row("working");
        row["serverId"] = json!("S2");
        let left = mark(&left, &mut json!([]), &[row]).expect("it ran");
        assert!(left.is_empty());
    }

    #[test]
    fn a_limit_goes_by_its_episode_and_a_stored_prompt_by_its_key() {
        let gone = dismissed(&limit("k1", "10:00")[0]);
        assert!(mark(&gone, &mut json!([]), &[thread_row("working")]).is_none());
        let mut again = limit("k2", "10:00");
        mark(&gone, &mut again, &[]);
        assert!(is_dismissed(&again));
        let mut later = limit("k3", "15:00");
        mark(&gone, &mut later, &[]);
        assert!(!is_dismissed(&later));

        let approval = |key: &str| {
            json!([{
                "key": key, "kind": "permission", "status": "open", "projectId": "P1",
                "sessionId": "G1", "prompt": { "kind": "approval", "tool": "Bash" },
                "notice": { "kind": "permissionPrompt", "title": "Run a command" },
            }])
        };
        let gone = dismissed(&approval("a")[0]);
        let mut same = approval("a");
        mark(&gone, &mut same, &[]);
        assert!(is_dismissed(&same));
        let mut next = approval("b");
        mark(&gone, &mut next, &[]);
        assert!(!is_dismissed(&next));
    }

    #[test]
    fn only_the_user_dismisses_a_card() {
        let agent = json!({ "agentCaller": "G-coordinator" });
        assert!(refuse_dismissal(None, agent.as_object().unwrap()).is_some());
        assert!(refuse_dismissal(None, &Map::new()).is_none());
    }
}
