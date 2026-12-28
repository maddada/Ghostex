//! The computer that made a token: tells the ticked computers to save it and the unticked ones to
//! drop it, and hands the usage it reads to the computers whose chats run on it.

use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use super::receive::ENDPOINT;
use crate::accounts::{endpoint::account_id, model::*, store};
use crate::cloud_boxes::long_token::{self as tokens, ComputerState, Errand};
use crate::connected_computers::ConnectedComputer;
use crate::constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION};
use crate::server::AppState;

/// How often the loop looks for a computer that connected since.
const LOOK_EVERY: Duration = Duration::from_secs(30);
/// A computer that said no is asked again after this.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(5 * 60);
/// One that didn't answer, or where a chat still runs on the token.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(60);
/// Claude Swap there goes by a reading for 15 minutes (receive.rs), so one lost push costs nothing.
const USAGE_EVERY: Duration = Duration::from_secs(4 * 60);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a tick waits for the computer before it answers "sending".
const TELL_WAIT: Duration = Duration::from_secs(12);

static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

type Key = (String, String);

/// The computers being told something now, so a tick and the loop never tell one twice at once.
static TELLING: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Default::default);
/// When a computer that said no is asked again.
static NOT_BEFORE: LazyLock<Mutex<HashMap<Key, Instant>>> = LazyLock::new(Default::default);

/// Looks at once: a new token was made.
pub(crate) fn wake() {
    NOT_BEFORE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WAKE.notify_one();
}

pub(super) fn start(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut usage_at: Option<Instant> = None;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(LOOK_EVERY) => {}
                _ = WAKE.notified() => {}
            }
            let usage_due = usage_at.is_none_or(|at| at.elapsed() >= USAGE_EVERY);
            if usage_due {
                usage_at = Some(Instant::now());
            }
            let pass_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                tell_waiting(&pass_state);
                if usage_due {
                    super::about::ask_now(&pass_state);
                    push_usage(&pass_state, &tokens::computers_on_tokens(&pass_state.paths));
                }
            })
            .await;
        }
    });
}

/// Tells every reachable computer that still has to hear something. BLOCKING.
fn tell_waiting(state: &AppState) {
    let now = Instant::now();
    let due: Vec<Key> = {
        let waiting = NOT_BEFORE.lock().unwrap_or_else(|e| e.into_inner());
        tokens::errands(&state.paths)
            .into_iter()
            .filter(|key| waiting.get(key).is_none_or(|at| *at <= now))
            .filter(|(_, server_id)| crate::connected_computers::find(server_id).is_some())
            .collect()
    };
    std::thread::scope(|scope| {
        for (account_id, server_id) in &due {
            let started = std::thread::Builder::new()
                .name("gx-account-token".to_string())
                .spawn_scoped(scope, move || tell(state, account_id, server_id));
            if let Err(error) = started {
                eprintln!("Could not start telling a computer about a token: {error}");
            }
        }
    });
}

/// Tells these computers now, for a tick, an untick or End token: waits a little for the answers
/// so the reply already shows them, and lets slow ones finish on their own. BLOCKING.
pub(super) fn tell_now(state: &AppState, account_id: &str, server_ids: &[String]) {
    let (done, finished) = mpsc::channel();
    for server_id in server_ids {
        let key = (account_id.to_string(), server_id.clone());
        NOT_BEFORE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        let (state, done) = (state.clone(), done.clone());
        std::thread::spawn(move || {
            tell(&state, &key.0, &key.1);
            crate::cloud_boxes::logins_changed(&state);
            let _ = done.send(());
        });
    }
    drop(done);
    let until = Instant::now() + TELL_WAIT;
    while finished
        .recv_timeout(until.saturating_duration_since(Instant::now()))
        .is_ok()
    {}
}

struct Telling(Key);

impl Telling {
    fn begin(key: &Key) -> Option<Self> {
        TELLING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone())
            .then(|| Self(key.clone()))
    }
}

impl Drop for Telling {
    fn drop(&mut self) {
        TELLING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// Tells one computer what it has to hear about one account, and again when the user changed
/// their mind meanwhile.
fn tell(state: &AppState, account_id: &str, server_id: &str) {
    let key = (account_id.to_string(), server_id.to_string());
    // Whoever is telling it now looks again when done.
    let Some(_telling) = Telling::begin(&key) else {
        return;
    };
    for _ in 0..4 {
        let Some(errand) = tokens::errand_for(&state.paths, account_id, server_id) else {
            return;
        };
        let Some(computer) = crate::connected_computers::find(server_id) else {
            return;
        };
        let told = match reachable(&computer) {
            Err(why) => Err((ComputerState::Waiting, why)),
            Ok(()) => match tokens::note_trying(&state.paths, account_id, server_id, &errand) {
                Ok(Some(had)) => {
                    let told = run(state, &computer, account_id, &errand);
                    if !had && matches!(told, Err((ComputerState::Older, _))) {
                        let _ = tokens::note_never_had(&state.paths, account_id, server_id);
                    }
                    told
                }
                Ok(None) => continue,
                Err(why) => Err((ComputerState::Error, why)),
            },
        };
        let kept = match (&errand, told) {
            (_, Err((answer, detail))) => {
                let again = if answer == ComputerState::Waiting {
                    TRY_AGAIN_AFTER
                } else {
                    ASK_AGAIN_AFTER
                };
                NOT_BEFORE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key.clone(), Instant::now() + again);
                let _ = tokens::note_answer(
                    &state.paths,
                    account_id,
                    server_id,
                    &errand,
                    answer,
                    Some(detail),
                );
                // Unticked while it was being sent: it still has to be told.
                if matches!(
                    (
                        &errand,
                        tokens::errand_for(&state.paths, account_id, server_id)
                    ),
                    (Errand::Send { .. }, Some(Errand::Drop))
                ) {
                    continue;
                }
                return;
            }
            (Errand::Drop, Ok(_)) => tokens::note_dropped(&state.paths, account_id, server_id),
            (Errand::Send { .. }, Ok(answer)) => {
                let noted =
                    tokens::note_answer(&state.paths, account_id, server_id, &errand, answer, None);
                if matches!(answer, ComputerState::Ready | ComputerState::StandsBy) {
                    crate::audit::record(
                        crate::audit::Action::new(
                            "accounts.longTokenSend",
                            "Sent a Claude account's one-year sign-in to another computer",
                        )
                        .target(computer.name.clone()),
                        crate::audit::Actor::Ghostex,
                        crate::audit::Outcome::Done,
                        None,
                    );
                }
                if answer == ComputerState::Ready {
                    push_usage(state, std::slice::from_ref(&key));
                }
                noted
            }
        };
        if kept.is_err() {
            return;
        }
    }
}

/// Runs the errand: the computer's new state, or the state to keep it in and why.
fn run(
    state: &AppState,
    computer: &ConnectedComputer,
    account_id: &str,
    errand: &Errand,
) -> Result<ComputerState, (ComputerState, String)> {
    let params = match errand {
        Errand::Drop => json!({ "op": "drop", "accountId": account_id }),
        Errand::Send {
            made_at,
            sealed,
            ends_at,
            uses,
        } => {
            let token = crate::vault::unseal(&state.paths, sealed).map_err(|_| {
                (
                    ComputerState::Error,
                    "This computer can't open the saved sign-in. Approve this account again."
                        .to_string(),
                )
            })?;
            let mut params = login_params(state, account_id).ok_or_else(|| {
                (
                    ComputerState::Error,
                    "This account isn't in Claude Swap on this computer, so it can't be sent."
                        .to_string(),
                )
            })?;
            params["op"] = json!("save");
            params["accountId"] = json!(account_id);
            params["madeAt"] = json!(made_at);
            params["endsAt"] = json!(ends_at.map(|at| at.to_rfc3339()));
            params["use"] = json!(uses);
            params["token"] = json!(token);
            params
        }
    };
    let answer = call(computer, params).map_err(|failed| match failed {
        Failed::Away(message) => (ComputerState::Waiting, message),
        Failed::Older => (
            ComputerState::Older,
            format!(
                "{} runs an older Ghostex. Update Ghostex there.",
                computer.name
            ),
        ),
        Failed::Refused(message) => (ComputerState::Error, message),
    })?;
    let unexpected = || {
        (
            ComputerState::Error,
            format!(
                "{} gave an answer this Ghostex doesn't know. Update Ghostex on both computers.",
                computer.name
            ),
        )
    };
    match (errand, answer["state"].as_str().unwrap_or_default()) {
        (Errand::Send { .. }, "saved") => Ok(ComputerState::Ready),
        (Errand::Send { .. }, "standsBy") => Ok(ComputerState::StandsBy),
        // Only from a Ghostex older than the wizard, which kept nothing.
        (Errand::Send { .. }, "signedInThere" | "signInEnded") => Err((
            ComputerState::SignedInThere,
            format!(
                "Update Ghostex on {} first. Until then its normal sign-in goes on.",
                computer.name
            ),
        )),
        (Errand::Drop, "dropped" | "notHeld" | "signedInThere") => Ok(ComputerState::Waiting),
        (Errand::Drop, "inUse") => Err((
            ComputerState::Waiting,
            format!(
                "A chat on {} still runs on it. It's removed when that chat stops.",
                computer.name
            ),
        )),
        _ => Err(unexpected()),
    }
}

/// The names Claude Swap files the account under, as this computer's list has them.
fn login_params(state: &AppState, account_id: &str) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let account = store::read(&db)
        .ok()?
        .accounts
        .into_iter()
        .find(|account| account.id == account_id)?;
    let row = super::receive::swap_row(&state.paths.home_dir, &account.identity)?;
    Some(json!({
        "email": row.email,
        "organizationUuid": row.organization,
        "organizationName": row.organization_name,
        "accountUuid": row.account_uuid,
        "manual": !account.eligible && account.disabled.is_none(),
        "rigid": account.rigid,
    }))
}

/// Whether this gxserver can call it itself, or why not.
///
/// CDXC:AgentProviders 2026-12-27 WHY:
/// A computer known only through an approved link between the two computers' agents has no address
/// here, and that link carries agents' requests, which must never carry a login. The token waits
/// until the desktop app connects the computer.
pub(super) fn reachable(computer: &ConnectedComputer) -> Result<(), String> {
    let name = &computer.name;
    if let Some(waiting) = computer.waiting_message() {
        return Err(waiting);
    }
    if !computer.agent_access {
        return Err(format!(
            "Agent access is off for {name}. Turn it on in Settings › Devices, then it's told."
        ));
    }
    if computer.base_url.is_empty() {
        return Err(format!(
            "Waits until Ghostex on this computer connects to {name} (Settings › Devices)."
        ));
    }
    Ok(())
}

pub(super) enum Failed {
    Away(String),
    Older,
    Refused(String),
}

/// One call to `/api/accountTokenRemote` there; its answer's `result`. The request carries the
/// token, so an error says only what the other computer answered.
pub(super) fn call(computer: &ConnectedComputer, params: Value) -> Result<Value, Failed> {
    let away = || {
        Failed::Away(format!(
            "{} didn't answer. Ghostex tries again.",
            computer.name
        ))
    };
    let url = format!("{}{ENDPOINT}", computer.base_url);
    computer
        .check_listener(&url)
        .map_err(|foreign| Failed::Away(foreign.to_string()))?;
    let body = json!({ "params": params, "protocolVersion": GXSERVER_PROTOCOL_VERSION });
    let response = crate::http_agent::answering_agent()
        .post(&url)
        .header("authorization", format!("Bearer {}", computer.token()))
        .header("content-type", "application/json")
        .header(
            GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(CALL_TIMEOUT))
        .build()
        .send(body.to_string())
        .map_err(|_| away())?;
    let status = response.status();
    let envelope: Value = crate::http_agent::read_json(response).unwrap_or(Value::Null);
    if status.is_success() && envelope.get("ok").and_then(Value::as_bool) != Some(false) {
        return Ok(envelope.get("result").cloned().unwrap_or(Value::Null));
    }
    let code = envelope["error"].as_str().unwrap_or_default();
    let message = envelope["message"].as_str().unwrap_or_default();
    // An older gxserver doesn't know the endpoint, or its peer gate doesn't list it.
    if status.as_u16() == 404
        || code == "notFound"
        || (code == "forbidden" && message.contains(ENDPOINT))
    {
        return Err(Failed::Older);
    }
    if message.is_empty() {
        return Err(away());
    }
    Err(Failed::Refused(format!("{}: {message}", computer.name)))
}

/// Hands this computer's newest usage reading of each account to the computers on its token: a
/// token may not read usage itself.
fn push_usage(state: &AppState, computers: &[Key]) {
    if computers.is_empty() {
        return;
    }
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    for (id, server_id) in computers {
        let Some((usage, age)) = snapshot
            .accounts
            .iter()
            .find(|found| found.provider == Provider::Claude && account_id(found) == *id)
            .and_then(|found| reading(found, Utc::now()))
        else {
            continue;
        };
        let Some(computer) = crate::connected_computers::find(server_id)
            .filter(|computer| reachable(computer).is_ok())
        else {
            continue;
        };
        let params = json!({ "op": "usage", "accountId": id, "usage": usage, "ageSeconds": age });
        // A reading that didn't arrive is followed by the next one.
        if let Ok(answer) = call(&computer, params) {
            if answer["state"] == "notHeld" {
                let _ = tokens::note_gone(&state.paths, id, server_id);
                crate::cloud_boxes::logins_changed(state);
            }
        }
    }
}

/// The account's live reading in `cswap list`'s shape, and its age in seconds.
fn reading(account: &DiscoveredAccount, now: DateTime<Utc>) -> Option<(Value, f64)> {
    if account.status != "ready" || account.usage_error.is_some() || account.usage_stale {
        return None;
    }
    let read_at = DateTime::parse_from_rfc3339(account.usage_updated_at.as_deref()?).ok()?;
    let age = (now - read_at.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.;
    let window =
        |window: &UsageWindow| json!({ "pct": window.used_percent, "resetsAt": window.resets_at });
    let mut usage = json!({});
    let mut scoped = Vec::new();
    for item in &account.usage {
        match (item.id.as_str(), &item.model) {
            (id @ ("fiveHour" | "sevenDay"), _) => usage[id] = window(item),
            (_, Some(model)) => {
                let mut row = window(item);
                row["name"] = json!(model);
                scoped.push(row);
            }
            // Extra usage is about paying, not room.
            _ => {}
        }
    }
    if !scoped.is_empty() {
        usage["scoped"] = json!(scoped);
    }
    (usage["fiveHour"].is_object() || usage["sevenDay"].is_object()).then_some((usage, age.max(0.)))
}
