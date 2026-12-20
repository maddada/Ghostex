//! What Settings > Agents > Default agent reads and does beside its setting: which agent new chats
//! start with now, which projects or Spaces keep starting another one, and "Use it everywhere"
//! (CDXC:AgentLauncher 2026-12-20 in packages/gx-core/src/sidebar_menu/agent_choice.rs).

use ghostex_gx_core::{AgentChoicePlace, AgentChoiceScope, MachineId};

use crate::GhostexGpuiApp;

/// What the Default agent row asks for before it reads the facts again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DefaultAgentAction {
    Read,
    /// The setting was just picked in the row: it is the choice again where a chat's pick had
    /// taken over ("one choice for every project").
    Picked,
    /// Every project and Space forgets its own pick.
    UseEverywhere,
}

/// What the Default agent row shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DefaultAgentFacts {
    /// The agent a project without its own pick starts now.
    pub(crate) current: Option<String>,
    /// The names of the projects (or Spaces) that keep starting another agent than the default.
    pub(crate) others: Vec<String>,
    /// `others` are Spaces: Remember the agent you pick is Per Space.
    pub(crate) others_are_spaces: bool,
}

impl GhostexGpuiApp {
    pub(crate) fn gx_store_default_agent(
        &mut self,
        action: DefaultAgentAction,
        cx: &mut gpui::Context<Self>,
    ) -> DefaultAgentFacts {
        let mut choices = super::read_agent_choices();
        match action {
            DefaultAgentAction::Read => {}
            DefaultAgentAction::Picked => {
                let default = choices.default.clone();
                choices.set_default(default.as_deref());
                self.gx_store_save_agent_choices(choices.clone(), cx);
            }
            DefaultAgentAction::UseEverywhere => {
                choices.forget_places();
                self.gx_store_save_agent_choices(choices.clone(), cx);
            }
        }
        let others_are_spaces = choices.scope == AgentChoiceScope::Space;
        // Projects and Spaces that no longer exist keep their old pick in storage; only those the
        // user can still open count.
        let others = choices
            .places_with_another_agent()
            .into_iter()
            .filter_map(|(key, _)| {
                let (machine, id) = key.split_once('|')?;
                if others_are_spaces {
                    self.gx_store_space_name(machine, id)
                } else {
                    self.gx_store_started_project_name(machine, id)
                }
            })
            .collect();
        let current = {
            let mut host = self.gx_store_menu_host();
            host.agent_choices = choices;
            host.primary_agent_at(&AgentChoicePlace::default())
                .map(|agent| agent.agent_id.clone())
        };
        DefaultAgentFacts {
            current,
            others,
            others_are_spaces,
        }
    }

    fn gx_store_space_name(&self, machine: &str, space_id: &str) -> Option<String> {
        let view = self.gx_store.sidebar_list.view();
        (machine == view.selected_machine_id)
            .then(|| view.spaces.iter().find(|space| space.id == space_id))
            .flatten()
            .map(|space| space.name.clone())
    }

    /// The name of a project whose button starts chats (not Ghostex AI's own home projects).
    fn gx_store_started_project_name(&self, machine: &str, project_id: &str) -> Option<String> {
        let machine = if machine == ghostex_gx_core::LOCAL_MACHINE_ID {
            MachineId::Local
        } else {
            MachineId::Remote(machine.to_string())
        };
        self.gx_store
            .core
            .presentation()
            .loaded(&machine)?
            .projects()
            .iter()
            .find(|project| project.project_id == project_id)
            .filter(|project| !project.is_home && !project.is_help_home)
            .map(|project| project.title.clone())
    }
}
