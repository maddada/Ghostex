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
//! there. At every moment the normal sign-in is in the slot, locked away, or older than one the user
//! made since: a locked away one is forgotten only once Claude Swap's own copy is a sign-in.

use super::super::kept;
use super::*;

/// Claude Swap renews an access key that is about to end while it lists the accounts, which would
/// spend the key that is being locked away. So it does that first.
const KEY_ENDS_SOON: chrono::Duration = chrono::Duration::minutes(15);

/// The accounts that have no replaceable normal sign-in in a Claude Swap slot right now:
/// paused/missing accounts, accounts running on `~/.claude`, or accounts with no slot / signed-out
/// slot. Keeps `is_due` / `next_look` from polling every 15 s when nothing can change over.
///
/// CDXC:AgentProviders 2026-12-29 WHY:
/// `begin` previously returned early on a missing `cswap` slot before inserting into
/// `ON_DEFAULT_LOGIN`, leaving `change_over::any_due()` permanently true and locking
/// `night_cover`'s loop at 15 s (W1457).
static NOT_DUE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn not_due() -> MutexGuard<'static, BTreeSet<String>> {
    NOT_DUE.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn forget_not_due(id: &str) {
    not_due().remove(id);
}

/// The one-year sign-in takes the normal one's place here as soon as the chats are idle.
pub(in super::super) fn is_due(id: &str) -> bool {
    tokens::here(id).is_some_and(|here| here.changes) && !not_due().contains(id)
}

/// Any account that waits for an idle moment. Takes the caller's `saved` guard so `next_look`
/// never re-locks `SAVED`.
pub(super) fn any_due(saved: &Option<Saved>) -> bool {
    tokens::uses_here()
        .iter()
        .any(|id| is_due(id) && !waits_in(saved, id))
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
        not_due().insert(id.to_string());
        return Ok(());
    };
    if runs_on_default_login(home, &account) {
        not_due().insert(id.to_string());
        return Ok(());
    }
    // Signed out, or never signed in here: `begin_due` in night_cover.rs does those.
    let Some(row) = receive::swap_row(home, &account.identity) else {
        not_due().insert(id.to_string());
        return Ok(());
    };
    match receive::login(home, &row)? {
        Login::SignIn => {}
        Login::Token(sha) => {
            not_due().remove(id);
            tokens::change_is_over(&state.paths, id);
            return adopt(state, db, id, &sha).map(|_| ());
        }
        Login::Nothing | Login::SignedOut => {
            not_due().insert(id.to_string());
            return Ok(());
        }
    }
    not_due().remove(id);
    if usable_token(state, id).is_none()
        || waits(id)
        || !crate::agent_data_access::sign_ins_allowed()
    {
        return Ok(());
    }
    let repo = DomainRepository::new(db, &state.metadata.server_id);
    let running = running_chats(state, &repo, &store::read(db)?, id)?;
    if running.iter().any(|(_, busy)| *busy) {
        return Ok(());
    }
    // A Claude started outside Ghostex goes on renewing the login: its chats stay as they are until
    // that one is closed.
    if restore::claudes_on_profile(home, &row.slot) > running.len() {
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

/// The user picked the change, and a normal sign-in is there to lock away.
pub(super) fn can_replace(
    state: &AppState,
    account: &SavedAccount,
) -> Result<bool, DomainStateError> {
    let home = &state.paths.home_dir;
    let picked = tokens::here(&account.id).is_some_and(|here| here.changes);
    if !picked || waits(&account.id) || runs_on_default_login(home, account) {
        return Ok(false);
    }
    match receive::swap_row(home, &account.identity) {
        Some(row) => Ok(receive::login(home, &row)? == Login::SignIn),
        None => Ok(false),
    }
}

/// Whether the last try is too short ago.
fn waits(id: &str) -> bool {
    waits_in(&saved(), id)
}

fn waits_in(saved: &Option<Saved>, id: &str) -> bool {
    let wait = saved.as_ref().and_then(|saved| saved.waits.get(id));
    wait.is_some_and(|wait| wait.until > Utc::now())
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
    let registry = store::read(db)?;
    let running = running_chats(state, &repo, &registry, id)?;
    if running.iter().any(|(_, busy)| *busy) {
        return Ok(false);
    }
    if is_right(state, db, &account, &token)? != Some(true) {
        return Ok(false);
    }
    let Some((running, switch_guards)) = lock_idle_chats(state, &repo, &registry, id)? else {
        return Ok(false);
    };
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
    drop(switch_guards);
    if receive::swap_row(home, &account.identity)
        .is_some_and(|row| !restore::wait_until_quiet(home, &row.slot))
    {
        return Ok(false);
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
        receive::bring_home(home, &row)?;
        match receive::login(home, &row)? {
            Login::Token(sha) if sha == fingerprint => {}
            Login::SignIn => {
                // A Claude started outside Ghostex would go on renewing the login that is locked
                // away, and leave it spent.
                if restore::claudes_on_profile(home, &row.slot) > 0 {
                    return Ok(false);
                }
                let unread =
                    || DomainStateError::bad_request("The account's sign-in couldn't be read.");
                let login = restore::newest_login(home, &row.slot, &row.email)
                    .map_err(|()| unread())?
                    .ok_or_else(unread)?;
                let Some(lineage) = restore::lineage(&login) else {
                    // An API key: it never ends, so nothing has to take its place.
                    tokens::change_is_over(&state.paths, id);
                    return Ok(false);
                };
                kept::put(&state.paths, db, id, &login)?;
                write_token(home, db, &row, &plain, true, Some(&lineage))?;
                // It is locked away now, so no other copy of it stays.
                restore::forget_previous_login(home, &row.slot, &row.email, |login| {
                    restore::lineage(login).as_ref() == Some(&lineage)
                });
            }
            // Locked away already before a restart, or over since: nothing here is worth keeping.
            Login::Token(_) | Login::Nothing | Login::SignedOut => {
                write_token(home, db, &row, &plain, true, None)?;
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
    let back = {
        let _changing = receive::changing();
        put_back(state, db, id)
    };
    let restarts = cover(id).is_some_and(|cover| cover.chats.iter().any(|chat| chat.stopped));
    // They must not sleep for good, whatever went wrong.
    start_chats(state, db, id, Start::OnSignIn)?;
    change(db, |saved| {
        if saved
            .covers
            .get(id)
            .is_some_and(|cover| cover.phase == Phase::Changing)
        {
            saved.covers.remove(id);
            let wait = saved.waits.entry(id.to_string()).or_default();
            wait.until = Utc::now() + look_again_after(wait.tries);
            wait.tries += u32::from(restarts);
        }
    })?;
    // `find_lost` tries it again.
    back.map(|_| ())
}

/// Puts the locked away sign-in into the account's slot, unless a newer one is there: true when the
/// account has a sign-in afterwards. The caller holds [`receive::changing`].
pub(super) fn put_back(
    state: &AppState,
    db: &Connection,
    id: &str,
) -> Result<bool, DomainStateError> {
    let home = &state.paths.home_dir;
    let Some(row) = receive::slot_of(home, id) else {
        return Ok(false);
    };
    receive::bring_home(home, &row)?;
    if receive::login(home, &row)? != Login::SignIn {
        let Some(login) = kept::open(&state.paths, id)? else {
            return Ok(false);
        };
        // Leaves no copy of the token there, as in `take_out`.
        empty_slot(home, &row)?;
        write_slot(home, &row, login, true, None)?;
        if receive::login(home, &row)? != Login::SignIn {
            return Ok(false);
        }
    }
    forget_locked_away(home, db, id, &row)?;
    Ok(true)
}

/// The locked away sign-in isn't needed once Claude Swap's own copy is one again. It stays while
/// `~/.claude` holds the account's token: `cswap switch` can put that over the sign-in.
fn forget_locked_away(
    home: &std::path::Path,
    db: &Connection,
    id: &str,
    row: &SwapRow,
) -> Result<bool, DomainStateError> {
    let is_back = receive::saved(home, row)? == Login::SignIn;
    let tokens = [
        cover(id).map(|cover| cover.token_sha256),
        held::find_any(id).map(|held| held.token_sha256),
    ];
    let on_default = tokens
        .iter()
        .flatten()
        .any(|sha| !sha.is_empty() && receive::on_default(home, sha));
    if is_back && !on_default {
        kept::forget(db, id);
    }
    Ok(is_back)
}

/// The user goes back, or Claude no longer takes the one-year sign-in: the locked away one is this
/// account's login here again at once. Its chats move over as they become idle ([`move_chats`]).
pub(super) fn give_back(
    state: &AppState,
    db: &Connection,
    id: &str,
) -> Result<(), DomainStateError> {
    let (was_away, is_back) = {
        let _changing = receive::changing();
        let home = &state.paths.home_dir;
        let holds = receive::slot_of(home, id).map(|row| receive::login(home, &row));
        let was_away = !matches!(holds, Some(Ok(Login::SignIn)));
        (was_away, put_back(state, db, id)?)
    };
    if !is_back {
        // It ended meanwhile: the account needs a sign-in, as without a locked away one.
        change_cover(db, id, |cover| {
            cover.phase = Phase::Ending;
            cover.since = Utc::now();
        })?;
        return take_out(state, id).map(|_| ());
    }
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

/// The user signed in through Ghostex while the account changed over: the change may have locked
/// away that very sign-in, a moment after it was made.
pub(super) fn look_after_signed_in(state: &AppState, db: &Connection) {
    let ids = std::mem::take(&mut *SIGNED_IN.lock().unwrap_or_else(|e| e.into_inner()));
    for id in ids {
        if let Err(error) = signed_in(state, db, &id) {
            log(state, "yearSignInBackFailed", &id, Some(error.message));
        }
    }
}

fn signed_in(state: &AppState, db: &Connection, id: &str) -> Result<(), DomainStateError> {
    if kept::until(id).is_none() {
        return Ok(());
    }
    let home = &state.paths.home_dir;
    let Some(row) = receive::slot_of(home, id) else {
        return Ok(());
    };
    let _changing = receive::changing();
    receive::bring_home(home, &row)?;
    if forget_locked_away(home, db, id, &row)? {
        return Ok(());
    }
    change(db, |saved| {
        let cover = saved.covers.entry(id.to_string()).or_default();
        cover.phase = Phase::Returning;
        cover.since = Utc::now();
    })
}

/// Accounts this module no longer looks after although it should: gxserver stopped in the middle,
/// an older Ghostex ran here for a while, or the account was removed from Ghostex, which leaves
/// Claude Swap with the sign-in it had.
pub(super) fn find_lost(state: &AppState, db: &Connection) {
    let Ok(registry) = store::read(db) else {
        return;
    };
    let mut ids: BTreeSet<String> = kept::accounts().into_iter().collect();
    ids.extend(tokens::uses_here());
    for id in ids {
        if cover(&id).is_some() || held::find(&id).is_some() {
            continue;
        }
        let account = registry.accounts.iter().find(|account| account.id == id);
        if let Err(error) = look_after(state, db, &id, account) {
            log(state, "yearSignInLostFailed", &id, Some(error.message));
        }
    }
}

fn look_after(
    state: &AppState,
    db: &Connection,
    id: &str,
    account: Option<&SavedAccount>,
) -> Result<(), DomainStateError> {
    let home = &state.paths.home_dir;
    let _changing = receive::changing();
    let Some(row) = receive::slot_of(home, id) else {
        // Removed from Claude Swap too: the user wants none of it here.
        if account.is_none() {
            kept::forget(db, id);
        }
        return Ok(());
    };
    if let (Some(account), Login::Token(sha)) = (account, receive::login(home, &row)?) {
        let is_theirs = tokens::here(id).is_some_and(|here| here.uses.is_some());
        if is_theirs {
            if !account.user_disabled && !runs_on_default_login(home, account) {
                adopt(state, db, id, &sha)?;
            }
            return Ok(());
        }
    }
    if kept::until(id).is_some() {
        put_back(state, db, id)?;
        state.accounts.invalidate();
    }
    Ok(())
}

/// The slot holds the account's one-year sign-in without a cover: it gets one, so newer ones reach
/// the slot and taking it back finds it. False when it is another token.
pub(super) fn adopt(
    state: &AppState,
    db: &Connection,
    id: &str,
    sha: &str,
) -> Result<bool, DomainStateError> {
    let Some(token) = tokens::cover_token(&state.paths, id) else {
        return Ok(false);
    };
    if held::find(id).is_some() || saved_token(state, id).as_deref() != Some(sha) {
        return Ok(false);
    }
    let now = Utc::now();
    change(db, |saved| {
        saved.covers.entry(id.to_string()).or_insert_with(|| Cover {
            phase: Phase::On,
            since: now,
            sign_in_ended_at: now,
            token_sha256: sha.to_string(),
            token_made_at: token.made_at,
            token_ends_at: token.ends_at,
            ..Cover::default()
        });
    })?;
    state.accounts.invalidate();
    Ok(true)
}
