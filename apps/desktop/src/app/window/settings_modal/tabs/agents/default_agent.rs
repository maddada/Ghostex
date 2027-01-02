//! Settings > Agents > New chats start with, the default agent: the agent new chats start with, at the top of the page for
//! everyone, and the line under it while some projects keep starting another agent
//! (CDXC:AgentLauncher 2026-12-20 in packages/settings-catalog/src/default_agent.rs).
use super::super::super::fields::{
    ButtonVariant, RowSpec, fitted_select_width, keep_answer, setting_row, settings_button,
    static_note,
};
use super::super::super::model::{DefaultAgentAction, DefaultAgentFacts, SettingsModalCommand};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::AgentsTab;
use super::model::AgentButton;
use super::roster::lower_first;
use super::select::DropdownOption;
use super::still;
use gpui::{AnyElement, Context, Window};
use serde_json::json;
use std::rc::Rc;

pub(super) const DEFAULT_AGENT: &str =
    ghostex_settings_catalog::default_agent::DEFAULT_AGENT_SETTING_KEY;
/// The Advanced row for the agent of the prompts Ghostex writes (`defaultPromptAgentId`).
pub(super) const PROMPT_AGENT_LABEL: &str = "Agent for Ghostex's own prompts";
/// Wide enough for "Last one you picked" beside its logo.
const CONTROL_WIDTH: f32 = 224.0;
/// The same in the longest language.
const CONTROL_WIDTH_MAX: f32 = 300.0;
/// The logo and its gap.
const LOGO_ROOM: f32 = 24.0;
/// How many projects the line under the row names before it counts the rest.
const NAMED_OTHERS: usize = 3;
/// A select with this many options gets a search box.
const SEARCHABLE_OPTIONS: usize = 8;

fn agent_name(agents: &[AgentButton], agent_id: &str) -> String {
    agents
        .iter()
        .find(|agent| agent.agent_id == agent_id)
        .map(|agent| agent.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(agent_id)
        .to_string()
}

/// "Site, Notes, Blog and 2 more".
fn names_line(names: &[String]) -> String {
    let named = names
        .iter()
        .take(NAMED_OTHERS)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().saturating_sub(NAMED_OTHERS) {
        0 => named,
        more => ghostex_i18n::tr_args(
            "{names} and {count} more",
            &[("names", &named), ("count", &more.to_string())],
        ),
    }
}

impl AgentsTab {
    /// Reads which agent new chats start with and which projects keep another one.
    pub(super) fn default_agent_refresh(&mut self, cx: &mut Context<Self>) {
        if self.active {
            self.default_agent_action(DefaultAgentAction::Read, cx);
        }
    }

    /// The saved agent only runs in a terminal while those are hidden.
    pub(super) fn terminal_agent_hidden(&self, agent_id: &str, cx: &Context<Self>) -> bool {
        !self.terminal_agents_shown(cx)
            && self
                .known_agents(cx)
                .iter()
                .any(|agent| agent.agent_id == agent_id && agent.terminal_only)
    }

    /// The saved agent was deleted. The choice stays saved, so Undo brings it back too.
    pub(super) fn agent_deleted(&self, agent_id: &str) -> bool {
        !agent_id.is_empty()
            && self
                .roster
                .as_ref()
                .is_some_and(|roster| !roster.iter().any(|agent| agent.agent_id == agent_id))
    }

    /// How a saved agent reads that the launcher's list left out: that list has no agent that is
    /// off and, while those are hidden, none that only runs in a terminal
    /// (server/src/agents/terminal_only.rs). The page's own list still knows both by name.
    pub(super) fn unlisted_agent_label(&self, agent_id: &str, cx: &Context<Self>) -> String {
        let roster = self.known_agents(cx);
        let name = agent_name(&roster, agent_id);
        if self.terminal_agent_hidden(agent_id, cx) {
            return format!(
                "{name} ({})",
                lower_first(ghostex_i18n::tr("Terminal only"))
            );
        }
        let turned_off = roster
            .iter()
            .any(|agent| agent.agent_id == agent_id && !agent.enabled);
        if turned_off {
            ghostex_i18n::tr_args("{name} (turned off)", &[("name", &name)])
        } else {
            ghostex_i18n::tr_args("Unavailable ({name})", &[("name", &name)])
        }
    }

    fn default_agent_action(&mut self, action: DefaultAgentAction, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        let host = self.store.read(cx).host();
        host(
            SettingsModalCommand::DefaultAgent {
                action,
                reply: Box::new(move |facts: DefaultAgentFacts, cx| {
                    let _ = page.update(cx, |page, cx| {
                        keep_answer(still::PAGE, None, still::DEFAULT_AGENT, facts.clone());
                        if page.default_agent_facts != facts {
                            page.default_agent_facts = facts;
                            cx.notify();
                        }
                    });
                }),
            },
            cx,
        );
    }

    /// The Default agent row, and the line under it while projects keep another agent.
    pub(super) fn render_default_agent(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        agents: &[AgentButton],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let saved = values.string(DEFAULT_AGENT).trim().to_string();
        let current = self.default_agent_facts.current.clone();
        // With one choice for every project, a chat's pick is the choice until the next one here.
        let everywhere = values.string("newSessionAgentScope") == "everywhere";
        // An agent that only runs in a terminal can't start a chat while those are hidden, so new
        // chats start with the last one picked. The choice stays saved for Daily (CDXC:Settings
        // 2026-12-28 in packages/settings-catalog/src/agents_in_terminal.rs). One that was deleted
        // has no name to show any more, and new chats do without it as well.
        let terminal_shown = self.terminal_agents_shown(cx);
        let saved = if self.terminal_agent_hidden(&saved, cx) || self.agent_deleted(&saved) {
            String::new()
        } else {
            saved
        };
        let shown = match &current {
            Some(current) if everywhere && !saved.is_empty() => current.clone(),
            _ => saved.clone(),
        };
        let mut options: Vec<DropdownOption> = agents
            .iter()
            .filter(|agent| agent.enabled && (terminal_shown || !agent.terminal_only))
            .map(|agent| DropdownOption {
                value: agent.agent_id.clone(),
                label: agent_name(agents, &agent.agent_id),
                icon: Some(agent.icon.clone().unwrap_or_else(|| "custom".to_string())),
            })
            .collect();
        let spec = RowSpec::new("New chats start with")
            .description("In every project where you haven't picked another agent.");
        let unknown = self.agents_unknown(cx);
        if options.is_empty() && !unknown {
            return vec![setting_row(
                p,
                DEFAULT_AGENT,
                spec,
                None,
                static_note(p, "Turn on an agent below", true),
                cx,
            )];
        }
        // A default that was turned off since still shows, so the row never claims another agent.
        if !shown.is_empty() && !options.iter().any(|option| option.value == shown) {
            let icon = agents
                .iter()
                .find(|agent| agent.agent_id == shown)
                .and_then(|agent| agent.icon.clone());
            options.insert(
                0,
                DropdownOption {
                    value: shown.clone(),
                    label: ghostex_i18n::tr_args(
                        "{name} (turned off)",
                        &[("name", &agent_name(&self.known_agents(cx), &shown))],
                    ),
                    icon: Some(icon.unwrap_or_else(|| "custom".to_string())),
                },
            );
        }
        // Nobody's agent changes until they pick one: without a default, new chats start with the
        // agent picked last, and the row says so.
        options.insert(
            0,
            DropdownOption {
                value: String::new(),
                label: ghostex_i18n::tr("Last one you picked").to_string(),
                icon: current
                    .as_ref()
                    .and_then(|current| agents.iter().find(|agent| agent.agent_id == *current))
                    .and_then(|agent| agent.icon.clone())
                    .filter(|_| saved.is_empty()),
            },
        );
        let width = LOGO_ROOM
            + fitted_select_width(
                options.iter().map(|option| option.label.as_str()),
                CONTROL_WIDTH - LOGO_ROOM,
                CONTROL_WIDTH_MAX - LOGO_ROOM,
                window,
            );
        let control = self.dropdown(
            p,
            DEFAULT_AGENT,
            &options,
            Some(&shown),
            "",
            options.len() >= SEARCHABLE_OPTIONS,
            Some(width),
            false,
            None,
            |page, value, _window, cx| page.pick_default_agent(value, cx),
            window,
            cx,
        );
        let mut rows = vec![setting_row(
            p,
            DEFAULT_AGENT,
            spec.modified(!saved.is_empty()).coming(unknown),
            Some(Rc::new(|page: &mut Self, _window, cx| {
                page.pick_default_agent(String::new(), cx)
            })),
            control,
            cx,
        )];
        let facts = &self.default_agent_facts;
        if !saved.is_empty() && !facts.others.is_empty() {
            let count = facts.others.len();
            let title = match (facts.others_are_spaces, count) {
                (false, 1) => ghostex_i18n::tr("1 project starts another agent").to_string(),
                (false, _) => ghostex_i18n::tr_args(
                    "{count} projects start another agent",
                    &[("count", &count.to_string())],
                ),
                (true, 1) => ghostex_i18n::tr("1 Space starts another agent").to_string(),
                (true, _) => ghostex_i18n::tr_args(
                    "{count} Spaces start another agent",
                    &[("count", &count.to_string())],
                ),
            };
            let button = settings_button(
                p,
                "default-agent-use-everywhere",
                ghostex_i18n::tr_args(
                    "Use {agent} everywhere",
                    &[("agent", &agent_name(agents, &saved))],
                ),
                None,
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.default_agent_action(DefaultAgentAction::UseEverywhere, cx)
                },
                cx,
            );
            rows.push(setting_row(
                p,
                "default-agent-others",
                RowSpec::new(title).dependent().hint(ghostex_i18n::tr_args(
                    "You picked one there: {names}.",
                    &[("names", &names_line(&facts.others))],
                )),
                None,
                button,
                cx,
            ));
        }
        rows
    }

    fn pick_default_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        self.save(DEFAULT_AGENT, json!(agent_id), cx);
        self.default_agent_action(DefaultAgentAction::Picked, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::names_line;

    #[test]
    fn the_line_names_three_projects_and_counts_the_rest() {
        let names = |count: usize| -> Vec<String> {
            (1..=count).map(|index| format!("App {index}")).collect()
        };
        assert_eq!(names_line(&names(1)), "App 1");
        assert_eq!(names_line(&names(3)), "App 1, App 2, App 3");
        assert_eq!(names_line(&names(5)), "App 1, App 2, App 3 and 2 more");
    }
}
