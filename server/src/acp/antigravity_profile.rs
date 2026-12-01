//! The private profile a Native Antigravity chat can run in: a `.gemini` folder of Ghostex's own
//! (its chats and settings) and an environment without the Google keys gxserver inherited. Its
//! sign-in is this computer's Antigravity sign-in.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User, on the agent GUI comparison page (W1264, item 7): "Run Native agy in its own private profile: strip inherited Google keys (GEMINI_API_KEY, GOOGLE_APPLICATION_CREDENTIALS), one sign-in per profile, link in only skills and AGENTS.md (this also stops user-level custom agents, the 4x billing)". On the mockup page (Q5525 option A, Q5535): a switch in Settings > Agents > Antigravity with the profile's account under it, "OFF until turned on"; off, Native Antigravity runs exactly as before. The profile's own Google sign-in is this later decision; the Q188 one in accounts/usage_only/antigravity.rs ("No side-by-side sign-ins") is about the Settings > Accounts entry, which stays the user's own agy.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! What agy 1.5.20 takes (`agy acp --help`, and a run of the real agy with no login in a scratch home): `--gemini-dir <absolute folder>` puts everything agy keeps and loads for a user there (`config/`: custom agents, plugins, hooks, MCP servers, rules, skills; `AGENTS.md`; `antigravity-cli/`: settings, conversations, step logs) and leaves the user's `~/.gemini` untouched. A relative folder also lands under the home folder, but agy's launcher then logs "must be an absolute path … falling back to default", so it is passed absolute. `--cli_dir_name` and `--app-data-dir` only rename folders inside it and are not passed. The interactive `agy` has no `--gemini-dir`, so Terminal view cannot open a conversation that lives in the profile (host.rs refuses the switch).
//! The sign-in is not under that folder: agy finds its Google account through `<config folder>/antigravity/credential-user-scope` and the system keyring (accounts/usage_only/antigravity.rs `copy_saved_scope`), and its config folder is `$XDG_CONFIG_HOME` on Linux (the real agy's log: "Using file-based secret storage at <XDG_CONFIG_HOME>/antigravity/plugin-secrets.json"). So the profile's agy gets a config folder of its own, `~/.gemini-profiles/ghostex-config` (this was meant to give it a sign-in of its own; it does not, see the 2026-11-30 notes below). Commands the agent runs inherit that variable, so the user's other config folders (`gh`, `git` and the rest) are linked in beside agy's; one a command makes there for the first time stays in the profile. HOME stays the user's: a home of Ghostex's own (what the hidden usage read uses) would also hide `~/.gitconfig`, the toolchains and every other login.
//! Linux only: macOS takes its config folder from the home folder, not `XDG_CONFIG_HOME`, and nothing here was tried on Windows.
//!
//! CDXC:Security 2026-11-30 WHY:
//! Fable's security review of the profile (PR #888), and what the profile is and is not. It is where a new Native Antigravity chat starts while the switch is on, not a wall around the agent: a Terminal-based chat, a conversation that lives in the user's own folder, or `agy` typed in a shell still run the user's own agy. agy's own sign-out is never run for the profile: it deletes the keyring entry the user's own agy uses. And the profile is refused on a computer where agy would keep the token in a file instead (no reachable keyring, SSH, a container, WSL: `keyring_problem`), because nobody has seen where that file goes and the sign-in runs without `--gemini-dir`.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION:
//! User, asked what to do about the profile's sign-in after the real run below (Q275): "Fix the wording". The switch and the Profile account row stay as shipped (Q5538, Q259: "land it exactly as the shipped page showed it"); Settings, the guide and the chat's card say that the profile keeps its own chats and settings and uses this computer's Antigravity sign-in.
//!
//! CDXC:AgentProviders 2026-11-30 WHY:
//! One real run of agy 1.5.20 on a computer with a keyring (the run the user allowed, Q249): agy keeps its Google sign-in in a single keyring entry (`service: gemini`, `username: antigravity`), not one per Google account and not per config folder, so every agy on the computer that reaches the keyring is signed in as the same account. A profile with a fresh config folder read as signed in within seconds, and agy wrote `antigravity/credential-user-scope` there itself. Deleting that file (`sign_out`) does not sign the profile out, and signing it in with another account would replace the one entry, the user's own agy's too. So the profile has its own `.gemini` folder and environment, not its own sign-in.
//! SEE-ALSO: server/src/acp/host.rs (`run` starts agy with it), server/src/session_chat_antigravity_mirror.rs (`antigravity_app_data_dir_for`: readers follow a conversation to the folder it lives in), server/src/agent_sign_in.rs (`antigravity-profile`: its sign-in state, sign-in and sign-out), packages/settings-catalog/src/pages/agents.rs (`antigravityPrivateProfile`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::session_chat_antigravity_mirror::is_safe_antigravity_session_id;

/// The setting that turns the profile on for Native Antigravity chats started from then on.
pub(crate) const SETTING: &str = "antigravityPrivateProfile";
/// The id the profile's sign-in goes by in `/api/agentSignIn` (agent_sign_in.rs).
pub(crate) const SIGN_IN_AGENT: &str = "antigravity-profile";

/// The folder both of the profile's folders sit in, under the home folder.
const ROOT: &str = ".gemini-profiles";
/// The profile's `.gemini` folder.
const GEMINI: &str = "ghostex";
/// The profile's config folder (`XDG_CONFIG_HOME` for its agy), beside the `.gemini` one so agy
/// never reads it as part of that.
const CONFIG: &str = "ghostex-config";
/// agy's application data folder inside a `.gemini` folder (`--app-data-dir`'s default).
const APP_DATA: &str = "antigravity-cli";
/// agy's own folder inside a config folder: its account scope and file-kept secrets.
const AGY_CONFIG: &str = "antigravity";
/// The file in that folder that says which Google account's keyring entries are this agy's
/// (accounts/usage_only/antigravity.rs `copy_saved_scope`). Without it agy knows no account.
const SCOPE_FILE: &str = "credential-user-scope";

/// What the user's `~/.gemini` gives the profile, as links: their own instructions and skills.
/// Custom agents, plugins, hooks, MCP servers, rules and settings are not linked.
#[cfg(unix)]
const LINKED: [&[&str]; 5] = [
    &["AGENTS.md"],
    &["skills"],
    &["config", "skills"],
    &["config", "skills.json"],
    &[APP_DATA, "skills"],
];

/// CDXC:Security 2026-11-30 WHY:
/// The variables a profile agy never inherits, so the session runs on this computer's Antigravity sign-in and nothing gxserver's environment happened to hold: a Gemini or Google API key, a token or account scope handed in directly (`JETSKI_OAUTH_TOKEN`, `ANTIGRAVITY_CREDENTIAL_SCOPE`), Application Default Credentials and the project they bill, the switches that send model calls somewhere else (`GOOGLE_GEMINI_BASE_URL`, `CLOUD_CODE_URL`, agy's gateway variables), and the ones that move agy's folders away from the profile (`ANTIGRAVITY_GEMINI_DIR`, `ANTIGRAVITY_APP_DATA_DIR`). Whole families go, as for the hidden agy of the usage read (accounts/usage_only/antigravity.rs `kept_variables`), because the first list of eleven names missed about thirty that agy 1.5.20 knows (the security review of PR #888). This covers variables only: files such as `~/.config/gcloud` stay where they are. Commands the agent runs lose the variables too; that is the cost of agy not seeing them.
const DROPPED_PREFIXES: [&str; 9] = [
    "GEMINI_",
    "GOOGLE_",
    "GCLOUD_",
    "CLOUDSDK_",
    "AGY_",
    "ANTIGRAVITY_",
    "JETSKI_",
    "AICODE_",
    "BAICODE_",
];
const DROPPED: [&str; 3] = ["CLOUD_CODE_URL", "CRM_ENDPOINT_URL", "GCE_METADATA_HOST"];

/// Set by a Native host that started its agy in the profile, so the conversation it is about to
/// create is looked for there before agy has written its first file.
static HOST_USES_PROFILE: AtomicBool = AtomicBool::new(false);

/// Whether this computer can run the profile at all (see the module's last WHY line).
pub(crate) fn supported_here() -> bool {
    cfg!(target_os = "linux")
}

/// The profile's `.gemini` folder.
pub(crate) fn gemini_dir(home: &Path) -> PathBuf {
    home.join(ROOT).join(GEMINI)
}

/// agy's application data folder inside the profile (conversations, step logs, settings).
pub(crate) fn app_data_dir(home: &Path) -> PathBuf {
    gemini_dir(home).join(APP_DATA)
}

/// The profile's config folder, where its agy keeps its sign-in.
pub(crate) fn config_home(home: &Path) -> PathBuf {
    home.join(ROOT).join(CONFIG)
}

fn holds(app_data: &Path, conversation_id: &str) -> bool {
    is_safe_antigravity_session_id(conversation_id)
        && (app_data
            .join("conversations")
            .join(format!("{conversation_id}.db"))
            .is_file()
            || app_data.join("brain").join(conversation_id).is_dir())
}

/// Whether the conversation was made in the profile.
pub(crate) fn holds_conversation(home: &Path, conversation_id: &str) -> bool {
    holds(&app_data_dir(home), conversation_id)
}

fn real_holds_conversation(home: &Path, conversation_id: &str) -> bool {
    holds(&home.join(".gemini").join(APP_DATA), conversation_id)
}

/// Whether readers look for the conversation in the profile: it is there already, or this process
/// is the Native host that started agy in the profile and agy has not written it anywhere yet.
pub(crate) fn serves_conversation(home: &Path, conversation_id: &str) -> bool {
    holds_conversation(home, conversation_id)
        || (HOST_USES_PROFILE.load(Ordering::Relaxed)
            && !real_holds_conversation(home, conversation_id))
}

/// Whether the setting is on, on a computer that can run the profile, while Settings offers it
/// (off while hidden: settings-catalog availability.rs `NOT_OFFERED`).
pub(crate) fn turned_on() -> bool {
    supported_here()
        && ghostex_settings_catalog::availability::offered(SETTING)
        && crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(None))
            .as_ref()
            .and_then(|settings| settings.get(SETTING))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// Whether a Native Antigravity chat starts its agy in the profile. A conversation is resumed (or
/// forked) where it lives, whatever the setting says now: agy finds it nowhere else. A new one
/// follows the setting.
pub(crate) fn used_for(home: &Path, resume_id: Option<&str>) -> bool {
    if !supported_here() {
        return false;
    }
    match resume_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) if holds_conversation(home, id) => true,
        Some(id) if real_holds_conversation(home, id) => false,
        _ => turned_on(),
    }
}

/// Called once by the Native host that starts its agy in the profile.
pub(crate) fn mark_host() {
    HOST_USES_PROFILE.store(true, Ordering::Relaxed);
}

/// The profile's application data folder, in a Native host whose agy runs in the profile.
pub(crate) fn host_app_data_dir() -> Option<PathBuf> {
    HOST_USES_PROFILE
        .load(Ordering::Relaxed)
        .then(|| app_data_dir(&crate::resume_lookup::home_dir()))
}

/// The arguments after `agy` for a profile chat: the ACP server on stdio, with its Gemini files in
/// the profile's folder.
pub(crate) fn launch_args(home: &Path) -> Vec<String> {
    vec![
        "acp".to_string(),
        "--stdio".to_string(),
        "--gemini-dir".to_string(),
        gemini_dir(home).to_string_lossy().into_owned(),
    ]
}

fn is_dropped(name: &str) -> bool {
    // agy's updater switch is the one `AGY_` variable that stays as it was: it holds no key,
    // account or address, and Ghostex sets it itself for the agy it runs in the background.
    name != crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF.0
        && (DROPPED.contains(&name)
            || DROPPED_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix)))
}

/// What a profile agy's environment differs by from this process's: the variables it is started
/// without, and its own config folder. Every agy that acts for the profile gets these: the chat's
/// ACP server, the sign-in, the sign-in check and the sign-out.
pub(crate) fn environment(home: &Path) -> (Vec<OsString>, (&'static str, PathBuf)) {
    let dropped = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_str().is_some_and(is_dropped))
        .collect();
    (dropped, ("XDG_CONFIG_HOME", config_home(home)))
}

/// Why the profile cannot be used on this computer now, in words for the user.
pub(crate) const NO_KEYRING: &str = "This chat can't open on this computer: it needs a keyring, and Ghostex can't reach one here (over SSH, in a container or WSL, or with no keyring running). Start a new chat to keep going.";

/// CDXC:Security 2026-11-30 WHY:
/// Whether an agy started from this process would keep its sign-in somewhere other than the system keyring, and so why the profile is refused: see the module's Security note. agy 1.5.20 bypasses the keyring without a D-Bus session bus and has detectors for remote sessions, containers and WSL (names and changelog text in its binary; the exact rules were not run). Each of those is checked here and any one refuses, and the keyring itself is asked the way a keyring client asks it (a Secret Service session, which shows the user nothing).
pub(crate) fn keyring_problem() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        let remote = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
            .iter()
            .any(|name| set(name));
        let wsl = set("WSL_DISTRO_NAME")
            || set("WSL_INTEROP")
            || std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"));
        let container = set("container")
            || Path::new("/.dockerenv").exists()
            || Path::new("/run/.containerenv").exists();
        (remote || wsl || container || !ghostex_owner_keys::secret_service_reachable())
            .then_some(NO_KEYRING)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Some(NO_KEYRING)
    }
}

/// Whether the profile's agy has ever been given a config folder (a sign-in or a chat made it).
/// Until then the profile has no account, and nothing needs to run to know that.
pub(crate) fn has_config_folder(home: &Path) -> bool {
    std::fs::symlink_metadata(config_home(home).join(AGY_CONFIG)).is_ok_and(|meta| meta.is_dir())
}

/// What `agy acp` prints when it does not know `--gemini-dir` (an agy older than the profile
/// needs), turned into what to do about it.
pub(crate) fn unknown_flag_message(stderr: &str) -> Option<&'static str> {
    let lower = stderr.to_ascii_lowercase();
    (lower.contains("flags provided but not defined") && lower.contains("gemini-dir")).then_some(
        "This Antigravity is too old for its private profile. Update Antigravity to 1.5.20 or newer and try again.",
    )
}

/// Why Terminal view cannot take over a chat that runs in the profile.
pub(crate) const NO_TERMINAL: &str = "This chat runs in Antigravity's private profile, which Terminal view can't open. Start a new chat to use the terminal.";

/// CDXC:Security 2026-11-30 WHY:
/// Why this session cannot become, or be resumed as, a Terminal-based chat: it is an Antigravity chat whose conversation lives in the private profile. The interactive agy has no `--gemini-dir`, so it would start in the user's own `.gemini` with the full environment, not find the conversation, and fail or quietly begin a new one outside the profile. The running Native host already refused the switch; the security review of PR #888 found a sleeping chat was not covered, so the switch (acp/channel.rs `switch_to_cli`) and every resume plan (agents/resume_plan.rs) ask here too.
pub(crate) fn terminal_refusal(session: &Value) -> Option<&'static str> {
    if !supported_here() {
        return None;
    }
    let antigravity =
        super::resolve_native_family_for_session(session).as_deref() == Some("antigravity");
    let conversation = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    (antigravity && holds_conversation(&crate::resume_lookup::home_dir(), conversation))
        .then_some(NO_TERMINAL)
}

/// What a profile chat's sign-in card says: Antigravity is signed out on this computer, and
/// Settings > Accounts' Antigravity entry signs it in (the profile uses this computer's sign-in).
pub(crate) const SIGN_IN_DETAIL: &str = "Antigravity isn't signed in on this computer. Sign in under Settings > Accounts > Antigravity, then press Try again.";

#[cfg(unix)]
fn refused(what: &str, path: &Path) -> std::io::Error {
    std::io::Error::other(format!(
        "Antigravity's private profile can't be used: {} {what}.",
        path.display()
    ))
}

/// What a start finds where a folder of the profile should be.
#[cfg(unix)]
fn wrong_kind(dir: &Path, fallback: std::io::Error) -> std::io::Error {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => refused("is a link", dir),
        Ok(meta) if !meta.is_dir() => refused("is not a folder", dir),
        _ => fallback,
    }
}

/// CDXC:Security 2026-11-30 WHY:
/// Makes `dir` a folder of this account's own, private to it. A link there is refused, never followed: a link to the user's real `.gemini` (or its `config`, or agy's own config folder) would hand agy everything the profile leaves out. A new folder is made private in the one step; an existing one is opened without following a link and its mode is set on that open folder, not by name, so a link swapped in after the check cannot send the mode change to its target (the security review of PR #888).
#[cfg(unix)]
fn own_folder(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let folder = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(dir)
        .map_err(|error| wrong_kind(dir, error))?;
    folder.set_permissions(std::fs::Permissions::from_mode(0o700))
}

/// The folder both of the profile's folders sit in. Ghostex makes it private when it makes it;
/// one the user already had (for something else) keeps its mode, and only has to be a real folder.
#[cfg(unix)]
fn root_folder(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            match std::fs::symlink_metadata(dir) {
                Ok(meta) if meta.is_dir() => Ok(()),
                _ => Err(wrong_kind(dir, error)),
            }
        }
        Err(error) => Err(error),
    }
}

/// Refuses a link at `path`. Nothing there is fine.
#[cfg(unix)]
fn not_a_link(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(refused("is a link", path)),
        _ => Ok(()),
    }
}

/// Points `link` at `target` when the user has one, and removes a link Ghostex made when they do
/// not (agy fails on a link to nothing). A real file, or a folder with something in it, that sits
/// where the link goes is left alone: it is the profile's own.
#[cfg(unix)]
fn link_in(target: &Path, link: &Path) -> std::io::Result<()> {
    let linked = std::fs::read_link(link).ok();
    if std::fs::metadata(target).is_err() {
        if linked.is_some() {
            std::fs::remove_file(link)?;
        }
        return Ok(());
    }
    if linked.as_deref() == Some(target) {
        return Ok(());
    }
    match std::fs::symlink_metadata(link) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::remove_file(link)?,
        // agy makes its skills folders itself on a start without the link; an empty one goes.
        Ok(meta) if meta.is_dir() => {
            if std::fs::remove_dir(link).is_err() {
                return Ok(());
            }
        }
        Ok(_) => return Ok(()),
        Err(_) => {}
    }
    std::os::unix::fs::symlink(target, link)
}

/// The user's own config folder: `$XDG_CONFIG_HOME` when it is absolute, else `~/.config`.
#[cfg(unix)]
fn user_config_dir(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

/// Links every entry of the user's config folder into the profile's, except agy's own (the
/// profile's sign-in lives in a real folder there), and drops links to entries that are gone.
#[cfg(unix)]
fn link_config(real: &Path, own: &Path) -> std::io::Result<()> {
    // A `ghostex` command the profile's agent runs inherits the profile's config folder as its
    // own: there is nothing of the user's to link then, and linking would point entries at
    // themselves.
    if real == own || std::fs::canonicalize(real).ok() == std::fs::canonicalize(own).ok() {
        return Ok(());
    }
    for entry in std::fs::read_dir(own)?.flatten() {
        let path = entry.path();
        let link = std::fs::read_link(&path).is_ok();
        let gone = link && std::fs::metadata(&path).is_err();
        if gone || (link && entry.file_name() == AGY_CONFIG) {
            std::fs::remove_file(&path)?;
        }
    }
    let Ok(entries) = std::fs::read_dir(real) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == AGY_CONFIG {
            continue;
        }
        link_in(&entry.path(), &own.join(&name))?;
    }
    Ok(())
}

/// What the profile leaves out of the user's `.gemini`, and where agy keeps a conversation: a link
/// at any of these would bring it in, or put the profile's conversations in a folder of the
/// user's, so a start refuses one.
#[cfg(unix)]
const NEVER_LINKED: [&[&str]; 10] = [
    &["GEMINI.md"],
    &["config", "agents"],
    &["config", "plugins"],
    &["config", "rules"],
    &["config", "hooks.json"],
    &["config", "mcp_config.json"],
    &["config", "config.json"],
    &[APP_DATA, "settings.json"],
    &[APP_DATA, "conversations"],
    &[APP_DATA, "brain"],
];

/// Makes the profile ready for a start: its folders, private to this account, the links to the
/// user's instructions and skills, and its config folder with the user's other config folders
/// linked in. Nothing in the user's real `.gemini` or config folder is written by this (the links
/// to the user's skills and `AGENTS.md` are the user's own files, which agy can then write).
pub(crate) fn prepare(home: &Path) -> std::io::Result<()> {
    #[cfg(not(unix))]
    {
        let _ = home;
        Err(std::io::Error::other(
            "Antigravity's private profile works only on Linux.",
        ))
    }
    #[cfg(unix)]
    {
        // Without a known home folder (resume_lookup.rs falls back to `.`) the profile would land
        // in whatever folder this process runs in, and agy takes `--gemini-dir` only absolute.
        if !home.is_absolute() {
            return Err(std::io::Error::other(
                "Antigravity's private profile can't be used: Ghostex couldn't find this account's home folder.",
            ));
        }
        let join = |root: &Path, parts: &[&str]| {
            parts
                .iter()
                .fold(root.to_path_buf(), |dir, part| dir.join(part))
        };
        let own = gemini_dir(home);
        root_folder(&home.join(ROOT))?;
        own_folder(&own)?;
        own_folder(&own.join("config"))?;
        own_folder(&own.join(APP_DATA))?;
        for parts in NEVER_LINKED {
            not_a_link(&join(&own, parts))?;
        }
        let real = home.join(".gemini");
        for parts in LINKED {
            link_in(&join(&real, parts), &join(&own, parts))?;
        }
        let config = config_home(home);
        own_folder(&config)?;
        link_config(&user_config_dir(home), &config)?;
        let agy_config = config.join(AGY_CONFIG);
        own_folder(&agy_config)?;
        // agy's own config folder holds the profile's account: nothing in it may be a link (to
        // the user's own account scope, for one).
        for entry in std::fs::read_dir(&agy_config)?.flatten() {
            not_a_link(&entry.path())?;
        }
        Ok(())
    }
}

/// CDXC:Security 2026-11-30 WHY:
/// Deletes the profile's account scope file, which agy keeps in the profile's config folder. On a real agy this does not sign the profile out (the 2026-11-30 note on the module: the sign-in is one keyring entry for the whole computer, and agy writes the file again); it is what the row's Sign out does without touching the user's own agy. agy's own sign-out is never used for this (the first build ran it over ACP): it deletes the keyring entry of that Google account, which the user's own agy shares when both are signed in with the same account, so Sign out on the profile's row would have signed Antigravity out everywhere on this computer (the security review of PR #888). Nothing outside the profile is touched and no agy is started. The keyring entry stays: it is the account's, not the profile's. A chat already running keeps its sign-in until it restarts.
pub(crate) fn sign_out(home: &Path) -> Result<(), String> {
    if !supported_here() {
        return Err("Antigravity's private profile works only on Linux.".to_string());
    }
    let agy_config = config_home(home).join(AGY_CONFIG);
    // Never through a link: the file deleted is the profile's own.
    for dir in [home.join(ROOT), config_home(home), agy_config.clone()] {
        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "Antigravity's private profile can't be signed out: {} is not a folder of its own.",
                    dir.display()
                ));
            }
            // No folder yet: the profile was never signed in.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.to_string()),
        }
    }
    match std::fs::remove_file(agy_config.join(SCOPE_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Ghostex couldn't sign the private profile out: {error}"
        )),
    }
}
