//! The Agent row under "Collect details with AI to help the developer": a pill with the agent and
//! model Start Agent runs, a list that picks another for bug reports, and an info icon that says
//! where the default comes from. gxserver lists the agents and resolves the default
//! (`/api/feedbackAgentOptions`); the pick is kept on this client.
//!
//! See CDXC:Feedback 2026-12-16 DECISION in server/src/feedback/agent_choice.rs.

use super::state::GpuiFeedbackModalWindow;
use crate::app::gx_store::{gx_rpc, write_client_document_value};
use crate::app::window::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb, svg,
};
use gpui_component::h_flex;
use serde_json::{Value, json};

/// Where this client keeps the agent and model picked for bug reports.
pub(crate) const FEEDBACK_AGENT_PICK_STORAGE_KEY: &str = "ghostex.feedback.agentPick";

const INFO_TEXT: &str = "Start Agent runs the agent for Ghostex's own prompts from Settings > Agents, on \
                         the model its new sessions start on. Pick another here for bug reports.";

/// The open list's narrowest width.
const MENU_MIN_WIDTH: f32 = 260.0;

/// One agent the report can run, as gxserver lists it.
#[derive(Clone, Debug)]
pub(crate) struct FeedbackAgentOption {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) icon: String,
    /// The model its new sessions start on, `None` when the agent picks its own.
    pub(crate) usual_model: Option<String>,
    /// `(value, label)`; empty for an agent whose start takes no model.
    pub(crate) models: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FeedbackAgentOptions {
    pub(crate) default_agent_id: Option<String>,
    pub(crate) agents: Vec<FeedbackAgentOption>,
}

/// The agent, and optionally the model, picked for bug reports on this client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FeedbackAgentPick {
    pub(crate) agent_id: String,
    pub(crate) model: Option<String>,
}

impl FeedbackAgentPick {
    pub(crate) fn from_storage(raw: Option<&str>) -> Option<Self> {
        let value: Value = serde_json::from_str(raw?).ok()?;
        let text = |key: &str| {
            value[key]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= 256)
                .map(str::to_string)
        };
        Some(Self {
            agent_id: text("agentId")?,
            model: text("model"),
        })
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value[key]
        .as_str()
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

impl FeedbackAgentOptions {
    fn from_answer(answer: &Value) -> Self {
        let agents = answer["agents"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|agent| !text_of(agent, "agentId").is_empty())
            .map(|agent| FeedbackAgentOption {
                agent_id: text_of(agent, "agentId"),
                name: text_of(agent, "name"),
                icon: text_of(agent, "icon"),
                usual_model: agent["usualModel"]
                    .as_str()
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_string),
                models: agent["models"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|row| (text_of(row, "value"), text_of(row, "label")))
                    .filter(|(value, label)| !value.is_empty() && !label.is_empty())
                    .collect(),
            })
            .collect();
        Self {
            default_agent_id: answer["defaultAgentId"].as_str().map(str::to_string),
            agents,
        }
    }

    fn index_of(&self, agent_id: &str) -> Option<usize> {
        self.agents
            .iter()
            .position(|agent| agent.agent_id == agent_id)
    }

    fn default_index(&self) -> Option<usize> {
        self.default_agent_id
            .as_deref()
            .and_then(|id| self.index_of(id))
            .or((!self.agents.is_empty()).then_some(0))
    }
}

/// What Start Agent runs now: the agent's index, the picked model's value and label, and whether
/// that differs from the default.
pub(crate) struct FeedbackAgentChoice {
    pub(crate) index: usize,
    pub(crate) model: Option<(String, String)>,
    pub(crate) picked: bool,
}

impl GpuiFeedbackModalWindow {
    /// Asks the machine the agent starts on which agents it can run.
    pub(super) fn load_agent_options(&mut self, cx: &mut Context<Self>) {
        let remote = match &self.agent_machine {
            Some(machine) => match machine.target.clone() {
                Some(target) => Some(target),
                None => return,
            },
            None => None,
        };
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(remote, "/api/feedbackAgentOptions", json!({})).await;
            // An older gxserver has no such call: the row stays hidden and gxserver decides.
            let options = answer
                .ok()
                .map(|answer| FeedbackAgentOptions::from_answer(&answer));
            let _ = this.update(cx, |this, cx| {
                this.agent_options = options.filter(|options| !options.agents.is_empty());
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn agent_choice(&self) -> Option<FeedbackAgentChoice> {
        let options = self.agent_options.as_ref()?;
        let default = options.default_index()?;
        let picked = self.agent_pick.as_ref().and_then(|pick| {
            let index = options.index_of(&pick.agent_id)?;
            let model = pick.model.as_ref().and_then(|value| {
                options.agents[index]
                    .models
                    .iter()
                    .find(|(model, _)| model == value)
                    .cloned()
            });
            Some((index, model))
        });
        Some(match picked {
            Some((index, model)) => FeedbackAgentChoice {
                picked: index != default || model.is_some(),
                index,
                model,
            },
            None => FeedbackAgentChoice {
                index: default,
                model: None,
                picked: false,
            },
        })
    }

    /// `agentId` and `model` for `startFeedbackAgent`: nothing while the default applies, so the
    /// machine's own gxserver picks it.
    pub(super) fn agent_start_params(&self) -> Option<(String, Option<String>)> {
        let choice = self.agent_choice().filter(|choice| choice.picked)?;
        let options = self.agent_options.as_ref()?;
        Some((
            options.agents[choice.index].agent_id.clone(),
            choice.model.map(|(value, _)| value),
        ))
    }

    fn set_agent_pick(&mut self, pick: Option<FeedbackAgentPick>, cx: &mut Context<Self>) {
        let default = self
            .agent_options
            .as_ref()
            .and_then(|options| options.default_index())
            .and_then(|index| {
                self.agent_options
                    .as_ref()
                    .map(|o| o.agents[index].agent_id.clone())
            });
        // Picking the default agent on its usual model is the same as no pick.
        let pick =
            pick.filter(|pick| pick.model.is_some() || Some(&pick.agent_id) != default.as_ref());
        self.agent_pick = pick.clone();
        self.agent_select.close();
        self.agent_menu_agent = None;
        cx.background_executor()
            .spawn(async move {
                let stored = pick.map(|pick| {
                    json!({ "agentId": pick.agent_id, "model": pick.model }).to_string()
                });
                let _ =
                    write_client_document_value(FEEDBACK_AGENT_PICK_STORAGE_KEY, stored.as_deref());
            })
            .detach();
        cx.notify();
    }

    /// The list's rows: the agents, or the models of the agent opened from it.
    pub(super) fn agent_menu_rows(&self) -> (Vec<ModalSelectRow>, Option<usize>) {
        let Some(options) = self.agent_options.as_ref() else {
            return (Vec::new(), None);
        };
        let choice = self.agent_choice();
        match self
            .agent_menu_agent
            .and_then(|index| options.agents.get(index).map(|a| (index, a)))
        {
            Some((index, agent)) => {
                let mut rows = vec![
                    ModalSelectRow::plain("‹ All agents"),
                    ModalSelectRow {
                        label: "Usual model".to_string(),
                        suffix: Some(
                            agent
                                .usual_model
                                .clone()
                                .unwrap_or_else(|| format!("{}'s own", agent.name)),
                        ),
                        disabled: false,
                    },
                ];
                rows.extend(
                    agent
                        .models
                        .iter()
                        .map(|(_, label)| ModalSelectRow::plain(label)),
                );
                let selected = choice.filter(|choice| choice.index == index).map(|choice| {
                    match choice.model {
                        None => 1,
                        Some((value, _)) => agent
                            .models
                            .iter()
                            .position(|(model, _)| *model == value)
                            .map_or(1, |position| position + 2),
                    }
                });
                (rows, selected)
            }
            None => {
                let default = options.default_index();
                let rows = options
                    .agents
                    .iter()
                    .enumerate()
                    .map(|(index, agent)| {
                        let mut suffix = Vec::new();
                        if Some(index) == default {
                            suffix.push("Default");
                        }
                        if !agent.models.is_empty() {
                            suffix.push("›");
                        }
                        ModalSelectRow {
                            label: agent.name.clone(),
                            suffix: (!suffix.is_empty()).then(|| suffix.join("  ")),
                            disabled: false,
                        }
                    })
                    .collect();
                (rows, choice.map(|choice| choice.index))
            }
        }
    }

    pub(super) fn toggle_agent_menu(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.agent_menu_agent = None;
        let (rows, selected) = self.agent_menu_rows();
        self.agent_select.toggle_rows(selected, &rows);
        cx.notify();
    }

    pub(super) fn choose_agent_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(options) = self.agent_options.clone() else {
            return;
        };
        match self.agent_menu_agent {
            Some(agent_index) => {
                let Some(agent) = options.agents.get(agent_index) else {
                    return;
                };
                match index {
                    0 => {
                        self.agent_menu_agent = None;
                        self.agent_select.open = true;
                        self.agent_select.highlight = Some(agent_index);
                        cx.notify();
                    }
                    1 => self.set_agent_pick(
                        Some(FeedbackAgentPick {
                            agent_id: agent.agent_id.clone(),
                            model: None,
                        }),
                        cx,
                    ),
                    _ => {
                        let model = agent.models.get(index - 2).map(|(value, _)| value.clone());
                        self.set_agent_pick(
                            Some(FeedbackAgentPick {
                                agent_id: agent.agent_id.clone(),
                                model,
                            }),
                            cx,
                        );
                    }
                }
            }
            None => {
                let Some(agent) = options.agents.get(index) else {
                    return;
                };
                if agent.models.is_empty() {
                    self.set_agent_pick(
                        Some(FeedbackAgentPick {
                            agent_id: agent.agent_id.clone(),
                            model: None,
                        }),
                        cx,
                    );
                } else {
                    // An agent with models opens its models in the same list.
                    self.agent_menu_agent = Some(index);
                    let (rows, selected) = self.agent_menu_rows();
                    self.agent_select.open = true;
                    self.agent_select.highlight =
                        Some(selected.unwrap_or(1).min(rows.len().saturating_sub(1)));
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn close_agent_menu(&mut self, cx: &mut Context<Self>) {
        self.agent_select.close();
        self.agent_menu_agent = None;
        cx.notify();
    }

    /// A key while the list is open; `true` when the list took it.
    pub(super) fn agent_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.agent_select.open {
            return false;
        }
        if key == "escape" {
            self.close_agent_menu(cx);
            return true;
        }
        let (rows, _) = self.agent_menu_rows();
        match self.agent_select.handle_key_rows(key, &rows) {
            ModalSelectKey::Choose(index) => {
                self.choose_agent_row(index, cx);
                true
            }
            ModalSelectKey::Consumed => {
                cx.notify();
                true
            }
            ModalSelectKey::Ignored => false,
        }
    }

    /// The open list, floated over the pop-up.
    pub(super) fn render_agent_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (rows, selected) = self.agent_menu_rows();
        modal_select_menu_rows(
            &self.palette,
            &self.agent_select,
            "feedback-agent-menu",
            &rows,
            selected,
            |this: &mut Self, index, _window, cx| this.choose_agent_row(index, cx),
            |this: &mut Self, _window, cx| this.close_agent_menu(cx),
            window,
            cx,
        )
    }

    /// The Agent row, shown while the switch is on and gxserver listed its agents.
    pub(super) fn render_agent_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.collect_with_agent {
            return None;
        }
        let options = self.agent_options.as_ref()?;
        let choice = self.agent_choice()?;
        let agent = options.agents.get(choice.index)?;
        let p = self.palette;
        let model = choice
            .model
            .as_ref()
            .map(|(_, label)| label.clone())
            .or_else(|| agent.usual_model.clone());
        let open = self.agent_select.open;
        let busy = self.busy;
        let info = div()
            .id("feedback-agent-info")
            .flex_shrink_0()
            .cursor_default()
            .child(modal_icon("modals/settings/info-circle.svg", 14.0, p.muted))
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(INFO_TEXT).build(window, cx)
            });
        let label = v_flex_gap(2.0)
            .min_w_0()
            .flex_1()
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.57))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Agent"),
                    )
                    .child(info),
            )
            .when(choice.picked, |this| {
                this.child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .line_height(px(17.14))
                        .text_color(hsla(p.muted))
                        .child("Picked for bug reports.")
                        .child(
                            div()
                                .id("feedback-agent-use-default")
                                .cursor_pointer()
                                .text_color(hsla(p.foreground))
                                .underline()
                                .child("Use the agent from Settings")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.set_agent_pick(None, cx)
                                })),
                        ),
                )
            });
        let logo_color = crate::app::helpers::workspace_tab_agent_icon_accent_color(&agent.icon);
        let logo_color = if p.light && matches!(logo_color, 0xffffff | 0xedecec) {
            0x27272a
        } else {
            logo_color
        };
        let pill = h_flex()
            .id("feedback-agent-pill")
            .flex_shrink_0()
            .max_w(px(280.0))
            .h(px(28.0))
            .pl(px(8.0))
            .pr(px(6.0))
            .gap(px(6.0))
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(hsla(if open { p.muted } else { p.hairline }))
            .bg(hsla(p.raised))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(hsla(p.foreground))
            .role(gpui::Role::Button)
            .aria_label("Agent for bug reports")
            .when(busy, |this| this.opacity(0.5).cursor_default())
            .when(!busy, |this| {
                this.cursor_pointer()
                    .when(!open, |this| {
                        this.hover(move |this| this.bg(hsla(p.raised_hover)))
                    })
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_agent_menu(cx)))
            })
            .when(!agent.icon.is_empty(), |this| {
                this.child(
                    svg()
                        .path(format!("agent-icons/{}.svg", agent.icon))
                        .size(px(14.0))
                        .flex_shrink_0()
                        .text_color(rgb(logo_color)),
                )
            })
            .child(
                h_flex()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .gap(px(4.0))
                    .child(div().flex_shrink_0().child(agent.name.clone()))
                    .when_some(model, |this, model| {
                        this.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(hsla(p.muted))
                                .child(format!("· {model}")),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(modal_icon(ICON_SELECTOR, 14.0, p.muted)),
            );
        Some(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .px(px(12.0))
                .py(px(9.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
                .child(label)
                .child(
                    div()
                        .flex_shrink_0()
                        .on_children_prepainted({
                            // The list takes its trigger's width; widen it leftwards to fit model
                            // names, keeping its right edge on the pill's.
                            let cell = self.agent_select.trigger_bounds.clone();
                            move |bounds: Vec<gpui::Bounds<gpui::Pixels>>, _window, _cx| {
                                cell.set(bounds.first().map(|bounds| {
                                    let width = bounds.size.width.max(px(MENU_MIN_WIDTH));
                                    gpui::Bounds {
                                        origin: gpui::point(
                                            bounds.origin.x + bounds.size.width - width,
                                            bounds.origin.y,
                                        ),
                                        size: gpui::size(width, bounds.size.height),
                                    }
                                }))
                            }
                        })
                        .child(pill),
                )
                .into_any_element(),
        )
    }
}

fn v_flex_gap(gap: f32) -> gpui::Div {
    gpui_component::v_flex().gap(px(gap))
}
