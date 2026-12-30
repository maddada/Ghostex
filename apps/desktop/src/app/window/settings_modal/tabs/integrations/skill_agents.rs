//! The lines under an installed Agent skills row: one per agent on the computer (Claude Code, each
//! Claude profile and account, Codex and the rest) saying whether that agent can see the skill, with
//! Fix beside one that can't. The list and Fix come from the computer's gxserver
//! (`/api/machineIntegrations`, server/src/agent_skills_readers.rs), for this computer as for a
//! picked remote machine.
//!
//! CDXC:AgentSkills 2026-12-08 DECISION:
//! User picked "Show Installed per agent": Installed only said Ghostex's own copy was there, so a
//! skill could read Installed while Claude said it didn't exist. Each agent now gets its own line.
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::fields::{ButtonSize, ButtonVariant, settings_button_sized};
use super::super::super::palette::SettingsPalette;
use super::{IntegrationsTab, Skill};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px, svg,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

/// One agent's line under a skill.
pub(super) struct SkillAgent {
    id: String,
    name: String,
    icon: Option<String>,
    can_see: bool,
}

/// The `agents` of `skill_name`'s entry in a `/api/machineIntegrations` answer; empty from a
/// gxserver that sends none.
pub(super) fn skill_agents(status: Option<&Value>, skill_name: &str) -> Vec<SkillAgent> {
    let Some(skill) = status
        .and_then(|status| status.get("skills"))
        .and_then(Value::as_array)
        .and_then(|skills| {
            skills
                .iter()
                .find(|skill| skill.get("skillName").and_then(Value::as_str) == Some(skill_name))
        })
    else {
        return Vec::new();
    };
    skill
        .get("agents")
        .and_then(Value::as_array)
        .map(|agents| {
            agents
                .iter()
                .filter_map(|agent| {
                    Some(SkillAgent {
                        id: agent.get("id")?.as_str()?.to_string(),
                        name: agent.get("name")?.as_str()?.to_string(),
                        // A logo the app has (gx-core's agent logo table), else none.
                        icon: agent
                            .get("icon")
                            .and_then(Value::as_str)
                            .filter(|icon| ghostex_gx_core::agent_logo_svg(icon).is_some())
                            .map(str::to_string),
                        can_see: agent.get("canSee").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Lined up under the row's label: past its status dot, gaps and 32px icon.
pub(super) fn agent_lines(lines: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .w_full()
        .pl(px(20.0 + 6.0 + 24.0 + 32.0 + 24.0))
        .pr(px(20.0))
        .pb(px(10.0))
        .mt(px(-4.0))
        .children(lines)
        .into_any_element()
}

/// The height of an agent's line.
pub(super) const AGENT_LINE: f32 = 30.0;

impl IntegrationsTab {
    /// The agent lines under `skill`'s row, from the shown computer's last answer; none while the
    /// skill isn't installed or the answer has no agents.
    pub(super) fn skill_agent_lines(
        &mut self,
        p: &SettingsPalette,
        skill: &Skill,
        installed: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !installed {
            return None;
        }
        if self.skills_coming() {
            return self.agent_lines_to_come(p, cx);
        }
        let agents = skill_agents(self.remote.status.as_ref(), &skill.skill_name);
        if agents.is_empty() {
            return None;
        }
        let busy = self.remote.off(cx);
        let lines = agents.into_iter().map(|agent| {
            let fix = (!agent.can_see).then(|| {
                let skill_name = skill.skill_name.clone();
                let skill_label = skill.name.clone();
                let agent_id = agent.id.clone();
                let agent_name = agent.name.clone();
                let working = self.remote.busy_skill.as_deref()
                    == Some(format!("{}:{}", skill.skill_name, agent.id).as_str());
                settings_button_sized(
                    p,
                    SharedString::from(format!("skill-agent-fix-{}-{}", skill.id, agent.id)),
                    if working { "Fixing…" } else { "Fix" },
                    None,
                    ButtonVariant::Outline,
                    ButtonSize::Xs,
                    busy,
                    Some("Wait for the current change to finish.".into()),
                    move |page: &mut Self, _window, cx| {
                        page.fix_skill_for_agent(
                            skill_name.clone(),
                            skill_label.clone(),
                            agent_id.clone(),
                            agent_name.clone(),
                            cx,
                        )
                    },
                    cx,
                )
            });
            h_flex()
                .w_full()
                .min_h(px(AGENT_LINE))
                .gap(px(8.0))
                .items_center()
                .children(agent.icon.map(|icon| {
                    svg()
                        .path(SharedString::from(format!("agent-icons/{icon}.svg")))
                        .flex_shrink_0()
                        .size(px(14.0))
                        .text_color(hsla(p.muted))
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.foreground))
                        .child(agent.name),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(crate::app::window::native_modal_kit::tr_text(
                            if agent.can_see {
                                "Installed"
                            } else {
                                "Can't see it"
                            },
                        )),
                )
                .children(fix)
                .into_any_element()
        });
        Some(agent_lines(lines.collect()))
    }

    /// Fix: links the skill into the agent's skills folder on the shown computer, then reads its
    /// integrations again (the answer to `linkSkill` is the fresh status).
    fn fix_skill_for_agent(
        &mut self,
        skill_name: String,
        skill_label: String,
        agent_id: String,
        agent_name: String,
        cx: &mut Context<Self>,
    ) {
        self.remote.busy_skill = Some(format!("{skill_name}:{agent_id}"));
        let failed = ghostex_i18n::tr_args("{name} not fixed", &[("name", &skill_label)]);
        self.remote_request(
            json!({ "action": "linkSkill", "skillName": skill_name, "agentId": agent_id }),
            Some(failed.clone()),
            move |page, cx| {
                page.remote.busy_skill = None;
                let (level, title, description) = match page.remote.error.take() {
                    Some(error) => ("warning", failed, error),
                    None => (
                        "success",
                        ghostex_i18n::tr_args("{name} fixed", &[("name", &skill_label)]),
                        ghostex_i18n::tr_args("{agent} can see it now.", &[("agent", &agent_name)]),
                    ),
                };
                page.store
                    .update(cx, |store, cx| store.toast(level, &title, &description, cx));
            },
            cx,
        );
    }
}
