//! "Start connectors only when used" (Settings > Connectors): the connectors in Claude's and
//! Codex's own settings that a chat Ghostex starts gets through `ghostex connectors relay`, which
//! starts the real program with its first call (server/agent-tools/src/relay.rs). This file writes
//! the launch flags for those own_connectors.rs finds, and reads one's own settings again when its
//! relay starts.
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User (Q3443, "build"): the switch applies to a computer's own chats. With it on, every connector a program on this computer provides starts with its first call; one can be set to start with every chat. The agents' own files are never edited.
//!
//! CDXC:Connectors 2026-12-29 DECISION:
//! User (Q3531, "default-on" on "Native chat: saving memory on connectors"): Start connectors only when used is on by default (supersedes Q3443's off-by-default). Existing settings files that saved the 15.0.0 default `false` are turned on once (`apps/desktop/src/shared_settings/connectors_when_used_default.rs`).
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! The relay takes the connector's own name for one launch, so its tools keep their names and the chat's rules for them keep working. Measured with stand-in connectors: Claude Code 2.1.358 lets a `--mcp-config` entry win over the same name in its user, local and project settings without starting the other, and leaves one switched off in `/mcp` off; Codex 0.180.0 merges `-c mcp_servers.<name>.command` into the connector's own table, so its variables, folder, time limits, approvals and hidden tools stay as they are.
//! A key in a connector's settings goes nowhere new: the flags and the file name only which settings file to read, and `ghostex connectors relay` reads it there when it starts. The saved lists are filed under a fingerprint of all it is started with, salted per computer so that the file's name can't be used to guess a key.
//! A launch leaves the agent's connectors alone when its command isn't plainly `claude` or `codex` on settings Ghostex can find: a wrapper of the user's, a flag that chooses other settings or connectors, or a profile folder in words only the shell can read. What a launch can't see, the relay checks when the agent starts it: `claude` and `codex` on PATH can be scripts that choose another account, and an organization's rules can arrive while the agent starts. It then ends with a plain line in the agent's log instead of starting the connector.
//! SEE-ALSO: server/src/connectors/agent/own_connectors.rs (which connectors), server/src/connectors/agent/launch.rs (Ghostex's own connector tools, the same two flags).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use ghostex_agent_tools::relay;

use super::managed;
use super::own_connectors::{
    codex_connectors, definition, strings, ClaudeFlags, ClaudeHome, Definition, Source,
};
use crate::acp::spec::{
    account_wrapper_width, split_leading_env_assignments, tokenize_cli_command, AcpAccountWrapper,
    AcpLaunchProfile,
};
use crate::agents::{codex_toml_string, is_gbot_chat, quote_shell_arg};
use crate::paths::{get_gxserver_paths, GxserverPaths};

/// The switch, and the names of the connectors that start with every chat all the same.
const SETTING: &str = "connectorsStartWhenUsed";
pub(crate) const EVERY_CHAT_SETTING: &str = "connectorsStartWithEveryChat";
/// Seconds without a call before a program stops, for a test that can't wait ten minutes.
const IDLE_ENV: &str = "GHOSTEX_CONNECTOR_IDLE_SECONDS";
/// The folders an agent reads its settings from, when they aren't in the home folder.
const CLAUDE_HOME_ENV: &str = "CLAUDE_CONFIG_DIR";
const CODEX_HOME_ENV: &str = "CODEX_HOME";
/// Claude starts no connectors of the user's with one of these set.
const CLAUDE_MINIMAL_ENV: [&str; 3] = [
    "CLAUDE_CODE_SIMPLE",
    "CLAUDE_CODE_SAFE_MODE",
    "CLAUDE_CODE_RESTRICTED",
];

/// What one relay was started for: the words [`relay_words`] writes.
struct RelayOf {
    name: String,
    codex: bool,
    file: PathBuf,
    folder: Option<String>,
    /// The `.claude.json` of the account the launch looked at.
    home: Option<PathBuf>,
    lists: PathBuf,
    idle: Duration,
}

impl RelayOf {
    fn parse(words: &[String]) -> Result<RelayOf, String> {
        let mut found = RelayOf {
            name: String::new(),
            codex: false,
            file: PathBuf::new(),
            folder: None,
            home: None,
            lists: PathBuf::new(),
            idle: relay::IDLE,
        };
        for pair in words.chunks(2) {
            let [word, value] = pair else {
                return Err(format!("{} needs a value.", pair[0]));
            };
            match word.as_str() {
                "--claude" => found.file = PathBuf::from(value),
                "--codex" => (found.file, found.codex) = (PathBuf::from(value), true),
                "--folder" => found.folder = Some(value.clone()),
                "--home" => found.home = Some(PathBuf::from(value)),
                "--name" => found.name = value.clone(),
                "--lists" => found.lists = PathBuf::from(value),
                "--idle-seconds" => {
                    found.idle = Duration::from_secs(value.parse().map_err(|_| {
                        format!("--idle-seconds needs a number of seconds, not \"{value}\".")
                    })?);
                }
                other => return Err(format!("Unknown option {other}.")),
            }
        }
        if found.file.as_os_str().is_empty() {
            return Err(
                "Ghostex starts this for a chat; it is not a command to run by hand.".to_string(),
            );
        }
        Ok(found)
    }

    /// How the connector is started, by the settings the agent that started this relay really runs
    /// on. None when that agent wouldn't start it.
    fn definition(&self) -> Option<Definition> {
        let cwd = std::env::current_dir().ok()?;
        if self.codex {
            let home = env_folder(CODEX_HOME_ENV);
            let launched = self.file.parent()?;
            if managed::codex(home.as_deref().unwrap_or(launched)) {
                return None;
            }
            let file = match home {
                Some(home) if !same_file(&home.join("config.toml"), &self.file) => {
                    let own = codex_connectors(&home, &cwd);
                    own.iter().find(|(name, _)| *name == self.name)?;
                    home.join("config.toml")
                }
                _ => self.file.clone(),
            };
            return definition(&Source::Codex { file: &file }, &self.name);
        }
        if CLAUDE_MINIMAL_ENV.iter().any(|name| is_set(name)) {
            return None;
        }
        let launched = self.home.as_ref().unwrap_or(&self.file);
        let home = match env_folder(CLAUDE_HOME_ENV) {
            Some(folder) => ClaudeHome::new(folder.join(".claude.json"), folder),
            None => ClaudeHome::of(launched.clone())?,
        };
        if home.is_managed() {
            return None;
        }
        if same_file(&home.json, launched) {
            // A list may have come since the chat started.
            if home.has_lists(&cwd) {
                return None;
            }
            let source = Source::Claude {
                file: &self.file,
                folder: self.folder.as_deref(),
            };
            return definition(&source, &self.name);
        }
        let own = home.connectors(&cwd, &ClaudeFlags::default());
        let own = own.iter().find(|own| own.name == self.name)?;
        definition(&own.source(), &self.name)
    }
}

fn is_set(variable: &str) -> bool {
    std::env::var_os(variable)
        .is_some_and(|value| !value.is_empty() && value != "0" && value != "false")
}

fn env_folder(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

/// Codex Swap links every account's `config.toml` to one file.
fn same_file(one: &Path, other: &Path) -> bool {
    one == other
        || matches!(
            (std::fs::canonicalize(one), std::fs::canonicalize(other)),
            (Ok(one), Ok(other)) if one == other
        )
}

/// `ghostex connectors relay …`, which an agent starts in a connector's place: reads how the
/// connector is started and becomes its relay. Its arguments are the ones [`relay_words`] writes.
pub(crate) fn run_relay(words: &[String]) -> Result<(), String> {
    let of = RelayOf::parse(words)?;
    let found = of.definition().ok_or_else(|| {
        format!(
            "{} is not a connector this agent would start by itself, so Ghostex doesn't either.",
            of.name
        )
    })?;
    for (name, value) in &found.env {
        std::env::set_var(name, value);
    }
    // Asked for by `codex_args`, for this relay only.
    if of.codex && !found.env_names.iter().any(|name| name == CODEX_HOME_ENV) {
        std::env::remove_var(CODEX_HOME_ENV);
    }
    let own_limit = if of.codex {
        found.start_limit
    } else {
        std::env::var("MCP_TIMEOUT")
            .ok()
            .and_then(|limit| limit.trim().parse().ok())
            .map(Duration::from_millis)
    };
    let options = relay::Options {
        key: lists_key(&of.lists, &found),
        name: of.name,
        lists: of.lists,
        idle: of.idle,
        // The agent's own limit holds for its own start; after an idle stop the relay's does.
        start_limit: own_limit.unwrap_or_default().max(relay::START_LIMIT),
        env_names: found.env_names,
        command: found.command,
        args: found.args,
    };
    let words: Vec<String> = ["connectors".to_string(), "relay".to_string()]
        .into_iter()
        .chain(options.words())
        .collect();
    let words: Vec<&std::ffi::OsStr> = words.iter().map(AsRef::as_ref).collect();
    crate::ghostex_cli::launchers::become_agent_tools(&words);
    if relay::run(options) {
        Ok(())
    } else {
        // It said why on its error output.
        std::process::exit(1)
    }
}

/// Stands for everything a connector is started with, the values of its variables and the folder it
/// runs in included, so two accounts, databases or projects never share a saved list. None when
/// there is no salt: nothing is saved then.
fn lists_key(lists: &Path, found: &Definition) -> Option<String> {
    let salt = salt(&lists.with_file_name("lists-salt"))?;
    let mut hash = Sha256::new();
    let mut add = |part: &[u8]| {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    };
    add(&salt);
    add(std::env::current_dir().ok()?.as_os_str().as_encoded_bytes());
    add(found.command.as_bytes());
    for arg in &found.args {
        add(arg.as_bytes());
    }
    let mut names = found.env_names.clone();
    names.sort();
    names.dedup();
    for name in &names {
        add(name.as_bytes());
        add(std::env::var_os(name)
            .unwrap_or_default()
            .as_encoded_bytes());
    }
    Some(short_hash(&hash.finalize()))
}

fn short_hash(hash: &[u8]) -> String {
    hash[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// This computer's random value for [`lists_key`], made the first time.
fn salt(file: &Path) -> Option<Vec<u8>> {
    let saved = || {
        std::fs::read(file)
            .ok()
            .filter(|saved| saved.len() == SALT_BYTES)
    };
    if let Some(saved) = saved() {
        return Some(saved);
    }
    std::fs::create_dir_all(file.parent()?).ok()?;
    let mut made = tempfile::NamedTempFile::new_in(file.parent()?).ok()?;
    let fresh: [u8; SALT_BYTES] = rand::random();
    std::io::Write::write_all(&mut made, &fresh).ok()?;
    // Many relays start at once: the first one's stays.
    match made.persist_noclobber(file) {
        Ok(_) => Some(fresh.to_vec()),
        Err(_) => saved(),
    }
}

const SALT_BYTES: usize = 32;

/// The arguments of `ghostex` for one connector's relay.
fn relay_words(paths: &GxserverPaths, source: &[&str], name: &str) -> Vec<String> {
    let lists = own_folder(paths).join("lists");
    let lists = lists.to_string_lossy();
    let mut words: Vec<String> = ["connectors", "relay"]
        .iter()
        .chain(source)
        .chain(&["--name", name, "--lists", &lists])
        .map(|word| word.to_string())
        .collect();
    if let Some(seconds) = std::env::var(IDLE_ENV)
        .ok()
        .filter(|seconds| seconds.parse::<u64>().is_ok())
    {
        words.extend(["--idle-seconds".to_string(), seconds]);
    }
    words
}

fn own_folder(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("connectors").join("when-used")
}

/// Whether "Start connectors only when used" is active for `settings` (missing file or missing key
/// follows `ghostex_settings_catalog::default_value`, while Connectors itself must still be on).
fn when_used_enabled_in(settings: Option<&Value>) -> bool {
    let default = ghostex_settings_catalog::default_value(SETTING)
        .is_some_and(|value| *value == ghostex_settings_catalog::J::Bool(true));
    let on = settings
        .and_then(|settings| settings.get(SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(default);
    on && super::super::connectors_enabled_in(settings)
}

/// The user's choice on this computer; `None` while the switch, or Connectors itself, is off.
fn every_chat_names(paths: &GxserverPaths) -> Option<BTreeSet<String>> {
    let settings = crate::session_lifecycle::read_sidebar_settings(paths);
    if !when_used_enabled_in(settings.as_ref()) {
        return None;
    }
    Some(
        strings(
            settings
                .as_ref()
                .and_then(|settings| settings.get(EVERY_CHAT_SETTING)),
        )
        .into_iter()
        .collect(),
    )
}

/// `--mcp-config <file>` with a relay in the place of each connector.
fn claude_args(
    paths: &GxserverPaths,
    home: &ClaudeHome,
    flags: &ClaudeFlags,
    cwd: &Path,
) -> Vec<String> {
    let Some(every_chat) = every_chat_names(paths) else {
        return Vec::new();
    };
    if !crate::agent_data_access::sign_ins_allowed_at(paths) {
        return Vec::new();
    }
    let cli = super::launch::cli_executable();
    let account = home.json.to_string_lossy();
    let mut servers = Map::new();
    for own in home.connectors(cwd, flags) {
        if every_chat.contains(&own.name) {
            continue;
        }
        let file = own.file.to_string_lossy();
        let mut source = vec!["--claude", &*file, "--home", &*account];
        if let Some(folder) = &own.folder {
            source.extend(["--folder", folder]);
        }
        let mut relay = json!({
            "command": cli,
            "args": relay_words(paths, &source, &own.name),
        });
        // Time limits and the like stay as they are; text could be a key.
        for (field, value) in own.entry.as_object().into_iter().flatten() {
            if value.is_number() || value.is_boolean() || field == "type" {
                relay[field] = value.clone();
            }
        }
        servers.insert(own.name, relay);
    }
    if servers.is_empty() {
        return Vec::new();
    }
    // Claude reads it when it starts. Two chats that start together in one folder can have different
    // connectors, so the file is named by what it says and never changes.
    let config = json!({ "mcpServers": servers });
    let place = Sha256::digest(format!("{account}\n{}\n{config}", cwd.display()));
    let folder = own_folder(paths);
    let file = folder.join(format!("claude-{}.json", short_hash(&place)));
    let new = !file.exists();
    match super::launch::write_if_changed(&file, &config) {
        Ok(()) => {
            if new {
                clear_old_configs(&folder);
            }
            vec![
                "--mcp-config".to_string(),
                file.to_string_lossy().into_owned(),
            ]
        }
        Err(error) => {
            eprintln!("Connectors start with a Claude chat: {error}");
            Vec::new()
        }
    }
}

/// Takes away the files of [`claude_args`] that no chat started with for a month.
fn clear_old_configs(folder: &Path) {
    const KEPT: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT));
        if old && name.to_string_lossy().starts_with("claude-") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `-c mcp_servers.<name>.command=…`, `.args=…` and `.env_vars=…` with each connector's relay,
/// except for `named`, which the agent's own command says something about.
fn codex_args(
    paths: &GxserverPaths,
    home: &Path,
    named: &BTreeSet<String>,
    cwd: &Path,
) -> Vec<String> {
    let Some(every_chat) = every_chat_names(paths) else {
        return Vec::new();
    };
    let cli = codex_toml_string(&super::launch::cli_executable());
    let file = home.join("config.toml");
    let file = file.to_string_lossy();
    let mut args = Vec::new();
    for (name, variables) in codex_connectors(home, cwd) {
        if every_chat.contains(&name) || named.contains(&name) {
            continue;
        }
        let words: Vec<String> = relay_words(paths, &["--codex", &file], &name)
            .iter()
            .map(|word| codex_toml_string(word))
            .collect();
        // Codex keeps its own folder to itself unless it is asked for by name.
        let variables: Vec<String> = variables
            .iter()
            .map(|variable| variable.to_string().trim().to_string())
            .chain([codex_toml_string(CODEX_HOME_ENV)])
            .collect();
        for (key, value) in [
            ("command", cli.clone()),
            ("args", format!("[{}]", words.join(","))),
            ("env_vars", format!("[{}]", variables.join(","))),
        ] {
            args.extend([
                "-c".to_string(),
                format!("mcp_servers.{name}.{key}={value}"),
            ]);
        }
    }
    args
}

/// Every flag of `argv` with its value: the text after `=`, else each word up to the next flag.
fn flags_of(argv: &[String]) -> impl Iterator<Item = (&str, Vec<&str>)> {
    argv.iter()
        .enumerate()
        .filter(|(_, word)| word.starts_with('-') && word.len() > 1)
        .map(|(at, word)| match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, vec![value]),
            _ => (
                word.as_str(),
                argv[at + 1..]
                    .iter()
                    .map(String::as_str)
                    .take_while(|next| !next.starts_with('-'))
                    .collect(),
            ),
        })
}

/// What a Claude's own command says about its connectors; none when it chooses settings or
/// connectors that aren't judged here.
fn claude_flags(paths: &GxserverPaths, argv: &[String], cwd: &Path) -> Option<ClaudeFlags> {
    let own = paths.root_dir.join("connectors");
    let mut found = ClaudeFlags::default();
    for (flag, values) in flags_of(argv) {
        match flag {
            "--strict-mcp-config"
            | "--setting-sources"
            | "--bare"
            | "--safe-mode"
            | "--restricted"
            | "--managed-settings" => return None,
            "--mcp-config" if values.iter().any(|file| !Path::new(file).starts_with(&own)) => {
                return None;
            }
            "--settings" => {
                let value = values.first()?.trim();
                found.settings.push(if value.starts_with('{') {
                    serde_json::from_str(value).ok()?
                } else {
                    super::own_connectors::read_json(&cwd.join(value))?
                });
            }
            "--plugin-dir" => found
                .plugin_folders
                .extend(values.iter().map(|folder| cwd.join(folder))),
            _ => {}
        }
    }
    Some(found)
}

/// The connectors a Codex's own command says something about; none when it chooses settings that
/// aren't judged here.
fn codex_named(argv: &[String], cwd: &Path) -> Option<BTreeSet<String>> {
    let mut named = BTreeSet::new();
    for (flag, values) in flags_of(argv) {
        let setting = match flag {
            "--ignore-user-config" | "--remote" | "--cloud" => return None,
            "-C" | "--cd" if values.first().is_none_or(|folder| Path::new(folder) != cwd) => {
                return None;
            }
            "-c" | "--config" => values.first().copied().unwrap_or_default(),
            // `-cname=value`
            _ if !flag.starts_with("--") => flag.strip_prefix("-c").unwrap_or_default(),
            _ => continue,
        };
        let key = setting.split('=').next().unwrap_or_default().trim();
        let Some(rest) = key.strip_prefix("mcp_servers") else {
            continue;
        };
        let name = rest
            .strip_prefix('.')?
            .split('.')
            .next()
            .unwrap_or_default();
        named.insert(name.trim_matches(['"', '\'']).to_string());
    }
    Some(named)
}

/// The flags for a `claude` or `codex` (`family`) Ghostex starts in `cwd` with `profile`, `envs`
/// and `argv`; none for any other agent, none for a custom agent that starts a program of its own,
/// and none for a GBot's chat, which keeps the tools its GBot was given.
pub(crate) fn when_used_args(
    family: &str,
    profile: &AcpLaunchProfile,
    envs: &[(String, String)],
    argv: &[String],
    cwd: &Path,
) -> Vec<String> {
    // Unit tests assert exact argv, which must not depend on the user's settings.
    if cfg!(test) || profile.gbot_chat || profile.gbot_api_chat || profile.custom_agent.is_some() {
        return Vec::new();
    }
    let paths = get_gxserver_paths(None);
    match family {
        "claude" => {
            let minimal = CLAUDE_MINIMAL_ENV
                .iter()
                .any(|name| is_set(name) || envs.iter().any(|(set, _)| set == name));
            let json = crate::acp::claude_chrome::resolve_claude_config_json_path(profile, envs);
            let folder = crate::acp::claude_chrome::resolve_claude_config_dir(profile, envs);
            let (false, Some(flags), Some(json), Some(folder)) =
                (minimal, claude_flags(&paths, argv, cwd), json, folder)
            else {
                return Vec::new();
            };
            claude_args(&paths, &ClaudeHome::new(json, folder), &flags, cwd)
        }
        "codex" => {
            let Some(named) = codex_named(argv, cwd) else {
                return Vec::new();
            };
            let user_home = crate::resume_lookup::home_dir();
            // An account's own folder holds its organization's rules.
            let account_rules = profile.account_wrapper.as_ref().is_some_and(|account| {
                let accounts = crate::accounts::launch::xswap_root(&user_home).join("accounts");
                let folder = format!("{}-", account.slot);
                std::fs::read_dir(accounts)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|entry| entry.file_name().to_string_lossy().starts_with(&folder))
                    .any(|entry| managed::codex(&entry.path()))
            });
            if account_rules {
                return Vec::new();
            }
            let home = envs
                .iter()
                .find(|(name, _)| name == CODEX_HOME_ENV)
                .map(|(_, home)| PathBuf::from(home))
                // Codex Swap links every account's `config.toml` to this one.
                .unwrap_or_else(|| ghostex_paths::agent_homes::codex_home(&user_home, true));
            codex_args(&paths, &home, &named, cwd)
        }
        _ => Vec::new(),
    }
}

/// Whether `words` plainly start `family`'s own program, after PowerShell's `&`, a `command` or
/// `mise x --`.
fn starts_plainly(family: &str, words: &[String]) -> bool {
    let program = |word: &String| {
        let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
        let name = name.to_ascii_lowercase();
        [".exe", ".cmd", ".bat", ".ps1"]
            .iter()
            .find_map(|ending| name.strip_suffix(ending))
            .unwrap_or(&name)
            .to_string()
    };
    match words {
        [first, rest @ ..] if first == "command" => starts_plainly(family, rest),
        [mise, x, dashes, rest @ ..] if program(mise) == "mise" && x == "x" && dashes == "--" => {
            starts_plainly(family, rest)
        }
        [first, ..] => program(first) == family,
        [] => false,
    }
}

/// `command` with [`when_used_args`] for a Terminal-based chat in `cwd`.
pub(crate) fn with_connectors_when_used(
    family: Option<&str>,
    runtime_settings: Option<&Map<String, Value>>,
    cwd: Option<&str>,
    command: &str,
) -> String {
    let (Some(family @ ("claude" | "codex")), Some(cwd)) = (family, cwd) else {
        return command.to_string();
    };
    if cfg!(test) || command.trim().is_empty() || is_gbot_chat(runtime_settings) {
        return command.to_string();
    }
    #[cfg(windows)]
    let readable = crate::platform::shell::with_plain_native_args(command);
    #[cfg(not(windows))]
    let readable = command;
    let (envs, mut words) = split_leading_env_assignments(tokenize_cli_command(&readable));
    if words.first().is_some_and(|word| word == "&") {
        words.remove(0);
    }
    let home = crate::resume_lookup::home_dir();
    let mut known = Vec::new();
    for (name, value) in envs {
        if !matches!(name.as_str(), CLAUDE_HOME_ENV | CODEX_HOME_ENV) {
            known.push((name, value));
            continue;
        }
        // Written in a way only the shell can read: whose settings they are isn't known.
        let Some(folder) = crate::acp::claude_config_dir::resolve(&value, Some(&home)) else {
            return command.to_string();
        };
        known.push((name, folder.to_string_lossy().into_owned()));
    }
    let on_account = account_wrapper_width(family, &words) > 0;
    if !on_account && !starts_plainly(family, &words) {
        return command.to_string();
    }
    let profile = AcpLaunchProfile {
        account_wrapper: on_account.then(|| AcpAccountWrapper {
            require_session: false,
            bin: words[0].clone(),
            slot: words[2].clone(),
        }),
        ..AcpLaunchProfile::default()
    };
    let args = when_used_args(family, &profile, &known, &words, Path::new(cwd));
    if args.is_empty() {
        return command.to_string();
    }
    let args: Vec<String> = args
        .iter()
        .map(|arg| match arg.as_str() {
            "-c" | "--mcp-config" => arg.clone(),
            _ => quote_shell_arg(arg),
        })
        .collect();
    let command = format!("{} {}", command.trim_end(), args.join(" "));
    // The launch made its earlier arguments right for a `codex.cmd` already.
    #[cfg(windows)]
    let command = crate::agent_cli::launch_path::with_batch_native_args(&command);
    command
}

/// How long the settings page waits for the projects' own connectors: one can be on a network
/// folder that no longer answers.
const LIST_WAIT: Duration = Duration::from_secs(3);

/// The connectors on this computer the switch is about, by name with the agents that have them:
/// what Settings > Connectors lists while the switch is on. Finding them reads every project's
/// settings, so nothing is read while it is off; `asked` is a client's own word on whether it shows
/// them, right after the switch was turned on or never. `folders` are the projects' own.
pub(crate) fn connectors_a_program_provides(
    paths: &GxserverPaths,
    asked: Option<bool>,
    claude_homes: Vec<PathBuf>,
    codex_home: PathBuf,
    folders: Vec<PathBuf>,
) -> Vec<Value> {
    /// The last list, and whether a new one is being made.
    static LAST: Mutex<(Vec<Value>, bool)> = Mutex::new((Vec::new(), false));
    static MADE: Condvar = Condvar::new();
    if !asked.unwrap_or_else(|| every_chat_names(paths).is_some()) {
        return Vec::new();
    }
    let last = || LAST.lock().unwrap_or_else(|error| error.into_inner());
    let mut state = last();
    if !state.1 {
        state.1 = true;
        std::thread::spawn(move || {
            let found = list_programs(&claude_homes, &codex_home, &folders);
            *last() = (found, false);
            MADE.notify_all();
        });
    }
    let (state, _) = MADE
        .wait_timeout_while(state, LIST_WAIT, |(_, being_made)| *being_made)
        .unwrap_or_else(|error| error.into_inner());
    state.0.clone()
}

fn list_programs(claude_homes: &[PathBuf], codex_home: &Path, folders: &[PathBuf]) -> Vec<Value> {
    let mut found: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for home in claude_homes
        .iter()
        .filter_map(|json| ClaudeHome::of(json.clone()))
    {
        // A folder with nothing of its own answers with the user's connectors.
        for folder in folders.iter().map(PathBuf::as_path).chain([codex_home]) {
            for own in home.connectors(folder, &ClaudeFlags::default()) {
                found.entry(own.name).or_default().insert("Claude");
            }
        }
    }
    for (name, _) in codex_connectors(codex_home, codex_home) {
        found.entry(name).or_default().insert("Codex");
    }
    found
        .into_iter()
        .map(|(name, agents)| json!({ "name": name, "agents": agents }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_used_defaults_on_when_connectors_enabled_and_respects_explicit_off() {
        let connectors_on = json!({ "connectorsHidden": false });
        assert!(
            when_used_enabled_in(Some(&connectors_on)),
            "missing connectorsStartWhenUsed should default to on"
        );

        let explicitly_off = json!({
            "connectorsHidden": false,
            "connectorsStartWhenUsed": false,
        });
        assert!(
            !when_used_enabled_in(Some(&explicitly_off)),
            "explicit false must turn it off"
        );

        let explicitly_on = json!({
            "connectorsHidden": false,
            "connectorsStartWhenUsed": true,
        });
        assert!(when_used_enabled_in(Some(&explicitly_on)));

        let connectors_off = json!({
            "connectorsHidden": true,
            "connectorsStartWhenUsed": true,
        });
        assert!(
            !when_used_enabled_in(Some(&connectors_off)),
            "Connectors extension gate still applies"
        );
        assert!(
            !when_used_enabled_in(None),
            "missing settings keeps Connectors off"
        );
    }
}
