//! Antigravity: the usage of the Antigravity CLI (`agy`) signed in on this computer, read from what
//! agy hands its own status line command. Ghostex never signs in to Google for it, never calls a Google service and
//! never saves a token in its accounts. Linux file logins use a temporary copy for one usage command. A plain interactive agy asks with its own
//! sign-in, as itself, and Ghostex only keeps the numbers it prints to its status line.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (Q187): "run just regular agy and write the status command to get usage of it every X mins (pick number that makes sense) and if i hit refresh in the usage pop up also refresh the usage. this way it's safest i believe. but make sure to not start mcp, see if there's a way to disable them when we launch". So a read starts a hidden interactive agy (no print mode, no ACP) in a terminal of its own, with a Ghostex `statusLine` command for that run only (`--settings`, never saved), keeps the `quota` agy passes it, and stops agy. Nothing is typed into agy: it fetches its quota when it starts (agy 1.5.19), so no screen it shows (sign-in, consent) is ever answered. Reads come hourly, only while something shows the meter, and every minute for ten minutes after Switch Google account or Sign in; the user's Refresh reads at once, at most once a minute, and an agent's refresh keeps the hourly freshness. Linux, macOS and Windows (`supported_here`).
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! agy has no switch to start without MCP servers: `--settings` refuses every MCP key (`mcpServers`, `allowedMcpServers`, `mcpEnabled`), the docs name only a per-server `disabled`, and agy starts the servers in `~/.gemini/config/mcp_config.json` even before sign-in. A folder flag does not help either: the MCP config, plugins (`~/.gemini/config/plugins/`) and user skills (`~/.agents/skills`) are read from the home folder whatever agy's settings folder is, and the plain `agy` 1.5.20 dropped `--cli_dir_name` (it exits at once with "flags provided but not defined", seen on the Mac PM's run on 2026-11-29; `agy acp` still takes it, which the Native chat and the sign-in use), so the read passes no folder flag. So the hidden agy runs with a home folder of Ghostex's own whose `.gemini/config/mcp_config.json` lists no servers and which holds none of the user's plugins, hooks, skills or rules (agy's own settings, logs and built-in skills land in that home's `.gemini/antigravity-cli`; the read keeps its newest five logs), in a work folder that is its own repository root and the only trusted one. Nothing links to or writes into the user's real `~/.gemini`. agy's sign-in is found because it lives in the system keyring (agy uses go-keyring: the Secret Service over D-Bus on Linux, `/usr/bin/security` on macOS, Credential Manager on Windows), not in its folders, and agy knows which keyring entries are its account's from the one scope file each read copies in (`copy_saved_scope`); a Linux file login cannot supply isolated usage (see `isolated_login_failure`). The user's agy settings are never edited.
//!
//! CDXC:AgentProviders 2026-12-03 DECISION:
//! User: "Please make AGY check the usage. Just use the "agy usage" command, and you can have JSON with --json also." agy 1.5.22 added `agy usage`, which prints the account's quota and exits without starting a session (no terminal or status line, but agy 1.6.1 still launches configured MCP servers). So every read on an agy that has it runs `agy usage --json` (`usage_command`) with the same own home and environment as the hidden read, at the same times, and maps its `command.data.groups[].buckets[]` onto the same windows. The hidden interactive read above stays for what `agy usage` does not give: an agy older than 1.5.22, an `agy usage` that fails or prints no quota (a signed-out agy is then told apart by the hidden read's screen), and the signed-in email, which only agy's status line names (the read through it runs while the entry knows no email: when it is added, and after Switch Google account or Sign in). `agy usage` names no plan either, so the entry keeps the plan the status line last named in its own saved data (`PLAN_KEY`). agy reports only the account it is signed in with, and Ghostex keeps one Antigravity entry per computer (`IDENTITY`), so there is nothing to read for other accounts.
//! SEE-ALSO: server/src/accounts/usage_only/retire.rs (the 2026-11-27 rule this replaced), server/src/cli.rs (`antigravity-usage-status-line`), server/src/server/accounts_http.rs (who may switch or refresh).

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use portable_pty::CommandBuilder;
use serde_json::{json, Value};

use super::http::{self, Failure};
use super::signin::{Progress, SignedIn};
use super::store::{Credential, UsageAccount};
use super::{Reading, UsageProvider};
use crate::accounts::model::UsageWindow;
use crate::agent_model_pickers::Hidden;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// The least time between two reads, even for Refresh.
pub(super) const AT_MOST_EVERY: Duration = Duration::from_secs(60);
/// How long a reading is kept before agy is started again.
const EVERY: Duration = Duration::from_secs(60 * 60);
/// How long after Switch Google account reads come every minute, so the entry shows the new
/// account soon after the browser sign-in ends.
const AFTER_SWITCH: Duration = Duration::from_secs(10 * 60);
/// How long agy may take to start and hand its status line a quota.
const READ_TIMEOUT: Duration = Duration::from_secs(45);
/// The first agy that takes `--settings` (1.5.8, its changelog), which this read needs.
const OLDEST_AGY: [u64; 3] = [1, 5, 8];
/// The first agy with `agy usage` (1.5.22, its changelog).
const USAGE_COMMAND_AGY: [u64; 3] = [1, 5, 22];
/// How long `agy usage --json` may take (about 3.4 s on the Mac on 2026-12-03).
const USAGE_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Marks a status made from `agy usage --json` (`usage_command_status`), which names no email or plan.
const FROM_USAGE_COMMAND: &str = "ghostexFromUsageCommand";
/// Where the entry keeps the plan agy's status line last named (`Credential::extra`).
const PLAN_KEY: &str = "planTier";
/// The one identity of this computer's Antigravity entry: agy's own sign-in, whoever it is.
const IDENTITY: &str = "antigravity:this-computer";
/// The row title when agy's status line gave no email (never "Antigravity", which is already the
/// section header).
pub(super) const FALLBACK_NAME: &str = "Signed in on this computer";
/// The folder under gxserver's cache folder the hidden agy runs in.
const FOLDER: &str = "antigravity-usage";
/// gxserver's own command the status line runs (server/src/cli.rs).
pub(crate) const STATUS_LINE_COMMAND: &str = "antigravity-usage-status-line";

const NOT_INSTALLED: &str =
    "The Antigravity CLI isn't installed on this computer. Install it, then try again.";
const SIGNED_OUT: &str =
    "The Antigravity CLI on this computer is signed out. Sign in to Antigravity, then try again.";
const NO_USAGE: &str = "The Antigravity CLI didn't report its usage. Ghostex tries again later.";
const STOPPED: &str = "The Antigravity CLI stopped as soon as it started. Ghostex tries again later; Details shows what it said.";
const NO_FOLDER: &str = "Ghostex couldn't prepare the folder it reads Antigravity usage in.";
const NOT_HERE: &str = "Antigravity usage works only on Linux, macOS and Windows computers.";

/// Whether this computer reads Antigravity usage at all.
///
/// CDXC:AgentProviders 2026-12-02 WHY:
/// Linux, macOS and native Windows. Windows was refused until the Windows run of 2026-12-02 (agy 1.5.21, user choice "Try it here"), which tried the three points left open by Fable's security review item 5. A changed home folder: with `HOME` alone agy does not start at all ("%userprofile% is not defined"), so on Windows the read also points `USERPROFILE`, `APPDATA` and `LOCALAPPDATA` into its own home (`Folder::windows_environment`); agy then used only that home's `.gemini` (MCP config, plugins, skills, logs) and `AppData`, and nothing in the user's real `.gemini` or `%AppData%` changed. The status line's quoting under cmd.exe broke (`write_status_line_launcher` has why and the fix). agy's Credential Manager sign-in (go-keyring's one item, `gemini:antigravity`) loads from the hidden terminal without asking anything, since Credential Manager follows the Windows user, not the profile variables; like the Mac's keychain item, agy rewrites that item in place when it refreshes its token. The read then got agy's quota in about 3 s. macOS was refused until 2026-11-30 (with `HOME` set to the read's own folder, `/usr/bin/security` found no keychain); the read now names the login keychain in its own home (`name_login_keychain`). Switch Google account and the signed-out card's Sign in run agy in the real home, where agy finds its sign-in as when the user runs it, so they are on with the read.
pub(crate) fn supported_here() -> bool {
    cfg!(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    ))
}

/// When Switch Google account last ran, in seconds since the epoch (0: never).
static SWITCHED: AtomicU64 = AtomicU64::new(0);
/// One hidden agy per computer at a time.
static ONE_AGY: Mutex<()> = Mutex::new(());

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether `at` (seconds since the epoch, 0 for never) lies within `span` of now.
fn within(at: u64, span: Duration) -> bool {
    at > 0 && now_secs().saturating_sub(at) < span.as_secs()
}

/// How long a reading is kept before agy is started again.
pub(super) fn fresh_for() -> Duration {
    if within(SWITCHED.load(Ordering::Relaxed), AFTER_SWITCH) {
        AT_MOST_EVERY
    } else {
        EVERY
    }
}

/// The signed-in email agy handed its status line, if any.
fn status_email(status: &Value) -> String {
    status["email"]
        .as_str()
        .map(str::trim)
        .filter(|email| !email.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// Whether a saved Antigravity entry's name is still one Ghostex picked (blank, the legacy
/// "Antigravity", the fallback, or the saved account's own email), so it follows whichever email
/// agy is signed in with. A custom name the user typed stays untouched.
pub(super) fn is_auto_name(name: &str, saved_email: &str) -> bool {
    let name = name.trim();
    name.is_empty()
        || name.eq_ignore_ascii_case("antigravity")
        || name.eq_ignore_ascii_case(FALLBACK_NAME)
        || (!saved_email.trim().is_empty() && name.eq_ignore_ascii_case(saved_email.trim()))
}

/// The row title for an Antigravity entry: the user's custom name when set, else the signed-in
/// email, else `FALLBACK_NAME` (never "Antigravity" twice).
pub(super) fn display_name(name: &str, email: &str) -> String {
    let name = name.trim();
    let email = email.trim();
    if !is_auto_name(name, email) {
        return name.to_string();
    }
    if !email.is_empty() {
        email.to_string()
    } else {
        FALLBACK_NAME.to_string()
    }
}

/// Adding Antigravity in Settings > Accounts: no browser and no token, only a first read from agy.
pub(super) fn sign_in(
    paths: &GxserverPaths,
    progress: &Progress,
) -> Result<(SignedIn, super::Cached), Failure> {
    if !supported_here() {
        return Err(Failure::Unavailable(NOT_HERE.into()));
    }
    progress.saving();
    // Adding the entry names who is signed in, which only the status line tells.
    let (email, reading) = match read_status(paths, true, true) {
        Ok(status) => (status_email(&status), super::fresh_reading(map(&status))),
        Err(Failure::FileLogin) => (String::new(), file_login_reading()),
        Err(error) => return Err(error),
    };
    let name = display_name("", &email);
    let mut credential = Credential::default();
    if let Some(plan) = reading.plan.clone() {
        credential
            .extra
            .insert(PLAN_KEY.into(), Value::String(plan));
    }
    Ok((
        SignedIn {
            identity: IDENTITY.into(),
            name,
            email,
            credential,
        },
        reading,
    ))
}

/// The plan the entry keeps from the status line's last read.
fn saved_plan(credential: &Credential) -> Option<String> {
    credential
        .extra
        .get(PLAN_KEY)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
        .map(str::to_string)
}

// Never hold this across agy. A completed switch invalidates outstanding reads
// and cannot interleave with saving the identity and publishing its quota.
pub(super) fn login_generation() -> std::sync::MutexGuard<'static, u64> {
    static LOGIN: Mutex<u64> = Mutex::new(0);
    LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn refresh(paths: &GxserverPaths, account: &UsageAccount) {
    let started = *login_generation();
    // The caller may have queued this row before a switch or a remove and re-add.
    let Some(account) = ({
        let _store = super::store::lock();
        super::store::read(paths).ok().and_then(|rows| {
            rows.into_iter()
                .find(|row| row.id == account.id && !row.user_disabled)
        })
    }) else {
        return;
    };
    // The status line is read for who is signed in only while the entry knows no email and has
    // no reading yet (after Switch Google account or Sign in, which clear both), so an entry whose
    // status line never names an email reads through it once per gxserver run, not every time.
    let need_identity = account.email.trim().is_empty() && super::reading(&account.id).is_none();
    finish_refresh(
        paths,
        &account,
        started,
        read_status(paths, need_identity, false),
    );
}

fn finish_refresh(
    paths: &GxserverPaths,
    account: &UsageAccount,
    started: u64,
    result: Result<Value, Failure>,
) {
    let current = login_generation();
    if *current != started {
        return;
    }
    let result = result.and_then(|status| apply_status(paths, account, status));
    super::publish(paths, account, result);
}

fn apply_status(
    paths: &GxserverPaths,
    account: &UsageAccount,
    status: Value,
) -> Result<(Reading, Option<Credential>), Failure> {
    // The entry names whoever agy is signed in as now (Switch account signs in someone else),
    // unless the user gave it a custom name.
    let email = status_email(&status);
    let file_login = status.get("ghostexFileLogin").is_some();
    let effective_email = if email.is_empty() && !file_login {
        account.email.as_str()
    } else {
        email.as_str()
    };
    let next_name = if is_auto_name(&account.name, &account.email) {
        display_name("", effective_email)
    } else {
        account.name.clone()
    };
    if ((file_login || !email.is_empty()) && email != account.email) || next_name != account.name {
        let updated = super::store::update(paths, &account.id, |saved| {
            let follow = is_auto_name(&saved.name, &saved.email);
            if file_login || !email.is_empty() {
                saved.email = email.clone();
            }
            if follow {
                saved.name = display_name("", &saved.email);
            }
        });
        if !matches!(updated, Ok(true)) {
            return Err(Failure::Unavailable("Ghostex couldn't save the Antigravity account details. Refresh usage to try again.".into()));
        }
    }
    let mut reading = map(&status);
    let saved = saved_plan(&account.credential);
    let mut renewed = None;
    if !file_login && status.get(FROM_USAGE_COMMAND).is_some() && reading.plan.is_none() {
        reading.plan = saved;
    } else if reading.plan != saved {
        let mut credential = account.credential.clone();
        match &reading.plan {
            Some(plan) => {
                credential
                    .extra
                    .insert(PLAN_KEY.into(), Value::String(plan.clone()));
            }
            None => {
                credential.extra.remove(PLAN_KEY);
            }
        }
        renewed = Some(credential);
    }
    Ok((reading, renewed))
}

/// Settings > Accounts' Sign in and Switch Google account on the Antigravity entry: agy's own
/// sign-in with the code box (`agy acp --login`, agent_sign_in.rs `start_antigravity_from_settings`,
/// the chat card's sign-in). Ghostex never switches on its own.
///
/// CDXC:AgentProviders 2026-11-29 DECISION:
/// User (Q188, option A): several Antigravity accounts means switching the one account agy is
/// signed in with, through agy's own sign-out and sign-in, only when the user asks. No side-by-side
/// sign-ins, no private agy folders per account, no undocumented switches, and never an automatic
/// switch (Google's FAQ says automating account rotation is not supported on consumer plans).
///
/// `switch` is Switch Google account (Q229, 2026-12-01: the old account stays signed in until the
/// new login exits signed in, and nothing signs it out). Sign in is the signed-out card's: it
/// starts a login only while agy reads signed out, and follows a Sign in a chat or setup already
/// runs (agent_sign_in.rs `start_antigravity_from_settings`). Once signed in, the entry reads its
/// usage again (and names the signed-in account then, not before). The answer is the
/// sign-in as Settings draws it.
pub(crate) fn switch_account(
    paths: &GxserverPaths,
    id: &str,
    switch: bool,
    on_phone: bool,
) -> Result<Value, DomainStateError> {
    let saved = {
        let _lock = super::store::lock();
        super::store::read(paths).unwrap_or_default()
    };
    let known = saved
        .iter()
        .any(|account| account.id == id && account.provider == UsageProvider::Antigravity);
    if !known {
        return Err(DomainStateError::bad_request(
            "There is no Antigravity entry with that id in Settings > Accounts.",
        ));
    }
    if !supported_here() {
        return Err(DomainStateError::bad_request(NOT_HERE));
    }
    let home = crate::resume_lookup::home_dir();
    crate::agent_hooks::probing::resolve_probe_command("agy", &home)
        .ok_or_else(|| DomainStateError::bad_request(NOT_INSTALLED))?;
    let (landed_paths, landed_id) = (paths.clone(), id.to_string());
    // The login is computer-wide. Even a re-added row may have read the old
    // login before agy finished switching, so invalidate it on completion too.
    let landed = move || {
        let mut generation = login_generation();
        let _lock = super::store::lock();
        *generation = generation.wrapping_add(1);
        crate::accounts::epoch::bump(&landed_id);
        SWITCHED.store(now_secs(), Ordering::Relaxed);
        super::forget_reading(&landed_id);
        // Any completed sign-in (Switch Google account or the signed-out card) may have landed on
        // a different Google account; drop the old email so the next read names the new one.
        let _ = super::store::update_unlocked(&landed_paths, &landed_id, |saved| {
            if is_auto_name(&saved.name, &saved.email) {
                saved.name = FALLBACK_NAME.to_string();
            }
            saved.email.clear();
            saved.credential.extra.remove(PLAN_KEY);
        });
    };
    let already_signed_in = crate::agent_sign_in::start_antigravity_from_settings(
        &home,
        crate::agent_sign_in::Start {
            origin: crate::agent_sign_in::Origin::Settings,
            switching: switch,
            if_signed_in: if switch {
                crate::agent_sign_in::IfSignedIn::Start
            } else {
                crate::agent_sign_in::IfSignedIn::Finish
            },
            after_sign_in: Some(Box::new(landed)),
            from_another_device: false,
            codex_browser: false,
        },
    )
    .map_err(DomainStateError::bad_request)?;
    if already_signed_in {
        // agy signed in some other way since the entry last read it: the entry reads its usage
        // again, so it stops saying it needs a sign-in. The computer shows it signed in; the phone
        // is told the account changes with Switch Google account there.
        let mut generation = login_generation();
        {
            let _lock = super::store::lock();
            *generation = generation.wrapping_add(1);
            crate::accounts::epoch::bump(id);
            super::forget_reading(id);
        }
        drop(generation);
        if on_phone {
            return Err(DomainStateError::bad_request(
                crate::agent_sign_in::ALREADY_SIGNED_IN,
            ));
        }
        let mut state = crate::agent_sign_in::antigravity_settings_state(&home);
        state["alreadySignedIn"] = Value::Bool(true);
        return Ok(state);
    }
    // Reads every minute while it runs, so the entry also sees a sign-in finished elsewhere.
    SWITCHED.store(now_secs(), Ordering::Relaxed);
    Ok(crate::agent_sign_in::antigravity_settings_state(&home))
}

/// CDXC:AgentProviders 2026-11-29 WHY:
/// Fable's review of the Antigravity usage reader: an agy the usage read starts gets an empty environment plus these, never what gxserver inherited (other API keys, `GH_TOKEN`, `SSH_AUTH_SOCK`, `XDG_*` folders, any `ANTIGRAVITY_`, `AGY_`, `GEMINI_`, `GOOGLE_` or `GHOSTEX_` variable). Kept: language and time zone, the user's names, the temporary folder, the session bus and runtime folder (agy's Linux sign-in is in the Secret Service, reached over D-Bus), TLS certificate folders and proxies (agy talks to Google). On Windows also the system's own folders and names (`SystemRoot`, which Windows networking needs, `ComSpec`, which agy runs its status line with, `PATHEXT`, `TEMP`, the program folders), matched without case as Windows does; never `USERPROFILE`, `APPDATA` or `LOCALAPPDATA`, which the read points at its own home, as it does `TEMP` and `TMP`. The caller sets `HOME`, `PATH` and the updater switch.
fn kept_variables() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    #[cfg(windows)]
    const SYSTEM: &[&str] = &[
        "SystemRoot",
        "windir",
        "SystemDrive",
        "ComSpec",
        "PATHEXT",
        "TEMP",
        "TMP",
        "USERNAME",
        "USERDOMAIN",
        "COMPUTERNAME",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "OS",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "CommonProgramFiles",
        "ALLUSERSPROFILE",
    ];
    #[cfg(not(windows))]
    const SYSTEM: &[&str] = &[];
    const KEPT: [&str; 20] = [
        "LANG",
        "LANGUAGE",
        "TZ",
        "TMPDIR",
        "USER",
        "LOGNAME",
        "SHELL",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "NO_PROXY",
        "no_proxy",
        "ALL_PROXY",
        "all_proxy",
        "__CF_USER_TEXT_ENCODING",
    ];
    std::env::vars_os()
        .filter(|(key, _)| {
            let key = key.to_string_lossy();
            KEPT.contains(&key.as_ref())
                || key.starts_with("LC_")
                || SYSTEM.iter().any(|kept| kept.eq_ignore_ascii_case(&key))
        })
        .collect()
}

/// Keep even the version probe in the isolated home.
fn usage_agy_version(program: &str, folder: &Folder, home: &Path) -> Option<String> {
    let mut command = crate::platform::process::background_command(program);
    command
        .arg("--version")
        .current_dir(&folder.work)
        .env_clear()
        .envs(folder.environment(home));
    crate::agent_hooks::probing::run_command_stdout_with_timeout(command, Duration::from_secs(5))
}

/// The account's quota, from `agy usage --json` when this agy has it and `need_identity` is false,
/// else (or when that fails) from what agy handed its status line; or why there is none.
fn read_status(paths: &GxserverPaths, need_identity: bool, adding: bool) -> Result<Value, Failure> {
    if !supported_here() {
        return Err(Failure::Unavailable(NOT_HERE.into()));
    }
    let _one = ONE_AGY.lock().unwrap_or_else(|e| e.into_inner());
    let home = crate::resume_lookup::home_dir();
    let program = crate::agent_hooks::probing::resolve_probe_command("agy", &home)
        .ok_or_else(|| Failure::Unavailable(NOT_INSTALLED.into()))?;
    let folder =
        Folder::prepare(paths, &home).ok_or_else(|| Failure::Unavailable(NO_FOLDER.into()))?;
    let version = usage_agy_version(&program, &folder, &home);
    if let Some(message) =
        crate::acp::startup_error::antigravity_older_than(version.as_deref(), OLDEST_AGY)
    {
        return Err(Failure::Unavailable(message));
    }
    let has_usage_command =
        crate::acp::startup_error::antigravity_older_than(version.as_deref(), USAGE_COMMAND_AGY)
            .is_none();
    if has_usage_command && !need_identity {
        match usage_command(&program, &folder, &home) {
            Ok(status) => return Ok(status),
            Err(why) => eprintln!(
                "[antigravity-usage] agy usage --json gave no quota ({why}); reading agy's status line instead"
            ),
        }
    }
    let result = status_line_read(&program, &folder, &home);
    #[cfg(target_os = "linux")]
    if matches!(result, Err(Failure::FileLogin)) && has_usage_command {
        return retry_file_login(&program, &home, adding);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = adding;
    result
}

fn usage_process(program: &str, folder: &Folder, home: &Path) -> std::process::Command {
    let mut command = crate::platform::process::background_command(program);
    command
        .args(["usage", "--json"])
        .current_dir(&folder.work)
        .env_clear()
        .envs(folder.environment(home));
    command
}

/// `agy usage --json` in the read's own home and environment (`Folder::environment`), at most
/// `USAGE_COMMAND_TIMEOUT`: the quota as `usage_command_status` shapes it, or why there is none.
fn usage_command(program: &str, folder: &Folder, home: &Path) -> Result<Value, String> {
    use crate::managed_tools::run::{output_within, Unfinished};
    let command = usage_process(program, folder, home);
    let finished =
        output_within(command, USAGE_COMMAND_TIMEOUT).map_err(|unfinished| match unfinished {
            Unfinished::Start => "it did not start".to_string(),
            Unfinished::TimedOut(after) => format!("no answer within {} s", after.as_secs()),
        })?;
    if !finished.status.success() {
        let said = first_error_line(&finished.stderr)
            .or_else(|| first_error_line(&finished.stdout))
            .unwrap_or_default();
        return Err(format!("it exited with {}: {said}", finished.status));
    }
    usage_command_status(&finished.stdout).ok_or_else(|| "its answer held no quota".to_string())
}

/// `agy usage --json`'s answer in the status line's shape: each bucket of `command.data.groups`
/// under its id (`gemini-5h`, `3p-weekly`) in `quota`, marked `FROM_USAGE_COMMAND`. `None` when it
/// is not a successful usage answer or holds no bucket.
fn usage_command_status(stdout: &str) -> Option<Value> {
    // The answer is one JSON object; should agy ever print a notice around it, its own line is it.
    let answer: Value = serde_json::from_str(stdout.trim()).ok().or_else(|| {
        stdout
            .lines()
            .rev()
            .map(str::trim)
            .filter(|line| line.starts_with('{'))
            .find_map(|line| serde_json::from_str(line).ok())
    })?;
    if answer["status"]
        .as_str()
        .is_some_and(|status| status != "SUCCESS")
        || answer["command"]["name"].as_str() != Some("usage")
    {
        return None;
    }
    let data = &answer["command"]["data"];
    let mut quota = serde_json::Map::new();
    for group in data["groups"].as_array()? {
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            let Some(id) = bucket["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let mut entry = serde_json::Map::new();
            for field in [
                "remaining_fraction",
                "remaining_percent",
                "used_fraction",
                "used_percent",
                "reset_time",
                "disabled",
            ] {
                if let Some(value) = bucket.get(field) {
                    if !value.is_null() {
                        entry.insert(field.to_string(), value.clone());
                    }
                }
            }
            quota.insert(id.to_string(), Value::Object(entry));
        }
    }
    let mut status = serde_json::Map::new();
    status.insert("quota".to_string(), Value::Object(quota));
    status.insert(FROM_USAGE_COMMAND.to_string(), Value::Bool(true));
    if let Some(plan) = data["plan_tier"]
        .as_str()
        .or_else(|| data["plan"].as_str())
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
    {
        status.insert("plan_tier".to_string(), Value::String(plan.to_string()));
    }
    if let Some(email) = data["email"]
        .as_str()
        .or_else(|| data["account"]["email"].as_str())
        .map(str::trim)
        .filter(|email| !email.is_empty())
    {
        status.insert("email".to_string(), Value::String(email.to_string()));
    }
    let status = Value::Object(status);
    has_quota(&status).then_some(status)
}

// CDXC:AgentProviders 2026-12-20 WHY: agy 1.6.1 starts configured MCP servers even
// for usage --json. Never give the reader the real home or link a writable login.
// Only after the isolated reader asks to sign in, check for a regular file by
// metadata alone. A working keyring always wins, even with a leftover file.
fn isolated_login_failure(_home: &Path) -> Failure {
    #[cfg(target_os = "linux")]
    {
        let gemini = _home.join(".gemini");
        let cli = gemini.join("antigravity-cli");
        if _home.is_absolute()
            && gemini.symlink_metadata().is_ok_and(|m| m.is_dir())
            && cli.symlink_metadata().is_ok_and(|m| m.is_dir())
            && cli
                .join("antigravity-oauth-token")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        {
            return Failure::FileLogin;
        }
    }
    Failure::NeedsSignIn(SIGNED_OUT.into())
}

// A ready account with a usage error shows the explanation without Reconnect.
// Never show another login's previous quota or claim a successful reading.
pub(super) fn file_login_reading() -> super::Cached {
    super::Cached {
        status: "ready",
        usage: Vec::new(),
        plan: None,
        details: Vec::new(),
        error: Some(Failure::FileLogin.message()),
        error_detail: None,
        updated_at: None,
        fetched_at: Instant::now(),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn file_login_explains_missing_usage_without_reconnect() {
    let home = tempfile::tempdir().unwrap();
    let cli = home.path().join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&cli).unwrap();
    let login = cli.join("antigravity-oauth-token");
    assert!(matches!(
        isolated_login_failure(home.path()),
        Failure::NeedsSignIn(_)
    ));
    std::os::unix::fs::symlink("/dev/null", &login).unwrap();
    assert!(matches!(
        isolated_login_failure(home.path()),
        Failure::NeedsSignIn(_)
    ));
    std::fs::remove_file(&login).unwrap();
    std::fs::File::create(&login).unwrap();
    assert!(matches!(
        isolated_login_failure(home.path()),
        Failure::FileLogin
    ));
    let cached = file_login_reading();
    assert_eq!(cached.status, "ready");
    assert!(cached.usage.is_empty() && cached.updated_at.is_none());
    assert!(cached.error.unwrap().contains("Secret Service"));
}

/// The hidden interactive agy's read: what it handed its status line once it knew its quota.
fn status_line_read(program: &str, folder: &Folder, home: &Path) -> Result<Value, Failure> {
    let _ = std::fs::remove_file(&folder.status);
    let mut command = CommandBuilder::new(program);
    command.arg("--settings");
    command.arg(&folder.settings);
    command.cwd(&folder.work);
    command.env_clear();
    for (key, value) in folder.environment(home) {
        command.env(key, value);
    }
    let agy =
        Hidden::spawn_command(command).ok_or_else(|| Failure::Unavailable(NOT_INSTALLED.into()))?;
    let started = Instant::now();
    let result = loop {
        if let Some(status) = read_json(&folder.status).filter(has_quota) {
            // agy may print a fresher quota a moment later; keep the last one.
            std::thread::sleep(Duration::from_millis(1500));
            break Ok(read_json(&folder.status)
                .filter(has_quota)
                .unwrap_or(status));
        }
        // Once agy is gone, give its last output a moment to reach the screen, then look once more.
        let gone = agy.exited();
        if gone {
            std::thread::sleep(Duration::from_millis(300));
            if let Some(status) = read_json(&folder.status).filter(has_quota) {
                break Ok(status);
            }
        }
        let text = agy.text();
        let screen = text.to_lowercase();
        if screen.contains("not signed in") || screen.contains("select login method") {
            break Err(isolated_login_failure(home));
        }
        if gone {
            break Err(match first_error_line(&text) {
                Some(said) => Failure::Stopped {
                    message: STOPPED.into(),
                    said,
                },
                None => Failure::Unavailable(NO_USAGE.into()),
            });
        }
        if started.elapsed() > READ_TIMEOUT || agy.out_of_time() {
            break Err(Failure::Unavailable(NO_USAGE.into()));
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    // agy leaves on two Ctrl+C on any screen; dropping it ends whatever is left.
    agy.press(b"\x03", 200);
    agy.press(b"\x03", 500);
    drop(agy);
    let _ = std::fs::remove_file(&folder.status);
    result
}

// A file login can still be registered when quota is unavailable. Refresh
// reports a temporary command failure separately from an inaccessible file.
#[cfg(target_os = "linux")]
fn retry_file_login(program: &str, home: &Path, adding: bool) -> Result<Value, Failure> {
    match file_login_usage(program, home) {
        None => Err(Failure::FileLogin),
        Some(Err(_)) if adding => Err(Failure::FileLogin),
        Some(result) => result,
    }
}

// CDXC:AgentProviders 2026-12-21 WHY: agy 1.6.1 can launch MCP even for usage.
// Only retry after the keyring read asks for sign-in. Give the noninteractive
// command a disposable home and a private snapshot, never a writable link.
// agy can replace the snapshot on refresh. Never sync those changes back.
#[cfg(target_os = "linux")]
fn file_login_usage(program: &str, home: &Path) -> Option<Result<Value, Failure>> {
    use std::fs::{File, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    const LOGIN: &str = "antigravity-oauth-token";
    // Pin each directory while opening the next so a concurrent rename can't
    // redirect the read through a symlink. Reject pipes and shared files.
    fn open_login(home: &Path) -> Option<File> {
        let mut dir = File::open(home).ok()?;
        for part in [".gemini", "antigravity-cli"] {
            dir = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
                .open(format!("/proc/self/fd/{}/{part}", dir.as_raw_fd()))
                .ok()?;
        }
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(format!("/proc/self/fd/{}/{LOGIN}", dir.as_raw_fd()))
            .ok()
    }
    let source = open_login(home)?;
    let before = source.metadata().ok()?;
    if !before.is_file()
        || before.nlink() != 1
        || !(1..=65536).contains(&before.len())
        || before.uid() != std::fs::metadata(home).ok()?.uid()
    {
        return None;
    }
    let root = tempfile::Builder::new()
        .prefix("gx-agy-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in("/dev/shm")
        .ok()?;
    let mut paths = crate::paths::get_gxserver_paths(Some(root.path().to_owned()));
    paths.app_cache_dir = root.path().to_owned();
    let folder = Folder::prepare(&paths, home)?;
    let cli = private_dir_below(&folder.home, &[".gemini", "antigravity-cli"])?;
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(cli.join(LOGIN))
        .ok()?;
    if std::io::copy(&mut source.take(before.len()), &mut copy).ok()? != before.len() {
        return None;
    }
    drop(copy);
    let mut command = usage_process(program, &folder, home);
    command
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("XDG_RUNTIME_DIR")
        .env("TMPDIR", root.path());
    let output = crate::managed_tools::run::output_within(command, USAGE_COMMAND_TIMEOUT);
    // Discard a result across logout, account replacement or an in-place refresh.
    let after = open_login(home)?.metadata().ok()?;
    if (
        before.dev(),
        before.ino(),
        before.ctime(),
        before.ctime_nsec(),
    ) != (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
    {
        return None;
    }
    let mut status = match output
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| usage_command_status(&out.stdout))
    {
        Some(status) => status,
        None => return Some(Err(Failure::Unavailable(NO_USAGE.into()))),
    };
    status["ghostexFileLogin"] = Value::Bool(true);
    Some(Ok(status))
}

/// What agy printed when it stopped: its first line that reads like an error, or else its first
/// line, at most 300 characters.
fn first_error_line(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let error = lines.iter().find(|line| {
        let line = line.to_lowercase();
        [
            "error",
            "not defined",
            "unknown",
            "invalid",
            "failed",
            "cannot",
            "can't",
        ]
        .iter()
        .any(|word| line.contains(word))
    });
    error
        .or(lines.first())
        .map(|line| line.chars().take(300).collect())
}

fn has_quota(status: &Value) -> bool {
    status["quota"]
        .as_object()
        .is_some_and(|quota| !quota.is_empty())
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The hidden agy's own folder: its home, the folder it runs in, its session settings and the file
/// its status line command writes.
struct Folder {
    home: PathBuf,
    work: PathBuf,
    settings: PathBuf,
    status: PathBuf,
    /// Windows: the folder of the status line's launcher (`write_status_line_launcher`).
    #[cfg(windows)]
    bin: PathBuf,
    /// Windows: the temporary folder in the read's own home (`TEMP` and `TMP`).
    #[cfg(windows)]
    temp: PathBuf,
    /// Windows: gxserver itself, which the launcher runs.
    #[cfg(windows)]
    exe: PathBuf,
}

/// The launcher agy's status line runs on Windows, named with its extension:
/// `<read folder>/bin/<name>`, found on `PATH`.
#[cfg(windows)]
const STATUS_LINE_LAUNCHER: &str = "ghostex-antigravity-status.cmd";
/// The variable that hands the launcher gxserver's own path.
#[cfg(windows)]
const STATUS_LINE_EXE_VARIABLE: &str = "GHOSTEX_ANTIGRAVITY_STATUS_LINE_EXE";

impl Folder {
    /// Everything an agy the read starts gets, in order (a later one wins): `kept_variables`, the
    /// read's own home, a `PATH`, no colours and no background update. No `XDG_CONFIG_HOME`: agy's
    /// config folder follows the own home too (see `copy_saved_scope`).
    fn environment(&self, real_home: &Path) -> Vec<(OsString, OsString)> {
        let mut variables = kept_variables();
        variables.push(("HOME".into(), self.home.clone().into_os_string()));
        #[cfg(not(windows))]
        variables.push((
            "PATH".into(),
            crate::agent_hooks::probing::normalize_gxserver_process_path(
                std::env::var("PATH").ok().as_deref(),
                real_home,
            )
            .into(),
        ));
        #[cfg(windows)]
        {
            let _ = real_home;
            variables.extend(self.windows_environment());
        }
        variables.push(("NO_COLOR".into(), "1".into()));
        let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
        variables.push((key.into(), value.into()));
        variables
    }
}

#[cfg(windows)]
impl Folder {
    /// The Windows profile folders point into the read's own home: agy takes its home from
    /// `USERPROFILE` (`HOME` alone is ignored, and agy refuses to start without it) and its
    /// config folder from `APPDATA`, as Go's `os.UserHomeDir` and `os.UserConfigDir` do; its
    /// temporary files go to the home's own temporary folder. `PATH` is the launcher's folder,
    /// then gxserver's own (`windows_path`), and programs are looked up on `PATH` only.
    fn windows_environment(&self) -> Vec<(OsString, OsString)> {
        vec![
            ("USERPROFILE".into(), self.home.clone().into_os_string()),
            (
                "APPDATA".into(),
                own_config_dir(&self.home).into_os_string(),
            ),
            (
                "LOCALAPPDATA".into(),
                self.home.join("AppData").join("Local").into_os_string(),
            ),
            ("TEMP".into(), self.temp.clone().into_os_string()),
            ("TMP".into(), self.temp.clone().into_os_string()),
            ("PATH".into(), windows_path(Some(&self.bin))),
            ("NoDefaultCurrentDirectoryInExePath".into(), "1".into()),
            (
                STATUS_LINE_EXE_VARIABLE.into(),
                self.exe.clone().into_os_string(),
            ),
        ]
    }
}

/// Windows: `first`, then the absolute entries of gxserver's own `PATH` (the shared PATH builder
/// joins with `:`, which splits Windows drive letters). An entry that cannot be joined is left
/// out, so `PATH` is always set.
#[cfg(windows)]
fn windows_path(first: Option<&Path>) -> std::ffi::OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let entries: Vec<PathBuf> = first
        .map(Path::to_path_buf)
        .into_iter()
        .chain(std::env::split_paths(&inherited).filter(|entry| entry.is_absolute()))
        .filter(|entry| std::env::join_paths([entry]).is_ok())
        .collect();
    std::env::join_paths(entries).unwrap_or_default()
}

/// CDXC:AgentProviders 2026-12-02 WHY:
/// On Windows agy runs its status line command through `cmd.exe /c` as one Go argument, so every `"` in it reaches cmd as `\"` and cmd looks for a program named `\"C:\…\gxserver.exe\"` (the Windows run of 2026-12-02: "is not recognized as an internal or external command"); a path with a space cannot go in unquoted either. So the command is one word, the launcher's name with its extension (`ghostex-antigravity-status.cmd`), which cmd finds on `PATH` in the read's own `bin` folder. The launcher names no path itself: gxserver comes from a variable the read sets on agy (agy hands its environment to the command), and the status file sits next to the `bin` folder (`%~dp0`), so a profile folder with spaces or letters outside the console's code page still works; it starts with delayed expansion off, so those values are used as they are. agy's hooks hit the same quoting (CDXC:AgentHooks 2026-10-11 in agent_hooks/windows.rs) and use 8.3 short paths with a PowerShell fallback; the launcher needs neither a short name (a volume can turn them off) nor a PowerShell start on every status line.
#[cfg(windows)]
fn write_status_line_launcher(bin: &Path) -> std::io::Result<()> {
    let body = format!(
        "@setlocal DisableDelayedExpansion\r\n\
         @\"%{STATUS_LINE_EXE_VARIABLE}%\" {STATUS_LINE_COMMAND} \"%~dp0..\\status.json\"\r\n"
    );
    write_private(&bin.join(STATUS_LINE_LAUNCHER), body.as_bytes())
}

impl Folder {
    fn prepare(paths: &GxserverPaths, real_home: &Path) -> Option<Self> {
        let root = folder_root(paths);
        std::fs::create_dir_all(&paths.app_cache_dir).ok()?;
        if let Err(error) = std::fs::create_dir(&root) {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return None;
            }
        }
        // The read's folder, and the home, work and launcher folders in it, are real folders
        // private to the user; the read does not start until they are.
        let root = private_dir_below(&root, &[])?;
        let home = private_dir_below(&root, &["home"])?;
        let work = private_dir_below(&root, &["work"])?;
        #[cfg(windows)]
        let bin = private_dir_below(&root, &["bin"])?;
        let config = real_dir_below(&home, &[".gemini", "config"]).ok()?;
        // No MCP servers: only an empty server list. Ghostex writes nothing else into the home, so
        // none of the user's plugins, hooks, skills or rules are there (agy adds its own built-ins).
        write_private(&config.join("mcp_config.json"), b"{\"mcpServers\":{}}\n").ok()?;
        // An earlier build linked the user's real agy folder in here; drop the link (never what it
        // points at), so nothing agy writes can reach the real folder.
        let old_link = home.join(".gemini").join("antigravity-cli");
        if std::fs::symlink_metadata(&old_link).is_ok_and(|meta| meta.file_type().is_symlink()) {
            let _ = std::fs::remove_file(&old_link).or_else(|_| std::fs::remove_dir(&old_link));
        }
        #[cfg(target_os = "linux")]
        {
            // Never let a stale login or link in the reusable home shadow the keyring.
            let cli = real_dir_below(&home, &[".gemini", "antigravity-cli"]).ok()?;
            if let Err(error) = std::fs::remove_file(cli.join("antigravity-oauth-token")) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    return None;
                }
            }
        }
        make_repository_root(&work).ok()?;
        copy_saved_scope(real_home, &home);
        // A keychain file that cannot be written safely stops the read: agy never starts with
        // a search list Ghostex did not write.
        #[cfg(target_os = "macos")]
        name_login_keychain(&root, real_home).ok()?;
        for logs in ["log", "crashes"] {
            keep_newest(&home, &[".gemini", "antigravity-cli", logs], 5);
        }
        let status = root.join("status.json");
        let exe = std::env::current_exe().ok()?;
        #[cfg(windows)]
        let temp = {
            real_dir_below(&home, OWN_CONFIG_PARTS).ok()?;
            write_status_line_launcher(&bin).ok()?;
            real_dir_below(&home, &["AppData", "Local", "Temp"]).ok()?
        };
        let settings = root.join("settings.json");
        let body = json!({
            "statusLine": {
                "type": "command",
                "command": status_line_command(&exe, &status),
                "enabled": true,
            },
            "trustedWorkspaces": [work.to_string_lossy()],
        });
        write_private(&settings, &serde_json::to_vec_pretty(&body).ok()?).ok()?;
        Some(Self {
            home,
            work,
            settings,
            status,
            #[cfg(windows)]
            bin,
            #[cfg(windows)]
            temp,
            #[cfg(windows)]
            exe,
        })
    }
}

/// `real_dir_below`, then made private to the user (`owner_only::restrict_dir_or_fail`; on Mac
/// and Linux the folder keeps its mode). `None` when either fails.
fn private_dir_below(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let folder = real_dir_below(base, parts).ok()?;
    crate::platform::owner_only::restrict_dir_or_fail(&folder).ok()?;
    Some(folder)
}

/// The folder Go's `os.UserConfigDir` names for `home`: `$XDG_CONFIG_HOME` (when absolute) or
/// `~/.config` on Linux, `~/Library/Application Support` on macOS. On Windows it is `%AppData%`
/// (`real_config_dir`, `own_config_dir`).
fn user_config_dir(home: &Path, xdg_config_home: Option<std::ffi::OsString>) -> PathBuf {
    if cfg!(target_os = "macos") {
        return home.join("Library").join("Application Support");
    }
    xdg_config_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

/// The user's own agy config folder: `%AppData%` on Windows, else `user_config_dir`.
fn real_config_dir(real_home: &Path) -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| real_home.join("AppData").join("Roaming"));
    }
    user_config_dir(real_home, std::env::var_os("XDG_CONFIG_HOME"))
}

/// The hidden agy's config folder below the read's own home, as `user_config_dir` names it without
/// `XDG_CONFIG_HOME` (on Windows the `APPDATA` the read sets).
const OWN_CONFIG_PARTS: &[&str] = if cfg!(windows) {
    &["AppData", "Roaming"]
} else if cfg!(target_os = "macos") {
    &["Library", "Application Support"]
} else {
    &[".config"]
};

/// The hidden agy's config folder in the read's own home (`OWN_CONFIG_PARTS`), the `APPDATA` the
/// read sets on Windows.
#[cfg(windows)]
fn own_config_dir(own_home: &Path) -> PathBuf {
    OWN_CONFIG_PARTS
        .iter()
        .fold(own_home.to_path_buf(), |folder, part| folder.join(part))
}

/// The largest account scope file the read copies.
const SCOPE_LIMIT: u64 = 4096;

/// CDXC:AgentProviders 2026-11-29 WHY:
/// agy finds which Google account's keyring entries are its own through `<config folder>/antigravity/credential-user-scope` (authstore `scopeFilePath` is `filepath.Join(os.UserConfigDir(), "antigravity", "credential-user-scope")` in agy 1.5.19, and `savedScope` reads it), and that config folder follows HOME: `~/Library/Application Support` on macOS, `~/.config` on Linux unless `XDG_CONFIG_HOME` is set. With the read's own home and no copy, agy on a Mac or a Linux without `XDG_CONFIG_HOME` knows no account and reads as signed out. So each read copies that one file (an account scope, not a sign-in token) from the real config folder into the own home's, and runs agy without `XDG_CONFIG_HOME` so agy reads the copy and never writes into the real config folder. Without a real file the copy is removed.
///
/// The copy goes only into real folders of the own home (`real_dir_below`), and only a plain file
/// of at most `SCOPE_LIMIT` bytes is copied.
fn copy_saved_scope(real_home: &Path, own_home: &Path) {
    const NAME: &str = "credential-user-scope";
    let real = real_config_dir(real_home).join("antigravity").join(NAME);
    let parts = [OWN_CONFIG_PARTS, &["antigravity"]].concat();
    let Ok(own_folder) = real_dir_below(own_home, &parts) else {
        return;
    };
    let own = own_folder.join(NAME);
    match read_saved_scope(&real) {
        Some(bytes) => {
            let _ = write_private(&own, &bytes);
        }
        None => {
            let _ = std::fs::remove_file(&own);
        }
    }
}

/// The user's account scope file, when it is a plain file (not a link) of at most `SCOPE_LIMIT`
/// bytes.
fn read_saved_scope(real: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(real).ok()?;
    if !meta.is_file() || meta.len() > SCOPE_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(real)
        .ok()?
        .take(SCOPE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= SCOPE_LIMIT).then_some(bytes)
}

/// CDXC:AgentProviders 2026-11-30 WHY:
/// User (W1297 Q5579, "Build it"): Antigravity usage on the Mac. agy keeps its sign-in in the login keychain through go-keyring (one item, service `gemini`, account `antigravity`), which runs `/usr/bin/security find-generic-password` to read it, `add-generic-password -U` to save and `delete-generic-password` to remove. `security` finds keychains from `$HOME`: its search list and default keychain come from `$HOME/Library/Preferences/com.apple.security.plist`, else `$HOME/Library/Keychains/login.keychain`. With the read's own home neither exists, so agy read as signed out (the Mac run of 2026-11-29); `CFFIXED_USER_HOME` does not change that (tried on macOS 27). So each read writes that one preferences file into the read's own home: a search list of only the login keychain under `$HOME`, by its canonical path, and no default keychain. Not the parked link of `~/Library/Keychains`: nothing in the read's home points into the user's keychain folder, and the keychain is named by the path securityd already unlocked, so no unlock is asked. The entry needs the Apple CSP/DL module's id (`{87191ca3-…}`): with the plain CSP's (`ca2`) `security list-keychains` still prints the path but no item is found.
///
/// What the file does and does not do. It only makes `security` under the read's home look in the login keychain. With no default keychain, `add-generic-password` has nowhere to put a new item, so the hidden read creates no new item in the keychain. It does not stop updates: go-keyring saves with `add-generic-password -U`, which finds agy's existing item through the search list and rewrites it in place, so when agy refreshes its access token (it does so from five minutes before the hour) the hidden read writes the new token into the user's real login keychain item, as the user's own agy does (seen on the Mac on 2026-11-30: the read at 55 minutes of token age refreshed it, kept the quota, and the next agy loaded that token; no token file was written in the read's home and the user's agy stayed signed in). It does not stop `delete-generic-password`, which searches the search list: an agy that deletes its sign-in (only its own sign-out does; the read never answers a screen) would delete the user's real one. It does not limit reads to agy's item: any item in the login keychain whose access list lets `/usr/bin/security` read it is readable to anything that runs `security` with this home, as it is to any program the user runs; items that do not trust `security` still ask, and Ghostex answers no prompt. And it is not a sandbox: agy runs as the user, outside any sandbox, and a hostile agy would not need this file to reach the keychain. What protects the user's keychain settings is that the file lives only in the read's own home: every folder from the read's root down to `Library/Preferences` must be a real folder (a link is refused and stops the read), a `Library/Keychains` link there is removed, the file is written beside its name and renamed over it, and a file that cannot be written that way stops the read before agy starts. The user's own `com.apple.security.plist`, search list and default keychain are never written.
///
/// The keychain is the one under `$HOME`, as for `copy_saved_scope`, Switch Google account and `security` itself, not the account's home from the user database (the security review of PR #953, item 2): a gxserver given a home of its own, such as a test server, reaches no real keychain. Its path is canonical, valid UTF-8 and free of control characters (XML 1.0 refuses most and rewrites a carriage return), or the read finds no login keychain and shows signed out; `&`, `<`, `>` and quotes are escaped. Tried on the Mac on 2026-11-30 with agy 1.5.20: the hidden read got agy's quota in about 3 s, with and without the copied account scope, no Keychain prompt showed, and the user's own `com.apple.security.plist` (absent), search list and default keychain were unchanged afterwards. Not used for Antigravity's private profile (acp/antigravity_profile.rs): it keeps the real home, so the keychain was never its problem; macOS taking agy's config folder from the home folder is.
#[cfg(target_os = "macos")]
fn name_login_keychain(root: &Path, real_home: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let home = real_dir_below(root, &["home"])?;
    let library = real_dir_below(&home, &["Library"])?;
    // A link here could hand `security` the user's own keychain folder; only the link goes.
    let keychains = library.join("Keychains");
    if std::fs::symlink_metadata(&keychains).is_ok_and(|meta| meta.file_type().is_symlink()) {
        std::fs::remove_file(&keychains)?;
    }
    let preferences = real_dir_below(&library, &["Preferences"])?;
    let file = preferences.join("com.apple.security.plist");
    let Some(login) = login_keychain(real_home) else {
        return match std::fs::remove_file(&file) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    let escaped = login
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;");
    // The search list entry `security` reads: the Apple CSP/DL module's id and its service type
    // (data and crypto).
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\t<key>DLDBSearchList</key>\n\t<array>\n\t\t<dict>\n\
         \t\t\t<key>DbName</key>\n\t\t\t<string>{escaped}</string>\n\
         \t\t\t<key>GUID</key>\n\t\t\t<string>{{87191ca3-0fc9-11d4-849a-000502b52122}}</string>\n\
         \t\t\t<key>SubserviceType</key>\n\t\t\t<integer>6</integer>\n\
         \t\t</dict>\n\t</array>\n</dict>\n</plist>\n"
    );
    // A new file beside it, renamed over it: a link or a file left at the plist's name is
    // replaced, never written through, and agy never sees half a file.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let temporary = preferences.join(format!(
        ".com.apple.security.plist.{}.{nanos}.tmp",
        std::process::id()
    ));
    let written = write_private(&temporary, body.as_bytes())
        .and_then(|()| std::fs::rename(&temporary, &file));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written?;
    if std::fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file()) {
        Ok(())
    } else {
        Err(Error::other("the keychain search list is not a plain file"))
    }
}

/// The login keychain under `real_home` (`$HOME`, as `security` itself finds it), by its
/// canonical path, or `None` when there is none or its path cannot go into the plist as is: not
/// UTF-8, or holding a control character XML 1.0 refuses or rewrites.
#[cfg(target_os = "macos")]
fn login_keychain(real_home: &Path) -> Option<String> {
    if !real_home.is_absolute() {
        return None;
    }
    let keychains = real_home.join("Library").join("Keychains");
    let found = ["login.keychain-db", "login.keychain"]
        .iter()
        .map(|name| keychains.join(name))
        .find(|path| path.is_file())?;
    let canonical = std::fs::canonicalize(found).ok()?;
    let text = canonical.to_str()?;
    (!text.chars().any(char::is_control)).then(|| text.to_string())
}

/// `base/<parts>` as real folders: each one is made when missing, and any that is a link (on
/// Windows any reparse point, junctions included) or not a folder is refused, so nothing written
/// below it can land outside the read's own folder. `base` itself must be a real folder too.
fn real_dir_below(base: &Path, parts: &[&str]) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    let real_dir = |path: &Path| match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !is_reparse_point(&meta) => Ok(true),
        Ok(_) => Err(Error::other(format!(
            "{} is a link or not a folder",
            path.display()
        ))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    };
    if !real_dir(base)? {
        return Err(Error::from(ErrorKind::NotFound));
    }
    let mut folder = base.to_path_buf();
    for part in parts {
        folder.push(part);
        if !real_dir(&folder)? {
            std::fs::create_dir(&folder)?;
            if !real_dir(&folder)? {
                return Err(Error::from(ErrorKind::NotFound));
            }
        }
    }
    Ok(folder)
}

/// Windows: whether the entry is a reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`, as
/// project_folder_move/fs_ops.rs `is_link` reads it). Elsewhere `symlink_metadata` already tells.
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Keeps the newest `keep` files in `home/<parts>` (agy writes a log per start), by name, which
/// starts with the time. Prunes nothing while any folder on that path is a link (an earlier build
/// linked the user's real agy folder in, and the link may not have been removable), so only files
/// inside the own home are ever deleted.
fn keep_newest(home: &Path, parts: &[&str], keep: usize) {
    let mut folder = home.to_path_buf();
    for part in parts {
        folder.push(part);
        match std::fs::symlink_metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            _ => return,
        }
    }
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(keep);
    for file in files.into_iter().take(extra) {
        let _ = std::fs::remove_file(file);
    }
}

/// `<gxserver cache>/antigravity-usage/`, everything the hidden read uses.
fn folder_root(paths: &GxserverPaths) -> PathBuf {
    paths.app_cache_dir.join(FOLDER)
}

/// Makes `work` a repository root of its own (`.git` with a `HEAD`), so agy's walk up to the
/// repository root stops there and never loads a `.agents` folder above it (the home folder's,
/// or a repository's the cache folder sits in).
fn make_repository_root(work: &Path) -> std::io::Result<()> {
    let git = work.join(".git");
    for folder in ["objects", "refs/heads"] {
        std::fs::create_dir_all(git.join(folder))?;
    }
    let head = git.join("HEAD");
    if !head.is_file() {
        std::fs::write(head, "ref: refs/heads/main\n")?;
    }
    Ok(())
}

/// Removing the Antigravity entry, or an add that failed, removes the folder its reads used (it
/// holds a copy of agy's account scope).
pub(crate) fn forget_folder(paths: &GxserverPaths) {
    // Never under a read that is using it.
    let _one = ONE_AGY.lock().unwrap_or_else(|e| e.into_inner());
    let root = folder_root(paths);
    if std::fs::symlink_metadata(&root).is_ok_and(|meta| meta.is_dir()) {
        let _ = std::fs::remove_dir_all(root);
    }
}

/// The status line command: gxserver itself, which keeps the payload in `status`. On Windows the
/// launcher's name with its extension (`write_status_line_launcher`), which runs the same.
fn status_line_command(exe: &Path, status: &Path) -> String {
    #[cfg(windows)]
    {
        let _ = (exe, status);
        STATUS_LINE_LAUNCHER.to_string()
    }
    #[cfg(not(windows))]
    {
        let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
        format!(
            "{} {STATUS_LINE_COMMAND} {}",
            quote(&exe.to_string_lossy()),
            quote(&status.to_string_lossy())
        )
    }
}

/// `gxserver antigravity-usage-status-line <file>`: agy's status line command for the hidden read.
/// Keeps the JSON agy pipes in when it carries a quota, and prints nothing (agy would show it).
pub(crate) fn run_status_line_hook(args: Vec<String>) -> std::io::Result<()> {
    let Some(target) = args.first().map(PathBuf::from) else {
        return Ok(());
    };
    let mut text = Vec::new();
    std::io::stdin().take(1024 * 1024).read_to_end(&mut text)?;
    let Ok(payload) = serde_json::from_slice::<Value>(&text) else {
        return Ok(());
    };
    if !has_quota(&payload) {
        return Ok(());
    }
    let temporary = target.with_extension("json.tmp");
    write_private(&temporary, &text)?;
    std::fs::rename(&temporary, &target)
}

/// Writes a file only this user may read (0600 on Mac and Linux): the copied account scope, the
/// status agy hands its status line (it holds the account's email), and the read's own settings,
/// MCP list and launcher.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    crate::platform::owner_only::restrict_file(path);
    file.write_all(bytes)
}

/// The quota agy's status line got: `{bucket id: {remaining_fraction, reset_time, disabled}}`. The
/// Gemini 5h and weekly buckets are the account's own `5h` and `7d` windows; every other family
/// (`3p-*`: Claude and GPT) gets the same windows scoped to its name ("Claude/GPT 5h"), as Claude's
/// Sonnet and Codex's Spark limits are.
fn map(status: &Value) -> Reading {
    let mut main = Vec::new();
    let mut scoped = Vec::new();
    let empty = serde_json::Map::new();
    let quota = status["quota"].as_object().unwrap_or(&empty);
    for (id, bucket) in quota {
        if bucket["disabled"].as_bool() == Some(true) {
            continue;
        }
        let Some((family, short, seconds)) = bucket_window(id) else {
            continue;
        };
        let resets_at = reset_time(bucket);
        let Some(used_percent) = used_percent(bucket, resets_at.is_some()) else {
            continue;
        };
        let model = (!family.eq_ignore_ascii_case("gemini")).then(|| family_name(family));
        let window = UsageWindow {
            id: match (&model, short) {
                (None, "5h") => "fiveHour".into(),
                (None, _) => "sevenDay".into(),
                (Some(_), _) => id.clone(),
            },
            label: match &model {
                Some(model) => format!("{model} {short}"),
                None => short.into(),
            },
            used_percent,
            limit_window_seconds: Some(seconds),
            resets_at,
            model: model.clone(),
        };
        if model.is_some() {
            scoped.push(window);
        } else if !main.iter().any(|w: &UsageWindow| w.id == window.id) {
            main.push(window);
        }
    }
    main.sort_by_key(|window| window.id != "fiveHour");
    scoped.sort_by(|a, b| {
        (a.model.as_deref(), a.limit_window_seconds)
            .cmp(&(b.model.as_deref(), b.limit_window_seconds))
    });
    let mut usage = main;
    usage.extend(scoped);
    let plan = status["plan_tier"]
        .as_str()
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
        .map(str::to_string);
    Reading {
        usage,
        plan,
        details: Vec::new(),
    }
}

/// Used percent for one Antigravity bucket.
///
/// Proto3 JSON omits zero-valued floats, so a bucket that is completely exhausted (0% left) can
/// omit `remaining_fraction` while still reporting a non-epoch `reset_time`.
fn used_percent(bucket: &Value, has_reset_time: bool) -> Option<f64> {
    if let Some(left) = http::number(&bucket["remaining_fraction"]) {
        return Some(http::clamp_percent(
            ((1.0 - left.clamp(0.0, 1.0)) * 100.0).round(),
        ));
    }
    if let Some(used) = http::number(&bucket["used_fraction"]) {
        return Some(http::clamp_percent((used.clamp(0.0, 1.0) * 100.0).round()));
    }
    if let Some(left) = http::number(&bucket["remaining_percent"]) {
        return Some(http::clamp_percent(
            (100.0 - left.clamp(0.0, 100.0)).round(),
        ));
    }
    if let Some(used) = http::number(&bucket["used_percent"]) {
        return Some(http::clamp_percent(used.clamp(0.0, 100.0).round()));
    }
    has_reset_time.then_some(100.0)
}

/// When a bucket resets; agy writes the epoch for a window nothing has used yet.
fn reset_time(bucket: &Value) -> Option<String> {
    let text = bucket["reset_time"].as_str()?;
    let at = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    (at.timestamp() > 0).then(|| text.to_string())
}

/// A bucket id's family and window: `gemini-5h`, `gemini-7d`, `3p-weekly`, `gemini-pro-7d`.
fn bucket_window(id: &str) -> Option<(&str, &'static str, i64)> {
    let lower = id.to_ascii_lowercase();
    if lower.ends_with("-5h") {
        let family = &id[..id.len() - 3];
        (!family.is_empty()).then_some((family, "5h", 5 * 3600))
    } else if lower.ends_with("-weekly") {
        let family = &id[..id.len() - 7];
        (!family.is_empty()).then_some((family, "7d", 7 * 86400))
    } else if lower.ends_with("-7d") {
        let family = &id[..id.len() - 3];
        (!family.is_empty()).then_some((family, "7d", 7 * 86400))
    } else {
        None
    }
}

/// The short name a non-Gemini family's windows carry: "Claude/GPT" for the third-party models.
fn family_name(family: &str) -> String {
    match family.to_ascii_lowercase().as_str() {
        "3p" => "Claude/GPT".into(),
        "gpt" => "GPT".into(),
        _ => {
            let formatted: Vec<String> = family
                .split(['-', '_'])
                .filter(|part| !part.is_empty())
                .map(|part| {
                    if part.eq_ignore_ascii_case("gpt") {
                        "GPT".into()
                    } else if part.eq_ignore_ascii_case("3p") {
                        "Claude/GPT".into()
                    } else {
                        let mut chars = part.chars();
                        chars
                            .next()
                            .map(|first| first.to_uppercase().chain(chars).collect())
                            .unwrap_or_default()
                    }
                })
                .collect();
            if formatted.is_empty() {
                "Other".into()
            } else {
                formatted.join(" ")
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn file_login_reads_only_the_current_disposable_copy() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let paths = crate::paths::get_gxserver_paths(Some(home.to_owned()));
    let cli = home.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&cli).unwrap();
    let login = cli.join("antigravity-oauth-token");
    let program = home.join("agy");
    std::fs::write(&program, r#"#!/bin/sh
set -eu
if [ "$1" = "--settings" ]; then echo 'Not signed in'; exit 1; fi
test "$*" = "usage --json"
test "$(cat "$HOME/.gemini/config/mcp_config.json")" = '{"mcpServers":{}}'
test ! -e "$HOME/.gemini/antigravity-cli/settings.json"
file="$HOME/.gemini/antigravity-cli/antigravity-oauth-token"
test ! -L "$file"
test "$(stat -c %a "$file")" = 600
account=$(cat "$file")
if [ "$account" = unavailable ]; then exit 1; fi
echo rewritten > "$file"
echo "$HOME" > "$0.last"
printf '{"command":{"name":"usage","data":{"groups":[{"buckets":[{"id":"gemini-5h","remaining_fraction":0.75}]}],"email":"%s"}}}\n' "$account"
"#).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(cli.join("settings.json"), "private").unwrap();
    let folder = Folder::prepare(&paths, home).unwrap();
    let cached = folder
        .home
        .join(".gemini/antigravity-cli/antigravity-oauth-token");
    std::os::unix::fs::symlink(&login, &cached).unwrap();
    let folder = Folder::prepare(&paths, home).unwrap();
    assert!(cached.symlink_metadata().is_err());
    let program = program.to_str().unwrap();
    let read = || match status_line_read(program, &folder, home) {
        Err(Failure::FileLogin) => retry_file_login(program, home, false),
        result => result,
    };
    for account in ["first@example.invalid", "second@example.invalid"] {
        write_private(&login, account.as_bytes()).unwrap();
        let status = read().unwrap();
        assert_eq!(status_email(&status), account);
        assert_eq!(status["quota"]["gemini-5h"]["remaining_fraction"], 0.75);
        assert_eq!(std::fs::read_to_string(&login).unwrap(), account);
        let last = std::fs::read_to_string(home.join("agy.last")).unwrap();
        assert!(!Path::new(last.trim()).exists());
    }
    let old = UsageAccount {
        id: "removed".into(),
        provider: UsageProvider::Antigravity,
        identity: IDENTITY.into(),
        name: "old@example.invalid".into(),
        email: "old@example.invalid".into(),
        user_disabled: false,
        show_in_titlebar: false,
        credential: Credential::default(),
    };
    let stale = login_generation().wrapping_sub(1);
    finish_refresh(&paths, &old, stale, Ok(json!({"ghostexFileLogin":true})));
    assert!(super::reading(&old.id).is_none());
    super::keep_reading(
        &old.id,
        super::fresh_reading(map(
            &json!({"quota":{"gemini-5h":{"remaining_fraction":0.75}}}),
        )),
    );
    assert!(!super::reading(&old.id).unwrap().usage.is_empty());
    super::publish(&paths, &old, Err(Failure::Unavailable(NO_USAGE.into())));
    assert!(super::reading(&old.id).unwrap().usage.is_empty());
    super::forget_reading(&old.id);
    assert!(matches!(
        apply_status(&paths, &old, json!({"ghostexFileLogin":true})),
        Err(Failure::Unavailable(_))
    ));
    write_private(&login, b"unavailable").unwrap();
    assert!(matches!(read(), Err(Failure::Unavailable(_))));
    assert!(matches!(
        retry_file_login(program, home, true),
        Err(Failure::FileLogin)
    ));
    std::fs::hard_link(&login, home.join("other")).unwrap();
    assert!(matches!(read(), Err(Failure::FileLogin)));
    std::fs::remove_file(login).unwrap();
    assert!(matches!(read(), Err(Failure::NeedsSignIn(_))));
}
