//! When a Claude account's sign-in ends on this computer, the account's own one-year token takes
//! over until the user signs in again.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User: "ok let's do 1 year sign in, implement the wizard … I'll keep logins on macbook 16". An
//! account the wizard set up (`TokenUse`) takes its one-year sign-in as soon as the normal one is
//! over, before its chats move to another account and without a chat having to fail first. Nothing
//! is said, except on a computer where the user goes on signing in. A normal sign-in that still
//! works is replaced only where the user picked that (change_over.rs). An account whose token was
//! only allowed as night cover (below) keeps that rule.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User picked this on the page "Claude setup token: what it can do for your accounts" (Q2916
//! "night cover", Q2918 "everyone off by default"): "If a sign-in ends and no other account has
//! room, the chat carries on with the token and says so."
//!
//! CDXC:AgentProviders 2026-12-27 WHY:
//! The token goes into the account's own Claude Swap slot, so there is no second login to look
//! after, and only through an import without `--force`, which Claude Swap refuses while the
//! sign-in there could still renew. It learns that a sign-in is dead only by asking to renew it,
//! and it never asks while a Claude runs on the slot's session profile, which is exactly where the
//! chat that says "Login expired" runs. Its later `cswap run` also gives a profile the slot's new
//! login only once nothing runs there. So every chat on the account sleeps first, then the sign-in
//! is judged and the token saved, then the chats start again. An in-place restart leaves no moment
//! for either step. A chat that works is waited for, never stopped.
//!
//! One pass at a time does the work, from what is stored, so a restart of gxserver in the middle
//! only means the next pass goes on.
//!
//! SEE-ALSO: login_expired.rs (`recover` starts it), receive.rs (the slot), helpers.rs (what the
//! account's row says), session_chat_notice/watchdog_store.rs (where the card joins the chat).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, Utc};
use ghostex_gx_protocol::year_sign_in::TokenUse;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::receive::{self, Login, SwapRow};
use super::{held, kept};
use crate::accounts::{
    api_errors, carry_on, claude_resets, continuation, default_login, disabled, endpoint, epoch,
    helpers, launch, login_expired, model::*, recovery, restore, store,
};
use crate::cloud_boxes::long_token as tokens;
use crate::domain::{DomainRepository, DomainStateError};
use crate::notification_feed::{
    broadcast_notification_feed_changed,
    store::{
        account_notification_session_id, insert_notification_feed_row, NewNotificationFeedRow,
        ACCOUNT_NOTIFICATION_PROJECT_ID, NOTIFICATION_FEED_KIND_CUSTOM,
    },
};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_ACTION_RECONNECT,
};

mod change_over;

pub(super) use change_over::is_due as changes_soon;

/// Kept apart from the saved accounts for the reason `held.rs` gives.
const KEY: &str = "accounts.nightCover.v1";
const NOTICE_KIND: &str = "nightCover";
/// The card's Dismiss.
pub(crate) const ACTION_DISMISS: &str = "dismissNightCover";
/// `accountRecovery.trigger` of a chat that waits for the check.
const TRIGGER: &str = "nightCover";

/// While a sign-in is being checked, first often, then less so.
const CHECK_EVERY: Duration = Duration::from_secs(15);
const CHECK_EVERY_LATER: Duration = Duration::from_secs(45);
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// Claude Swap can hold off asking about a login for this long after a failed try.
const CHECK_FOR_MINUTES: i64 = 16;
/// After a check that proved nothing.
const TRY_AGAIN_AFTER_MINUTES: i64 = 60;
/// How often the slot is read for a sign-in made outside Ghostex.
const SLOT_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long "is signed out" waits for a cover that would say it better.
const BELL_HELD_SECONDS: i64 = 90;
/// After something was in the way that chats don't show, such as a Claude outside Ghostex: each time
/// longer, because the account's chats restart with every try.
fn look_again_after(tries: u32) -> chrono::Duration {
    const MINUTES: [i64; 4] = [5, 15, 60, 240];
    chrono::Duration::minutes(MINUTES[(tries as usize).min(MINUTES.len() - 1)])
}
/// After a renewal check proved the sign-in still works (or ran against the default login), its
/// wait grows (`look_again_after`: 5, 15, 60, 240 minutes) and resets after a quiet day.
const RENEWAL_WAIT_RESET_HOURS: i64 = 24;

fn next_renewal_wait(previous: Option<&Wait>, now: DateTime<Utc>, on_default_login: bool) -> Wait {
    let tries = match previous {
        Some(prev) if now - prev.until <= chrono::Duration::hours(RENEWAL_WAIT_RESET_HOURS) => {
            prev.tries
        }
        _ => 0,
    };
    Wait {
        until: now + look_again_after(tries),
        tries: tries.saturating_add(1),
        on_default_login,
    }
}

fn should_begin_due(
    selector_empty: bool,
    marked: bool,
    ended: bool,
    found_status: Option<&str>,
    on_default_login: bool,
) -> bool {
    marked
        || ended
        || match found_status {
            Some(status) => status == "loginRequired",
            None => selector_empty && !on_default_login,
        }
}
/// How many earlier tokens of an account are remembered.
const MAX_EARLIER: usize = 8;
/// How many replaced sign-ins are remembered, of all accounts together.
const MAX_REPLACED: usize = 60;
/// A chat the user opens during the check is stopped again at most this often.
const MAX_STOPS: u8 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// The chats are stopped and the sign-in is being judged.
    #[default]
    Checking,
    /// The slot holds the token.
    On,
    /// The user signed in again; chats that still run on the token move over once they are idle.
    Leaving,
    /// The user ended the token; the last Claude that has it still runs.
    Ending,
    /// The one-year sign-in is taking a normal one's place (change_over.rs).
    Changing,
    /// The normal sign-in is being put back.
    Returning,
}

/// `phase` in the four words Ghostex 14.3.0 knows: with another one it would drop every account's
/// cover when the user goes back a version. `step` says the rest.
mod phase_words {
    use super::Phase;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Default, Deserialize, Serialize)]
    #[serde(default)]
    struct Words {
        phase: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        step: Option<String>,
    }

    pub(super) fn serialize<S: Serializer>(phase: &Phase, to: S) -> Result<S::Ok, S::Error> {
        let (phase, step) = match phase {
            Phase::Checking => ("checking", None),
            Phase::On => ("on", None),
            Phase::Leaving => ("leaving", None),
            Phase::Ending => ("ending", None),
            Phase::Changing => ("checking", Some("changing")),
            Phase::Returning => ("leaving", Some("returning")),
        };
        Words {
            phase: phase.to_string(),
            step: step.map(str::to_string),
        }
        .serialize(to)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Phase, D::Error> {
        let words = Words::deserialize(from)?;
        Ok(match (words.phase.as_str(), words.step.as_deref()) {
            (_, Some("changing")) => Phase::Changing,
            (_, Some("returning")) => Phase::Returning,
            ("on", _) => Phase::On,
            ("leaving", _) => Phase::Leaving,
            ("ending", _) => Phase::Ending,
            _ => Phase::Checking,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Chat {
    project_id: String,
    session_id: String,
    /// The ended sign-in stopped it in the middle of something.
    carries_on: bool,
    /// Ghostex put it to sleep and has not started it again yet.
    stopped: bool,
    stops: u8,
    /// Its card is up.
    shows: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Cover {
    #[serde(flatten, with = "phase_words")]
    phase: Phase,
    /// When the phase began.
    since: DateTime<Utc>,
    sign_in_ended_at: DateTime<Utc>,
    /// The token in the slot; empty while checking.
    token_sha256: String,
    token_made_at: String,
    token_ends_at: Option<DateTime<Utc>>,
    /// The token itself was refused: the account needs a sign-in again.
    failed: bool,
    /// Claude was asked to renew the computer's own login, once per check.
    asked_claude: bool,
    /// While leaving: the chats run on the sign-in, and only Claude Swap's copy is still the token.
    moved: bool,
    /// While leaving: a Claude outside Ghostex ran on the profile, and the chats wait for it.
    again_at: Option<DateTime<Utc>>,
    again_tries: u32,
    chats: Vec<Chat>,
}

/// "Account X is signed out", held back until it is known whether the token takes over.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct HeldBell {
    project_id: String,
    session_id: String,
    at: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Wait {
    until: DateTime<Utc>,
    /// How often its chats were put to sleep for nothing.
    tries: u32,
    /// True when this renewal wait was recorded while `~/.claude` was still signed in as this
    /// account: lifted immediately if `~/.claude` signs out or switches to another account.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    on_default_login: bool,
}

/// All by account id.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    covers: BTreeMap<String, Cover>,
    /// The day the token was made that stopped working here: it is not tried again.
    refused: BTreeMap<String, String>,
    not_before: BTreeMap<String, DateTime<Utc>>,
    /// Persisted growing backoff for renewal checks per account so a check that finds the sign-in
    /// still working (or runs against `~/.claude`) cannot loop across passes or server restarts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    renewal_waits: BTreeMap<String, Wait>,
    /// By SHA-256: earlier tokens of the account, which may still be in `~/.claude` or with a
    /// Claude outside Ghostex, and work until their year is over.
    earlier: BTreeMap<String, Vec<String>>,
    /// The changes in the wizard that had to wait (change_over.rs).
    #[serde(rename = "changeWaits")]
    waits: BTreeMap<String, Wait>,
    bells: BTreeMap<String, HeldBell>,
    /// The sign-ins a token took the place of, newest last (`restore::lineage`).
    replaced: Vec<String>,
}

/// As stored, for the readers that have no database.
static SAVED: Mutex<Option<Saved>> = Mutex::new(None);
static SLOT_READ: Mutex<Option<Instant>> = Mutex::new(None);
/// Accounts that left the token for a sign-in, until Claude Swap's list stops naming the token.
static LEFT_TOKEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// Accounts that signed in through Ghostex since the last look.
static SIGNED_IN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

fn saved() -> MutexGuard<'static, Option<Saved>> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner())
}

fn load(db: &Connection) {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |row| {
            row.get(0)
        })
        .optional()
        .ok()
        .flatten();
    let stored: Saved = raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    restore::note_replaced(stored.replaced.iter().cloned());
    *saved() = Some(stored);
}

/// Changes what is stored. The in-memory copy follows only when the write worked.
fn change<T>(db: &Connection, edit: impl FnOnce(&mut Saved) -> T) -> Result<T, DomainStateError> {
    let mut held = saved();
    let mut next = held.clone().unwrap_or_default();
    let answer = edit(&mut next);
    if held.as_ref() != Some(&next) {
        let raw = serde_json::to_string(&next).map_err(store::error)?;
        db.execute(
            "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
            rusqlite::params![KEY, raw, Utc::now().to_rfc3339()],
        )
        .map_err(store::error)?;
        *held = Some(next);
    }
    Ok(answer)
}

fn change_cover(
    db: &Connection,
    id: &str,
    edit: impl FnOnce(&mut Cover),
) -> Result<(), DomainStateError> {
    change(db, |saved| {
        if let Some(cover) = saved.covers.get_mut(id) {
            edit(cover);
        }
    })
}

fn cover(id: &str) -> Option<Cover> {
    saved().as_ref()?.covers.get(id).cloned()
}

/// What the account's row and `longTokens` say while the token stands in.
pub(crate) struct On {
    pub(crate) since: String,
    pub(crate) sign_in_ended_at: String,
    pub(crate) token_ends_at: Option<String>,
}

pub(crate) fn on(id: &str) -> Option<On> {
    let cover = cover(id).filter(|cover| cover.phase == Phase::On && !cover.failed)?;
    Some(On {
        since: cover.since.to_rfc3339(),
        sign_in_ended_at: cover.sign_in_ended_at.to_rfc3339(),
        token_ends_at: cover.token_ends_at.map(|at| at.to_rfc3339()),
    })
}

/// Whether the slot of account `id` holds a token, by what Claude Swap's list `says`.
///
/// CDXC:AgentProviders 2026-12-27 WHY:
/// Claude Swap goes on saying "setup-token" after a new sign-in until it reads the usage again, minutes later, so an account that had just signed in still showed as running on its long-lasting token.
pub(crate) fn still_token(id: &str, says: bool) -> bool {
    let mut left = LEFT_TOKEN.lock().unwrap_or_else(|e| e.into_inner());
    if !says {
        left.remove(id);
    }
    says && !left.contains(id)
}

fn left_token(id: &str) {
    LEFT_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string());
}

/// Another computer's token is this account's login here, and nobody signed in since.
pub(crate) fn runs_on_sent(id: &str) -> bool {
    held::find(id).is_some()
        && !LEFT_TOKEN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(id)
}

/// The slot of account `id` is this module's: no older sign-in is put back over it (restore.rs).
pub(crate) fn owns_slot(id: &str) -> bool {
    cover(id).is_some_and(|cover| !matches!(cover.phase, Phase::Checking | Phase::Leaving))
}

/// The token took over for account `id` and was refused since.
pub(crate) fn token_failed_for(id: &str) -> bool {
    cover(id).is_some_and(|cover| cover.phase == Phase::On && cover.failed)
}

/// The account's chats are started again here, so a sign-in needn't do it.
pub(crate) fn moves_chats(id: &str) -> bool {
    cover(id).is_some_and(|cover| !matches!(cover.phase, Phase::On | Phase::Ending))
}

/// Whether the check still owns a chat whose recovery a restart of gxserver found under way.
pub(crate) fn owns_recovery(session: &Value) -> bool {
    session["runtimeSettings"]["accountRecovery"]["trigger"] == TRIGGER
        && checks_chat(
            session["projectId"].as_str().unwrap_or_default(),
            session["sessionId"].as_str().unwrap_or_default(),
        )
}

/// The chat sleeps while its account's sign-in is checked: a message to it waits.
pub(crate) fn checks_chat(project_id: &str, session_id: &str) -> bool {
    saved().as_ref().is_some_and(|saved| {
        saved.covers.values().any(|cover| {
            matches!(cover.phase, Phase::Checking | Phase::Changing)
                && cover.chats.iter().any(|chat| {
                    // A change over only stops the chats that run, and only for a moment.
                    (chat.stopped || cover.phase == Phase::Checking)
                        && chat.project_id == project_id
                        && chat.session_id == session_id
                })
        })
    })
}

/// The account's one-year sign-in is simply how it is signed in here: nothing is said about it.
fn silent(id: &str) -> bool {
    super::needs_no_sign_in(id)
}

/// Claude no longer takes the account's saved token on this computer.
pub(super) fn refused(id: &str, made_at: &str) -> bool {
    saved()
        .as_ref()
        .is_some_and(|saved| saved.refused.get(id).is_some_and(|at| at == made_at))
}

/// Looks at once: a token was made or a sign-in finished.
pub(crate) fn wake() {
    WAKE.notify_one();
}

pub(super) fn start(state: Arc<AppState>, db: Option<&Connection>) {
    if let Some(db) = db {
        load(db);
    }
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(next_look()) => {}
                _ = WAKE.notified() => {}
            }
            let pass_state = state.clone();
            // It restarts chats, whose "." is sent from this runtime.
            let _ = tokio::task::spawn_blocking(move || pass(&pass_state)).await;
        }
    });
}

fn next_look() -> Duration {
    let saved = saved();
    let checking = saved
        .iter()
        .flat_map(|saved| saved.covers.values())
        .filter(|cover| cover.phase == Phase::Checking)
        .map(|cover| (Utc::now() - cover.since).num_seconds())
        .min();
    match checking {
        Some(age) if age < 120 => CHECK_EVERY,
        Some(_) => CHECK_EVERY_LATER,
        // Chats that are still busy keep an account from going over to its other login.
        None if change_over::any_due(&saved) || waits_for_chats(&saved) => CHECK_EVERY,
        None => LOOK_EVERY,
    }
}

fn waits_for_chats(saved: &Option<Saved>) -> bool {
    saved
        .iter()
        .flat_map(|saved| saved.covers.values())
        .any(|cover| cover.phase == Phase::Leaving && !cover.moved)
}

/// The token that may take over for the account now: sealed, the day it was made and the day it ends.
fn usable_token(state: &AppState, id: &str) -> Option<tokens::CoverToken> {
    let token = tokens::cover_token(&state.paths, id)?;
    let free = saved()
        .as_ref()?
        .covers
        .get(id)
        .is_none_or(|cover| matches!(cover.phase, Phase::Checking | Phase::Changing));
    (free && may_try(id, &token)).then_some(token)
}

/// Whether the token wasn't refused here, and nothing has to be waited for.
fn may_try(id: &str, token: &tokens::CoverToken) -> bool {
    saved().as_ref().is_some_and(|saved| {
        saved.refused.get(id) != Some(&token.made_at)
            && saved.not_before.get(id).is_none_or(|at| *at <= Utc::now())
    })
}

/// The tokens Claude said to be the account's since gxserver started, sealed as they are stored.
static RIGHT: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Claude itself says that the token is this account's, before the account's chats run on it: `None`
/// when it can't be asked now. One made on this computer was asked about when it was made.
///
/// CDXC:Security 2026-12-28 WHY:
/// The token and the pick can both come from another computer of the user. If somebody got hold of
/// that one, this keeps them from moving this computer's chats to a Claude account of theirs. A
/// Claude Code that is too old to say whose a token is passes, or its user could never change over.
fn is_right(
    state: &AppState,
    db: &Connection,
    account: &SavedAccount,
    token: &tokens::CoverToken,
) -> Result<Option<bool>, DomainStateError> {
    let id = &account.id;
    let made_here = tokens::here(id).is_some_and(|here| here.from.is_none());
    let known = || RIGHT.lock().unwrap_or_else(|e| e.into_inner());
    if (made_here && tokens::is_sure(&state.paths, id)) || known().contains(&token.sealed) {
        return Ok(Some(true));
    }
    let organization = account.identity.split_once(':').unwrap_or_default().1;
    let right = crate::cloud_boxes::pasted_token::belongs(state, &token.sealed, organization);
    match right {
        Some(true) => {
            known().insert(token.sealed.clone());
        }
        Some(false) => {
            change(db, |saved| {
                saved.refused.insert(id.to_string(), token.made_at.clone())
            })?;
        }
        None => {}
    }
    if right != Some(true) {
        let said = Some(format!("Claude said: {right:?}"));
        log(state, "yearSignInNotRight", id, said);
    }
    Ok(right)
}

/// A chat's sign-in ended and no other account can take it: true when the token may take over, and
/// the check has begun. The caller holds `accounts.mutations`.
pub(crate) fn begin(
    state: &AppState,
    db: &Connection,
    session: &Value,
    account: &SavedAccount,
) -> bool {
    if account.provider != Provider::Claude
        || account.user_disabled
        || !runs_here(session)
        || !crate::agent_data_access::sign_ins_allowed()
        || helpers::executable(&state.paths.home_dir, Provider::Claude.helper()).is_none()
    {
        return false;
    }
    lift_stale_default_login_wait(&state.paths.home_dir, db, account);
    if usable_token(state, &account.id).is_none() {
        return false;
    }
    let now = Utc::now();
    let ended_at = account
        .login_expired_at
        .as_deref()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map_or(now, |at| at.with_timezone(&Utc));
    let begun = change(db, |saved| {
        let cover = saved
            .covers
            .entry(account.id.clone())
            .or_insert_with(|| Cover {
                since: now,
                sign_in_ended_at: ended_at,
                ..Cover::default()
            });
        chat_mut(cover, session).carries_on = true;
    });
    wake();
    begun.is_ok()
}

/// `accountRecovery` of a chat that waits for the check, which also keeps its queued messages back.
pub(crate) fn waiting() -> Value {
    json!({
        "status": "retrying", "trigger": TRIGGER, "attempt": 0,
        "reason": "The sign-in ended. If it can't renew, this chat carries on with the one-year sign-in.",
        "updatedAt": Utc::now().to_rfc3339()
    })
}

/// The chat's entry, added when the cover has none.
fn chat_mut<'a>(cover: &'a mut Cover, session: &Value) -> &'a mut Chat {
    let (project_id, session_id) = key(session);
    let at = cover
        .chats
        .iter()
        .position(|chat| chat.project_id == project_id && chat.session_id == session_id)
        .unwrap_or_else(|| {
            cover.chats.push(Chat {
                project_id,
                session_id,
                ..Chat::default()
            });
            cover.chats.len() - 1
        });
    &mut cover.chats[at]
}

fn key(session: &Value) -> (String, String) {
    let text = |name: &str| session[name].as_str().unwrap_or_default().to_string();
    (text("projectId"), text("sessionId"))
}

/// Ghostex stopped an idle chat by itself (server/src/session_native_release.rs, Auto Sleep).
///
/// CDXC:AgentProviders 2026-12-27 WHY:
/// The check waits up to 16 minutes for a busy chat, and an idle one is stopped after 10. The chat the ended sign-in cut off then slept through the takeover and never carried on, so its sleep counts as the check's own.
pub(crate) fn note_sleep(db: &Connection, session: &Value) {
    let (project_id, session_id) = key(session);
    if !checks_chat(&project_id, &session_id) {
        return;
    }
    let _ = change(db, |saved| {
        for chat in saved
            .covers
            .values_mut()
            .filter(|cover| cover.phase == Phase::Checking)
            .flat_map(|cover| &mut cover.chats)
            .filter(|chat| chat.project_id == project_id && chat.session_id == session_id)
        {
            chat.stopped = true;
        }
    });
}

/// Not in a box, which has a login of its own.
fn runs_here(session: &Value) -> bool {
    crate::agentbox::refuse_for_agentbox_session(session, "").is_ok()
}

/// Account `id` was found signed out: true keeps "is signed out" back for a moment, since the
/// notification of a cover says more. The caller holds `accounts.mutations`.
pub(crate) fn holds_bell(state: &AppState, db: &Connection, id: &str, session: &Value) -> bool {
    if usable_token(state, id).is_none() {
        return false;
    }
    let (project_id, session_id) = key(session);
    change(db, |saved| {
        saved.bells.insert(
            id.to_string(),
            HeldBell {
                project_id,
                session_id,
                at: Utc::now(),
            },
        );
    })
    .is_ok()
}

/// A login error on an account that already runs on its token: the token itself no longer works.
/// It is not tried again. The caller holds `accounts.mutations`.
pub(crate) fn note_login_error(db: &Connection, id: &str) {
    let shown = change(db, |saved| {
        let Some(cover) = saved
            .covers
            .get_mut(id)
            .filter(|cover| cover.phase == Phase::On)
        else {
            return;
        };
        cover.failed = true;
        cover.chats.clear();
        saved
            .refused
            .insert(id.to_string(), cover.token_made_at.clone());
    });
    if shown.is_ok() {
        wake();
    }
}

/// The user switched it on again: the next ended sign-in is checked at once.
pub(super) fn lift_pause(state: &AppState, id: &str) {
    change_over::forget_not_due(id);
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let _ = change(&db, |saved| {
            saved.not_before.remove(id);
            saved.renewal_waits.remove(id);
            saved.waits.remove(id);
        });
    }
}

/// The account signed in through Ghostex: its slot holds the new sign-in now. Saving a token that
/// another computer sent ends here too (receive.rs), and then the slot holds that.
pub(crate) fn signed_in(state: &AppState, db: &Connection, id: &str) {
    change_over::forget_not_due(id);
    forget_replaced(state, db, id);
    tokens::change_is_over(&state.paths, id);
    // Not here: the caller may hold the lock a look at the slot takes.
    SIGNED_IN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string());
    let _ = change(db, |saved| {
        saved.refused.remove(id);
        saved.not_before.remove(id);
        saved.renewal_waits.remove(id);
        saved.bells.remove(id);
        if let Some(cover) = saved.covers.get_mut(id) {
            left_token(id);
            leave(cover);
        }
    });
    wake();
}

/// A sent token that the account's slot no longer holds isn't this computer's login any more. Its
/// sealed copy stays and takes over when the new sign-in ends.
fn forget_replaced(state: &AppState, db: &Connection, id: &str) {
    let Some(mut sent) = held::find_any(id) else {
        return;
    };
    // It took over again as this computer's own copy, whose cover looks after it.
    if sent.left && cover(id).is_some_and(|cover| cover.token_sha256 == sent.token_sha256) {
        let _ = held::keep(db, id, None);
        return;
    }
    let home = &state.paths.home_dir;
    let Some(row) = receive::swap_row(home, &sent.identity) else {
        return;
    };
    let Some(_changing) = receive::try_changing() else {
        return;
    };
    let _ = receive::bring_home(home, &row);
    match receive::login(home, &row) {
        Ok(Login::SignIn) => {}
        // `cswap switch` put it there again from `~/.claude`.
        Ok(Login::Token(sha)) if is_covered(id) && sha == sent.token_sha256 => {
            let _ = note_earlier(db, id, &sha);
            return;
        }
        Ok(Login::Token(sha))
            if sent.left
                && (sha == sent.token_sha256 || (!is_covered(id) && is_earlier(id, &sha))) =>
        {
            sent.left = false;
            let _ = held::keep(db, id, Some(sent));
            return;
        }
        _ => return,
    }
    left_token(id);
    // Until the chat it was made in is idle, Claude Swap's own copy is the token.
    let gone = clear(home, &row, &sent.token_sha256)
        .and_then(|gone| Ok(gone && earlier_gone(home, id, Some(&row))?));
    if matches!(gone, Ok(true)) {
        let _ = forget_earlier(db, id);
        let _ = held::keep(db, id, None);
    } else if !sent.left {
        sent.left = true;
        let _ = held::keep(db, id, Some(sent));
    }
}

/// Whether the account has a normal sign-in again while its token may still be in `~/.claude`.
pub(super) fn has_sign_in(id: &str) -> bool {
    cover(id).is_some_and(|cover| cover.phase == Phase::Leaving)
        || held::find_any(id).is_some_and(|held| held.left)
}

/// A newer token takes the place of `sha` here.
pub(super) fn note_earlier(db: &Connection, id: &str, sha: &str) -> Result<(), DomainStateError> {
    change(db, |saved| {
        let earlier = saved.earlier.entry(id.to_string()).or_default();
        if !sha.is_empty() && !earlier.iter().any(|known| known == sha) {
            earlier.push(sha.to_string());
            let too_many = earlier.len().saturating_sub(MAX_EARLIER);
            earlier.drain(..too_many);
        }
    })
}

/// Whether `sha` is an earlier token of the account: `cswap switch` can put one from `~/.claude`
/// over the account's newer one.
pub(super) fn is_earlier(id: &str, sha: &str) -> bool {
    saved()
        .as_ref()
        .and_then(|saved| saved.earlier.get(id))
        .is_some_and(|earlier| earlier.iter().any(|known| known == sha))
}

/// The slot holds `sha`, which another computer takes back, but the account has a cover or its normal
/// sign-in is locked away here (`cswap switch` put `sha` there): then `sha` leaves the slot, which
/// must not be removed. False when there is neither. The caller holds [`receive::changing`].
pub(super) fn give_way(
    state: &AppState,
    db: &Connection,
    id: &str,
    row: &SwapRow,
    sha: &str,
) -> Result<bool, DomainStateError> {
    let home = &state.paths.home_dir;
    if let Some(cover) = cover(id) {
        let own = tokens::cover_token(&state.paths, id)
            .filter(|token| token.made_at == cover.token_made_at)
            .filter(|_| cover.phase == Phase::On && !cover.failed && cover.token_sha256 != sha);
        let runs_on_own = account(db, id)?.is_some_and(|account| {
            own.is_some() && !account.user_disabled && !runs_on_default_login(home, &account)
        });
        if runs_on_own {
            // `keep` puts the account's own token over an earlier one, so its chats go on.
            note_earlier(db, id, sha)?;
        } else {
            // The locked away sign-in or the next check fills it again.
            empty_slot(home, row)?;
        }
        wake();
    } else if kept::until(id).is_some() {
        change_over::put_back(state, db, id)?;
    } else {
        return Ok(false);
    }
    state.accounts.invalidate();
    Ok(true)
}

/// Whether none of the account's earlier tokens is anywhere here any more. As for [`clear`].
pub(super) fn earlier_gone(
    home: &std::path::Path,
    id: &str,
    row: Option<&SwapRow>,
) -> Result<bool, DomainStateError> {
    let earlier = saved()
        .as_ref()
        .and_then(|saved| saved.earlier.get(id).cloned())
        .unwrap_or_default();
    // The one the account runs on can be among them: it is noted before the next one goes in.
    let in_use = cover(id)
        .filter(|cover| cover.phase == Phase::On)
        .map(|cover| cover.token_sha256);
    for sha in earlier
        .into_iter()
        .filter(|sha| Some(sha) != in_use.as_ref())
    {
        let gone = match row {
            Some(row) => clear(home, row, &sha)?,
            None => !receive::on_default(home, &sha),
        };
        if !gone {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn forget_earlier(db: &Connection, id: &str) -> Result<(), DomainStateError> {
    change(db, |saved| {
        saved.earlier.remove(id);
    })
}

/// A sign-in is there again. A check that still runs ends by itself, on that sign-in.
fn leave(cover: &mut Cover) {
    if cover.phase != Phase::Checking {
        cover.phase = Phase::Leaving;
        cover.since = Utc::now();
        cover.moved = false;
        cover.again_at = None;
        cover.again_tries = 0;
        for chat in &mut cover.chats {
            chat.shows = false;
        }
    }
}

/// One look at everything. BLOCKING.
fn pass(state: &AppState) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let read_slots = {
        let mut read = SLOT_READ.lock().unwrap_or_else(|e| e.into_inner());
        let due = read.is_none_or(|at| at.elapsed() >= SLOT_EVERY);
        if due {
            *read = Some(Instant::now());
        }
        due
    };
    change_over::look_after_signed_in(state, &db);
    if read_slots {
        kept::tidy(&db);
        change_over::find_lost(state, &db);
    }
    begin_due(state, &db);
    change_over::begin_due(state, &db);
    let covers = saved()
        .as_ref()
        .map(|saved| saved.covers.clone())
        .unwrap_or_default();
    if read_slots {
        for sent in held::all() {
            forget_replaced(state, &db, &sent.account_id);
        }
    }
    for (id, cover) in covers {
        let looked = match cover.phase {
            Phase::Checking => check(state, &db, &id, &cover),
            Phase::On => keep(state, &db, &id, &cover, read_slots),
            Phase::Leaving => move_chats(state, &db, &id, read_slots),
            Phase::Ending => finish_ending(state, &db, &id),
            Phase::Changing => change_over::go_on(state, &db, &id),
            Phase::Returning => change_over::give_back(state, &db, &id)
                .and_then(|()| move_chats(state, &db, &id, true)),
        };
        if let Err(error) = looked {
            log(state, "nightCoverFailed", &id, Some(error.message));
        }
    }
    ring_held_bells(state, &db);
}

/// Begins the check for every account the wizard set up whose sign-in is over here, or that never
/// had one, without waiting for a chat to fail on it.
fn begin_due(state: &AppState, db: &Connection) {
    let set_up = tokens::uses_here();
    if set_up.is_empty()
        || !crate::agent_data_access::sign_ins_allowed()
        || helpers::executable(&state.paths.home_dir, Provider::Claude.helper()).is_none()
    {
        return;
    }
    let Ok(registry) = store::read(db) else {
        return;
    };
    let snapshot = state.accounts.snapshot();
    // Nothing was read since gxserver started: a missing account says nothing yet.
    if snapshot.fetched_at.is_none() {
        return;
    }
    let now = Utc::now();
    let parse = |at: &str| {
        DateTime::parse_from_rfc3339(at)
            .ok()
            .map(|at| at.with_timezone(&Utc))
    };
    for id in set_up {
        let Some(account) = registry
            .accounts
            .iter()
            .find(|account| account.id == id && !account.user_disabled)
        else {
            continue;
        };
        lift_stale_default_login_wait(&state.paths.home_dir, db, account);
        if held::find(&id).is_some()
            || usable_token(state, &id).is_none()
            || renewal_check_waits(&id)
        {
            continue;
        }
        let found = snapshot
            .accounts
            .iter()
            .find(|found| endpoint::account_id(found) == id);
        let marked = account.login_expired_at.as_deref().and_then(parse);
        let ended = found
            .and_then(|found| found.login_ends_at.as_deref())
            .and_then(parse)
            .filter(|at| *at <= now);
        // CDXC:AgentProviders 2026-12-29 WHY:
        // An account synced from another computer with no local `cswap` slot (`selector.is_empty()`)
        // can still be signed in as `~/.claude`. Checking `runs_on_default_login` here stops
        // `begin_due` from treating a working default login as "never signed in" and looping (W1457).
        let on_default = found.is_none()
            && account.selector.is_empty()
            && runs_on_default_login(&state.paths.home_dir, account);
        let over = should_begin_due(
            account.selector.is_empty(),
            marked.is_some(),
            ended.is_some(),
            found.map(|found| found.status.as_str()),
            on_default,
        );
        if !over {
            continue;
        }
        let _ = change(db, |saved| {
            saved.covers.entry(id.clone()).or_insert_with(|| Cover {
                since: now,
                sign_in_ended_at: ended.or(marked).unwrap_or(now),
                ..Cover::default()
            });
        });
    }
}

fn lift_stale_default_login_wait(home: &std::path::Path, db: &Connection, account: &SavedAccount) {
    let has_default_wait = saved()
        .as_ref()
        .and_then(|saved| saved.renewal_waits.get(&account.id))
        .is_some_and(|wait| wait.on_default_login);
    if has_default_wait && !runs_on_default_login(home, account) {
        let _ = change(db, |saved| {
            saved.not_before.remove(&account.id);
            saved.renewal_waits.remove(&account.id);
        });
    }
}

fn renewal_check_waits(id: &str) -> bool {
    saved()
        .as_ref()
        .and_then(|saved| saved.renewal_waits.get(id))
        .is_some_and(|wait| wait.until > Utc::now())
}

fn bump_renewal_wait(
    db: &Connection,
    id: &str,
    on_default_login: bool,
) -> Result<DateTime<Utc>, DomainStateError> {
    let now = Utc::now();
    change(db, |saved| {
        let next = next_renewal_wait(saved.renewal_waits.get(id), now, on_default_login);
        let until = next.until;
        saved.renewal_waits.insert(id.to_string(), next);
        until
    })
}

type LockedIdleChats = (Vec<(Value, bool)>, Vec<tokio::sync::OwnedMutexGuard<()>>);

/// Acquires every running chat's `session_switch_lock` in deterministic order before sleeping any
/// chat, then re-reads `running_chats` under those locks so a turn started just before cannot be
/// cut off and no first chat is put to sleep when a second chat's lock is busy.
fn lock_idle_chats(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    id: &str,
) -> Result<Option<LockedIdleChats>, DomainStateError> {
    let running = running_chats(state, repo, registry, id)?;
    if running.iter().any(|(_, busy)| *busy) {
        return Ok(None);
    }
    let mut keys: Vec<(String, String)> = running.iter().map(|(session, _)| key(session)).collect();
    keys.sort();
    keys.dedup();
    let mut guards = Vec::with_capacity(keys.len());
    for (project_id, session_id) in &keys {
        let lock = crate::acp::channel::session_switch_lock(project_id, session_id);
        let Ok(guard) = lock.try_lock_owned() else {
            return Ok(None);
        };
        guards.push(guard);
    }
    let fresh = running_chats(state, repo, registry, id)?;
    if fresh.iter().any(|(_, busy)| *busy)
        || fresh
            .iter()
            .any(|(session, _)| !keys.contains(&key(session)))
    {
        return Ok(None);
    }
    Ok(Some((fresh, guards)))
}

fn account(db: &Connection, id: &str) -> Result<Option<SavedAccount>, DomainStateError> {
    Ok(store::read(db)?
        .accounts
        .into_iter()
        .find(|account| account.id == id))
}

fn session_is_busy(state: &AppState, session: &Value, now: &str) -> bool {
    let (project_id, session_id) = key(session);
    disabled::switch_in_progress(session)
        || crate::presentation::presentation_activity(session, now) == "working"
        || crate::session_approval::session_awaits_approval(session, now)
        || crate::session_details::session_has_running_background_work(
            state,
            &project_id,
            &session_id,
            session,
        )
}

/// The chats that run on the account here, and whether each is in the middle of something.
fn running_chats(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    id: &str,
) -> Result<Vec<(Value, bool)>, DomainStateError> {
    let now = Utc::now().to_rfc3339();
    Ok(repo
        .list_sessions(None)?
        .into_iter()
        .filter(|session| session["lifecycleState"] == "running" && runs_here(session))
        .filter(|session| !launch::session_uses_own_login(Provider::Claude, session))
        .filter(|session| {
            disabled::current_account(state, registry, session).as_deref() == Some(id)
        })
        .map(|session| {
            let busy = session_is_busy(state, &session, &now);
            (session, busy)
        })
        .collect())
}

fn check(
    state: &AppState,
    db: &Connection,
    id: &str,
    cover: &Cover,
) -> Result<(), DomainStateError> {
    let too_long = Utc::now() - cover.since > chrono::Duration::minutes(CHECK_FOR_MINUTES);
    match judge(state, db, id, cover, too_long) {
        // Its chats must not sleep for good.
        Err(error) if too_long => {
            log(state, "nightCoverFailed", id, Some(error.message));
            give_up(state, db, id)
        }
        other => other,
    }
}

fn judge(
    state: &AppState,
    db: &Connection,
    id: &str,
    cover: &Cover,
    too_long: bool,
) -> Result<(), DomainStateError> {
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    let registry = store::read(db)?;
    let Some(account) = registry
        .accounts
        .iter()
        .find(|account| account.id == id && !account.user_disabled)
        .cloned()
    else {
        return give_up(state, db, id);
    };
    let since = cover.since.timestamp_millis();
    if login_expired::proven_since(&account, since) {
        return renewed(state, db, id);
    }
    let Some(token) = usable_token(state, id) else {
        return give_up(state, db, id);
    };
    let running = running_chats(state, &repo, &registry, id)?;
    if running.iter().any(|(_, busy)| *busy) {
        return if too_long {
            give_up(state, db, id)
        } else {
            Ok(())
        };
    }
    match is_right(state, db, &account, &token)? {
        Some(true) => {}
        None if !too_long => return Ok(()),
        _ => return give_up(state, db, id),
    }
    // CDXC:AgentProviders 2026-12-29 WHY:
    // While `~/.claude` names this account and is not signed out, `put_token` cannot take over
    // anyway. Check whether `~/.claude` still renews BEFORE putting any chat to sleep so a working
    // default login never disrupts running chats, and record a growing DB-persisted wait before
    // calling Claude. If Claude signs `~/.claude` out on refusal, `lock_idle_chats` below re-reads
    // running chats and busy state fresh under every chat's switch lock so a turn begun while
    // `claude_renews` ran is never cut off; if `~/.claude` stays signed in (e.g. over usage limit
    // or offline), drop the cover and back off until it expires or `~/.claude` actually signs out.
    if runs_on_default_login(&state.paths.home_dir, &account) {
        let wait_until = if !cover.asked_claude && !renewal_check_waits(id) {
            let until = bump_renewal_wait(db, id, true)?;
            change_cover(db, id, |cover| cover.asked_claude = true)?;
            if default_login::claude_renews(&state.paths.home_dir) {
                return renewed_with_wait(state, db, id, Some(until));
            }
            Some(until)
        } else {
            saved()
                .as_ref()
                .and_then(|saved| saved.renewal_waits.get(id))
                .map(|wait| wait.until)
        };
        if runs_on_default_login(&state.paths.home_dir, &account) {
            let until = wait_until
                .filter(|until| *until > Utc::now())
                .unwrap_or_else(|| Utc::now() + chrono::Duration::minutes(TRY_AGAIN_AFTER_MINUTES));
            return defer_default_login(state, db, id, until);
        }
    }
    let Some((running, switch_guards)) = lock_idle_chats(state, &repo, &registry, id)? else {
        return if too_long {
            give_up(state, db, id)
        } else {
            Ok(())
        };
    };
    let mut stopped = false;
    for (session, _) in &running {
        let (project_id, session_id) = key(session);
        let continues = {
            let policy = launch::effective_policy(&registry, Provider::Claude, session);
            policy.enabled
                && session["runtimeSettings"]["accountRecoverySuppressed"] != true
                && login_expired::unanswered_error(state, &registry, session, &account).is_some()
        };
        // Stored first, so a chat this gxserver stopped is started again whatever happens next.
        let stop = change(db, |saved| {
            let cover = saved.covers.get_mut(id);
            cover
                .filter(|cover| cover.phase == Phase::Checking)
                .is_some_and(|cover| {
                    let chat = chat_mut(cover, session);
                    chat.carries_on |= continues;
                    let stop = chat.stops < MAX_STOPS;
                    if stop {
                        chat.stopped = true;
                        chat.stops += 1;
                    }
                    stop
                })
        })?;
        if stop {
            endpoint::cycle(state, &repo, session, "/api/sleepSession")?;
            stopped = true;
            forget_screen(state, session);
            if let Some(row) = repo.get_session(&project_id, &session_id)? {
                recovery::save(state, &repo, &row, waiting())?;
            }
        }
    }
    drop(switch_guards);
    if stopped {
        if let Some(row) = receive::swap_row(&state.paths.home_dir, &account.identity) {
            restore::wait_until_quiet(&state.paths.home_dir, &row.slot);
        }
    }
    // Somebody signed in in a Claude outside Ghostex that still runs: only there is it known to
    // work, and nothing may replace it. The chats go on with it.
    if let Some(row) = receive::swap_row(&state.paths.home_dir, &account.identity) {
        if restore::claudes_on_profile(&state.paths.home_dir, &row.slot) > 0
            && receive::is_only_in_chat(&state.paths.home_dir, &row)?
        {
            return give_up(state, db, id);
        }
    }
    // The user picked the one-year sign-in here, so nothing has to prove that the normal one is over.
    if change_over::can_replace(state, &account)? {
        change_cover(db, id, |cover| cover.phase = Phase::Changing)?;
        return change_over::go_on(state, db, id);
    }
    // Claude Swap asks whether the sign-in renews while it lists the accounts.
    state
        .accounts
        .refresh_since(&state.paths.home_dir, Instant::now());
    if login_expired::proven_since(&account, since) {
        return renewed(state, db, id);
    }
    match put_token(state, db, &account, &token)? {
        Some(fingerprint) => take_over(state, db, &account, &token, fingerprint),
        None if too_long => give_up(state, db, id),
        None => Ok(()),
    }
}

/// The computer's own login names this account and isn't signed out. Plain `claude` runs on it then,
/// also through Claude Swap, so a token in the slot would never be used.
fn runs_on_default_login(home: &std::path::Path, account: &SavedAccount) -> bool {
    let (email, organization) = account.identity.split_once(':').unwrap_or_default();
    claude_resets::default_login_matches(home, email, organization)
        && !default_login::default_login_signed_out(home)
}

/// The computer's own login is a normal sign-in of this account, and not its token, which
/// `cswap switch` can put there too.
fn has_own_sign_in(home: &std::path::Path, account: &SavedAccount) -> bool {
    let own = restore::default_login(home).ok().flatten();
    runs_on_default_login(home, account) && own.is_some_and(|own| restore::lineage(&own).is_some())
}

/// Puts the token into the account's slot unless the sign-in there could still renew: its SHA-256
/// once the slot holds it.
fn put_token(
    state: &AppState,
    db: &Connection,
    account: &SavedAccount,
    token: &tokens::CoverToken,
) -> Result<Option<String>, DomainStateError> {
    let home = &state.paths.home_dir;
    let plain = crate::vault::unseal(&state.paths, &token.sealed)
        .map_err(|_| DomainStateError::bad_request("This computer can't open the saved token."))?;
    let fingerprint = held::fingerprint(&plain);
    let _changing = receive::changing();
    if !is_still_saved(state, &account.id, token) {
        return Ok(None);
    }
    let (row, holds) = match receive::swap_row(home, &account.identity) {
        Some(row) => {
            // The user signed in in a chat: that one is judged first.
            if receive::bring_home(home, &row)? {
                state.accounts.invalidate();
                return Ok(None);
            }
            if receive::is_only_in_chat(home, &row)? {
                return Ok(None);
            }
            let holds = receive::login(home, &row)?;
            (row, holds)
        }
        // Known from the user's other computers, never signed in here.
        None => match SwapRow::new(&account.identity) {
            Some(row) => (row, Login::Nothing),
            None => return Ok(None),
        },
    };
    if holds == Login::Token(fingerprint.clone()) {
        return Ok(Some(fingerprint));
    }
    if runs_on_default_login(home, account) {
        return Ok(None);
    }
    // Only a sign-in can be worth keeping: without force Claude Swap replaces one only when it knows
    // that it can never renew again.
    let ended = if holds == Login::SignIn {
        let login = restore::newest_login(home, &row.slot, &row.email).ok();
        login.flatten().as_deref().and_then(restore::lineage)
    } else {
        None
    };
    write_token(
        home,
        db,
        &row,
        &plain,
        holds != Login::SignIn,
        ended.as_deref(),
    )?;
    let Some(row) = receive::swap_row(home, &account.identity) else {
        return Ok(None);
    };
    Ok((receive::login(home, &row)? == Login::Token(fingerprint.clone())).then_some(fingerprint))
}

/// The user can take the token back at any moment. The caller holds [`receive::changing`].
fn is_still_saved(state: &AppState, id: &str, token: &tokens::CoverToken) -> bool {
    tokens::cover_token(&state.paths, id).is_some_and(|now| now.made_at == token.made_at)
}

/// Saves the token as the slot's login, in the place of the sign-in `replaces` ([`write_slot`]).
/// The caller holds [`receive::changing`], as for the next two.
fn write_token(
    home: &std::path::Path,
    db: &Connection,
    row: &SwapRow,
    token: &str,
    force: bool,
    replaces: Option<&str>,
) -> Result<(), DomainStateError> {
    write_slot(home, row, receive::token_login(token), force, replaces)?;
    let Some(replaced) = replaces.map(str::to_string) else {
        return Ok(());
    };
    // Without force Claude Swap may have kept the sign-in.
    if receive::saved(home, row)? == Login::Token(held::fingerprint(token)) {
        note_replaced(db, replaced)?;
    }
    Ok(())
}

/// A token took the place of the sign-in `replaced`, which must never come back as a newer one.
pub(super) fn note_replaced(db: &Connection, replaced: String) -> Result<(), DomainStateError> {
    restore::note_replaced([replaced.clone()]);
    change(db, |saved| {
        saved.replaced.retain(|other| *other != replaced);
        saved.replaced.push(replaced);
        let too_many = saved.replaced.len().saturating_sub(MAX_REPLACED);
        saved.replaced.drain(..too_many);
    })
}

/// Takes the slot's login away. Claude Swap has no "sign out" that keeps the account: `remove`
/// would take it off the list.
///
/// CDXC:Security 2026-12-27 WHY:
/// Claude Swap keeps the login it replaces as the slot's previous copy, and only when the new one
/// differs. Two different empty logins leave no copy of the token there.
fn empty_slot(home: &std::path::Path, row: &SwapRow) -> Result<(), DomainStateError> {
    for step in 0..2 {
        let nothing = json!({ "accessToken": "", "refreshToken": "", "expiresAt": step });
        let login = Map::from_iter([("claudeAiOauth".to_string(), nothing)]);
        write_slot(home, row, login, true, None)?;
    }
    Ok(())
}

/// Saves `login` as the slot's login. `replaces` is the sign-in the caller knows to be there and
/// has locked away, or knows to be over (`restore::lineage`).
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// A sign-in can finish between the caller's look at the slot and this import, in a terminal or in
/// Ghostex's own sign-in window. Claude Swap keeps what it replaced as the slot's previous copy, so
/// a sign-in nobody knew of is found there and goes straight back.
fn write_slot(
    home: &std::path::Path,
    row: &SwapRow,
    login: Map<String, Value>,
    force: bool,
    replaces: Option<&str>,
) -> Result<(), DomainStateError> {
    let previous = || {
        (!row.slot.is_empty())
            .then(|| restore::previous_login(home, &row.slot, &row.email))
            .flatten()
    };
    let before = previous();
    let login = receive::with_the_rest(home, row, login)?;
    import(home, row, login, force)?;
    let Some(replaced) = previous().filter(|after| before.as_ref() != Some(after)) else {
        return Ok(());
    };
    // One whose own last day has passed is nobody's new sign-in.
    if receive::kind(Some(replaced.clone())) != Login::SignIn
        || restore::lineage(&replaced).is_none_or(|lineage| Some(lineage.as_str()) == replaces)
    {
        return Ok(());
    }
    if let Ok(newer) = serde_json::from_str::<Map<String, Value>>(&replaced) {
        import(home, row, newer.clone(), true).or_else(|_| import(home, row, newer, true))?;
    }
    Err(DomainStateError::bad_request(
        "Somebody signed in to this account just now.",
    ))
}

pub(super) fn import(
    home: &std::path::Path,
    row: &SwapRow,
    login: Map<String, Value>,
    force: bool,
) -> Result<(), DomainStateError> {
    let swap = helpers::executable(home, Provider::Claude.helper())
        .ok_or_else(|| DomainStateError::bad_request("Claude Swap isn't installed."))?;
    let mut names = Map::new();
    names.insert("organizationName".into(), json!(row.organization_name));
    names.insert("accountUuid".into(), json!(row.account_uuid));
    let envelope = receive::envelope(&row.email, &row.organization, login, &names);
    let mut arguments = vec!["import", "-"];
    if force {
        arguments.push("--force");
    }
    receive::run_swap(home, &swap, &arguments, envelope.to_string().as_bytes())
        .filter(|said| said.ok)
        .ok_or_else(|| DomainStateError::bad_request("Claude Swap couldn't change the login."))?;
    claude_resets::forget_keychain_reads();
    Ok(())
}

/// The slot holds the token: the account is usable again and its chats go on.
fn take_over(
    state: &AppState,
    db: &Connection,
    account: &SavedAccount,
    token: &tokens::CoverToken,
    fingerprint: String,
) -> Result<(), DomainStateError> {
    let id = &account.id;
    let mut ended_at = Utc::now();
    let mut picked = false;
    LEFT_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
    let wanted = change(db, |saved| {
        saved.bells.remove(id);
        saved.waits.remove(id);
        saved.not_before.remove(id);
        saved.renewal_waits.remove(id);
        let cover = saved.covers.get_mut(id);
        // The user went back or signed in while the token was put there.
        let cover = cover.filter(|cover| matches!(cover.phase, Phase::Checking | Phase::Changing));
        if let Some(cover) = cover {
            picked = cover.phase == Phase::Changing;
            cover.phase = Phase::On;
            cover.since = Utc::now();
            cover.token_sha256 = fingerprint;
            cover.token_made_at = token.made_at.clone();
            cover.token_ends_at = token.ends_at;
            ended_at = cover.sign_in_ended_at;
            return true;
        }
        false
    })?;
    if !wanted {
        return Ok(());
    }
    tokens::change_is_over(&state.paths, id);
    login_works(state, db, id)?;
    if account.selector.is_empty() {
        if let Some(row) = receive::swap_row(&state.paths.home_dir, &account.identity) {
            receive::add_account(state, db, id, &row.slot, &Map::new())?;
        }
    }
    if !silent(id) {
        announce(state, db, account, ended_at);
    }
    crate::audit::record(
        crate::audit::Action::new(
            "accounts.nightCover",
            if picked {
                "Changed a Claude account to its one-year sign-in, as picked in Settings"
            } else {
                "Started a Claude account's one-year sign-in because its normal one ended"
            },
        )
        .target(account.display_name()),
        crate::audit::Actor::Ghostex,
        crate::audit::Outcome::Done,
        None,
    );
    log(state, "nightCoverStarted", id, None);
    start_chats(state, db, id, Start::OnToken)
}

/// The account's login works from now on, so earlier errors say nothing about it.
fn login_works(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    {
        let _gate = state.accounts.mutation_gate();
        let mut registry = store::read(db)?;
        if let Some(account) = registry.accounts.iter_mut().find(|saved| saved.id == *id) {
            account.login_expired_at = None;
            account.login_confirmed_at = Some(Utc::now().to_rfc3339());
        }
        store::write(db, &registry)?;
        epoch::bump(id);
    }
    state.accounts.invalidate();
    state
        .accounts
        .refresh_since(&state.paths.home_dir, Instant::now());
    endpoint::meters_changed(state);
    Ok(())
}

fn announce(state: &AppState, db: &Connection, account: &SavedAccount, ended_at: DateTime<Utc>) {
    let row = NewNotificationFeedRow {
        project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.into(),
        // A click opens the account in Settings › Accounts.
        session_id: account_notification_session_id(&format!(
            "{}{}",
            crate::accounts::sign_in_ends::BELL_SIGN_IN_PREFIX,
            account.id
        )),
        kind: NOTIFICATION_FEED_KIND_CUSTOM,
        title: "Running on the one-year sign-in".to_string(),
        subtitle: format!("Claude · {}", account.display_name()),
        body: format!(
            "The normal sign-in ended {}, so this account's chats use its one-year one. Sign in again in Settings › Accounts to get claude.ai's connectors back.",
            at(ended_at)
        ),
        agent_name: Some(Provider::Claude.id().into()),
        attention_event_id: None,
    };
    if insert_notification_feed_row(db, row).is_ok() {
        broadcast_notification_feed_changed(state);
    }
}

/// "at 3:12 AM", with the day when that wasn't today.
fn at(time: DateTime<Utc>) -> String {
    let time = time.with_timezone(&Local);
    if time.date_naive() == Local::now().date_naive() {
        crate::clock_text::moment(&time, "at {time}")
    } else {
        crate::clock_text::moment(&time, "on %a %-d %b, {time}")
    }
}

/// The sign-in could renew after all, or the user signed in meanwhile.
fn renewed(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    renewed_with_wait(state, db, id, None)
}

/// Like [`renewed`], recording a growing database-persisted wait (`not_before` + `renewal_waits`,
/// `on_default_login = true`) when this account is `~/.claude`'s working default login so a stale
/// `loginRequired` / expired slot reading cannot re-enter `Checking` in a loop across passes or
/// restarts. Non-`~/.claude` slot accounts keep 15.0.0's immediate takeover behavior with no wait.
fn renewed_with_wait(
    state: &AppState,
    db: &Connection,
    id: &str,
    already_waited: Option<DateTime<Utc>>,
) -> Result<(), DomainStateError> {
    change(db, |saved| saved.bells.remove(id))?;
    login_works(state, db, id)?;
    log(state, "nightCoverNotNeeded", id, None);
    start_chats(state, db, id, Start::OnSignIn)?;
    let until = match already_waited {
        Some(until) => Some(until),
        None => {
            let on_default = account(db, id)?
                .is_some_and(|account| runs_on_default_login(&state.paths.home_dir, &account));
            if on_default {
                Some(bump_renewal_wait(db, id, true)?)
            } else {
                None
            }
        }
    };
    change(db, |saved| {
        saved.covers.remove(id);
        if let Some(until) = until {
            saved.not_before.insert(id.to_string(), until);
        }
    })?;
    Ok(())
}

/// `~/.claude` remained signed in as this account after a renewal check (for example over a usage
/// limit or offline), so `put_token` cannot take over. Wake anything stopped (none when checked
/// up front), drop the checking cover, and wait for the growing backoff (lifted immediately if
/// `~/.claude` signs out).
fn defer_default_login(
    state: &AppState,
    db: &Connection,
    id: &str,
    until: DateTime<Utc>,
) -> Result<(), DomainStateError> {
    start_chats(state, db, id, Start::SignedOut)?;
    change(db, |saved| {
        saved.covers.remove(id);
        saved.not_before.insert(id.to_string(), until);
    })?;
    Ok(())
}

/// Nothing proved that the sign-in is over for good: today's card.
fn give_up(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    log(state, "nightCoverGaveUp", id, None);
    start_chats(state, db, id, Start::SignedOut)?;
    change(db, |saved| {
        saved.covers.remove(id);
        saved.not_before.insert(
            id.to_string(),
            Utc::now() + chrono::Duration::minutes(TRY_AGAIN_AFTER_MINUTES),
        );
    })?;
    Ok(())
}

/// Why the chats a check stopped start again.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    OnToken,
    OnSignIn,
    /// The account still needs a sign-in.
    SignedOut,
}

/// Starts every chat the check stopped, and carries on the ones the ended sign-in cut off.
fn start_chats(
    state: &AppState,
    db: &Connection,
    id: &str,
    why: Start,
) -> Result<(), DomainStateError> {
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    let shows = why == Start::OnToken && !silent(id);
    let name = if why == Start::OnToken {
        Some(carry_on::LONG_TOKEN.to_string())
    } else {
        account(db, id)?.map(|account| account.display_name())
    };
    for chat in cover(id).map(|cover| cover.chats).unwrap_or_default() {
        if !chat.stopped && !chat.carries_on {
            continue;
        }
        if let Err(error) = start_chat(state, &repo, &chat, id, why, name.as_deref()) {
            log(
                state,
                "nightCoverChatFailed",
                id,
                Some(error.message.clone()),
            );
            if let Some(row) = repo.get_session(&chat.project_id, &chat.session_id)? {
                recovery::save(state, &repo, &row, attention(&error.message))?;
            }
        }
        change_cover(db, id, |cover| {
            for other in cover.chats.iter_mut().filter(|other| {
                other.project_id == chat.project_id && other.session_id == chat.session_id
            }) {
                other.stopped = false;
                other.carries_on = false;
                other.shows = shows;
            }
        })?;
        crate::server::republish_session_chat(state, &chat.project_id, &chat.session_id);
    }
    Ok(())
}

fn attention(reason: &str) -> Value {
    json!({
        "status": "needsAttention", "trigger": "loginExpired", "attempt": 0,
        "reason": reason, "updatedAt": Utc::now().to_rfc3339(), "signInChecked": true
    })
}

/// A Native chat the check stopped, whose account still needs a sign-in: its new agent has no
/// failed answer to show, so the "is signed out" card comes from here.
pub(crate) fn still_signed_out(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    let recovery = &runtime["accountRecovery"];
    recovery["signInChecked"] == true
        && recovery["status"] == "needsAttention"
        && runtime["accountSlot"]
            .as_str()
            .is_some_and(|slot| store::login_expired(Provider::Claude, slot).is_some())
}

fn start_chat(
    state: &AppState,
    repo: &DomainRepository<'_>,
    chat: &Chat,
    id: &str,
    why: Start,
    name: Option<&str>,
) -> Result<(), DomainStateError> {
    let _gate = state.accounts.mutation_gate();
    let Some(row) = repo.get_session(&chat.project_id, &chat.session_id)? else {
        return Ok(());
    };
    // Closed or switched to another account meanwhile.
    if !matches!(row["lifecycleState"].as_str(), Some("sleeping" | "running"))
        || disabled::current_account(state, &store::read(repo.db)?, &row).as_deref() != Some(id)
    {
        // Reopened later, it must not wait for a check that is over.
        if row["runtimeSettings"]["accountRecovery"]["trigger"] == TRIGGER {
            return recovery::save(state, repo, &row, Value::Null);
        }
        return Ok(());
    }
    let mut runtime = row["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    // Stop was pressed during the check.
    let carries_on = chat.carries_on
        && why != Start::SignedOut
        && row["runtimeSettings"]["accountRecoverySuppressed"] != true;
    if why == Start::SignedOut {
        if row["runtimeSettings"]["accountRecovery"]["trigger"] == TRIGGER {
            runtime.remove("accountRecovery");
        }
    } else {
        // As a switch does: the resumed Claude paints the ended sign-in's error once more.
        let now = Utc::now();
        runtime.remove("accountSuppressedUsageNotice");
        runtime.insert(
            "accountSuppressedUsageNoticeAt".into(),
            json!(now.to_rfc3339()),
        );
        crate::session_chat_notice::suppress_account_usage_notice(
            &chat.project_id,
            &chat.session_id,
            now,
        );
        api_errors::switch_recovery(&mut runtime, None, true);
        if carries_on {
            carry_on::owe(&mut runtime, &row, name, Some(""));
        }
    }
    let row = endpoint::update_session_changes(repo, &row, &runtime, Map::new())?;
    if row["lifecycleState"] == "sleeping" && chat.stopped {
        endpoint::cycle(state, repo, &row, "/api/wakeSession")?;
    } else if carries_on
        && why != Start::SignedOut
        && row["lifecycleState"] == "running"
        && !chat.stopped
    {
        // CDXC:AgentProviders 2026-12-29 WHY:
        // `claude_renews` runs before sleeping chats so healthy idle chats are never disrupted,
        // leaving `chat.stopped == false`. A chat that actually hit "Login expired"
        // (`carries_on == true`) may still hold its dead token in memory until its Claude process
        // restarts, so cycle only that failed chat before carrying on with ".".
        let switch_lock =
            crate::acp::channel::session_switch_lock(&chat.project_id, &chat.session_id);
        if let Ok(_switch_guard) = switch_lock.try_lock_owned() {
            let fresh = repo
                .get_session(&chat.project_id, &chat.session_id)?
                .unwrap_or_else(|| row.clone());
            if fresh["lifecycleState"] == "running"
                && !session_is_busy(state, &fresh, &Utc::now().to_rfc3339())
            {
                change_cover(repo.db, id, |cover| chat_mut(cover, &fresh).stopped = true)?;
                endpoint::cycle(state, repo, &fresh, "/api/sleepSession")?;
                endpoint::cycle(state, repo, &fresh, "/api/wakeSession")?;
            }
        }
    }
    forget_screen(state, &row);
    let row = repo
        .get_session(&chat.project_id, &chat.session_id)?
        .unwrap_or(row);
    if carries_on {
        return continuation::send_again(state, repo, &row);
    }
    if why == Start::SignedOut && chat.carries_on {
        return recovery::save(
            state,
            repo,
            &row,
            attention("Claude is signed out, and its one-year sign-in could not take over. Sign in again on the card or switch this chat to another account."),
        );
    }
    endpoint::publish(state, repo, &row)
}

fn forget_screen(state: &AppState, session: &Value) {
    let (project_id, session_id) = key(session);
    crate::session_chat_options::forget_session_chat_options(state, &project_id, &session_id);
}

/// A cover that runs: finishes starting its chats, takes a newer token, and ends when the user
/// signed in outside Ghostex.
fn keep(
    state: &AppState,
    db: &Connection,
    id: &str,
    cover: &Cover,
    read_slot: bool,
) -> Result<(), DomainStateError> {
    if cover
        .chats
        .iter()
        .any(|chat| chat.stopped || chat.carries_on)
    {
        start_chats(state, db, id, Start::OnToken)?;
    }
    let Some(account) = account(db, id)? else {
        change(db, |saved| saved.covers.remove(id))?;
        return Ok(());
    };
    // Deleted at Claude, for instance after a computer was lost: a sign-in that still works serves
    // the account until the user approves it again. Or the user picked this computer as the one
    // that keeps the normal sign-in.
    let keeps = tokens::here(id).is_some_and(|here| here.uses == Some(TokenUse::Keep));
    if (cover.failed || keeps) && kept::until(id).is_some() {
        change_cover(db, id, |cover| cover.phase = Phase::Returning)?;
        change_over::give_back(state, db, id)?;
        return move_chats(state, db, id, true);
    }
    let home = &state.paths.home_dir;
    let newer = tokens::cover_token(&state.paths, id)
        .filter(|token| token.made_at != cover.token_made_at && may_try(id, token));
    if !read_slot && newer.is_none() {
        return Ok(());
    }
    let holds = {
        let _changing = receive::changing();
        match receive::swap_row(home, &account.identity) {
            Some(row) => Some(receive::login(home, &row)?),
            None => None,
        }
    };
    match holds {
        Some(Login::Token(sha)) if sha == cover.token_sha256 => {
            // `~/.claude` can also hold this very token (`cswap switch`).
            if has_own_sign_in(home, &account) {
                leave_for_sign_in(state, db, id)?;
                return move_chats(state, db, id, true);
            }
            let Some(token) = newer else {
                return Ok(());
            };
            if is_right(state, db, &account, &token)? != Some(true) {
                return Ok(());
            }
            // First: gxserver can stop in between.
            note_earlier(db, id, &cover.token_sha256)?;
            if let Some(fingerprint) = put_token(state, db, &account, &token)? {
                let failed = cover.failed;
                change_cover(db, id, |cover| {
                    cover.token_sha256 = fingerprint;
                    cover.token_made_at = token.made_at.clone();
                    cover.token_ends_at = token.ends_at;
                    cover.failed = false;
                })?;
                if failed {
                    login_works(state, db, id)?;
                }
            }
            Ok(())
        }
        Some(Login::SignIn) => {
            leave_for_sign_in(state, db, id)?;
            move_chats(state, db, id, true)
        }
        // A newer token got there, and gxserver stopped before it was noted.
        Some(Login::Token(sha)) if Some(&sha) == saved_token(state, id).as_ref() => {
            change(db, |saved| saved.covers.remove(id))?;
            change_over::adopt(state, db, id, &sha).map(|_| ())
        }
        Some(Login::Token(sha)) if is_earlier(id, &sha) => {
            if has_own_sign_in(home, &account) {
                leave_for_sign_in(state, db, id)?;
                return move_chats(state, db, id, true);
            }
            let Some(token) = tokens::cover_token(&state.paths, id)
                .filter(|token| token.made_at == cover.token_made_at || may_try(id, token))
            else {
                return Ok(());
            };
            // It waits then, so Claude isn't asked either.
            if runs_on_default_login(home, &account) {
                return Ok(());
            }
            let works = if token.made_at != cover.token_made_at {
                is_right(state, db, &account, &token)?.filter(|right| *right)
            } else if cover.failed {
                // The chats may have failed on the earlier one.
                let organization = account.identity.split_once(':').unwrap_or_default().1;
                crate::cloud_boxes::pasted_token::belongs(state, &token.sealed, organization)
            } else {
                Some(true)
            };
            let Some(works) = works else {
                return Ok(());
            };
            if token.made_at != cover.token_made_at {
                note_earlier(db, id, &cover.token_sha256)?;
            }
            if let Some(fingerprint) = put_token(state, db, &account, &token)? {
                let failed = change(db, |saved| {
                    if works {
                        saved.refused.remove(id);
                    }
                    saved.covers.get_mut(id).is_some_and(|cover| {
                        let failed = cover.failed;
                        cover.token_sha256 = fingerprint;
                        cover.token_made_at = token.made_at.clone();
                        cover.token_ends_at = token.ends_at;
                        cover.failed = !works;
                        failed
                    })
                })?;
                if works && failed {
                    login_works(state, db, id)?;
                }
            }
            Ok(())
        }
        // The account was removed or got another login here.
        Some(Login::Token(_) | Login::Nothing | Login::SignedOut) | None => {
            change(db, |saved| saved.covers.remove(id))?;
            state.accounts.invalidate();
            Ok(())
        }
    }
}

/// The account's saved token, by its SHA-256.
fn saved_token(state: &AppState, id: &str) -> Option<String> {
    let sealed = tokens::sealed_token(&state.paths, id)?;
    let token = crate::vault::unseal(&state.paths, &sealed).ok()?;
    Some(held::fingerprint(&token))
}

/// The account has a normal sign-in again; [`move_chats`] does the rest.
fn leave_for_sign_in(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    left_token(id);
    change_cover(db, id, leave)?;
    login_works(state, db, id)
}

/// Chats started on the token go over to the new sign-in once none of them works: a profile gets
/// the slot's login only when nothing runs on it. Only the pass does this, so no chat is put to
/// sleep twice and started once. `read_slot`: look again at what waits for a Claude outside Ghostex.
fn move_chats(
    state: &AppState,
    db: &Connection,
    id: &str,
    read_slot: bool,
) -> Result<(), DomainStateError> {
    let Some(before) = cover(id).filter(|cover| cover.phase == Phase::Leaving) else {
        return Ok(());
    };
    if before.moved {
        return if read_slot {
            finish_leaving(state, db, id, &before.token_sha256)
        } else {
            Ok(())
        };
    }
    let home = &state.paths.home_dir;
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    let registry = store::read(db)?;
    let running = running_chats(state, &repo, &registry, id)?;
    let owed = before.chats.iter().any(|chat| chat.stopped);
    if !owed && before.again_at.is_some_and(|at| at > Utc::now()) {
        return Ok(());
    }
    let row = receive::slot_of(home, id);
    // While a Claude outside Ghostex runs on the profile, a restarted chat would get the token from
    // there again.
    let outside = row
        .as_ref()
        .is_some_and(|row| restore::claudes_on_profile(home, &row.slot) > running.len());
    if outside || running.iter().any(|(_, busy)| *busy) {
        // Those that sleep already go on meanwhile.
        return if owed {
            wait_again(state, db, id)
        } else {
            Ok(())
        };
    }
    let Some((running, switch_guards)) = lock_idle_chats(state, &repo, &registry, id)? else {
        return if owed {
            wait_again(state, db, id)
        } else {
            Ok(())
        };
    };
    let outside = row
        .as_ref()
        .is_some_and(|row| restore::claudes_on_profile(home, &row.slot) > running.len());
    if outside {
        return if owed {
            wait_again(state, db, id)
        } else {
            Ok(())
        };
    }
    for (session, _) in &running {
        change_cover(db, id, |cover| chat_mut(cover, session).stopped = true)?;
        endpoint::cycle(state, &repo, session, "/api/sleepSession")?;
    }
    drop(switch_guards);
    let sha = &before.token_sha256;
    let settled = match &row {
        // Before the chats start: Claude Swap then deletes a sign-in only their profile has.
        Some(row) => {
            if !restore::wait_until_quiet(home, &row.slot) {
                // The next look starts them, whatever it finds.
                return Ok(());
            }
            let _changing = receive::changing();
            let settled =
                receive::bring_home(home, row).and_then(|_| settle(home, db, id, row, sha));
            // A Claude started there just now, on the token.
            let again = matches!(settled, Ok(false))
                && receive::saved(home, row)? == Login::SignIn
                && receive::on_profile(home, row, sha);
            if again {
                None
            } else {
                Some(settled)
            }
        }
        None => {
            Some(earlier_gone(home, id, None).map(|gone| gone && !receive::on_default(home, sha)))
        }
    };
    match settled {
        None => wait_again(state, db, id),
        Some(Err(error)) => {
            wait_again(state, db, id)?;
            Err(error)
        }
        Some(Ok(gone)) => {
            start_chats(state, db, id, Start::OnSignIn)?;
            if gone {
                return left(state, db, id);
            }
            // Only what the chats don't use still has the token: from now on that is looked after.
            change_cover(db, id, |cover| cover.moved = true)
        }
    }
}

/// The chats go on as they are, and move a little later.
fn wait_again(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    start_chats(state, db, id, Start::OnSignIn)?;
    change_cover(db, id, |cover| {
        cover.again_at = Some(Utc::now() + look_again_after(cover.again_tries));
        cover.again_tries += 1;
    })
}

fn left(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    change(db, |saved| {
        saved.covers.remove(id);
        saved.earlier.remove(id);
    })?;
    log(state, "nightCoverEnded", id, None);
    endpoint::meters_changed(state);
    Ok(())
}

/// The chats run on the sign-in, and the token was still somewhere: in Claude Swap's copy, with a
/// Claude outside Ghostex, or in `~/.claude`.
fn finish_leaving(
    state: &AppState,
    db: &Connection,
    id: &str,
    sha: &str,
) -> Result<(), DomainStateError> {
    let home = &state.paths.home_dir;
    let Some(row) = receive::slot_of(home, id) else {
        return if receive::on_default(home, sha) || !earlier_gone(home, id, None)? {
            Ok(())
        } else {
            left(state, db, id)
        };
    };
    let account = account(db, id)?;
    {
        let _changing = receive::changing();
        receive::bring_home(home, &row)?;
        if !settle(home, db, id, &row, sha)? {
            // Unreadable isn't "none": the next look tells.
            let own = restore::default_login(home);
            if own.is_err()
                || !matches!(receive::login(home, &row)?, Login::Token(holds)
                    if holds == sha || is_earlier(id, &holds))
                || account.is_some_and(|account| has_own_sign_in(home, &account))
            {
                return Ok(());
            }
            // The computer's own sign-in was what the chats ran on, and it is another account's
            // now. The slot's login counts again, which is the token.
            let phase = if tokens::here(id).is_some_and(|here| here.uses.is_some()) {
                Phase::On
            } else if kept::until(id).is_some() {
                Phase::Returning
            } else {
                Phase::Ending
            };
            if phase == Phase::On {
                LEFT_TOKEN
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(id);
            }
            change_cover(db, id, |cover| {
                if cover.phase == Phase::Leaving {
                    cover.phase = phase;
                    cover.since = Utc::now();
                    cover.moved = false;
                }
            })?;
            state.accounts.invalidate();
            return Ok(());
        }
    }
    left(state, db, id)
}

/// After a sign-in came back: true once the token `sha` is nowhere on this computer any more. The
/// older sign-in that was locked away stays until then: `cswap switch` can put a token it doesn't
/// know from `~/.claude` over the account's sign-in. The caller holds [`receive::changing`].
fn settle(
    home: &std::path::Path,
    db: &Connection,
    id: &str,
    row: &SwapRow,
    sha: &str,
) -> Result<bool, DomainStateError> {
    let gone = clear(home, row, sha)? && earlier_gone(home, id, Some(row))?;
    if gone && receive::saved(home, row)? == Login::SignIn {
        kept::forget(db, id);
    }
    Ok(gone)
}

/// Takes the token `sha` out of the places beside the slot's login that Ghostex may change: true
/// once it is nowhere on this computer. The caller holds [`receive::changing`].
pub(super) fn clear(
    home: &std::path::Path,
    row: &SwapRow,
    sha: &str,
) -> Result<bool, DomainStateError> {
    let saved = receive::saved(home, row)?;
    // Claude Swap clears a profile's old login only while it writes the slot and no Claude runs.
    if saved == Login::SignIn
        && receive::on_profile(home, row, sha)
        && restore::claudes_on_profile(home, &row.slot) == 0
    {
        let login = restore::saved_login(home, &row.slot, &row.email)
            .ok()
            .flatten()
            .unwrap_or_default();
        if let Ok(mut again) = serde_json::from_str::<Map<String, Value>>(&login) {
            again.retain(|key, _| matches!(key.as_str(), "claudeAiOauth" | "trustedDeviceToken"));
            write_slot(home, row, again, true, restore::lineage(&login).as_deref())?;
        }
    }
    receive::forget_previous(home, row, sha);
    Ok(saved != Login::Token(sha.to_string())
        && !receive::on_profile(home, row, sha)
        && !receive::on_default(home, sha))
}

/// The user takes the token back, or no longer lets it take over: `forget` notes that, and this
/// computer's slot forgets the token too, if it holds exactly that one. A normal sign-in that was
/// locked away here comes back. False while something here still has it: that goes on by itself.
///
/// CDXC:Security 2026-12-28 WHY:
/// `forget` runs under the lock every change of a slot takes, and each of them looks at the saved
/// token again under it. So a check that read the token before can't put it into the slot after
/// the user was told that it is gone.
pub(super) fn end(
    state: &AppState,
    id: &str,
    forget: impl FnOnce() -> Result<(), String>,
) -> Result<bool, DomainStateError> {
    let home = &state.paths.home_dir;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let was_saved = saved_token(state, id);
    let next = {
        let _changing = receive::changing();
        forget().map_err(DomainStateError::bad_request)?;
        let before = cover(id);
        let sha = before
            .as_ref()
            .map(|cover| cover.token_sha256.clone())
            .filter(|sha| !sha.is_empty())
            .or(was_saved)
            .unwrap_or_default();
        let row = receive::slot_of(home, id);
        let on_default = !sha.is_empty() && receive::on_default(home, &sha)
            || !matches!(earlier_gone(home, id, row.as_ref()), Ok(true));
        let (mut signed_in, mut has_it) = (false, on_default);
        if let Some(row) = row {
            let brought = receive::bring_home(home, &row);
            let holds = receive::login(home, &row);
            let saved = receive::saved(home, &row);
            signed_in = matches!(holds, Ok(Login::SignIn));
            // A login that can't be read now counts as the token, until it can.
            has_it = !sha.is_empty()
                && (brought.is_err()
                    || saved.is_err()
                    || [holds, saved]
                        .into_iter()
                        .flatten()
                        .any(|login| login == Login::Token(sha.clone()))
                    || receive::on_profile(home, &row, &sha)
                    || on_default);
            receive::forget_previous(home, &row, &sha);
        }
        let phase = before.map(|cover| cover.phase);
        let next = match phase {
            // It finds the token gone and gives up.
            Some(Phase::Checking) if !has_it => Some(Phase::Checking),
            _ if signed_in && (has_it || phase.is_some()) => Some(Phase::Leaving),
            _ if kept::until(id).is_some() => Some(Phase::Returning),
            Some(Phase::Leaving) if !has_it => Some(Phase::Leaving),
            // Also from Leaving, where the chats run on the computer's own sign-in: only Ending
            // takes a token out of the slot.
            Some(_) => Some(Phase::Ending),
            None => has_it.then_some(Phase::Ending),
        };
        change(&db, |saved| {
            let Some(phase) = next else {
                return;
            };
            let cover = saved.covers.entry(id.to_string()).or_default();
            if cover.phase != phase {
                cover.since = Utc::now();
                cover.moved = false;
                cover.again_at = None;
                cover.again_tries = 0;
            }
            cover.phase = phase;
            if phase != Phase::Checking {
                cover.token_sha256 = sha;
            }
            if phase == Phase::Ending {
                // The others run already, and stop by themselves.
                cover.chats.retain(|chat| chat.stopped);
            }
        })?;
        next
    };
    // The login at once; the pass sees to the chats.
    let done = match next {
        Some(Phase::Returning) => change_over::give_back(state, &db, id),
        Some(Phase::Leaving) => leave_for_sign_in(state, &db, id),
        Some(Phase::Ending) => take_out(state, id).map(|_| ()),
        _ => Ok(()),
    };
    if let Err(error) = done {
        log(state, "nightCoverFailed", id, Some(error.message));
    }
    wake();
    epoch::bump(id);
    state.accounts.invalidate();
    endpoint::meters_changed(state);
    Ok(!still_has(id))
}

/// Whether a token that was taken back is still in use here, or couldn't be removed yet.
pub(super) fn still_has(id: &str) -> bool {
    tokens::here(id).is_none_or(|here| here.uses.is_none())
        && cover(id).is_some_and(|cover| {
            matches!(
                cover.phase,
                Phase::Ending | Phase::Returning | Phase::Leaving
            )
        })
}

/// [`still_has`] after giving the pass a moment: with no chat on the token it is gone at once.
/// BLOCKING.
pub(super) fn is_gone_soon(id: &str) -> bool {
    let started = Instant::now();
    while still_has(id) {
        if started.elapsed() > Duration::from_secs(4) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

pub(super) fn is_covered(id: &str) -> bool {
    cover(id).is_some()
}

/// What [`take_out`] found.
#[derive(PartialEq)]
enum Out {
    /// A Claude still runs on the token, or the computer's own login is it.
    InUse,
    Gone,
    /// The user signed in in a chat meanwhile.
    SignedIn,
}

/// Takes the ended token out of the slot, and once more when the last Claude on the profile is
/// gone, because Claude Swap clears the profile's copy only then.
fn take_out(state: &AppState, id: &str) -> Result<Out, DomainStateError> {
    let home = &state.paths.home_dir;
    let sha = cover(id).unwrap_or_default().token_sha256;
    let _changing = receive::changing();
    let row = receive::slot_of(home, id);
    // Else it was removed from Claude Swap, and the token with it.
    if let Some(row) = &row {
        receive::bring_home(home, row)?;
        let quiet = restore::claudes_on_profile(home, &row.slot) == 0;
        let holds = receive::login(home, row)?;
        if holds == Login::SignIn {
            return Ok(Out::SignedIn);
        }
        let is_ours = matches!(&holds, Login::Token(holds)
            if *holds == sha || is_earlier(id, holds));
        if is_ours || (quiet && holds == Login::SignedOut) {
            empty_slot(home, row)?;
        }
        if !quiet {
            return Ok(Out::InUse);
        }
    }
    let gone = !receive::on_default(home, &sha) && earlier_gone(home, id, row.as_ref())?;
    Ok(if gone { Out::Gone } else { Out::InUse })
}

fn finish_ending(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    match take_out(state, id)? {
        Out::InUse => {}
        Out::SignedIn => {
            leave_for_sign_in(state, db, id)?;
            return move_chats(state, db, id, true);
        }
        Out::Gone => {
            let has_own = account(db, id)?
                .is_some_and(|account| has_own_sign_in(&state.paths.home_dir, &account));
            let why = if has_own {
                Start::OnSignIn
            } else {
                Start::SignedOut
            };
            start_chats(state, db, id, why)?;
            change(db, |saved| {
                if saved
                    .covers
                    .get(id)
                    .is_some_and(|cover| cover.phase == Phase::Ending)
                {
                    saved.earlier.remove(id);
                    saved.covers.remove(id);
                }
            })?;
        }
    }
    epoch::bump(id);
    state.accounts.invalidate();
    Ok(())
}

/// Says "is signed out" after all where no cover began.
fn ring_held_bells(state: &AppState, db: &Connection) {
    let due: Vec<(String, HeldBell)> = saved()
        .iter()
        .flat_map(|saved| {
            saved
                .bells
                .iter()
                .filter(|(id, bell)| {
                    Utc::now() - bell.at > chrono::Duration::seconds(BELL_HELD_SECONDS)
                        && !saved.covers.contains_key(*id)
                })
                .map(|(id, bell)| (id.clone(), bell.clone()))
        })
        .collect();
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    for (id, bell) in due {
        let still = account(db, &id)
            .ok()
            .flatten()
            .filter(|account| account.login_expired_at.is_some());
        if let (Some(account), Ok(Some(session))) =
            (still, repo.get_session(&bell.project_id, &bell.session_id))
        {
            login_expired::announce(state, db, &session, &account);
        }
        let _ = change(db, |saved| saved.bells.remove(&id));
    }
}

/// The card of a chat that runs on the token, or whose sign-in is being checked.
pub(crate) fn card(project_id: &str, session_id: &str) -> Option<SessionChatTerminalNotice> {
    let (id, cover) = saved().as_ref()?.covers.iter().find_map(|(id, cover)| {
        cover
            .chats
            .iter()
            .any(|chat| {
                chat.project_id == project_id
                    && chat.session_id == session_id
                    && match cover.phase {
                        Phase::Checking => chat.stopped && chat.carries_on,
                        Phase::On => chat.shows,
                        Phase::Leaving | Phase::Ending | Phase::Changing | Phase::Returning => {
                            false
                        }
                    }
            })
            .then(|| (id.clone(), cover.clone()))
    })?;
    let ended = at(cover.sign_in_ended_at);
    let action = |id: &str, label: &str, send: Option<String>| SessionChatTerminalNoticeAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send,
    };
    let (title, detail, actions) = if cover.phase == Phase::Checking {
        (
            "Checking the sign-in",
            format!("Your sign-in ended {ended}. If it can't renew, this chat carries on with the one-year sign-in."),
            Vec::new(),
        )
    } else {
        let sign_in = crate::session_chat_account_sign_in::progress(project_id, session_id);
        let dismiss = action(ACTION_DISMISS, "Dismiss", None);
        let again = |label| {
            action(
                SESSION_CHAT_NOTICE_ACTION_RECONNECT,
                label,
                Some(id.clone()),
            )
        };
        let (detail, actions) = match sign_in {
            Some(None) => (
                "Finish signing in in your browser. The chat then goes back to your sign-in.".to_string(),
                vec![dismiss],
            ),
            // The rest of the reason is advice for Settings, and the log has it.
            Some(Some(error)) => (
                format!(
                    "{}. The chat stays on the one-year sign-in until you sign in again.",
                    error
                        .split(". ")
                        .next()
                        .map(|reason| reason.trim_end_matches('.'))
                        .filter(|reason| !reason.is_empty())
                        .unwrap_or("The sign-in didn't finish")
                ),
                vec![again("Try again"), dismiss],
            ),
            None => (
                format!("Your sign-in ended {ended}. claude.ai connectors are off until you sign in again."),
                vec![again("Sign in again"), dismiss],
            ),
        };
        ("Running on the one-year sign-in", detail, actions)
    };
    let mut notice = SessionChatTerminalNotice::new(
        NOTICE_KIND,
        SessionChatTerminalNoticeSeverity::Info,
        SessionChatTerminalNoticeSource::Watchdog,
        title,
    )
    .with_detail(detail)
    .with_actions(actions)
    .with_input_blocking(false);
    notice.owns_dismiss = true;
    notice.detected_at = cover
        .since
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    Some(notice)
}

/// The card's Dismiss.
pub(crate) async fn answer_dismiss(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let project_id = endpoint::required(params, "projectId")?.to_string();
    let session_id = endpoint::required(params, "sessionId")?.to_string();
    let owned = state.clone();
    tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&owned.paths).map_err(store::error)?;
        change(&db, |saved| {
            for chat in saved
                .covers
                .values_mut()
                .flat_map(|cover| cover.chats.iter_mut())
                .filter(|chat| chat.project_id == project_id && chat.session_id == session_id)
            {
                chat.shows = false;
            }
        })?;
        crate::server::republish_session_chat(&owned, &project_id, &session_id);
        Ok(())
    })
    .await
    .map_err(|_| DomainStateError::bad_request("Could not dismiss this card."))?
}

fn log(state: &AppState, event: &str, account_id: &str, error: Option<String>) {
    recovery::log(
        state,
        if error.is_some() {
            crate::logging::LogLevel::Warn
        } else {
            crate::logging::LogLevel::Info
        },
        event,
        error,
        json!({ "accountId": account_id }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 14.3.0 reads all covers at once and knows four phases: a fifth word would cost the user every
    /// account's cover when they go back a version.
    #[test]
    fn an_older_ghostex_can_read_every_phase() {
        for phase in [
            Phase::Checking,
            Phase::On,
            Phase::Leaving,
            Phase::Ending,
            Phase::Changing,
            Phase::Returning,
        ] {
            let cover = Cover {
                phase,
                token_sha256: "made-up".to_string(),
                ..Cover::default()
            };
            let stored = serde_json::to_value(&cover).unwrap();
            let word = stored["phase"].as_str().unwrap();
            assert!(["checking", "on", "leaving", "ending"].contains(&word));
            assert_eq!(serde_json::from_value::<Cover>(stored).unwrap(), cover);
        }
        let old = json!({ "phase": "on", "tokenSha256": "made-up" });
        let cover: Cover = serde_json::from_value(old).unwrap();
        assert_eq!((cover.phase, cover.moved), (Phase::On, false));
    }

    #[test]
    fn no_slot_with_working_default_login_never_triggers_begin_due() {
        // Case A: synced account with no cswap slot (selector="") that matches working ~/.claude.
        assert!(!should_begin_due(true, false, false, None, true));
        // When ~/.claude signs out or moves to another account, takeover still begins.
        assert!(should_begin_due(true, false, false, None, false));
        // If a chat explicitly reported login expired, checking still begins.
        assert!(should_begin_due(true, true, false, None, true));
        // Case B: a cswap slot with an ended / loginRequired copy still triggers one check.
        assert!(should_begin_due(
            false,
            false,
            false,
            Some("loginRequired"),
            true
        ));
        assert!(should_begin_due(false, false, true, Some("ready"), true));
        // Healthy cswap slot does not trigger.
        assert!(!should_begin_due(false, false, false, Some("ready"), true));
    }

    #[test]
    fn renewal_wait_grows_and_persists_in_sqlite_across_restarts() {
        let now = Utc::now();
        let w1 = next_renewal_wait(None, now, true);
        assert_eq!(w1.tries, 1);
        assert!(w1.on_default_login);
        assert_eq!((w1.until - now).num_minutes(), 5);

        let w2 = next_renewal_wait(Some(&w1), w1.until, true);
        assert_eq!(w2.tries, 2);
        assert_eq!((w2.until - w1.until).num_minutes(), 15);

        let w3 = next_renewal_wait(Some(&w2), w2.until, true);
        assert_eq!(w3.tries, 3);
        assert_eq!((w3.until - w2.until).num_minutes(), 60);

        let w4 = next_renewal_wait(Some(&w3), w3.until, true);
        assert_eq!(w4.tries, 4);
        assert_eq!((w4.until - w3.until).num_minutes(), 240);

        // After a quiet day (more than 24h past `until`), tries reset to 5 minutes.
        let reset = next_renewal_wait(Some(&w4), w4.until + chrono::Duration::hours(25), false);
        assert_eq!(reset.tries, 1);
        assert!(!reset.on_default_login);
        assert_eq!(
            (reset.until - (w4.until + chrono::Duration::hours(25))).num_minutes(),
            5
        );

        // Round-trip through SQLite `metadata` (simulating a gxserver restart).
        let db = Connection::open_in_memory().unwrap();
        db.execute(
            "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL, updatedAt TEXT NOT NULL)",
            [],
        )
        .unwrap();
        let mut stored = Saved::default();
        stored
            .not_before
            .insert("claude-madeup".to_string(), w2.until);
        stored
            .renewal_waits
            .insert("claude-madeup".to_string(), w2.clone());
        let raw = serde_json::to_string(&stored).unwrap();
        db.execute(
            "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3)",
            rusqlite::params![KEY, raw, now.to_rfc3339()],
        )
        .unwrap();
        let reloaded: Saved = serde_json::from_str(
            &db.query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(reloaded.not_before.get("claude-madeup"), Some(&w2.until));
        assert_eq!(reloaded.renewal_waits.get("claude-madeup"), Some(&w2));
        // Older Saved JSON without `renewalWaits` still deserializes cleanly.
        let legacy: Saved = serde_json::from_value(json!({ "covers": {} })).unwrap();
        assert!(legacy.renewal_waits.is_empty());
    }
}
