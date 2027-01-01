//! A coordinator's thread on another computer that got another agent: the thread's computer keeps
//! the news until the coordinator's computer, which reads the thread every few seconds
//! (server/coordinator_remote_runtime.rs), says it has told the coordinator.
//!
//! CDXC:RemoteMachines 2026-12-26 WHY:
//! GitHub #2123: only a thread's own computer sees its agent change, and it cannot reach the coordinator's computer by itself, so the change rides `/api/readRemoteThreadWait` as extra fields. A coordinator's computer that does not know them shows the ordinary finished report, and a thread's computer that does not send them is read as before.
//! SEE-ALSO: server/src/joined_chat/role.rs (`settle_thread`, the same news for a thread on this computer), server/src/session_self_heal.rs (`report_text`, its words).

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};

use serde_json::{json, Map, Value};

use super::{RemoteThreadKey, SessionKey};
use crate::session_self_heal::{report_text, HealReport, HealReportKind};

/// The read's parameter naming the change its coordinator was told of.
pub(crate) const AGENT_CHANGE_ACK_PARAM: &str = "agentChangedAck";
const CHANGE_FIELD: &str = "agentChanged";
const SWITCHING_FIELD: &str = "agentSwitching";

/// One change of agent, as the thread's computer hands it over. `id` is unique across restarts of
/// either computer, so it is told once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteAgentChange {
    pub(crate) id: String,
    pub(crate) from: String,
    pub(crate) to: String,
    /// The old agent's turn was stopped for the change.
    pub(crate) stopped: bool,
    pub(crate) last_words: Option<String>,
}

impl RemoteAgentChange {
    fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "from": self.from,
            "to": self.to,
            "stopped": self.stopped,
            "lastWords": self.last_words,
        })
    }

    fn from_value(value: &Value) -> Option<Self> {
        let text = |key: &str| {
            value[key]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Some(Self {
            id: text("id")?,
            from: text("from")?,
            to: text("to")?,
            stopped: value["stopped"] == true,
            last_words: text("lastWords"),
        })
    }

    /// The report a thread on the coordinator's own computer sends for the same change.
    pub(crate) fn report(&self, thread_ref: &str) -> String {
        report_text(
            &HealReport {
                id: 0,
                kind: HealReportKind::AgentChanged {
                    from: self.from.clone(),
                    to: self.to.clone(),
                    stopped: self.stopped,
                    last_words: self.last_words.clone(),
                },
            },
            thread_ref,
        )
    }
}

fn locked<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Changes of threads here whose coordinator is on another computer and has not been told.
static UNTOLD: LazyLock<Mutex<HashMap<SessionKey, RemoteAgentChange>>> =
    LazyLock::new(Default::default);

/// Keeps a change of the thread `key` here for its coordinator's computer; a newer one replaces it.
pub(crate) fn note_agent_change(
    key: SessionKey,
    from: &str,
    to: &str,
    stopped: bool,
    last_words: Option<String>,
) {
    locked(&UNTOLD).insert(
        key,
        RemoteAgentChange {
            id: uuid::Uuid::new_v4().to_string(),
            from: from.to_string(),
            to: to.to_string(),
            stopped,
            last_words,
        },
    );
}

/// Adds the thread's agent change to what its coordinator's computer reads, dropping the one that
/// computer says it told its coordinator of.
pub(super) fn insert_agent_change(read: &mut Value, key: &SessionKey, params: &Map<String, Value>) {
    let told = params.get(AGENT_CHANGE_ACK_PARAM).and_then(Value::as_str);
    let mut untold = locked(&UNTOLD);
    if told.is_some_and(|id| untold.get(key).is_some_and(|change| change.id == id)) {
        untold.remove(key);
    }
    if let Some(change) = untold.get(key) {
        read[CHANGE_FIELD] = change.to_value();
    }
    if crate::agents::draft_agent_switch_in_progress(&key.0, &key.1) {
        read[SWITCHING_FIELD] = json!(true);
    }
}

/// The last change of each thread there that its coordinator here was told of, sent with its reads.
static TOLD: LazyLock<Mutex<HashMap<RemoteThreadKey, String>>> = LazyLock::new(Default::default);

pub(crate) fn told_agent_change(key: &RemoteThreadKey) -> Option<String> {
    locked(&TOLD).get(key).cloned()
}

pub(crate) fn note_agent_change_told(key: &RemoteThreadKey, id: &str) {
    locked(&TOLD).insert(key.clone(), id.to_string());
}

/// The change in what the thread `key`'s computer answered, unless its coordinator was told of it.
pub(crate) fn read_agent_change(key: &RemoteThreadKey, read: &Value) -> Option<RemoteAgentChange> {
    RemoteAgentChange::from_value(&read[CHANGE_FIELD])
        .filter(|change| told_agent_change(key).as_deref() != Some(change.id.as_str()))
}

/// The thread is getting another agent right now: that it sleeps and starts for it is no turn that
/// ended.
pub(crate) fn agent_is_switching(read: &Value) -> bool {
    read[SWITCHING_FIELD] == true
}
