//! The skills Antigravity (`agy`) loads from its enabled plugins.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use ghostex_paths::antigravity_plugins::enabled_antigravity_plugin_skills;

use super::{front_matter_value, project_skill_folders, ProjectSkillWalk, SessionChatSkill};

/// Adds the skills of every enabled Antigravity plugin, the project's (each customization root from
/// the session's folder up to the repository root) before the user's, under their front matter
/// `name` (agy lists plugin skills by that bare name), and returns the plugin folders read. The
/// enabled rules live in `ghostex_paths::antigravity_plugins`, which the Agents Hub reads too.
pub(super) fn discover_antigravity_plugin_skills(
    home_dir: &Path,
    project_path: Option<&Path>,
    seen_skill_paths: &mut HashSet<PathBuf>,
    skills: &mut Vec<SessionChatSkill>,
) -> Vec<PathBuf> {
    let project_folders = project_path
        .filter(|path| path.is_absolute())
        .map(|path| project_skill_folders(path, ProjectSkillWalk::RepositoryRoot, home_dir))
        .unwrap_or_default();
    let mut plugin_dirs = Vec::new();
    for skill in enabled_antigravity_plugin_skills(home_dir, &project_folders) {
        if !plugin_dirs.contains(&skill.plugin_dir) {
            plugin_dirs.push(skill.plugin_dir.clone());
        }
        let skill_file_path = skill.skill_dir.join("SKILL.md");
        let identity =
            fs::canonicalize(&skill_file_path).unwrap_or_else(|_| skill_file_path.clone());
        if !seen_skill_paths.insert(identity) {
            continue;
        }
        let Some(name) = front_matter_value(&skill_file_path, "name")
            .filter(|name| !name.is_empty())
            .or_else(|| {
                skill
                    .skill_dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
            })
        else {
            continue;
        };
        skills.push(SessionChatSkill {
            directory_path: skill.skill_dir,
            skill_file_path,
            name,
            source_kind: if skill.project {
                "repository"
            } else {
                "pluginCache"
            },
            root_path: skill.root,
            variant_label: None,
        });
    }
    plugin_dirs
}
