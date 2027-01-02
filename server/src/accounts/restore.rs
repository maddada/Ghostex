//! CDXC:AgentProviders 2026-11-01 DECISION:
//! User: "Yes, build it" (automatic account restore). When a saved Claude account reads Needs sign-in or has no saved login, but this computer still holds a working copy of that login, Ghostex puts it back on its own instead of failing the session: once when the accounts list reads the account that way, and once before a start, wake, resume or account switch would run on it. Never in a loop: a copy that was put back and still reads signed out is not tried again, and the account keeps its usual message plus one sentence saying whether a copy existed.
//! CDXC:AgentProviders 2026-11-01 WHY:
//! A cswap slot keeps two copies of its login: the saved copy (the `claude-swap` Keychain item cswap calls the backup) and the slot's session profile (`sessions/<N>-<email>`), where `cswap run <N>` starts Claude. Claude refreshes the profile's copy and nothing writes it back while the profile is marked stale, so on 2026-11-01 account 4's saved copy was a spent generation cswap had quarantined ("relogin_required"), while its quiet profile held a newer, working login; the next `cswap run 4` would have deleted that login and re-seeded the profile from the dead copy. The stale mark came from `cswap switch` (each switch backs the default login up into the slot it leaves and marks that slot's live profile stale), which is why Ghostex never switches the default login to restore an account: that touches every other account's sessions. It saves the profile's login into the slot instead, with cswap's own `add` reading the credential straight from the profile (`CLAUDE_SECURESTORAGE_CONFIG_DIR`) and the identity from a temporary copy of its `.claude.json` (cswap refuses `add` with `CLAUDE_CONFIG_DIR` inside its sessions folder). That clears cswap's quarantine and stale mark, and the next `cswap run` seeds the profile's `.credentials.json` from the restored copy. Ghostex reads each copy only to compare which generation it is (a hash of its refresh token) and when it expires; it never prints, logs or writes a token.
//! SEE-ALSO: server/src/accounts/default_login.rs (starts, and routing a dead default login into the slot's profile), server/src/accounts/helpers.rs (the accounts list), server/src/accounts/wake_account.rs (a wake moves off a Needs sign-in account only when nothing could be restored), server/src/ghostex_cli/account_login.rs (the same `cswap add` from a temporary profile after a browser sign-in).
use super::{claude_resets::ClaudeSlot, model::Provider};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// One generation of a Claude login: which refresh-token lineage it is (a hash, never the token)
/// and when its access token expires. Every refresh issues a token that expires later than the
/// last, so the later `expires_at` is the newer generation (cswap orders them the same way).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Generation {
    fingerprint: String,
    expires_at: i64,
}

impl Generation {
    fn read(credentials: &str) -> Option<Self> {
        use sha2::{Digest, Sha256};
        let value: Value = serde_json::from_str(credentials).ok()?;
        let oauth = value.get("claudeAiOauth")?;
        oauth["accessToken"].as_str().filter(|t| !t.is_empty())?;
        let lineage = oauth["refreshToken"].as_str().unwrap_or(credentials);
        Some(Self {
            fingerprint: hex::encode(Sha256::digest(lineage.as_bytes())),
            // Claude writes whole milliseconds, a token refreshed through cswap carries a fraction.
            expires_at: oauth["expiresAt"].as_f64().unwrap_or(0.0) as i64,
        })
    }

    fn newer_than(&self, other: Option<&Generation>) -> bool {
        other.is_none_or(|other| {
            other.fingerprint != self.fingerprint && self.expires_at > other.expires_at
        })
    }
}

/// What this computer holds for one slot whose account reads Needs sign-in.
#[derive(Debug, Default)]
pub(super) struct SlotState {
    /// The saved copy, `None` when cswap holds none.
    backup: Option<Generation>,
    /// The Keychain answered neither the copy nor "no such item" (locked, timed out).
    unreadable: bool,
    /// The login in the slot's session profile.
    profile: Option<Generation>,
    /// The profile's `.claude.json` names the slot's own account.
    profile_is_account: bool,
    /// A Claude is running on the profile, or one of its records could not be read.
    profile_live: bool,
    /// This profile login was already put back once.
    tried: bool,
    /// The saved copy is a login Ghostex put back.
    restored_backup: bool,
}

/// What a restore does, or why it cannot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Plan {
    /// The slot's profile holds a newer login of this account than the saved copy: save it.
    SaveProfileLogin,
    /// The login was put back and the account reads ready again.
    Restored,
    /// A newer login is in the profile, but a Claude is running on it; tried once it stops.
    ProfileBusy,
    /// The newer login was put back before and the account still reads signed out.
    AlreadyTried,
    /// There is no copy of this login on this computer.
    NoSavedLogin,
    /// The saved copy is the only one and it is signed out.
    SavedLoginSignedOut,
    /// The Keychain could not be read, so nothing is decided.
    Unknown,
}

/// The restore for a slot that reads Needs sign-in.
pub(super) fn plan(state: &SlotState) -> Plan {
    if state.unreadable {
        return Plan::Unknown;
    }
    match &state.profile {
        Some(profile) if state.profile_is_account && profile.newer_than(state.backup.as_ref()) => {
            if state.tried {
                Plan::AlreadyTried
            } else if state.profile_live {
                Plan::ProfileBusy
            } else {
                Plan::SaveProfileLogin
            }
        }
        _ if state.backup.is_none() => Plan::NoSavedLogin,
        _ if state.restored_backup => Plan::AlreadyTried,
        _ => Plan::SavedLoginSignedOut,
    }
}

/// Whether a start on the default login, which names this slot's account and reads signed out to
/// cswap, should run in the slot's own profile instead: the saved copy is a newer generation than
/// the default login's (or the default login holds none), so the profile seeded from it works.
pub(super) fn saved_copy_ahead_of_default(
    backup: Option<&Generation>,
    default: Option<&Generation>,
) -> bool {
    backup.is_some_and(|backup| backup.newer_than(default))
}

/// The sentence a Needs sign-in account adds to its notice once a restore was looked for.
pub(super) fn notice(plan: Plan) -> Option<&'static str> {
    Some(match plan {
        Plan::NoSavedLogin => "Ghostex found no copy of this login on this computer to restore.",
        Plan::SavedLoginSignedOut => {
            "Ghostex found only the saved copy of this login, and it is signed out too."
        }
        Plan::AlreadyTried => {
            "Ghostex restored the newer copy of this login it found, and that one is signed out too."
        }
        Plan::ProfileBusy => {
            "A newer copy of this login is in use by a running Claude; Ghostex restores it once that Claude stops."
        }
        Plan::SaveProfileLogin | Plan::Restored | Plan::Unknown => return None,
    })
}

/// Profile logins already put back, by slot and generation, so none is tried twice.
static TRIED: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(Default::default);
/// The last plan per slot and when it was made, so a burst of starts and list reads checks once.
static LAST: LazyLock<Mutex<HashMap<String, (Instant, Plan)>>> = LazyLock::new(Default::default);
const RECHECK_AFTER: Duration = Duration::from_secs(60);

/// The last restore plan for a slot, for its notice.
pub(super) fn last_plan(selector: &str) -> Option<Plan> {
    LAST.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(selector)
        .map(|(_, plan)| *plan)
}

/// Restores slot `selector` when the accounts snapshot reads it Needs sign-in, before a session
/// starts, wakes, resumes or switches onto it. True when its login was put back.
pub(crate) fn before_start(home: &Path, selector: &str) -> bool {
    if rescue(home, selector, Duration::from_secs(10)) == Rescue::Saved {
        super::runtime::invalidate_snapshot();
        return true;
    }
    let snapshot = super::runtime::current_snapshot();
    let needs_sign_in = snapshot.accounts.iter().any(|account| {
        account.provider == Provider::Claude
            && account.selector == selector
            && account.status == "loginRequired"
    });
    if !needs_sign_in || super::store::user_disabled(Provider::Claude, selector) {
        return false;
    }
    let restored = attempt(home, selector) == Plan::Restored;
    if restored {
        super::runtime::invalidate_snapshot();
    }
    restored
}

/// Restores every slot `cswap list --json` reads signed out (`relogin_required`, `no_credentials`)
/// that is not the default login (default_login.rs routes that one). True when any login was put
/// back, so the caller lists again.
pub(super) fn heal_listed(home: &Path, data: &Value) -> bool {
    let Some(rows) = data["accounts"].as_array() else {
        return false;
    };
    let mut restored = false;
    for row in rows {
        let Some(number) = row["number"].as_u64().map(|n| n.to_string()) else {
            continue;
        };
        let signed_out = matches!(
            row["usageStatus"].as_str(),
            Some("relogin_required" | "no_credentials")
        );
        if !signed_out
            || row["active"] == true
            || super::store::user_disabled(Provider::Claude, &number)
        {
            continue;
        }
        restored |= attempt(home, &number) == Plan::Restored;
    }
    restored
}

/// Whether the default login names slot `selector`'s account, cswap reads that login signed out
/// (the snapshot says Needs sign-in), and the slot's saved copy is newer than it.
pub(super) fn default_login_behind_saved_copy(home: &Path, slot: &ClaudeSlot) -> bool {
    let needs_sign_in = super::runtime::current_snapshot()
        .accounts
        .iter()
        .any(|account| {
            account.provider == Provider::Claude
                && account.selector == slot.selector()
                && account.status == "loginRequired"
        });
    needs_sign_in && saved_copy_newer_than_default(home, slot)
}

/// The slot's saved copy is a newer generation than the default login's.
pub(super) fn saved_copy_newer_than_default(home: &Path, slot: &ClaudeSlot) -> bool {
    if !crate::agent_data_access::sign_ins_allowed() {
        return false;
    }
    let Ok(backup) = saved_copy(home, slot) else {
        return false;
    };
    let Ok(default) = profile_login(
        &ghostex_paths::agent_homes::claude_default_home(&home),
        Some("Claude Code-credentials"),
    ) else {
        return false;
    };
    saved_copy_ahead_of_default(backup.as_ref(), default.as_ref())
}

fn attempt(home: &Path, selector: &str) -> Plan {
    // Don't allow on Settings › Accounts: no login is read or put back (agent_data_access.rs).
    if !crate::agent_data_access::sign_ins_allowed() {
        return Plan::Unknown;
    }
    // The slot holds the account's long-lasting token because its sign-in is over, and every
    // sign-in reads newer than a token, which carries no end (long_token/night_cover.rs).
    if ClaudeSlot::read(home, selector).is_ok_and(|slot| {
        super::long_token::night_cover::owns_slot(&super::endpoint::id_of(
            Provider::Claude,
            &slot.identity(),
        ))
    }) {
        return Plan::Unknown;
    }
    {
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, plan)) = last.get(selector) {
            if at.elapsed() < RECHECK_AFTER {
                return *plan;
            }
        }
    }
    let plan = ClaudeSlot::read(home, selector)
        .map(|slot| restore(home, &slot))
        .unwrap_or(Plan::Unknown);
    LAST.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(selector.to_string(), (Instant::now(), plan));
    plan
}

fn restore(home: &Path, slot: &ClaudeSlot) -> Plan {
    let state = read_state(home, slot);
    let plan = plan(&state);
    if plan != Plan::SaveProfileLogin {
        return plan;
    }
    // A save replaces the slot's saved login, so it is decided on fresh reads, never kept ones.
    super::claude_resets::forget_keychain_reads();
    let state = read_state(home, slot);
    let plan = self::plan(&state);
    if plan != Plan::SaveProfileLogin {
        return plan;
    }
    if let Some(profile) = &state.profile {
        // Recorded before the save, so a failed or still-signed-out login is never tried again.
        TRIED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((slot.selector().to_string(), profile.fingerprint.clone()));
    }
    let saved = save_profile_login(home, slot);
    // cswap rewrote the slot's Keychain items (or may have, on a failure).
    super::claude_resets::forget_keychain_reads();
    if saved {
        Plan::Restored
    } else {
        Plan::AlreadyTried
    }
}

fn read_state(home: &Path, slot: &ClaudeSlot) -> SlotState {
    let session = PathBuf::from(slot.session_dir());
    let backup = saved_copy(home, slot);
    let profile = profile_login(&session, None);
    let profile_generation = profile.as_ref().ok().cloned().flatten();
    let tried_login = |generation: Option<&Generation>| {
        generation.is_some_and(|generation| {
            TRIED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&(slot.selector().to_string(), generation.fingerprint.clone()))
        })
    };
    let tried = tried_login(profile_generation.as_ref());
    let restored_backup = tried_login(backup.as_ref().ok().and_then(Option::as_ref));
    SlotState {
        unreadable: backup.is_err() || profile.is_err(),
        backup: backup.ok().flatten(),
        profile: profile_generation,
        profile_is_account: profile_names_account(&session, slot),
        profile_live: profile_live(&session),
        tried,
        restored_backup,
    }
}

/// cswap's saved copy of the slot's login: its file store first, then the Keychain.
fn saved_copy(home: &Path, slot: &ClaudeSlot) -> Result<Option<Generation>, ()> {
    // Only recovery can replace a damaged backup with a known newer profile.
    // A locked Keychain or inaccessible file must still stop the recovery.
    match slot_backup(
        &super::claude_resets::swap_root(home),
        slot.selector(),
        slot.email(),
    ) {
        Ok(login) => Ok(login.as_deref().and_then(Generation::read)),
        Err(BackupError::Damaged) => Ok(None),
        Err(BackupError::Unavailable) => Err(()),
    }
}

/// The credentials text of cswap's saved copy for `selector`, filed under `email`.
pub(super) fn saved_login(home: &Path, selector: &str, email: &str) -> Result<Option<String>, ()> {
    saved_login_in_root(&super::claude_resets::swap_root(home), selector, email)
}

pub(super) fn saved_login_in_root(
    root: &Path,
    selector: &str,
    email: &str,
) -> Result<Option<String>, ()> {
    slot_backup(root, selector, email).map_err(|_| ())
}

#[derive(Debug, PartialEq, Eq)]
enum BackupError {
    Damaged,
    Unavailable,
}

fn slot_backup(root: &Path, selector: &str, email: &str) -> Result<Option<String>, BackupError> {
    let file = root.join(format!("credentials/.creds-{selector}-{email}.enc"));
    read_backup(&file, || {
        keychain("claude-swap", &format!("account-{selector}-{email}"))
    })
}

/// Claude Swap 1.9 can store large logins on disk even on macOS. A valid file wins over a
/// possibly stale Keychain item. Only a missing file and a missing item mean an empty slot:
/// a damaged or inaccessible login must never authorize a forced import.
fn read_backup(
    file: &Path,
    fallback: impl FnOnce() -> Result<Option<String>, ()>,
) -> Result<Option<String>, BackupError> {
    let keychain = || fallback().map_err(|()| BackupError::Unavailable);
    match std::fs::read(file) {
        Ok(bytes) => match decode_vault(&bytes).filter(|text| !text.is_empty()) {
            Some(text) => Ok(Some(text)),
            None => keychain()?
                .filter(|text| !text.is_empty())
                .map(Some)
                .ok_or(BackupError::Damaged),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => keychain(),
        Err(_) => Err(BackupError::Unavailable),
    }
}

fn vault_file(home: &Path, selector: &str, email: &str) -> PathBuf {
    super::claude_resets::swap_root(home).join(format!("credentials/.creds-{selector}-{email}.enc"))
}

pub(super) fn read_vault(file: &Path) -> Option<String> {
    decode_vault(&std::fs::read(file).ok()?)
}

fn decode_vault(bytes: &[u8]) -> Option<String> {
    use base64::Engine;
    let text = std::str::from_utf8(bytes).ok()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// The newest generation of the slot's login: cswap's saved copy, or its session profile's, which
/// Claude renews, a `/login` typed in a chat replaces, and nothing copies back. The credentials
/// text, for long_token/ only.
pub(super) fn newest_login(home: &Path, selector: &str, email: &str) -> Result<Option<String>, ()> {
    let saved = saved_login(home, selector, email)?;
    // cswap gives an account without an organization no profile that could be told apart.
    let Ok(slot) = ClaudeSlot::read(home, selector) else {
        return Ok(saved);
    };
    let Some(profile) = profile_of(&slot)? else {
        return Ok(saved);
    };
    // Something without a refresh token took the login's place while a Claude ran on the profile:
    // what the profile still has is what was replaced, or a sign-in made there since.
    let renews = saved
        .as_deref()
        .is_some_and(|saved| lineage(saved).is_some());
    if !renews
        && saved.is_some()
        && profile_is_stale(Path::new(&slot.session_dir()))
        && !is_new_sign_in(&profile)
    {
        return Ok(saved);
    }
    let newer = Generation::read(&profile).is_some_and(|profile| {
        profile.newer_than(saved.as_deref().and_then(Generation::read).as_ref())
    });
    Ok(if newer { Some(profile) } else { saved })
}

/// Which sign-in these credentials are: `None` for what Claude can't renew, such as a one-year
/// token, an API key or a login without content.
pub(super) fn lineage(credentials: &str) -> Option<String> {
    let value: Value = serde_json::from_str(credentials).ok()?;
    value["claudeAiOauth"]["refreshToken"]
        .as_str()
        .filter(|token| !token.is_empty())?;
    Some(Generation::read(credentials)?.fingerprint)
}

/// Whether `credentials` holds no Claude login at all (blank, or a JSON object whose
/// `claudeAiOauth` is absent or has neither an access token nor a refresh token, as Claude leaves
/// after a sign-out or refused renewal). Returns `false` for live sign-ins, one-year tokens, API
/// keys, and anything unreadable.
pub(super) fn is_empty_login(credentials: &str) -> bool {
    let trimmed = credentials.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) else {
        return false;
    };
    match map.get("claudeAiOauth") {
        None | Some(Value::Null) => true,
        Some(Value::Object(oauth)) => {
            let has = |key: &str| {
                oauth
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|token| !token.trim().is_empty())
            };
            !has("accessToken") && !has("refreshToken")
        }
        Some(_) => false,
    }
}

/// A sign-in of an account as Claude last renewed it, without its keys.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SignIn {
    lineage: String,
    renewed: i64,
    ends_at: Option<i64>,
}

impl SignIn {
    /// `None` for what [`lineage`] says none of.
    pub(super) fn read(login: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(login).ok()?;
        Some(Self {
            lineage: lineage(login)?,
            renewed: Generation::read(login)?.expires_at,
            ends_at: value["claudeAiOauth"]["refreshTokenExpiresAt"].as_i64(),
        })
    }

    /// Whether both hold the same key, which only one account can have.
    pub(super) fn has_key_of(&self, other: &Self) -> bool {
        self.lineage == other.lineage
    }

    /// Whether this is `made`, or that one as Claude renewed it since: a renewal is newer, has
    /// another [`lineage`], and ends when the sign-in did, give or take the answer's delay.
    pub(super) fn is(&self, made: &Self) -> bool {
        const RENEWAL_MOVES_END_MS: u64 = 10 * 60 * 1000;
        self.has_key_of(made)
            || self.renewed > made.renewed
                && self
                    .ends_at
                    .zip(made.ends_at)
                    .is_some_and(|(a, b)| a.abs_diff(b) < RENEWAL_MOVES_END_MS)
    }
}

/// The sign-ins a one-year token took the place of, by [`lineage`] (kept by night_cover.rs).
static REPLACED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub(super) fn note_replaced(lineages: impl IntoIterator<Item = String>) {
    REPLACED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(lineages);
}

/// A sign-in in a profile whose slot got something else, made there since. Its access key says
/// nothing: that one ends after hours without use, and Claude then renews it.
pub(super) fn is_new_sign_in(profile: &str) -> bool {
    let value: Value = serde_json::from_str(profile).unwrap_or_default();
    let is_over = value["claudeAiOauth"]["refreshTokenExpiresAt"]
        .as_i64()
        .is_some_and(|at| at <= chrono::Utc::now().timestamp_millis());
    !is_over
        && lineage(profile).is_some_and(|lineage| {
            !REPLACED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&lineage)
        })
}

/// Whether the account's newest sign-in is only in its session profile. [`bring_home`] saves it
/// into the slot as soon as no Claude runs there.
pub(super) fn is_only_in_profile(home: &Path, selector: &str, email: &str) -> Result<bool, ()> {
    super::claude_resets::forget_keychain_reads();
    let newest = newest_login(home, selector, email)?;
    Ok(newest
        .as_deref()
        .is_some_and(|newest| lineage(newest).is_some())
        && newest != saved_login(home, selector, email)?)
}

/// The credentials in slot `selector`'s session profile, whoever's they are.
pub(super) fn profile_credentials(home: &Path, selector: &str) -> Result<Option<String>, ()> {
    match ClaudeSlot::read(home, selector) {
        Ok(slot) => profile_text(Path::new(&slot.session_dir()), None),
        Err(_) => Ok(None),
    }
}

/// Saves a sign-in that only the slot's session profile has into the slot, as [`restore`] does:
/// true when it did. A Claude that runs on the profile goes on renewing it, so that waits.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// `cswap import` looks at the slot's saved copy only and then deletes the profile's login, or has
/// the next `cswap run` delete it. A `/login` typed in a chat is only in the profile, so without
/// this a one-year token went over a sign-in the user had just made.
pub(super) fn bring_home(home: &Path, selector: &str, email: &str) -> Result<bool, ()> {
    if !is_only_in_profile(home, selector, email)? || claudes_on_profile(home, selector) > 0 {
        return Ok(false);
    }
    let slot = ClaudeSlot::read(home, selector).map_err(|_| ())?;
    let saved = save_profile_login(home, &slot);
    super::claude_resets::forget_keychain_reads();
    saved.then_some(true).ok_or(())
}

/// What [`rescue`] did.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rescue {
    NotNeeded,
    Saved,
    /// There is such a sign-in, and it couldn't be saved now.
    Waits,
}

/// A chat is about to start on a slot that got a token, or nothing, while the user signed in to
/// the account in a chat there: cswap would delete that sign-in now, so it is saved first. Waits up
/// to `wait` for a login that is being changed, and only when there is something to save.
pub(super) fn rescue(home: &Path, selector: &str, wait: Duration) -> Rescue {
    let Ok(slot) = ClaudeSlot::read(home, selector) else {
        return Rescue::NotNeeded;
    };
    let needed = || {
        let renews = saved_login(home, selector, slot.email())
            .is_ok_and(|saved| saved.is_none_or(|saved| lineage(&saved).is_some()));
        profile_is_stale(Path::new(&slot.session_dir()))
            && !renews
            && is_only_in_profile(home, selector, slot.email()) == Ok(true)
            && claudes_on_profile(home, selector) == 0
    };
    if !crate::agent_data_access::sign_ins_allowed() || !needed() {
        return Rescue::NotNeeded;
    }
    let started = Instant::now();
    let _changing = loop {
        if let Some(changing) = super::long_token::try_changing() {
            break changing;
        }
        if started.elapsed() >= wait {
            return Rescue::Waits;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    match bring_home(home, selector, slot.email()) {
        Ok(true) => Rescue::Saved,
        // Who had the lock saved it.
        _ if !needed() => Rescue::NotNeeded,
        _ => Rescue::Waits,
    }
}

/// The copy cswap keeps of the slot's login before the present one.
pub(super) fn previous_login(home: &Path, selector: &str, email: &str) -> Option<String> {
    super::claude_resets::forget_keychain_reads();
    read_backup(
        &vault_file(home, selector, email).with_extension("enc.prev"),
        || keychain("claude-swap", &format!("account-{selector}-{email}.prev")),
    )
    .ok()
    .flatten()
}

/// The computer's own `~/.claude` login.
pub(super) fn default_login(home: &Path) -> Result<Option<String>, ()> {
    profile_text(
        &ghostex_paths::agent_homes::claude_default_home(&home),
        Some("Claude Code-credentials"),
    )
}

/// The login in a Claude profile folder of its own, such as the one a sign-in is made in.
pub(super) fn login_in(profile: &Path) -> Option<String> {
    profile_text(profile, None).ok().flatten()
}

/// cswap's mark on a profile whose slot got another login while a Claude ran there, in both places
/// it may be.
fn profile_is_stale(session: &Path) -> bool {
    const MARK: &str = ".cswap-stale-credentials";
    let beside = session.file_name().and_then(|name| name.to_str());
    session.join(MARK).exists()
        || beside.is_some_and(|name| session.with_file_name(format!(".{name}{MARK}")).exists())
}

/// Deletes the copy cswap keeps of the login before the slot's present one, when `is_it` says that
/// it is the one meant.
pub(super) fn forget_previous_login(
    home: &Path,
    selector: &str,
    email: &str,
    is_it: impl Fn(&str) -> bool,
) {
    let vault = vault_file(home, selector, email).with_extension("enc.prev");
    if read_vault(&vault).is_some_and(|text| is_it(&text)) {
        let _ = std::fs::remove_file(&vault);
    }
    #[cfg(target_os = "macos")]
    {
        let account = format!("account-{selector}-{email}.prev");
        if let Ok(Some(text)) = keychain("claude-swap", &account) {
            if is_it(&text) {
                let _ = crate::platform::process::background_command("/usr/bin/security")
                    .args([
                        "delete-generic-password",
                        "-s",
                        "claude-swap",
                        "-a",
                        &account,
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
}

/// What Claude keeps beside the slot's login: the user's own sign-ins to MCP servers and plugins'
/// secrets, in their newest state. cswap seeds a session profile only from the slot, so whoever
/// replaces the login there hands these on.
pub(super) fn beside_login(home: &Path, selector: &str) -> Result<Map<String, Value>, ()> {
    let Ok(slot) = ClaudeSlot::read(home, selector) else {
        return Ok(Map::new());
    };
    let text = match profile_of(&slot)? {
        Some(profile) => Some(profile),
        None => saved_login(home, slot.selector(), slot.email())?,
    };
    let mut beside = text
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
        .unwrap_or_default();
    // These two belong to the login itself.
    beside.remove("claudeAiOauth");
    beside.remove("trustedDeviceToken");
    Ok(beside)
}

fn profile_of(slot: &ClaudeSlot) -> Result<Option<String>, ()> {
    let session = PathBuf::from(slot.session_dir());
    if !profile_names_account(&session, slot) {
        return Ok(None);
    }
    profile_text(&session, None)
}

fn profile_login(dir: &Path, service: Option<&str>) -> Result<Option<Generation>, ()> {
    Ok(profile_text(dir, service)?
        .as_deref()
        .and_then(Generation::read))
}

/// The credentials Claude reads for config folder `dir`: its Keychain item (named after the folder,
/// or `service` for the default login), which shadows the folder's `.credentials.json`.
fn profile_text(dir: &Path, service: Option<&str>) -> Result<Option<String>, ()> {
    let user = std::env::var("USER").unwrap_or_default();
    let service = service
        .map(str::to_string)
        .unwrap_or_else(|| super::claude_resets::hashed_service(&dir.to_string_lossy()));
    if !user.is_empty() {
        if let Some(text) = keychain(&service, &user)? {
            return Ok(Some(text));
        }
    }
    Ok(std::fs::read_to_string(dir.join(".credentials.json")).ok())
}

fn profile_names_account(session: &Path, slot: &ClaudeSlot) -> bool {
    std::fs::read(session.join(".claude.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .is_some_and(|config| {
            let account = &config["oauthAccount"];
            let email = account["emailAddress"].as_str().unwrap_or_default();
            let organization = account["organizationUuid"].as_str().unwrap_or_default();
            format!("{}:{organization}", email.to_lowercase()) == slot.identity()
        })
}

/// How many Claudes run on slot `selector`'s session profile.
pub(super) fn claudes_on_profile(home: &Path, selector: &str) -> usize {
    ClaudeSlot::read(home, selector).map_or(0, |slot| running_on(Path::new(&slot.session_dir())))
}

/// Waits until the Claudes of chats that were just put to sleep have exited, which takes them a
/// moment: false when one still runs. BLOCKING.
pub(super) fn wait_until_quiet(home: &Path, selector: &str) -> bool {
    let started = Instant::now();
    while claudes_on_profile(home, selector) > 0 {
        if started.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// A Claude runs on the profile: Claude writes `sessions/<pid>.json` there while it runs. A record
/// that cannot be read counts as running, as cswap counts it.
fn profile_live(session: &Path) -> bool {
    running_on(session) > 0
}

fn running_on(session: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(session.join("sessions")) else {
        return 0;
    };
    let runs = |path: &Path| {
        std::fs::read(path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .and_then(|record| record["pid"].as_u64())
            .and_then(|pid| u32::try_from(pid).ok())
            .is_none_or(crate::platform::process::process_is_alive)
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json") && runs(path))
        .count()
}

/// A Keychain item's secret, `None` when there is no such item, `Err` when the Keychain did not
/// answer. Off macOS there is no Keychain.
///
/// CDXC:AgentProviders 2026-11-04 WHY:
/// Every account-list read checks the default login's slot here (`reread_signed_out_default_account`), which started `security` for the same `claude-swap` item every 30 to 40 seconds (measured 2026-11-04, issues-1027/macos-perf). Reads go through the kept reads in claude_resets.rs; `restore` reads again uncached before it replaces a saved login, so a kept read can never make it overwrite a newer copy.
fn keychain(service: &str, account: &str) -> Result<Option<String>, ()> {
    #[cfg(not(test))]
    {
        super::claude_resets::keychain_read(service, account)
    }
    #[cfg(test)]
    {
        // A temporary home still shares the user's macOS Keychain.
        let _ = (service, account);
        Ok(None)
    }
}

fn wait(child: &mut std::process::Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `cswap add` with the profile's login: the credential read from the profile's own store
/// (`CLAUDE_SECURESTORAGE_CONFIG_DIR`), the identity from a private copy of its `.claude.json`.
/// cswap refreshes the slot in place (it never refreshes the token while saving it), clears its
/// quarantine and re-seeds the profile on the next `cswap run`.
fn save_profile_login(home: &Path, slot: &ClaudeSlot) -> bool {
    let Some(cswap) = super::helpers::executable(home, "cswap") else {
        return false;
    };
    let session = slot.session_dir();
    let Ok(identity) = std::fs::read(Path::new(&session).join(".claude.json")) else {
        return false;
    };
    let mut builder = tempfile::Builder::new();
    builder.prefix("ghostex-account-restore-");
    #[cfg(target_os = "macos")]
    let directory = builder.tempdir_in("/private/tmp");
    #[cfg(not(target_os = "macos"))]
    let directory = builder.tempdir();
    let Ok(directory) = directory else {
        return false;
    };
    crate::platform::owner_only::restrict_dir(directory.path());
    let config = directory.path().join(".claude.json");
    if std::fs::write(&config, identity).is_err() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o600));
    }
    let mut command = crate::platform::process::background_command(cswap);
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
        "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
    ] {
        command.env_remove(key);
    }
    command
        .arg("add")
        .current_dir(home)
        .env("HOME", home)
        .env("CLAUDE_CONFIG_DIR", directory.path())
        .env("CLAUDE_SECURESTORAGE_CONFIG_DIR", &session)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    wait(&mut child, Duration::from_secs(60)).is_some_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generation(lineage: &str, expires_at: i64) -> Generation {
        Generation {
            fingerprint: lineage.to_string(),
            expires_at,
        }
    }

    fn state(backup: Option<Generation>, profile: Option<Generation>) -> SlotState {
        SlotState {
            backup,
            profile,
            profile_is_account: true,
            ..SlotState::default()
        }
    }

    #[test]
    fn a_newer_profile_login_is_saved_over_a_dead_saved_copy() {
        // Account 4 on 2026-11-01: the saved copy expired 02:58Z and was quarantined, while the
        // profile held the generation Claude refreshed at 02:54Z.
        let s = state(
            Some(generation("spent", 1_793_501_884_000)),
            Some(generation("head", 1_793_530_476_000)),
        );
        assert_eq!(plan(&s), Plan::SaveProfileLogin);
    }

    #[test]
    fn a_profile_login_restores_an_account_with_no_saved_copy() {
        let s = state(None, Some(generation("head", 2)));
        assert_eq!(plan(&s), Plan::SaveProfileLogin);
    }

    #[test]
    fn an_older_or_same_profile_login_is_never_saved() {
        let older = state(Some(generation("saved", 5)), Some(generation("old", 4)));
        assert_eq!(plan(&older), Plan::SavedLoginSignedOut);
        let same = state(Some(generation("saved", 5)), Some(generation("saved", 9)));
        assert_eq!(plan(&same), Plan::SavedLoginSignedOut);
    }

    #[test]
    fn nothing_to_restore_says_whether_a_copy_exists() {
        // Accounts 1 and 3: no saved copy and no profile login.
        assert_eq!(plan(&state(None, None)), Plan::NoSavedLogin);
        assert_eq!(
            plan(&state(Some(generation("saved", 5)), None)),
            Plan::SavedLoginSignedOut
        );
        assert!(notice(Plan::NoSavedLogin).unwrap().contains("no copy"));
        assert!(notice(Plan::SavedLoginSignedOut)
            .unwrap()
            .contains("only the saved copy"));
        assert_eq!(notice(Plan::Restored), None);
    }

    #[test]
    fn a_login_of_another_account_is_never_saved() {
        let mut s = state(None, Some(generation("other", 9)));
        s.profile_is_account = false;
        assert_eq!(plan(&s), Plan::NoSavedLogin);
    }

    #[test]
    fn a_running_profile_waits_and_a_tried_login_is_not_tried_again() {
        let mut s = state(Some(generation("saved", 1)), Some(generation("head", 2)));
        s.profile_live = true;
        assert_eq!(plan(&s), Plan::ProfileBusy);
        s.profile_live = false;
        s.tried = true;
        assert_eq!(plan(&s), Plan::AlreadyTried);
        // After the save cswap empties the profile, and the restored copy is the saved one.
        let mut after = state(Some(generation("head", 2)), None);
        after.restored_backup = true;
        assert_eq!(plan(&after), Plan::AlreadyTried);
    }

    #[test]
    fn an_unreadable_keychain_decides_nothing() {
        let mut s = state(None, Some(generation("head", 2)));
        s.unreadable = true;
        assert_eq!(plan(&s), Plan::Unknown);
    }

    #[test]
    fn a_dead_default_login_routes_only_to_a_newer_saved_copy() {
        let saved = generation("saved", 10);
        assert!(saved_copy_ahead_of_default(Some(&saved), None));
        assert!(saved_copy_ahead_of_default(
            Some(&saved),
            Some(&generation("default", 5))
        ));
        assert!(!saved_copy_ahead_of_default(
            Some(&saved),
            Some(&generation("default", 20))
        ));
        assert!(!saved_copy_ahead_of_default(
            Some(&saved),
            Some(&generation("saved", 5))
        ));
        assert!(!saved_copy_ahead_of_default(
            None,
            Some(&generation("default", 5))
        ));
    }

    #[test]
    fn a_generation_is_its_refresh_lineage_and_expiry() {
        let text = r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":42}}"#;
        let read = Generation::read(text).unwrap();
        assert_eq!(read.expires_at, 42);
        let rotated = r#"{"claudeAiOauth":{"accessToken":"b","refreshToken":"r","expiresAt":99}}"#;
        assert_eq!(
            Generation::read(rotated).unwrap().fingerprint,
            read.fingerprint
        );
        // Account 4's profile login on 2026-11-01 expired at a fractional millisecond.
        let fractional = r#"{"claudeAiOauth":{"accessToken":"c","refreshToken":"n","expiresAt":1793530476155.781}}"#;
        assert_eq!(
            Generation::read(fractional).unwrap().expires_at,
            1_793_530_476_155
        );
        assert!(Generation::read(r#"{"claudeAiOauth":{"accessToken":""}}"#).is_none());
        assert!(Generation::read("not json").is_none());
    }

    #[test]
    fn saved_file_wins_and_a_damaged_login_never_looks_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("fake.enc");
        let missing = || Ok(None);
        let keychain = || Ok(Some("stored".to_owned()));
        assert_eq!(read_backup(&file, missing), Ok(None));
        assert_eq!(read_backup(&file, keychain), Ok(Some("stored".into())));
        assert_eq!(
            read_backup(&file, || Err(())),
            Err(BackupError::Unavailable)
        );
        for bytes in [b"  ".as_slice(), b"!!invalid!!", &[0xff], b"/w=="] {
            std::fs::write(&file, bytes).unwrap();
            assert_eq!(read_backup(&file, missing), Err(BackupError::Damaged));
            assert_eq!(read_backup(&file, keychain), Ok(Some("stored".into())));
        }
        std::fs::write(&file, "bmV3").unwrap();
        assert_eq!(
            read_backup(&file, || panic!("file wins")),
            Ok(Some("new".into()))
        );
        assert_eq!(
            read_backup(tmp.path(), keychain),
            Err(BackupError::Unavailable)
        );
    }

    /// A one-year sign-in goes over whatever this calls ended, so a sign-in made in a chat must
    /// win over the ended copy cswap still has.
    #[test]
    fn the_newest_login_is_never_missed() {
        use base64::Engine;
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let root = super::super::claude_resets::swap_root(home);
        std::fs::create_dir_all(root.join("credentials")).unwrap();
        let person = serde_json::json!({ "email": "mara@shop.example", "organizationUuid": "org" });
        let list = serde_json::json!({ "accounts": { "2": person } });
        std::fs::write(root.join("sequence.json"), list.to_string()).unwrap();
        let session = PathBuf::from(ClaudeSlot::read(home, "2").unwrap().session_dir());
        std::fs::create_dir_all(&session).unwrap();
        let names = serde_json::json!({ "oauthAccount":
            { "emailAddress": "mara@shop.example", "organizationUuid": "org" } });
        std::fs::write(session.join(".claude.json"), names.to_string()).unwrap();
        let login = |refresh: &str, at: i64| {
            serde_json::json!({ "claudeAiOauth":
                { "accessToken": "made-up", "refreshToken": refresh, "expiresAt": at } })
            .to_string()
        };
        let vault = root.join("credentials/.creds-2-mara@shop.example.enc");
        let save = |text: &str| {
            let text = base64::engine::general_purpose::STANDARD.encode(text);
            std::fs::write(&vault, text).unwrap();
        };
        let newest = || newest_login(home, "2", "mara@shop.example");

        save(&login("ended", 5));
        std::fs::write(session.join(".credentials.json"), login("new", 9)).unwrap();
        assert_eq!(newest(), Ok(Some(login("new", 9))));

        // A token took the slot while a Claude still ran on the profile: that copy is what the
        // token replaced.
        save(&login("", 0));
        note_replaced(lineage(&login("new", 9)));
        let name = session.file_name().unwrap().to_str().unwrap();
        let mark = session.with_file_name(format!(".{name}.cswap-stale-credentials"));
        std::fs::write(&mark, "").unwrap();
        assert_eq!(newest(), Ok(Some(login("", 0))));
        // Signed in again in that Claude since, and not used for hours.
        std::fs::write(session.join(".credentials.json"), login("again", 7)).unwrap();
        assert_eq!(newest(), Ok(Some(login("again", 7))));

        // Unreadable is not the same as none.
        std::fs::write(&vault, "not a login").unwrap();
        assert_eq!(newest(), Err(()));
    }

    #[test]
    fn empty_login_distinguishes_signed_out_from_tokens() {
        assert!(is_empty_login(""));
        assert!(is_empty_login("   \n"));
        assert!(is_empty_login("{}"));
        assert!(is_empty_login(r#"{"mcpOAuth":{"s":{"accessToken":"x"}}}"#));
        assert!(is_empty_login(r#"{"claudeAiOauth":null}"#));
        assert!(is_empty_login(
            r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""},"mcpOAuth":{}}"#
        ));
        // Live sign-in, one-year token, API key, and unreadable content must never match.
        assert!(!is_empty_login(
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-one-year","scopes":["user:inference"]}}"#
        ));
        assert!(!is_empty_login(
            r#"{"claudeAiOauth":{"accessToken":"","refreshToken":"sk-ant-ort01-live"}}"#
        ));
        assert!(!is_empty_login("sk-ant-api03-managed-key"));
        assert!(!is_empty_login("not valid json"));
    }
}
