//! The Skills button on each agent's row in Settings > Agents, and the row's "Missing Ghostex
//! skill" note. Which agents the computer has and whether each sees the Ghostex skill come from
//! gxserver's per-agent check (`/api/machineIntegrations`, server/src/agent_skills_readers.rs), the
//! same answer Settings > Integrations lists under the skill. Skills opens the Agents Hub on that
//! agent's Agent Sync card, which lists every skill it has and fixes what's missing.
//!
//! CDXC:AgentSkills 2026-12-08 DECISION:
//! User picked "A Skills button per agent that opens its Agent Sync card" over a switch per agent
//! or a skills page per agent in Settings, so there is one place that shows and fixes an agent's
//! skills. The row only speaks when the agent can't see the Ghostex skill (CDXC:AgentLauncher
//! 2026-10-06 D3 in roster.rs), so a healthy row shows just the button. Agent Sync reads this
//! computer only, so the button hides while another computer is picked.
//! SEE-ALSO: apps/desktop/src/app/window/agents_hub/window.rs (`initial_agent`), apps/desktop/src/app/delayed_send/app_modal_sidebar_command/dispatch.rs (`openAgentSyncAgent`).
use super::super::super::fields::{ButtonSize, ButtonVariant, settings_button_sized};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_machine_gxserver_rpc};
use super::AgentsTab;
use super::model::AgentButton;
use gpui::{AnyElement, Context, SharedString};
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
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Forgets the answer, so the next visit or computer reads it again.
    pub(super) fn reset_skill_agents(&mut self) {
        self.skills = SkillsState::default();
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

    /// The row's Skills button.
    pub(super) fn render_skills_button(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        sync_agent: &SyncAgent,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = sync_agent.id.clone();
        settings_button_sized(
            p,
            SharedString::from(format!("agent-skills-{}", agent.agent_id)),
            "Skills",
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
        )
    }
}
