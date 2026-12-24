//! The per-skill switches agents keep in their own settings: Claude's `skillOverrides` (in every
//! Claude settings file Ghostex knows, one per account) and Codex's `[[skills.config]]` rules in
//! `~/.codex/config.toml`. Other agents have none, so "Off" can't reach them and the Hub says so.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

use crate::agent_skills_session::claude_user_settings_files;
use crate::platform::kept_file::read_text_if_there;

const CLAUDE_KEY: &str = "skillOverrides";

/// What the agents' own settings say about each skill name.
#[derive(Default)]
pub(crate) struct Switches {
    /// Claude's `skillOverrides` in its default settings file: name → `off`,
    /// `user-invocable-only` or `on`.
    claude: HashMap<String, String>,
    /// Codex's rules in order: (name or canonical SKILL.md path, enabled).
    codex: Vec<(CodexSelector, bool)>,
}

enum CodexSelector {
    Name(String),
    Path(PathBuf),
}

fn codex_config_path(home: &Path) -> PathBuf {
    ghostex_paths::agent_homes::codex_default_home(home).join("config.toml")
}

fn claude_default_settings(home: &Path) -> PathBuf {
    ghostex_paths::agent_homes::claude_default_home(home).join("settings.json")
}

impl Switches {
    pub(crate) fn read(home: &Path) -> Self {
        let claude = fs::read(claude_default_settings(home))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|settings| settings.get(CLAUDE_KEY).and_then(Value::as_object).cloned())
            .map(|overrides| {
                overrides
                    .into_iter()
                    .filter_map(|(name, value)| Some((name, value.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let codex = fs::read_to_string(codex_config_path(home))
            .ok()
            .and_then(|text| text.parse::<DocumentMut>().ok())
            .map(|config| codex_rules(&config))
            .unwrap_or_default();
        Self { claude, codex }
    }

    /// The mode an agent's own switch forces for `name`, if it has one.
    pub(crate) fn forced_mode(
        &self,
        agent_id: &str,
        name: &str,
        skill_file: &Path,
    ) -> Option<&'static str> {
        match agent_id {
            "claude" => match self.claude.get(name).map(String::as_str) {
                Some("off") => Some("off"),
                Some("user-invocable-only") => Some("typed"),
                _ => None,
            },
            "codex" => {
                let file = fs::canonicalize(skill_file).unwrap_or_else(|_| skill_file.into());
                let mut enabled = true;
                for (selector, rule_enabled) in &self.codex {
                    let matches = match selector {
                        CodexSelector::Name(rule) => rule == name,
                        CodexSelector::Path(path) => *path == file,
                    };
                    if matches {
                        enabled = *rule_enabled;
                    }
                }
                (!enabled).then_some("off")
            }
            _ => None,
        }
    }
}

fn codex_rules(config: &DocumentMut) -> Vec<(CodexSelector, bool)> {
    let Some(entries) = config
        .get("skills")
        .and_then(Item::as_table_like)
        .and_then(|skills| skills.get("config"))
    else {
        return Vec::new();
    };
    let tables: Vec<&dyn toml_edit::TableLike> = match entries {
        Item::ArrayOfTables(array) => array
            .iter()
            .map(|table| table as &dyn toml_edit::TableLike)
            .collect(),
        Item::Value(toml_edit::Value::Array(array)) => array
            .iter()
            .filter_map(toml_edit::Value::as_inline_table)
            .map(|table| table as &dyn toml_edit::TableLike)
            .collect(),
        _ => Vec::new(),
    };
    tables
        .into_iter()
        .filter_map(|table| {
            let enabled = table.get("enabled").and_then(Item::as_bool)?;
            let name = table
                .get("name")
                .and_then(Item::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let path = table.get("path").and_then(Item::as_str);
            let selector = match (path, name) {
                (Some(path), None) if Path::new(path).is_absolute() => CodexSelector::Path(
                    fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)),
                ),
                (None, Some(name)) => CodexSelector::Name(name.to_string()),
                _ => return None,
            };
            Some((selector, enabled))
        })
        .collect()
}

/// Sets Claude's override for `name` in every Claude settings file (`Some("off")`, or `None` to
/// remove an `off` or `user-invocable-only` entry). A file that isn't a JSON object is left alone,
/// and named in the error when the skill should have been turned off there.
pub(crate) fn set_claude_override(
    home: &Path,
    name: &str,
    value: Option<&str>,
) -> Result<(), String> {
    let mut files = claude_user_settings_files(home);
    if files.is_empty() {
        files.push(claude_default_settings(home));
    }
    let mut left_alone = None;
    for file in files {
        let text = read_text_if_there(&file)
            .map_err(|error| format!("Couldn't read {}: {error}", file.display()))?;
        let mut settings = match text.as_deref().map(serde_json::from_str::<Value>) {
            Some(Ok(Value::Object(settings))) => settings,
            Some(_) => {
                left_alone = Some(file);
                continue;
            }
            None if value.is_some() => Map::new(),
            None => continue,
        };
        let overrides = settings
            .entry(CLAUDE_KEY)
            .or_insert_with(|| Value::Object(Map::new()));
        let Some(overrides) = overrides.as_object_mut() else {
            continue;
        };
        let changed = match value {
            Some(value) => {
                overrides
                    .insert(name.to_string(), Value::String(value.into()))
                    .as_ref()
                    != Some(&Value::String(value.into()))
            }
            None => match overrides.get(name).and_then(Value::as_str) {
                Some("off" | "user-invocable-only") => overrides.remove(name).is_some(),
                _ => false,
            },
        };
        if overrides.is_empty() {
            settings.remove(CLAUDE_KEY);
        }
        if changed {
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let text = serde_json::to_string_pretty(&Value::Object(settings))
                .map_err(|error| error.to_string())?;
            fs::write(&file, format!("{text}\n")).map_err(|error| error.to_string())?;
        }
    }
    match left_alone {
        Some(file) if value.is_some() => Err(format!(
            "{} isn't valid JSON, so Ghostex left it alone and the skill is still on there.",
            file.display()
        )),
        _ => Ok(()),
    }
}

/// Turns `name` off in Codex (`enabled = false`) or drops the name rules that turned it off.
pub(crate) fn set_codex_off(home: &Path, name: &str, off: bool) -> Result<(), String> {
    let path = codex_config_path(home);
    let text = read_text_if_there(&path)
        .map_err(|error| format!("Couldn't read {}: {error}", path.display()))?
        .unwrap_or_default();
    let mut config = text
        .parse::<DocumentMut>()
        .map_err(|_| "Codex's config.toml can't be read, so Ghostex left it alone.".to_string())?;
    let skills = config
        .entry("skills")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_like_mut()
        .ok_or("Codex's config.toml has a `skills` value Ghostex can't change.")?;
    let entries = skills
        .entry("config")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    let Some(array) = entries.as_array_of_tables_mut() else {
        return Err("Codex's config.toml lists skills in a form Ghostex can't change.".into());
    };
    let before = array.len();
    array.retain(|table| table.get("name").and_then(Item::as_str) != Some(name));
    if off {
        let mut table = Table::new();
        table.insert("name", toml_edit::value(name));
        table.insert("enabled", toml_edit::value(false));
        array.push(table);
    }
    if !off && array.len() == before {
        return Ok(());
    }
    if array.is_empty() {
        skills.remove("config");
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&path, config.to_string()).map_err(|error| error.to_string())
}
