//! The chat's sign-in card for an agent on the computer's own login: Sign in runs the agent's own
//! browser sign-in on the computer (agent_sign_in.rs), the card waits for it, and once the agent
//! says it is signed in the chat restarts and the held message goes out.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION:
//! User: "how tf do i login here now? please for native chat we need to be able to login from ghostex!" (a Native Antigravity chat ended on "Native session open failed: Authentication required"). A chat whose agent (Claude Code, Codex, Cursor, Antigravity) isn't signed in on the computer's own login says so and offers Sign in, which runs the agent's own sign-in (`claude auth login`, `codex login`, `cursor-agent login`, a plain `agy`) on the computer, so the browser opens there. The card then waits ("Finish signing in", with Cancel); once the agent's status read says signed in, the chat restarts by itself and the held message goes out; Cancel, a failed sign-in or 15 minutes end it on "Sign-in didn't finish" with Try again. Q212 ("Build the sign-in card as shown, on the computer and the phone?"): "Build it", on the desktop and the phone. Q213 ("After you sign in, send the failed Claude or Codex message again by itself?"): "Yes, once": a Native Claude or Codex message that failed because the agent was signed out goes out again once after the sign-in. Chats on a saved account keep Reconnect (session_chat_account_sign_in.rs), and hub chats keep their card.
//! WHY: ACP's own `authenticate` was not used: one sign-in path for every agent, whose status read is also the "signed in now, restart" signal, with a page link, Cancel and a time limit gxserver controls.
//! SEE-ALSO: agent_sign_in.rs (`chat_start`, `chat_progress`), session_chat_account_sign_in.rs (`enrich_notice` calls `decorate`), session_chat_agent_restart.rs (the `agentSignIn` / `agentSignInCancel` answers, the held restart), acp/driver_codex.rs (`codex_signed_out`), packages/gx-chat-core/src/questions/sign_in.rs (the card per device), apps/desktop/src/app/native_chat/notice.rs, apps/mobile/app/src/chat/native/cards/NoticeCard.tsx.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::{json, Map, Value};

use crate::agent_sign_in::ChatSignIn;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
};
use crate::storage::open_gxserver_database;

/// Sign in (and Try again) on the card: a `restartAgent` answer, which every chat client, the
/// 11.2.1 phones included, sends with the action's id.
pub(crate) const ACTION_SIGN_IN: &str = "agentSignIn";
/// Cancel on the waiting card.
pub(crate) const ACTION_CANCEL: &str = "agentSignInCancel";

/// How often a chat waiting on a sign-in asks where it stands. agy's own read is reused for 30 s
/// at most while its sign-in runs (agent_sign_in.rs `reading`).
const WATCH_EVERY: Duration = Duration::from_secs(3);
/// How long after it went out a message that failed on a signed-out agent is still sent again.
const RESEND_WITHIN: Duration = Duration::from_secs(60 * 60);
/// How long "Sign-in didn't finish" stays the card's state; after that a new sign-in card starts
/// as signed out again.
const ENDED_SHOWN_FOR: Duration = Duration::from_secs(30 * 60);

/// Why a chat's sign-in didn't finish.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ended {
    Cancelled,
    TimeLimit,
    Failed,
    /// The sign-in could not start: why, in Ghostex's words (not installed, too old).
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Waiting { url: Option<String> },
    DidntFinish(Ended),
}

/// A chat's sign-in, by `(projectId, sessionId)`.
#[derive(Clone, Debug)]
struct Wait {
    agent: &'static str,
    phase: Phase,
    /// The Native message that failed because the agent was signed out, sent once more after
    /// the sign-in (Q213).
    resend: Option<String>,
    /// When `phase` last changed.
    since: Instant,
}

#[derive(Default)]
struct Book {
    waits: HashMap<(String, String), Wait>,
    /// The agents with a watcher running.
    watching: HashSet<&'static str>,
}

static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(Default::default);

/// The last message a Native chat sent, by `(projectId, sessionId)`.
struct Sent {
    text: String,
    images: bool,
    at: Instant,
}

static SENT: LazyLock<Mutex<HashMap<(String, String), Sent>>> = LazyLock::new(Default::default);

fn key(project_id: &str, session_id: &str) -> (String, String) {
    (project_id.to_string(), session_id.to_string())
}

fn book() -> std::sync::MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

fn invalid(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

/// Keeps the text of a message a Native chat just sent, so a sign-in can send it again.
pub(crate) fn remember_sent(project_id: &str, session_id: &str, text: &str, images: bool) {
    let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
    if sent.len() >= 512 {
        sent.retain(|_, sent| sent.at.elapsed() < RESEND_WITHIN);
    }
    sent.insert(
        key(project_id, session_id),
        Sent {
            text: text.to_string(),
            images,
            at: Instant::now(),
        },
    );
}

/// The agent whose own sign-in this chat's card can run, by its sign-in id (agent_sign_in.rs), or
/// `None`: a chat on a saved account or a hub signs in from Settings > Accounts, and other agents
/// have no sign-in command.
fn sign_in_agent(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
) -> Option<&'static str> {
    let family = crate::agents::session_agent_family_id(project, session)?;
    let provider = match family.as_str() {
        "antigravity" => return Some("antigravity"),
        "cursor" => return Some("cursor"),
        "claude" => crate::accounts::model::Provider::Claude,
        "codex" => crate::accounts::model::Provider::Codex,
        _ => return None,
    };
    let on_hub = session["runtimeSettings"]["accountId"]
        .as_str()
        .is_some_and(|id| id.starts_with(crate::accounts::hub::launch::ACCOUNT_PREFIX));
    if on_hub
        || crate::session_chat_account_sign_in::session_account(repository.db, provider, session)
            .is_some()
    {
        return None;
    }
    Some(match provider {
        crate::accounts::model::Provider::Claude => "claude",
        crate::accounts::model::Provider::Codex => "codex",
    })
}

fn agent_label(agent: &str) -> &'static str {
    crate::acp::startup_error::agent_label(agent)
}

/// Turns a sign-in card of a chat on the computer's own login into the card this module runs:
/// signed out (Sign in), waiting for the browser (Cancel) or didn't finish (Try again). `false`
/// leaves the card to `enrich_notice` (saved accounts, hubs, other cards).
///
/// It takes a Native chat's sign-in card (the host's failed start, or a turn that failed on the
/// login) and a terminal Codex chat's "signed out" banner. Terminal Claude keeps `/login`, and the
/// terminal sign-in menus (Codex's, Antigravity's) answer with Enter (session_chat_notice/rules.rs).
pub(crate) fn decorate(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) -> bool {
    if notice.kind != SESSION_CHAT_NOTICE_LOGIN_EXPIRED
        || notice.account_disabled()
        || notice.missing_login()
        || notice.dialog.is_some()
        || !notice.choices.is_empty()
        || notice.actions.iter().any(|action| {
            matches!(
                action.kind,
                SessionChatTerminalNoticeActionKind::SendKeys
                    | SessionChatTerminalNoticeActionKind::OpenLink
            )
        })
        // Antigravity's private profile signs in on its own Settings row.
        || notice.detail.as_deref() == Some(crate::acp::antigravity_profile::SIGN_IN_DETAIL)
    {
        return false;
    }
    let (Ok(Some(project)), Ok(Some(session))) = (
        repository.get_project(project_id),
        repository.get_session(project_id, session_id),
    ) else {
        return false;
    };
    let native = crate::acp::session_is_acp(&session);
    let startup = crate::acp::startup_error::get(project_id, session_id);
    if startup.as_ref().is_some_and(|failed| {
        !failed.is_auth
            || failed
                .message
                .starts_with(crate::acp::antigravity_profile::SIGN_IN_DETAIL)
    }) {
        return false;
    }
    let Some(agent) = sign_in_agent(repository, &project, &session) else {
        return false;
    };
    if !native && !(agent == "codex" && notice.sign_in_error()) {
        return false;
    }
    let held = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        repository.db,
        project_id,
        session_id,
    )
    .deliverable_head()
    .is_some();
    let wait = {
        let mut book = book();
        let chat = key(project_id, session_id);
        if book.waits.get(&chat).is_some_and(|wait| {
            matches!(wait.phase, Phase::DidntFinish(_)) && wait.since.elapsed() > ENDED_SHOWN_FOR
        }) {
            book.waits.remove(&chat);
        }
        book.waits.get(&chat).cloned()
    };
    word_card(
        notice,
        agent,
        startup.is_some(),
        held,
        wait.map(|wait| wait.phase),
    );
    true
}

/// Writes the card for `phase` (`None`: signed out, nothing started yet) into `notice`. The words
/// name the computer, so a client without the newer chat core (an 11.2.1 phone) still reads them
/// right; the newer core words them for the device it runs on (`signIn`).
fn word_card(
    notice: &mut SessionChatTerminalNotice,
    agent: &str,
    never_started: bool,
    held: bool,
    phase: Option<Phase>,
) {
    let label = agent_label(agent);
    let computer = crate::connected_computers::this_computer_name();
    let goes_out = if held {
        "your message goes out"
    } else {
        "the chat continues"
    };
    let action = |id: &str, label: &str| SessionChatTerminalNoticeAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    let terminal_view = SessionChatTerminalNoticeAction::switch_to_terminal("Terminal view");
    let (state, url) = match phase {
        None => {
            if never_started {
                notice.severity = SessionChatTerminalNoticeSeverity::Info;
                notice.title = format!("Sign in to {label}");
            } else {
                notice.severity = SessionChatTerminalNoticeSeverity::Error;
                notice.title = format!("{label} is signed out");
            }
            notice.detail = Some(format!(
                "{label} isn't signed in on {computer}. Sign in with your browser, and {goes_out} as soon as you're done."
            ));
            notice.actions = vec![action(ACTION_SIGN_IN, "Sign in"), terminal_view];
            ("signedOut", None)
        }
        Some(Phase::Waiting { url }) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Warning;
            notice.title = "Finish signing in".to_string();
            notice.detail = Some(format!(
                "Your browser opened {label}'s sign-in page on {computer}. Finish signing in there, and {goes_out} as soon as you're done."
            ));
            notice.actions = vec![action(ACTION_CANCEL, "Cancel")];
            ("waiting", url)
        }
        Some(Phase::DidntFinish(ended)) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Error;
            notice.title = "Sign-in didn't finish".to_string();
            notice.detail = Some(match ended {
                Ended::Refused(why) => why,
                Ended::Cancelled => format!("{label} is still signed out because the sign-in was cancelled. Try again when you're ready."),
                Ended::TimeLimit => format!("{label} is still signed out because the browser sign-in was open for 15 minutes. Try again when you're ready."),
                Ended::Failed => format!("{label} is still signed out because its sign-in stopped with an error. Try again when you're ready."),
            });
            notice.actions = vec![action(ACTION_SIGN_IN, "Try again"), terminal_view];
            ("didntFinish", None)
        }
    };
    notice.sign_in = Some(json!({
        "agent": label,
        "state": state,
        "computerName": computer,
        "url": url,
    }));
}

/// The project and session rows of a card's chat, and its sign-in agent.
fn read_chat(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<&'static str, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| invalid(error.to_string()))?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| invalid("This chat no longer exists."))?;
    let project = repository
        .get_project(project_id)?
        .ok_or_else(|| invalid("This chat's project no longer exists."))?;
    sign_in_agent(&repository, &project, &session)
        .ok_or_else(|| invalid("This chat signs in from Settings > Accounts, not from here."))
}

/// Sign in and Try again on the card.
pub(crate) async fn start(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, ACTION_SIGN_IN)?;
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    let owned = state.clone();
    let (pid, sid) = (project_id.clone(), session_id.clone());
    let agent = tokio::task::spawn_blocking(move || read_chat(&owned, &pid, &sid))
        .await
        .map_err(|error| invalid(error.to_string()))??;
    // A Native turn that failed on the login: its message goes out once more after the sign-in.
    // A failed start never sent its message, which is still held in the queue.
    let resend = crate::acp::startup_error::get(&project_id, &session_id)
        .is_none()
        .then(|| {
            SENT.lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key(&project_id, &session_id))
        })
        .flatten()
        .filter(|sent| !sent.images && sent.at.elapsed() < RESEND_WITHIN)
        .map(|sent| sent.text);
    // A second click while the browser is open changes nothing.
    {
        let mut book = book();
        if let Some(wait) = book.waits.get_mut(&key(&project_id, &session_id)) {
            if matches!(wait.phase, Phase::Waiting { .. }) {
                return Ok(());
            }
        }
        book.waits.insert(
            key(&project_id, &session_id),
            Wait {
                agent,
                phase: Phase::Waiting { url: None },
                since: Instant::now(),
                resend,
            },
        );
    }
    let home = state.paths.home_dir.clone();
    let started = tokio::task::spawn_blocking(move || {
        // Signed in meanwhile (in a terminal, in Settings): nothing to open, only the restart.
        if crate::agent_sign_in::chat_signed_in(&home, agent) == Some(true) {
            return Ok(true);
        }
        crate::agent_sign_in::chat_start(&home, agent).map(|()| false)
    })
    .await
    .map_err(|error| invalid(error.to_string()))?;
    match started {
        Ok(true) => {
            let wait = book().waits.remove(&key(&project_id, &session_id));
            let resend = wait.and_then(|wait| wait.resend);
            let state = state.clone();
            let (pid, sid) = (project_id.clone(), session_id.clone());
            tokio::spawn(async move { finish(&state, &pid, &sid, agent, resend).await });
        }
        Ok(false) => {
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatAgentSignInStarted",
                &project_id,
                &session_id,
                &format!(
                    "Started {}'s own sign-in from the chat's card.",
                    agent_label(agent)
                ),
                &[],
            );
            watch(state, agent);
        }
        Err(why) => {
            if let Some(wait) = book().waits.get_mut(&key(&project_id, &session_id)) {
                wait.phase = Phase::DidntFinish(Ended::Refused(why.clone()));
                wait.since = Instant::now();
            }
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatAgentSignInRefused",
                &project_id,
                &session_id,
                &format!("{}'s sign-in did not start: {why}", agent_label(agent)),
                &[],
            );
        }
    }
    crate::session_chat_options::forget_session_chat_options(state, &project_id, &session_id);
    Ok(())
}

/// Cancel on the waiting card: this chat stops waiting, and the agent's sign-in stops once no
/// other chat waits on it.
pub(crate) async fn cancel(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, ACTION_CANCEL)?;
    let stop = {
        let mut book = book();
        let Some(wait) = book
            .waits
            .get_mut(&key(&target.project_id, &target.session_id))
        else {
            return Ok(());
        };
        wait.phase = Phase::DidntFinish(Ended::Cancelled);
        wait.since = Instant::now();
        let agent = wait.agent;
        (!book
            .waits
            .values()
            .any(|wait| wait.agent == agent && matches!(wait.phase, Phase::Waiting { .. })))
        .then_some(agent)
    };
    if let Some(agent) = stop {
        crate::agent_sign_in::chat_stop(agent);
    }
    crate::session_chat_options::forget_session_chat_options(
        state,
        &target.project_id,
        &target.session_id,
    );
    Ok(())
}

/// Whether the chat waits on its sign-in card: its agent must not be restarted meanwhile, since a
/// restart would only fail the same way (session_chat_agent_restart.rs `heal_failed_start`).
pub(crate) fn waiting(project_id: &str, session_id: &str) -> bool {
    book()
        .waits
        .get(&key(project_id, session_id))
        .is_some_and(|wait| matches!(wait.phase, Phase::Waiting { .. }))
}

/// Whether restarting this chat's agent, whose start failed because it isn't signed in, would only
/// fail again: it is on the computer's own login, no sign-in has landed, and the agent still says
/// it is signed out (or can't tell). A chat on a saved account or a hub keeps today's retries.
pub(crate) fn restart_would_fail(state: &AppState, project_id: &str, session_id: &str) -> bool {
    if waiting(project_id, session_id) {
        return true;
    }
    let Ok(agent) = read_chat(state, project_id, session_id) else {
        return false;
    };
    crate::agent_sign_in::chat_signed_in(&state.paths.home_dir, agent) != Some(true)
}

/// Starts the agent's watcher unless one runs: it asks where the sign-in stands every few seconds
/// and moves every chat waiting on that agent along.
fn watch(state: &AppState, agent: &'static str) {
    if !book().watching.insert(agent) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            {
                let mut book = book();
                let waiting = book
                    .waits
                    .values()
                    .any(|wait| wait.agent == agent && matches!(wait.phase, Phase::Waiting { .. }));
                if !waiting {
                    book.watching.remove(agent);
                    return;
                }
            }
            let home = state.paths.home_dir.clone();
            let Ok(progress) = tokio::task::spawn_blocking(move || {
                crate::agent_sign_in::chat_progress(&home, agent)
            })
            .await
            else {
                continue;
            };
            let outcome = match progress {
                ChatSignIn::Running { url } => {
                    let changed = {
                        let mut book = book();
                        let mut changed = Vec::new();
                        for ((pid, sid), wait) in book.waits.iter_mut() {
                            if wait.agent != agent {
                                continue;
                            }
                            if let Phase::Waiting { url: kept } = &mut wait.phase {
                                if *kept != url {
                                    kept.clone_from(&url);
                                    changed.push((pid.clone(), sid.clone()));
                                }
                            }
                        }
                        changed
                    };
                    for (pid, sid) in changed {
                        crate::session_chat_options::forget_session_chat_options(
                            &state, &pid, &sid,
                        );
                    }
                    continue;
                }
                ChatSignIn::SignedIn => None,
                ChatSignIn::Ended { timed_out: true } => Some(Ended::TimeLimit),
                ChatSignIn::Ended { timed_out: false } => Some(Ended::Failed),
                // No sign-in runs any more and none landed: stopped elsewhere (setup's Cancel).
                ChatSignIn::Idle => Some(Ended::Cancelled),
            };
            let chats = {
                let mut book = book();
                book.watching.remove(agent);
                let chats: Vec<((String, String), Wait)> = book
                    .waits
                    .iter()
                    .filter(|(_, wait)| {
                        wait.agent == agent && matches!(wait.phase, Phase::Waiting { .. })
                    })
                    .map(|(key, wait)| (key.clone(), wait.clone()))
                    .collect();
                for (chat, _) in &chats {
                    match &outcome {
                        None => {
                            book.waits.remove(chat);
                        }
                        Some(ended) => {
                            if let Some(wait) = book.waits.get_mut(chat) {
                                wait.phase = Phase::DidntFinish(ended.clone());
                                wait.since = Instant::now();
                            }
                        }
                    }
                }
                chats
            };
            for ((pid, sid), wait) in chats {
                match &outcome {
                    None => finish(&state, &pid, &sid, agent, wait.resend).await,
                    Some(ended) => {
                        crate::session_chat_options::forget_session_chat_options(
                            &state, &pid, &sid,
                        );
                        crate::session_chat_send_diagnostics::record_send_recovery(
                            &state,
                            "sessionChatAgentSignInEnded",
                            &pid,
                            &sid,
                            &format!("{}'s sign-in did not finish: {ended:?}", agent_label(agent)),
                            &[],
                        );
                    }
                }
            }
            return;
        }
    });
}

/// The agent says it is signed in: the chat restarts (its failed start forgotten), and a Native
/// message that failed on the login goes out once more, after anything already held.
async fn finish(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    agent: &'static str,
    resend: Option<String>,
) {
    crate::acp::startup_error::clear(project_id, session_id);
    let restarted = crate::session_chat_queue_runtime::cycle_session(state, project_id, session_id)
        .await
        .is_ok();
    if let Some(text) = resend.filter(|_| restarted) {
        let owned = state.clone();
        let (pid, sid) = (project_id.to_string(), session_id.to_string());
        let queued = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&owned.paths).ok()?;
            crate::session_chat_queue::enqueue_session_chat_prompt(&db, &pid, &sid, &text, true)
                .ok()
        })
        .await
        .ok()
        .flatten()
        .is_some();
        if queued {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state, project_id, session_id,
            );
        }
    }
    crate::session_chat_options::forget_session_chat_options(state, project_id, session_id);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        if restarted {
            "sessionChatAgentSignInRestarted"
        } else {
            "sessionChatAgentSignInRestartFailed"
        },
        project_id,
        session_id,
        &format!(
            "{} is signed in; {} the chat.",
            agent_label(agent),
            if restarted {
                "restarted"
            } else {
                "could not restart"
            }
        ),
        &[],
    );
}
