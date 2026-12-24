//! Which of Claude Code's Settings rows matter on this computer, answered with
//! `/api/readClaudeCompaction` (claude_idle_compaction.rs `read_endpoint_value`).
//!
//! CDXC:Settings 2026-12-24 DECISION:
//! User, of Use a 1-hour prompt cache: "please hide this setting in case the user doesn't user those api keys (not added to the app)"; of Read live status from Claude Code: "If I don't have terminal-based enabled for Claude in any of my sessions, then we just don't show this ... Most people don't use terminal-based, so we need to hide stuff that is terminal-based more unless the user needs them". So the first shows only where Claude is not on a subscription ([`pays_by_token`]), the second only while Claude's Session mode is Terminal-based or there is a Terminal-based Claude chat. A row the user already changed always shows. Use agent hooks follows the second for the three agents it covers (Q2493 "hide"): "It shows only if you use one of those three Terminal-based, or already turned it on."
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/store.rs (`hidden_claude_rows`), apps/mobile/app/src/screens/settings/ClaudeCompactionRows.tsx.

use serde_json::Value;

use crate::agent_hooks::config::HookPaths;
use crate::paths::GxserverPaths;

/// What sends Claude somewhere that bills by the token, in gxserver's environment or the `env` of
/// a Claude settings file.
const PAID_VARIABLES: [&str; 5] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

fn set(value: &str) -> bool {
    !matches!(value.trim(), "" | "0" | "false")
}

/// Whether Claude runs on an API key, Bedrock, Vertex or Foundry here: a variable gxserver has, a
/// Claude settings file with one or with an `apiKeyHelper`, or Claude's own record of its login.
/// A variable only a shell's startup file sets shows through that record.
pub(crate) fn pays_by_token(paths: &GxserverPaths) -> bool {
    if PAID_VARIABLES
        .iter()
        .any(|name| std::env::var(name).is_ok_and(|value| set(&value)))
    {
        return true;
    }
    let hook_paths = HookPaths::from_paths(paths);
    let in_settings = crate::agent_hooks::resolution::provider_hook_paths("claude", &hook_paths)
        .iter()
        // An account hub's profile reads its key through `apiKeyHelper` (accounts/hub/launch.rs).
        .filter(|path| {
            !path
                .parent()
                .and_then(|folder| folder.file_name())
                .is_some_and(|name| name.to_string_lossy().starts_with("ghostex-"))
        })
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .any(|settings| {
            settings["apiKeyHelper"].as_str().is_some_and(set)
                || PAID_VARIABLES
                    .iter()
                    .any(|name| match &settings["env"][*name] {
                        Value::String(value) => set(value),
                        Value::Bool(on) => *on,
                        Value::Number(number) => number.as_f64() != Some(0.0),
                        _ => false,
                    })
        });
    in_settings
        || (crate::agent_data_access::sign_ins_allowed_at(paths)
            && crate::accounts::claude_json_cache::read_claude_json_summary(
                &hook_paths.home_dir.join(".claude.json"),
            )
            .is_some_and(|summary| summary.without_subscription))
}

/// Whether the user has a Terminal-based chat of one of `families`, running or asleep. A database that can't be read answers yes, so
/// the row is not hidden by mistake.
pub(crate) fn terminal_chat_open(
    paths: &GxserverPaths,
    server_id: &str,
    families: &[&str],
) -> bool {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return true;
    };
    let repository = crate::domain::DomainRepository::new(&db, server_id);
    let Ok(sessions) = repository.list_session_agent_facts() else {
        return true;
    };
    sessions.iter().any(|session| {
        session.lifecycle_state != "stopped"
            && !session.is_non_cli
            && session
                .agent_id
                .as_deref()
                .and_then(crate::acp::canonical_native_family)
                .is_some_and(|family| families.contains(&family))
    })
}
