//! Agents whose Session mode is Native need no hook: their hook status reads `notRequired`.
//!
//! CDXC:AgentHooks 2026-11-30 DECISION:
//! User, on Settings > Agents: "If native mode is picked for an agent here, please don't show anything about the hooks, since they don't matter in this case." So an agent whose Session mode resolves to Native (`agentSessionMode.<family>` = `non-cli`, or the legacy `agentAcpMode`, the way launch_plan.rs decides a new session's mode) reads `notRequired` with `nativeMode: true` in every client read of the hook status: Settings > Agents drops its warning, Install hook and hook rows, the launch check starts it without the Hooks Required dialog, onboarding reads it as built in, and `ghostex agent-hooks status` says not needed. Its CLI still counts (`cliMissing` stays, Native runs the same CLI), `hookInstalled` stays true to the files (the hookless watchers read it), and a terminal mode brings the hook rows back.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/model.rs (`session_mode_native` and `HookStatus::with_session_modes`, the same rule read from the Settings store so a switch shows at once).

use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;

/// The status-read parameter internal callers set to read the hooks as they are on disk,
/// whatever the Session mode (a terminal session of a Native agent still uses its hook).
pub(crate) const IGNORE_SESSION_MODE_PARAM: &str = "ignoreSessionMode";

/// The Native family `agent_id` runs as when its Session mode is Native here, if it is.
fn native_family(settings: &Map<String, Value>, agent_id: &str) -> Option<&'static str> {
    let family = crate::acp::canonical_native_family(agent_id)?;
    crate::acp::agent_acp_enabled(settings, family).then_some(family)
}

/// Marks the rows of agents whose Session mode is Native as not needing their hook.
pub(super) fn apply_native_session_mode(paths: &GxserverPaths, rows: &mut [Value]) {
    let Some(settings) = crate::shared_settings_file::read_shared_settings(paths)
        .and_then(|value| value.as_object().cloned())
    else {
        return;
    };
    for row in rows.iter_mut() {
        let Some(agent_id) = row.get("agentId").and_then(Value::as_str) else {
            continue;
        };
        let Some(family) = native_family(&settings, agent_id) else {
            continue;
        };
        row["nativeMode"] = json!(true);
        // Native runs the same CLI, so a missing one still shows.
        if row.get("status").and_then(Value::as_str) == Some("cliMissing") {
            continue;
        }
        let name = crate::acp::spec::spec_for_family(family)
            .map(|spec| spec.display_name)
            .unwrap_or(family);
        row["status"] = json!("notRequired");
        row["detail"] = json!(format!("Not needed: {name} runs in Native mode."));
    }
}
