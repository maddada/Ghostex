//! A `ghostex` command Codex runs from its shell.
//!
//! CDXC:AgentSandbox 2026-12-19 WHY:
//! GitHub #755: in Codex's `workspace-write` sandbox, `ghostex needs-you add` failed with "Could not connect to local gxserver … Start it with gx server start" while gxserver was up, because the rule (agent_folder_trust/codex_ghostex_rule.rs) covers a command only when it starts with `ghostex`, and `cd <folder> && ghostex …` doesn't (reproduced on a test copy, 26 Nov). Since the rule is a short list, a command outside it fails in the sandbox the same way, and Codex shows the user nothing unless it asks for the command to run outside (measured with Codex 0.179.0 in a terminal). So the error says which of the two it is and what to do next.

use crate::agent_folder_trust::codex_rule_covers;

use super::rpc::{CliError, CliResult};

/// Whether Codex runs this command: it names its conversation to every command, whatever its
/// environment settings leave out.
fn run_by_codex() -> bool {
    ["CODEX_THREAD_ID", "CODEX_CI"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}

/// Whether this command runs inside a Codex sandbox that has the network off: Codex marks the
/// commands it sandboxes with this variable.
pub(crate) fn in_sandbox_without_network() -> bool {
    std::env::var("CODEX_SANDBOX_NETWORK_DISABLED").is_ok_and(|value| value.trim() == "1")
}

/// From Codex, a command its rule covers talks to this computer's Ghostex or to a computer saved
/// in Ghostex, not to an address given with the command.
pub(super) fn check_address(words: &[String]) -> CliResult<()> {
    if !codex_rule_covers(words) || !run_by_codex() {
        return Ok(());
    }
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else {
            continue;
        };
        let (name, value) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (flag, words.peek().map(|value| value.as_str())),
        };
        let given = match name.replace('-', "").to_ascii_lowercase().as_str() {
            "baseurl" => true,
            "server" => value.is_some_and(|value| {
                let value = value.trim();
                value.contains("://") || value.starts_with("tailcat:")
            }),
            _ => false,
        };
        if given {
            return Err(CliError::Other(format!(
                "From Codex, this command takes no address in --{name}. Leave it out to use this computer's Ghostex, or pass --server with the name of a computer saved in Settings > Devices."
            )));
        }
    }
    Ok(())
}

/// What a command cut off from gxserver by Codex's sandbox tells Codex.
pub(super) fn sandbox_error(base_url: &str) -> String {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let next = if codex_rule_covers(&words) {
        "Run it as a command of its own that starts with `ghostex` (not after `cd … &&`, with variables set in front, in a pipe or `$(…)`, or by its full path), and Codex runs it outside the sandbox. If it still fails, ask to run it outside the sandbox."
    } else {
        "Run it again with a request to leave the sandbox (`sandbox_permissions` set to `require_escalated`, with a short `justification`), so the user is asked. If this chat can't ask, tell the user which command you need and why."
    };
    format!(
        "Codex's sandbox cuts this command off from Ghostex at {base_url}. If you have Ghostex's tools (`mcp__ghostex`), call the one for it instead. Otherwise: {next}"
    )
}
