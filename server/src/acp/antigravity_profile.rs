//! The private profile a Native Antigravity chat can run in: a `.gemini` folder and a sign-in of
//! Ghostex's own, and an environment without the Google keys gxserver inherited.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User, on the agent GUI comparison page (W1264, item 7): "Run Native agy in its own private profile: strip inherited Google keys (GEMINI_API_KEY, GOOGLE_APPLICATION_CREDENTIALS), one sign-in per profile, link in only skills and AGENTS.md (this also stops user-level custom agents, the 4x billing)". On the mockup page (Q5525 option A, Q5535): a switch in Settings > Agents > Antigravity with the profile's account under it, "OFF until turned on"; off, Native Antigravity runs exactly as before. The profile's own Google sign-in is this later decision; the Q188 one in accounts/usage_only/antigravity.rs ("No side-by-side sign-ins") is about the Settings > Accounts entry, which stays the user's own agy.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! What agy 1.5.20 takes (`agy acp --help`, and a run of the real agy with no login in a scratch home): `--gemini-dir <absolute folder>` puts everything agy keeps and loads for a user there (`config/`: custom agents, plugins, hooks, MCP servers, rules, skills; `AGENTS.md`; `antigravity-cli/`: settings, conversations, step logs) and leaves the user's `~/.gemini` untouched. A relative folder also lands under the home folder, but agy's launcher then logs "must be an absolute path … falling back to default", so it is passed absolute. `--cli_dir_name` and `--app-data-dir` only rename folders inside it and are not passed. The interactive `agy` has no `--gemini-dir`, so Terminal view cannot open a conversation that lives in the profile (host.rs refuses the switch).
//! The sign-in is not under that folder: agy finds its Google account through `<config folder>/antigravity/credential-user-scope` and the system keyring (accounts/usage_only/antigravity.rs `copy_saved_scope`), and its config folder is `$XDG_CONFIG_HOME` on Linux (the real agy's log: "Using file-based secret storage at <XDG_CONFIG_HOME>/antigravity/plugin-secrets.json"). So the profile's agy gets a config folder of its own, `~/.gemini-profiles/ghostex-config`, where it starts signed out and keeps the account the user signs it in with. Commands the agent runs inherit that variable, so the user's other config folders (`gh`, `git` and the rest) are linked in beside agy's; one a command makes there for the first time stays in the profile. HOME stays the user's: a home of Ghostex's own (what the hidden usage read uses) would also hide `~/.gitconfig`, the toolchains and every other login.
//! Linux only: macOS takes its config folder from the home folder, not `XDG_CONFIG_HOME`, and nothing here was tried on Windows.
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
#[cfg(unix)]
const AGY_CONFIG: &str = "antigravity";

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

/// CDXC:Security 2026-11-29 WHY:
/// The variables a profile agy never inherits, so the session runs on the sign-in the profile shows and nothing gxserver's environment happened to hold: a Gemini or Google API key, Application Default Credentials and the project they bill (`AGY_ADC_AUTH` makes agy use them), and the switches that send model calls somewhere else (`GOOGLE_GEMINI_BASE_URL`, agy's gateway variables). Names are from Antigravity's sign-in docs and the variables agy 1.5.20 reads. Commands the agent runs lose them too; that is the cost of agy not seeing them.
const DROPPED: [&str; 11] = [
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_GENAI_USE_VERTEXAI",
    "GOOGLE_GEMINI_BASE_URL",
    "GCLOUD_PROJECT",
    "CLOUDSDK_CORE_PROJECT",
    "AGY_ADC_AUTH",
];
const DROPPED_PREFIXES: [&str; 2] = ["AGY_ACP_", "AGY_LLM_GATEWAY_"];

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

/// Whether the setting is on, on a computer that can run the profile.
pub(crate) fn turned_on() -> bool {
    supported_here()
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
    DROPPED.contains(&name)
        || DROPPED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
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

/// What a profile chat's sign-in card says: the profile has its own sign-in, in Settings.
pub(crate) const SIGN_IN_DETAIL: &str = "Antigravity's private profile isn't signed in. Sign it in under Settings > Agents > Antigravity, then press Try again.";

#[cfg(unix)]
fn refused(what: &str, path: &Path) -> std::io::Error {
    std::io::Error::other(format!(
        "Antigravity's private profile can't be used: {} {what}.",
        path.display()
    ))
}

/// Makes `dir` a folder of this account's own. A link there is refused, never followed: a link to
/// the user's real `.gemini` (or its `config`, or agy's own config folder) would hand agy
/// everything the profile leaves out.
#[cfg(unix)]
fn own_folder(dir: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => return Err(refused("is a link", dir)),
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(refused("is not a folder", dir)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(dir)?;
        }
        Err(error) => return Err(error),
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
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

/// Makes the profile ready for a start: its folders, private to this account, the links to the
/// user's instructions and skills, and its config folder with the user's other config folders
/// linked in. Nothing in the user's real `.gemini` or config folder is written.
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
        let own = gemini_dir(home);
        own_folder(&home.join(ROOT))?;
        own_folder(&own)?;
        own_folder(&own.join("config"))?;
        own_folder(&own.join(APP_DATA))?;
        let real = home.join(".gemini");
        for parts in LINKED {
            let join = |root: &Path| {
                parts
                    .iter()
                    .fold(root.to_path_buf(), |dir, part| dir.join(part))
            };
            link_in(&join(&real), &join(&own))?;
        }
        let config = config_home(home);
        own_folder(&config)?;
        link_config(&user_config_dir(home), &config)?;
        own_folder(&config.join(AGY_CONFIG))
    }
}

/// Signs the profile's agy out: agy's own sign-out over ACP (the `logout` its `initialize` offers),
/// in the profile's folders, as Settings > Accounts' Switch Google account does for the user's agy.
pub(crate) fn sign_out(home: &Path) -> Result<(), String> {
    if !supported_here() {
        return Err("Antigravity's private profile works only on Linux.".to_string());
    }
    let program = crate::agent_hooks::probing::resolve_probe_command("agy", home).ok_or(
        "The Antigravity CLI isn't installed on this computer. Install it, then try again.",
    )?;
    prepare(home).map_err(|error| error.to_string())?;
    let (dropped, (key, value)) = environment(home);
    let args = launch_args(home);
    crate::accounts::usage_only::antigravity::acp_logout_with(&program, home, &args, |command| {
        for name in &dropped {
            command.env_remove(name);
        }
        command.env(key, &value);
    })
}
