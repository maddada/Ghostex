//! The Memory group of Claude Code's and Codex's open rows in Settings > Agents: the agent's own
//! memory switch for the picked computer, and, while memory is on there (for any account, or a
//! project of Ghostex's turns it back on), a notice with Dismiss and "Memory is on" with the yellow
//! triangle on the agent's row. gxserver on that computer reads and writes the agent's own files
//! (`/api/agentMemory`, server/src/agent_memory.rs, where the user's decision is).
//!
//! CDXC:AgentProviders 2026-12-03 SEE-ALSO: server/src/agent_memory.rs (Q5806 to Q5809 and the
//! user's notes), packages/settings-catalog/src/pages/agents.rs (`claudeMemory`, `codexMemory`, the
//! rows' words for Settings search and the Help files).

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::notice::settings_notice_colors;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, ROW_PADDING_X, RowSpec, card_inset, settings_button_sized,
    settings_icon, settings_note_row, toggle_field_with,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::super::super::store::store_machine_gxserver_rpc;
use super::AgentsTab;
use super::icons;
use super::status::amber;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/agentMemory";

/// What the Memory group knows about the picked computer.
#[derive(Clone, Debug, Default)]
pub(super) struct MemoryState {
    /// gxserver's last `agents` answer, and the machine it is for (`None` is this computer).
    status: Option<(Option<String>, Value)>,
    /// A call is on its way.
    asking: bool,
    /// The switch value just flipped, per agent, until gxserver answers.
    pending: Option<(&'static str, bool)>,
    /// Why the last call did not work.
    error: Option<String>,
}

/// The agents whose Memory row a search found, so their panels show open (`claudeMemory`,
/// `codexMemory` in the settings catalog).
pub(super) fn search_opens(search: &TabSearch) -> Vec<&'static str> {
    let section = search.section("agentList");
    if !section.is_searching {
        return Vec::new();
    }
    [("claudeMemory", "claude"), ("codexMemory", "codex")]
        .into_iter()
        .filter(|(key, _)| section.visible_keys.contains(*key))
        .map(|(_, agent)| agent)
        .collect()
}

/// The agents with a Memory group, by the roster's agent id.
pub(super) fn memory_agent(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        _ => None,
    }
}

fn list(labels: &[String]) -> String {
    match labels {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl AgentsTab {
    /// This agent's part of the answer, once it is for the machine shown.
    fn memory_status(&self, agent: &str) -> Option<&Value> {
        let (machine, status) = self.memory.status.as_ref()?;
        (*machine == self.shown_machine)
            .then(|| status.get(agent))
            .flatten()
    }

    /// Reads the picked computer's memory settings once per visit and machine.
    pub(super) fn ensure_memory_status(&mut self, cx: &mut Context<Self>) {
        let current = self
            .memory
            .status
            .as_ref()
            .is_some_and(|(machine, _)| *machine == self.shown_machine);
        if !current && !self.memory.asking && self.memory.error.is_none() {
            self.ask_memory(json!({ "action": "status" }), cx);
        }
    }

    /// The picked computer as the middle of a sentence ("on this computer", "on Kubuntu VM").
    fn memory_machine_phrase(&self) -> String {
        if self.shown_machine.is_some() {
            self.cli_machine_label()
        } else {
            "this computer".to_string()
        }
    }

    /// Forgets the answer, so the next visit or machine reads it again.
    pub(super) fn reset_memory(&mut self) {
        self.memory = MemoryState::default();
    }

    fn ask_memory(&mut self, params: Value, cx: &mut Context<Self>) {
        self.memory.asking = true;
        cx.notify();
        let machine = self.shown_machine.clone();
        let target = machine.clone();
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            target.as_deref(),
            ENDPOINT,
            params,
            Duration::from_secs(20),
            move |answer, cx| {
                let _ = this.update(cx, |page, cx| {
                    let memory = &mut page.memory;
                    memory.asking = false;
                    memory.pending = None;
                    match answer {
                        Ok(answer) => {
                            memory.error = None;
                            let agents = answer.get("agents").cloned().unwrap_or(Value::Null);
                            memory.status = Some((machine, agents));
                        }
                        Err(error) => memory.error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Whether the agent's row shows "Memory is on" with the triangle: memory is on for an
    /// account there or a project turns it back on, and the notice was not dismissed there.
    pub(super) fn memory_warning(&self, agent: &str) -> bool {
        self.memory_status(agent).is_some_and(|status| {
            status.get("warning").and_then(Value::as_bool) == Some(true)
                && status.get("dismissed").and_then(Value::as_bool) != Some(true)
        })
    }

    /// The Memory group's rows: the switch, then the notice while memory is on.
    pub(super) fn memory_rows(
        &mut self,
        p: &SettingsPalette,
        agent: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.ensure_memory_status(cx);
        let machine = self.memory_machine_phrase();
        let status = self.memory_status(agent).cloned();
        let saved_on = status
            .as_ref()
            .and_then(|status| status.get("on"))
            .and_then(Value::as_bool);
        let on = match self.memory.pending {
            Some((pending_agent, value)) if pending_agent == agent => Some(value),
            _ => saved_on,
        };
        let (id, label, description) = match agent {
            "claude" => (
                "claudeMemory",
                "Claude memory",
                format!(
                    "Claude Code saves notes about you and your projects and reads them back at the start of every new chat. Ghostex sets autoMemoryEnabled in every Claude account's settings on {machine}, so it applies to Claude run outside Ghostex too."
                ),
            ),
            _ => (
                "codexMemory",
                "Codex memories",
                format!(
                    "Codex saves notes about you and your projects and reads them back in new chats. Ghostex sets [features] memories in every Codex config on {machine}, so it applies to Codex run outside Ghostex too."
                ),
            ),
        };
        let mut spec = RowSpec::new(label).description(description);
        if status.is_none() {
            spec = spec.readout(if self.memory.asking {
                "Checking\u{2026}"
            } else {
                "Couldn't check"
            });
        } else if status
            .as_ref()
            .and_then(|status| status.get("found"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            spec = spec.readout("Not set up here");
        }
        let mut rows = vec![toggle_field_with(
            p,
            id,
            spec,
            on.unwrap_or(false),
            None,
            move |page: &mut Self, next, _window, cx| {
                if page.memory.asking {
                    return;
                }
                page.memory.pending = Some((agent, next));
                page.ask_memory(json!({ "action": "set", "agent": agent, "on": next }), cx);
            },
            cx,
        )];
        if let Some(error) = self.memory.error.clone() {
            let card = NoticeCard::new(
                format!("agents-memory-error-{agent}"),
                "titlebar/alert-circle.svg",
                "Couldn't read memory settings",
            )
            .body(format!("Ghostex couldn't read them on {machine}."))
            .detail(Some(error))
            .action(
                NoticeAction::primary(
                    "Try again",
                    bind_press(cx, |page: &mut Self, _window, cx| {
                        page.memory.error = None;
                        page.ask_memory(json!({ "action": "status" }), cx);
                    }),
                )
                .busy(self.memory.asking),
            )
            .render(&settings_notice_colors(p));
            rows.push(card_inset(card));
            return rows;
        }
        let Some(status) = status else {
            return rows;
        };
        let errors: Vec<String> = status
            .get("errors")
            .and_then(Value::as_array)
            .map(|errors| {
                errors
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !errors.is_empty() {
            rows.push(settings_note_row(p, errors.join(" ")));
        }
        if self.memory_warning(agent) {
            rows.push(self.memory_notice(p, agent, &status, &machine, cx));
        }
        rows
    }

    /// The amber notice under the switch: where memory is on, why Ghostex suggests turning it off,
    /// and Dismiss and Turn off.
    ///
    /// CDXC:AgentProviders 2026-12-08 DECISION: on the memory warning's decision page the user picked
    /// "Explain and add Turn off": the notice says in one line what memory does and why it is worth
    /// turning off, says that turning it off also changes the agent outside Ghostex on that computer,
    /// and has a Turn off button next to Dismiss that flips the same switch. Turn off shows only when
    /// an account's own setting turns memory on, since it cannot undo an env entry or a project file.
    fn memory_notice(
        &self,
        p: &SettingsPalette,
        agent: &'static str,
        status: &Value,
        machine: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folders: Vec<&Value> = status
            .get("folders")
            .and_then(Value::as_array)
            .map(|folders| folders.iter().collect())
            .unwrap_or_default();
        let on: Vec<&Value> = folders
            .iter()
            .copied()
            .filter(|folder| folder.get("on").and_then(Value::as_bool) == Some(true))
            .collect();
        let labels = |items: &[&Value]| -> Vec<String> {
            items
                .iter()
                .filter_map(|folder| folder.get("label").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        };
        let mut headline = String::new();
        let mut detail: Vec<String> = Vec::new();
        if !on.is_empty() {
            headline = if folders.len() == 1 {
                format!("Memory is on for {} on {machine}.", list(&labels(&on)))
            } else if on.len() == folders.len() {
                format!("Memory is on for every account on {machine}.")
            } else {
                format!("Memory is on for {} on {machine}.", list(&labels(&on)))
            };
            let forced: Vec<&Value> = on
                .iter()
                .copied()
                .filter(|folder| folder.get("why").and_then(Value::as_str) == Some("env"))
                .collect();
            if agent == "claude" && !forced.is_empty() {
                detail.push(format!(
                    "The settings of {} set CLAUDE_CODE_DISABLE_AUTO_MEMORY=0, which turns it on whatever the switch says.",
                    list(&labels(&forced))
                ));
            }
        }
        let projects: Vec<String> = status
            .get("projects")
            .and_then(Value::as_array)
            .map(|projects| {
                projects
                    .iter()
                    .filter_map(|project| project.get("name").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !projects.is_empty() {
            let file = if agent == "claude" {
                ".claude settings"
            } else {
                ".codex/config.toml"
            };
            let sentence = format!(
                "{} turn{} it back on with {} own {file}.",
                list(&projects),
                if projects.len() == 1 { "s" } else { "" },
                if projects.len() == 1 { "its" } else { "their" },
            );
            if headline.is_empty() {
                headline = sentence;
            } else {
                detail.push(sentence);
            }
        }
        let name = if agent == "claude" { "Claude" } else { "Codex" };
        let why = format!(
            "{name} saves notes from past chats and reads them back in new ones. Old or wrong notes can steer agents off course and make runs hard to repeat. Turning it off also applies to {name} outside Ghostex."
        );
        let can_turn_off = on
            .iter()
            .any(|folder| folder.get("why").and_then(Value::as_str) != Some("env"));
        let (text_color, icon_color) = amber(p);
        let turn_off = can_turn_off.then(|| {
            settings_button_sized(
                p,
                SharedString::from(format!("agent-memory-turn-off-{agent}")),
                "Turn off",
                None,
                ButtonVariant::Outline,
                ButtonSize::Sm,
                self.memory.asking,
                None,
                move |page: &mut Self, _window, cx| {
                    if !page.memory.asking {
                        page.memory.pending = Some((agent, false));
                        page.ask_memory(
                            json!({ "action": "set", "agent": agent, "on": false }),
                            cx,
                        );
                    }
                },
                cx,
            )
        });
        let dismiss = settings_button_sized(
            p,
            SharedString::from(format!("agent-memory-dismiss-{agent}")),
            "Dismiss",
            None,
            ButtonVariant::Outline,
            ButtonSize::Sm,
            self.memory.asking,
            None,
            move |page: &mut Self, _window, cx| {
                if !page.memory.asking {
                    page.ask_memory(json!({ "action": "dismiss", "agent": agent }), cx);
                }
            },
            cx,
        );
        h_flex()
            .w_full()
            .px(px(ROW_PADDING_X))
            .py(px(10.0))
            .gap(px(10.0))
            .items_start()
            .child(
                settings_icon(icons::ALERT_TRIANGLE, 14.0, icon_color)
                    .flex_shrink_0()
                    .mt(px(2.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().text_color(hsla(text_color)).child(headline))
                    .child(div().child(why))
                    .children((!detail.is_empty()).then(|| div().child(detail.join(" "))))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(8.0))
                            .pt(px(2.0))
                            .child(dismiss)
                            .children(turn_off),
                    ),
            )
            .into_any_element()
    }
}
