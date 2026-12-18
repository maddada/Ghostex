//! What Codex loads from its plugins cache and which skills its `config.toml` turns off.

use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
};

use toml_edit::{DocumentMut, Item};

use super::{front_matter_value, SessionChatSkill};

/// Marketplaces whose plugins are installed on the user's ChatGPT account rather than named in
/// `config.toml` (Codex's `REMOTE_GLOBAL_MARKETPLACE_NAME` and `REMOTE_WORKSPACE_MARKETPLACE_NAME`).
const CODEX_ACCOUNT_MARKETPLACES: &[&str] = &["openai-curated-remote", "workspace-directory"];

/// The user's Codex `config.toml`, parsed once per picker read.
pub(super) fn read_codex_config(codex_home: &Path) -> Option<DocumentMut> {
    fs::read_to_string(codex_home.join("config.toml"))
        .ok()?
        .parse::<DocumentMut>()
        .ok()
}

/// The folders of the plugin versions Codex loads skills from: for each plugin, the one version
/// folder Codex itself picks under `plugins/cache/<marketplace>/<plugin>/`.
///
/// CDXC:AgentSkills 2026-12-19 WHY:
/// GitHub #1871: the picker walked all of `~/.codex/plugins/cache`, so it listed plugins Codex no longer loads and every leftover version. Codex 0.179.0 (`core-plugins/src/loader.rs`) loads a plugin only when a `[plugins."<plugin>@<marketplace>"]` table in the user's `config.toml` names it (on unless `enabled = false`), or when it is installed on the user's ChatGPT account (the `openai-curated-remote` and `workspace-directory` marketplaces, whose on/off state lives on the account, so a cached bundle there counts as installed: removing the plugin deletes its cache), and then only from its active version (`core-plugin-common/src/installed.rs`: `local` if present, else the highest version). `codex plugin list --json` asks the network, so it is too slow to run each time the list opens.
pub(super) fn active_codex_plugin_roots(
    codex_home: &Path,
    config: Option<&DocumentMut>,
) -> Vec<PathBuf> {
    let cache = codex_plugin_cache_root(codex_home);
    let mut plugins = Vec::<(String, String)>::new();
    if let Some(table) = config
        .and_then(|config| config.get("plugins"))
        .and_then(Item::as_table_like)
    {
        for (key, value) in table.iter() {
            let enabled = value
                .as_table_like()
                .and_then(|plugin| plugin.get("enabled"))
                .and_then(Item::as_bool)
                .unwrap_or(true);
            let Some((plugin, marketplace)) = key.rsplit_once('@') else {
                continue;
            };
            if enabled
                && !CODEX_ACCOUNT_MARKETPLACES.contains(&marketplace)
                && is_plain_segment(plugin)
                && is_plain_segment(marketplace)
            {
                plugins.push((marketplace.to_string(), plugin.to_string()));
            }
        }
    }
    for marketplace in CODEX_ACCOUNT_MARKETPLACES
        .iter()
        .filter(|_| !signed_in_without_chatgpt(codex_home))
    {
        for plugin in child_directory_names(&cache.join(marketplace)) {
            plugins.push(((*marketplace).to_string(), plugin));
        }
    }
    plugins.sort();
    plugins.dedup();
    plugins
        .into_iter()
        .filter_map(|(marketplace, plugin)| {
            let base = cache.join(marketplace).join(plugin);
            active_plugin_version(&base).map(|version| base.join(version))
        })
        .collect()
}

/// Whether Codex's saved sign-in is an API key with no ChatGPT account: Codex then loads no plugin
/// installed on an account. No `auth.json` (sign-in kept in the system keyring) reads as signed in,
/// so a skill Codex does load is never hidden.
fn signed_in_without_chatgpt(codex_home: &Path) -> bool {
    fs::read(codex_home.join("auth.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|auth| !auth["tokens"].is_object())
}

pub(super) fn codex_plugin_cache_root(codex_home: &Path) -> PathBuf {
    codex_home.join("plugins").join("cache")
}

/// Codex's `active_plugin_version`: `local` when present, else the highest version folder
/// (semver order when both parse, text order otherwise).
fn active_plugin_version(plugin_base: &Path) -> Option<String> {
    let mut versions = child_directory_names(plugin_base)
        .into_iter()
        .filter(|version| is_version_segment(version))
        .collect::<Vec<_>>();
    if versions.iter().any(|version| version == "local") {
        return Some("local".to_string());
    }
    versions.sort_by(|left, right| compare_versions(left, right));
    versions.pop()
}

fn compare_versions(left: &str, right: &str) -> Ordering {
    match (semver_parts(left), semver_parts(right)) {
        (Some(left), Some(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

/// `MAJOR.MINOR.PATCH[-pre][+build]` as a sortable key: a pre-release sorts below its release,
/// and build metadata is ignored, as semver orders them.
fn semver_parts(version: &str) -> Option<(u64, u64, u64, bool, String)> {
    let version = version.split('+').next()?;
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let mut numbers = core.split('.').map(|part| part.parse::<u64>().ok());
    let (major, minor, patch) = (numbers.next()??, numbers.next()??, numbers.next()??);
    if numbers.next().is_some() {
        return None;
    }
    Some((
        major,
        minor,
        patch,
        pre.is_none(),
        pre.unwrap_or_default().to_string(),
    ))
}

fn is_version_segment(version: &str) -> bool {
    is_plain_segment(version)
        && version
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '+'))
}

fn is_plain_segment(segment: &str) -> bool {
    !segment.is_empty() && !matches!(segment, "." | "..") && !segment.contains(['/', '\\'])
}

fn child_directory_names(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

enum SkillRuleSelector {
    Path(PathBuf),
    Name(String),
}

/// Drops the skills the user's `config.toml` turns off with `[[skills.config]]` entries
/// (`enabled = false` with a `path` to the SKILL.md or a `name`), applied in order so a later
/// entry wins, as Codex's `SkillConfigRules::resolve_disabled_paths` does.
///
/// CDXC:AgentSkills 2026-12-19 WHY:
/// GitHub #1871: a skill disabled in Codex still listed. Codex reads these rules only from the user's config (and launch flags), never a project's. A name matches the skill's front matter `name`, or its folder name when it has none, and a plugin skill also as `<plugin>:<name>`, the namespaced name Codex gives it.
pub(super) fn drop_codex_disabled_skills(
    config: Option<&DocumentMut>,
    cache_root: &Path,
    skills: &mut Vec<SessionChatSkill>,
) {
    let rules = config.map(codex_skill_rules).unwrap_or_default();
    if rules.is_empty() {
        return;
    }
    let has_name_rule = rules
        .iter()
        .any(|(selector, _)| matches!(selector, SkillRuleSelector::Name(_)));
    skills.retain(|skill| {
        let file = fs::canonicalize(&skill.skill_file_path)
            .unwrap_or_else(|_| skill.skill_file_path.clone());
        let names = if has_name_rule {
            codex_skill_names(skill, cache_root)
        } else {
            Vec::new()
        };
        let mut enabled = true;
        for (selector, rule_enabled) in &rules {
            let matches = match selector {
                SkillRuleSelector::Path(path) => *path == file,
                SkillRuleSelector::Name(name) => names.iter().any(|candidate| candidate == name),
            };
            if matches {
                enabled = *rule_enabled;
            }
        }
        enabled
    });
}

fn codex_skill_rules(config: &DocumentMut) -> Vec<(SkillRuleSelector, bool)> {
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
    let mut rules = Vec::new();
    for table in tables {
        let Some(enabled) = table.get("enabled").and_then(Item::as_bool) else {
            continue;
        };
        let path = table.get("path").and_then(Item::as_str);
        let name = table
            .get("name")
            .and_then(Item::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let selector = match (path, name) {
            (Some(path), None) if Path::new(path).is_absolute() => SkillRuleSelector::Path(
                fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)),
            ),
            (None, Some(name)) => SkillRuleSelector::Name(name.to_string()),
            _ => continue,
        };
        rules.push((selector, enabled));
    }
    rules
}

fn codex_skill_names(skill: &SessionChatSkill, cache_root: &Path) -> Vec<String> {
    let base = front_matter_value(&skill.skill_file_path, "name")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| skill.name.clone());
    let mut names = vec![base.clone()];
    if base != skill.name {
        names.push(skill.name.clone());
    }
    if let Ok(relative) = skill.directory_path.strip_prefix(cache_root) {
        if let Some(plugin) = relative.components().nth(1) {
            let plugin = plugin.as_os_str().to_string_lossy();
            names.push(format!("{plugin}:{base}"));
        }
    }
    names
}
