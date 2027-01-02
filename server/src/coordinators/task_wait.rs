//! CDXC:Coordinators 2026-12-13 WHY: #1603. Only the calling session's live
//! child can hold quiet reminders. No command crosses the wire. Losing either
//! process, its heartbeat or gxserver itself releases the hold. The CLI reports
//! the child's actual exit to its background tool (ghostex_cli/task_wait.rs).
//! A command left running with `--wake-me` needs no agent: kept_commands/ has those. A chat that
//! waits for one waits here too ([`detail`]), but may sleep ([`holds_awake`]).

use super::{read_thread, SessionKey};
use crate::domain::{DomainRepository, DomainStateError};
use crate::platform::process_start::start_identity;
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub const ENDPOINT: &str = "/api/sessionTaskWait";
pub const MAX_SECONDS: u64 = 8 * 3600;
const HEARTBEAT: Duration = Duration::from_secs(45);

struct Wait {
    id: String,
    // A reservation prevents two starts racing and lets input invalidate a
    // registration in flight. It never suppresses a warning until activated.
    task: Option<(u32, String)>,
    wrapper: (u32, String),
    owner: Option<SessionKey>,
    bot: Option<String>,
    deadline: Instant,
    until: i64,
    heard: Instant,
    detail: String,
}

impl Wait {
    fn alive(&self) -> bool {
        Instant::now() < self.deadline
            && chrono::Utc::now().timestamp_millis() < self.until
            && self.heard.elapsed() < HEARTBEAT
            && std::iter::once(&self.wrapper)
                .chain(self.task.iter())
                .all(|(pid, birth)| start_identity(*pid).as_ref() == Some(birth))
    }
}

static WAITS: LazyLock<Mutex<HashMap<SessionKey, Wait>>> = LazyLock::new(Default::default);

pub(crate) fn cancel(project: &str, session: &str) {
    if let Ok(mut waits) = WAITS.lock() {
        waits.remove(&(project.into(), session.into()));
    }
}

/// What the chat waits on, whoever runs it: nobody asks it how it is meanwhile.
pub(crate) fn detail(project: &str, session: &str) -> Option<String> {
    own_wait(project, session).or_else(|| crate::kept_commands::detail(project, session))
}

/// An agent's own wait ends with it. Workers also owe kept results, even while the
/// coordinator is compacting and the supervisor has not recorded that yet.
pub(crate) fn holds_awake(project: &str, session: &str) -> bool {
    own_wait(project, session).is_some()
        || (crate::kept_commands::has_any(project, session)
            && super::thread_live(project, session).is_some())
}

fn own_wait(project: &str, session: &str) -> Option<String> {
    let mut waits = WAITS.lock().ok()?;
    if waits.is_empty() {
        return None;
    }
    let key = (project.to_owned(), session.to_owned());
    let wait = waits.get(&key)?;
    if wait.alive() {
        return wait.task.as_ref().map(|_| wait.detail.clone());
    }
    waits.remove(&key);
    None
}

pub(crate) fn active(session: &Value) -> bool {
    match (session["projectId"].as_str(), session["sessionId"].as_str()) {
        (Some(p), Some(s)) => detail(p, s).is_some(),
        _ => false,
    }
}

pub(crate) fn bots() -> Vec<Value> {
    let Ok(mut waits) = WAITS.lock() else {
        return vec![];
    };
    waits.retain(|_, wait| wait.alive());
    waits
        .iter()
        .filter_map(|((project, session), wait)| {
            wait.task.as_ref()?;
            let bot = wait.bot.as_ref()?;
            Some(json!({
                "botId": bot,
                "projectId": project,
                "sessionId": session,
                "detail": wait.detail,
                "until": wait.until,
            }))
        })
        .chain(crate::kept_commands::bots())
        .collect()
}

pub(super) fn handle(
    repo: &DomainRepository<'_>,
    key: &SessionKey,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let bad = |why: &str| DomainStateError::bad_request(why.to_string());
    let lock = || {
        WAITS
            .lock()
            .map_err(|_| bad("Cannot check background waits."))
    };
    let word = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
    };
    let number = |name: &str| params.get(name).and_then(Value::as_u64).unwrap_or(0);
    let op = word("op");
    if op.starts_with("keep") {
        let paths = crate::paths::get_gxserver_paths(None);
        if let Some(answer) = crate::kept_commands::handle(&paths, repo, key, params)? {
            return Ok(answer);
        }
    }
    if matches!(op, "cancel" | "finish") {
        let mut waits = lock()?;
        let current = waits
            .get(key)
            .is_some_and(|w| op == "cancel" || w.id == word("id"));
        if current {
            waits.remove(key);
        }
        return Ok(json!({"removed":current}));
    }
    let session = repo
        .get_session(&key.0, &key.1)?
        .ok_or_else(|| bad("Session closed."))?;
    let owner = read_thread(repo.db, &key.0, &key.1)?
        .filter(|t| !t.is_resolved())
        .map(|t| t.coordinator_key());
    let bot = session
        .pointer("/runtimeSettings/gbot/botId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if (owner.is_none() && bot.is_none())
        || crate::presentation::effective_lifecycle_state(&session) != "running"
        || super::held_by_restart(&session)
    {
        cancel(&key.0, &key.1);
        return Err(bad(
            "Run this from a running local coordinator thread or GBot chat.",
        ));
    }
    if op == "poll" {
        let mut waits = lock()?;
        let Some(wait) = waits.get_mut(key).filter(|w| w.id == word("id")) else {
            return Ok(json!({"active":false}));
        };
        if wait.task.is_none() || !wait.alive() || wait.owner != owner || wait.bot != bot {
            waits.remove(key);
            return Ok(json!({"active":false}));
        }
        wait.heard = Instant::now();
        return Ok(json!({"active":true}));
    }
    let pid = |name: &str| i64::from(u32::try_from(number(name)).unwrap_or(0));
    let wrapper = pid("wrapper");
    let pane = crate::zmx::provider_zmx_session_name(&session)?;
    let tree = crate::zmx::read_zmx_session_tree(&pane)
        .ok()
        .flatten()
        .ok_or_else(|| bad("Cannot verify the caller's process tree."))?;
    if !tree.processes.iter().any(|p| p.pid == wrapper) {
        return Err(bad("Only a process in this session can register a wait."));
    }
    let identity = |pid: i64| {
        let pid = pid as u32;
        start_identity(pid)
            .map(|birth| (pid, birth))
            .ok_or_else(|| bad("The background process has exited or cannot be verified."))
    };
    if op == "start" {
        let task = pid("task");
        if !tree
            .processes
            .iter()
            .any(|p| p.pid == task && p.ppid == wrapper)
        {
            return Err(bad("Only the calling process's own child can be watched."));
        }
        let child = identity(task)?;
        let mut waits = lock()?;
        let wait = waits
            .get_mut(key)
            .filter(|w| {
                w.id == word("id")
                    && w.task.is_none()
                    && w.wrapper.0 == wrapper as u32
                    && w.alive()
                    && w.owner == owner
                    && w.bot == bot
            })
            .ok_or_else(|| bad("This wait has already ended."))?;
        wait.task = Some(child);
        return Ok(json!({"detail":wait.detail,"until":wait.until}));
    }
    let reason = word("reason");
    let seconds = number("seconds");
    if op != "prepare"
        || !(1..=MAX_SECONDS).contains(&seconds)
        || reason.is_empty()
        || reason.chars().count() > 120
        || reason.chars().any(char::is_control)
    {
        return Err(bad(
            "Give a short reason (1 to 120 characters) and a duration of at most 8 hours.",
        ));
    }
    if super::session_quiet(&key.0, &key.1).is_some_and(|quiet| quiet.stalled) {
        return Err(bad("Resume the stalled session before starting a wait."));
    }
    let wrapper = identity(wrapper)?;
    let mut waits = lock()?;
    waits.retain(|_, w| w.alive());
    if waits.contains_key(key) {
        return Err(bad(
            "Already waiting. End that wait before starting another.",
        ));
    }
    let until = chrono::Utc::now().timestamp_millis() + seconds as i64 * 1000;
    let detail = format!(
        "Waiting on: {reason} (until {})",
        crate::network_status::local_clock(until)
    );
    let id = uuid::Uuid::new_v4().to_string();
    let now = Instant::now();
    let wait = Wait {
        id: id.clone(),
        task: None,
        wrapper,
        owner,
        bot,
        deadline: now + Duration::from_secs(seconds),
        until,
        heard: now,
        detail,
    };
    if !wait.alive() {
        return Err(bad("The task ended before the wait started."));
    }
    waits.insert(key.clone(), wait);
    Ok(json!({"id":id}))
}
