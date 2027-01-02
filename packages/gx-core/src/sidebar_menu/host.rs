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
    /// The HUD's `grokAccounts`: Grok Build has several accounts there. One sign-in, or an older
    /// gxserver, offers nothing to choose.
    pub grok_accounts: bool,
}

impl LauncherAgent {
    /// The provider whose accounts the launcher offers for this agent, if any.
    pub fn account_provider(&self) -> Option<&'static str> {
        if self.uses_own_login {
            return None;
        }
        super::account_provider(&self.agent_id, self.icon.as_deref())
            .filter(|provider| *provider != "grok" || self.grok_accounts)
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
    /// The app has Ghostex Flow on this system, so Classic's menu can lead there.
    pub flow_offered: bool,
    /// Nobody made a Space yet, so the menu offers one: without a Space nothing else in the sidebar
    /// speaks of them (sidebar_view/space_start.rs). False for a page in a browser.
    pub new_space_offered: bool,
    /// True when the Browser view tab is hidden in Settings, so menus omit Browser rows.
    pub browser_view_tab_hidden: bool,
}

impl MenuHost {
    /// Whether the computer of `group_id`'s project keeps several Grok Build accounts.
    pub fn grok_accounts(&self, group_id: &str) -> bool {
        let remote = ProjectKey::parse_sidebar_group_id(group_id)
            .is_some_and(|project| project.machine.remote_id().is_some());
        let agents = match self.remote_launcher_for_group(group_id) {
            Some(launcher) => &launcher.agents,
            None if remote => return false,
            None => &self.agents,
        };
        agents.iter().any(|agent| agent.grok_accounts)
    }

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

    /// The remote launcher that [`Self::for_group`] substitutes for `group_id`, or `None` when
    /// `group_id` is local (or its remote computer has not published a launcher HUD yet).
    pub fn remote_launcher_for_group(&self, group_id: &str) -> Option<&MachineLauncher> {
        let project = ProjectKey::parse_sidebar_group_id(group_id)?;
        let machine_id = project.machine.remote_id()?;
        self.remote_launchers.get(machine_id)
    }

    /// Whether every field that affects shared project menus and header actions matches `other`.
    /// Excludes `remote_launchers` (checked per-group via [`Self::remote_launcher_for_group`]) and
    /// fields read only by the sidebar's More / section menus (`keep_awake_*`,
    /// `machine_connected`, `app_lifecycle`, `menu_panels`, `gx_air_offered`, `flow_offered`,
    /// `new_space_offered`).
    ///
    /// Exhaustive destructuring ensures any new field added to [`MenuHost`] must be classified.
    pub fn eq_group_shared(&self, other: &Self) -> bool {
        let Self {
            agents,
            default_agent_id,
            remote_launchers: _,
            agent_choices,
            global_commands,
            project_commands,
            keep_awake_supported: _,
            keep_awake_minutes: _,
            machine_connected: _,
            open_targets,
            app_lifecycle: _,
            menu_panels: _,
            agentbox_locations,
            gx_air_offered: _,
            flow_offered: _,
            new_space_offered: _,
            browser_view_tab_hidden,
        } = self;
        *agents == other.agents
            && *default_agent_id == other.default_agent_id
            && *agent_choices == other.agent_choices
            && *global_commands == other.global_commands
            && *project_commands == other.project_commands
            && *open_targets == other.open_targets
            && *agentbox_locations == other.agentbox_locations
            && *browser_view_tab_hidden == other.browser_view_tab_hidden
    }

    /// Whether every field read by the sidebar's More menu matches `other`.
    ///
    /// Exhaustive destructuring ensures any new field added to [`MenuHost`] must be classified.
    pub fn eq_more_menu(&self, other: &Self) -> bool {
        let Self {
            agents: _,
            default_agent_id: _,
            remote_launchers: _,
            agent_choices: _,
            global_commands: _,
            project_commands: _,
            keep_awake_supported,
            keep_awake_minutes,
            machine_connected,
            open_targets: _,
            app_lifecycle,
            menu_panels,
            agentbox_locations: _,
            gx_air_offered,
            flow_offered,
            new_space_offered,
            browser_view_tab_hidden: _,
        } = self;
        *keep_awake_supported == other.keep_awake_supported
            && *keep_awake_minutes == other.keep_awake_minutes
            && *machine_connected == other.machine_connected
            && *app_lifecycle == other.app_lifecycle
            && *menu_panels == other.menu_panels
            && *gx_air_offered == other.gx_air_offered
            && *flow_offered == other.flow_offered
            && *new_space_offered == other.new_space_offered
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
