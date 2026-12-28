//! The user picked, in the wizard, that the one-year sign-in takes the place of a normal one that
//! still works. As soon as the account's chats here are idle they sleep, the normal sign-in is
//! locked away (kept.rs), the one-year one goes into the account's slot and the chats start again.
//! Going back does the same the other way round.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User approved this on the page "Claude accounts: sign in once a year, on every computer": the
//! computer they keep the normal sign-in on stays as it is; "Your other computers: the one-year
//! sign-in takes their place", "Running chats go on, and change over when they're idle."
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! An account that is also the computer's own `~/.claude` login doesn't change over: Claude Swap
//! starts plain `claude` on that login whatever its slot holds. There the one-year one waits until
//! the normal one ends, and changes over at once when the user points `~/.claude` elsewhere.
//!
//! Every step is stored before it is taken, so a restart of gxserver in the middle goes on from
//! there, and no step leaves the account without a login that is either in the slot or locked away.

use super::super::kept;
use super::*;
use crate::accounts::restore;

/// After something was in the way that chats don't show, such as a Claude outside Ghostex.
const LOOK_AGAIN_AFTER_MINUTES: i64 = 5;
/// Claude Swap renews an access key that is about to end while it lists the accounts, which would
/// spend the key that is being locked away. So it does that first.
const KEY_ENDS_SOON: chrono::Duration = chrono::Duration::minutes(15);

/// The accounts whose change waits until `~/.claude` is another account's, or its sign-in ends.
static ON_DEFAULT_LOGIN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn on_default_login() -> MutexGuard<'static, BTreeSet<String>> {
    ON_DEFAULT_LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The one-year sign-in takes the normal one's place here as soon as the chats are idle.
pub(in super::super) fn is_due(id: &str) -> bool {
    tokens::here(id).is_some_and(|here| here.changes) && !on_default_login().contains(id)
}

/// Any account that waits for an idle moment.
pub(super) fn any_due() -> bool {
    tokens::uses_here().iter().any(|id| is_due(id))
}

/// Changes every account over that is picked for it and idle now.
pub(super) fn begin_due(state: &AppState, db: &Connection) {
    for id in tokens::uses_here() {
        let picked = tokens::here(&id).is_some_and(|here| here.changes);
        if !picked || cover(&id).is_some() {
            continue;
        }
        if let Err(error) = begin(state, db, &id) {
            log(state, "yearSignInChangeFailed", &id, Some(error.message));
        }
    }
}

fn begin(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    let home = &state.paths.home_dir;
    let Some(account) = account(db, id)?.filter(|account| !account.user_disabled) else {
        return Ok(());
    };
    // Signed out, or never signed in here: `begin_due` in night_cover.rs does those.
    let Some(row) = receive::swap_row(home, &account.identity) else {
        return Ok(());
    };
    match receive::login(home, &row)? {
        Login::SignIn => {}
        Login::Token(_) => {
            tokens::change_is_over(&state.paths, id);
            return Ok(());
        }
        Login::Nothing | Login::SignedOut => return Ok(()),
    }
    if runs_on_default_login(home, &account) {
        on_default_login().insert(id.to_string());
        return Ok(());
    }
    on_default_login().remove(id);
    if usable_token(state, id).is_none() || !crate::agent_data_access::sign_ins_allowed() {
        return Ok(());
    }
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    let running = running_chats(state, &repo, &store::read(db)?, id)?;
    if running.iter().any(|(_, busy)| *busy) {
        return Ok(());
    }
    let now = Utc::now();
    change(db, |saved| {
        saved.covers.entry(id.to_string()).or_insert_with(|| Cover {
            phase: Phase::Changing,
            since: now,
            sign_in_ended_at: now,
            ..Cover::default()
        });
    })?;
    go_on(state, db, id)
}

/// Whether the change is still wanted: the user can go back while it runs.
fn still_changing(id: &str) -> bool {
    cover(id).is_some_and(|cover| cover.phase == Phase::Changing)
}

/// Does the change, or what is left of it after a restart of gxserver.
pub(super) fn go_on(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    match replace(state, db, id) {
        Ok(true) => Ok(()),
        Ok(false) => stay(state, db, id),
        Err(error) => {
            log(state, "yearSignInChangeFailed", id, Some(error.message));
            stay(state, db, id)
        }
    }
}

/// Puts the one-year sign-in into the slot: false when it has to wait.
fn replace(state: &AppState, db: &Connection, id: &str) -> Result<bool, DomainStateError> {
    let home = &state.paths.home_dir;
    let Some(account) = account(db, id)?.filter(|account| !account.user_disabled) else {
        return Ok(false);
    };
    let Some(token) = usable_token(state, id) else {
        return Ok(false);
    };
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    let running = running_chats(state, &repo, &store::read(db)?, id)?;
    if running.iter().any(|(_, busy)| *busy) {
        return Ok(false);
    }
    for (session, _) in &running {
        // Stored first, so it is started again whatever happens next.
        let stored = change(db, |saved| {
            let cover = saved.covers.get_mut(id);
            cover
                .filter(|cover| cover.phase == Phase::Changing)
                .map(|cover| chat_mut(cover, session).stopped = true)
                .is_some()
        })?;
        if !stored {
            return Ok(true);
        }
        endpoint::cycle(state, &repo, session, "/api/sleepSession")?;
        forget_screen(state, session);
    }
    renew_first(state, home, &account)?;
    let plain = crate::vault::unseal(&state.paths, &token.sealed)
        .map_err(|_| DomainStateError::bad_request("This computer can't open the saved token."))?;
    let fingerprint = held::fingerprint(&plain);
    {
        let _changing = receive::changing();
        if !still_changing(id) {
            return Ok(true);
        }
        if !is_still_saved(state, id, &token) {
            return Ok(false);
        }
        let Some(row) = receive::swap_row(home, &account.identity) else {
            return Ok(false);
        };
        match receive::login(home, &row)? {
            Login::Token(sha) if sha == fingerprint => {}
            Login::SignIn => {
                // A Claude started outside Ghostex would go on renewing the login that is locked
                // away, and leave it spent.
                if restore::slot_profile_live(home, &row.slot) {
                    return Ok(false);
                }
                let unread =
                    || DomainStateError::bad_request("The account's sign-in couldn't be read.");
                let login = restore::newest_login(home, &row.slot, &row.email)
                    .map_err(|()| unread())?
                    .ok_or_else(unread)?;
                kept::put(&state.paths, db, id, &login)?;
                write_token(home, &row, &plain, true)?;
            }
            // Locked away already before a restart, or over since: nothing here is worth keeping.
            Login::Token(_) | Login::Nothing | Login::SignedOut => {
                write_token(home, &row, &plain, true)?;
            }
        }
        if receive::login(home, &row)? != Login::Token(fingerprint.clone()) {
            return Ok(false);
        }
    }
    take_over(state, db, &account, &token, fingerprint)?;
    Ok(true)
}

/// Has Claude Swap renew an access key that is about to end.
fn renew_first(
    state: &AppState,
    home: &std::path::Path,
    account: &SavedAccount,
) -> Result<(), DomainStateError> {
    let ends_soon = receive::swap_row(home, &account.identity)
        .and_then(|row| {
            restore::newest_login(home, &row.slot, &row.email)
                .ok()
                .flatten()
        })
        .and_then(|login| serde_json::from_str::<Value>(&login).ok())
        .and_then(|login| login["claudeAiOauth"]["expiresAt"].as_f64())
        .and_then(|at| DateTime::from_timestamp_millis(at as i64))
        .is_some_and(|at| at <= Utc::now() + KEY_ENDS_SOON);
    if ends_soon {
        state
            .accounts
            .refresh_since(&state.paths.home_dir, Instant::now());
        claude_resets::forget_keychain_reads();
    }
    Ok(())
}

/// The normal sign-in stays for now: its chats start again on it.
fn stay(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    // The slot may have been left without a login by a write that broke off.
    {
        let _changing = receive::changing();
        if put_back(state, id)? {
            kept::forget(db, id);
        }
    }
    start_chats(state, db, id, Start::OnSignIn)?;
    change(db, |saved| {
        if saved
            .covers
            .get(id)
            .is_some_and(|cover| cover.phase == Phase::Changing)
        {
            saved.covers.remove(id);
            saved.not_before.insert(
                id.to_string(),
                Utc::now() + chrono::Duration::minutes(LOOK_AGAIN_AFTER_MINUTES),
            );
        }
    })?;
    Ok(())
}

/// Puts the locked away sign-in into the account's slot, unless a sign-in is there: true when one
/// is there afterwards. The caller holds [`receive::changing`].
fn put_back(state: &AppState, id: &str) -> Result<bool, DomainStateError> {
    let home = &state.paths.home_dir;
    let Some(row) = receive::slot_of(home, id) else {
        return Ok(false);
    };
    if receive::login(home, &row)? == Login::SignIn {
        return Ok(true);
    }
    let Some(login) = kept::open(&state.paths, id) else {
        return Ok(false);
    };
    // Leaves no copy of the token there, as in `finish_ending`.
    empty_slot(home, &row)?;
    write_slot(home, &row, login, true)?;
    Ok(receive::login(home, &row)? == Login::SignIn)
}

/// The user goes back, or Claude no longer takes the one-year sign-in: the locked away one is this
/// account's login here again, and its chats move over as they become idle.
pub(super) fn give_back(
    state: &AppState,
    db: &Connection,
    id: &str,
) -> Result<(), DomainStateError> {
    let was_away = kept::until(id).is_some();
    let is_back = {
        let _changing = receive::changing();
        put_back(state, id)?
    };
    if !is_back {
        // It ended meanwhile: the account needs a sign-in, as without a locked away one.
        change_cover(db, id, |cover| {
            cover.phase = Phase::Ending;
            cover.since = Utc::now();
        })?;
        return Ok(());
    }
    kept::forget(db, id);
    if was_away {
        crate::audit::record(
            crate::audit::Action::new(
                "accounts.yearSignIn",
                "Put a Claude account's earlier normal sign-in back",
            )
            .target(account(db, id)?.map_or_else(String::new, |found| found.display_name())),
            crate::audit::Actor::Ghostex,
            crate::audit::Outcome::Done,
            None,
        );
    }
    leave_for_sign_in(state, db, id)
}
