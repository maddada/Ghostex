//! CDXC:AgentProviders 2026-10-26 DECISION:
//! User: "i'm seeing this appear on a thread because my account was logged out. please add a button to allow me to login there!" The sign-in error card (Claude's "Login expired · Please run /login", Codex's failed token refresh) offers a sign-in button, labeled Sign in again since the user picked the simpler card text on 2026-11-03 (Q1102; it was Reconnect, the label Settings > Accounts gives the same sign-in). On a session that runs on a saved account it runs that account's Settings sign-in (accounts/setup.rs: `ghostex account-login claude --account N`, or `xswap login N`) in the background, so the browser opens on the computer, and once the login is saved it restarts the session on its own conversation the way Switch account does: the card goes away and nothing is retyped. Other sessions on that account showing the same card restart with it. A Claude session on its own login (a plain `claude`) gets Sign in as `/login` typed into the agent, whose sign-in screens the chat already shows as a card; Codex has no /login, so a Codex session on its own login keeps Terminal view only.
//! WHY: Typing /login into a session on a saved account would sign in its shared session profile only, leaving claude-swap's saved login (which every later start of the account reads) as broken as before, and could sign in a different account into that slot.
//! SEE-ALSO: session_chat_agent_sign_in.rs (the card of a chat on the computer's own login), session_chat_agent_restart.rs (the `restartAgent` answer carries `reconnectAccount`), accounts/login_expired.rs (the account shows Needs sign-in until then), packages/gx-chat-core/src/questions/terminal_prompts.rs (click only, never a shortcut).

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::{json, Map, Value};

use crate::accounts::model::{Provider, SavedAccount};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SESSION_CHAT_NOTICE_ACTION_RECONNECT,
};
use crate::storage::open_gxserver_database;

const LABEL: &str = "Sign in again";
/// The button on the card of a Claude session on its own login, which types `/login`.
const OWN_LOGIN_LABEL: &str = "Sign in";

/// How long a Reconnect waits for the browser sign-in before giving up, as the Sign in restart does.
const SIGN_IN_WAIT: Duration = Duration::from_secs(30 * 60);

/// A Reconnect started from a session's card, by `projectId:sessionId`.
struct SignIn {
    job_id: Option<String>,
    account_id: String,
    /// The account as the card names it.
    label: String,
    error: Option<String>,
}

static SIGN_INS: LazyLock<Mutex<HashMap<String, SignIn>>> = LazyLock::new(Default::default);
static RESTARTING_ACCOUNTS: LazyLock<Mutex<HashMap<String, usize>>> =
    LazyLock::new(Default::default);

struct AccountRestartGuard {
    account_id: String,
}

impl AccountRestartGuard {
    fn new(account_id: &str) -> Self {
        if let Ok(mut map) = RESTARTING_ACCOUNTS.lock() {
            *map.entry(account_id.to_string()).or_insert(0) += 1;
        }
        Self {
            account_id: account_id.to_string(),
        }
    }
}

impl Drop for AccountRestartGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = RESTARTING_ACCOUNTS.lock() {
            if let Some(count) = map.get_mut(&self.account_id) {
                if *count <= 1 {
                    map.remove(&self.account_id);
                } else {
                    *count -= 1;
                }
            }
        }
    }
}

/// Whether a chat-card or Settings sign-in for `account_id` is currently running or restarting
/// its sessions, so the recovery pass must leave running chats on that account to it.
pub(crate) fn sign_in_in_progress(state: &AppState, account_id: &str, provider: Provider) -> bool {
    if RESTARTING_ACCOUNTS
        .lock()
        .is_ok_and(|map| map.get(account_id).copied().unwrap_or(0) > 0)
    {
        return true;
    }
    if SIGN_INS.lock().is_ok_and(|sign_ins| {
        sign_ins
            .values()
            .any(|sign_in| sign_in.job_id.is_some() && sign_in.account_id == account_id)
    }) {
        return true;
    }
    crate::accounts::setup::active_for_account(state, account_id, provider)
}

#[cfg(test)]
pub(crate) fn hold_sign_in_for_test(account_id: &str) -> impl Drop {
    AccountRestartGuard::new(account_id)
}

fn key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

fn invalid(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

/// The saved account a session actually runs on, or `None` for a session on the computer's own
/// login. Uses [`crate::accounts::session_identity::running_account_id`], never
/// `display_account_id`, so a plain `claude` chat on `~/.claude` is not mistaken for a saved slot.
pub(crate) fn session_account(
    db: &rusqlite::Connection,
    provider: Provider,
    session: &Value,
) -> Option<SavedAccount> {
    let home = crate::resume_lookup::home_dir();
    session_account_in(db, provider, session, &home)
}

pub(crate) fn session_account_in(
    db: &rusqlite::Connection,
    provider: Provider,
    session: &Value,
    home: &std::path::Path,
) -> Option<SavedAccount> {
    if crate::accounts::launch::session_uses_own_login(provider, session) {
        return None;
    }
    let registry = crate::accounts::store::read(db).ok()?;
    let id =
        crate::accounts::session_identity::running_account_id(&registry, provider, session, home)?
            .to_string();
    registry
        .accounts
        .into_iter()
        .find(|account| account.id == id)
}

/// How the log names the account: "account 4 (name@example.com)".
fn account_label(account: &SavedAccount) -> String {
    match account_email(account) {
        Some(email) => format!("account {} ({email})", account.selector),
        None => format!("account {}", account.selector),
    }
}

fn account_email(account: &SavedAccount) -> Option<String> {
    match account.provider {
        Provider::Claude => crate::session_chat_notice::claude_slot_email(&account.selector)
            .or_else(|| Some(account.name.clone())),
        Provider::Codex | Provider::Grok => Some(account.name.clone()),
    }
    .filter(|email| email.contains('@'))
}

/// How the card names the account: as Settings > Accounts does (`card_account_name`).
fn card_name(account: &SavedAccount) -> String {
    crate::session_chat_notice::card_account_name(
        &account.selector,
        Some(&account.name),
        account_email(account).as_deref(),
    )
}

/// The words of the card's sign-in that say which account it is for, on every step.
///
/// CDXC:AgentProviders 2027-01-01 DECISION: User, of a sign-in that named only the computer: "Didn't even say which account I'm logging into". Every step names the account as Settings > Accounts does, its address, its number and the computer, and the browser step says which account to pick there. Broadcast mode leaves only the number (`card_account_name`).
struct Which {
    /// "Work", as the card's title names it.
    name: String,
    /// The account to pick in the browser: its address, or its name.
    pick: String,
    /// "Codex account 3", or "Codex" for an account without a number on this computer.
    numbered: String,
    /// "account 3 (work@example.com)", or "this account".
    account: String,
    /// "Work (Codex account 3 on m7-arch)".
    whole: String,
}

fn which_account(agent: &str, account: &SavedAccount, computer: &str) -> Which {
    let name = card_name(account);
    // The address as the card may show it: masked while emails are hidden, none in Broadcast mode.
    let email = account_email(account)
        .filter(|_| !crate::session_chat_notice::screenshot_mode_on())
        .map(|email| {
            crate::session_chat_notice::card_account_name(&account.selector, None, Some(&email))
        });
    let number = Some(account.selector.trim()).filter(|number| !number.is_empty());
    let numbered = match number {
        Some(number) => format!("{agent} account {number}"),
        None => agent.to_string(),
    };
    Which {
        pick: email.clone().unwrap_or_else(|| name.clone()),
        // An account named by its number alone (Broadcast mode) isn't said twice.
        whole: if name == format!("Account {}", account.selector) {
            format!("{numbered} on {computer}")
        } else {
            format!("{name} ({numbered} on {computer})")
        },
        numbered,
        account: match (number, email) {
            (Some(number), Some(email)) => format!("account {number} ({email})"),
            (Some(number), None) => format!("account {number}"),
            (None, Some(email)) => email,
            (None, None) => "this account".to_string(),
        },
        name,
    }
}

/// Puts Reconnect on a sign-in error card (session_chat_options/detection.rs), and says what a
/// Reconnect already running or just failed is doing.
pub(crate) fn enrich_notice(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) {
    let home = crate::resume_lookup::home_dir();
    enrich_notice_in(repository, &home, project_id, session_id, notice);
}

pub(crate) fn enrich_notice_in(
    repository: &DomainRepository<'_>,
    home: &std::path::Path,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) {
    // A chat on the computer's own login signs its agent in from the card itself.
    if crate::session_chat_agent_sign_in::decorate_in(
        repository, home, project_id, session_id, notice,
    ) {
        return;
    }
    // A chat bound to a saved account removed from Ghostex offers "Use this computer's login"
    // instead of a broken sign-in or /login action (CDXC:AgentProviders 2026-12-30, Q3646).
    if crate::accounts::removed_account::decorate_notice_in(
        repository, project_id, session_id, notice,
    ) {
        return;
    }
    if !notice.sign_in_error() && !notice.account_disabled() {
        return;
    }
    let (Ok(Some(project)), Ok(Some(session))) = (
        repository.get_project(project_id),
        repository.get_session(project_id, session_id),
    ) else {
        return;
    };
    let Some(provider) = crate::accounts::launch::account_provider(&project, &session) else {
        return;
    };
    let Some(account) = session_account_in(repository.db, provider, &session, home) else {
        if provider == Provider::Claude
            && notice.sign_in_error()
            && !crate::acp::session_is_acp(&session)
        {
            notice.actions.insert(
                0,
                SessionChatTerminalNoticeAction::send_keys(
                    SESSION_CHAT_NOTICE_ACTION_RECONNECT,
                    OWN_LOGIN_LABEL,
                    "/login\r",
                ),
            );
        }
        return;
    };
    if notice.account_disabled() {
        notice.title = format!("{} can't use Claude", card_name(&account));
        return;
    }
    let agent = match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
        Provider::Grok => "Grok Build",
    };
    let computer = crate::connected_computers::this_computer_name();
    let which = which_account(agent, &account, &computer);
    let Which {
        name,
        pick,
        numbered,
        account: numbered_account,
        whole,
    } = &which;
    let running = SIGN_INS.lock().ok().and_then(|sign_ins| {
        sign_ins.get(&key(project_id, session_id)).map(|sign_in| {
            (
                sign_in.job_id.is_some(),
                sign_in.label.clone(),
                sign_in.error.clone(),
            )
        })
    });
    // CDXC:AgentProviders 2026-11-03 DECISION: User picked the simpler card text (Q1102 to Q1104): "<account> is signed out" with what happened and what to do; while the browser sign-in is open the card is a wait ("Finish signing in") without its sign-in button; after a failed one it says "Sign-in didn't finish" and offers Try again. The account is named as Settings > Accounts names it (`card_account_name`).
    let (title, detail, button) = match running {
        Some((true, _, _)) => {
            notice.severity = SessionChatTerminalNoticeSeverity::Warning;
            (
                "Finish signing in".to_string(),
                format!("Pick {pick} in the browser on {computer}. This signs in {numbered}, and the chat continues as soon as you're done."),
                None,
            )
        }
        Some((false, _, Some(error))) => (
            "Sign-in didn't finish".to_string(),
            format!("{whole} is still signed out. {error} Try again, or switch to another account."),
            Some("Try again"),
        ),
        _ => (
            format!("{name} is signed out"),
            format!("{agent}'s login for {numbered_account} on {computer} expired. Sign in again, or switch this chat to another account. Queued messages wait until then."),
            Some(LABEL),
        ),
    };
    notice.title = title;
    notice.detail = Some(detail);
    if let Some(button) = button {
        // One Try again on the card: this one signs in and then starts the agent again itself.
        if button == "Try again" {
            notice.actions.retain(|action| {
                action.id != crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_RETRY_START
            });
        }
        notice.actions.insert(
            0,
            SessionChatTerminalNoticeAction {
                id: SESSION_CHAT_NOTICE_ACTION_RECONNECT.to_string(),
                label: button.to_string(),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: Some(account.id.clone()),
            },
        );
    }
}

/// A Reconnect of this chat: `None` inside while its browser sign-in is open, else why it failed.
pub(crate) fn progress(project_id: &str, session_id: &str) -> Option<Option<String>> {
    let sign_ins = SIGN_INS.lock().ok()?;
    let sign_in = sign_ins.get(&key(project_id, session_id))?;
    Some(match sign_in.job_id {
        Some(_) => None,
        None => Some(sign_in.error.clone().unwrap_or_default()),
    })
}

/// What a Reconnect signs in to.
struct Plan {
    provider: Provider,
    account: SavedAccount,
}

fn plan(state: &AppState, project_id: &str, session_id: &str) -> Result<Plan, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| invalid(error.to_string()))?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| invalid("This session no longer exists."))?;
    let project = repository
        .get_project(project_id)?
        .ok_or_else(|| invalid("This session's project no longer exists."))?;
    let provider = crate::accounts::launch::account_provider(&project, &session)
        .ok_or_else(|| invalid("This agent has no Ghostex account to sign in to."))?;
    let account =
        session_account_in(&db, provider, &session, &state.paths.home_dir).ok_or_else(|| {
            invalid("This chat uses the agent's own login, not a saved account. Sign in to the agent on that computer, then try again.")
        })?;
    Ok(Plan { provider, account })
}

/// The session's account when its saved login is proven to work after the card's error was first
/// seen (`login_expired::proven_since`); `None` when Reconnect has to sign in.
fn proven_plan(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<Option<Plan>, DomainStateError> {
    let plan = plan(state, project_id, session_id)?;
    let since = crate::session_chat_options::cached_session_chat_terminal_notice(
        state, project_id, session_id,
    )
    .filter(|notice| notice.sign_in_error())
    .and_then(|notice| chrono::DateTime::parse_from_rfc3339(&notice.detected_at).ok())
    .map(|at| at.timestamp_millis())
    // No card to date the error by: nothing can be proven after it.
    .unwrap_or(i64::MAX);
    Ok(crate::accounts::login_expired::proven_since(&plan.account, since).then_some(plan))
}

/// How the setup job of a sign-in that began on a chat's card names its owner.
pub(crate) const CARD_OWNER_PREFIX: &str = "sessionChat:";

fn owner(project_id: &str, session_id: &str) -> String {
    format!("{CARD_OWNER_PREFIX}{project_id}:{session_id}")
}

/// One setup-job operation for this Reconnect's owner; the jobs it returns.
fn setup(state: &AppState, params: Value) -> Result<Vec<Value>, DomainStateError> {
    let params = params.as_object().cloned().unwrap_or_default();
    let response = crate::accounts::setup::dispatch(state, &params)?;
    Ok(response["setupJobs"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

#[crate::one_copy]
pub(crate) async fn lifecycle(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    path: &str,
) -> bool {
    #[cfg(test)]
    if let Some(ok) =
        crate::accounts::login_expired::test_lifecycle::invoke(project_id, session_id, path)
    {
        crate::session_chat_options::forget_session_chat_options(state, project_id, session_id);
        return ok;
    }
    let body = json!({ "params": { "projectId": project_id, "sessionId": session_id } });
    let ok = crate::server::handle_zmx_lifecycle_http(
        state,
        path.to_string(),
        uuid::Uuid::new_v4().to_string(),
        &body,
    )
    .await
    .response
    .status()
    .is_success();
    crate::session_chat_options::forget_session_chat_options(state, project_id, session_id);
    ok
}

/// Reconnect on a sign-in error card: starts the account's Settings sign-in, then restarts the
/// session once the login is saved (`finish`).
#[crate::one_copy]
pub(crate) async fn reconnect(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target = crate::session_chat_send::resolve_session_chat_send_target(
        state,
        params,
        SESSION_CHAT_NOTICE_ACTION_RECONNECT,
    )?;
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    let session_key = key(&project_id, &session_id);
    {
        let mut sign_ins = SIGN_INS.lock().map_err(|_| invalid("Try again."))?;
        // A second click while the browser is open changes nothing.
        if sign_ins
            .get(&session_key)
            .is_some_and(|sign_in| sign_in.job_id.is_some())
        {
            return Ok(());
        }
        sign_ins.insert(
            session_key.clone(),
            SignIn {
                job_id: Some(String::new()),
                account_id: String::new(),
                label: String::new(),
                error: None,
            },
        );
    }
    // CDXC:AgentProviders 2026-10-26 DECISION:
    // User (on Q1): the 12:27:06Z "Updated credentials for account 4" that looked like proof MS's saved login had survived was their own sign-in from Settings > Accounts, so "I'm not sure if it was actually just needed a reconnect". Reconnect restarts without a browser sign-in only when the saved login is proven to work after the card appeared (a sign-in through Ghostex, or a good claude-swap usage reading of that login, taken afterwards); otherwise it opens the sign-in.
    let owned = state.clone();
    let (pid, sid) = (project_id.clone(), session_id.clone());
    let proven = tokio::task::spawn_blocking(move || proven_plan(&owned, &pid, &sid))
        .await
        .map_err(|error| invalid(error.to_string()))?;
    if let Ok(Some(plan)) = proven {
        if let Ok(mut sign_ins) = SIGN_INS.lock() {
            sign_ins.remove(&session_key);
        }
        crate::session_chat_send_diagnostics::record_send_recovery(
            state,
            "sessionChatReconnectRestartOnly",
            &project_id,
            &session_id,
            &format!(
                "The saved login of {} worked after the sign-in error, so Reconnect restarted the session without a sign-in.",
                account_label(&plan.account)
            ),
            &[],
        );
        let guard = AccountRestartGuard::new(&plan.account.id);
        let state = state.clone();
        tokio::spawn(async move {
            restart_sessions(&state, &project_id, &session_id, &plan, false).await;
            drop(guard);
            state.accounts.recovery.wake_all();
        });
        return Ok(());
    }
    let started = start(state, &project_id, &session_id).await;
    let (plan, job_id, slept) = match started {
        Ok(started) => started,
        Err(error) => {
            if let Ok(mut sign_ins) = SIGN_INS.lock() {
                sign_ins.remove(&session_key);
            }
            return Err(error);
        }
    };
    if let Ok(mut sign_ins) = SIGN_INS.lock() {
        sign_ins.insert(
            session_key,
            SignIn {
                job_id: Some(job_id.clone()),
                account_id: plan.account.id.clone(),
                label: account_label(&plan.account),
                error: None,
            },
        );
    }
    crate::session_chat_options::forget_session_chat_options(state, &project_id, &session_id);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionChatReconnectStarted",
        &project_id,
        &session_id,
        &format!(
            "Started the sign-in of {} from the chat's sign-in error card.",
            account_label(&plan.account)
        ),
        &[],
    );
    let state = state.clone();
    tokio::spawn(
        async move { finish(&state, &project_id, &session_id, plan, job_id, slept).await },
    );
    Ok(())
}

/// Starts the sign-in job; returns it and whether the session was put to sleep for it.
async fn start(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<(Plan, String, bool), DomainStateError> {
    let owned = state.clone();
    let (pid, sid) = (project_id.to_string(), session_id.to_string());
    let plan = tokio::task::spawn_blocking(move || plan(&owned, &pid, &sid))
        .await
        .map_err(|error| invalid(error.to_string()))??;
    // xswap refuses to replace a login while Codex runs on it, and this session's Codex does.
    let slept = plan.provider == Provider::Codex;
    if slept && !lifecycle(state, project_id, session_id, "/api/sleepSession").await {
        return Err(invalid(
            "Ghostex could not stop this session's Codex to sign in again. Nothing was changed.",
        ));
    }
    let params = json!({
        "operation": "setupStart",
        "owner": owner(project_id, session_id),
        "provider": plan.provider,
        "shareHistory": true,
        "accountId": plan.account.id,
        "selector": plan.account.selector,
    });
    let owned = state.clone();
    let jobs = tokio::task::spawn_blocking(move || setup(&owned, params))
        .await
        .map_err(|error| invalid(error.to_string()));
    let job_id = jobs.and_then(|jobs| jobs).and_then(|jobs| {
        jobs.iter()
            .rev()
            .find(|job| job["acknowledged"] != true)
            .and_then(|job| job["id"].as_str().map(str::to_string))
            .ok_or_else(|| invalid("The sign-in did not start."))
    });
    match job_id {
        Ok(job_id) => Ok((plan, job_id, slept)),
        Err(error) => {
            if slept {
                lifecycle(state, project_id, session_id, "/api/wakeSession").await;
            }
            Err(error)
        }
    }
}

/// Waits for the sign-in to end. Saved: restarts the session (and the account's other sessions
/// showing the same card) on their own conversations. Failed or abandoned: the card says why.
async fn finish(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    plan: Plan,
    job_id: String,
    slept: bool,
) {
    let owner = owner(project_id, session_id);
    let started = Instant::now();
    let outcome = loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if started.elapsed() > SIGN_IN_WAIT {
            let owned = state.clone();
            let params = json!({"operation": "setupCancel", "owner": owner, "jobId": job_id});
            let _ = tokio::task::spawn_blocking(move || setup(&owned, params)).await;
            break Err(
                "The browser sign-in was still open after 30 minutes, so it was stopped."
                    .to_string(),
            );
        }
        let owned = state.clone();
        let params = json!({"operation": "setupStatus", "owner": owner});
        let Ok(Ok(jobs)) = tokio::task::spawn_blocking(move || setup(&owned, params)).await else {
            continue;
        };
        let Some(job) = jobs.iter().find(|job| job["id"] == job_id.as_str()) else {
            break Err("The sign-in stopped before it finished.".to_string());
        };
        match job["status"].as_str() {
            Some("complete") => break Ok(()),
            Some("failed") => {
                break Err(job["error"]
                    .as_str()
                    .unwrap_or("The sign-in did not finish.")
                    .to_string())
            }
            _ => {}
        }
    };
    let restart_guard = outcome
        .is_ok()
        .then(|| AccountRestartGuard::new(&plan.account.id));
    let owned = state.clone();
    let params = json!({"operation": "setupAcknowledge", "owner": owner, "jobId": job_id});
    let _ = tokio::task::spawn_blocking(move || setup(&owned, params)).await;
    let session_key = key(project_id, session_id);
    match outcome {
        Ok(()) => {
            if let Ok(mut sign_ins) = SIGN_INS.lock() {
                sign_ins.remove(&session_key);
            }
            // Its chats ran on the long-lasting token: they all go over to the sign-in there.
            if crate::accounts::long_token::night_cover::moves_chats(&plan.account.id) {
                drop(restart_guard);
                return;
            }
            restart_sessions(state, project_id, session_id, &plan, slept).await;
            drop(restart_guard);
            state.accounts.recovery.wake_all();
        }
        Err(error) => {
            if slept {
                lifecycle(state, project_id, session_id, "/api/wakeSession").await;
            }
            if let Ok(mut sign_ins) = SIGN_INS.lock() {
                sign_ins.insert(
                    session_key,
                    SignIn {
                        job_id: None,
                        account_id: plan.account.id.clone(),
                        label: account_label(&plan.account),
                        error: Some(error.clone()),
                    },
                );
            }
            crate::session_chat_options::forget_session_chat_options(state, project_id, session_id);
            crate::session_chat_send_diagnostics::record_send_recovery(
                state,
                "sessionChatReconnectFailed",
                project_id,
                session_id,
                &format!(
                    "The sign-in of {} did not finish: {error}",
                    account_label(&plan.account)
                ),
                &[],
            );
        }
    }
}

/// The running sessions on `account` whose card still shows the sign-in error, the clicked one (if
/// the sign-in began on a card) first.
fn sessions_to_restart(
    state: &AppState,
    clicked: Option<(String, String)>,
    account: &SavedAccount,
) -> Vec<(String, String)> {
    let mut sessions: Vec<_> = clicked.into_iter().collect();
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return sessions;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let home = &state.paths.home_dir;
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    let Ok(registry) = crate::accounts::store::read(&db) else {
        return sessions;
    };
    for session in repository.list_sessions(None).unwrap_or_default() {
        let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
        else {
            continue;
        };
        if sessions
            .first()
            .is_some_and(|(project, id)| (pid, sid) == (project.as_str(), id.as_str()))
            || session["lifecycleState"].as_str() != Some("running")
            || crate::accounts::login_expired::session_in_turn(&session)
            || crate::accounts::session_identity::running_account_id(
                &registry,
                account.provider,
                &session,
                home,
            ) != Some(account.id.as_str())
        {
            continue;
        }
        // Saving the login forgot what these chats show (accounts/endpoint.rs, `register`).
        if !crate::accounts::login_expired::holds_login_expired(&session) {
            let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
            detector.detect_blocking(pid, sid, agent.as_deref(), false);
            if !crate::session_chat_options::cached_session_chat_terminal_notice(state, pid, sid)
                .is_some_and(|notice| notice.sign_in_error())
            {
                continue;
            }
        }
        sessions.push((pid.to_string(), sid.to_string()));
    }
    sessions
}

async fn restart_sessions(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    plan: &Plan,
    slept: bool,
) {
    let owned = state.clone();
    let clicked = (project_id.to_string(), session_id.to_string());
    let (first, account) = (clicked.clone(), plan.account.clone());
    let sessions =
        tokio::task::spawn_blocking(move || sessions_to_restart(&owned, Some(first), &account))
            .await
            .unwrap_or_else(|_| vec![clicked]);
    restart(state, sessions, &plan.account, slept).await;
}

/// A saved account signed in again from Settings > Accounts here, on this computer's own window or
/// from the user's app elsewhere: the chats that wait on it go on, as after a sign-in from a card.
///
/// CDXC:AgentProviders 2026-12-27 WHY: Sign in again on the card of a coordinator's thread on another computer opens Settings > Accounts of that computer, because only the user's own app may sign in there. Without this the account worked again while the thread stayed on "signed out", and its card asked for the same sign-in once more.
pub(crate) fn signed_in_from_settings(state: &AppState, account_id: &str) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let guard = AccountRestartGuard::new(account_id);
    let (state, account_id) = (state.clone(), account_id.to_string());
    runtime.spawn(async move {
        let owned = state.clone();
        let waiting = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&owned.paths).ok()?;
            let account = crate::accounts::store::read(&db)
                .ok()?
                .accounts
                .into_iter()
                .find(|account| account.id == account_id)?;
            let sessions = sessions_to_restart(&owned, None, &account);
            Some((sessions, account))
        })
        .await;
        if let Ok(Some((sessions, account))) = waiting {
            restart(&state, sessions, &account, false).await;
        }
        drop(guard);
        state.accounts.recovery.wake_all();
    });
}

#[cfg(test)]
pub(crate) async fn restart_for_test(
    state: &AppState,
    clicked: Option<(String, String)>,
    account: &SavedAccount,
) {
    let guard = AccountRestartGuard::new(&account.id);
    let owned = state.clone();
    let acc = account.clone();
    let sessions = tokio::task::spawn_blocking(move || sessions_to_restart(&owned, clicked, &acc))
        .await
        .unwrap_or_default();
    restart(state, sessions, account, false).await;
    drop(guard);
}

/// Restarts `sessions` on their own conversations; `slept` when the first already sleeps.
async fn restart(
    state: &AppState,
    sessions: Vec<(String, String)>,
    account: &SavedAccount,
    slept: bool,
) {
    // Every one sleeps before any wakes: claude-swap seeds an account's shared session profile
    // from the new login only once no Claude runs on it.
    for (index, (pid, sid)) in sessions.iter().enumerate() {
        if index == 0 && slept {
            continue;
        }
        let switch_lock = crate::acp::channel::session_switch_lock(pid, sid);
        let _switch_guard = switch_lock.lock().await;
        lifecycle(state, pid, sid, "/api/sleepSession").await;
    }
    for (pid, sid) in &sessions {
        let switch_lock = crate::acp::channel::session_switch_lock(pid, sid);
        let _switch_guard = switch_lock.lock().await;
        let owned = state.clone();
        let (p, s) = (pid.clone(), sid.clone());
        let cleared = tokio::task::spawn_blocking(move || {
            crate::accounts::login_expired::clear_hold(&owned, &p, &s)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        let woke = lifecycle(state, pid, sid, "/api/wakeSession").await;
        if woke && cleared {
            crate::session_chat_queue_runtime::kick_session_chat_queue();
        }
        crate::session_chat_send_diagnostics::record_send_recovery(
            state,
            if woke {
                "sessionChatReconnectRestarted"
            } else {
                "sessionChatReconnectRestartFailed"
            },
            pid,
            sid,
            &format!(
                "{} signed in again; {} the agent on its own conversation.",
                account_label(account),
                if woke {
                    "restarted"
                } else {
                    "could not restart"
                }
            ),
            &[],
        );
    }
}
