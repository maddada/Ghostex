//! The flags that keep Ghostex's own one-shot text jobs (names, commit messages, Catch me up,
//! `ctx.ai.quick`) from loading the user's tools, MCP servers and skills.
//!
//! CDXC:AgentProviders 2026-12-22 WHY:
//! GitHub #2066: a job that turns a short prompt into a short text started the user's whole setup (62,323 input tokens and 18 MCP servers for one title on the reporter's computer, 798 and none with these flags). The user's settings are still read on purpose: Claude's `--setting-sources ""` and Codex's `--ignore-user-config` would also drop a custom endpoint or provider defined there, and those users' jobs would stop working.
//! SEE-ALSO: codex_lean.rs (the Codex features the same jobs run without), server/src/server/title_generation/title_command.rs and commit_message_generation.rs (the callers), apps/desktop/src/app/window/settings_modal/tabs/agents/model.rs (the command preview).

use std::path::PathBuf;

use toml_edit::{DocumentMut, Item};

use super::session_command::command_word;

/// The flags for a job that runs Claude through `command`: only those the CLI it runs lists in its
/// `--help`, since an older one refuses to start on a flag it does not know.
pub(crate) fn lean_claude_text_job_flags(command: &str) -> String {
    // Unit tests assert exact commands, which must not depend on the Claude installed here.
    if cfg!(test) {
        return String::new();
    }
    let support = crate::acp::claude_chrome::claude_cli_lean_text_job_support(
        program_word(command).as_deref(),
    );
    let mut flags = String::new();
    if support.strict_mcp_config {
        flags.push_str(" --strict-mcp-config");
    }
    if support.tools {
        // No tools at all. Written with `=` because Windows PowerShell drops an empty `""` argument.
        flags.push_str(" --tools=");
    }
    if support.disable_slash_commands {
        flags.push_str(" --disable-slash-commands");
    }
    flags
}

/// The flags for a job that runs Codex through `command`: the lean features off, and each MCP
/// server its `config.toml` starts turned off by name.
pub(crate) fn lean_codex_text_job_flags(command: &str) -> String {
    if cfg!(test) {
        return String::new();
    }
    let servers = codex_config_file(command)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|text| codex_mcp_off_flags(&text))
        .unwrap_or_default();
    format!("{}{servers}", super::lean_codex_flags())
}

/// The program a command runs, past PowerShell's call operator, `env` and variable assignments.
fn program_word(command: &str) -> Option<String> {
    command_words(command)
        .into_iter()
        .find(|word| word != "&" && word != "env" && !is_assignment(word))
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn command_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut offset = 0;
    while let Some((_, end, word)) = command_word(command, offset) {
        offset = end;
        words.push(word);
    }
    words
}

/// The `config.toml` of the Codex home `command` runs on: the one it sets, else gxserver's, else
/// the default (codex-swap links its accounts' `config.toml` to that one).
fn codex_config_file(command: &str) -> Option<PathBuf> {
    let set = command_words(command)
        .iter()
        .find_map(|word| word.strip_prefix("CODEX_HOME=").map(PathBuf::from));
    let home = match set {
        Some(home) => home,
        // Set in a form not read here (PowerShell's `$env:CODEX_HOME = …`): another home's servers
        // say nothing about this one's.
        None if command.contains("CODEX_HOME") => return None,
        None => std::env::var_os("CODEX_HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                ghostex_paths::agent_homes::codex_default_home(&ghostex_paths::user_home_dir())
            }),
    };
    Some(home.join("config.toml"))
}

/// ` -c mcp_servers.<name>.…` for each server `config` turns on.
///
/// CDXC:AgentProviders 2026-12-22 WHY:
/// `enabled=false` alone stops Codex from starting ("invalid transport") when the home it really runs on has no server of that name (a login shell that exports its own `CODEX_HOME`, a wrapper with its own home). With a command or URL of the same kind beside it, an unknown name is just one more server that is off. `codex mcp list` would name them exactly but takes one to five seconds, since it asks each server about its sign-in. The values are bare words, which Codex reads as text, so no shell has to carry TOML quotes.
fn codex_mcp_off_flags(config: &str) -> String {
    let Ok(document) = config.parse::<DocumentMut>() else {
        return String::new();
    };
    let Some(servers) = document.get("mcp_servers").and_then(Item::as_table_like) else {
        return String::new();
    };
    let mut flags = String::new();
    for (name, server) in servers.iter() {
        let Some(server) = server.as_table_like() else {
            continue;
        };
        let plain_name = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if !plain_name || server.get("enabled").and_then(Item::as_bool) == Some(false) {
            continue;
        }
        let transport = if server.contains_key("command") {
            "command=off"
        } else if server.contains_key("url") {
            "url=http://localhost"
        } else {
            continue;
        };
        flags.push_str(&format!(
            " -c mcp_servers.{name}.{transport} -c mcp_servers.{name}.enabled=false"
        ));
    }
    flags
}
