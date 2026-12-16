//! The standing role line a Native Codex thread opens with.

use super::*;

/// How long a new thread waits for gxserver's answer before it opens without the role line.
const STANDING_ROLE_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// CDXC:StandingRole 2026-12-16 WHY:
/// GitHub #1693: a Native Codex never received its standing role line (`agents create codex
/// --role`, `agents link --role`, `agents role set`): `agents guide leads` says Codex gets it from
/// its SessionStart hook, but a Native Codex runs `codex app-server` under `ghostex acp-host` and
/// no such hook fires there (0 of 3 in the report, across a fresh start and two `clear-command`s).
/// Every start of Codex by the host (the session's first thread, each `/clear`, and each resume
/// after a wake or a restart) therefore asks gxserver for the session's role and adds it to the
/// thread's developer instructions, which Codex keeps through compactions. A role set while a
/// thread runs is handed back after its next compaction with the next message, as for every agent
/// without the hook (agents/standing_role.rs `hook_hands_role_back`).
/// SEE-ALSO: server/src/acp/claude_session_start_hook.rs (Native Claude's SessionStart hook).
pub(super) fn thread_instructions(base: Option<&str>) -> Option<String> {
    let base = base.map(str::trim).filter(|text| !text.is_empty());
    let role_note = read_own_standing_role().and_then(|role| {
        crate::agents::standing_role::session_start_context(None, Some(&role), "startup")
    });
    match (base, role_note) {
        (Some(base), Some(note)) => Some(format!("{base}\n\n{note}")),
        (Some(base), None) => Some(base.to_string()),
        (None, note) => note,
    }
}

/// This host's session's standing role line from gxserver, or `None` when it has none or gxserver
/// does not answer in time.
fn read_own_standing_role() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    let endpoint = GxserverEndpoint::from_env_or_secret_file(None)?;
    let reply = endpoint
        .post_json(
            crate::agents::standing_role::SESSION_STANDING_ROLE_ENDPOINT,
            json!({
                "requestId": format!("acp-codex-role-{}", now_ms()),
                "params": {
                    "op": "show",
                    "projectId": endpoint.project_id,
                    "sessionId": endpoint.session_id,
                },
            }),
            STANDING_ROLE_READ_TIMEOUT,
        )
        .ok()?;
    reply
        .pointer("/result/role")
        .or_else(|| reply.get("role"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|role| !role.is_empty())
        .map(str::to_string)
}
