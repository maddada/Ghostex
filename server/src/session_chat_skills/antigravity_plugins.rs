//! The skills Antigravity (`agy`) loads from its plugins.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    front_matter_value, plugin_skill_folders, project_skill_folders, sorted_entries,
    PluginSkillFolder, ProjectSkillWalk, SessionChatSkill,
};

/// The folders a plugin folder may keep its manifest in, as agy looks for them: a directory is a
/// plugin when one of these files exists.
const ANTIGRAVITY_PLUGIN_MANIFESTS: &[&[&str]] = &[
    &["plugin.json"],
    &[".antigravity-plugin", "plugin.json"],
    &[".gemini-plugin", "plugin.json"],
];

/// A project's customization roots, each holding a `plugins/` folder.
const ANTIGRAVITY_WORKSPACE_ROOTS: &[&str] = &[".agents", ".agent", "_agents", "_agent"];

/// Adds the skills of every enabled Antigravity plugin, the project's (each customization root from
/// the session's folder up to the repository root) before the user's (`~/.gemini/config/plugins`),
/// and returns the plugin folders read.
///
/// CDXC:AgentSkills 2026-12-11 WHY:
/// GitHub #1491: the picker and Skills view read only agy's standalone skill folders, so the 30 skills of a reporter's four enabled plugins never listed. Checked against agy 1.5.28's own plugin docs and `agy plugin list --json` on fixture folders: a plugin is a folder under `plugins/` holding `plugin.json`, `.antigravity-plugin/plugin.json` or `.gemini-plugin/plugin.json`; it is on unless `~/.gemini/config/config.json` `plugins.<folder name>.enabled` says false, and with no entry there unless its manifest says `"disabled": true` (the config entry always wins); its skills are each folder of `skills/` holding `SKILL.md` plus what the manifest's `skills` key names, named by their front matter `name`, under that bare name. Skills a project's `.agents/plugins.json` declares from elsewhere are not read.
pub(super) fn discover_antigravity_plugin_skills(
    home_dir: &Path,
    project_path: Option<&Path>,
    seen_skill_paths: &mut HashSet<PathBuf>,
    skills: &mut Vec<SessionChatSkill>,
) -> Vec<PathBuf> {
    let config_root = home_dir.join(".gemini").join("config");
    let config = fs::read(config_root.join("config.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);

    let mut plugin_folders = Vec::<(PathBuf, &'static str)>::new();
    if let Some(project_path) = project_path.filter(|path| path.is_absolute()) {
        for folder in
            project_skill_folders(project_path, ProjectSkillWalk::RepositoryRoot, home_dir)
        {
            for root in ANTIGRAVITY_WORKSPACE_ROOTS {
                plugin_folders.push((folder.join(root).join("plugins"), "repository"));
            }
        }
    }
    plugin_folders.push((config_root.join("plugins"), "pluginCache"));

    let mut installs = Vec::new();
    for (plugins_folder, source_kind) in plugin_folders {
        for install in sorted_entries(&plugins_folder) {
            let Some(manifest) = antigravity_plugin_manifest(&install) else {
                continue;
            };
            let Some(folder_name) = install.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let enabled = config["plugins"][folder_name]["enabled"]
                .as_bool()
                .unwrap_or(manifest["disabled"].as_bool() != Some(true));
            if !enabled {
                continue;
            }
            add_plugin_skills(&install, &manifest, source_kind, seen_skill_paths, skills);
            installs.push(install);
        }
    }
    installs
}

/// The plugin's manifest (`Null` when it does not parse), or `None` when the folder is no plugin.
fn antigravity_plugin_manifest(install: &Path) -> Option<Value> {
    if !install.is_dir() {
        return None;
    }
    let manifest = ANTIGRAVITY_PLUGIN_MANIFESTS.iter().find_map(|parts| {
        let path = parts
            .iter()
            .fold(install.to_path_buf(), |path, part| path.join(part));
        path.is_file().then_some(path)
    })?;
    Some(
        fs::read(manifest)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null),
    )
}

fn add_plugin_skills(
    install: &Path,
    manifest: &Value,
    source_kind: &'static str,
    seen_skill_paths: &mut HashSet<PathBuf>,
    skills: &mut Vec<SessionChatSkill>,
) {
    for (root, folder) in plugin_skill_folders(install, Some(manifest)) {
        let directories = match folder {
            PluginSkillFolder::Skill => vec![root.clone()],
            PluginSkillFolder::SkillsOf => sorted_entries(&root),
        };
        for directory_path in directories {
            let skill_file_path = directory_path.join("SKILL.md");
            if !skill_file_path.is_file() {
                continue;
            }
            let identity =
                fs::canonicalize(&skill_file_path).unwrap_or_else(|_| skill_file_path.clone());
            if !seen_skill_paths.insert(identity) {
                continue;
            }
            let Some(name) = front_matter_value(&skill_file_path, "name")
                .filter(|name| !name.is_empty())
                .or_else(|| {
                    directory_path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_string)
                })
            else {
                continue;
            };
            skills.push(SessionChatSkill {
                directory_path,
                skill_file_path,
                name,
                source_kind,
                root_path: root.clone(),
                variant_label: None,
            });
        }
    }
}
