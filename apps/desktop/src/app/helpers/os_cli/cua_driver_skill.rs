//! The cua-driver skill: Trycua's own agent skill pack, installed and removed by the
//! `cua-driver skills` verbs of the driver Settings already manages.

use std::{path::PathBuf, time::Duration};

use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::os_cli::cli_settings_actions::*;
use crate::app::helpers::os_cli::cua_driver_status::*;
use crate::app::helpers::os_cli::folder_stats_and_zmx::*;
use crate::app::helpers::os_cli::setup_failure::*;
use crate::prelude::*;

/// `cua-driver skills install` and `update` download the pack from GitHub Releases.
const CUA_DRIVER_SKILLS_TIMEOUT: Duration = Duration::from_secs(180);

/// The local copy `cua-driver skills install` keeps before linking it into each agent.
fn gpui_cua_driver_skill_pack_path() -> PathBuf {
    gpui_home_dir()
        .join(".cua-driver")
        .join("skills")
        .join("cua-driver")
}

/// Agent skills folders `cua-driver skills install` links, relative to home. Keep in step with
/// `TRYCUA_SKILL_LINK_DIRS` in server/src/managed_tools/desktop_control.rs.
const GPUI_CUA_DRIVER_SKILL_LINK_DIRS: &[&str] = &[
    ".agents/skills",
    ".claude/skills",
    ".config/opencode/skills",
    ".factory/skills",
    ".gemini/skills",
    ".gemini/antigravity/skills",
    ".gemini/antigravity-cli/skills",
    ".gemini/config/skills",
    ".hermes/skills",
    ".kiro/skills",
    ".openclaw/skills",
    ".prime/agent/skills",
];

/// Whether any agent links the cua-driver skill, the user's sign that they want it. A dangling
/// link counts: a failed `skills update` deletes the pack and leaves the links (CDXC:AgentSkills
/// 2026-11-19 in server/src/managed_tools/desktop_control.rs).
pub(crate) fn gpui_cua_driver_skill_linked() -> bool {
    let home = gpui_home_dir();
    GPUI_CUA_DRIVER_SKILL_LINK_DIRS
        .iter()
        .any(|dir| std::fs::symlink_metadata(home.join(dir).join("cua-driver")).is_ok())
}

/// Whether `cua-driver skills install` has fetched the pack on this computer.
pub(crate) fn gpui_cua_driver_skill_pack_installed() -> bool {
    gpui_is_file(&gpui_cua_driver_skill_pack_path().join("SKILL.md"))
}

fn gpui_run_cua_driver_skills(args: &[&str]) -> Result<(), GpuiSetupFailure> {
    let Some(cua_driver_path) = gpui_cua_driver_executable_path() else {
        return Err(
            "The cua-driver command was not found. Install Fast Computer Use first.".into(),
        );
    };
    gpui_run_setup_command(
        "Cua Driver skill install",
        &cua_driver_path,
        args,
        CUA_DRIVER_SKILLS_TIMEOUT,
    )
}

/// CDXC:AgentSkills 2026-10-05 WHY:
/// `cua-driver skills install` never replaces a pack it already fetched, so a pack left from an older driver is refreshed with `skills update`, which re-fetches it for the installed driver version and relinks every agent.
pub(crate) fn gpui_install_cua_driver_skill() -> Result<String, GpuiSetupFailure> {
    let refresh = gpui_cua_driver_skill_pack_installed();
    gpui_run_cua_driver_skills(&["skills", if refresh { "update" } else { "install" }])?;
    if gpui_cua_driver_skill_path().is_none() {
        return Err(GpuiSetupFailure {
            reason: "Cua Driver finished, but none of your agents' skills folders has the skill yet. Install an agent, then try again."
                .to_string(),
            details: Some(gpui_setup_failure_details(
                "Cua Driver skill install",
                Some(&format!(
                    "cua-driver skills {}",
                    if refresh { "update" } else { "install" }
                )),
                "exit code 0, but no agent skills folder links cua-driver",
                &format!(
                    "Looked for a cua-driver link in: {}",
                    GPUI_CUA_DRIVER_SKILL_LINK_DIRS.join(", ")
                ),
            )),
        });
    }
    Ok(if refresh {
        "Cua Driver skill updated to match the installed driver.".to_string()
    } else {
        "Cua Driver skill installed for every detected agent.".to_string()
    })
}

/// CDXC:AgentSkills 2026-10-06 DECISION:
/// User: "make the browser/computer use ones install cua-driver and also tell the agent to read that skill". Installing Ghostex Computer Use or Ghostex Browser Use also installs Trycua's `cua-driver` skill, which both send the agent to first. The Ghostex skill installs even when the driver is missing or its skill fetch fails; the message then says how to add the cua-driver skill.
///
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B", "for browser and computer use let's just refer to the /cua-driver skill, tell the agent to read that"): the Ghostex Computer Use and Browser Use wrapper skills are retired, so their install (Settings, onboarding) installs only the `cua-driver` skill. Without the driver it still succeeds, as the wrapper did, and says how to add it.
pub(crate) fn gpui_install_cua_driver_skill_for_agents_action(
    action: GpuiGhostexCliSettingsAction,
) -> GpuiGhostexCliActionResult {
    if gpui_cua_driver_executable_path().is_none() {
        return GpuiGhostexCliActionResult::success(
            action,
            "Install Fast Computer Use to add the cua-driver skill agents read.".to_string(),
        );
    }
    match gpui_install_cua_driver_skill() {
        Ok(message) => GpuiGhostexCliActionResult::success(action, message),
        Err(message) => GpuiGhostexCliActionResult::failure(action, message),
    }
}
