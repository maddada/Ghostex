//! The Skills row under What it knows on each agent's page in Settings > Agents: a row that says whether the
//! agent sees the Ghostex skill, with a Skills button. Which agents the computer has and whether
//! each sees the Ghostex skill come from gxserver's per-agent check (`/api/machineIntegrations`,
//! server/src/agent_skills_readers.rs), the same answer Settings > Integrations lists under the
//! skill. Skills opens the Agents Hub on that agent's Agent Sync card, which lists every skill it
//! has and fixes what's missing.
//!
//! CDXC:AgentSkills 2026-12-09 DECISION:
//! User picked "A Skills button per agent that opens its Agent Sync card" over a switch per agent
//! or a skills page per agent in Settings, so there is one place that shows and fixes an agent's
//! skills. Then (W113): "revert. show this new go to skills button inside the agent itself there
//! not here in the outer area". So the button and the "Missing the Ghostex skill" note live in
//! the agent's own page, never on its row in the list. Supersedes the 2026-12-08 placement on
//! the row beside Install. Agent Sync reads this computer only, so the group hides while another
//! computer is picked.
//! SEE-ALSO: apps/desktop/src/app/window/agents_hub/window.rs (`initial_agent`), apps/desktop/src/app/delayed_send/app_modal_sidebar_command/dispatch.rs (`openAgentSyncAgent`).
use super::super::super::fields::{
    ButtonSize, ButtonVariant, RowSpec, keep_answer, last_answer, setting_row,
    settings_button_sized,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_machine_gxserver_rpc};
use super::AgentsTab;
use super::model::AgentButton;
use super::still;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/machineIntegrations";
/// The skill every agent's row checks.
const GHOSTEX_SKILL: &str = "ghostex";

/// What the rows know about this computer's agents and the Ghostex skill.
#[derive(Clone, Debug, Default)]
pub(super) struct SkillsState {
    /// The Ghostex skill's entry in gxserver's last answer.
    entry: Option<Value>,
    /// A call is on its way or answered (a failed one keeps the last answer and isn't retried
    /// until the next visit).
    asked: bool,
}

/// One agent Agent Sync knows on this computer, as the per-agent check lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SyncAgent {
    /// The Agent Sync id (`claude-code`, `codex`, `antigravity-cli`…).
    pub(super) id: String,
    /// Sees the Ghostex skill, or the skill isn't installed (nothing to miss yet).
    pub(super) sees_ghostex: bool,
}

impl AgentsTab {
    /// Reads the per-agent check once per visit on this computer.
    pub(super) fn ensure_skill_agents(&mut self, cx: &mut Context<Self>) {
        if self.shown_machine.is_some() || self.skills.asked {
            return;
        }
        self.skills.asked = true;
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            None,
            ENDPOINT,
            json!({ "action": "status" }),
            Duration::from_secs(20),
            move |answer, cx| {
                let _ = this.update(cx, |page, cx| {
                    // Another computer was picked meanwhile, or the call failed.
                    let Ok(answer) = answer else {
                        return;
                    };
                    if page.shown_machine.is_some() {
                        return;
                    }
                    page.skills.entry = answer
                        .get("skills")
                        .and_then(Value::as_array)
                        .and_then(|skills| {
                            skills.iter().find(|skill| {
                                skill.get("skillName").and_then(Value::as_str)
                                    == Some(GHOSTEX_SKILL)
                            })
                        })
                        .cloned();
                    if let Some(entry) = page.skills.entry.clone() {
                        keep_answer(still::PAGE, None, still::SKILLS, entry);
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Starts with the last answer; this visit reads it again.
    pub(super) fn recall_skill_agents(&mut self) {
        self.skills = SkillsState {
            entry: last_answer(still::PAGE, None, still::SKILLS),
            asked: false,
        };
    }

    pub(super) fn skill_agents_known(&self) -> bool {
        self.skills.entry.is_some()
    }

    /// Reads the check again while keeping the last answer on screen until the new one arrives
    /// (back in the Settings window after a Fix in Agent Sync).
    pub(super) fn recheck_skill_agents(&mut self) {
        self.skills.asked = false;
    }

    /// The Agent Sync agent behind a row: the one with the row's id, else the one with its icon
    /// (Claude's row is `claude`, its Agent Sync agent `claude-code`; a custom agent built on a
    /// built-in shares its icon). Profiles and accounts have their own cards, not rows.
    pub(super) fn sync_agent(&self, agent: &AgentButton) -> Option<SyncAgent> {
        if self.shown_machine.is_some() {
            return None;
        }
        let entry = self.skills.entry.as_ref()?;
        let installed = entry.get("installed").and_then(Value::as_bool) == Some(true);
        let readers: Vec<&Value> = entry
            .get("agents")?
            .as_array()?
            .iter()
            .filter(|reader| {
                reader
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.contains(':'))
            })
            .collect();
        let id_of = |reader: &Value| reader.get("id").and_then(Value::as_str).map(str::to_string);
        let reader = readers
            .iter()
            .find(|reader| id_of(reader).as_deref() == Some(agent.agent_id.as_str()))
            .or_else(|| {
                let icon = agent.icon.as_deref()?;
                readers
                    .iter()
                    .find(|reader| reader.get("icon").and_then(Value::as_str) == Some(icon))
            })?;
        Some(SyncAgent {
            id: id_of(reader)?,
            sees_ghostex: !installed || reader.get("canSee").and_then(Value::as_bool) == Some(true),
        })
    }

    /// The page's Skills row: whether the agent sees the Ghostex skill, and the Skills button.
    pub(super) fn render_skills_row(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sync_agent = self.sync_agent(agent)?;
        let id = sync_agent.id.clone();
        let button = settings_button_sized(
            p,
            SharedString::from(format!("agent-skills-{}", agent.agent_id)),
            "Open skills",
            None,
            ButtonVariant::Outline,
            ButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openAgentSyncAgent", "agentId": id }),
                    cx,
                );
            },
            cx,
        );
        let control = if sync_agent.sees_ghostex {
            button
        } else {
            h_flex()
                .items_center()
                .gap(px(8.0))
                .child(super::status::problem_label(p, "Missing the Ghostex skill"))
                .child(button)
                .into_any_element()
        };
        Some(setting_row(
            p,
            SharedString::from(format!("agent-skills-row-{}", agent.agent_id)),
            RowSpec::new("Skills").description(
                "Opens this agent's card in Agent Sync, with every skill it has and Fix for what's missing.",
            ),
            None,
            control,
            cx,
        ))
    }
}
