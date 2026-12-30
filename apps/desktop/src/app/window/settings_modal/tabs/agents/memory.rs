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
use super::super::super::fields::{
    RowCard, RowCardTone, RowSpec, keep_answer, last_answer, row_card, row_card_reopen,
    setting_row, switch_control, with_row_card,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::super::super::store::store_machine_gxserver_rpc;
use super::AgentsTab;
use super::still;
use gpui::{AnyElement, Context, SharedString};
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/agentMemory";

/// What the Memory group knows about the picked computer.
#[derive(Clone, Debug, Default)]
pub(super) struct MemoryState {
    /// gxserver's last `agents` answer, and the machine it is for (`None` is this computer).
    status: Option<(Option<String>, Value)>,
    /// It answered on this visit; until then `status` is what it said last.
    fresh: bool,
    /// A call is on its way.
    asking: bool,
    /// It takes long, so what waits for it is dimmed.
    late: bool,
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
        [rest @ .., last] => ghostex_i18n::tr_args(
            "{names} and {last}",
            &[("names", &rest.join(", ")), ("last", last)],
        ),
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
        if !self.memory.fresh && !self.memory.asking && self.memory.error.is_none() {
            self.ask_memory(json!({ "action": "status" }), cx);
        }
    }

    /// The picked computer as the middle of a sentence ("on this computer", "on Kubuntu VM").
    fn memory_machine_phrase(&self) -> String {
        if self.shown_machine.is_some() {
            self.cli_machine_label()
        } else {
            ghostex_i18n::tr("this computer").to_string()
        }
    }

    /// Starts with the last answer about the picked computer; this visit reads it again.
    pub(super) fn recall_memory(&mut self) {
        let machine = self.shown_machine.clone();
        let known = last_answer(still::PAGE, machine.as_deref(), still::MEMORY);
        self.memory = MemoryState {
            status: known.map(|known| (machine, known)),
            ..MemoryState::default()
        };
    }

    /// Whether the picked computer's answer is known, and whether it failed.
    pub(super) fn memory_known(&self) -> (bool, bool) {
        (self.memory.status.is_some(), self.memory.error.is_some())
    }

    fn ask_memory(&mut self, params: Value, cx: &mut Context<Self>) {
        self.memory.asking = true;
        self.memory.late = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(super::super::super::fields::LATE_AFTER)
                .await;
            let _ = this.update(cx, |page, cx| {
                if page.memory.asking && !page.memory.late {
                    page.memory.late = true;
                    cx.notify();
                }
            });
        })
        .detach();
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
                    // Another computer was picked meanwhile.
                    if page.shown_machine != machine {
                        return;
                    }
                    let memory = &mut page.memory;
                    memory.asking = false;
                    memory.pending = None;
                    match answer {
                        Ok(answer) => {
                            memory.error = None;
                            let agents = answer.get("agents").cloned().unwrap_or(Value::Null);
                            keep_answer(
                                still::PAGE,
                                machine.as_deref(),
                                still::MEMORY,
                                agents.clone(),
                            );
                            memory.fresh = true;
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
                "Memory",
                ghostex_i18n::tr_args(
                    "Claude keeps notes about you and your projects and reads them at the start of every new chat. Old or wrong notes can steer it off course.\n\nThe switch counts for every Claude account on {computer}, also outside Ghostex.",
                    &[("computer", &machine)],
                ),
            ),
            _ => (
                "codexMemory",
                "Memory",
                ghostex_i18n::tr_args(
                    "Codex keeps notes about you and your projects and reads them in new chats. Old or wrong notes can steer it off course.\n\nThe switch counts for every Codex account on {computer}, also outside Ghostex.",
                    &[("computer", &machine)],
                ),
            ),
        };
        let mut spec = RowSpec::new(label).description(description);
        if status.is_none() {
            // Whether it is on comes with the answer.
            spec = spec.coming(true);
            if !self.memory.asking {
                spec = spec.readout("Couldn't check");
            }
        } else if status
            .as_ref()
            .and_then(|status| status.get("found"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            spec = spec.readout("Not set up here");
        }
        let key = format!("agent-memory-{agent}");
        // CDXC:Settings 2026-12-09: the warning folds into the row's yellow i while gxserver says it
        // was dismissed on that computer, until the i reopens it for this visit.
        let warning = self
            .memory_status(agent)
            .is_some_and(|status| status.get("warning").and_then(Value::as_bool) == Some(true));
        let dismissed = self
            .memory_status(agent)
            .is_some_and(|status| status.get("dismissed").and_then(Value::as_bool) == Some(true));
        let reopened = self.store.read(cx).row_card_reopened(&key);
        // A card that comes after the agent's page was drawn waits behind the i too.
        let late = |known: fn(&still::HeldPage) -> bool| {
            self.held.own_page.as_ref().is_some_and(|page| !known(page))
        };
        let folded = warning && (dismissed || late(|page| page.memory)) && !reopened;
        let error_folded =
            self.memory.error.is_some() && late(|page| page.memory_error) && !reopened;
        if error_folded {
            spec = spec.issue_opens(
                "Couldn't read memory settings",
                row_card_reopen(&self.store, key.clone()),
            );
        } else if folded {
            spec = spec.issue_opens("Memory is on", row_card_reopen(&self.store, key.clone()));
        }
        // What was known from the last visit is only shown; the switch waits for this visit's answer.
        // An answer that comes at once doesn't dim it first.
        let waits: Option<SharedString> = if self.memory.asking {
            (self.memory.late || status.is_none())
                .then(|| ghostex_i18n::tr("Checking\u{2026}").to_string().into())
        } else if !self.memory.fresh {
            let words = ghostex_i18n::tr("Couldn't read memory settings");
            Some(words.to_string().into())
        } else {
            None
        };
        let switch = switch_control(
            p,
            SharedString::from(format!("{id}-switch")),
            ghostex_i18n::tr(label),
            on.unwrap_or(false),
            waits.is_some(),
            waits,
            move |page: &mut Self, next, _window, cx| {
                if page.memory.asking {
                    return;
                }
                page.memory.pending = Some((agent, next));
                page.ask_memory(json!({ "action": "set", "agent": agent, "on": next }), cx);
            },
            cx,
        );
        let row = setting_row(p, id, spec, None, switch, cx);
        let card = if error_folded {
            None
        } else if let Some(error) = self.memory.error.clone() {
            Some(
                row_card(
                    format!("agents-memory-error-{agent}"),
                    RowCardTone::Error,
                    "Couldn't read memory settings",
                )
                .body(ghostex_i18n::tr_args(
                    "Ghostex couldn't read them on {computer}.",
                    &[("computer", &machine)],
                ))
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
                ),
            )
        } else {
            status.as_ref().and_then(|status| {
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
                if warning && !folded {
                    Some(self.memory_notice(agent, status, &key, &errors, cx))
                } else if !errors.is_empty() {
                    Some(
                        row_card(
                            format!("agents-memory-errors-{agent}"),
                            RowCardTone::Error,
                            "Some settings couldn't be read",
                        )
                        .detail(Some(errors.join(" "))),
                    )
                } else {
                    None
                }
            })
        };
        vec![with_row_card(row, card.map(|card| card.render(p)))]
    }

    /// The warning card under the switch: where memory is on, why Ghostex suggests turning it off,
    /// and Dismiss and Turn off.
    ///
    /// CDXC:AgentProviders 2026-12-08 DECISION: on the memory warning's decision page the user picked
    /// "Explain and add Turn off": the notice says in one line what memory does and why it is worth
    /// turning off, says that turning it off also changes the agent outside Ghostex on that computer,
    /// and has a Turn off button next to Dismiss that flips the same switch. Turn off shows only when
    /// an account's own setting turns memory on, since it cannot undo an env entry or a project file.
    fn memory_notice(
        &self,
        agent: &'static str,
        status: &Value,
        key: &str,
        errors: &[String],
        cx: &mut Context<Self>,
    ) -> RowCard {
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
        let mut title = String::new();
        let mut detail: Vec<String> = Vec::new();
        if !on.is_empty() {
            title = if folders.len() > 1 && on.len() == folders.len() {
                "Memory is on for every account".to_string()
            } else {
                ghostex_i18n::tr_args(
                    "Memory is on for {names}",
                    &[("names", &list(&labels(&on)))],
                )
            };
            let forced: Vec<&Value> = on
                .iter()
                .copied()
                .filter(|folder| folder.get("why").and_then(Value::as_str) == Some("env"))
                .collect();
            if agent == "claude" && !forced.is_empty() {
                detail.push(ghostex_i18n::tr_args("The settings of {names} set CLAUDE_CODE_DISABLE_AUTO_MEMORY=0, which turns it on whatever the switch says.", &[("names", &list(&labels(&forced)))]));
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
            if title.is_empty() {
                title = "A project turns memory on".to_string();
            }
            detail.push(match projects.as_slice() {
                [project] => ghostex_i18n::tr_args(
                    "{project} turns it back on with its own {file}.",
                    &[("project", project), ("file", file)],
                ),
                _ => ghostex_i18n::tr_args(
                    "{projects} turn it back on with their own {file}.",
                    &[("projects", &list(&projects)), ("file", file)],
                ),
            });
        }
        detail.extend(errors.iter().cloned());
        let name = if agent == "claude" { "Claude" } else { "Codex" };
        let why = ghostex_i18n::tr_args(
            "{name} saves notes from past chats and reads them back in new ones, and old or wrong notes can steer agents off course. Turning it off also applies to {name} outside Ghostex.",
            &[("name", &name)],
        );
        let can_turn_off = on
            .iter()
            .any(|folder| folder.get("why").and_then(Value::as_str) != Some("env"));
        let store = self.store.clone();
        let dismiss_key = key.to_string();
        let mut card = row_card(
            format!("agent-memory-{agent}-card"),
            RowCardTone::Warning,
            title,
        )
        .body(why)
        .detail((!detail.is_empty()).then(|| detail.join(" ")));
        if can_turn_off {
            card = card.action(
                NoticeAction::primary(
                    "Turn off",
                    bind_press(cx, move |page: &mut Self, _window, cx| {
                        if !page.memory.asking {
                            page.memory.pending = Some((agent, false));
                            page.ask_memory(
                                json!({ "action": "set", "agent": agent, "on": false }),
                                cx,
                            );
                        }
                    }),
                )
                .busy(self.memory.asking && self.memory.late),
            );
        }
        card.action(
            NoticeAction::secondary(
                "Dismiss",
                bind_press(cx, move |page: &mut Self, _window, cx| {
                    if !page.memory.asking {
                        store.update(cx, |store, cx| store.dismiss_row_card(&dismiss_key, cx));
                        page.ask_memory(json!({ "action": "dismiss", "agent": agent }), cx);
                    }
                }),
            )
            .busy(self.memory.asking && self.memory.late),
        )
    }
}
