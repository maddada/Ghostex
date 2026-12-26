//! The facts only the host knows that the menus read.
//!
//! Each one is named here so there is one list of what the menus still borrow from outside the
//! store. The agents and the Saved Actions come from the daemon's sidebar HUD, which moves into
//! the store with the session lifecycle (M5); the primary agent and the keep-awake runtime are
//! client storage; the bridge flag is the host's own capability.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::keys::ProjectKey;

/// One agent the launcher offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LauncherAgent {
    pub agent_id: String,
    pub name: String,
    pub icon: Option<String>,
    /// The HUD's `usesOwnLogin`: the agent's command picks its own login, so the launcher offers
    /// no account and starts it without one.
    pub uses_own_login: bool,
    /// The HUD's `cliMissing`: gxserver found no CLI for this built-in agent on its computer.
    /// False when it is installed or the check can't tell (a custom command, an older gxserver).
    pub cli_missing: bool,
}

impl LauncherAgent {
    /// The provider whose accounts the launcher offers for this agent, if any.
    pub fn account_provider(&self) -> Option<&'static str> {
        if self.uses_own_login {
            return None;
        }
        super::account_provider(&self.agent_id, self.icon.as_deref())
    }
}

/// Another computer's launcher, from that computer's own sidebar HUD: its agents (the ones turned on
/// there, each marked `cli_missing` by that computer's own check) and its `defaultAgentId`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineLauncher {
    pub agents: Vec<LauncherAgent>,
    pub default_agent_id: Option<String>,
}

/// One Saved Action that can sit on a project header.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderCommand {
    pub command_id: String,
    pub name: String,
    pub icon: Option<String>,
    pub show_on_project_row: bool,
}

/// One Open In target (an editor, the file manager), as the header Open In button lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuOpenTarget {
    pub target_id: String,
    pub label: String,
    pub icon: String,
}

/// Everything the menus read that is neither the store nor the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuHost {
    /// The agents the launcher offers, in HUD order.
    pub agents: Vec<LauncherAgent>,
    /// The HUD's `defaultAgentId`: the user's default agent when it is installed, else the first
    /// installed one. `None` from an older gxserver or when no agent is installed.
    pub default_agent_id: Option<String>,
    /// Each other computer's launcher, by machine id, once its HUD has been read. A project on
    /// that computer offers these instead of [`Self::agents`] ([`Self::for_group`]).
    pub remote_launchers: BTreeMap<String, MachineLauncher>,
    /// The agents the user picked: last anywhere, per project and per Space, and the setting that
    /// says which one a project starts (`agent_choice.rs`).
    pub agent_choices: super::AgentChoices,
    /// Saved Actions that apply to every project.
    pub global_commands: Vec<HeaderCommand>,
    /// Saved Actions by project id.
    pub project_commands: BTreeMap<String, Vec<HeaderCommand>>,
    /// The host can keep this computer awake (desktop app on macOS). False on other platforms
    /// and in a browser.
    pub keep_awake_supported: bool,
    /// The armed keep-awake duration, when one is running.
    pub keep_awake_minutes: Option<i64>,
    /// The selected machine tab is reachable: always true for the local daemon.
    pub machine_connected: bool,
    /// The visible Open In targets, in the header Open In button's order. Empty where the host
    /// cannot launch an app.
    pub open_targets: Vec<MenuOpenTarget>,
    /// The host is the desktop app, which can check for updates, restart and quit. False for a
    /// page in a browser.
    pub app_lifecycle: bool,
    /// The host has the app's own panels (Ask Ghostex, Resources, Dev servers, Extensions)
    /// to open from the More menu: the desktop app. False for a page in a browser.
    pub menu_panels: bool,
    /// The agentbox locations `/api/agentbox status` last reported ready on this computer; empty
    /// where the host has not read one (the launcher then offers no Run in a Box page).
    pub agentbox_locations: Vec<crate::agentbox::AgentboxLocation>,
    /// The window can switch to Gx Air: the desktop app with that beta turned on.
    pub gx_air_offered: bool,
    /// True when the Browser view tab is hidden in Settings, so menus omit Browser rows.
    pub browser_view_tab_hidden: bool,
}

impl MenuHost {
    /// The host a menu of `group_id`'s project reads: this one for a project of this computer, and
    /// for a project on another computer this one with that computer's own agents and default.
    /// A computer whose HUD has not been read yet offers no agents rather than this computer's.
    ///
    /// CDXC:AgentLauncher 2026-12-18 WHY: GitHub #1839: a project on a linked computer listed the
    /// agents of the computer the app runs on, so after Pi was installed here, Pi showed for the
    /// other computer's project and its launch there failed with "Pi isn't installed". Each
    /// computer starts its own agents, so its projects list its own launcher rows.
    /// SEE-ALSO: `apps/desktop/src/app/gx_store/sidebar_menus.rs` (fills `remote_launchers`),
    /// `apps/desktop/src/app/gx_store/create/agent.rs` (the remote launch and its Install notice).
    pub fn for_group(&self, group_id: &str) -> Cow<'_, MenuHost> {
        let Some(machine_id) = ProjectKey::parse_sidebar_group_id(group_id)
            .and_then(|project| project.machine.remote_id().map(str::to_string))
        else {
            return Cow::Borrowed(self);
        };
        let launcher = self.remote_launchers.get(&machine_id);
        Cow::Owned(MenuHost {
            agents: launcher
                .map(|launcher| launcher.agents.clone())
                .unwrap_or_default(),
            default_agent_id: launcher.and_then(|launcher| launcher.default_agent_id.clone()),
            ..self.clone()
        })
    }

    /// The agent a launch at `place` starts: its remembered agent while that agent is still offered,
    /// else the one picked last anywhere, else [`Self::fallback_agent`].
    pub fn primary_agent_at(&self, place: &super::AgentChoicePlace) -> Option<&LauncherAgent> {
        self.agent_choices
            .candidates(place)
            .into_iter()
            .find_map(|agent_id| self.agents.iter().find(|agent| agent.agent_id == agent_id))
            .or_else(|| self.fallback_agent(place))
    }

    /// The agent a launch starts when none was picked: the HUD's `defaultAgentId` while it is
    /// offered, else the first offered agent whose CLI is not missing, else the first offered.
    /// Each only where it may start by itself (`agent_choice::starts_by_itself`).
    ///
    /// CDXC:AgentLauncher 2026-12-06 WHY: the first agent in the list was Codex, so a new user's
    /// first chat asked for a Codex they never installed and was refused (57 new installs in 14
    /// days). A missing CLI is skipped; the plain first row is only for when every row is missing,
    /// where the refusal notice still tells the user to install one.
    /// SEE-ALSO: `server/src/sidebar_hud/launch_defaults.rs` (the HUD fields),
    /// `apps/desktop/src/app/new_agent_session.rs` (`last_used_agent_for_group`).
    pub fn fallback_agent(&self, place: &super::AgentChoicePlace) -> Option<&LauncherAgent> {
        let offered = || {
            self.agents
                .iter()
                .filter(|agent| super::starts_by_itself(&agent.agent_id, place))
        };
        self.default_agent_id
            .as_deref()
            .and_then(|default| offered().find(|agent| agent.agent_id == default))
            .or_else(|| offered().find(|agent| !agent.cli_missing))
            .or_else(|| offered().next())
            .or_else(|| self.agents.first())
    }
}
