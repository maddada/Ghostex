//! A coordinator's thread at its limit goes on with the next model of its list, once no account of
//! its agent has room.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User (GitHub discussion #3600, answers of 2026-12-31): the switch in Settings > Coordinators that lets a thread go on with the next model by itself is on by default ("setting please in that page default to yes"), and "we should prefer switching to another account within the same provider before switching to the next provider", so this runs only once the account switch found none. A thread that was told to use one exact model never moves by itself: it stops and asks, and "show blocker about this please on notifications and pings say why in this case there's blocker (because model was specified to an exact one)".
//! The list goes before the Fable to Opus change of model_fallback.rs, which stays for every other chat.
//! SEE-ALSO: server/src/coordinators/thread_models.rs (what a thread keeps of its list), server/src/joined_chat/switch.rs (`carry_on_with`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use chrono::Utc;
use serde_json::{json, Map, Value};

use super::continuation::SwitchSource;
use super::endpoint;
use super::model::{LimitAction, Priority, Provider, Registry, Snapshot};
use super::model_fallback::{account_for, continue_with, Alternative};
use crate::coordinators::{after_move, thread_models, ListModel, THREAD_MODELS_KEY};
use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::LogLevel;
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
    SESSION_CHAT_NOTICE_USAGE_LIMIT,
};
use crate::storage::open_gxserver_database;

/// One model a thread can go on with now.
pub(crate) struct Step {
    pub next: ListModel,
    /// For another model of the agent the thread is on: the account that has room for it.
    same_agent: Option<Alternative>,
}

pub(crate) enum Next {
    /// No list, or no model of it has room: the thread waits as every other chat does.
    Nothing,
    /// The user named what the thread runs on, so only they change it.
    Exact { named: String, model: bool },
    /// The models with room, in order, to go on with now.
    Go(Vec<Step>),
    /// The same with the switch off: the user picks on the card.
    Offer(Box<Step>),
    /// It is changing its agent right now.
    Moving,
}

impl Next {
    /// Neither the list nor the Fable to Opus change moves the thread: its model was asked for by
    /// name, or the user picks on the card.
    pub(super) fn keeps_model(&self) -> bool {
        matches!(self, Self::Exact { model: true, .. } | Self::Offer(_))
    }

    /// The offered model when it is one of the agent the thread is on: the card's "Continue with
    /// Opus 5.6 on ST" takes it.
    pub(super) fn offers_same_agent(&self) -> Option<&Alternative> {
        match self {
            Self::Offer(step) => step.same_agent.as_ref(),
            _ => None,
        }
    }
}

/// How a thread waits at its limit, to put back when no other model started: stopping its agent for
/// the switch also ends its wait, and nothing would ever continue it or show its card again.
#[derive(Clone, Default)]
pub(crate) struct Waiting {
    /// `accountRecovery`, of an agent with saved accounts.
    pub recovery: Value,
    /// `quotaLimit`, of every other one (quota_wait.rs).
    pub quota: Value,
}

impl Waiting {
    fn of(session: &Value) -> Self {
        Self {
            recovery: session["runtimeSettings"]["accountRecovery"].clone(),
            quota: session["runtimeSettings"][super::quota_wait::RUNTIME_KEY].clone(),
        }
    }

    fn put_back(
        self,
        state: &AppState,
        repo: &DomainRepository<'_>,
        key: &Key,
    ) -> Result<(), DomainStateError> {
        const STOPPED: &str = "accountRecoverySuppressed";
        let _gate = state.accounts.mutation_gate();
        let Some(session) = repo.get_session(&key.0, &key.1)? else {
            return Ok(());
        };
        let mut runtime = session["runtimeSettings"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        runtime.remove(STOPPED);
        let mut members = vec![STOPPED];
        if self.recovery.is_object() {
            let mut recovery = self.recovery;
            if recovery["status"] == "waiting" {
                // The agent was started again, so its screen no longer names the limit: the wait
                // is what its card and its Continue go by (`card`, asleep.rs).
                super::asleep::wait_unseen(&mut recovery);
                if !recovery["accountWait"].is_object() {
                    let named = recovery["noticeResetAt"].is_string();
                    recovery["accountWait"] = json!({
                        "mode": "reset",
                        "resetsAt": named.then(|| recovery["nextAttemptAt"].clone()),
                        "since": recovery["noticeDetectedAt"],
                    });
                }
                recovery["accountWait"][LISTED] = json!(true);
            }
            runtime.insert("accountRecovery".into(), recovery);
            members.push("accountRecovery");
        }
        let row = endpoint::update_session_members(repo, &session, &runtime, &members)?;
        super::limit_wait::restore(&row);
        if self.quota.is_object() {
            let record = super::quota_wait::wait_unseen(self.quota);
            return super::quota_wait::save_state(state, repo, &row, Some(record));
        }
        endpoint::publish(state, repo, &row)
    }
}

/// `accountWait` member: the thread waits after a switch that didn't come about.
const LISTED: &str = "listed";
/// The title of [`card`], for clients that don't read `accountWait`.
const CARD_TITLE: &str = "Waiting for the usage limit to reset";

/// The limit card of a coordinator's thread whose screen no longer shows the limit: it fell asleep
/// while it waited, or its agent was started again. Without it nothing said why it stands still,
/// or offered its next model.
pub(crate) fn card(project: &str, session: &str) -> Option<SessionChatTerminalNotice> {
    let Some(wait) = super::limit_wait::notice_wait(project, session) else {
        // An agent without saved accounts (quota_wait.rs adds its facts to the card).
        let record = super::quota_wait::unseen(project, session)?;
        return Some(made_card(
            record["detectedAt"].as_str(),
            record["evidence"].as_str(),
        ));
    };
    let listed = wait["exactModel"].is_string() || wait["nextModel"].is_object();
    if wait["mode"] == "afterRestart" || !(listed || wait[LISTED] == true) {
        return None;
    }
    Some(made_card(wait["since"].as_str(), None))
}

/// [`card`] with its facts, for a chat that is not running and so reads no notices at all.
pub(crate) fn asleep_card(project: &str, session: &str) -> Option<SessionChatTerminalNotice> {
    let mut notice = card(project, session)?;
    notice.account_wait = super::limit_wait::notice_wait(project, session);
    if notice.account_wait.is_none() {
        super::quota_wait::attach_to_notice(project, session, &mut notice);
    }
    Some(notice)
}

fn made_card(since: Option<&str>, evidence: Option<&str>) -> SessionChatTerminalNotice {
    let mut notice = SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_USAGE_LIMIT,
        SessionChatTerminalNoticeSeverity::Warning,
        SessionChatTerminalNoticeSource::Watchdog,
        CARD_TITLE,
    )
    .with_details(evidence.map(str::to_string))
    .with_input_blocking(false);
    if let Some(since) = since {
        notice.detected_at = since.to_string();
    }
    notice
}

/// Whether `notice` is [`card`]: it follows from the wait, so the recovery pass must not take it
/// for a new limit.
pub(super) fn is_card(notice: &SessionChatTerminalNotice) -> bool {
    notice.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT && notice.title == CARD_TITLE
}

/// A thread that waits without its limit on screen ([`card`]) goes on once another agent of its
/// list has room, or its card offers it.
pub(super) fn look_again(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    project: &Value,
    session: &Value,
    provider: Provider,
) -> Result<(), DomainStateError> {
    let runtime = &session["runtimeSettings"];
    let recovery = &runtime["accountRecovery"];
    let policy = super::launch::effective_policy(registry, provider, session);
    if recovery["trigger"] != SESSION_CHAT_NOTICE_USAGE_LIMIT
        || runtime["accountRecoverySuppressed"] == true
        || !policy.enabled
        || policy.at_limit != LimitAction::Switch
        || !has_a_say(repo, session)
    {
        return Ok(());
    }
    let model = super::reset_used::session_model(session).unwrap_or_default();
    let found = next(state, repo, session, model, None)?;
    if let Next::Go(steps) = found {
        let waiting = Waiting::of(session);
        super::limit_wait::forget(state, repo, session);
        return go(state, repo, project, session, None, None, steps, waiting).map(|_| ());
    }
    if !matches!(found, Next::Offer(_)) || !recovery["accountWait"].is_object() {
        return Ok(());
    }
    let mut recovery = recovery.clone();
    add_card_facts(&mut recovery["accountWait"], &found);
    if recovery != runtime["accountRecovery"] {
        super::recovery::save(state, repo, session, recovery)?;
        if let Some(key) = key_of(session) {
            if let Some(row) = repo.get_session(&key.0, &key.1)? {
                super::limit_wait::restore(&row);
            }
        }
    }
    Ok(())
}

/// What Ghostex reads of a session's accounts, for an agent that has saved ones.
pub(super) struct Accounts<'a> {
    pub registry: &'a Registry,
    pub snapshot: &'a Snapshot,
    pub provider: Provider,
    pub current: Option<&'a str>,
    pub priority: Priority,
    pub pool: Option<&'a [String]>,
}

type Key = (String, String);

fn moving() -> &'static Mutex<HashSet<Key>> {
    static MOVING: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    MOVING.get_or_init(Default::default)
}

fn key_of(session: &Value) -> Option<Key> {
    Some((
        session["projectId"].as_str()?.to_string(),
        session["sessionId"].as_str()?.to_string(),
    ))
}

/// Whether the limit `model` ran into is that model's own, so another model of the same agent can
/// still have room.
fn own_limit(accounts: &Accounts<'_>, model: &str, next: &str) -> bool {
    accounts
        .snapshot
        .accounts
        .iter()
        .filter(|account| account.provider == accounts.provider)
        .flat_map(|account| account.limits())
        .filter_map(|window| window.model.as_deref())
        .any(|own| {
            super::recovery::model_counts(own, model) && !super::recovery::model_counts(own, next)
        })
}

/// Whether another agent has room for `next`. One Ghostex reads no usage for counts as having it.
fn has_room(state: &AppState, next: &ListModel) -> bool {
    let model = Some(next.model.as_str()).filter(|model| !model.is_empty());
    if !super::autopilot::agent_has_room(&state.paths, &next.family, model) {
        return false;
    }
    // Saved Grok accounts, which the usage-only rows below leave out.
    if next.family == "grok" {
        let registry = open_gxserver_database(&state.paths)
            .ok()
            .and_then(|db| super::store::read(&db).ok());
        if let Some(registry) = registry.filter(|registry| {
            let mut accounts = registry.accounts.iter();
            accounts.any(|account| account.provider == Provider::Grok)
        }) {
            return super::autopilot::provider_has_eligible_room_for_model(
                &registry,
                &state.accounts.snapshot(),
                Provider::Grok,
                model,
            );
        }
    }
    let read: Vec<Value> =
        super::usage_only::rows(&state.paths, false, super::usage_only::Wait::Never, false)
            .into_iter()
            .filter(|row| row["provider"] == next.family.as_str())
            .collect();
    let full = |row: &Value| {
        row["usage"].as_array().into_iter().flatten().any(|window| {
            let own = window["model"].as_str();
            window["id"] != "spend"
                && super::usage_only::window_counts(&next.family, own, &next.model)
                && window["usedPercent"].as_f64().unwrap_or_default() >= 100.
        })
    };
    read.is_empty() || !read.iter().all(full)
}

/// Whether `session` is a thread with more models to go on with, or an exact one to say so about.
pub(super) fn has_a_say(repo: &DomainRepository<'_>, session: &Value) -> bool {
    thread_models(repo, session, "")
        .ok()
        .flatten()
        .is_some_and(|list| list.exact.is_some() || list.models.len() > 1)
}

/// What `session`, at its limit on `model`, does next. `accounts` is `None` for an agent without
/// saved ones.
pub(super) fn next(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    model: &str,
    accounts: Option<&Accounts<'_>>,
) -> Result<Next, DomainStateError> {
    let Some(list) = thread_models(repo, session, model)? else {
        return Ok(Next::Nothing);
    };
    if key_of(session).is_some_and(|key| {
        moving()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&key)
    }) {
        return Ok(Next::Moving);
    }
    let agent_id = session["agentId"].as_str().unwrap_or_default();
    if !list.is_as_started(agent_id) {
        return Ok(Next::Nothing);
    }
    if let Some(named) = list.exact {
        return Ok(Next::Exact {
            named,
            model: list.exact_model,
        });
    }
    // One model is no list: the thread keeps what it was started on, also when the default has
    // changed since or it was started on the agent for low usage.
    if list.models.len() < 2 {
        return Ok(Next::Nothing);
    }
    // Before the first reading nothing is known of the thread's own other accounts.
    if accounts.is_some_and(|accounts| {
        let mut saved = accounts.registry.accounts.iter();
        accounts.snapshot.fetched_at.is_none()
            && saved.any(|account| account.provider == accounts.provider)
    }) {
        return Ok(Next::Nothing);
    }
    let mut others = list.others(agent_id, model, Utc::now());
    if list.most_left {
        most_left_first(state, repo, accounts, &mut others);
    }
    let mut steps: Vec<Step> = Vec::new();
    for next in others {
        if !next.agent.eq_ignore_ascii_case(agent_id) {
            if has_room(state, &next) {
                steps.push(Step {
                    next,
                    same_agent: None,
                });
            }
            continue;
        }
        // Only Claude changes its model and account together (model_fallback.rs).
        let Some(accounts) = accounts.filter(|accounts| {
            accounts.provider == Provider::Claude
                && !super::launch::session_uses_own_login(accounts.provider, session)
                && own_limit(accounts, model, &next.model)
        }) else {
            continue;
        };
        let same_agent = account_for(
            accounts.registry,
            accounts.snapshot,
            accounts.provider,
            accounts.current,
            (
                next.model.clone(),
                next.model_label.clone(),
                next.effort.clone(),
            ),
            accounts.priority,
            session,
            accounts.pool,
        );
        if same_agent.is_some() {
            steps.push(Step { next, same_agent });
        }
    }
    Ok(if steps.is_empty() {
        Next::Nothing
    } else if list.carry_on {
        Next::Go(steps)
    } else {
        Next::Offer(Box::new(steps.swap_remove(0)))
    })
}

/// Puts what would waste most at its reset first (a kind of work's "Start with"); as the list has
/// them while the accounts can't be read.
fn most_left_first(
    state: &AppState,
    repo: &DomainRepository<'_>,
    accounts: Option<&Accounts<'_>>,
    others: &mut Vec<ListModel>,
) {
    // Recovery already holds the account mutation gate. Even a cached roster request may
    // register a discovered login and wait on that same gate. Use the planner's data directly.
    let (registry, snapshot);
    let (saved, readings) = match accounts {
        Some(accounts) => (accounts.registry, accounts.snapshot),
        None => {
            let Ok(rows) = super::store::read(repo.connection()) else {
                return;
            };
            registry = rows;
            snapshot = state.accounts.snapshot();
            (&registry, &snapshot)
        }
    };
    let Ok(mut roster) = super::endpoint_state::state_value(
        repo,
        saved,
        readings,
        &state.paths.home_dir,
        &Map::new(),
    ) else {
        return;
    };
    if super::cli::roster(repo, saved, readings, &mut roster, false).is_err() {
        return;
    }
    roster["usageAccounts"] = json!(super::usage_only::rows(
        &state.paths,
        false,
        super::usage_only::Wait::Never,
        false
    ));
    let picks: Vec<Value> = others
        .iter()
        .enumerate()
        .map(|(at, next)| json!({ "agent": next.agent, "model": next.model, "at": at }))
        .collect();
    let sorted: Vec<ListModel> =
        crate::coordinators::agent_room::most_left_of_roster(&picks, &roster, Utc::now())
            .iter()
            .filter_map(|pick| others.get(pick["at"].as_u64()? as usize).cloned())
            .collect();
    *others = sorted;
}

fn remember(
    repo: &DomainRepository<'_>,
    key: &Key,
    next: &ListModel,
    started: bool,
) -> Result<(), DomainStateError> {
    let Some(session) = repo.get_session(&key.0, &key.1)? else {
        return Ok(());
    };
    let Some(record) = after_move(&session, next, started) else {
        return Ok(());
    };
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    runtime.insert(THREAD_MODELS_KEY.into(), record);
    endpoint::update_session_changes(repo, &session, &runtime, Map::new()).map(|_| ())
}

fn log(state: &AppState, event: &str, error: Option<String>, details: Value) {
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: if error.is_some() {
            LogLevel::Warn
        } else {
            LogLevel::Info
        },
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details: Some(details),
    });
}

/// Goes on with the first of `steps` that starts. Another model of the same agent is changed right
/// here; another agent takes a moment to come up, so that goes on by itself. Whether it is on its
/// way.
pub(super) fn go(
    state: &AppState,
    repo: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
    from_label: Option<&str>,
    accounts: Option<&Accounts<'_>>,
    steps: Vec<Step>,
    waiting: Waiting,
) -> Result<bool, DomainStateError> {
    let Some(key) = key_of(session) else {
        return Ok(false);
    };
    let mut steps = std::collections::VecDeque::from(steps);
    while let Some(alternative) = steps.front().and_then(|step| step.same_agent.as_ref()) {
        let Some(accounts) = accounts else { break };
        // A model change already waiting is that same step still on its way.
        if crate::session_chat_model_selection::read_pending(repo.db, &key.0, &key.1)
            .is_some_and(|pending| pending.state != "failed")
        {
            return Ok(true);
        }
        let went = continue_with(
            state,
            repo,
            accounts.registry,
            accounts.snapshot,
            project,
            session,
            alternative,
            from_label,
            SwitchSource::Automatic,
        );
        let step = steps.pop_front().expect("looked at above");
        remember(repo, &key, &step.next, went.is_ok())?;
        match went {
            Ok(()) => {
                note_in_coordinator(repo, session, &agent_name(project, session), &step.next);
                if let Some(row) = repo.get_session(&key.0, &key.1)? {
                    endpoint::publish(state, repo, &row)?;
                }
                return Ok(true);
            }
            Err(error) => log(
                state,
                "threadNextModelFailed",
                Some(error.message),
                json!({ "sessionId": key.1, "to": step.next.label }),
            ),
        }
    }
    // Another model of the agent it leaves means nothing once that is gone.
    let others: Vec<ListModel> = steps
        .into_iter()
        .filter(|step| step.same_agent.is_none())
        .map(|step| step.next)
        .collect();
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return Ok(false);
    };
    if others.is_empty()
        || !moving()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone())
    {
        return Ok(!others.is_empty());
    }
    let from = agent_name(project, session);
    let state = Arc::new(state.clone());
    runtime.spawn(async move {
        let mut waiting = Some(waiting);
        for next in others {
            let because = format!("{from} is at its limit. Switched to {}", next.label);
            let went = crate::joined_chat::switch::carry_on_with(
                &state,
                &key,
                &next.agent,
                (&next.model, &next.effort),
                Some(&because),
            )
            .await;
            let (worker, moved, from) = (state.clone(), key.clone(), from.clone());
            let _ = tokio::task::spawn_blocking(move || {
                let Ok(db) = open_gxserver_database(&worker.paths) else {
                    return;
                };
                let repo = DomainRepository::new(&db, &worker.metadata.server_id);
                let _ = remember(&repo, &moved, &next, went);
                log(
                    &worker,
                    if went {
                        "threadWentOnWithNextModel"
                    } else {
                        "threadNextModelFailed"
                    },
                    (!went).then(|| "It did not start.".to_string()),
                    json!({ "sessionId": moved.1, "to": next.label }),
                );
                if went {
                    if let Ok(Some(session)) = repo.get_session(&moved.0, &moved.1) {
                        note_in_coordinator(&repo, &session, &from, &next);
                    }
                }
            })
            .await;
            if went {
                waiting = None;
                break;
            }
        }
        if let Some(waiting) = waiting {
            wait_again(&state, &key, waiting).await;
        }
        moving()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
    });
    Ok(true)
}

async fn wait_again(state: &Arc<AppState>, key: &Key, waiting: Waiting) {
    let (worker, thread) = (state.clone(), key.clone());
    let _ = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        let repo = DomainRepository::new(&db, &worker.metadata.server_id);
        waiting.put_back(&worker, &repo, &thread)
    })
    .await;
}

fn agent_name(project: &Value, session: &Value) -> String {
    let id = session["agentId"].as_str().unwrap_or_default();
    let name = crate::joined_chat::switch::agent_name(project, id);
    name.strip_suffix(" CLI").unwrap_or(&name).to_string()
}

/// Ghostex's own line in the coordinator's chat, which wakes no agent.
fn note_in_coordinator(repo: &DomainRepository<'_>, thread: &Value, from: &str, next: &ListModel) {
    crate::coordinators::note_next_model(
        repo.db,
        thread,
        &format!("{from} is at its limit, so it goes on with {}.", next.label),
    );
}

/// The facts a limit card and its bell row say it with (gx-chat-core questions/account_wait.rs).
pub(super) fn add_card_facts(wait: &mut Value, next: &Next) {
    match next {
        Next::Exact { named, .. } => wait["exactModel"] = json!(named),
        Next::Offer(step) if step.same_agent.is_none() => {
            wait["nextModel"] = json!({ "agentId": step.next.agent, "label": step.next.label });
        }
        _ => {}
    }
}

/// The bell row and the phone's notification of a thread that stops because its model was asked for
/// by name.
pub(super) fn announce_exact(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    named: &str,
) {
    super::limit_wait::announce_blocked_chat(
        state,
        repo,
        session,
        &format!("Blocked: it was asked to use exactly {named}, which is at its limit. Ghostex didn't switch it to another model. Pick one or wait."),
        crate::push::BlockedWhy::Usage,
    );
}

/// The model a Switch to on `session`'s limit card goes on with, when it is `agent_id`'s in the
/// thread's own list.
fn listed(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    agent_id: &str,
) -> Option<ListModel> {
    let own = session["agentId"].as_str().unwrap_or_default();
    let list = thread_models(repo, session, "").ok()??;
    let others = list.others(own, "", Utc::now()).into_iter();
    let mut others = others.filter(|next| next.agent.eq_ignore_ascii_case(agent_id));
    others.find(|next| has_room(state, next))
}

/// How `key` waits before a Switch to ends its wait, for [`switch_from_card`].
pub(crate) fn waiting(state: &AppState, key: &Key) -> Waiting {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Waiting::default();
    };
    DomainRepository::new(&db, &state.metadata.server_id)
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .map(|session| Waiting::of(&session))
        .unwrap_or_default()
}

/// Refuses a Switch to that the thread's own card no longer offers.
pub(crate) fn offers(state: &AppState, key: &Key, agent_id: &str) -> Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    repo.get_session(&key.0, &key.1)?
        .and_then(|session| listed(state, &repo, &session, agent_id))
        .map(|_| ())
        .ok_or_else(|| DomainStateError::bad_request("That model has no room any more."))
}

/// The user picked Switch to on `key`'s limit card: it goes on with `agent_id`, on the model its
/// list names for it. Answers what it went on with, or `None` when nothing changed: then it waits
/// as it did before (`waiting`), its card back in sight.
pub(crate) async fn switch_from_card(
    state: &Arc<AppState>,
    key: &Key,
    agent_id: &str,
    waiting: Waiting,
) -> Option<String> {
    let (worker, thread, wanted) = (state.clone(), key.clone(), agent_id.to_string());
    let next = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths).ok()?;
        let repo = DomainRepository::new(&db, &worker.metadata.server_id);
        let session = repo.get_session(&thread.0, &thread.1).ok()??;
        listed(&worker, &repo, &session, &wanted)
    })
    .await
    .ok()
    .flatten();
    let on = next
        .as_ref()
        .map(|next| (next.model.as_str(), next.effort.as_str()))
        .unwrap_or_default();
    if !crate::joined_chat::switch::carry_on_with(state, key, agent_id, on, None).await {
        wait_again(state, key, waiting).await;
        return None;
    }
    let Some(next) = next else {
        let name = crate::sidebar_hud::default_agent_name(agent_id).unwrap_or(agent_id);
        return Some(name.strip_suffix(" CLI").unwrap_or(name).to_string());
    };
    let label = next.label.clone();
    let (worker, thread) = (state.clone(), key.clone());
    let _ = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths).ok()?;
        let repo = DomainRepository::new(&db, &worker.metadata.server_id);
        remember(&repo, &thread, &next, true).ok()
    })
    .await;
    Some(label)
}
