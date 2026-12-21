use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::domain::DomainStateError;

use crate::agent_hooks::config::all_hook_events;
use crate::agent_hooks::plugin_sources::toml_basic_quote;
use crate::agent_hooks::probing::{io_error, path_string, read_config_text};

use super::*;

pub(super) fn install_marked_yaml_hooks(
    config_paths: &[PathBuf],
    agent_id: &str,
    command: &str,
) -> Result<Vec<String>, DomainStateError> {
    let mut installed_paths = Vec::new();
    for config_path in config_paths {
        install_marked_yaml_hook(config_path, agent_id, command)?;
        installed_paths.push(path_string(config_path));
    }
    Ok(installed_paths)
}

/// A marked-YAML or TOML config's text, empty when the file doesn't exist. A config Ghostex can't
/// read (a refused read, bytes that aren't UTF-8) is an error, so install and uninstall never take
/// it for an empty file and write over it, as `read_json_config` already does for JSON configs.
pub(super) fn read_marked_config(config_path: &Path) -> Result<String, DomainStateError> {
    read_config_text(config_path)
        .map_err(|error| {
            DomainStateError::corrupt_state(format!(
                "Ghostex could not read {}, so it left it alone: {error}",
                path_string(config_path)
            ))
        })
        .map(Option::unwrap_or_default)
}

fn install_marked_yaml_hook(
    config_path: &Path,
    agent_id: &str,
    command: &str,
) -> Result<(), DomainStateError> {
    let begin_marker = format!("# ghostex hooks {agent_id} begin");
    let end_marker = format!("# ghostex hooks {agent_id} end");
    let current_text = read_marked_config(config_path)?;
    let current_lines = current_text
        .replace("\r\n", "\n")
        .split('\n')
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let mut lines = without_marked_block(&current_lines, &begin_marker, &end_marker);
    if lines.last().map(|line| !line.trim().is_empty()) == Some(true) {
        lines.push(String::new());
    }
    if agent_id == "kimi" {
        lines.push(begin_marker.clone());
        lines.extend(kimi_hook_block_body(command));
        lines.push(end_marker);
    } else if agent_id == "hermes-agent" {
        let shell_command = hermes_hook_shell_command(command);
        merge_hermes_hook_block(&mut lines, &begin_marker, &end_marker, &shell_command);
    } else {
        // Rovo Dev, the remaining marked-YAML agent (CDXC:AgentHooks 2026-12-18 in rovodev.rs).
        merge_rovodev_event_hooks(&mut lines, command).map_err(|key| {
            DomainStateError::corrupt_state(format!(
                "{} has `{key}` written on one line, so Ghostex left it alone. Put the list on its own lines, or start a Rovo Dev session once so Rovo Dev rewrites the file, and try again.",
                path_string(config_path)
            ))
        })?;
    }
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    fs::write(
        config_path,
        format!("{}\n", lines.join("\n").trim_end_matches('\n')),
    )
    .map_err(io_error)?;
    if agent_id == "hermes-agent" {
        update_hermes_shell_hook_allowlist(config_path, Some(&hermes_hook_shell_command(command)))?;
    }
    Ok(())
}

/// The TOML body Ghostex writes between Kimi Code's marked-block markers: one
/// `[[hooks]]` array-of-tables entry per registered event, separated by a blank
/// line. No `matcher` key is written — Kimi treats `matcher` as a regex, and an
/// absent one already matches every tool.
fn kimi_hook_block_body(command: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for event_name in all_hook_events("kimi") {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push("[[hooks]]".to_string());
        lines.push(format!("event = {}", toml_basic_quote(event_name)));
        lines.push(format!("command = {}", toml_basic_quote(command)));
        lines.push("timeout = 10".to_string());
    }
    lines
}
