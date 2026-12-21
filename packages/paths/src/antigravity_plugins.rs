//! The skill folders of Antigravity's (`agy`) enabled plugins, shared by gxserver's per-session
//! skill list and the desktop Agents Hub's Skills tab.
//!
//! CDXC:AgentSkills 2026-12-11 WHY:
//! GitHub #1491: the skill menus and the Agents Hub read only agy's standalone skill folders, so the 30 skills of a reporter's four enabled plugins never listed. Checked against agy 1.5.28's own plugin docs and `agy plugin list --json` on fixture folders: a plugin is a folder under `plugins/` holding `plugin.json`, `.antigravity-plugin/plugin.json` or `.gemini-plugin/plugin.json`; it is on unless `~/.gemini/config/config.json` `plugins.<folder name>.enabled` says false, and with no entry there unless its manifest says `"disabled": true` (the config entry always wins; agy 1.5.28's `plugin list` ignores the manifest flag, its docs do not); its skills are each folder of `skills/` holding `SKILL.md` plus what the manifest's `skills` key names inside the plugin. Skills a project's `.agents/plugins.json` declares from elsewhere are not read.
//! SEE-ALSO: server/src/session_chat_skills/antigravity_plugins.rs, apps/desktop/src/app/helpers/agents_hub/catalog_builder.rs.

use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use serde_json::Value;

/// Where a plugin manifest may sit inside a plugin folder.
const MANIFESTS: &[&[&str]] = &[
    &["plugin.json"],
    &[".antigravity-plugin", "plugin.json"],
    &[".gemini-plugin", "plugin.json"],
];

/// A project's customization roots, each holding a `plugins/` folder.
pub const ANTIGRAVITY_WORKSPACE_ROOTS: &[&str] = &[".agents", ".agent", "_agents", "_agent"];

/// One skill folder of an enabled plugin.
#[derive(Debug, Clone)]
pub struct AntigravityPluginSkill {
    /// The plugin's folder.
    pub plugin_dir: PathBuf,
    /// The folder `skill_dir` was found in (`skills/` or a folder the manifest names).
    pub root: PathBuf,
    /// The skill's folder, holding `SKILL.md`.
    pub skill_dir: PathBuf,
    /// Whether the plugin is the project's rather than the user's.
    pub project: bool,
}

/// The skills of every enabled plugin: the project's first (each customization root of every
/// folder in `project_folders`, nearest first), then the user's (`~/.gemini/config/plugins`).
pub fn enabled_antigravity_plugin_skills(
    home: &Path,
    project_folders: &[PathBuf],
) -> Vec<AntigravityPluginSkill> {
    let config_root = home.join(".gemini").join("config");
    let config = read_json(&config_root.join("config.json")).unwrap_or(Value::Null);
    let mut plugin_folders = Vec::new();
    for folder in project_folders {
        for root in ANTIGRAVITY_WORKSPACE_ROOTS {
            plugin_folders.push((folder.join(root).join("plugins"), true));
        }
    }
    plugin_folders.push((config_root.join("plugins"), false));

    let mut skills = Vec::new();
    for (plugins_folder, project) in plugin_folders {
        for plugin_dir in sorted_entries(&plugins_folder) {
            let Some(manifest) = plugin_manifest(&plugin_dir) else {
                continue;
            };
            let Some(folder_name) = plugin_dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let enabled = config["plugins"][folder_name]["enabled"]
                .as_bool()
                .unwrap_or(manifest["disabled"].as_bool() != Some(true));
            if !enabled {
                continue;
            }
            for (root, skill_dir) in plugin_skill_dirs(&plugin_dir, &manifest) {
                skills.push(AntigravityPluginSkill {
                    plugin_dir: plugin_dir.clone(),
                    root,
                    skill_dir,
                    project,
                });
            }
        }
    }
    skills
}

/// The plugin's manifest (`Null` when it does not parse), or `None` when the folder is no plugin.
fn plugin_manifest(plugin_dir: &Path) -> Option<Value> {
    if !plugin_dir.is_dir() {
        return None;
    }
    let manifest = MANIFESTS.iter().find_map(|parts| {
        let path = parts
            .iter()
            .fold(plugin_dir.to_path_buf(), |path, part| path.join(part));
        path.is_file().then_some(path)
    })?;
    Some(read_json(&manifest).unwrap_or(Value::Null))
}

/// `(folder read, skill folder)` for `skills/` and each path the manifest's `skills` key names (a
/// string or an array, inside the plugin): a path holding `SKILL.md` is one skill, any other a
/// folder of skill folders.
fn plugin_skill_dirs(plugin_dir: &Path, manifest: &Value) -> Vec<(PathBuf, PathBuf)> {
    let mut folders = vec![plugin_dir.join("skills")];
    let declared: Vec<&str> = match &manifest["skills"] {
        Value::String(path) => vec![path.as_str()],
        Value::Array(paths) => paths.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if let Ok(real_plugin) = fs::canonicalize(plugin_dir) {
        for path in declared {
            let relative = Path::new(path)
                .components()
                .filter(|part| !matches!(part, Component::CurDir))
                .collect::<PathBuf>();
            let folder = plugin_dir.join(relative);
            if fs::canonicalize(&folder).is_ok_and(|real| real.starts_with(&real_plugin)) {
                folders.push(folder);
            }
        }
    }

    let mut seen = Vec::<PathBuf>::new();
    let mut skills = Vec::new();
    for folder in folders {
        let candidates = if folder.join("SKILL.md").is_file() {
            vec![folder.clone()]
        } else {
            sorted_entries(&folder)
        };
        for skill_dir in candidates {
            if !skill_dir.join("SKILL.md").is_file() {
                continue;
            }
            let real = fs::canonicalize(&skill_dir).unwrap_or_else(|_| skill_dir.clone());
            if seen.contains(&real) {
                continue;
            }
            seen.push(real);
            skills.push((folder.clone(), skill_dir));
        }
    }
    skills
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn sorted_entries(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut entries = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    entries.sort();
    entries
}
