//! Which Native Codex chats may share one Codex, and what stays each chat's own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

/// Changes when the sharing program and the hosts would no longer understand each other.
pub(in crate::acp) const SHARE_PROTOCOL: u32 = 2;

/// Every program of the group this chat belongs to is the same in all of this.
#[cfg_attr(not(unix), allow(dead_code))]
pub(in crate::acp) struct ShareSpec {
    /// Whose sharing program it is.
    pub(in crate::acp) program: &'static super::Program,
    /// Names the program: one per group.
    pub(in crate::acp) key: String,
    pub(in crate::acp) prog: String,
    pub(in crate::acp) argv: Vec<String>,
    /// The program's whole environment, with no chat's own variables in it.
    pub(in crate::acp) env: BTreeMap<String, String>,
    /// The login the key stands for ([`login`]).
    pub(in crate::acp) login: String,
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(in crate::acp) enum Sharing {
    Shared(ShareSpec),
    /// A Codex of the chat's own, and why.
    Own(String),
}

/// Settings > Agents > Codex > Share one Codex between Native chats.
///
/// CDXC:AgentProviders 2026-12-29 DECISION:
/// The coordinator of Ghostex 15.0.0, for the user: sharing ships switched off, for new and existing users alike, and is tried on one computer first, because it has not run with a real login yet and a fault in the shared Codex stops every chat in it. Off is exactly how it was without sharing: each chat starts a Codex of its own, and what the driver does for a shared one stays out of its way (`driver_codex`: `CodexState::shared_agent`). It is asked at every start, so a chat changes over the next time it starts, in both directions.
const SHARE_SETTING: &str = "codexSharedByNativeChats";

/// Only a saved `true` turns it on.
fn is_on(settings: Option<&Value>) -> bool {
    settings.and_then(|settings| settings.get(SHARE_SETTING)) == Some(&Value::Bool(true))
}

pub(in crate::acp) fn turned_on() -> bool {
    let paths = crate::paths::get_gxserver_paths(None);
    is_on(crate::session_lifecycle::read_sidebar_settings(&paths).as_ref())
}

/// What decides whether a chat may share.
pub(in crate::acp) struct ChatFacts<'a> {
    /// The user's switch ([`turned_on`]).
    pub(in crate::acp) turned_on: bool,
    pub(in crate::acp) prog: &'a str,
    /// The program's arguments without what belongs to this chat ([`per_chat_config`]).
    pub(in crate::acp) argv: &'a [String],
    pub(in crate::acp) envs: &'a [(String, String)],
    /// The chat runs on Ghostex's deny profiles.
    pub(in crate::acp) deny_profile: bool,
    pub(in crate::acp) gbot_api_chat: bool,
}

/// The one place that decides whether a Native Codex chat shares its Codex. Asked at every start of
/// one: the login or a program may have changed since the last.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// A chat keeps a Codex of its own while the switch is off (`SHARE_SETTING`), and where sharing can't be right:
/// - On Windows: the sharing program talks over a Unix socket.
/// - On macOS, until it was tried on a Mac: macOS decides the access to Documents, Desktop, Downloads and the local network by the program it holds responsible, and that is the `zmx` of the chat that started the shared Codex. Once that chat is closed the others would lose their network (GitHub #504, .dependencies/zmx/src/daemonize.zig) and could lose their folders. The sharing program needs a launchd job of its own there, as a session has (zmx/launch.rs).
/// - On a deny profile (chats at the home folder, GBots) and for a GBot chat strangers write in: its commands are kept from the user's secrets, so it neither lends its Codex to other chats nor borrows theirs. Its `TMPDIR` rule and launch flags are per program too (`keep_default`).
/// - When this Codex turned out too old for it (`serve::FIRST_SHARED_VERSION`, remembered by a marker), when the path of the socket is too long for the system, or when a variable cannot be passed on as text.
/// - When there is no login file: the key stands for the login, and nothing would tell a switched one.
/// - When Codex's own `.env`, which Codex reads itself, sets a variable of the chat (`LOG_VARIABLE`).
/// - When the user's `shell_environment_policy.include_only` would drop the chat's own variables again; only Codex knows that, for the chat's folder, so `driver_codex/start.rs` asks it and calls the sharing off then.
///
/// Everything else that must not differ inside one program is part of its key, so two chats that differ in it get two programs: the Codex on disk (a new version starts a new one), its arguments, its folder and login, the worker history, this Ghostex and its home, and the environment. The whole environment counts, not a list of known names, because Codex reads any variable a config names (`env_key`, `env_vars`, `bearer_token_env_var`): a chat in a folder with a `direnv` of its own must neither lend nor borrow those.
pub(in crate::acp) fn share_or_own(chat: &ChatFacts) -> Sharing {
    let own = |why: &str| Sharing::Own(why.to_string());
    if !cfg!(target_os = "linux") {
        return own("chats share one on Linux only so far");
    }
    if !chat.turned_on {
        return own("sharing one is turned off in Settings");
    }
    if chat.gbot_api_chat {
        return own("people outside write in this chat");
    }
    if chat.deny_profile {
        return own("this chat is kept from the user's secret folders");
    }
    let Some(all) = chat_environment(chat.envs) else {
        return own("a variable of this chat is not text");
    };
    let env = program_environment(all);
    let paths = crate::paths::get_gxserver_paths(None);
    let codex_home = env.get("CODEX_HOME").map(String::as_str);
    let Some(login) = login(codex_home, &paths.home_dir) else {
        return own("Codex keeps its login where Ghostex can't see it change");
    };
    let dotenv = codex_folder(codex_home, &paths.home_dir).join(".env");
    if sets_log_variable(&dotenv) {
        return own("Codex's .env file sets a variable of the chat");
    }
    let spec = ShareSpec {
        program: &super::CODEX,
        key: group_key(chat, &env, &login, &dotenv, &paths),
        prog: chat.prog.to_string(),
        argv: chat.argv.to_vec(),
        env,
        login,
    };
    #[cfg(unix)]
    {
        let files = super::connect::ShareFiles::of(spec.program, &spec.key);
        if !files.socket_path_fits() {
            return own("the path of the state folder is too long for a socket");
        }
        if files.unfit.exists() {
            return own("this Codex is too old to share");
        }
    }
    Sharing::Shared(spec)
}

/// The GHOSTEX_ variables that say how Codex runs, not which chat it is.
const KEPT_GHOSTEX_VARIABLES: [&str; 3] = [
    "GHOSTEX_HOME",
    ghostex_paths::codex_workers::HISTORY_ENV,
    ghostex_paths::codex_workers::EXEC_ENV,
];

/// Variables a login shell or the system makes anew for every start, so they differ between two
/// chats that are otherwise the same.
const PER_START_VARIABLES: [&str; 21] = [
    "ATUIN_HISTORY_ID",
    "ATUIN_SESSION",
    "DESKTOP_STARTUP_ID",
    "FNM_MULTISHELL_PATH",
    "INVOCATION_ID",
    "ITERM_SESSION_ID",
    "JOURNAL_STREAM",
    "MANAGERPID",
    "MANAGERPIDFDID",
    "MCFLY_SESSION_ID",
    "MEMORY_PRESSURE_WATCH",
    "MEMORY_PRESSURE_WRITE",
    "SSH_CLIENT",
    "SSH_CONNECTION",
    "SSH_TTY",
    "STARSHIP_SESSION_KEY",
    "SYSTEMD_EXEC_PID",
    "TERM_SESSION_ID",
    "WINDOWID",
    "XDG_ACTIVATION_TOKEN",
    "__MISE_SESSION",
];

/// Variables every shell sets for itself.
const SHELL_OWN_VARIABLES: [&str; 6] = ["COLUMNS", "LINES", "OLDPWD", "PWD", "SHLVL", "_"];

/// A variable of the chat, not of the shared program.
const LOG_VARIABLE: &str = "RUST_LOG";

/// A variable of one chat: never in the shared program, always given to that chat's commands.
pub(in crate::acp) fn is_per_chat(name: &str) -> bool {
    ((name.starts_with("GHOSTEX_") || name.starts_with("ZMX_"))
        && !KEPT_GHOSTEX_VARIABLES.contains(&name))
        || PER_START_VARIABLES.contains(&name)
        || name == LOG_VARIABLE
}

/// The variables a Codex of the chat's own would get: the host's, and over them `envs`, which its
/// launch names (gxserver gives the session and its token there too). `None` when one is not text.
fn chat_environment(envs: &[(String, String)]) -> Option<BTreeMap<String, String>> {
    let mut all = std::env::vars_os()
        .map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect::<Option<BTreeMap<_, _>>>()?;
    all.extend(envs.iter().cloned());
    Some(all)
}

pub(in crate::acp) fn program_environment(
    all: BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    all.into_iter()
        .filter(|(name, _)| !is_per_chat(name) && !SHELL_OWN_VARIABLES.contains(&name.as_str()))
        .collect()
}

/// `PATH` without the folder fnm makes anew for every shell.
pub(in crate::acp) fn path_for_key(path: &str) -> String {
    path.split(':')
        .filter(|folder| !folder.contains("/fnm_multishells/"))
        .collect::<Vec<_>>()
        .join(":")
}

fn group_key(
    chat: &ChatFacts,
    env: &BTreeMap<String, String>,
    login: &str,
    dotenv: &Path,
    paths: &crate::paths::GxserverPaths,
) -> String {
    let mut hash = Sha256::new();
    let mut add = |part: &str| {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    };
    add(&SHARE_PROTOCOL.to_string());
    // This Ghostex: after an update the next chat starts a sharing program of the new version.
    let ghostex = crate::ghostex_cli::launchers::running_program();
    add(&ghostex.map(|exe| file_stamp(&exe)).unwrap_or_default());
    add(&paths.runtime_dir.to_string_lossy());
    // An account's wrapper runs the `codex` on PATH.
    for prog in [chat.prog, "codex"] {
        for file in program_files(prog, env.get("PATH")) {
            add(&file_stamp(&file));
        }
    }
    for name in ["XSWAP_CODEX_BIN", ghostex_paths::codex_workers::EXEC_ENV] {
        add(&env
            .get(name)
            .map(|codex| file_stamp(Path::new(codex)))
            .unwrap_or_default());
    }
    add(chat.prog);
    add(&chat.argv.len().to_string());
    chat.argv.iter().for_each(|arg| add(arg));
    for (name, value) in env {
        add(name);
        add(&if name == "PATH" {
            path_for_key(value)
        } else {
            value.clone()
        });
    }
    add(login);
    // Codex reads it once, when it starts.
    add(&file_stamp(dotenv));
    // Short, because it is part of a socket's path (`ShareFiles::socket_path_fits`).
    hash.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The login in the Codex folder these chats use. Codex keeps the one it started with, so a chat
/// started again after the folder's login was switched must not join a program on the old one.
/// `None` without a file to tell a switch by: Codex can keep its login in the system's keyring.
fn login(codex_home: Option<&str>, home: &Path) -> Option<String> {
    let root = codex_folder(codex_home, home);
    let file = root.join("auth.json");
    crate::accounts::session_identity::codex_login_identity(&root, home)
        // An API key has no name; the file's own change tells it.
        .or_else(|| file.is_file().then(|| file_stamp(&file)))
}

fn codex_folder(codex_home: Option<&str>, home: &Path) -> PathBuf {
    codex_home
        .filter(|root| !root.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| ghostex_paths::agent_homes::codex_default_home(home))
}

/// Whether a line of Codex's `.env` names [`LOG_VARIABLE`].
fn sets_log_variable(dotenv: &Path) -> bool {
    let text = std::fs::read(dotenv).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().any(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        line.split_once('=')
            .is_some_and(|(name, _)| name.trim() == LOG_VARIABLE)
    })
}

/// The login from inside the sharing program, which runs with the environment of the group.
#[cfg(unix)]
pub(super) fn login_of_this_program() -> String {
    let paths = crate::paths::get_gxserver_paths(None);
    login(std::env::var("CODEX_HOME").ok().as_deref(), &paths.home_dir).unwrap_or_default()
}

/// Every program `prog` can lead to, except Ghostex's own `codex` wrapper: that is written again at
/// every chat's start and runs the next one on `PATH`, which is what an update changes.
pub(in crate::acp) fn program_files(prog: &str, path: Option<&String>) -> Vec<PathBuf> {
    if prog.contains('/') {
        return vec![PathBuf::from(prog)];
    }
    path.into_iter()
        .flat_map(|path| path.split(':'))
        .map(|folder| Path::new(folder).join(prog))
        .filter(|file| file.is_file() && !crate::zmx::is_codex_wrapper(file))
        .collect()
}

/// Which file this is right now: an update writes another one. The time is the system's own where
/// it has one: npm gives every version's files the same date.
pub(in crate::acp) fn file_stamp(file: &Path) -> String {
    let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    let meta = std::fs::metadata(&real).ok();
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        meta.map(|meta| (meta.len(), meta.ino(), meta.ctime(), meta.ctime_nsec()))
    };
    #[cfg(not(unix))]
    let changed = meta.map(|meta| (meta.len(), meta.modified().ok()));
    format!("{} {changed:?}", real.display())
}

/// What a chat in a shared Codex hands over with its conversation: `flags` (the `-c` and
/// `--disable` arguments a Codex of its own is started with) and the chat's own variables, as the
/// `config` of `thread/start`, `thread/resume` and `thread/fork`. `None` when a flag has no place
/// there, so the chat needs a Codex of its own.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// `shell_environment_policy.set` is applied after `inherit` and the excludes, so a chat's commands get its session and token also under `inherit = "core"` (checked with codex-cli 0.180.0, two chats in one program). Ghostex's own tool servers get them as `env`: their `env_vars` names variables of the program, which has none of a chat's. Codex runs hooks with the program's environment and offers no other, so Ghostex's Codex hook finds no session there and reports nothing, which is right for a Native chat (its host reports everything itself, agent_hooks/native_mode.rs).
pub(in crate::acp) fn per_chat_config(
    flags: &[String],
    connector_envs: &[(String, String)],
    envs: &[(String, String)],
) -> Option<Map<String, Value>> {
    config_of(flags, connector_envs, chat_environment(envs)?)
}

fn config_of(
    flags: &[String],
    connector_envs: &[(String, String)],
    own_vars: BTreeMap<String, String>,
) -> Option<Map<String, Value>> {
    let mut config = Map::new();
    let own = |name: &str| {
        own_vars
            .get(name)
            .filter(|_| name != crate::acp::channel::ACP_CHANNEL_SECRET_ENV)
    };
    for name in own_vars.keys() {
        // The home goes along: under `inherit = "core"` a command would else have a test copy's
        // session and token, and take them to the user's own Ghostex.
        let given = is_per_chat(name) || name == "GHOSTEX_HOME";
        if let Some(value) = own(name).filter(|_| given) {
            config.insert(format!("shell_environment_policy.set.{name}"), json!(value));
        }
    }
    if let Some(path) = own("PATH").filter(|path| path_for_key(path) != **path) {
        config.insert("shell_environment_policy.set.PATH".into(), json!(path));
    }
    for (name, value) in connector_envs {
        config.insert(format!("shell_environment_policy.set.{name}"), json!(value));
    }
    let mut words = flags.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-c" | "--config" => {
                let (key, raw) = words.next()?.split_once('=')?;
                let value = crate::agents::codex_config_value(raw)?;
                match key.strip_suffix(".env_vars").zip(value.as_array()) {
                    Some((server, names)) if server.starts_with("mcp_servers.") => {
                        for name in names.iter().filter_map(Value::as_str) {
                            if let Some(value) = own(name) {
                                config.insert(format!("{server}.env.{name}"), json!(value));
                            }
                        }
                    }
                    _ => {
                        config.insert(key.trim().to_string(), value);
                    }
                }
            }
            "--disable" => {
                config.insert(format!("features.{}", words.next()?), json!(false));
            }
            "--enable" => {
                config.insert(format!("features.{}", words.next()?), json!(true));
            }
            _ => return None,
        }
    }
    Some(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The login names the program, so a chat that starts after a switch can't join the old one.
    #[test]
    fn another_login_in_the_same_folder_names_another_program() {
        let home = std::env::temp_dir().join(format!("ghostex-codex-login-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let now = || login(home.to_str(), &home);
        let sign_in = |key: &str| {
            let text = json!({ "OPENAI_API_KEY": key }).to_string();
            std::fs::write(home.join("auth.json"), text).unwrap();
        };
        assert_eq!(now(), None, "nothing would tell a switched login");
        sign_in("first");
        let first = now();
        assert!(first.is_some());
        assert_eq!(first, now());
        sign_in("another one");
        assert_ne!(first, now());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A session's token in the shared program would let every other chat there speak as that one.
    #[test]
    fn a_chats_own_variables_go_with_its_conversation_and_not_in_the_program() {
        let secret = crate::acp::channel::ACP_CHANNEL_SECRET_ENV;
        let envs = [
            ("GHOSTEX_SESSION_TOKEN", "gxs_of_a"),
            ("CODEX_HOME", "/a/home"),
            (LOG_VARIABLE, "info"),
            (secret, "channel"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()));
        let all = chat_environment(&envs).unwrap();
        let program = program_environment(all.clone());
        assert_eq!(program["CODEX_HOME"], "/a/home");
        assert!(!program.contains_key("GHOSTEX_SESSION_TOKEN") && !program.contains_key(secret));
        assert!(!program.contains_key(LOG_VARIABLE));
        let config = Value::Object(config_of(&[], &[], all).unwrap());
        assert_eq!(
            config["shell_environment_policy.set.GHOSTEX_SESSION_TOKEN"],
            "gxs_of_a"
        );
        assert_eq!(config["shell_environment_policy.set.RUST_LOG"], "info");
        assert!(!config.to_string().contains("channel\""));
    }

    /// Off is what everyone has who never touched the switch.
    #[test]
    fn chats_share_only_when_the_user_turned_it_on() {
        let on = json!({ SHARE_SETTING: true });
        assert!(is_on(Some(&on)));
        for settings in [
            json!({}),
            json!({ SHARE_SETTING: false }),
            json!({ SHARE_SETTING: "true" }),
        ] {
            assert!(!is_on(Some(&settings)), "{settings}");
        }
        assert!(!is_on(None));
        let chat = ChatFacts {
            turned_on: is_on(None),
            prog: "codex",
            argv: &[],
            envs: &[],
            deny_profile: false,
            gbot_api_chat: false,
        };
        assert!(matches!(share_or_own(&chat), Sharing::Own(_)));
    }

    #[test]
    fn a_log_setting_in_codexs_own_file_is_seen() {
        let file = std::env::temp_dir().join(format!("ghostex-codex-env-{}", std::process::id()));
        let sets = |text: &str| {
            std::fs::write(&file, text).unwrap();
            sets_log_variable(&file)
        };
        assert!(sets("A=1\nRUST_LOG=info\n") && sets(" export RUST_LOG = info"));
        assert!(!sets(
            "# RUST_LOG=info\nMY_RUST_LOG=info\nA=RUST_LOG=info\n"
        ));
        std::fs::remove_file(&file).unwrap();
        assert!(!sets_log_variable(&file));
    }
}
