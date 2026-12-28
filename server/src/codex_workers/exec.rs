//! Runs Codex on the workers' history: in place of `codex` in a session's terminal and under a
//! saved account (`run_if_requested`), or by changing a launch Ghostex makes itself (`apply`).
//!
//! CDXC:Coordinators 2026-12-18 WHY:
//! A saved Codex account runs through `xswap run`, which picks that account's `CODEX_HOME` itself just before it starts `codex`, so the worker's home can only be prepared after it. xswap takes the `codex` to run as one program with no arguments, so a Ghostex program stands in for it and learns the real Codex from an environment variable.
//! A `CODEX_HOME=` in front of the launch command would not do either: account switching reads it as a login of the user's own and refuses to switch (accounts/launch.rs `uses_own_login`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use ghostex_paths::codex_workers::{CodexWorkerDirs, EXEC_ENV, HISTORY_ENV, HISTORY_NEW};

use super::home;

const CODEX_HOME: &str = "CODEX_HOME";
/// Where Codex keeps its databases when the config does not say; set beside the `-c` so a Codex
/// the worker starts itself agrees.
const CODEX_SQLITE_HOME: &str = "CODEX_SQLITE_HOME";

/// Codex commands about the setup rather than a chat: they run on the normal folder.
const SETUP_COMMANDS: [&str; 14] = [
    "login",
    "logout",
    "mcp",
    "plugin",
    "app",
    "completion",
    "update",
    "doctor",
    "features",
    "remote-control",
    "cloud",
    "apply",
    "a",
    "help",
];

/// The whole run of a Ghostex program started in place of `codex` (`EXEC_ENV`): its exit code.
/// `None` for every other start.
pub fn run_if_requested() -> Option<i32> {
    let codex = std::env::var_os(EXEC_ENV).filter(|codex| !codex.is_empty())?;
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let launch = plan(&args);
    let mut command = Command::new(&codex);
    command.env_remove(EXEC_ENV);
    for (key, value) in launch.envs {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    command.args(launch.args);
    Some(run(command, &codex))
}

#[cfg(unix)]
fn run(mut command: Command, codex: &OsString) -> i32 {
    use std::os::unix::process::CommandExt;
    let error = command.exec();
    eprintln!("codex: could not run {}: {error}", codex.to_string_lossy());
    127
}

#[cfg(windows)]
fn run(mut command: Command, codex: &OsString) -> i32 {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    // Ctrl+C is Codex's to answer; this program only waits for it. A handler, not the "ignore"
    // form of the call, which Codex would inherit.
    unsafe extern "system" fn left_to_codex(_event: u32) -> i32 {
        1
    }
    // SAFETY: `left_to_codex` has the signature the call asks for and lives as long as the program.
    unsafe {
        SetConsoleCtrlHandler(Some(left_to_codex), 1);
    }
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("codex: could not run {}: {error}", codex.to_string_lossy());
            127
        }
    }
}

struct Launch {
    /// Variables to set, or to take away (`None`).
    envs: Vec<(&'static str, Option<OsString>)>,
    args: Vec<String>,
}

fn plan(args: &[String]) -> Launch {
    let dirs = CodexWorkerDirs::current();
    let set_home = std::env::var_os(CODEX_HOME)
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    // Codex started by a worker's own Codex inherits the worker's home.
    let inherited = set_home.as_deref().and_then(|h| home::base_of(&dirs, h));
    let default = ghostex_paths::agent_homes::codex_default_home(&crate::resume_lookup::home_dir());
    let base = inherited.clone().or(set_home).unwrap_or(default.clone());

    if on_worker_history(&dirs, args) {
        if let Some(prepared) = prepared(&dirs, &base, &default, args) {
            let mut args = without_database_flag(args);
            // Behind the words of the command, where Ghostex reads the chat's id from a running
            // Codex (zmx/process_identity.rs), and before a `--`, which ends the options.
            let end = args
                .iter()
                .position(|arg| arg == "--")
                .unwrap_or(args.len());
            args.splice(end..end, worker_flags(&prepared));
            return Launch {
                envs: worker_environment(&prepared)
                    .map(|(key, value)| (key, Some(value.into_os_string())))
                    .into(),
                args,
            };
        }
    }
    let mut envs = Vec::new();
    if inherited.is_some() {
        envs.push((CODEX_HOME, (base != default).then(|| base.into_os_string())));
        envs.push((CODEX_SQLITE_HOME, None));
    }
    Launch {
        envs,
        args: args.to_vec(),
    }
}

/// Whether this Codex command belongs to the workers' history: the chat it opens decides, else
/// whether the session is a worker.
fn on_worker_history(dirs: &CodexWorkerDirs, args: &[String]) -> bool {
    match command_of(args) {
        CodexCommand::Setup => false,
        CodexCommand::Chat(Some(id)) => dirs.holds(&id),
        CodexCommand::Chat(None) => {
            std::env::var(HISTORY_ENV).is_ok_and(|history| history == HISTORY_NEW)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CodexCommand {
    Setup,
    /// With the id of the chat it resumes or forks, when it names one.
    Chat(Option<String>),
}

fn command_of(args: &[String]) -> CodexCommand {
    let mut words = Vec::new();
    let mut skip = false;
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        match arg.as_str() {
            "--" => break,
            "-h" | "--help" | "-V" | "--version" => return CodexCommand::Setup,
            option if option.starts_with('-') => {
                skip = crate::zmx::CODEX_VALUE_OPTIONS
                    .split_whitespace()
                    .any(|value| value == option);
            }
            word => words.push(word),
        }
    }
    if words
        .first()
        .is_some_and(|word| SETUP_COMMANDS.contains(word))
    {
        return CodexCommand::Setup;
    }
    // `resume <id>`, `fork <id>` and `exec resume <id>`.
    let id = words
        .iter()
        .take(2)
        .position(|word| matches!(*word, "resume" | "fork"))
        .and_then(|at| words.get(at + 1))
        .and_then(|word| super::chat_id(word));
    CodexCommand::Chat(id)
}

/// The worker's home for `base`, or `None` when a worker has to stay in the normal folder, which
/// is said on stderr.
///
/// CDXC:AgentProviders 2026-12-18 WHY:
/// With `cli_auth_credentials_store` set to `keyring` or `auto`, Codex files its login in the keychain under a hash of its folder's path, so a worker's home is signed out and no link can share it (codex-cli 0.178.0). Such a worker stays in the normal history rather than starting signed out. A saved account's login is always a file: xswap passes the setting itself.
fn prepared(
    dirs: &CodexWorkerDirs,
    base: &Path,
    default: &Path,
    args: &[String],
) -> Option<home::WorkerHome> {
    if !login_is_a_file(base, args) {
        eprintln!("ghostex: Codex keeps this login in the keychain, so this chat is saved in your own Codex history.");
        return None;
    }
    if base == default {
        let _ = std::fs::create_dir(base);
    }
    if !base.is_dir() {
        return None;
    }
    home::prepare(dirs, base)
        .inspect_err(|error| eprintln!("ghostex: this worker's chat is saved in your own Codex history, because its own could not be prepared: {error}"))
        .ok()
}

fn login_is_a_file(base: &Path, args: &[String]) -> bool {
    const KEY: &str = "cli_auth_credentials_store";
    let passed = args.iter().rev().find_map(|arg| {
        let (key, value) = arg.split_once('=')?;
        (key.trim() == KEY).then(|| value.trim().trim_matches(['"', '\'']).to_string())
    });
    let store = passed.or_else(|| {
        home::read_config(&base.join("config.toml"))?
            .get(KEY)?
            .as_str()
            .map(str::to_string)
    });
    store.is_none_or(|store| store == "file")
}

fn worker_environment(prepared: &home::WorkerHome) -> [(&'static str, PathBuf); 2] {
    [
        (CODEX_HOME, prepared.home.clone()),
        (CODEX_SQLITE_HOME, prepared.history.clone()),
    ]
}

/// CDXC:Coordinators 2026-12-18 WHY:
/// `sqlite_home` in a config beats `CODEX_SQLITE_HOME`, and xswap passes its own, so the workers' database folder goes on the command line. Workers read the user's Codex memories through a link and never write them: a Codex that writes rebuilds the memory files from the chats in its own database, and refuses to through a link (codex-cli 0.150 to 0.178), so its writer is turned off.
fn worker_flags(prepared: &home::WorkerHome) -> Vec<String> {
    let mut settings = vec![
        format!(
            "sqlite_home={}",
            crate::agents::codex_toml_string(&prepared.history.to_string_lossy())
        ),
        "memories.generate_memories=false".to_string(),
    ];
    settings.extend(
        prepared
            .hook_trust
            .as_ref()
            .map(|trust| format!("hooks.state={trust}")),
    );
    settings
        .into_iter()
        .flat_map(|setting| ["-c".to_string(), setting])
        .collect()
}

/// `args` without the `-c sqlite_home=…` xswap put there.
fn without_database_flag(args: &[String]) -> Vec<String> {
    let names_database = |arg: &String| arg.trim_start().starts_with("sqlite_home=");
    let mut kept = Vec::with_capacity(args.len());
    let mut rest = args.iter().peekable();
    while let Some(arg) = rest.next() {
        if matches!(arg.as_str(), "-c" | "--config")
            && rest.peek().is_some_and(|it| names_database(it))
        {
            rest.next();
            continue;
        }
        kept.push(arg.clone());
    }
    kept
}

/// Puts a Codex that Ghostex starts itself, with no saved account, on the workers' history when
/// `chat` (the one it opens, if any) or the session belongs there.
pub(crate) fn apply(
    envs: &mut Vec<(String, String)>,
    program: &str,
    args: &mut Vec<String>,
    chat: Option<&str>,
) {
    let dirs = CodexWorkerDirs::current();
    let belongs = belongs(&dirs, chat);
    // `codex app-server` names no chat, so whatever stands between here and the real Codex (the
    // session's own `codex`, zmx/codex_wrapper.rs, or a command of the user's) is told.
    let mut told = |history: &str| {
        if belongs || std::env::var_os(HISTORY_ENV).is_some() {
            envs.push((HISTORY_ENV.to_string(), history.to_string()));
        }
    };
    if !belongs {
        told("");
        return;
    }
    // A custom agent's command can set a Codex folder of its own, known only once it starts Codex.
    if !runs_codex(program) {
        told(HISTORY_NEW);
        return;
    }
    told("");
    let set = |key: &str| {
        envs.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| OsString::from(value))
            .or_else(|| std::env::var_os(key))
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let default = ghostex_paths::agent_homes::codex_default_home(&crate::resume_lookup::home_dir());
    let base = set(CODEX_HOME).unwrap_or_else(|| default.clone());
    let Some(prepared) = prepared(&dirs, &base, &default, args) else {
        return;
    };
    for (key, value) in worker_environment(&prepared) {
        envs.retain(|(name, _)| name != key);
        envs.push((key.to_string(), value.to_string_lossy().into_owned()));
    }
    args.extend(worker_flags(&prepared));
}

/// The variables that put a Codex started through a saved account (`xswap run`) on the workers'
/// history, or keep it off that. `codex` is the one xswap would have run.
pub(crate) fn through_account(chat: Option<&str>, codex: Option<String>) -> Vec<(String, String)> {
    let (Ok(program), Some(codex)) = (std::env::current_exe(), codex) else {
        return Vec::new();
    };
    if !belongs(&CodexWorkerDirs::current(), chat) {
        return vec![(HISTORY_ENV.to_string(), String::new())];
    }
    // The chat keeps this path for its whole life, and a version the user goes back to has no small
    // chat program (acp/small_program.rs), so the CLI beside it is named instead.
    let program = match crate::acp::small_program::out_of_folder(&program) {
        Some(_) => crate::ghostex_cli::launchers::sibling_cli_executable(),
        None => program.to_string_lossy().into_owned(),
    };
    vec![
        ("XSWAP_CODEX_BIN".to_string(), program),
        (EXEC_ENV.to_string(), codex),
        // `codex app-server` names no chat, so a worker's chat is settled here.
        (HISTORY_ENV.to_string(), HISTORY_NEW.to_string()),
    ]
}

fn belongs(dirs: &CodexWorkerDirs, chat: Option<&str>) -> bool {
    match chat.map(str::trim).filter(|chat| !chat.is_empty()) {
        Some(chat) => dirs.holds(chat),
        None => std::env::var(HISTORY_ENV).is_ok_and(|history| history == HISTORY_NEW),
    }
}

fn runs_codex(program: &str) -> bool {
    Path::new(program)
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("codex"))
}
