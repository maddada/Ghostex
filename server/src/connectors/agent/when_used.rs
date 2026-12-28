//! "Start connectors only when used" (Settings > Connectors): the connectors in Claude's and
//! Codex's own settings that a chat Ghostex starts gets through `ghostex connectors relay`, which
//! starts the real program with its first call (server/agent-tools/src/relay.rs). This file finds
//! them, writes the launch flags, and reads one's own settings again when its relay starts.
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User (Q3443, "build"): the switch is off by default and applies to a computer's own chats. With it on, every connector a program on this computer provides starts with its first call; one can be set to start with every chat. The agents' own files are never edited.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! The relay takes the connector's own name for one launch, so its tools keep their names and the chat's rules for them keep working. Measured with stand-in connectors: Claude Code 2.1.358 lets a `--mcp-config` entry win over the same name in its user, local and project settings without starting the other, and leaves one switched off in `/mcp` off; Codex 0.180.0 merges `-c mcp_servers.<name>.command` into the connector's own table, so its variables, folder, time limits, approvals and hidden tools stay as they are.
//! A key in a connector's settings goes nowhere new: the flags and the file name only which settings file to read, and `ghostex connectors relay` reads it there when it starts. It is left alone whenever it isn't clear which program the agent would start or whether it may: a project's connector the user has not approved, a name a nearer settings file uses too, or a computer whose administrator allows connectors by their command.
//! SEE-ALSO: server/src/connectors/agent/launch.rs (Ghostex's own connector tools, the same two flags).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use ghostex_agent_tools::relay;

use crate::acp::spec::{
    account_wrapper_width, split_leading_env_assignments, tokenize_cli_command, AcpAccountWrapper,
    AcpLaunchProfile,
};
use crate::agents::{codex_toml_string, is_gbot_chat, quote_shell_arg};
use crate::paths::{get_gxserver_paths, GxserverPaths};

/// The switch, and the names of the connectors that start with every chat all the same.
const SETTING: &str = "connectorsStartWhenUsed";
const EVERY_CHAT_SETTING: &str = "connectorsStartWithEveryChat";
/// Seconds without a call before a program stops, for a test that can't wait ten minutes.
const IDLE_ENV: &str = "GHOSTEX_CONNECTOR_IDLE_SECONDS";

/// How a connector is started: what its own settings say.
struct Definition {
    command: String,
    args: Vec<String>,
    /// Set on top of the agent's own variables; empty for Codex, which sets them itself.
    env: Vec<(String, String)>,
    /// The names of every variable its settings give it.
    env_names: Vec<String>,
}

/// Which settings file has a connector, and where in it.
enum Source<'a> {
    /// `mcpServers` of a Claude file, or of `projects.<folder>` in it.
    Claude {
        file: &'a Path,
        folder: Option<&'a str>,
    },
    Codex {
        file: &'a Path,
    },
}

impl Source<'_> {
    fn words(&self) -> Vec<String> {
        let path = |path: &Path| path.to_string_lossy().into_owned();
        match self {
            Source::Claude { file, folder } => ["--claude".to_string(), path(file)]
                .into_iter()
                .chain(
                    folder
                        .iter()
                        .flat_map(|folder| ["--folder".to_string(), folder.to_string()]),
                )
                .collect(),
            Source::Codex { file } => vec!["--codex".to_string(), path(file)],
        }
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn read_toml(path: &Path) -> Option<toml_edit::DocumentMut> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// A Claude entry that starts a program on this computer.
fn starts_a_program(entry: &Value) -> bool {
    matches!(
        entry.get("type").and_then(Value::as_str),
        None | Some("stdio")
    ) && entry
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(|command| !command.trim().is_empty() && !is_ghostex(command))
}

/// Ghostex's own tool servers are small already.
fn is_ghostex(command: &str) -> bool {
    Path::new(command)
        .file_stem()
        .is_some_and(|name| matches!(name.to_str(), Some("ghostex" | "gx" | "ghostex-mcp")))
}

/// `${NAME}` and `${NAME:-default}` as Claude writes them out; one that isn't set stays as it is.
fn written_out(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(end) = rest[start..].find('}') else {
            break;
        };
        out.push_str(&rest[..start]);
        let inside = &rest[start + 2..start + end];
        let (name, default) = match inside.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (inside, None),
        };
        match std::env::var(name).ok().or(default.map(str::to_string)) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..=start + end]),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

fn claude_definition(entry: &Value) -> Option<Definition> {
    if !starts_a_program(entry) {
        return None;
    }
    let env: Vec<(String, String)> = entry
        .get("env")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), written_out(value.as_str()?))))
        .collect();
    Some(Definition {
        command: written_out(entry.get("command")?.as_str()?),
        args: strings(entry.get("args"))
            .iter()
            .map(|arg| written_out(arg))
            .collect(),
        env_names: env.iter().map(|(name, _)| name.clone()).collect(),
        env,
    })
}

fn codex_definition(table: &dyn toml_edit::TableLike) -> Option<Definition> {
    let text = |key: &str| table.get(key).and_then(toml_edit::Item::as_str);
    if table.get("url").is_some()
        || table.get("enabled").and_then(toml_edit::Item::as_bool) == Some(false)
    {
        return None;
    }
    let command = text("command").filter(|command| !command.trim().is_empty())?;
    if is_ghostex(command) {
        return None;
    }
    let texts = |key: &str| -> Vec<String> {
        table
            .get(key)
            .and_then(toml_edit::Item::as_array)
            .into_iter()
            .flat_map(toml_edit::Array::iter)
            .filter_map(toml_edit::Value::as_str)
            .map(str::to_string)
            .collect()
    };
    let mut env_names = texts("env_vars");
    if let Some(env) = table.get("env").and_then(toml_edit::Item::as_table_like) {
        env_names.extend(env.iter().map(|(name, _)| name.to_string()));
    }
    Some(Definition {
        command: command.to_string(),
        args: texts("args"),
        env: Vec::new(),
        env_names,
    })
}

fn definition(source: &Source, name: &str) -> Option<Definition> {
    match source {
        Source::Claude { file, folder } => {
            let settings = read_json(file)?;
            let at = match folder {
                Some(folder) => settings.get("projects")?.get(*folder)?,
                None => &settings,
            };
            claude_definition(at.get("mcpServers")?.get(name)?)
        }
        Source::Codex { file } => codex_definition(
            read_toml(file)?
                .get("mcp_servers")?
                .get(name)?
                .as_table_like()?,
        ),
    }
}

/// `ghostex connectors relay …`, which an agent starts in a connector's place: reads how the
/// connector is started and becomes its relay. Its arguments are the ones [`relay_words`] writes.
pub(crate) fn run_relay(words: &[String]) -> Result<(), String> {
    let mut file = None;
    let mut codex = false;
    let mut folder = None;
    let mut name = String::new();
    let mut lists = PathBuf::new();
    let mut idle = relay::IDLE;
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let value = words
            .next()
            .ok_or_else(|| format!("{word} needs a value."))?;
        match word.as_str() {
            "--claude" => file = Some(PathBuf::from(value)),
            "--codex" => (file, codex) = (Some(PathBuf::from(value)), true),
            "--folder" => folder = Some(value.as_str()),
            "--name" => name = value.clone(),
            "--lists" => lists = PathBuf::from(value),
            "--idle-seconds" => {
                idle = std::time::Duration::from_secs(value.parse().map_err(|_| {
                    format!("--idle-seconds needs a number of seconds, not \"{value}\".")
                })?);
            }
            other => return Err(format!("Unknown option {other}.")),
        }
    }
    let file = file.ok_or("Ghostex starts this for a chat; it is not a command to run by hand.")?;
    let source = if codex {
        Source::Codex { file: &file }
    } else {
        Source::Claude {
            file: &file,
            folder,
        }
    };
    let found = definition(&source, &name)
        .ok_or_else(|| format!("{name} is not in {} any more.", file.display()))?;
    for (name, value) in &found.env {
        std::env::set_var(name, value);
    }
    let options = relay::Options {
        name,
        lists,
        idle,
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

/// The arguments of `ghostex` for one connector's relay.
fn relay_words(paths: &GxserverPaths, source: &Source, name: &str) -> Vec<String> {
    let mut words = vec!["connectors".to_string(), "relay".to_string()];
    words.extend(source.words());
    words.extend([
        "--name".to_string(),
        name.to_string(),
        "--lists".to_string(),
        own_folder(paths)
            .join("lists")
            .to_string_lossy()
            .into_owned(),
    ]);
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

/// The user's choice on this computer; `None` while the switch, or Connectors itself, is off.
fn every_chat_names(paths: &GxserverPaths) -> Option<BTreeSet<String>> {
    let settings = crate::session_lifecycle::read_sidebar_settings(paths)?;
    if settings.get(SETTING).and_then(Value::as_bool) != Some(true)
        || !super::super::connectors_enabled_in(Some(&settings))
    {
        return None;
    }
    Some(
        strings(settings.get(EVERY_CHAT_SETTING))
            .into_iter()
            .collect(),
    )
}

/// One Claude account's settings.
struct ClaudeHome {
    /// `.claude.json`: the user's connectors, and each folder's own.
    json: PathBuf,
    own: Value,
    /// The user's `settings.json`.
    settings: Option<Value>,
}

impl ClaudeHome {
    /// `folder` is where its `settings.json` is.
    fn read(json: PathBuf, folder: &Path) -> Option<ClaudeHome> {
        Some(ClaudeHome {
            own: read_json(&json)?,
            settings: read_json(&folder.join("settings.json")),
            json,
        })
    }
}

/// The administrator's own files: `managed-mcp.json` replaces every connector, and
/// `managed-settings.json` may allow them by command.
fn claude_managed_folder() -> PathBuf {
    PathBuf::from(if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else if cfg!(windows) {
        "C:\\Program Files\\ClaudeCode"
    } else {
        "/etc/claude-code"
    })
}

/// Claude's connectors for a chat in `cwd` that a relay may stand in for: each one's name, entry
/// and place. The nearest settings win, as in Claude: this folder's, the project's, the user's.
fn claude_connectors(
    home: &ClaudeHome,
    cwd: &Path,
) -> Vec<(String, Value, PathBuf, Option<String>)> {
    let managed = claude_managed_folder();
    if managed.join("managed-mcp.json").exists() {
        return Vec::new();
    }
    let settings: Vec<Value> = [
        cwd.join(".claude").join("settings.json"),
        cwd.join(".claude").join("settings.local.json"),
        managed.join("managed-settings.json"),
    ]
    .iter()
    .filter_map(|file| read_json(file))
    .chain(home.settings.clone())
    .collect();
    if settings.iter().any(|settings| {
        ["allowedMcpServers", "deniedMcpServers"]
            .iter()
            .any(|key| settings.get(*key).is_some())
    }) {
        return Vec::new();
    }
    // Claude files a folder's own connectors under its repository's main checkout, or under the
    // folder itself outside one (measured in subfolders and worktrees).
    let root = cwd
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .map_or_else(
            || std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf()),
            crate::project_file::main_checkout_root,
        );
    let folder = root.to_string_lossy().into_owned();
    let folder = if cfg!(windows) {
        folder.replace('\\', "/")
    } else {
        folder
    };
    let here = home.own.get("projects").and_then(|all| all.get(&folder));
    let listed = |key: &str, name: &str| {
        here.into_iter()
            .chain(&settings)
            .any(|settings| strings(settings.get(key)).iter().any(|one| one == name))
    };
    let all_approved = here.into_iter().chain(&settings).any(|settings| {
        settings
            .get("enableAllProjectMcpServers")
            .and_then(Value::as_bool)
            == Some(true)
    });
    let mut found: BTreeMap<String, Option<(Value, PathBuf, Option<String>)>> = BTreeMap::new();
    let mut add = |servers: Option<&Value>, file: &Path, folder: Option<&str>, project: bool| {
        for (name, entry) in servers.and_then(Value::as_object).into_iter().flatten() {
            let approved = !project
                || ((all_approved || listed("enabledMcpjsonServers", name))
                    && !listed("disabledMcpjsonServers", name));
            // A nearer one keeps its name even when it is left alone.
            found.entry(name.clone()).or_insert_with(|| {
                (approved && starts_a_program(entry)).then(|| {
                    (
                        entry.clone(),
                        file.to_path_buf(),
                        folder.map(str::to_string),
                    )
                })
            });
        }
    };
    add(
        here.and_then(|here| here.get("mcpServers")),
        &home.json,
        Some(&folder),
        false,
    );
    for folder in cwd.ancestors() {
        let file = folder.join(".mcp.json");
        if let Some(project) = read_json(&file) {
            add(project.get("mcpServers"), &file, None, true);
        }
    }
    add(home.own.get("mcpServers"), &home.json, None, false);
    found
        .into_iter()
        .filter_map(|(name, found)| {
            let (entry, file, folder) = found?;
            Some((name, entry, file, folder))
        })
        .collect()
}

/// `--mcp-config <file>` with a relay in the place of each connector.
fn claude_args(paths: &GxserverPaths, json: PathBuf, folder: &Path, cwd: &Path) -> Vec<String> {
    let Some(every_chat) = every_chat_names(paths) else {
        return Vec::new();
    };
    if !crate::agent_data_access::sign_ins_allowed_at(paths) {
        return Vec::new();
    }
    let Some(home) = ClaudeHome::read(json, folder) else {
        return Vec::new();
    };
    let cli = super::launch::cli_executable();
    let mut servers = Map::new();
    for (name, entry, file, folder) in claude_connectors(&home, cwd) {
        if every_chat.contains(&name) {
            continue;
        }
        let source = Source::Claude {
            file: &file,
            folder: folder.as_deref(),
        };
        let mut relay = json!({
            "command": cli,
            "args": relay_words(paths, &source, &name),
        });
        // Time limits and the like stay as they are; text could be a key.
        for (field, value) in entry.as_object().into_iter().flatten() {
            if value.is_number() || value.is_boolean() || field == "type" {
                relay[field] = value.clone();
            }
        }
        servers.insert(name, relay);
    }
    if servers.is_empty() {
        return Vec::new();
    }
    // One file per account and folder: Claude reads it when it starts.
    let place = Sha256::digest(format!("{}\n{}", home.json.display(), cwd.display()));
    let place: String = place[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let file = own_folder(paths).join(format!("claude-{place}.json"));
    match super::launch::write_if_changed(&file, &json!({ "mcpServers": servers })) {
        Ok(()) => vec![
            "--mcp-config".to_string(),
            file.to_string_lossy().into_owned(),
        ],
        Err(error) => {
            eprintln!("Connectors start with a Claude chat: {error}");
            Vec::new()
        }
    }
}

/// The names in the `mcp_servers` of a Codex settings file.
fn codex_names(file: &Path) -> BTreeSet<String> {
    read_toml(file)
        .and_then(|settings| {
            Some(
                settings
                    .get("mcp_servers")?
                    .as_table_like()?
                    .iter()
                    .map(|(name, _)| name.to_string())
                    .collect(),
            )
        })
        .unwrap_or_default()
}

/// Codex's connectors for a chat in `cwd` that a relay may stand in for.
fn codex_connectors(file: &Path, cwd: &Path) -> Vec<String> {
    // The administrator's list allows connectors by their command.
    if read_toml(Path::new("/etc/codex/requirements.toml"))
        .is_some_and(|rules| rules.get("mcp_servers").is_some())
    {
        return Vec::new();
    }
    // A project's own settings, and a profile's, go over the user's.
    let mut nearer: BTreeSet<String> = cwd
        .ancestors()
        .map(|folder| folder.join(".codex").join("config.toml"))
        .filter(|project| project != file)
        .flat_map(|project| codex_names(&project))
        .collect();
    for entry in file
        .parent()
        .and_then(|home| std::fs::read_dir(home).ok())
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry
            .file_name()
            .to_string_lossy()
            .ends_with(".config.toml")
        {
            nearer.extend(codex_names(&entry.path()));
        }
    }
    let Some(settings) = read_toml(file) else {
        return Vec::new();
    };
    settings
        .get("mcp_servers")
        .and_then(toml_edit::Item::as_table_like)
        .into_iter()
        .flat_map(|servers| servers.iter())
        .filter(|(name, _)| {
            // Codex splits the key of a `-c` at every dot.
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                && !nearer.contains(*name)
        })
        .filter(|(_, server)| server.as_table_like().and_then(codex_definition).is_some())
        .map(|(name, _)| name.to_string())
        .collect()
}

/// `-c mcp_servers.<name>.command=…` and `.args=…` with each connector's relay.
fn codex_args(
    paths: &GxserverPaths,
    codex_home: &Path,
    argv: &[String],
    cwd: &Path,
) -> Vec<String> {
    let Some(every_chat) = every_chat_names(paths) else {
        return Vec::new();
    };
    let file = codex_home.join("config.toml");
    let cli = codex_toml_string(&super::launch::cli_executable());
    let source = Source::Codex { file: &file };
    codex_connectors(&file, cwd)
        .into_iter()
        .filter(|name| !every_chat.contains(name))
        // One the agent's own command says something about.
        .filter(|name| {
            let own = format!("mcp_servers.{name}.");
            !argv.iter().any(|arg| arg.contains(&own))
        })
        .flat_map(|name| {
            let words = relay_words(paths, &source, &name)
                .iter()
                .map(|word| codex_toml_string(word))
                .collect::<Vec<_>>()
                .join(",");
            [
                "-c".to_string(),
                format!("mcp_servers.{name}.command={cli}"),
                "-c".to_string(),
                format!("mcp_servers.{name}.args=[{words}]"),
            ]
        })
        .collect()
}

/// A Claude whose command says itself which settings or connectors it reads.
fn claude_reads_others(paths: &GxserverPaths, argv: &[String]) -> bool {
    let own = paths.root_dir.join("connectors");
    let mut in_list = false;
    argv.iter().any(|arg| {
        let (flag, value) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (arg.as_str(), None),
        };
        if flag.starts_with('-') {
            in_list = flag == "--mcp-config";
            return matches!(flag, "--strict-mcp-config" | "--setting-sources")
                || (in_list && value.is_some_and(|value| !Path::new(value).starts_with(&own)));
        }
        in_list && !Path::new(arg).starts_with(&own)
    })
}

/// The flags for a `claude` or `codex` (`family`) Ghostex starts in `cwd` with `profile`, `envs`
/// and `argv`; none for any other agent, and none for a GBot's chat, which keeps the tools its
/// GBot was given.
pub(crate) fn when_used_args(
    family: &str,
    profile: &AcpLaunchProfile,
    envs: &[(String, String)],
    argv: &[String],
    cwd: &Path,
) -> Vec<String> {
    // Unit tests assert exact argv, which must not depend on the user's settings.
    if cfg!(test) || profile.gbot_chat || profile.gbot_api_chat {
        return Vec::new();
    }
    let paths = get_gxserver_paths(None);
    match family {
        "claude" if !claude_reads_others(&paths, argv) => {
            let json = crate::acp::claude_chrome::resolve_claude_config_json_path(profile, envs);
            let folder = crate::acp::claude_chrome::resolve_claude_config_dir(profile, envs);
            let (Some(json), Some(folder)) = (json, folder) else {
                return Vec::new();
            };
            claude_args(&paths, json, &folder, cwd)
        }
        "codex" => {
            let home = envs
                .iter()
                .find(|(name, _)| name == "CODEX_HOME")
                .map(|(_, home)| PathBuf::from(home))
                // Codex Swap links every account's `config.toml` to this one.
                .unwrap_or_else(|| {
                    ghostex_paths::agent_homes::codex_home(&crate::resume_lookup::home_dir(), true)
                });
            codex_args(&paths, &home, argv, cwd)
        }
        _ => Vec::new(),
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
    let (envs, words) = split_leading_env_assignments(tokenize_cli_command(command));
    let home = crate::resume_lookup::home_dir();
    let envs: Vec<(String, String)> = envs
        .into_iter()
        .filter(|(name, _)| matches!(name.as_str(), "CLAUDE_CONFIG_DIR" | "CODEX_HOME"))
        .filter_map(|(name, value)| {
            let folder = crate::acp::claude_config_dir::resolve(&value, Some(&home))?;
            Some((name, folder.to_string_lossy().into_owned()))
        })
        .collect();
    let profile = AcpLaunchProfile {
        account_wrapper: (account_wrapper_width(family, &words) > 0).then(|| AcpAccountWrapper {
            bin: words[0].clone(),
            slot: words[2].clone(),
        }),
        ..AcpLaunchProfile::default()
    };
    let args = when_used_args(family, &profile, &envs, &words, Path::new(cwd));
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
    format!("{} {}", command.trim_end(), args.join(" "))
}

/// The connectors on this computer the switch is about, by name with the agents that have them:
/// what Settings > Connectors lists. `folders` are the projects' own.
pub(crate) fn connectors_a_program_provides(
    claude_homes: &[PathBuf],
    codex_home: &Path,
    folders: &[PathBuf],
) -> Vec<Value> {
    let mut found: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for json in claude_homes {
        let Some(parent) = json.parent() else {
            continue;
        };
        // The default login keeps `.claude.json` beside `.claude`, every other account inside it.
        let beside = parent.join(".claude");
        let folder = if beside.is_dir() { &beside } else { parent };
        let Some(home) = ClaudeHome::read(json.clone(), folder) else {
            continue;
        };
        // A folder with nothing of its own answers with the user's connectors.
        for folder in folders.iter().map(PathBuf::as_path).chain([codex_home]) {
            for (name, ..) in claude_connectors(&home, folder) {
                found.entry(name).or_default().insert("Claude");
            }
        }
    }
    for name in codex_connectors(&codex_home.join("config.toml"), codex_home) {
        found.entry(name).or_default().insert("Codex");
    }
    found
        .into_iter()
        .map(|(name, agents)| json!({ "name": name, "agents": agents }))
        .collect()
}
