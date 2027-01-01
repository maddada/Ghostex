//! Banked usage resets about to expire: Ghostex's question about them (reset_asks/) or, without a Ghostex AI chat to ask in, a red row in the bell (the desktop also shows it as a system notification) when a reset of a saved account expires within 3 days and again within 24 hours; what the user's answer to the question allows; and, when the provider's auto-redeem setting is on, an automatic redeem before the reset is lost.
use super::{
    endpoint::account_id,
    model::{DiscoveredAccount, Provider, ResetCredit, SavedAccount, UsageWindow},
    reset_asks::{self, reset_key, PeerAsk},
    reset_claim, store,
};
use crate::{
    domain::DomainStateError,
    logging::{GxserverLogInput, LogLevel},
    notification_feed::{
        blocks::BLOCKS_MARK,
        broadcast_notification_feed_changed,
        store::{
            account_notification_session_id, insert_notification_feed_row, mark_notification_read,
            NewNotificationFeedRow, ACCOUNT_NOTIFICATION_PROJECT_ID,
            NOTIFICATION_FEED_KIND_RESET_EXPIRING, NOTIFICATION_FEED_KIND_RESET_REDEEMED,
        },
    },
    server::AppState,
};
use chrono::{DateTime, Duration as Span, Utc};
use ghostex_gx_protocol::limit_resets::ResetFit;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_secs(5 * 60);
const FIRST_TICK: Duration = Duration::from_secs(60);
const WARNINGS_KEY: &str = "agents.accounts.resetWarnings.v1";
const CLAUDE_SETTING: &str = "claudeAutoRedeemExpiringResets";
const CODEX_SETTING: &str = "codexAutoRedeemExpiringResets";
const CLAUDE_AT_LIMIT_SETTING: &str = "claudeAutoRedeemResetsAtLimit";
const CODEX_AT_LIMIT_SETTING: &str = "codexAutoRedeemResetsAtLimit";
/// How long before a banked reset expires Auto-redeem uses it. The Settings and Help copy name this number.
pub(crate) const LAST_CALL_MINUTES: i64 = 5;
/// A claim that failed (network, sign-in, Anthropic's cooldown) is tried again after this, so several tries fit in the last 5 minutes.
const RETRY_FAILED_AFTER: Duration = Duration::from_secs(45);
/// A claim that answered (used, nothing to reset, no longer offered) is not repeated for this long.
const RETRY_ANSWERED_AFTER: Duration = Duration::from_secs(30 * 60);
/// At a limit, Anthropic's status said no or could not be read. It is asked less often than the watcher looks.
const RETRY_REFUSED_AFTER: Duration = Duration::from_secs(12 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Threshold {
    ThreeDays,
    OneDay,
}

impl Threshold {
    fn id(self) -> &'static str {
        match self {
            Self::ThreeDays => "3d",
            Self::OneDay => "24h",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RedeemReason {
    AtLimit,
    LastCall,
}

impl RedeemReason {
    fn id(self) -> &'static str {
        match self {
            Self::AtLimit => "atLimit",
            Self::LastCall => "lastCall",
        }
    }
}

/// What the watcher makes of one account's soonest-expiring reset.
#[derive(Debug, PartialEq)]
pub(crate) struct Decision {
    pub credit_id: String,
    pub expires_at: DateTime<Utc>,
    /// Resets sharing this id and expiry (a Claude grant with several left).
    pub count: usize,
    pub requires_limit: bool,
    pub warning: Option<Threshold>,
    pub redeem: Option<RedeemReason>,
    /// Why a reset in its last 24 hours is not redeemed now.
    pub wait: Option<&'static str>,
}

/// CDXC:AgentProviders 2026-10-06 DECISION:
/// User: "implement a setting for Claude and Codex to auto redeem banked resets if they're going to expire anyways" (2026-10-05); on the switch's text: "add 'automatically' and we need to say how many minute it's used before expiry. also no need to use it automatically in case expired with 24 hours remaining except if user enables that toggle"; then: "no no shouldn't be 60 minutes before that's big waste. Let's do 5 minutes instead." This supersedes the 2026-10-05 rule (any usage limit in the last 24 hours by default) and the 60-minute last call.
/// Looking only at the soonest-expiring reset that can be claimed (Anthropic serves Claude grants in order; paused grants cannot be claimed):
/// 1. Auto-redeem expiring resets: in the reset's last 5 minutes (`LAST_CALL_MINUTES`, the number the Settings and Help copy name), use it. It is lost minutes later anyway, so this needs no fresh usage reading and spends nothing worth keeping; only a Claude grant that works only at a limit is skipped while a fresh reading shows no limit, since Anthropic would refuse it.
/// 2. Only with its own switch (`at_limit`, off by default): at a usage limit in the reset's last 24 hours, use it at once, since at a limit a reset gives back the whole window. It waits while the limit resets on its own within 30 minutes (that costs a short wait, not the reset). This one needs a usage reading under 10 minutes old without an error.
pub(crate) fn decide(
    account: &DiscoveredAccount,
    now: DateTime<Utc>,
    at_limit: bool,
) -> Option<Decision> {
    let credits = account.reset_credit_details.as_ref()?;
    let (first, expires_at) = credits.iter().filter(|c| !c.paused).find_map(|credit| {
        let expires = credit
            .expires_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())?
            .with_timezone(&Utc);
        (expires > now).then_some((credit, expires))
    })?;
    let count = credits
        .iter()
        .filter(|c| c.id == first.id && c.expires_at == first.expires_at)
        .count();
    let remaining = expires_at - now;
    let warning = if remaining <= Span::hours(24) {
        Some(Threshold::OneDay)
    } else if remaining <= Span::days(3) {
        Some(Threshold::ThreeDays)
    } else {
        None
    };
    let fresh = is_fresh(account, now);
    let limited = used_up(account);
    // One that leaves a used-up limit in place gives no room, and Anthropic's status refuses it.
    // Codex names no limits and nobody is asked again, so there the shared rule decides: one
    // model's used-up week doesn't spend a reset for the whole account.
    let clears = match first.clears {
        Some(_) => super::autopilot_reset::frees(first, &limited),
        None => {
            account.provider == Provider::Codex
                && super::autopilot_reset::fit(account, first) == ResetFit::Helps
        }
    };
    let mut redeem = None;
    let mut wait = None;
    if at_limit && fresh && remaining <= Span::hours(24) && !limited.is_empty() && clears {
        // The moment the account could work again without the reset: the last of its full windows to reset.
        let natural = lifts_at(&limited);
        if natural.is_some_and(|t| t <= now + Span::minutes(30) && t < expires_at) {
            wait = Some("The limit resets on its own within 30 minutes.");
        } else {
            redeem = Some(RedeemReason::AtLimit);
        }
    } else if remaining <= Span::minutes(LAST_CALL_MINUTES) {
        if first.requires_limit && fresh && limited.is_empty() {
            wait = Some("This reset only works at a usage limit.");
        } else {
            redeem = Some(RedeemReason::LastCall);
        }
    } else if at_limit && fresh && remaining <= Span::hours(24) && !limited.is_empty() {
        wait = Some("This reset doesn't clear the limit that ran out.");
    }
    Some(Decision {
        credit_id: first.id.clone(),
        expires_at,
        count,
        requires_limit: first.requires_limit,
        warning,
        redeem,
        wait,
    })
}

/// The soonest-expiring reset to warn about in the bell: not one for a single model that still has
/// room (gx-protocol `limit_resets.rs`).
fn to_warn_about(account: &DiscoveredAccount, now: DateTime<Utc>) -> Option<Decision> {
    let mut worth = account.clone();
    worth
        .reset_credit_details
        .as_mut()?
        .retain(|credit| super::autopilot_reset::worth_suggesting(account, credit));
    decide(&worth, now, false)
}

/// The account's usage was read in the last 10 minutes, without an error.
fn is_fresh(account: &DiscoveredAccount, now: DateTime<Utc>) -> bool {
    account.status == "ready"
        && account.usage_error.is_none()
        && !account.usage.is_empty()
        && account
            .usage_updated_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .is_some_and(|t| now - t.with_timezone(&Utc) < Span::minutes(10))
}

fn used_up(account: &DiscoveredAccount) -> Vec<&UsageWindow> {
    account
        .usage
        .iter()
        .filter(|w| w.id != "spend" && w.used_percent >= 100.)
        .collect()
}

/// When the last of these limits resets on its own; `None` when one of them does not say.
fn lifts_at(limited: &[&UsageWindow]) -> Option<DateTime<Utc>> {
    limited
        .iter()
        .map(|w| {
            w.resets_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.with_timezone(&Utc))
        })
        .collect::<Option<Vec<_>>>()
        .and_then(|times| times.into_iter().max())
}

/// Whether a reset the user agreed to use (reset_asks/) is used now, or why it waits.
///
/// CDXC:AgentProviders 2026-12-24 DECISION:
/// User (Q2503 "limit or last minutes", recommended): "When the limit runs out, or 5 minutes before it expires. Whichever comes first." The answer is the permission, so this needs neither Auto-redeem switch and holds for the whole 3 days, not only the last 24 hours.
/// The limit is the week's (the account's, or the model's a reset is for): a used-up 5-hour limit comes back by itself within hours, and a reset spent on it gives up what the week had left. Only when it would come back after the reset is gone does it count. One model's used-up week does not spend a reset for the whole account either. A reset is never spent on a limit it does not clear.
fn agreed_use(
    account: &DiscoveredAccount,
    credit: &ResetCredit,
    expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<RedeemReason, &'static str> {
    let fresh = is_fresh(account, now);
    let limited = used_up(account);
    let last_call = expires_at - Span::minutes(LAST_CALL_MINUTES);
    if now >= last_call {
        return if credit.requires_limit && fresh && limited.is_empty() {
            Err("This reset only works at a usage limit.")
        } else {
            Ok(RedeemReason::LastCall)
        };
    }
    let own: Vec<_> = limited
        .iter()
        .filter(|w| match (&credit.scope, &w.model) {
            (Some(scope), Some(model)) => model.eq_ignore_ascii_case(scope),
            (scope, model) => scope.is_none() && model.is_none(),
        })
        .copied()
        .collect();
    if !fresh || own.is_empty() {
        return Err("Its limit has not run out.");
    }
    let clears = match credit.clears {
        Some(_) => super::autopilot_reset::frees(credit, &limited),
        // Codex names no limits: its reset clears them all.
        None => account.provider == Provider::Codex,
    };
    if !clears {
        return Err("This reset doesn't clear the limit that ran out.");
    }
    let lifts = lifts_at(&own);
    if lifts.is_some_and(|at| at <= now + Span::minutes(30) && at < expires_at) {
        return Err("The limit resets on its own within 30 minutes.");
    }
    if own.iter().all(|w| w.is_short()) && lifts.is_none_or(|at| at < last_call) {
        return Err("The 5-hour limit comes back before this reset expires.");
    }
    Ok(RedeemReason::AtLimit)
}

/// One warning already shown, kept so a restart never shows it twice and so it can be marked read once its reset is gone.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShownWarning {
    account_id: String,
    credit_id: String,
    expires_at: String,
    threshold: String,
    #[serde(default)]
    notification_id: Option<String>,
}

fn read_shown(db: &Connection) -> Vec<ShownWarning> {
    db.query_row(
        "SELECT value FROM metadata WHERE key=?1",
        [WARNINGS_KEY],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str(&raw).ok())
    .unwrap_or_default()
}

fn write_shown(db: &Connection, shown: &[ShownWarning]) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![
            WARNINGS_KEY,
            serde_json::to_string(shown).map_err(store::error)?,
            Utc::now().to_rfc3339()
        ],
    )
    .map_err(store::error)?;
    Ok(())
}

/// The last automatic try of each reset.
struct Attempt {
    account_id: String,
    at: Instant,
    /// How long after `at` it may be tried again.
    again_after: Duration,
    /// When a claim was sent; `None` when the check before it said no.
    claimed_at: Option<DateTime<Utc>>,
    /// Its failure is in the bell already.
    failure_shown: bool,
}

static ATTEMPTS: Mutex<Option<HashMap<String, Attempt>>> = Mutex::new(None);

/// A test reset for the dry-run endpoint: replaces the account's resets with one expiring after `expiresInMinutes`, and optionally its usage, so warnings and the redeem decision can be checked without touching a real reset.
struct Simulation {
    account_id: String,
    expires_in_minutes: i64,
    used_percent: Option<f64>,
    requires_limit: bool,
}

fn simulate(account: &mut DiscoveredAccount, simulation: &Simulation, now: DateTime<Utc>) {
    account.reset_credit_details = Some(vec![ResetCredit {
        id: "simulated".into(),
        expires_at: Some((now + Span::minutes(simulation.expires_in_minutes)).to_rfc3339()),
        note: None,
        paused: false,
        requires_limit: simulation.requires_limit,
        // As a Claude reset for all usage says it.
        clears: (account.provider == Provider::Claude).then(|| {
            ["five_hour", "seven_day", "seven_day_overage_included"]
                .map(String::from)
                .to_vec()
        }),
        scope: None,
    }]);
    account.reset_credits = Some(1);
    if let Some(used) = simulation.used_percent {
        for window in &mut account.usage {
            window.used_percent = used;
        }
        account.usage_updated_at = Some(now.to_rfc3339());
        account.usage_error = None;
        account.usage_stale = false;
    }
}

/// Wakes the watcher for a look right now: the user agreed to use a reset, maybe at a limit.
static LOOK_NOW: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(super) fn look_now() {
    LOOK_NOW.notify_one();
}

/// Whether a reset expires soon enough to be asked about, which is when the other computers'
/// questions matter.
fn any_expiring(state: &AppState) -> bool {
    let soon = Utc::now() + Span::days(4);
    state
        .accounts
        .refresh(&state.paths.home_dir, false)
        .accounts
        .iter()
        .filter_map(|account| account.reset_credit_details.as_ref())
        .flatten()
        .filter_map(|credit| credit.expires_at.as_deref())
        .filter_map(|at| DateTime::parse_from_rfc3339(at).ok())
        .any(|at| at.with_timezone(&Utc) <= soon)
}

pub(crate) fn start(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut delay = FIRST_TICK;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(delay) => {}
                _ = LOOK_NOW.notified() => {}
            }
            delay = TICK;
            let look_state = state.clone();
            let peers = match tokio::task::spawn_blocking(move || any_expiring(&look_state)).await {
                Ok(true) => reset_asks::read_peers(&state).await,
                _ => Vec::new(),
            };
            let pass_state = state.clone();
            match tokio::task::spawn_blocking(move || pass(&pass_state, None, &peers, false, false))
                .await
            {
                // A 5-minute check cannot hit a 5-minute window: the next look lands right after the soonest reset reaches its last 5 minutes, and again when a failed claim may be retried.
                Ok(Ok(report)) => {
                    if let Some(seconds) = report["nextWakeInSeconds"].as_i64() {
                        delay = delay.min(Duration::from_secs(seconds.max(1) as u64));
                    }
                }
                Ok(Err(error)) => log(
                    &state,
                    LogLevel::Warn,
                    "accountResetWatchFailed",
                    Some(error.message),
                    json!({}),
                ),
                Err(join) => log(
                    &state,
                    LogLevel::Error,
                    "accountResetWatchPanicked",
                    Some(join.to_string()),
                    json!({}),
                ),
            }
        }
    });
}

/// `/api/agentAccounts` `resetWatch`: what the watcher would do for every saved account right now. It never redeems. `simulate` (`accountId`, `expiresInMinutes`, optional `usedPercent` and `requiresLimit`) swaps in a test reset; with `notify: true` its warning goes to the bell, marked as a test, so the red row and the system notification can be checked.
pub(crate) fn endpoint(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let simulation = match params.get("simulate") {
        None | Some(Value::Null) => None,
        Some(value) => Some(Simulation {
            account_id: value["accountId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainStateError::bad_request("simulate.accountId is required."))?
                .to_string(),
            expires_in_minutes: value["expiresInMinutes"]
                .as_i64()
                .filter(|m| (1..=60 * 24 * 30).contains(m))
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "simulate.expiresInMinutes must be between 1 and 43200.",
                    )
                })?,
            used_percent: value["usedPercent"].as_f64().map(|p| p.clamp(0., 100.)),
            requires_limit: value["requiresLimit"].as_bool() == Some(true),
        }),
    };
    let notify = params.get("notify").and_then(Value::as_bool) == Some(true);
    if notify && simulation.is_none() {
        return Err(DomainStateError::bad_request(
            "notify needs simulate: real warnings come from the watcher itself.",
        ));
    }
    pass(state, simulation.as_ref(), &[], true, notify)
}

/// One look at every saved account. `dry_run` never redeems and records nothing; `notify_simulation` lets a dry run still post the simulated account's warning.
fn pass(
    state: &AppState,
    simulation: Option<&Simulation>,
    peers: &[PeerAsk],
    dry_run: bool,
    notify_simulation: bool,
) -> Result<Value, DomainStateError> {
    let registry = {
        let _gate = state.accounts.mutation_gate();
        let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
        store::read(&db)?
    };
    if registry.accounts.is_empty() {
        return Ok(json!({ "accounts": [] }));
    }
    let settings = crate::session_lifecycle::read_sidebar_settings(&state.paths);
    let enabled = |key: &str| {
        settings
            .as_ref()
            .and_then(|s| s.get(key))
            .and_then(Value::as_bool)
            == Some(true)
    };
    let auto = |provider: Provider| match provider {
        Provider::Claude => enabled(CLAUDE_SETTING),
        Provider::Codex => enabled(CODEX_SETTING),
        // Grok gives no resets to use.
        Provider::Grok => false,
    };
    let at_limit = |provider: Provider| match provider {
        Provider::Claude => enabled(CLAUDE_AT_LIMIT_SETTING),
        Provider::Codex => enabled(CODEX_AT_LIMIT_SETTING),
        Provider::Grok => false,
    };
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    let now = Utc::now();
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    // Ghostex's question about these resets comes first: a reset it asked about gets no red row.
    let asked = reset_asks::run(state, &db, &registry, &snapshot, now, auto, peers, !dry_run)?;
    let mut used: Vec<SavedAccount> = Vec::new();
    let mut shown = read_shown(&db);
    let shown_before = shown.len();
    shown.retain(|w| {
        DateTime::parse_from_rfc3339(&w.expires_at)
            .is_ok_and(|t| t.with_timezone(&Utc) > now - Span::days(1))
    });
    let mut changed_shown = shown.len() != shown_before;
    let mut feed_changed = false;
    let mut report = Vec::new();
    let mut autopilot_report: Vec<Value> = Vec::new();
    let mut next_wake: Option<Span> = None;
    let mut wake_in = |span: Span| {
        next_wake = Some(next_wake.map_or(span, |n: Span| n.min(span)));
    };
    for saved in &registry.accounts {
        let Some(found) = snapshot
            .accounts
            .iter()
            .find(|a| a.provider == saved.provider && account_id(a) == saved.id)
        else {
            continue;
        };
        let simulated = simulation.filter(|s| s.account_id == saved.id);
        let mut account = found.clone();
        if let Some(simulation) = simulated {
            simulate(&mut account, simulation, now);
        } else {
            reset_asks::without_refused(&db, saved, &mut account);
        }
        // Autopilot's "Use a limit reset when an account hits its limit" (autopilot_reset.rs). It
        // runs before the decisions below and, when it used a reset, skips them for this pass:
        // this account's reading is from before the claim. When it can't use one, the rest runs
        // as usual, so an expiring reset still gets its last-minutes redeem.
        if simulated.is_none() {
            match super::autopilot_reset::check(
                state, &registry, &snapshot, saved, &account, dry_run,
            ) {
                super::autopilot_reset::Check::Off => {}
                super::autopilot_reset::Check::Used => {
                    feed_changed = true;
                    autopilot_report.push(json!({ "accountId": saved.id, "result": "used" }));
                    continue;
                }
                super::autopilot_reset::Check::NotNow { reason, posted } => {
                    feed_changed |= posted;
                    autopilot_report.push(json!({ "accountId": saved.id, "result": reason }));
                }
            }
        }
        let auto_redeem = auto(saved.provider);
        let auto_at_limit = at_limit(saved.provider);
        // A warning whose reset is gone (used, or no longer offered) stops asking for attention.
        if simulated.is_none() && !dry_run {
            if let Some(credits) = &account.reset_credit_details {
                let mut gone = Vec::new();
                shown.retain(|w| {
                    let keep = w.account_id != saved.id
                        || credits.iter().any(|c| {
                            c.id == w.credit_id
                                && c.expires_at
                                    .as_deref()
                                    .is_some_and(|e| same_time(e, &w.expires_at))
                        });
                    if !keep {
                        gone.extend(w.notification_id.clone());
                    }
                    keep
                });
                if !gone.is_empty() {
                    changed_shown = true;
                    for id in gone {
                        feed_changed |= mark_notification_read(&db, &id)? > 0;
                    }
                }
            }
        }
        // The question took over a reset the bell warned about before.
        if !dry_run && simulated.is_none() {
            for warning in shown.iter_mut().filter(|w| w.account_id == saved.id) {
                let is_asked = DateTime::parse_from_rfc3339(&warning.expires_at).is_ok_and(|at| {
                    asked.asked.contains(&reset_key(
                        saved,
                        &warning.credit_id,
                        at.with_timezone(&Utc),
                    ))
                });
                if let Some(id) = warning.notification_id.take_if(|_| is_asked) {
                    changed_shown = true;
                    feed_changed |= mark_notification_read(&db, &id)? > 0;
                }
            }
        }
        // What the user said yes to, before and apart from Auto-redeem.
        let mut agreed_report = Vec::new();
        if simulated.is_none() {
            for agreed in agreed_resets(saved, &account, &asked, now) {
                let until = agreed.expires_at - Span::minutes(LAST_CALL_MINUTES) - now;
                if until > Span::zero() {
                    wake_in(until + Span::seconds(2));
                }
                let mut result = Value::Null;
                if let (Ok(reason), false) = (agreed.due, dry_run) {
                    if !reset_asks::still_agreed(&db, &agreed.key) {
                        continue;
                    }
                    let decision = agreed.decision(reason);
                    match auto_redeem_now(state, saved, &account, &decision, reason) {
                        Claim::Ran {
                            kind,
                            message,
                            show,
                        } => {
                            result = json!({ "outcome": kind, "message": message });
                            if kind == "success" {
                                used.push(saved.clone());
                                reset_asks::note_used(&db, &agreed.key);
                            } else if show {
                                feed_changed |=
                                    notify_redeem(&db, saved, &decision, reason, kind, &message)?;
                            }
                            // Another try, or the account's next reset.
                            wake_in(Span::seconds(RETRY_FAILED_AFTER.as_secs() as i64 + 1));
                        }
                        Claim::Wait(retry_in) => {
                            if let Some(retry_in) = retry_in {
                                wake_in(Span::seconds(retry_in.as_secs() as i64 + 1));
                            }
                        }
                    }
                }
                agreed_report.push(json!({
                    "creditId": agreed.credit_id,
                    "expiresAt": agreed.expires_at.to_rfc3339(),
                    "use": agreed.due.ok().map(RedeemReason::id),
                    "wait": agreed.due.err(),
                    "result": result,
                }));
                // The account's reading is from before the claim: anything else waits for the next look.
                if !result.is_null() {
                    break;
                }
            }
        }
        let Some(decision) = decide(&account, now, auto_at_limit) else {
            continue;
        };
        let key = reset_key(saved, &decision.credit_id, decision.expires_at);
        let agreed = simulated.is_none() && asked.agreed.contains_key(&key);
        let until_last_call = decision.expires_at - Span::minutes(LAST_CALL_MINUTES) - now;
        if auto_redeem && simulated.is_none() && until_last_call > Span::zero() {
            wake_in(until_last_call + Span::seconds(2));
        }
        let expires = decision.expires_at.to_rfc3339();
        let mut warned = None;
        let warning = to_warn_about(&account, now);
        if let Some((warning, threshold)) = warning.as_ref().and_then(|w| Some((w, w.warning?))) {
            let key = reset_key(saved, &warning.credit_id, warning.expires_at);
            let expires = warning.expires_at.to_rfc3339();
            let already = |t: Threshold, shown: &[ShownWarning]| {
                shown.iter().any(|w| {
                    w.account_id == saved.id
                        && w.credit_id == warning.credit_id
                        && same_time(&w.expires_at, &expires)
                        && w.threshold == t.id()
                })
            };
            let post = if simulated.is_some() {
                notify_simulation
            } else {
                !dry_run && !already(threshold, &shown) && !asked.asked.contains(&key)
            };
            if post {
                let id = post_warning(
                    &db,
                    saved,
                    warning,
                    auto_redeem.then_some(auto_at_limit),
                    simulated.is_some(),
                    now,
                )?;
                feed_changed = true;
                warned = Some(threshold.id());
                if simulated.is_none() {
                    // The 24-hour warning also stands for the 3-day one, so a reset first seen inside 24 hours warns once.
                    for t in [Threshold::ThreeDays, Threshold::OneDay] {
                        if !already(t, &shown) && (t == threshold || threshold == Threshold::OneDay)
                        {
                            shown.push(ShownWarning {
                                account_id: saved.id.clone(),
                                credit_id: warning.credit_id.clone(),
                                expires_at: expires.clone(),
                                threshold: t.id().into(),
                                notification_id: Some(id.clone()),
                            });
                        }
                    }
                    changed_shown = true;
                }
            }
        }
        let mut action = match (decision.redeem, auto_redeem) {
            _ if agreed => "agreed",
            (Some(_), true) => "wouldRedeem",
            (Some(_), false) => "autoRedeemOff",
            (None, _) => "none",
        };
        let mut outcome = Value::Null;
        if let (Some(reason), true, false, None) =
            (decision.redeem, auto_redeem && !agreed, dry_run, simulated)
        {
            match auto_redeem_now(state, saved, &account, &decision, reason) {
                Claim::Ran {
                    kind,
                    message,
                    show,
                } => {
                    action = if kind == "success" {
                        "redeemed"
                    } else {
                        "attempted"
                    };
                    outcome = json!({ "outcome": kind, "message": message });
                    if kind == "success" && asked.asked_here.contains(&key) {
                        used.push(saved.clone());
                        reset_asks::note_used(&db, &key);
                    } else if show {
                        feed_changed |=
                            notify_redeem(&db, saved, &decision, reason, kind, &message)?;
                    }
                    if kind == "failed" {
                        wake_in(Span::seconds(RETRY_FAILED_AFTER.as_secs() as i64));
                    }
                }
                Claim::Wait(retry_in) => {
                    action = "retryLater";
                    if let Some(retry_in) = retry_in {
                        wake_in(Span::seconds(retry_in.as_secs() as i64 + 1));
                    }
                }
            }
        }
        report.push(json!({
            "accountId": saved.id,
            "provider": saved.provider,
            "name": saved.name,
            "simulated": simulated.is_some(),
            "creditId": decision.credit_id,
            "count": decision.count,
            "expiresAt": expires,
            "minutesLeft": (decision.expires_at - now).num_minutes(),
            "warning": warning.and_then(|w| w.warning).map(Threshold::id),
            "warningPosted": warned,
            "redeem": decision.redeem.map(RedeemReason::id),
            "wait": decision.wait,
            "autoRedeem": auto_redeem,
            "autoRedeemAtLimit": auto_at_limit,
            "asked": asked.asked.contains(&key),
            "agreed": agreed_report,
            "action": action,
            "result": outcome,
        }));
    }
    for provider in [Provider::Claude, Provider::Codex] {
        let used: Vec<SavedAccount> = used
            .iter()
            .filter(|account| account.provider == provider)
            .cloned()
            .collect();
        if !used.is_empty() {
            reset_asks::post_used(state, &db, provider, &used);
        }
    }
    if changed_shown && !dry_run {
        write_shown(&db, &shown)?;
    }
    if !dry_run {
        feed_changed |= super::sign_in_ends::check(state, &db, &registry, &snapshot, now)?;
    }
    if feed_changed {
        broadcast_notification_feed_changed(state);
    }
    Ok(json!({
        "accounts": report,
        "autopilotLimitResets": autopilot_report,
        "dryRun": dry_run,
        "nextWakeInSeconds": next_wake.map(|span| span.num_seconds()),
    }))
}

/// A reset the user said yes to, and whether it is used now.
struct AgreedReset {
    key: String,
    credit_id: String,
    expires_at: DateTime<Utc>,
    count: usize,
    requires_limit: bool,
    due: Result<RedeemReason, &'static str>,
}

impl AgreedReset {
    fn decision(&self, reason: RedeemReason) -> Decision {
        Decision {
            credit_id: self.credit_id.clone(),
            expires_at: self.expires_at,
            count: self.count,
            requires_limit: self.requires_limit,
            warning: None,
            redeem: Some(reason),
            wait: None,
        }
    }
}

fn agreed_resets(
    saved: &SavedAccount,
    account: &DiscoveredAccount,
    asked: &reset_asks::Verdicts,
    now: DateTime<Utc>,
) -> Vec<AgreedReset> {
    let mut agreed: Vec<AgreedReset> = Vec::new();
    for credit in account.reset_credit_details.as_deref().unwrap_or(&[]) {
        let Some(expires_at) = credit
            .expires_at
            .as_deref()
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.with_timezone(&Utc))
            .filter(|at| !credit.paused && *at > now)
        else {
            continue;
        };
        let key = reset_key(saved, &credit.id, expires_at);
        if !asked.agreed.contains_key(&key) {
            continue;
        }
        if let Some(same) = agreed.iter_mut().find(|other| other.key == key) {
            same.count += 1;
            continue;
        }
        agreed.push(AgreedReset {
            due: agreed_use(account, credit, expires_at, now),
            key,
            credit_id: credit.id.clone(),
            expires_at,
            count: 1,
            requires_limit: credit.requires_limit,
        });
    }
    if account.reset_credit_details.is_none() {
        // The account's resets can't be read now. In a reset's last minutes the yes is tried anyway.
        for (key, asked) in &asked.agreed {
            if asked.account_id != saved.id
                || asked.credit_id.is_empty()
                || asked.left == 0
                || asked.expires_at <= now
            {
                continue;
            }
            let last_call = asked.expires_at - Span::minutes(LAST_CALL_MINUTES);
            agreed.push(AgreedReset {
                due: if now >= last_call {
                    Ok(RedeemReason::LastCall)
                } else {
                    Err("The account's resets can't be read now.")
                },
                key: key.clone(),
                credit_id: asked.credit_id.clone(),
                expires_at: asked.expires_at,
                count: asked.left,
                requires_limit: false,
            });
        }
        agreed.sort_by_key(|reset| reset.expires_at);
    }
    agreed
}

fn same_time(a: &str, b: &str) -> bool {
    match (
        DateTime::parse_from_rfc3339(a),
        DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

enum Claim {
    /// The claim ran; `show` is false for a repeated failure, which the bell already shows once.
    Ran {
        kind: &'static str,
        message: String,
        show: bool,
    },
    /// Tried too recently; `Some` is when a failed claim may run again.
    Wait(Option<Duration>),
}

/// How many of this reset are left, as Anthropic has it right now, or why it is not used.
///
/// CDXC:AgentProviders 2026-12-24 WHY:
/// The readings behind a decision can be minutes old. After a claim whose reply was lost they still say "at the limit", and a second reset would be spent on the first one's limit. In the last minutes an unreadable status does not stop the claim: the reset is lost anyway.
fn left_now(
    state: &AppState,
    saved: &SavedAccount,
    decision: &Decision,
    reason: RedeemReason,
) -> Result<usize, String> {
    if saved.provider != Provider::Claude {
        return Ok(decision.count);
    }
    let home = &state.paths.home_dir;
    let fresh = match super::claude_resets::ClaudeSlot::read(home, &saved.selector) {
        Ok(slot) if slot.identity() == saved.identity => {
            super::claude_resets::fresh_grant(home, &slot, &decision.credit_id)
        }
        _ => return Err("The saved account changed. Refresh Accounts.".into()),
    };
    match (fresh, reason) {
        (Ok(Some(grant)), RedeemReason::AtLimit)
            if super::autopilot_reset::anthropic_allows(&grant) =>
        {
            Ok(grant.resets_left as usize)
        }
        (Ok(Some(grant)), RedeemReason::LastCall) if !grant.paused && grant.resets_left > 0 => {
            Ok(grant.resets_left as usize)
        }
        (Err(_), RedeemReason::LastCall) => Ok(decision.count),
        (Err(error), RedeemReason::AtLimit) => Err(error),
        (Ok(_), _) => Err("Anthropic says this reset can't be used now.".into()),
    }
}

/// Claims the reset unless it was just tried: a failed claim runs again after 45 seconds, an answered one not for 30 minutes. At a limit it also needs a usage reading from after the account's last claim.
fn auto_redeem_now(
    state: &AppState,
    saved: &SavedAccount,
    account: &DiscoveredAccount,
    decision: &Decision,
    reason: RedeemReason,
) -> Claim {
    let same_reset = format!(
        "{}|{}|{}|{}",
        saved.id,
        decision.credit_id,
        decision.expires_at.to_rfc3339(),
        reason.id(),
    );
    let failure_shown = {
        let mut attempts = ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner());
        let attempts = attempts.get_or_insert_with(HashMap::new);
        attempts.retain(|_, attempt| attempt.at.elapsed() < RETRY_ANSWERED_AFTER);
        let read_at = account
            .usage_updated_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|at| at.with_timezone(&Utc));
        if reason == RedeemReason::AtLimit
            && attempts.values().any(|attempt| {
                attempt.account_id == saved.id
                    && attempt
                        .claimed_at
                        .is_some_and(|claimed| read_at.is_none_or(|read| read <= claimed))
            })
        {
            return Claim::Wait(None);
        }
        let failure_shown = match attempts.get(&same_reset) {
            Some(attempt) if attempt.at.elapsed() < attempt.again_after => {
                return Claim::Wait(Some(attempt.again_after - attempt.at.elapsed()));
            }
            Some(attempt) => attempt.failure_shown,
            None => false,
        };
        attempts.insert(
            same_reset.clone(),
            Attempt {
                account_id: saved.id.clone(),
                at: Instant::now(),
                again_after: RETRY_ANSWERED_AFTER,
                claimed_at: None,
                failure_shown,
            },
        );
        failure_shown
    };
    let update = |change: &dyn Fn(&mut Attempt)| {
        if let Some(attempt) = ATTEMPTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(HashMap::new)
            .get_mut(&same_reset)
        {
            change(attempt);
        }
    };
    let left = match left_now(state, saved, decision, reason) {
        Ok(left) => left,
        Err(why) => {
            // Anthropic limits how often one account's status is read.
            let again_after = match reason {
                RedeemReason::AtLimit => RETRY_REFUSED_AFTER,
                RedeemReason::LastCall => RETRY_FAILED_AFTER,
            };
            update(&|attempt| attempt.again_after = again_after);
            log(
                state,
                LogLevel::Info,
                "accountResetNotUsed",
                None,
                json!({ "accountId": saved.id, "reason": reason.id(), "why": why }),
            );
            return Claim::Wait(Some(again_after));
        }
    };
    // A stable key per reset (and per remaining count of a Claude grant) makes a retried claim replay instead of spending a second reset.
    let request_id = format!(
        "auto-{}",
        &hex::encode(Sha256::digest(format!("{same_reset}|{left}").as_bytes()))[..32]
    );
    let (kind, message) =
        match reset_claim::claim_for_account(state, saved, &decision.credit_id, &request_id) {
            Ok(outcome) => (outcome.kind(), outcome.message().to_string()),
            Err(error) => ("failed", error.message),
        };
    log(
        state,
        if kind == "failed" {
            LogLevel::Warn
        } else {
            LogLevel::Info
        },
        "accountResetAutoRedeem",
        (kind == "failed").then(|| message.clone()),
        json!({
            "accountId": saved.id,
            "provider": saved.provider,
            "reason": reason.id(),
            "outcome": kind,
            "expiresAt": decision.expires_at.to_rfc3339(),
        }),
    );
    update(&|attempt| {
        attempt.claimed_at = Some(Utc::now());
        if matches!(kind, "failed" | "success") {
            // After a success this is the next of several, in their last minutes.
            attempt.again_after = RETRY_FAILED_AFTER;
        }
        attempt.failure_shown |= kind == "failed";
    });
    Claim::Ran {
        kind,
        message,
        show: !(kind == "failed" && failure_shown),
    }
}

fn provider_name(provider: Provider) -> &'static str {
    provider.label()
}

fn local_time(at: DateTime<Utc>) -> String {
    at.with_timezone(&chrono::Local)
        .format("%a %b %-d at %H:%M")
        .to_string()
}

fn time_left(span: Span) -> String {
    let unit = |n: i64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    if span < Span::hours(1) {
        unit(span.num_minutes().max(1), "minute")
    } else if span < Span::hours(48) {
        unit(span.num_hours(), "hour")
    } else {
        unit(span.num_days(), "day")
    }
}

fn post_warning(
    db: &Connection,
    saved: &SavedAccount,
    decision: &Decision,
    // `Some(at_limit)` while Auto-redeem is on for this provider.
    auto_redeem: Option<bool>,
    simulated: bool,
    now: DateTime<Utc>,
) -> Result<String, DomainStateError> {
    let provider = provider_name(saved.provider);
    let resets = if decision.count == 1 {
        "A banked reset".to_string()
    } else {
        format!("{} banked resets", decision.count)
    };
    let plan = if auto_redeem == Some(true) {
        format!("Auto-redeem uses it when you hit a usage limit, or {LAST_CALL_MINUTES} minutes before it expires.")
    } else if auto_redeem == Some(false) {
        format!("Auto-redeem uses it {LAST_CALL_MINUTES} minutes before it expires.")
    } else if decision.requires_limit {
        "It only works at a usage limit. Open usage to use it.".to_string()
    } else {
        "Open usage to use it before then.".to_string()
    };
    let item = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.into(),
            session_id: account_notification_session_id(&saved.id),
            kind: NOTIFICATION_FEED_KIND_RESET_EXPIRING,
            title: format!(
                "{}{provider} reset expires in {}",
                if simulated { "Test: " } else { "" },
                time_left(decision.expires_at - now)
            ),
            subtitle: format!("{provider} · {}", saved.name),
            body: format!(
                "{resets} expires {}. {plan}",
                local_time(decision.expires_at)
            ),
            agent_name: Some(saved.provider.id().into()),
            // Auto-redeem uses it in time; without it, the last day is when it gets lost.
            attention_event_id: (auto_redeem.is_none()
                && decision.warning == Some(Threshold::OneDay))
            .then(|| BLOCKS_MARK.to_string()),
        },
    )?;
    Ok(item["id"].as_str().unwrap_or_default().to_string())
}

/// Tells the user what an automatic claim did. A claim that spent nothing and was only refused stays in the log; a failure is shown once per reset (the retry guard keeps it from repeating).
fn notify_redeem(
    db: &Connection,
    saved: &SavedAccount,
    decision: &Decision,
    reason: RedeemReason,
    kind: &str,
    message: &str,
) -> Result<bool, DomainStateError> {
    let provider = provider_name(saved.provider);
    let (feed_kind, title, body) = match kind {
        "success" => (
            NOTIFICATION_FEED_KIND_RESET_REDEEMED,
            format!("Used an expiring {provider} reset"),
            match reason {
                RedeemReason::AtLimit => format!(
                    "You were at a usage limit and the reset expired {}. Your limits are fresh again.",
                    local_time(decision.expires_at)
                ),
                RedeemReason::LastCall => format!(
                    "It would have expired unused {}. Your limits are fresh again.",
                    local_time(decision.expires_at)
                ),
            },
        ),
        "failed" => (
            NOTIFICATION_FEED_KIND_RESET_EXPIRING,
            format!("Couldn't use an expiring {provider} reset"),
            format!(
                "{message} It expires {}.",
                local_time(decision.expires_at)
            ),
        ),
        _ => return Ok(false),
    };
    insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.into(),
            session_id: account_notification_session_id(&saved.id),
            kind: feed_kind,
            title,
            subtitle: format!("{provider} · {}", saved.name),
            body,
            agent_name: Some(saved.provider.id().into()),
            attention_event_id: (kind == "failed").then(|| BLOCKS_MARK.to_string()),
        },
    )?;
    Ok(true)
}

fn log(state: &AppState, level: LogLevel, event: &str, error: Option<String>, details: Value) {
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details: Some(details),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(week: f64, fable: f64, resets: &[(&str, i64, bool)]) -> DiscoveredAccount {
        let now = Utc::now();
        let window = |id: &str, model: Option<&str>, used_percent: f64| UsageWindow {
            id: id.into(),
            label: id.into(),
            used_percent,
            limit_window_seconds: None,
            resets_at: Some((now + Span::days(4)).to_rfc3339()),
            model: model.map(str::to_string),
        };
        DiscoveredAccount {
            provider: Provider::Claude,
            selector: "1".into(),
            identity: "a".into(),
            name: "A".into(),
            email: String::new(),
            status: "ready".into(),
            shared_history: true,
            usage: vec![
                window("sevenDay", None, week),
                window("Fable", Some("Fable"), fable),
            ],
            reset_credits: Some(resets.len() as u64),
            reset_credit_details: Some(
                resets
                    .iter()
                    .map(|(id, hours, only_fable)| {
                        let mut clears = vec!["seven_day_overage_included".to_string()];
                        if !only_fable {
                            clears.extend(["five_hour".into(), "seven_day".into()]);
                        }
                        ResetCredit {
                            id: (*id).into(),
                            expires_at: Some((now + Span::hours(*hours)).to_rfc3339()),
                            note: None,
                            paused: false,
                            requires_limit: false,
                            scope: only_fable.then(|| "Fable".to_string()),
                            clears: Some(clears),
                        }
                    })
                    .collect(),
            ),
            reset_credits_error: None,
            usage_updated_at: Some(now.to_rfc3339()),
            usage_error: None,
            usage_stale: false,
            plan: None,
            login_ends_at: None,
            long_token: false,
        }
    }

    /// A reset for Fable is not brought up, nor spent at the week's limit, while Fable has room.
    #[test]
    fn a_fable_reset_waits_for_fables_limit() {
        let now = Utc::now();
        let warned = |account: &DiscoveredAccount| to_warn_about(account, now).map(|d| d.credit_id);
        let redeemed = |account: &DiscoveredAccount| decide(account, now, true).unwrap().redeem;
        let idle = account(100., 0., &[("fable", 20, true)]);
        assert_eq!(warned(&idle), None);
        assert_eq!(redeemed(&idle), None);
        let ran_out = account(60., 100., &[("fable", 20, true)]);
        assert_eq!(warned(&ran_out).as_deref(), Some("fable"));
        assert_eq!(redeemed(&ran_out), Some(RedeemReason::AtLimit));
        // The one for all usage behind it is still warned about, and still used.
        let both = account(100., 0., &[("fable", 20, true), ("all", 30, false)]);
        assert_eq!(warned(&both).as_deref(), Some("all"));
        let all = account(100., 0., &[("all", 20, false)]);
        assert_eq!(redeemed(&all), Some(RedeemReason::AtLimit));
        assert!(decide(&idle, now, true).unwrap().wait.is_some());
        // Nothing ran out: a reset for all usage is warned about as before.
        assert_eq!(
            warned(&account(10., 0., &[("all", 20, false)])).as_deref(),
            Some("all")
        );
    }
    /// One Codex model at its limit doesn't spend a reset for the whole account.
    #[test]
    fn a_codex_reset_waits_for_the_accounts_own_limit() {
        let codex = |week: f64| {
            let mut account = account(week, 0., &[("codex", 20, false)]);
            account.provider = Provider::Codex;
            account.usage[1].model = Some("Spark".into());
            account.usage[1].used_percent = 100.;
            for credit in account.reset_credit_details.as_mut().unwrap() {
                credit.clears = None;
            }
            account
        };
        let redeemed =
            |account: &DiscoveredAccount| decide(account, Utc::now(), true).unwrap().redeem;
        assert_eq!(redeemed(&codex(60.)), None);
        assert_eq!(redeemed(&codex(100.)), Some(RedeemReason::AtLimit));
    }
}
