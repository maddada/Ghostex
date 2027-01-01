//! CDXC:AgentProviders 2026-10-26 DECISION:
//! User: an account must show as needing sign-in once one of its sessions reports "Login expired · Please run /login", in Settings > Accounts, `ghostex accounts` and wherever new sessions pick an account, so nothing new starts on it until it is signed in again. Its state used to come only from claude-swap's reading of the saved login (`usageStatus`), which never sees a running session's own login fail: on 2026-10-26 four sessions on account 4 stopped on "Login expired" while the account still read "ready". The recovery pass now marks the account (`login_expired_at`), discovery reports a marked account as `loginRequired`, and no automatic rule, pinned rule or account switch picks it. A sign-in through Ghostex (Settings > Accounts' Reconnect, the chat card's Reconnect) clears it, and so do a real reply from a session on the account and a claude-swap usage reading of its saved login taken afterwards, which prove the login works again (on 2026-10-26 account 4 was signed in again outside Ghostex two minutes after its sessions failed).
//! WHY: As with a disabled organization (disabled.rs), the screen alone cannot say which login failed, because a resumed CLI repaints the previous login's error; only a transcript error recorded after the session moved to its current account, under that account's own login, with no reply after it, marks the account. An error from before the account last signed in never marks it again. Claude only for now: Ghostex reads Codex's sign-in errors only from its screen, which a resumed Codex can repaint.
//! SEE-ALSO: helpers.rs (`discover_row`), store.rs (`login_expired`), default_account.rs, model.rs (`auto_switchable`), setup.rs (clears on sign-in), session_chat_account_sign_in.rs (the card's Reconnect).
//! CDXC:AgentProviders 2026-11-17 DECISION:
//! User: when a Claude session Ghostex starts or resumes hits "Login expired · Please run /login", Ghostex moves it to another ready account by itself and carries on, the way a session at its usage limit moves; the expired account is marked Needs sign-in so no new session (a coordinator's new thread included) starts on it, and the user is told once that it needs /login. On 2026-11-16 every new thread started on account 4 (MS, the default for new sessions) died on its first turn, and the mark never came: each session was switched away by hand within seconds, before a recovery pass saw its error card, and the switch time then hid the error from every later check. So a switch that leaves an account with an unanswered login error on it marks the account too (`mark_left_account`).
//! WHY: The automatic switch also accepts an account whose usage could not be read (its last reading still had room), because staying on an expired login fails every turn for certain, while `recovery::ranked` needs a fresh reading that a locked Keychain (cswap `keychain_unavailable`) denies every account.
//! SEE-ALSO: recovery.rs (`plan_session` runs `recover`), endpoint.rs (`select` runs `mark_left_account`), disabled.rs (the same switch for a disabled organization).

use super::{continuation::SwitchSource, disabled, endpoint, launch, model::*, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{GxserverLogInput, LogLevel},
    notification_feed::{
        blocks::NEVER_MUTED_BLOCKS_MARK,
        broadcast_notification_feed_changed,
        store::{
            insert_notification_feed_row, notification_agent_icon, NewNotificationFeedRow,
            NOTIFICATION_FEED_KIND_CUSTOM,
        },
    },
    server::AppState,
    session_chat_history_facts::{history_facts, Newest, Window},
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

/// What Settings > Accounts and `ghostex accounts` say about a marked account.
pub(crate) const NOTICE: &str =
    "A session on this account reported that its login expired. Reconnect it to use it again.";

/// Whether a Claude or Codex transcript record reports that the login expired or its refresh
/// token failed (Claude's "Login expired · Please run /login", `authentication_failed`; Codex's
/// `event_msg` `task_complete.error` / `error` / `stream_error` with `unauthorized` or
/// `"Your access token could not be refreshed"`).
///
/// CDXC:AgentProviders 2026-12-12 DECISION (Q3 `hold-switch-replay`):
/// User after a 66-minute Codex ACP blackout (17 consecutive 1-second refresh-token crashes):
/// "issue was i didn't see anything happen it was just showing thinking.. please fix this show me
/// someting or automatically try to self heal then show me some card explaiing what's going on
/// please". Codex rollouts record timestamped `task_complete.error` auth failures directly, so
/// Codex now uses the same automatic account mark, self-heal switch, and needs-attention card as
/// Claude.
pub(crate) fn transcript_record_login_expired(record: &Value) -> bool {
    if record["isApiErrorMessage"] == true
        && (record["error"] == "authentication_failed"
            || record["message"]["content"]
                .as_array()
                .is_some_and(|blocks| {
                    blocks.iter().any(|block| {
                        block["text"]
                            .as_str()
                            .is_some_and(|text| text.contains("Please run /login"))
                    })
                }))
    {
        return true;
    }
    if record["type"] == "event_msg" {
        let payload = &record["payload"];
        let kind = payload["type"].as_str();
        let (code, message) = match kind {
            Some("task_complete") => (
                payload["error"]["codex_error_info"]
                    .as_str()
                    .or_else(|| payload["error"]["codexErrorInfo"].as_str()),
                payload["error"]["message"].as_str(),
            ),
            Some("error" | "stream_error") => (
                payload["codex_error_info"]
                    .as_str()
                    .or_else(|| payload["codexErrorInfo"].as_str()),
                payload["message"].as_str(),
            ),
            _ => (None, None),
        };
        if code.is_some_and(|c| c.eq_ignore_ascii_case("unauthorized")) {
            return true;
        }
        if let Some(msg) = message {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("access token could not be refreshed")
                || lower.contains("token could not be refreshed")
                || lower.contains("refresh_token_reused")
                || (lower.contains("login expired") && lower.contains("/login"))
            {
                return true;
            }
        }
    }
    false
}

/// The newest login error and the newest real reply in a Claude or Codex transcript tail, in
/// milliseconds.
#[derive(Debug, Default, PartialEq, Eq)]
struct TranscriptLogin {
    expired_at: Option<i64>,
    replied_at: Option<i64>,
}

/// The same two as the history file's rows give them (session_chat_history_facts.rs).
#[derive(Clone, Default)]
pub(crate) struct LoginFacts {
    expired_at: Newest<i64>,
    replied_at: Newest<i64>,
}

impl LoginFacts {
    pub(crate) fn row(&mut self, at: u64, record: &Value) {
        let Some(timestamp) = crate::session_chat::parse_timestamp(record.get("timestamp")) else {
            return;
        };
        if transcript_record_login_expired(record) {
            self.expired_at.set(at, timestamp);
            return;
        }
        let payload = &record["payload"];
        let claude_reply = record["type"] == "assistant"
            && record["isApiErrorMessage"] != true
            && record["message"]["model"]
                .as_str()
                .is_some_and(|model| model != "<synthetic>");
        let codex_reply = (record["type"] == "response_item"
            && payload["type"] == "message"
            && payload["role"] == "assistant")
            || (record["type"] == "event_msg" && payload["type"] == "agent_message")
            || (record["type"] == "event_msg"
                && payload["type"] == "item_completed"
                && payload["item"]["type"] == "AgentMessage");
        if claude_reply || codex_reply {
            self.replied_at.set(at, timestamp);
        }
    }

    fn login(&self, window: Window) -> TranscriptLogin {
        TranscriptLogin {
            expired_at: self.expired_at.get(window).copied(),
            replied_at: self.replied_at.get(window).copied(),
        }
    }
}

#[cfg(test)]
fn read_transcript(text: &str) -> TranscriptLogin {
    let (facts, window) = crate::session_chat_history_facts::HistoryFacts::of_text(text);
    facts.login.login(window)
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    /// Mark the account, as of the error's own time.
    Mark(i64),
    Clear,
}

/// What one session's transcript says about its account's login. `since` is when the session
/// moved to the account, `marked_at` the account's mark, `confirmed_at` when its saved login was
/// last known to work (a sign-in, a reply after a mark, or a good usage reading of it), and `card`
/// whether the session shows the sign-in error card now.
fn decide(
    transcript: &TranscriptLogin,
    since: i64,
    marked_at: Option<i64>,
    confirmed_at: Option<i64>,
    card: bool,
) -> Option<Change> {
    if let Some(marked) = marked_at {
        return (transcript
            .replied_at
            .is_some_and(|replied| replied > marked)
            || confirmed_at.is_some_and(|confirmed| confirmed > marked))
        .then_some(Change::Clear);
    }
    let expired = transcript.expired_at?;
    (card
        && expired > since
        && confirmed_at.is_none_or(|confirmed| expired > confirmed)
        && transcript
            .replied_at
            .is_none_or(|replied| replied < expired))
    .then_some(Change::Mark(expired))
}

/// Whether claude-swap read the saved login's usage after `marked`, so that login works: its own
/// status `ok`, a live reading (not the last good one kept through a failure), fetched later.
pub(crate) fn read_after(status: &str, live: bool, fetched_at: Option<&str>, marked: &str) -> bool {
    status == "ok"
        && live
        && millis(fetched_at)
            .zip(millis(Some(marked)))
            .is_some_and(|(fetched, marked)| fetched > marked)
}

/// When claude-swap last read account `id`'s usage with its saved login, if that reading worked.
fn reading_at(id: &str) -> Option<i64> {
    super::runtime::current_snapshot()
        .accounts
        .iter()
        .find(|account| super::endpoint::account_id(account) == id)
        .filter(|account| {
            account.status == "ready"
                && account.usage_error.is_none()
                && !account.usage_stale
                // A token's reading was taken with another computer's sign-in.
                && !account.long_token
        })
        .and_then(|account| millis(account.usage_updated_at.as_deref()))
}

/// Whether `account`'s saved login is proven to work after `since` (milliseconds): it signed in
/// through Ghostex or was seen working again (`login_confirmed_at`), or claude-swap read its usage
/// with it, after then. Reconnect restarts without a browser sign-in only then.
pub(crate) fn proven_since(account: &SavedAccount, since: i64) -> bool {
    proven(
        millis(account.login_confirmed_at.as_deref()),
        reading_at(&account.id),
        since,
    )
}

fn proven(confirmed_at: Option<i64>, read_at: Option<i64>, since: i64) -> bool {
    confirmed_at.max(read_at).is_some_and(|at| at > since)
}

fn millis(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
        .map(|time| time.timestamp_millis())
}

fn provider_name(provider: Provider) -> &'static str {
    provider.label()
}

fn supports_login_expired(provider: Provider) -> bool {
    matches!(provider, Provider::Claude | Provider::Codex)
}

/// BLOCKING (`history_facts`).
fn transcript_login(session: &Value, provider: Provider) -> Option<TranscriptLogin> {
    let agent_id = provider.id();
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(Some(agent_id))?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str),
        session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str),
    )?;
    history_facts(&path, |facts, window| facts.login.login(window))
}

/// Recovery-pass step for one running session: marks its account when the session shows the
/// sign-in error card for a login that failed on that account, and clears the mark once a session
/// on the account answers again. Never owns the session; the other recovery steps still run.
fn observe(
    state: &AppState,
    db: &rusqlite::Connection,
    old: &Value,
    provider: Provider,
) -> Result<(), DomainStateError> {
    let (Some(pid), Some(sid)) = (old["projectId"].as_str(), old["sessionId"].as_str()) else {
        return Ok(());
    };
    if !supports_login_expired(provider)
        || super::launch::session_uses_own_login(provider, old)
        || old["lifecycleState"].as_str() != Some("running")
        || disabled::switch_in_progress(old)
    {
        return Ok(());
    }
    // Snapshot registry + account login fields + monotonic epoch atomically under `mutation_gate`
    // before reading the transcript tail, so a reconnect between registry read and epoch capture
    // cannot slip through with stale `login_confirmed_at`.
    let (registry, id, started_epoch, pre_marked_raw, pre_confirmed_raw) = {
        let _gate = state.accounts.mutation_gate();
        let registry = store::read(db)?;
        let Some(id) = super::session_identity::running_account_id(
            &registry,
            provider,
            old,
            &state.paths.home_dir,
        )
        .map(str::to_string) else {
            return Ok(());
        };
        let Some(account) = registry.accounts.iter().find(|a| a.id == id) else {
            return Ok(());
        };
        let started_epoch = super::epoch::current(&id);
        let pre_marked_raw = account.login_expired_at.clone();
        let pre_confirmed_raw = account.login_confirmed_at.clone();
        (
            registry,
            id,
            started_epoch,
            pre_marked_raw,
            pre_confirmed_raw,
        )
    };
    let marked_at = millis(pre_marked_raw.as_deref());
    let card = crate::session_chat_options::cached_session_chat_terminal_notice(state, pid, sid)
        .is_some_and(|notice| notice.sign_in_error());
    // Reading the transcript is the costly part: only a marked account or a card needs it.
    if marked_at.is_none() && !card || disabled::written_by_other_login(state, &registry, old, &id)
    {
        return Ok(());
    }
    let Some(transcript) = transcript_login(old, provider) else {
        return Ok(());
    };
    let since = millis(
        old.pointer("/runtimeSettings/accountSuppressedUsageNoticeAt")
            .and_then(Value::as_str),
    )
    .unwrap_or(i64::MIN);
    let confirmed_at = millis(pre_confirmed_raw.as_deref()).max(reading_at(&id));
    let Some(change) = decide(&transcript, since, marked_at, confirmed_at, card) else {
        return Ok(());
    };
    let _gate = state.accounts.mutation_gate();
    if !super::epoch::is_current(&id, started_epoch) {
        return Ok(());
    }
    let mut registry = store::read(db)?;
    let Some(fresh_account) = registry.accounts.iter().find(|a| a.id == id) else {
        return Ok(());
    };
    if fresh_account.login_expired_at != pre_marked_raw
        || fresh_account.login_confirmed_at != pre_confirmed_raw
    {
        return Ok(());
    }
    if let Change::Mark(at) = change {
        mark(state, db, &id, at, old, "recovery")?;
        return Ok(());
    }
    let Some(account) = registry.accounts.iter_mut().find(|a| a.id == id) else {
        return Ok(());
    };
    account.login_expired_at = None;
    account.login_confirmed_at = Some(Utc::now().to_rfc3339());
    let name = account.name.clone();
    store::write(db, &registry)?;
    super::epoch::bump(&id);
    state.accounts.invalidate();
    log(
        state,
        "accountLoginWorksAgain",
        json!({ "accountId": id, "name": name, "projectId": pid, "sessionId": sid }),
    );
    Ok(())
}

/// Marks account `id` Needs sign-in as of `at` (milliseconds) and tells the user once, on the
/// session that hit the error; false when it already was. The caller holds `accounts.mutations`.
fn mark(
    state: &AppState,
    db: &rusqlite::Connection,
    id: &str,
    at: i64,
    session: &Value,
    source: &str,
) -> Result<bool, DomainStateError> {
    let mut registry = store::read(db)?;
    let Some(account) = registry.accounts.iter_mut().find(|a| a.id == id) else {
        return Ok(false);
    };
    if account.login_expired_at.is_some() {
        return Ok(false);
    }
    account.login_expired_at = DateTime::<Utc>::from_timestamp_millis(at)
        .map(|at| at.to_rfc3339())
        .or_else(|| Some(Utc::now().to_rfc3339()));
    let name = account.name.clone();
    let provider_id = account.provider.id();
    store::write(db, &registry)?;
    super::epoch::bump(id);
    state.accounts.invalidate();
    crate::telemetry::reliability_error("provider_auth_failed", Some(provider_id));
    log(
        state,
        "accountLoginExpired",
        json!({
            "accountId": id, "name": name, "source": source,
            "projectId": session["projectId"], "sessionId": session["sessionId"],
        }),
    );
    let account = registry.accounts.iter().find(|a| a.id == id);
    super::long_token::night_cover::note_login_error(db, id);
    if let Some(account) =
        account.filter(|_| !super::long_token::night_cover::holds_bell(state, db, id, session))
    {
        announce(state, db, session, account);
    }
    Ok(true)
}

/// A Native session's agent refused to start because its login no longer works: its account is
/// marked Needs sign-in. BLOCKING.
///
/// CDXC:AgentProviders 2026-12-17 WHY:
/// GitHub #1772: the checks above read a login error from a transcript, and an agent that never started wrote none, so an account kept reading "ready" while every thread on it failed to start for three hours. The failed start itself is the evidence. One launched before the account's last sign-in says nothing about the new login.
pub(crate) fn start_refused(state: &AppState, project_id: &str, session_id: &str, refused_at: i64) {
    let launched = refused_at
        - crate::acp::startup_error::launched_ago(project_id, session_id)
            .map_or(0, |ago| ago.as_millis() as i64);
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repo.get_session(project_id, session_id) else {
        return;
    };
    let Some(id) = refused_account(&session, refused_at) else {
        return;
    };
    let _gate = state.accounts.mutation_gate();
    let Ok(registry) = store::read(&db) else {
        return;
    };
    let refused = registry
        .accounts
        .iter()
        .find(|account| account.id == id && supports_login_expired(account.provider))
        .is_some_and(|account| {
            millis(account.login_confirmed_at.as_deref())
                .is_none_or(|confirmed| launched > confirmed)
        });
    if refused {
        let _ = mark(state, &db, id, refused_at, &session, "failedStart");
    }
}

/// The account whose agent refused to start at `refused_at`: during an account switch the one the
/// switch starts, since the session names the account it is leaving until the switch worked.
fn refused_account(session: &Value, refused_at: i64) -> Option<&str> {
    let runtime = &session["runtimeSettings"];
    let switch = &runtime["accountSwitch"];
    let switching = match switch["phase"].as_str() {
        Some("switching" | "resuming") => true,
        // This refusal is what failed it.
        Some("failed") => millis(switch["updatedAt"].as_str()).is_some_and(|at| at >= refused_at),
        _ => false,
    };
    switching
        .then(|| switch["toAccountId"].as_str())
        .flatten()
        .or_else(|| runtime["accountId"].as_str())
}

/// Sessions on these accounts that Ghostex gave up restarting because their login had expired
/// start again by themselves now that it works (session_self_heal.rs).
fn restart_given_up(state: &AppState, db: &rusqlite::Connection, accounts: &[String]) {
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    for key in crate::session_self_heal::gave_up_sessions().into_keys() {
        let stopped_by_login =
            crate::acp::startup_error::get(&key.0, &key.1).is_some_and(|error| error.is_auth);
        let on_account = || {
            repo.get_session(&key.0, &key.1)
                .ok()
                .flatten()
                .and_then(|session| {
                    session
                        .pointer("/runtimeSettings/accountId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .is_some_and(|id| accounts.contains(&id))
        };
        if stopped_by_login && on_account() && crate::session_self_heal::forget_give_up(&key) {
            log(
                state,
                "sessionSelfHealResumedAfterSignIn",
                json!({ "projectId": key.0, "sessionId": key.1 }),
            );
        }
    }
}

/// The one bell row that says the account needs signing in again, on the session that found out.
pub(super) fn announce(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    account: &SavedAccount,
) {
    let label = launch::saved_account_label(account);
    let email = super::runtime::current_snapshot()
        .accounts
        .iter()
        .find(|found| endpoint::account_id(found) == account.id)
        .map(|found| found.email.clone())
        .unwrap_or_default();
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    // `label` is "account ST", or "account <email>" for an account with no short name.
    let who = if email.is_empty() || label.contains(&email) {
        label.clone()
    } else {
        format!("{label} ({email})")
    };
    let pname = provider_name(account.provider);
    let row = NewNotificationFeedRow {
        project_id: pid.to_string(),
        session_id: sid.to_string(),
        kind: NOTIFICATION_FEED_KIND_CUSTOM,
        title: format!("{pname} {label} is signed out"),
        subtitle: session["title"].as_str().unwrap_or_default().to_string(),
        body: format!(
            "The login for {pname} {who} expired, so active chats switch to another ready account when one is available. Sign in again in Settings > Accounts to use it again."
        ),
        agent_name: notification_agent_icon(session),
        attention_event_id: Some(NEVER_MUTED_BLOCKS_MARK.to_string()),
    };
    if insert_notification_feed_row(db, row).is_ok() {
        broadcast_notification_feed_changed(state);
    }
}

/// When the session's transcript holds a login error for `account` that nothing answered since:
/// recorded after the session moved to the account, under the account's own login, after its
/// login last worked, with no real reply after it. Milliseconds.
pub(super) fn unanswered_error(
    state: &AppState,
    registry: &Registry,
    session: &Value,
    account: &SavedAccount,
) -> Option<i64> {
    if disabled::written_by_other_login(state, registry, session, &account.id) {
        return None;
    }
    let found = transcript_login(session, account.provider)?;
    let since = millis(
        session
            .pointer("/runtimeSettings/accountSuppressedUsageNoticeAt")
            .and_then(Value::as_str),
    )
    .unwrap_or(i64::MIN);
    let confirmed_at = millis(account.login_confirmed_at.as_deref()).max(reading_at(&account.id));
    let expired = found.expired_at?;
    (expired > since
        && confirmed_at.is_none_or(|confirmed| expired > confirmed)
        && found.replied_at.is_none_or(|replied| replied < expired))
    .then_some(expired)
}

/// A switch is about to move `session` off `from`: when the session's last turn there failed on an
/// expired login, the account is marked Needs sign-in now, since after the switch its error is
/// older than the switch and no later check counts it. The caller holds `accounts.mutations`.
pub(crate) fn mark_left_account(
    state: &AppState,
    db: &rusqlite::Connection,
    registry: &Registry,
    session: &Value,
    from: &str,
) {
    let Some(account) = registry
        .accounts
        .iter()
        .find(|a| a.id == from && supports_login_expired(a.provider))
    else {
        return;
    };
    if account.login_expired_at.is_some()
        || launch::session_uses_own_login(account.provider, session)
    {
        return;
    }
    if let Some(at) = unanswered_error(state, registry, session, account) {
        let _ = mark(state, db, from, at, session, "switch");
    }
}

/// The account a session whose login expired moves to: the one a usage-limit switch picks, else,
/// while no account's usage can be read, the lowest-numbered ready account set to Automatic whose
/// last reading still had room (see the module's 2026-11-17 WHY).
fn replacement(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    session: &Value,
    current: &str,
    allowed_ids: Option<&[String]>,
) -> Option<String> {
    let policy = launch::effective_policy(registry, provider, session);
    if let Some(best) = super::recovery::ranked_in_pool(
        registry,
        snapshot,
        provider,
        Some(current),
        "",
        policy.priority,
        allowed_ids,
    )
    .first()
    {
        return Some(best.id.clone());
    }
    registry
        .accounts
        .iter()
        .filter(|a| {
            a.provider == provider
                && a.takes_chats()
                && a.id != current
                && super::workspace_pool::in_pool(&a.id, allowed_ids)
                // Nobody reads what is left on it.
                && super::long_token::night_cover::on(&a.id).is_none()
        })
        .filter(|a| {
            snapshot.accounts.iter().any(|found| {
                endpoint::account_id(found) == a.id
                    && found.status == "ready"
                    && found.usage.iter().all(|w| w.used_percent < 100.)
            })
        })
        .min_by_key(|a| (a.selector.parse::<u32>().unwrap_or(u32::MAX), a.id.clone()))
        .map(|a| a.id.clone())
}

/// When an unbound chat on the computer's own login (`~/.claude` / `~/.codex`) has a login error
/// in its transcript with no newer reply or sign-in. Returns `None` while the first own-login
/// status reading has not finished yet (e.g. right after a server restart) so a chat whose own
/// login already works again is not moved unnecessarily.
fn unanswered_own_login_error(session: &Value, provider: Provider) -> Option<i64> {
    let found = transcript_login(session, provider)?;
    let since = millis(
        session
            .pointer("/runtimeSettings/accountSuppressedUsageNoticeAt")
            .and_then(Value::as_str),
    )
    .unwrap_or(i64::MIN);
    let status = match provider {
        Provider::Claude => crate::session_chat_own_login::claude_signed_in_status(),
        Provider::Codex => crate::session_chat_own_login::codex_signed_in_status(),
        Provider::Grok => return None,
    };
    let signed_in = match status {
        crate::session_chat_own_login::OwnLoginStatus::Unknown => return None,
        crate::session_chat_own_login::OwnLoginStatus::SignedOut => None,
        crate::session_chat_own_login::OwnLoginStatus::SignedInSince(at) => Some(at),
    };
    let expired = found.expired_at?;
    (expired > since
        && signed_in.is_none_or(|at| expired > at)
        && found.replied_at.is_none_or(|replied| replied < expired))
    .then_some(expired)
}

/// The ready automatic saved account an unbound own-login chat moves to on an expired login,
/// excluding any saved account matching `~/.claude` / `~/.codex` (`display_account_id`).
pub(crate) fn own_login_replacement(
    db: &rusqlite::Connection,
    project: &Value,
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    session: &Value,
    home: &std::path::Path,
) -> Option<String> {
    let exclude = super::session_identity::display_account_id(registry, provider, session, home)
        .unwrap_or("");
    let workspace_pool = super::workspace_pool::session_pool(db, project, session, provider);
    replacement(
        registry,
        snapshot,
        provider,
        session,
        exclude,
        workspace_pool.as_deref(),
    )
}

/// Recovery-pass step for one running Claude or Codex session: when it shows the sign-in error
/// card for an expired login on its account, the account is marked and the session moves to
/// another ready account, which continues the task the way a usage-limit switch does. True when it
/// owned the session this pass.
pub(crate) fn recover(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    snapshot: &Snapshot,
    project: &Value,
    old: &Value,
    provider: Provider,
) -> Result<bool, DomainStateError> {
    let _ = observe(state, db, old, provider);
    let (Some(pid), Some(sid)) = (old["projectId"].as_str(), old["sessionId"].as_str()) else {
        return Ok(false);
    };
    if !supports_login_expired(provider)
        || launch::session_uses_own_login(provider, old)
        || old["lifecycleState"].as_str() != Some("running")
        || disabled::switch_in_progress(old)
    {
        return Ok(false);
    }
    let notice = crate::session_chat_options::cached_session_chat_terminal_notice(state, pid, sid);
    // A running chat bound to a removed account stays untouched while healthy, but once its live
    // agent reports an actual login/start failure (`account_removed_blocking`) persist the hold so
    // waiting messages stay held across a gxserver restart until the user clicks.
    if notice
        .as_ref()
        .is_some_and(|notice| notice.account_removed_blocking())
    {
        if old
            .pointer("/runtimeSettings/accountRecoverySuppressed")
            .and_then(Value::as_bool)
            != Some(true)
            && old
                .pointer("/runtimeSettings/accountRecovery/status")
                .and_then(Value::as_str)
                != Some("needsAttention")
        {
            let _gate = state.accounts.mutation_gate();
            if let Some(session) = repo.get_session(pid, sid)? {
                let registry = store::read(db)?;
                if super::removed_account::of_session(&registry, project, &session).is_some()
                    && session["lifecycleState"].as_str() == Some("running")
                    && !disabled::switch_in_progress(&session)
                    && session
                        .pointer("/runtimeSettings/accountRecoverySuppressed")
                        .and_then(Value::as_bool)
                        != Some(true)
                    && session
                        .pointer("/runtimeSettings/accountRecovery/status")
                        .and_then(Value::as_str)
                        != Some("needsAttention")
                {
                    let attention = json!({
                        "status": "needsAttention",
                        "trigger": "loginExpired",
                        "attempt": 0,
                        "reason": "Account removed",
                        "updatedAt": Utc::now().to_rfc3339(),
                    });
                    super::recovery::save(state, repo, &session, attention)?;
                }
            }
        }
        return Ok(true);
    }
    if !notice.is_some_and(|notice| notice.sign_in_error()) {
        return Ok(false);
    }
    let _gate = state.accounts.mutation_gate();
    let Some(session) = repo.get_session(pid, sid)? else {
        return Ok(true);
    };
    if session["lifecycleState"].as_str() != Some("running")
        || disabled::switch_in_progress(&session)
    {
        return Ok(true);
    }
    let registry = store::read(db)?;
    let Some(current) = super::session_identity::running_account_id(
        &registry,
        provider,
        &session,
        &state.paths.home_dir,
    )
    .map(str::to_string) else {
        // Unbound chat on the computer's own login (~/.claude / ~/.codex): never mark any saved
        // account expired, but still move it to another ready automatic account when one exists
        // (CDXC:AgentProviders 2026-11-17 DECISION). Chats bound to a removed account stay alone.
        let has_account_id = session
            .pointer("/runtimeSettings/accountId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty());
        if has_account_id || unanswered_own_login_error(&session, provider).is_none() {
            return Ok(false);
        }
        let policy = launch::effective_policy(&registry, provider, &session);
        if !policy.enabled
            || session
                .pointer("/runtimeSettings/accountRecoverySuppressed")
                .and_then(Value::as_bool)
                == Some(true)
            || session
                .pointer("/runtimeSettings/accountRecovery/status")
                .and_then(Value::as_str)
                == Some("needsAttention")
        {
            return Ok(false);
        }
        let Some(target) = own_login_replacement(
            db,
            project,
            &registry,
            snapshot,
            provider,
            &session,
            &state.paths.home_dir,
        ) else {
            return Ok(false);
        };
        match endpoint::select(
            state,
            repo,
            &registry,
            snapshot,
            project,
            &session,
            Some(&target),
            SwitchSource::Automatic,
        ) {
            Ok(()) => {
                log(
                    state,
                    "accountLoginExpiredSwitch",
                    json!({ "projectId": pid, "sessionId": sid, "from": Value::Null, "to": target }),
                );
                endpoint::publish(state, repo, &session)?;
            }
            Err(error) => {
                let session = repo.get_session(pid, sid)?.unwrap_or(session);
                let attention = json!({
                    "status": "needsAttention", "trigger": "loginExpired", "attempt": 0,
                    "reason": error.message, "updatedAt": Utc::now().to_rfc3339()
                });
                super::recovery::save(state, repo, &session, attention)?;
            }
        }
        return Ok(true);
    };
    let Some(account) = registry.accounts.iter().find(|a| a.id == current) else {
        return Ok(false);
    };
    let Some(expired_at) = unanswered_error(state, &registry, &session, account) else {
        return Ok(false);
    };
    mark(state, db, &current, expired_at, &session, "recovery")?;
    let registry = store::read(db)?;
    let policy = launch::effective_policy(&registry, provider, &session);
    if !policy.enabled
        || session
            .pointer("/runtimeSettings/accountRecoverySuppressed")
            .and_then(Value::as_bool)
            == Some(true)
        || session
            .pointer("/runtimeSettings/accountRecovery/status")
            .and_then(Value::as_str)
            == Some("needsAttention")
    {
        return Ok(true);
    }
    let attention = |reason: &str| {
        json!({
            "status": "needsAttention", "trigger": "loginExpired", "attempt": 0,
            "reason": reason, "updatedAt": Utc::now().to_rfc3339()
        })
    };
    let pname = provider_name(provider);
    // The account's own one-year sign-in, once no other account can take the chat.
    let covered = |session: &Value| -> Result<bool, DomainStateError> {
        let Some(account) = registry.accounts.iter().find(|a| a.id == current) else {
            return Ok(false);
        };
        if !super::long_token::night_cover::begin(state, db, session, account) {
            return Ok(false);
        }
        super::recovery::save(
            state,
            repo,
            session,
            super::long_token::night_cover::waiting(),
        )?;
        Ok(true)
    };
    // The user set the account up to go on with it, so its chats stay.
    if super::long_token::steps_in(&current) && covered(&session)? {
        return Ok(true);
    }
    // An account set to Manual (rigid) keeps its sessions (`SavedAccount::keeps_its_sessions`).
    if registry
        .accounts
        .iter()
        .find(|a| a.id == current)
        .is_some_and(SavedAccount::keeps_its_sessions)
    {
        if covered(&session)? {
            return Ok(true);
        }
        super::recovery::save(
            state,
            repo,
            &session,
            attention(&format!(
                "{pname} is signed out on this account. It is set to Manual (rigid), so this chat stays on it. Sign in again on the card or switch this chat to another account."
            )),
        )?;
        return Ok(true);
    }
    let workspace_pool = super::workspace_pool::session_pool(db, project, &session, provider);
    let Some(target) = replacement(
        &registry,
        snapshot,
        provider,
        &session,
        &current,
        workspace_pool.as_deref(),
    ) else {
        if covered(&session)? {
            return Ok(true);
        }
        super::recovery::save(
            state,
            repo,
            &session,
            attention(&format!(
                "{pname} is signed out, and no other automatic {pname} account is ready. Sign in again on the card or switch this chat to another account."
            )),
        )?;
        return Ok(true);
    };
    match endpoint::select(
        state,
        repo,
        &registry,
        snapshot,
        project,
        &session,
        Some(&target),
        SwitchSource::Automatic,
    ) {
        Ok(()) => {
            log(
                state,
                "accountLoginExpiredSwitch",
                json!({ "projectId": pid, "sessionId": sid, "from": current, "to": target }),
            );
            endpoint::publish(state, repo, &session)?;
        }
        Err(error) => {
            let session = repo.get_session(pid, sid)?.unwrap_or(session);
            super::recovery::save(state, repo, &session, attention(&error.message))?;
        }
    }
    Ok(true)
}

/// Clears the mark of every account whose saved login claude-swap has read successfully since,
/// whether or not a session on it is running. Runs at the start of each recovery pass.
pub(crate) fn heal(state: &AppState, db: &rusqlite::Connection) -> Result<(), DomainStateError> {
    let registry = store::read(db)?;
    let healed: Vec<String> = registry
        .accounts
        .iter()
        .filter(|account| {
            millis(account.login_expired_at.as_deref())
                .zip(reading_at(&account.id))
                .is_some_and(|(marked, read)| read > marked)
        })
        .map(|account| account.id.clone())
        .collect();
    if healed.is_empty() {
        return Ok(());
    }
    let _gate = state.accounts.mutation_gate();
    let mut registry = store::read(db)?;
    for account in registry
        .accounts
        .iter_mut()
        .filter(|account| healed.contains(&account.id))
    {
        account.login_expired_at = None;
        account.login_confirmed_at = Some(Utc::now().to_rfc3339());
    }
    store::write(db, &registry)?;
    for id in &healed {
        super::epoch::bump(id);
    }
    state.accounts.invalidate();
    log(
        state,
        "accountLoginWorksAgain",
        json!({ "accountIds": healed }),
    );
    Ok(())
}

/// Whether a running chat is mid-turn or waiting on an approval/question, so a sign-in restart
/// from Settings > Accounts or another card must not put it to sleep mid-turn. Background-only
/// work left running after a turn ended (`backgroundOnlySince`) is not an active turn.
pub(crate) fn session_in_turn(session: &Value) -> bool {
    let now = Utc::now().to_rfc3339();
    (crate::presentation::presentation_activity(session, &now) == "working"
        && !crate::presentation::working_only_in_background(session, &now))
        || crate::session_approval::session_awaits_approval(session, &now)
        || crate::session_approval::session_awaits_answer(session)
}

/// Whether a running chat is mid-turn, waiting on an approval/question, or running background
/// work, so an automatic recovery pass (without a user click) must leave it alone until idle.
fn session_busy_for_recovery(state: &AppState, session: &Value) -> bool {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return false;
    };
    let now = Utc::now().to_rfc3339();
    session_in_turn(session)
        || crate::presentation::working_only_in_background(session, &now)
        || crate::session_details::session_has_running_background_work(state, pid, sid, session)
}

#[cfg(test)]
pub(crate) mod test_lifecycle {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};

    type Hook = Arc<dyn Fn(&str) -> bool + Send + Sync>;

    static HOOKS: LazyLock<Mutex<HashMap<(String, String), Hook>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    pub(crate) fn set(
        project_id: &str,
        session_id: &str,
        hook: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) {
        HOOKS.lock().unwrap().insert(
            (project_id.to_string(), session_id.to_string()),
            Arc::new(hook),
        );
    }

    pub(crate) fn clear(project_id: &str, session_id: &str) {
        HOOKS
            .lock()
            .unwrap()
            .remove(&(project_id.to_string(), session_id.to_string()));
    }

    pub(crate) fn invoke(project_id: &str, session_id: &str, path: &str) -> Option<bool> {
        let hook = HOOKS
            .lock()
            .ok()?
            .get(&(project_id.to_string(), session_id.to_string()))
            .cloned()?;
        Some(hook(path))
    }
}

/// Per-account (or per-own-login-session) guard so two recovery passes never restart the same
/// held chats at once, and all held chats of one saved account sleep before any wakes.
static RELEASING_HOLDS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

struct HoldReleaseGuard {
    key: String,
}

impl HoldReleaseGuard {
    fn claim(key: impl Into<String>) -> Option<Self> {
        let key = key.into();
        let inserted = RELEASING_HOLDS.lock().ok()?.insert(key.clone());
        inserted.then(|| Self { key })
    }
}

impl Drop for HoldReleaseGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = RELEASING_HOLDS.lock() {
            active.remove(&self.key);
        }
    }
}

/// Whether `session` holds a `loginExpired` pause that a working sign-in may lift: not another
/// trigger (usage limit, disabled account, one-year token cover), not stopped by the user, and not
/// mid-switch.
pub(crate) fn holds_login_expired(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    let recovery = &runtime["accountRecovery"];
    runtime["accountRecoverySuppressed"] != true
        && !disabled::switch_in_progress(session)
        && recovery["trigger"].as_str() == Some("loginExpired")
        && matches!(
            recovery["status"].as_str(),
            Some("needsAttention" | "waiting")
        )
}

/// Drops a `loginExpired` hold and suppresses the repainted error from the old login so queued
/// messages drain once the chat wakes or runs on the working login. The caller holds
/// `accounts.mutations`.
///
/// CDXC:AgentProviders 2026-12-29 WHY:
/// GitHub #3251: Reconnect only ran sleep and wake without clearing `accountRecovery`, and the
/// recovery pass returned early on `needsAttention`, so a chat whose login expired kept queuing
/// every later message even after a working sign-in or an update. Suppressing the old notice at
/// the same timestamp matches `night_cover::start_chat`; if the new login fails too, its newer
/// transcript error lifts the suppression and sets a fresh hold.
fn clear_hold_locked(
    state: &AppState,
    repo: &DomainRepository<'_>,
    row: &Value,
) -> Result<(), DomainStateError> {
    let (Some(pid), Some(sid)) = (row["projectId"].as_str(), row["sessionId"].as_str()) else {
        return Ok(());
    };
    let mut runtime = row["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let now = Utc::now();
    runtime.remove("accountSuppressedUsageNotice");
    runtime.insert(
        "accountSuppressedUsageNoticeAt".into(),
        json!(now.to_rfc3339()),
    );
    crate::session_chat_notice::suppress_account_usage_notice(pid, sid, now);
    super::api_errors::switch_recovery(&mut runtime, None, true);
    endpoint::update_session_members(
        repo,
        row,
        &runtime,
        &[
            "accountSuppressedUsageNotice",
            "accountSuppressedUsageNoticeAt",
            "accountRecovery",
        ],
    )?;
    crate::session_chat_options::forget_session_chat_options(state, pid, sid);
    endpoint::publish(state, repo, row)
}

/// Lifts a `loginExpired` hold on `(project_id, session_id)` right before a Reconnect or sign-in
/// restart wakes the agent. Returns `true` when a hold was cleared.
pub(crate) fn clear_hold(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    clear_hold_with_source(state, project_id, session_id, "reconnect")
}

fn clear_hold_with_source(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    source: &str,
) -> Result<bool, DomainStateError> {
    let _gate = state.accounts.mutation_gate();
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Some(row) = repo.get_session(project_id, session_id)? else {
        return Ok(false);
    };
    if !holds_login_expired(&row) {
        return Ok(false);
    }
    clear_hold_locked(state, &repo, &row)?;
    log(
        state,
        "accountLoginExpiredHoldCleared",
        json!({ "projectId": project_id, "sessionId": session_id, "source": source }),
    );
    Ok(true)
}

/// Whether `row`'s login is proven to work again since `hold_at`, and no sign-in for that account
/// is already running or restarting its sessions.
fn hold_proven_ready(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    row: &Value,
    provider: Provider,
    hold_at: i64,
) -> bool {
    if let Some(account) = crate::session_chat_account_sign_in::session_account_in(
        db,
        provider,
        row,
        &state.paths.home_dir,
    ) {
        if crate::session_chat_account_sign_in::sign_in_in_progress(
            state,
            &account.id,
            account.provider,
        ) {
            return false;
        }
        account.login_expired_at.is_none()
            && account.disabled.is_none()
            && !super::long_token::night_cover::moves_chats(&account.id)
            && proven_since(&account, hold_at)
    } else {
        // Never use the computer's own login to free a chat bound to a removed saved account.
        let has_account_id = row
            .pointer("/runtimeSettings/accountId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty());
        let signed_in = match provider {
            Provider::Claude => crate::session_chat_own_login::claude_signed_in_since(),
            Provider::Codex => crate::session_chat_own_login::codex_signed_in_since(),
            Provider::Grok => None,
        };
        !has_account_id
            && crate::session_chat_own_login::runs_default_provider_login_in(
                repo,
                &state.paths.home_dir,
                provider,
                row,
            )
            && signed_in.is_some_and(|since| since > hold_at)
    }
}

/// Whether the running chat already produced a real reply after `since` with no newer login
/// error, proving its live agent process already holds a working login.
fn replied_cleanly_since(session: &Value, provider: Provider, since: i64) -> bool {
    transcript_login(session, provider).is_some_and(|t| {
        t.replied_at.is_some_and(|replied| {
            replied > since && t.expired_at.is_none_or(|expired| replied > expired)
        })
    })
}

/// Restarts all running held chats of one saved account together: takes their switch locks in a
/// fixed order, skips if any is busy or locked, puts EVERY one to sleep before ANY wakes (so
/// claude-swap sees a quiescent shared session profile and seeds it from the new login), clears
/// their holds, wakes them all, and kicks the queue once.
async fn restart_account_holds(
    state: AppState,
    account_id: String,
    provider: Provider,
    _release_guard: HoldReleaseGuard,
) {
    let check_state = state.clone();
    let check_account_id = account_id.clone();
    let plan = tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&check_state.paths).ok()?;
        let repo = DomainRepository::new(&db, &check_state.metadata.server_id);
        let collect_running_held = |repo: &DomainRepository<'_>| -> Vec<Value> {
            repo.list_sessions(None)
                .unwrap_or_default()
                .into_iter()
                .filter(|row| {
                    row["lifecycleState"].as_str() == Some("running")
                        && holds_login_expired(row)
                        && row["projectId"]
                            .as_str()
                            .zip(row["sessionId"].as_str())
                            .is_some_and(|(p, s)| {
                                !super::long_token::night_cover::checks_chat(p, s)
                            })
                        && crate::session_chat_account_sign_in::session_account_in(
                            &db,
                            provider,
                            row,
                            &check_state.paths.home_dir,
                        )
                        .is_some_and(|a| a.id == check_account_id)
                })
                .collect()
        };
        let initial = collect_running_held(&repo);
        if initial.is_empty()
            || initial
                .iter()
                .any(|row| session_busy_for_recovery(&check_state, row))
        {
            return None;
        }
        let mut keys: Vec<(String, String)> = initial
            .iter()
            .filter_map(|row| {
                Some((
                    row["projectId"].as_str()?.to_string(),
                    row["sessionId"].as_str()?.to_string(),
                ))
            })
            .collect();
        keys.sort();
        keys.dedup();
        let mut guards = Vec::with_capacity(keys.len());
        for (pid, sid) in &keys {
            let lock = crate::acp::channel::session_switch_lock(pid, sid);
            let Ok(guard) = lock.try_lock_owned() else {
                return None;
            };
            guards.push(guard);
        }
        let _gate = check_state.accounts.mutation_gate();
        if crate::session_chat_account_sign_in::sign_in_in_progress(
            &check_state,
            &check_account_id,
            provider,
        ) {
            return None;
        }
        let fresh = collect_running_held(&repo);
        if fresh.is_empty()
            || fresh
                .iter()
                .any(|row| session_busy_for_recovery(&check_state, row))
            || fresh.iter().any(|row| {
                let Some(pair) = row["projectId"]
                    .as_str()
                    .zip(row["sessionId"].as_str())
                    .map(|(p, s)| (p.to_string(), s.to_string()))
                else {
                    return true;
                };
                !keys.contains(&pair)
            })
        {
            return None;
        }
        let mut to_restart = Vec::new();
        let mut cleared_directly = false;
        for row in fresh {
            let (Some(pid), Some(sid)) = (row["projectId"].as_str(), row["sessionId"].as_str())
            else {
                continue;
            };
            let Some(hold_at) = millis(
                row.pointer("/runtimeSettings/accountRecovery/updatedAt")
                    .and_then(Value::as_str),
            ) else {
                continue;
            };
            if !hold_proven_ready(&check_state, &db, &repo, &row, provider, hold_at) {
                return None;
            }
            if replied_cleanly_since(&row, provider, hold_at) {
                if clear_hold_locked(&check_state, &repo, &row).is_ok() {
                    cleared_directly = true;
                    log(
                        &check_state,
                        "accountLoginExpiredHoldCleared",
                        json!({ "projectId": pid, "sessionId": sid, "source": "recovery" }),
                    );
                }
            } else {
                to_restart.push((pid.to_string(), sid.to_string()));
            }
        }
        to_restart.sort();
        Some((to_restart, guards, cleared_directly))
    })
    .await
    .ok()
    .flatten();
    let Some((to_restart, _guards, cleared_directly)) = plan else {
        return;
    };
    if cleared_directly {
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
    if to_restart.is_empty() {
        return;
    }
    let mut slept = Vec::with_capacity(to_restart.len());
    let mut sleep_failed = false;
    for (pid, sid) in &to_restart {
        if crate::session_chat_account_sign_in::lifecycle(&state, pid, sid, "/api/sleepSession")
            .await
        {
            slept.push((pid.clone(), sid.clone()));
        } else {
            sleep_failed = true;
            log(
                &state,
                "accountLoginExpiredHoldSleepFailed",
                json!({ "accountId": account_id, "projectId": pid, "sessionId": sid }),
            );
        }
    }
    if sleep_failed {
        // At least one held chat on this account stayed running, so claude-swap cannot seed the
        // shared profile yet: wake any siblings we already slept with their holds intact.
        for (pid, sid) in &slept {
            if !crate::session_chat_account_sign_in::lifecycle(&state, pid, sid, "/api/wakeSession")
                .await
            {
                log(
                    &state,
                    "accountLoginExpiredHoldWakeFailed",
                    json!({
                        "accountId": account_id,
                        "projectId": pid,
                        "sessionId": sid,
                        "holdCleared": false,
                    }),
                );
            }
        }
        return;
    }
    let mut cleared = Vec::with_capacity(slept.len());
    for (pid, sid) in &slept {
        let owned = state.clone();
        let (p, s) = (pid.clone(), sid.clone());
        let ok =
            tokio::task::spawn_blocking(move || clear_hold_with_source(&owned, &p, &s, "recovery"))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(false);
        cleared.push((pid.clone(), sid.clone(), ok));
    }
    let mut any_woke = false;
    for (pid, sid, was_cleared) in &cleared {
        let woke =
            crate::session_chat_account_sign_in::lifecycle(&state, pid, sid, "/api/wakeSession")
                .await;
        if woke {
            any_woke |= *was_cleared;
        } else {
            log(
                &state,
                "accountLoginExpiredHoldWakeFailed",
                json!({
                    "accountId": account_id,
                    "projectId": pid,
                    "sessionId": sid,
                    "holdCleared": was_cleared,
                }),
            );
        }
    }
    if any_woke {
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
}

/// Restarts a single running own-login chat whose login works again before dropping its
/// `loginExpired` hold, so queued messages never land in an old process with a dead token.
async fn restart_own_login_hold(
    state: AppState,
    project_id: String,
    session_id: String,
    provider: Provider,
    _release_guard: HoldReleaseGuard,
) {
    let switch_lock = crate::acp::channel::session_switch_lock(&project_id, &session_id);
    let Ok(_switch_guard) = switch_lock.try_lock_owned() else {
        return;
    };
    let check_state = state.clone();
    let (pid, sid) = (project_id.clone(), session_id.clone());
    let plan = tokio::task::spawn_blocking(move || {
        let _gate = check_state.accounts.mutation_gate();
        let db = crate::storage::open_gxserver_database(&check_state.paths).ok()?;
        let repo = DomainRepository::new(&db, &check_state.metadata.server_id);
        let row = repo.get_session(&pid, &sid).ok()??;
        if row["lifecycleState"].as_str() != Some("running")
            || !holds_login_expired(&row)
            || session_busy_for_recovery(&check_state, &row)
            || super::long_token::night_cover::checks_chat(&pid, &sid)
        {
            return None;
        }
        let hold_at = millis(
            row.pointer("/runtimeSettings/accountRecovery/updatedAt")
                .and_then(Value::as_str),
        )?;
        if !hold_proven_ready(&check_state, &db, &repo, &row, provider, hold_at) {
            return None;
        }
        Some(replied_cleanly_since(&row, provider, hold_at))
    })
    .await
    .ok()
    .flatten();
    let Some(already_replied) = plan else {
        return;
    };
    if already_replied {
        let owned = state.clone();
        let (pid, sid) = (project_id.clone(), session_id.clone());
        let cleared = tokio::task::spawn_blocking(move || {
            clear_hold_with_source(&owned, &pid, &sid, "recovery")
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        if cleared {
            crate::session_chat_queue_runtime::kick_session_chat_queue();
        }
        return;
    }
    if !crate::session_chat_account_sign_in::lifecycle(
        &state,
        &project_id,
        &session_id,
        "/api/sleepSession",
    )
    .await
    {
        log(
            &state,
            "accountLoginExpiredHoldSleepFailed",
            json!({ "projectId": project_id, "sessionId": session_id }),
        );
        return;
    }
    let owned = state.clone();
    let (pid, sid) = (project_id.clone(), session_id.clone());
    let cleared =
        tokio::task::spawn_blocking(move || clear_hold_with_source(&owned, &pid, &sid, "recovery"))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
    let woke = crate::session_chat_account_sign_in::lifecycle(
        &state,
        &project_id,
        &session_id,
        "/api/wakeSession",
    )
    .await;
    if woke {
        if cleared {
            crate::session_chat_queue_runtime::kick_session_chat_queue();
        }
    } else {
        log(
            &state,
            "accountLoginExpiredHoldWakeFailed",
            json!({
                "projectId": project_id,
                "sessionId": session_id,
                "holdCleared": cleared,
            }),
        );
    }
}

/// Recovery-pass release for a chat stuck on a `loginExpired` hold (from before an update, or a
/// chat `sessions_to_restart` missed because its card was gone) whose login is proven to work
/// again since the hold was saved. Sleeping chats clear directly (once no sign-in is in flight);
/// running chats restart together per account (all sleep -> clear holds -> wake all -> one kick)
/// so claude-swap seeds the shared profile cleanly and waiting messages never hit a dead process.
/// Returns `true` when the hold was cleared or its restart was started.
pub(crate) fn release_hold_if_proven(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    old: &Value,
    provider: Provider,
) -> Result<bool, DomainStateError> {
    let (Some(pid), Some(sid)) = (old["projectId"].as_str(), old["sessionId"].as_str()) else {
        return Ok(false);
    };
    if !supports_login_expired(provider) || !holds_login_expired(old) {
        return Ok(false);
    }
    let account_id_to_restart = {
        let _gate = state.accounts.mutation_gate();
        let Some(row) = repo.get_session(pid, sid)? else {
            return Ok(false);
        };
        if !holds_login_expired(&row) || super::long_token::night_cover::checks_chat(pid, sid) {
            return Ok(false);
        }
        let Some(hold_at) = millis(
            row.pointer("/runtimeSettings/accountRecovery/updatedAt")
                .and_then(Value::as_str),
        ) else {
            return Ok(false);
        };
        let is_running = row["lifecycleState"].as_str() == Some("running");
        if is_running && session_busy_for_recovery(state, &row) {
            return Ok(false);
        }
        if !hold_proven_ready(state, db, repo, &row, provider, hold_at) {
            return Ok(false);
        }
        if !is_running {
            clear_hold_locked(state, repo, &row)?;
            log(
                state,
                "accountLoginExpiredHoldCleared",
                json!({ "projectId": pid, "sessionId": sid, "source": "recovery" }),
            );
            return Ok(true);
        }
        if replied_cleanly_since(&row, provider, hold_at) {
            clear_hold_locked(state, repo, &row)?;
            crate::session_chat_queue_runtime::kick_session_chat_queue();
            log(
                state,
                "accountLoginExpiredHoldCleared",
                json!({ "projectId": pid, "sessionId": sid, "source": "recovery" }),
            );
            return Ok(true);
        }
        crate::session_chat_account_sign_in::session_account_in(
            db,
            provider,
            &row,
            &state.paths.home_dir,
        )
        .map(|account| account.id)
    };
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return Ok(false);
    };
    match account_id_to_restart {
        Some(account_id) => {
            let Some(release_guard) = HoldReleaseGuard::claim(format!("account:{account_id}"))
            else {
                return Ok(true);
            };
            handle.spawn(restart_account_holds(
                state.clone(),
                account_id,
                provider,
                release_guard,
            ));
            Ok(true)
        }
        None => {
            let Some(release_guard) = HoldReleaseGuard::claim(format!("own:{pid}:{sid}")) else {
                return Ok(true);
            };
            handle.spawn(restart_own_login_hold(
                state.clone(),
                pid.to_string(),
                sid.to_string(),
                provider,
                release_guard,
            ));
            Ok(true)
        }
    }
}

/// The account in `provider`'s slot `selector` signed in again through Ghostex (setup.rs): it no
/// longer needs signing in, the errors its sessions showed before this never mark it again, and
/// the sessions its expired login stopped for good are started again.
pub(crate) fn signed_in(
    state: &AppState,
    db: &rusqlite::Connection,
    provider: Provider,
    selector: &str,
) -> Result<(), DomainStateError> {
    let _gate = state.accounts.mutation_gate();
    let mut registry = store::read(db)?;
    let mut cleared = false;
    let mut accounts = Vec::new();
    for account in registry
        .accounts
        .iter_mut()
        .filter(|a| a.provider == provider && a.selector == selector)
    {
        cleared |= account.login_expired_at.take().is_some();
        accounts.push(account.id.clone());
        let now = Utc::now().to_rfc3339();
        account.login_confirmed_at = Some(now.clone());
        account.signed_in_at = Some(now);
    }
    store::write(db, &registry)?;
    for id in &accounts {
        super::epoch::bump(id);
        super::long_token::night_cover::signed_in(state, db, id);
    }
    state.accounts.invalidate();
    restart_given_up(state, db, &accounts);
    if !accounts.is_empty() {
        state.accounts.recovery.wake_all();
    }
    if cleared {
        log(
            state,
            "accountLoginSignedIn",
            json!({ "provider": provider, "selector": selector }),
        );
    }
    Ok(())
}

fn log(state: &AppState, event: &str, details: Value) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Info,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expired(at: &str) -> String {
        json!({
            "type": "assistant", "timestamp": at, "isApiErrorMessage": true,
            "error": "authentication_failed",
            "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "Login expired · Please run /login"}]}
        })
        .to_string()
    }

    fn reply(at: &str) -> String {
        json!({
            "type": "assistant", "timestamp": at,
            "message": {"model": "claude-opus-5-5", "content": [{"type": "text", "text": "Done."}]}
        })
        .to_string()
    }

    fn ms(at: &str) -> i64 {
        millis(Some(at)).unwrap()
    }

    #[test]
    fn reads_the_login_error_claude_wrote_on_2026_10_26() {
        // The record G4zxg's own transcript holds, trimmed to the fields the check reads.
        let record: Value = serde_json::from_str(r#"{"isSidechain":false,"type":"assistant","timestamp":"2026-10-26T12:24:56.460Z","message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"Login expired · Please run /login"}]},"error":"authentication_failed","isApiErrorMessage":true}"#).unwrap();
        assert!(transcript_record_login_expired(&record));
        let other_error = json!({"isApiErrorMessage": true, "error": "rate_limit", "message": {"content": [{"type": "text", "text": "API Error: 529"}]}});
        assert!(!transcript_record_login_expired(&other_error));
        let typed = json!({"type": "user", "message": {"content": "Please run /login"}});
        assert!(!transcript_record_login_expired(&typed));
    }

    #[test]
    fn a_login_error_after_the_last_reply_marks_the_account() {
        let text = [
            reply("2026-10-26T12:20:00Z"),
            expired("2026-10-26T12:24:56Z"),
        ]
        .join("\n");
        let transcript = read_transcript(&text);
        assert_eq!(
            decide(&transcript, i64::MIN, None, None, true),
            Some(Change::Mark(ms("2026-10-26T12:24:56Z")))
        );
        // Without the card the screen no longer shows the error (the agent was restarted or the
        // user moved on), so the transcript alone marks nothing.
        assert_eq!(decide(&transcript, i64::MIN, None, None, false), None);
    }

    #[test]
    fn a_reply_after_the_error_or_an_error_from_before_marks_nothing() {
        let answered = [
            expired("2026-10-26T12:24:56Z"),
            reply("2026-10-26T12:30:00Z"),
        ]
        .join("\n");
        assert_eq!(
            decide(&read_transcript(&answered), i64::MIN, None, None, true),
            None
        );
        let text = expired("2026-10-26T12:24:56Z");
        let transcript = read_transcript(&text);
        // The session moved to this account after the error: the error was another login's.
        assert_eq!(
            decide(&transcript, ms("2026-10-26T12:27:00Z"), None, None, true),
            None
        );
        // The account signed in again after the error; the repainted error is old news.
        assert_eq!(
            decide(
                &transcript,
                i64::MIN,
                None,
                Some(ms("2026-10-26T12:27:06Z")),
                true
            ),
            None
        );
    }

    #[test]
    fn a_good_reading_of_the_saved_login_after_the_error_outranks_it() {
        // 2026-10-26: account 4's sessions failed at 12:24:40, and claude-swap read the saved
        // login's usage at 12:27:06 after it signed in again outside Ghostex.
        let marked = "2026-10-26T12:24:40.500+00:00";
        assert!(read_after("ok", true, Some("2026-10-26T12:27:06Z"), marked));
        assert!(!read_after(
            "ok",
            true,
            Some("2026-10-26T12:20:00Z"),
            marked
        ));
        assert!(!read_after(
            "ok",
            false,
            Some("2026-10-26T12:27:06Z"),
            marked
        ));
        assert!(!read_after(
            "token_expired",
            true,
            Some("2026-10-26T12:27:06Z"),
            marked
        ));
        assert!(!read_after("ok", true, None, marked));
        let text = expired("2026-10-26T12:24:40.500Z");
        let transcript = read_transcript(&text);
        let read = Some(ms("2026-10-26T12:27:06Z"));
        assert_eq!(decide(&transcript, i64::MIN, None, read, true), None);
        assert_eq!(
            decide(&transcript, i64::MIN, Some(ms(marked)), read, true),
            Some(Change::Clear)
        );
    }

    #[test]
    fn only_a_sign_in_or_a_reading_after_the_error_proves_the_saved_login() {
        let error = ms("2026-10-26T12:24:38Z");
        // Nothing since the error: Reconnect opens the browser sign-in.
        assert!(!proven(None, None, error));
        assert!(!proven(
            Some(ms("2026-10-26T12:00:00Z")),
            Some(ms("2026-10-26T12:20:00Z")),
            error
        ));
        // A sign-in (or the account seen working) after the error: Reconnect only restarts.
        assert!(proven(Some(ms("2026-10-26T12:27:06Z")), None, error));
        // A good usage reading of the saved login after the error does too.
        assert!(proven(None, Some(ms("2026-10-26T12:27:06Z")), error));
    }

    #[test]
    fn a_reply_after_the_mark_clears_it() {
        let marked = Some(ms("2026-10-26T12:24:56Z"));
        let still_failing = expired("2026-10-26T12:24:56Z");
        assert_eq!(
            decide(
                &read_transcript(&still_failing),
                i64::MIN,
                marked,
                None,
                true
            ),
            None
        );
        let working = [
            expired("2026-10-26T12:24:56Z"),
            reply("2026-10-26T12:40:00Z"),
        ]
        .join("\n");
        assert_eq!(
            decide(&read_transcript(&working), i64::MIN, marked, None, false),
            Some(Change::Clear)
        );
    }

    #[test]
    fn hold_release_guard_refuses_duplicate_claim_without_deadlock_and_releases_on_drop() {
        let key = format!("test-guard-{}", uuid::Uuid::new_v4());
        let first = HoldReleaseGuard::claim(key.clone()).expect("first claim succeeds");
        assert!(
            HoldReleaseGuard::claim(key.clone()).is_none(),
            "second claim while held must return None without deadlocking"
        );
        drop(first);
        let second =
            HoldReleaseGuard::claim(key).expect("claim succeeds again after first guard drops");
        drop(second);
    }
}
