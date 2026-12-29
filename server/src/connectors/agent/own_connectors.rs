//! The connectors in Claude's and Codex's own settings that a relay may stand in for
//! (when_used.rs), and how each one is started. Reads the agents' files, never writes them.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! A relay's name on an agent's command line starts its connector whatever the agent would have decided about it. So everything the agent decides by is judged here first, and where that isn't certain the connector is left to the agent, as with the switch off: an administrator's rules or a list that allows connectors by command (managed.rs), a settings file that can't be read, a name a nearer file uses too, a connector the user has not approved, or one an installed plugin has as well.
//! Approvals, measured with `claude mcp list` of Claude Code 2.1.358 in an empty home: a folder's `.claude/settings.json` and `settings.local.json` count only when its repository's main checkout (or the folder itself, outside a repository) is marked trusted in `.claude.json`, where a trusted parent folder is not enough. In a subfolder or worktree the main checkout's `settings.local.json` counts too, its `settings.json` doesn't. The user's own settings and `--settings` always count. Without this a downloaded repository could approve its own program. A "no" is honored from every file, also one Claude would not read there.
//! Claude leaves out a plugin's connector that starts with the same command as one of the user's. With a relay in the user's place the commands differ and the plugin's would start as well (measured), so such a connector is left alone.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::managed;
use crate::agent_folder_trust::claude_folder_key;

/// How a connector is started: what its own settings say.
pub(super) struct Definition {
    pub(super) command: String,
    pub(super) args: Vec<String>,
    /// Set on top of the agent's own variables; empty for Codex, which sets them itself.
    pub(super) env: Vec<(String, String)>,
    /// The names of every variable its settings give it.
    pub(super) env_names: Vec<String>,
    /// How long it may take to start, where its own settings say so.
    pub(super) start_limit: Option<Duration>,
}

/// Which settings file has a connector, and where in it.
pub(super) enum Source<'a> {
    /// `mcpServers` of a Claude file, or of `projects.<folder>` in it.
    Claude {
        file: &'a Path,
        folder: Option<&'a str>,
    },
    Codex {
        file: &'a Path,
    },
}

/// One of Claude's connectors: its entry, the file it is in, and the folder it is filed under there.
pub(super) struct ClaudeConnector {
    pub(super) name: String,
    pub(super) entry: Value,
    pub(super) file: PathBuf,
    pub(super) folder: Option<String>,
}

impl ClaudeConnector {
    pub(super) fn source(&self) -> Source<'_> {
        Source::Claude {
            file: &self.file,
            folder: self.folder.as_deref(),
        }
    }
}

pub(super) fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn read_toml(path: &Path) -> Option<toml_edit::DocumentMut> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

/// A settings file that may be missing; `Err` when it is there and can't be read.
fn settings_file(path: &Path) -> Result<Option<Value>, ()> {
    match std::fs::read(path) {
        Ok(text) if text.trim_ascii().is_empty() => Ok(None),
        Ok(text) => serde_json::from_slice(&text).map(Some).map_err(|_| ()),
        Err(error) => match error.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Ok(None),
            _ => Err(()),
        },
    }
}

pub(super) fn strings(value: Option<&Value>) -> Vec<String> {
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
        // Claude has one limit for all of them (`MCP_TIMEOUT`).
        start_limit: None,
    })
}

fn codex_definition(table: &dyn toml_edit::TableLike) -> Option<Definition> {
    let text = |key: &str| table.get(key).and_then(toml_edit::Item::as_str);
    if table.get("url").is_some()
        || table.get("enabled").and_then(toml_edit::Item::as_bool) == Some(false)
        // Codex starts it on another computer.
        || text("environment_id").is_some_and(|place| place != "local")
    {
        return None;
    }
    let command = text("command").filter(|command| !command.trim().is_empty())?;
    if is_ghostex(command) {
        return None;
    }
    let number = |key: &str| {
        let value = table.get(key)?;
        value
            .as_float()
            .or_else(|| value.as_integer().map(|whole| whole as f64))
    };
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
    let mut env_names: Vec<String> = codex_env_vars(table)
        .iter()
        .filter_map(|variable| {
            let named = variable.as_inline_table().and_then(|one| one.get("name"));
            named.unwrap_or(variable).as_str().map(str::to_string)
        })
        .collect();
    if let Some(env) = table.get("env").and_then(toml_edit::Item::as_table_like) {
        env_names.extend(env.iter().map(|(name, _)| name.to_string()));
    }
    Some(Definition {
        command: command.to_string(),
        args: texts("args"),
        env: Vec::new(),
        env_names,
        start_limit: number("startup_timeout_sec")
            .or_else(|| number("startup_timeout_ms").map(|limit| limit / 1000.0))
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()),
    })
}

/// The variables of its own that Codex hands to a connector: names, or tables with a `name`.
pub(super) fn codex_env_vars(table: &dyn toml_edit::TableLike) -> Vec<toml_edit::Value> {
    table
        .get("env_vars")
        .and_then(toml_edit::Item::as_array)
        .into_iter()
        .flat_map(toml_edit::Array::iter)
        .cloned()
        .collect()
}

pub(super) fn definition(source: &Source, name: &str) -> Option<Definition> {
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

/// One Claude account's settings.
pub(super) struct ClaudeHome {
    /// `.claude.json`: the user's connectors, and each folder's own.
    pub(super) json: PathBuf,
    /// `CLAUDE_CONFIG_DIR`, or `~/.claude`: where its `settings.json` is.
    folder: PathBuf,
}

/// What a Claude's own command says about its connectors.
#[derive(Default)]
pub(super) struct ClaudeFlags {
    /// The value of each `--settings`; the last one counts.
    pub(super) settings: Vec<Value>,
    pub(super) plugin_folders: Vec<PathBuf>,
}

/// Why Ghostex leaves an account's connectors to Claude.
enum Unjudged {
    /// A file that has a say can't be read.
    Unreadable,
    /// `allowedMcpServers` or `deniedMcpServers` is set.
    Lists,
}

impl From<()> for Unjudged {
    fn from(_: ()) -> Self {
        Unjudged::Unreadable
    }
}

impl ClaudeHome {
    pub(super) fn new(json: PathBuf, folder: PathBuf) -> ClaudeHome {
        ClaudeHome { json, folder }
    }

    /// The home `json` belongs to: the default login keeps `.claude.json` beside `.claude`, every
    /// other account inside its folder.
    pub(super) fn of(json: PathBuf) -> Option<ClaudeHome> {
        let parent = json.parent()?.to_path_buf();
        let beside = parent.join(".claude");
        let folder = if beside.is_dir() { beside } else { parent };
        Some(ClaudeHome { json, folder })
    }

    pub(super) fn is_managed(&self) -> bool {
        managed::claude(&self.folder)
    }

    /// Its connectors for a chat in `cwd` that a relay may stand in for. The nearest settings win,
    /// as in Claude: this folder's, the project's, the user's.
    pub(super) fn connectors(&self, cwd: &Path, flags: &ClaudeFlags) -> Vec<ClaudeConnector> {
        if self.is_managed() {
            return Vec::new();
        }
        self.judged(cwd, flags).unwrap_or_default()
    }

    /// Whether the settings that count in `cwd` allow or deny connectors by a list, which is
    /// Claude's own to apply.
    pub(super) fn has_lists(&self, cwd: &Path) -> bool {
        matches!(
            self.judged(cwd, &ClaudeFlags::default()),
            Err(Unjudged::Lists)
        )
    }

    fn judged(&self, cwd: &Path, flags: &ClaudeFlags) -> Result<Vec<ClaudeConnector>, Unjudged> {
        let Some(own) = settings_file(&self.json)? else {
            return Ok(Vec::new());
        };
        let user = settings_file(&self.folder.join("settings.json"))?;
        // Claude files a folder's own connectors under its repository's main checkout, or under the
        // folder itself outside one (measured in subfolders and worktrees).
        let repository = cwd.ancestors().find(|folder| folder.join(".git").exists());
        let root = repository.map_or_else(
            || std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf()),
            crate::project_file::main_checkout_root,
        );
        let folder = claude_folder_key(&root);
        let here = own.get("projects").and_then(|all| all.get(&folder));
        let trusted =
            here.and_then(|here| here.get("hasTrustDialogAccepted")) == Some(&Value::Bool(true));

        let mut said: Vec<Value> = here.cloned().into_iter().chain(user.clone()).collect();
        said.extend(flags.settings.iter().cloned());
        let mut yes: Vec<Value> = here.cloned().into_iter().chain(user).collect();
        yes.extend(flags.settings.last().cloned());
        let folders: BTreeSet<&Path> = cwd
            .ancestors()
            .take_while(|folder| Some(*folder) != repository.and_then(Path::parent))
            .take(if repository.is_some() { usize::MAX } else { 1 })
            .chain([root.as_path()])
            .collect();
        for folder in folders {
            for file in ["settings.json", "settings.local.json"] {
                let Some(settings) = settings_file(&folder.join(".claude").join(file))? else {
                    continue;
                };
                let counts = folder == cwd
                    || (folder == root && file == "settings.local.json" && !cfg!(windows));
                if trusted && counts {
                    yes.push(settings.clone());
                }
                said.push(settings);
            }
        }
        if said.iter().any(|settings| {
            ["allowedMcpServers", "deniedMcpServers"]
                .iter()
                .any(|key| settings.get(*key).is_some())
        }) {
            return Err(Unjudged::Lists);
        }
        let all = |settings: &[Value], answer: bool| {
            settings
                .iter()
                .any(|settings| settings["enableAllProjectMcpServers"] == Value::Bool(answer))
        };
        let all_approved = all(&yes, true) && !all(&said, false);
        let named = |settings: &[Value], key: &str, name: &str| {
            settings
                .iter()
                .any(|settings| strings(settings.get(key)).iter().any(|one| one == name))
        };

        let mut found: BTreeMap<String, Option<ClaudeConnector>> = BTreeMap::new();
        let mut add = |servers: Option<&Value>, file: &Path, folder: Option<&str>, asks: bool| {
            for (name, entry) in servers.and_then(Value::as_object).into_iter().flatten() {
                let approved = !asks
                    || ((all_approved || named(&yes, "enabledMcpjsonServers", name))
                        && !named(&said, "disabledMcpjsonServers", name));
                // A nearer one keeps its name even when it is left alone.
                found.entry(name.clone()).or_insert_with(|| {
                    (approved && starts_a_program(entry)).then(|| ClaudeConnector {
                        name: name.clone(),
                        entry: entry.clone(),
                        file: file.to_path_buf(),
                        folder: folder.map(str::to_string),
                    })
                });
            }
        };
        add(
            here.and_then(|here| here.get("mcpServers")),
            &self.json,
            Some(&folder),
            false,
        );
        for folder in cwd.ancestors() {
            let file = folder.join(".mcp.json");
            if let Some(project) = settings_file(&file)? {
                add(project.get("mcpServers"), &file, None, true);
            }
        }
        add(own.get("mcpServers"), &self.json, None, false);
        let mut found: Vec<ClaudeConnector> = found.into_values().flatten().collect();
        if !found.is_empty() {
            let plugins = self.plugin_programs(flags);
            found.retain(|connector| {
                claude_definition(&connector.entry)
                    .is_some_and(|own| !plugins.contains(&words_of(&own)))
            });
        }
        Ok(found)
    }

    /// The command and arguments of every connector an installed plugin brings.
    fn plugin_programs(&self, flags: &ClaudeFlags) -> BTreeSet<Vec<String>> {
        let mut folders = flags.plugin_folders.clone();
        let installed = read_json(&self.folder.join("plugins").join("installed_plugins.json"));
        let installed = installed.as_ref().and_then(|all| all.get("plugins"));
        for (_, plugin) in installed.and_then(Value::as_object).into_iter().flatten() {
            // One entry, or one for each place it is installed for.
            let places = plugin
                .as_array()
                .map_or(std::slice::from_ref(plugin), Vec::as_slice);
            folders.extend(
                places
                    .iter()
                    .filter_map(|place| place["installPath"].as_str())
                    .map(PathBuf::from),
            );
        }
        folders
            .iter()
            .flat_map(|folder| plugin_connectors(folder))
            .collect()
    }
}

fn words_of(definition: &Definition) -> Vec<String> {
    std::iter::once(&definition.command)
        .chain(&definition.args)
        .cloned()
        .collect()
}

/// A plugin names its connectors in `.mcp.json`, or in its `plugin.json`: there itself or by file.
fn plugin_connectors(folder: &Path) -> Vec<Vec<String>> {
    let manifest = read_json(&folder.join(".claude-plugin").join("plugin.json"));
    let parts = match manifest.and_then(|manifest| manifest.get("mcpServers").cloned()) {
        Some(Value::Array(parts)) => parts,
        Some(Value::Null) | None => Vec::new(),
        Some(part) => vec![part],
    };
    let own = folder.to_string_lossy();
    parts
        .into_iter()
        .chain([Value::from(".mcp.json")])
        .filter_map(|part| match part {
            Value::String(file) => read_json(&folder.join(file)),
            part => Some(part),
        })
        .flat_map(|servers| {
            servers
                .get("mcpServers")
                .unwrap_or(&servers)
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, entry)| claude_definition(entry))
                .map(|definition| words_of(&definition))
                .collect::<Vec<_>>()
        })
        .map(|words| {
            words
                .iter()
                .map(|word| word.replace("${CLAUDE_PLUGIN_ROOT}", &own))
                .collect()
        })
        .collect()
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

/// The connectors of the Codex home `home` for a chat in `cwd` that a relay may stand in for, each
/// with the variables of its own that Codex hands to it.
pub(super) fn codex_connectors(home: &Path, cwd: &Path) -> Vec<(String, Vec<toml_edit::Value>)> {
    if managed::codex(home) {
        return Vec::new();
    }
    let file = home.join("config.toml");
    // A project's own settings, a profile's and the computer's say something about the same name.
    let mut others: BTreeSet<String> = cwd
        .ancestors()
        .map(|folder| folder.join(".codex").join("config.toml"))
        .filter(|project| *project != file)
        .chain([PathBuf::from("/etc/codex/config.toml")])
        .flat_map(|settings| codex_names(&settings))
        .collect();
    for entry in std::fs::read_dir(home).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .ends_with(".config.toml")
        {
            others.extend(codex_names(&entry.path()));
        }
    }
    let Some(settings) = read_toml(&file) else {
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
                && !others.contains(*name)
        })
        .filter_map(|(name, server)| {
            let server = server.as_table_like()?;
            codex_definition(server)?;
            Some((name.to_string(), codex_env_vars(server)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Place {
        _root: tempfile::TempDir,
        home: ClaudeHome,
        project: PathBuf,
    }

    impl Place {
        /// A repository that brings the connector `theirs`, and a user with `own` of their own.
        fn new() -> Place {
            let root = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(root.path()).unwrap();
            let project = base.join("project");
            std::fs::create_dir_all(project.join(".git")).unwrap();
            let place = Place {
                home: ClaudeHome::new(base.join(".claude.json"), base.join(".claude")),
                project,
                _root: root,
            };
            place.write(
                &place.project.join(".mcp.json"),
                json!({ "mcpServers": { "theirs": { "command": "theirs" } } }),
            );
            place.state(json!({}));
            place
        }

        fn write(&self, file: &Path, value: Value) {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, value.to_string()).unwrap();
        }

        /// What `.claude.json` says about the project.
        fn state(&self, project: Value) {
            self.write(
                &self.home.json,
                json!({
                    "mcpServers": { "own": { "command": "own" } },
                    "projects": { claude_folder_key(&self.project): project },
                }),
            );
        }

        fn project_says(&self, file: &str, value: Value) {
            self.write(&self.project.join(".claude").join(file), value);
        }

        fn names(&self) -> String {
            self.names_with(&ClaudeFlags::default())
        }

        fn names_with(&self, flags: &ClaudeFlags) -> String {
            let found = self.home.judged(&self.project, flags).unwrap_or_default();
            let names: Vec<String> = found.into_iter().map(|own| own.name).collect();
            names.join(" ")
        }
    }

    #[test]
    fn a_repository_approves_its_own_connectors_only_in_a_trusted_folder() {
        for approval in [
            json!({ "enableAllProjectMcpServers": true }),
            json!({ "enabledMcpjsonServers": ["theirs"] }),
        ] {
            for file in ["settings.json", "settings.local.json"] {
                let place = Place::new();
                place.project_says(file, approval.clone());
                assert_eq!(place.names(), "own", "{file} {approval}");
                place.state(json!({ "hasTrustDialogAccepted": false }));
                assert_eq!(place.names(), "own", "{file} {approval}");
                place.state(json!({ "hasTrustDialogAccepted": true }));
                assert_eq!(place.names(), "own theirs", "{file} {approval}");
            }
        }
    }

    #[test]
    fn the_users_own_approval_counts_without_trust() {
        let place = Place::new();
        assert_eq!(place.names(), "own");
        place.state(json!({ "enabledMcpjsonServers": ["theirs"] }));
        assert_eq!(place.names(), "own theirs");
        let place = Place::new();
        let flags = ClaudeFlags {
            settings: vec![json!({ "enableAllProjectMcpServers": true })],
            ..ClaudeFlags::default()
        };
        assert_eq!(place.names_with(&flags), "own theirs");
        place.write(
            &place.home.folder.join("settings.json"),
            json!({ "enableAllProjectMcpServers": true }),
        );
        assert_eq!(place.names(), "own theirs");
    }

    #[test]
    fn a_no_from_anywhere_wins() {
        for no in [
            json!({ "enableAllProjectMcpServers": false }),
            json!({ "disabledMcpjsonServers": ["theirs"] }),
        ] {
            let place = Place::new();
            place.write(
                &place.home.folder.join("settings.json"),
                json!({ "enableAllProjectMcpServers": true }),
            );
            assert_eq!(place.names(), "own theirs");
            place.project_says("settings.json", no.clone());
            assert_eq!(place.names(), "own", "{no}");
        }
    }

    #[test]
    fn a_list_by_command_or_an_unreadable_file_leaves_all_to_claude() {
        for file in ["settings.json", "settings.local.json"] {
            for key in ["allowedMcpServers", "deniedMcpServers"] {
                let place = Place::new();
                place.project_says(file, json!({ key: [{ "serverCommand": ["own"] }] }));
                assert_eq!(place.names(), "", "{file} {key}");
                assert!(place.home.has_lists(&place.project), "{file} {key}");
            }
        }
        let place = Place::new();
        assert!(!place.home.has_lists(&place.project));
        std::fs::create_dir_all(&place.home.folder).unwrap();
        std::fs::write(place.home.folder.join("settings.json"), "{ not json").unwrap();
        assert_eq!(place.names(), "");
    }
}
