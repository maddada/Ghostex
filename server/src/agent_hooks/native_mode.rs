//! Agents whose Session mode is Native need no hook: their hook status reads `notRequired`.
//!
//! CDXC:AgentHooks 2026-12-29 DECISION:
//! Keeps the 2026-11-30 Native-mode decision ("If native mode is picked for an agent here, please don't show anything about the hooks, since they don't matter in this case"): an agent whose Session mode resolves to Native (`agentSessionMode.<family>` = `non-cli`, or the legacy `agentAcpMode`, the way launch_plan.rs decides a new session's mode) still reads `notRequired` with `nativeMode: true` in every client read of the hook status so Settings > Agents drops its warning, Install hook and hook rows, the launch check starts it without the Hooks Required dialog, and onboarding reads it as built in. Its CLI still counts (`cliMissing` stays, Native runs the same CLI), `hookInstalled` stays true to the files (the hookless watchers read it), and a terminal mode brings the hook rows back. Per issue #3202 (Q3562), when Ghostex hooks are still on disk for that agent, `detail` now notes that they are still installed and how `ghostex agent-hooks uninstall <agent>` removes them instead of hiding them behind plain "Not needed".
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
        let Some(agent_id) = row
            .get("agentId")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        let Some(family) = native_family(&settings, &agent_id) else {
            continue;
        };
        row["nativeMode"] = json!(true);
        // Native runs the same CLI, so a missing one still shows.
        if row.get("status").and_then(Value::as_str) == Some("cliMissing") {
            continue;
        }
        let still_installed = row.get("hookInstalled").and_then(Value::as_bool) == Some(true)
            || matches!(
                row.get("status").and_then(Value::as_str),
                Some("installed" | "updateRequired")
            );
        let foreign_owner = row
            .get("detail")
            .and_then(Value::as_str)
            .is_some_and(|detail| detail.starts_with(super::api::FOREIGN_OWNER_DETAIL_PREFIX));
        let name = crate::acp::spec::spec_for_family(family)
            .map(|spec| spec.display_name)
            .unwrap_or(family);
        row["status"] = json!("notRequired");
        row["detail"] = if still_installed && foreign_owner {
            json!(format!(
                "Not needed: {name} runs in Native mode, but hooks installed by another Ghostex are still on disk."
            ))
        } else if still_installed {
            let (installed_phrase, pronoun) = if agent_id == "opencode" {
                ("its plugin is", "it")
            } else {
                ("its hooks are", "them")
            };
            json!(format!(
                "Not needed: {name} runs in Native mode, but {installed_phrase} still installed; `ghostex agent-hooks uninstall {agent_id}` removes {pronoun}."
            ))
        } else {
            json!(format!("Not needed: {name} runs in Native mode."))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native_paths(temp: &std::path::Path) -> GxserverPaths {
        let paths = crate::paths::get_gxserver_paths(Some(temp.to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).expect("config dir");
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"agentSessionMode":{"claude":"non-cli","opencode":"non-cli"}}"#,
        )
        .expect("settings");
        paths
    }

    #[test]
    fn native_mode_keeps_not_required_and_notes_when_hooks_are_still_installed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = native_paths(temp.path());
        let mut rows = vec![
            json!({
                "agentId": "claude",
                "status": "installed",
                "hookInstalled": true,
                "detail": "Installed in ~/.claude/settings.json",
            }),
            json!({
                "agentId": "opencode",
                "status": "updateRequired",
                "hookInstalled": false,
                "detail": "Run Update Hooks",
            }),
            json!({
                "agentId": "claude",
                "status": "notRequired",
                "hookInstalled": false,
                "detail": "Not needed: Ghostex follows Claude without hooks.",
            }),
            json!({
                "agentId": "claude",
                "status": "cliMissing",
                "hookInstalled": false,
                "detail": "claude was not found on PATH.",
            }),
        ];

        apply_native_session_mode(&paths, &mut rows);

        assert_eq!(rows[0]["status"], "notRequired");
        assert_eq!(rows[0]["nativeMode"], true);
        assert_eq!(rows[0]["hookInstalled"], true);
        let d0 = rows[0]["detail"].as_str().unwrap();
        assert!(d0.contains("still installed"), "{d0}");
        assert!(d0.contains("ghostex agent-hooks uninstall claude"), "{d0}");

        assert_eq!(rows[1]["status"], "notRequired");
        let d1 = rows[1]["detail"].as_str().unwrap();
        assert!(d1.contains("plugin is still installed"), "{d1}");
        assert!(
            d1.contains("ghostex agent-hooks uninstall opencode"),
            "{d1}"
        );

        assert_eq!(rows[2]["status"], "notRequired");
        assert_eq!(
            rows[2]["detail"],
            "Not needed: Claude Code runs in Native mode."
        );

        assert_eq!(rows[3]["status"], "cliMissing");
    }
}
