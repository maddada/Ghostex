//! What Usage draws in its takeover (mod.rs has the decisions): the periods down the left, the filters
//! and views along the top, then the Cost or Tokens dashboard or the Limits view, and the model
//! card and prices editor over it.

use gpui::{
    AnimationExt as _, AnyElement, ClickEvent, Context, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, point, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::input::Input;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::UsageWindowRoot;
use super::data::{self, Breakdown, ComputerState, Metric, Period, Phase, Sum, View};
use crate::app::helpers::{
    chrome_agent_icon_color, chrome_color, chrome_ink, titlebar_svg_icon,
    workspace_column_background, workspace_tab_agent_icon_path,
};
use crate::app::window::resources_style::{resource_card_border, resource_card_fill};

const SIDE_WIDTH: f32 = 132.0;
const LEFT_COLUMN: f32 = 272.0;
const CHART_HEIGHT: f32 = 190.0;
const CARD_RADIUS: f32 = 10.0;

/// Usage's colours: the app's ink at the Notifications panel's strengths, and the agents'
/// colours (Claude #d97757, Codex #8cbbe8, picked 2026-09-12 for the usage panel; Antigravity's
/// brand blue as in Settings > Accounts for its logo; Cursor, Copilot and Grok Build in the ink, as
/// their logos are plain white), and Limits' one warm colour for a limit nearly used up. The lines
/// in Cost and Tokens take the colour each computer sends with its agents (`data::Agent::line`).
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub(super) ink: Hsla,
    pub(super) muted: Hsla,
    pub(super) dim: Hsla,
    pub(super) line: Hsla,
    pub(super) card: Hsla,
    pub(super) raised: Hsla,
    selected: Hsla,
    claude: Hsla,
    codex: Hsla,
    antigravity: Hsla,
    pub(super) warm: Hsla,
    /// A counted computer's check in the Computers card.
    good: Hsla,
}

impl Ink {
    fn new() -> Self {
        let ink: Hsla = chrome_ink().into();
        Self {
            ink: ink.opacity(0.94),
            muted: ink.opacity(0.62),
            dim: ink.opacity(0.45),
            line: resource_card_border().into(),
            card: resource_card_fill(),
            raised: ink.opacity(0.06),
            selected: ink.opacity(0.11),
            claude: chrome_color(0xd97757, 0xb85a3a).into(),
            codex: chrome_color(0x8cbbe8, 0x285b8c).into(),
            antigravity: chrome_color(0x749bff, 0x3d62c4).into(),
            warm: chrome_color(0xe2a03f, 0xa8650f).into(),
            good: chrome_color(0x5bbf7a, 0x2f8a4e).into(),
        }
    }

    /// An agent's line, dot and bar colour in Cost and Tokens, as its computer sent it
    /// (`data::Agent::line`); an agent with none takes the muted ink rather than another agent's
    /// colour. Logos keep `agent`.
    fn agent_color(self, agent: &data::Agent) -> Hsla {
        agent
            .line
            .map_or(self.muted, |(dark, light)| chrome_color(dark, light).into())
    }

    /// An agent's or account provider's colour; one Limits' account cards also draw by.
    pub(super) fn agent(self, agent: &str) -> Hsla {
        match agent {
            "codex" => self.codex,
            "antigravity" => self.antigravity,
            "cursor" | "copilot" | "grok" => self.ink,
            _ => self.claude,
        }
    }
}

/// An agent's or account provider's logo (Limits shows Cursor, Copilot, Antigravity and Grok
/// Build accounts too, which drew Claude's logo before 2026-12-04).
pub(super) fn agent_logo(agent: &str) -> &'static str {
    match agent {
        "codex" => "agent-icons/codex.svg",
        "cursor" => "agent-icons/cursor-cli.svg",
        "copilot" => "agent-icons/copilot.svg",
        "antigravity" => "agent-icons/antigravity-cli.svg",
        "grok" => "agent-icons/grok-build.svg",
        _ => "agent-icons/claude.svg",
    }
}

/// An agent's logo in Cost and Tokens: the same logo and colour Limits draws it with for Claude,
/// Codex and Antigravity, and for any other agent the logo and accent its session tabs show (the
/// icon id its computer sent); an icon this app has no logo for leaves the space empty.
fn agent_icon(agent: &data::Agent, size: f32, p: Ink) -> AnyElement {
    let (logo, tint) = match agent.id.as_str() {
        "claude" | "codex" | "antigravity" => (agent_logo(&agent.id), p.agent(&agent.id)),
        _ => match workspace_tab_agent_icon_path(&agent.icon) {
            Some(logo) => (logo, chrome_agent_icon_color(&agent.icon).into()),
            None => return div().size(px(size)).into_any_element(),
        },
    };
    titlebar_svg_icon(logo, size, tint).into_any_element()
}

pub(super) fn label(text: impl Into<SharedString>, size: f32, color: Hsla) -> gpui::Div {
    div()
        .text_size(px(size))
        .text_color(color)
        .child(text.into())
}

fn section_label(text: &'static str, p: Ink) -> gpui::Div {
    div()
        .mt(px(14.0))
        .mb(px(4.0))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(text.to_uppercase())
}

pub(super) fn card(p: Ink) -> gpui::Div {
    v_flex()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(p.line)
        .bg(p.card)
}

/// A segmented control: one button per (label, on, id).
fn segment(
    items: Vec<(&'static str, bool, &'static str)>,
    p: Ink,
    small: bool,
    cx: &mut Context<UsageWindowRoot>,
    on_pick: impl Fn(&mut UsageWindowRoot, usize, &mut Context<UsageWindowRoot>) + Clone + 'static,
) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .rounded(px(7.0))
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(index, (text, on, id))| {
                    let on_pick = on_pick.clone();
                    div()
                        .id(id)
                        .px(px(if small { 8.0 } else { 10.0 }))
                        .py(px(if small { 2.0 } else { 3.0 }))
                        .text_size(px(if small { 11.5 } else { 12.0 }))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if on { p.ink } else { p.muted })
                        .when(on, |this| this.bg(p.selected))
                        .when(!on, |this| this.hover(move |this| this.bg(p.raised)))
                        .cursor_pointer()
                        .child(text)
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                on_pick(this, index, cx)
                            }),
                        )
                }),
        )
        .into_any_element()
}

fn picker_button(
    id: &'static str,
    icon: Option<&'static str>,
    text: String,
    p: Ink,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .flex_shrink_0()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(p.line)
        .bg(p.raised)
        .text_size(px(12.0))
        .text_color(p.ink)
        .cursor_pointer()
        .hover(move |this| this.bg(p.selected))
        .when_some(icon, |this, icon| {
            this.child(titlebar_svg_icon(icon, 12.0, p.muted))
        })
        .child(text)
        .child(titlebar_svg_icon(
            "titlebar/chevron-down.svg",
            12.0,
            p.muted,
        ))
}

impl Render for UsageWindowRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_accounts(cx);
        let p = Ink::new();
        let view = data::build(
            &self.computers,
            &self.chosen_computers,
            &self.hidden_agents,
            self.metric,
        );
        let body = v_flex()
            .id("usage-window-body")
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.0))
            .pt(px(12.0))
            .pb(px(18.0))
            .child(self.render_top(&view, p, cx))
            .child(match self.metric {
                Metric::Limits => self.render_limits(p, cx),
                _ => self.render_dashboard(&view, p, cx),
            });
        // The takeover's column (claude_web/column.rs) already sits below the window's floating
        // header and over the window's own art, so Usage draws no title row or backdrop of its own.
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(workspace_column_background())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    // Limits shows every computer's accounts as they are now, so the periods
                    // and the computer choice (Cost and Tokens filters) are not shown with it.
                    .when(self.metric != Metric::Limits, |this| {
                        this.child(self.render_side(p, cx))
                    })
                    .child(body),
            )
            .children(self.render_menus(p, cx))
            .children(self.render_model_detail(&view, p, cx))
            .children(self.render_prices(&view, p, cx))
    }
}

impl UsageWindowRoot {
    fn render_side(&self, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w(px(SIDE_WIDTH))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(p.line)
            .px(px(8.0))
            .py(px(10.0))
            .gap(px(2.0))
            .children(Period::ALL.into_iter().map(|period| {
                let on = self.period == period;
                div()
                    .id(period.label())
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(7.0))
                    .text_size(px(12.5))
                    .text_color(if on { p.ink } else { p.muted })
                    .when(on, |this| this.bg(p.selected))
                    .when(!on, |this| this.hover(move |this| this.bg(p.raised)))
                    .cursor_pointer()
                    .child(period.label())
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.set_period(period, cx)),
                    )
            }))
            .into_any_element()
    }

    fn render_top(&self, view: &View, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        let computers = if self.chosen_computers.len() == self.computers.len() {
            "All computers".to_string()
        } else if self.chosen_computers.len() == 1 {
            self.computers
                .iter()
                .find(|c| self.chosen_computers.contains(&c.id))
                .map(|c| c.name.clone())
                .unwrap_or_default()
        } else {
            format!("{} computers", self.chosen_computers.len())
        };
        let shown: Vec<&str> = view
            .catalog
            .iter()
            .filter(|agent| !self.hidden_agents.contains(&agent.id))
            .map(|agent| agent.name.as_str())
            .collect();
        // No agent picker until the computers' answers name their agents (the catalog is empty
        // while they are read), so it never says "No agents" for a moment.
        let agents = match shown.len() {
            _ if view.catalog.is_empty() => None,
            0 => Some("No agents".to_string()),
            n if n == view.catalog.len() => Some("All agents".to_string()),
            _ => Some(shown.join(", ")),
        };
        let metric = self.metric;
        h_flex()
            .w_full()
            .gap(px(6.0))
            .when(metric != Metric::Limits, |this| {
                this.child(
                    picker_button(
                        "usage-computers",
                        Some("titlebar/device-desktop.svg"),
                        computers,
                        p,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.computer_menu = !this.computer_menu;
                        this.agent_menu = false;
                        cx.notify();
                    })),
                )
                .when_some(agents, |this, agents| {
                    this.child(picker_button("usage-agents", None, agents, p).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.agent_menu = !this.agent_menu;
                            this.computer_menu = false;
                            cx.notify();
                        }),
                    ))
                })
                .child(
                    div()
                        .ml(px(4.0))
                        .text_size(px(12.0))
                        .text_color(p.muted)
                        .whitespace_nowrap()
                        .child(data::range_label(&view.buckets)),
                )
            })
            .child(div().flex_1())
            .child(segment(
                vec![
                    ("Limits", metric == Metric::Limits, "usage-metric-limits"),
                    ("Cost", metric == Metric::Cost, "usage-metric-cost"),
                    ("Tokens", metric == Metric::Tokens, "usage-metric-tokens"),
                ],
                p,
                false,
                cx,
                |this, index, cx| {
                    let metric = [Metric::Limits, Metric::Cost, Metric::Tokens][index];
                    this.set_metric(metric, cx);
                },
            ))
            .child(
                div()
                    .id("usage-refresh")
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(move |this| this.bg(p.raised))
                    .child(titlebar_svg_icon("titlebar/refresh.svg", 15.0, p.muted))
                    .tooltip(|window, cx| Tooltip::new("Refresh").build(window, cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.metric == Metric::Limits {
                            this.set_metric(Metric::Limits, cx);
                        } else {
                            this.load(true, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    /// The Computers card at the top of Cost and Tokens: the one place each chosen computer's state
    /// shows (a spinner while it is read, its figure once counted, Update or Try again when it can't
    /// be counted), under a first line that sums them up. It folds once all are counted.
    ///
    /// CDXC:AgentProviders 2026-12-05 DECISION:
    /// User picked option C of the Usage loading mockups ("Computers card at the top"): the
    /// Computers list moves to the top and replaces the notes above the figures; its first line says
    /// "Reading <computer>…", "1 of 3 computers counted" or "All 3 computers counted"; grey
    /// placeholders shaped like the figures show until a computer answers; nothing shows twice, so
    /// the computer picker lists no state. Same on the phone (src/usage/CostView.tsx).
    fn render_computers_card(&self, view: &View, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        let metric = self.metric;
        let chosen: Vec<&data::Computer> = self
            .computers
            .iter()
            .filter(|c| self.chosen_computers.contains(&c.id))
            .collect();
        let reading: Vec<&data::Computer> = chosen
            .iter()
            .copied()
            .filter(|c| c.phase() == Phase::Reading)
            .collect();
        let counted = chosen
            .iter()
            .filter(|c| c.phase() == Phase::Counted)
            .count();
        let all_counted = counted == chosen.len();
        let open = self.computers_card_open.unwrap_or(!all_counted);
        let (summary_icon, summary) = match (reading.as_slice(), chosen.as_slice()) {
            ([one], _) => (
                spinner("usage-card-reading", 14.0, p.muted),
                format!("Reading {}…", one.name),
            ),
            ([_, _, ..], _) => (
                spinner("usage-card-reading", 14.0, p.muted),
                format!("Reading {} computers…", reading.len()),
            ),
            ([], [one]) if all_counted => (
                state_icon(Phase::Counted, p),
                format!("{} counted", one.name),
            ),
            ([], _) if all_counted => (
                state_icon(Phase::Counted, p),
                format!("All {} computers counted", chosen.len()),
            ),
            ([], _) => (
                state_icon(Phase::Outdated, p),
                format!("{counted} of {} computers counted", chosen.len()),
            ),
        };
        let now = super::saved::now_ms();
        let rows = chosen.iter().enumerate().map(|(index, computer)| {
            let phase = computer.phase();
            let figure = view
                .computers
                .iter()
                .find(|(id, _)| *id == computer.id)
                .map(|(_, sum)| data::figure(sum.value(metric), metric));
            let partial = matches!(&computer.state, ComputerState::Ready(answer)
                if answer["status"] == "partial");
            let icon = match phase {
                Phase::Reading => spinner(("usage-card-row-spinner", index), 14.0, p.muted),
                other => state_icon(other, p),
            };
            let right: AnyElement = match phase {
                Phase::Counted => label(figure.unwrap_or_default(), 12.5, p.ink)
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
                Phase::Reading => match (&computer.saved, figure) {
                    // Its last saved figure, said to be not the latest.
                    (Some(saved), Some(figure)) => h_flex()
                        .gap(px(6.0))
                        .child(label(data::saved_ago(saved.at_ms, now), 11.0, p.dim))
                        .child(label(figure, 12.5, p.muted))
                        .into_any_element(),
                    _ => label("Reading…", 11.5, p.muted).into_any_element(),
                },
                Phase::Outdated => {
                    let id = computer.id.clone();
                    h_flex()
                        .gap(px(8.0))
                        .child(label("Needs an update", 11.5, p.warm))
                        .when_some(self.update_button(computer), |this, update| {
                            let op = update.op;
                            this.child(
                                button_owned(
                                    ("usage-card-update", index),
                                    update.label,
                                    update.busy,
                                    p,
                                )
                                .when(!update.busy, |this| {
                                    this.on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.update_computer(&id, op, cx)
                                        },
                                    ))
                                }),
                            )
                        })
                        .into_any_element()
                }
                Phase::Failed => {
                    let id = computer.id.clone();
                    let reason = match &computer.state {
                        ComputerState::Failed(error) => error.trim().to_string(),
                        _ => String::new(),
                    };
                    h_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(("usage-card-failed", index))
                                .child(label("Didn't answer", 11.5, p.warm))
                                // The raw reason stays behind a hover, as details.
                                .tooltip(move |window, cx| {
                                    Tooltip::new(reason.clone()).build(window, cx)
                                }),
                        )
                        .child(
                            button_owned(("usage-card-retry", index), "Try again".into(), false, p)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.retry_computer(&id, cx)
                                })),
                        )
                        .into_any_element()
                }
            };
            v_flex()
                .px(px(12.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(p.line)
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .child(div().w(px(14.0)).flex_shrink_0().child(icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(p.ink)
                                .child(computer.name.clone()),
                        )
                        .child(right),
                )
                .when(partial, |this| {
                    this.child(
                        div()
                            .pl(px(22.0))
                            .text_size(px(11.0))
                            .text_color(p.muted)
                            .child("Some records couldn't be read. Its figure may be low."),
                    )
                })
                .into_any_element()
        });
        card(p)
            .w_full()
            .overflow_hidden()
            .child(
                h_flex()
                    .id("usage-computers-card-head")
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .cursor_pointer()
                    .hover(move |this| this.bg(p.raised))
                    .child(div().w(px(14.0)).flex_shrink_0().child(summary_icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child(summary),
                    )
                    .child(titlebar_svg_icon(
                        if open {
                            "titlebar/chevron-up.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        },
                        12.0,
                        p.muted,
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_computers_card(open, cx)
                    })),
            )
            .when(open, |this| this.children(rows))
            .into_any_element()
    }

    fn render_dashboard(&self, view: &View, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        let computers_card = self.render_computers_card(view, p, cx);
        let has_figures = self
            .computers
            .iter()
            .any(|c| self.chosen_computers.contains(&c.id) && c.figures().is_some());
        if !has_figures {
            // Nothing to count yet: grey shapes of the figures while a computer is read; with none
            // left to read (all out of date or not answering), the card alone says why, never $0.
            let reading = self
                .computers
                .iter()
                .any(|c| self.chosen_computers.contains(&c.id) && c.phase() == Phase::Reading);
            return h_flex()
                .mt(px(14.0))
                .w_full()
                .items_start()
                .gap(px(18.0))
                .child(
                    v_flex()
                        .w(px(LEFT_COLUMN))
                        .flex_shrink_0()
                        .child(computers_card)
                        .when(reading, |this| this.child(placeholder_left(p))),
                )
                .when(reading, |this| this.child(placeholder_chart(p)))
                .into_any_element();
        }
        let metric = self.metric;
        let total = view.total.value(metric);
        let mut subtitle = format!(
            "{} session{}",
            view.sessions,
            if view.sessions == 1 { "" } else { "s" }
        );
        if metric == Metric::Cost {
            subtitle.push_str(" · at API prices");
        }
        let unpriced = view.total.unpriced;
        let left = v_flex()
            .w(px(LEFT_COLUMN))
            .flex_shrink_0()
            .child(computers_card)
            .child(
                div()
                    .mt(px(14.0))
                    .text_size(px(28.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.ink)
                    .child(data::figure(total, metric)),
            )
            .child(label(subtitle, 12.0, p.muted))
            .when(view.includes_saved, |this| {
                this.child(
                    label(
                        "Not the latest yet. Saved figures show until every computer is read.",
                        11.5,
                        p.dim,
                    )
                    .mt(px(2.0)),
                )
            })
            .when(metric == Metric::Cost && unpriced > 0.0, |this| {
                this.child(
                    // Wraps inside the column, so all of "Set prices" is on the clickable row.
                    h_flex()
                        .id("usage-unpriced")
                        .w_full()
                        .flex_wrap()
                        .mt(px(2.0))
                        .gap(px(4.0))
                        .text_size(px(11.5))
                        .text_color(p.dim)
                        .cursor_pointer()
                        .child(div().child(format!(
                            "{} of {} tokens have no known price.",
                            data::share(unpriced, view.total.tokens()),
                            data::tokens(view.total.tokens())
                        )))
                        .child(div().text_color(p.muted).underline().child("Set prices"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            let view = this.view();
                            let model = view
                                .models
                                .iter()
                                .find(|m| !m.priced)
                                .map(|m| m.model.clone())
                                .unwrap_or_default();
                            this.open_prices(model, &view, window, cx);
                        })),
                )
            })
            .child(section_label("Agents", p))
            .children(view.agents.iter().map(|(agent, (sum, sessions, _))| {
                let value = sum.value(metric);
                let other = if metric == Metric::Tokens {
                    data::money(sum.cost())
                } else {
                    format!("{} tokens", data::tokens(sum.tokens()))
                };
                row(
                    agent_icon(agent, 15.0, p),
                    agent.name.clone(),
                    format!(
                        "{} · {other} · {sessions} {}",
                        data::share(value, total),
                        if *sessions == 1 {
                            "session"
                        } else {
                            "sessions"
                        }
                    ),
                    data::figure(value, metric),
                    p,
                )
            }));
        let chart = self.render_chart(view, p, cx);
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .mt(px(14.0))
                    .w_full()
                    .items_start()
                    .gap(px(18.0))
                    .child(left)
                    .child(chart),
            )
            .child(render_totals(&view.total, p))
            .child(render_by_type(
                &view.total,
                metric,
                p,
                "Cost by type",
                "Tokens by type",
            ))
            .child(self.render_breakdown(view, p, cx))
            .into_any_element()
    }

    fn render_chart(&self, view: &View, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        let metric = self.metric;
        let title = match (metric, view.hourly) {
            (Metric::Tokens, true) => "Hourly processed tokens",
            (Metric::Tokens, false) => "Daily processed tokens",
            (_, true) => "Hourly cost",
            (_, false) => "Daily cost",
        };
        let series: Vec<(Hsla, Vec<f64>)> = view
            .agents
            .iter()
            .map(|(agent, (_, _, per))| {
                (
                    p.agent_color(agent),
                    per.iter().map(|s| s.value(metric)).collect(),
                )
            })
            .collect();
        let peak = series
            .iter()
            .flat_map(|(_, values)| values.iter().copied())
            .fold(0.0_f64, f64::max);
        let top = nice_ceiling(peak);
        let hovered = self.hovered_bucket.filter(|i| *i < view.buckets.len());
        let slots = view.buckets.len();
        let line = p.line;
        let marker = p.muted;
        // The lines stop at the current hour (or day): later buckets have not happened yet.
        let now_key = chrono::Local::now()
            .format(if view.hourly {
                "%Y-%m-%dT%H"
            } else {
                "%Y-%m-%d"
            })
            .to_string();
        let drawn = view
            .buckets
            .iter()
            .take_while(|bucket| bucket.as_str() <= now_key.as_str())
            .count()
            .max(1);
        let painted: Vec<(Hsla, Vec<f64>)> = series
            .iter()
            .map(|(color, values)| (*color, values.iter().copied().take(drawn).collect()))
            .collect();
        let plot = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let x0 = f32::from(bounds.origin.x);
                let y0 = f32::from(bounds.origin.y);
                for step in 0..4 {
                    let y = y0 + h * step as f32 / 3.0;
                    let mut grid = gpui::PathBuilder::stroke(px(1.0));
                    grid.move_to(point(px(x0), px(y)));
                    grid.line_to(point(px(x0 + w), px(y)));
                    if let Ok(path) = grid.build() {
                        window.paint_path(path, line);
                    }
                }
                if slots == 0 || top <= 0.0 {
                    return;
                }
                let x_at = |i: usize| {
                    if slots == 1 {
                        x0 + w / 2.0
                    } else {
                        x0 + w * i as f32 / (slots - 1) as f32
                    }
                };
                let y_at = |v: f64| y0 + h - (h * (v / top) as f32).clamp(0.0, h);
                if let Some(i) = hovered {
                    let mut mark = gpui::PathBuilder::stroke(px(1.0));
                    mark.move_to(point(px(x_at(i)), px(y0)));
                    mark.line_to(point(px(x_at(i)), px(y0 + h)));
                    if let Ok(path) = mark.build() {
                        window.paint_path(path, marker);
                    }
                }
                for (color, values) in &painted {
                    if values.is_empty() {
                        continue;
                    }
                    let mut area = gpui::PathBuilder::fill();
                    area.move_to(point(px(x_at(0)), px(y0 + h)));
                    for (i, v) in values.iter().enumerate() {
                        area.line_to(point(px(x_at(i)), px(y_at(*v))));
                    }
                    area.line_to(point(px(x_at(values.len() - 1)), px(y0 + h)));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(path, color.opacity(0.10));
                    }
                    let mut stroke = gpui::PathBuilder::stroke(px(2.0));
                    for (i, v) in values.iter().enumerate() {
                        let at = point(px(x_at(i)), px(y_at(*v)));
                        if i == 0 {
                            stroke.move_to(at);
                        } else {
                            stroke.line_to(at);
                        }
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, *color);
                    }
                }
            },
        )
        .size_full();
        // Invisible columns over the plot: hovering one shows its bucket's figures.
        let hover_columns = h_flex().absolute().inset_0().children((0..slots).map(|i| {
            div()
                .id(("usage-chart-slot", i))
                .flex_1()
                .h_full()
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hovered_bucket = Some(i);
                    } else if this.hovered_bucket == Some(i) {
                        this.hovered_bucket = None;
                    }
                    cx.notify();
                }))
        }));
        let readout = hovered.map(|i| {
            let mut total = 0.0;
            let mut lines: Vec<AnyElement> = view
                .agents
                .iter()
                .map(|(agent, (_, _, per))| {
                    let value = per.get(i).map(|s| s.value(metric)).unwrap_or(0.0);
                    total += value;
                    h_flex()
                        .gap(px(6.0))
                        .child(div().size(px(7.0)).rounded_full().bg(p.agent_color(agent)))
                        .child(label(agent.name.clone(), 11.5, p.muted))
                        .child(div().flex_1())
                        .child(label(data::figure(value, metric), 11.5, p.ink))
                        .into_any_element()
                })
                .collect();
            lines.push(
                h_flex()
                    .gap(px(6.0))
                    .child(label("Total", 11.5, p.muted))
                    .child(div().flex_1())
                    .child(
                        label(data::figure(total, metric), 11.5, p.ink)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .into_any_element(),
            );
            v_flex()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .w(px(170.0))
                .gap(px(2.0))
                .p(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(p.line)
                .bg(gpui::Hsla::from(chrome_color(0x17181b, 0xffffff)))
                .child(
                    label(data::bucket_label(&view.buckets[i]), 11.5, p.ink)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .children(lines)
        });
        let ticks: Vec<AnyElement> = (0..4)
            .rev()
            .map(|step| {
                label(data::figure(top * step as f64 / 3.0, metric), 10.5, p.dim).into_any_element()
            })
            .collect();
        let axis = |i: usize| {
            view.buckets
                .get(i)
                .map(|b| data::bucket_label(b))
                .unwrap_or_default()
        };
        card(p)
            .flex_1()
            .min_w_0()
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(8.0))
            .child(
                h_flex()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child(title),
                    )
                    .children(view.agents.iter().map(|(agent, _)| {
                        h_flex()
                            .gap(px(5.0))
                            .child(div().size(px(8.0)).rounded_full().bg(p.agent_color(agent)))
                            .child(label(agent.name.clone(), 11.5, p.muted))
                    })),
            )
            .child(
                h_flex()
                    .mt(px(8.0))
                    .h(px(CHART_HEIGHT))
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .h_full()
                            .w(px(44.0))
                            .flex_shrink_0()
                            .justify_between()
                            .items_end()
                            .children(ticks),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(plot)
                            .child(hover_columns)
                            .children(readout),
                    ),
            )
            .child(
                h_flex()
                    .mt(px(4.0))
                    .ml(px(52.0))
                    .justify_between()
                    .text_size(px(10.5))
                    .text_color(p.dim)
                    .child(axis(0))
                    .child(axis(slots / 2))
                    .child(axis(slots.saturating_sub(1))),
            )
            .into_any_element()
    }

    fn render_breakdown(&self, view: &View, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        let metric = self.metric;
        let breakdown = self.breakdown;
        let total = view.total.value(metric);
        let header = |cells: Vec<(&'static str, bool)>| {
            h_flex()
                .py(px(4.0))
                .border_b_1()
                .border_color(p.line)
                .text_size(px(11.0))
                .text_color(p.muted)
                .children(
                    cells
                        .into_iter()
                        .map(|(text, right)| cell(right, text.to_string())),
                )
        };
        let rows: Vec<AnyElement> = match breakdown {
            Breakdown::Model => {
                let mut rows = vec![
                    header(vec![
                        ("#", false),
                        ("Model", false),
                        ("Cost", true),
                        ("Share", true),
                        ("Tokens", true),
                    ])
                    .into_any_element(),
                ];
                rows.extend(view.models.iter().enumerate().map(|(index, model)| {
                    let value = model.sum.value(metric);
                    let fraction = if total > 0.0 {
                        (value / total) as f32
                    } else {
                        0.0
                    };
                    let color = p.agent_color(&model.agent);
                    let key = (model.agent.id.clone(), model.model.clone());
                    let priced = model.priced || model.sum.cost() > 0.0;
                    h_flex()
                        .id(("usage-model-row", index))
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(p.line)
                        .text_size(px(12.5))
                        .text_color(p.ink)
                        .cursor_pointer()
                        .hover(move |this| this.bg(p.raised))
                        .child(cell(false, format!("{}", index + 1)).text_color(p.muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(agent_icon(&model.agent, 13.0, p))
                                    .child(div().truncate().child(model.model.clone())),
                            ),
                        )
                        .child(
                            cell(
                                true,
                                if priced {
                                    data::money(model.sum.cost())
                                } else {
                                    "Unpriced".into()
                                },
                            )
                            .when(!priced, |this| this.text_color(p.muted)),
                        )
                        .child(
                            div().w(px(110.0)).flex_shrink_0().child(
                                h_flex()
                                    .justify_end()
                                    .gap(px(6.0))
                                    .child(data::share(value, total))
                                    .child(
                                        div().w(px(44.0)).h(px(4.0)).rounded(px(2.0)).child(
                                            div()
                                                .h_full()
                                                .w(relative(fraction.clamp(0.0, 1.0)))
                                                .rounded(px(2.0))
                                                .bg(color),
                                        ),
                                    ),
                            ),
                        )
                        .child(cell(true, data::tokens(model.sum.tokens())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.model_detail = Some(key.clone());
                            cx.notify();
                        }))
                        .into_any_element()
                }));
                rows
            }
            Breakdown::Day => {
                let agents: Vec<&data::Agent> = view.agents.iter().map(|(a, _)| a).collect();
                let mut cells: Vec<AnyElement> = vec![
                    cell(
                        false,
                        if view.hourly {
                            "Hour".into()
                        } else {
                            "Day".into()
                        },
                    )
                    .into_any_element(),
                ];
                for agent in &agents {
                    cells.push(cell(true, agent.name.clone()).into_any_element());
                }
                // The other figure beside the total: tokens on the Cost view, cost on the Tokens view.
                let tokens_view = metric == Metric::Tokens;
                cells.push(cell(true, "Total".into()).into_any_element());
                cells.push(
                    cell(true, if tokens_view { "Cost" } else { "Tokens" }.into())
                        .into_any_element(),
                );
                let mut rows = vec![
                    h_flex()
                        .py(px(4.0))
                        .border_b_1()
                        .border_color(p.line)
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .children(cells)
                        .into_any_element(),
                ];
                rows.extend(view.days.iter().map(|(bucket, by_agent)| {
                    let mut all = Sum::default();
                    let mut cells: Vec<AnyElement> =
                        vec![cell(false, data::bucket_label(bucket)).into_any_element()];
                    for agent in &agents {
                        let sum = by_agent.get(&agent.id).copied().unwrap_or_default();
                        all.add(&sum);
                        cells.push(
                            cell(true, data::figure(sum.value(metric), metric)).into_any_element(),
                        );
                    }
                    cells.push(
                        cell(true, data::figure(all.value(metric), metric)).into_any_element(),
                    );
                    cells.push(
                        cell(
                            true,
                            if tokens_view {
                                data::money(all.cost())
                            } else {
                                data::tokens(all.tokens())
                            },
                        )
                        .into_any_element(),
                    );
                    h_flex()
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(p.line)
                        .text_size(px(12.5))
                        .text_color(p.ink)
                        .children(cells)
                        .into_any_element()
                }));
                rows
            }
            Breakdown::Computer => {
                let mut rows = vec![
                    header(vec![
                        ("Computer", false),
                        ("Cost", true),
                        ("Share", true),
                        ("Tokens", true),
                    ])
                    .into_any_element(),
                ];
                rows.extend(view.computers.iter().map(|(id, sum)| {
                    let name = self
                        .computers
                        .iter()
                        .find(|c| &c.id == id)
                        .map(|c| c.name.clone())
                        .unwrap_or_default();
                    h_flex()
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(p.line)
                        .text_size(px(12.5))
                        .text_color(p.ink)
                        .child(cell(false, name))
                        .child(cell(true, data::money(sum.cost())))
                        .child(cell(true, data::share(sum.value(metric), total)))
                        .child(cell(true, data::tokens(sum.tokens())))
                        .into_any_element()
                }));
                rows
            }
        };
        let empty = rows.len() <= 1;
        v_flex()
            .mt(px(16.0))
            .child(
                h_flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child("Breakdown"),
                    )
                    .child(segment(
                        vec![
                            (
                                "Model",
                                breakdown == Breakdown::Model,
                                "usage-breakdown-model",
                            ),
                            (
                                if view.hourly { "Hour" } else { "Day" },
                                breakdown == Breakdown::Day,
                                "usage-breakdown-day",
                            ),
                            (
                                "Computer",
                                breakdown == Breakdown::Computer,
                                "usage-breakdown-computer",
                            ),
                        ],
                        p,
                        true,
                        cx,
                        |this, index, cx| {
                            this.breakdown =
                                [Breakdown::Model, Breakdown::Day, Breakdown::Computer][index];
                            cx.notify();
                        },
                    )),
            )
            .child(v_flex().mt(px(6.0)).children(rows))
            .when(empty, |this| {
                this.child(
                    div()
                        .py(px(14.0))
                        .text_size(px(12.5))
                        .text_color(p.muted)
                        .child("No activity in this window."),
                )
            })
            .into_any_element()
    }

    fn render_menus(&self, p: Ink, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut menus = Vec::new();
        let menu = |left: f32| {
            v_flex()
                .absolute()
                .top(px(44.0))
                .left(px(SIDE_WIDTH + 16.0 + left))
                .w(px(240.0))
                .p(px(4.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(p.line)
                .bg(gpui::Hsla::from(chrome_color(0x1b1c1f, 0xffffff)))
                .shadow_lg()
        };
        let menu_row = |id: gpui::ElementId, on: bool, text: String, sub: Option<String>| {
            h_flex()
                .id(id)
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(7.0))
                .text_size(px(12.5))
                .text_color(p.ink)
                .cursor_pointer()
                .hover(move |this| this.bg(p.raised))
                .child(div().w(px(14.0)).flex_shrink_0().when(on, |this| {
                    this.child(titlebar_svg_icon("titlebar/check.svg", 13.0, p.ink))
                }))
                .child(div().flex_1().truncate().child(text))
                .when_some(sub, |this, sub| this.child(label(sub, 11.0, p.muted)))
        };
        if self.computer_menu {
            let all = self.chosen_computers.len() == self.computers.len();
            let mut rows: Vec<AnyElement> = vec![
                menu_row("usage-menu-all".into(), all, "All computers".into(), None)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.choose_all_computers(cx)),
                    )
                    .into_any_element(),
            ];
            // Only the names: each computer's state shows once, in the Computers card.
            for (index, computer) in self.computers.iter().enumerate() {
                let id = computer.id.clone();
                rows.push(
                    menu_row(
                        ("usage-menu-computer", index).into(),
                        self.chosen_computers.contains(&computer.id),
                        computer.name.clone(),
                        None,
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_computer(&id, cx)
                        }),
                    )
                    .into_any_element(),
                );
            }
            menus.push(menu(0.0).children(rows).into_any_element());
        }
        if self.agent_menu {
            let rows: Vec<AnyElement> = data::agents(&self.computers)
                .into_iter()
                .map(|agent| {
                    let id = agent.id.clone();
                    menu_row(
                        SharedString::from(format!("usage-menu-agent-{id}")).into(),
                        !self.hidden_agents.contains(&id),
                        agent.name,
                        None,
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_agent(&id, cx)),
                    )
                    .into_any_element()
                })
                .collect();
            menus.push(menu(150.0).children(rows).into_any_element());
        }
        if !menus.is_empty() {
            // A click anywhere else closes the menu.
            menus.insert(
                0,
                div()
                    .id("usage-menu-backdrop")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.computer_menu = false;
                        this.agent_menu = false;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        menus
    }

    fn render_model_detail(
        &self,
        view: &View,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (agent, model) = self.model_detail.clone()?;
        let row = view
            .models
            .iter()
            .find(|m| m.agent.id == agent && m.model == model)?
            .clone();
        let agent = &row.agent;
        let sum = row.sum;
        let cost_total = view.total.cost();
        let per_million = if sum.tokens() > 0.0 {
            sum.cost() / sum.tokens() * 1_000_000.0
        } else {
            0.0
        };
        let tiles = [
            ("Cost", data::money(sum.cost())),
            ("Tokens", data::tokens(sum.tokens())),
            ("Per 1M tokens", data::money(per_million)),
            (
                "Cache hit",
                format!("{}%", (sum.cache_hit() * 100.0).round() as u64),
            ),
        ];
        let peak = row
            .per_bucket
            .iter()
            .map(|s| s.value(self.metric))
            .fold(0.0_f64, f64::max);
        let color = p.agent_color(agent);
        let bars = h_flex()
            .mt(px(10.0))
            .h(px(70.0))
            .items_end()
            .gap(px(2.0))
            .border_b_1()
            .border_color(p.line)
            .children(row.per_bucket.iter().map(|s| {
                let v = s.value(self.metric);
                div()
                    .flex_1()
                    .min_w_0()
                    .h(relative(if peak > 0.0 && v > 0.0 {
                        ((v / peak) as f32).max(0.03)
                    } else {
                        0.0
                    }))
                    .rounded_t(px(1.5))
                    .bg(color.opacity(0.75))
            }));
        let own = view.own_prices.contains_key(&model.to_ascii_lowercase());
        let model_for_prices = model.clone();
        let panel = card(p)
            .w(px(440.0))
            .px(px(16.0))
            .py(px(14.0))
            .bg(gpui::Hsla::from(chrome_color(0x17181b, 0xffffff)))
            .shadow_lg()
            .child(
                h_flex()
                    .gap(px(7.0))
                    .child(agent_icon(agent, 15.0, p))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child(model.clone()),
                    )
                    .child(div().flex_1())
                    .child(close_button("usage-model-close", p, cx, |this, cx| {
                        this.model_detail = None;
                        cx.notify();
                    })),
            )
            .child(label(
                format!(
                    "{} · {} of cost · {} sessions",
                    agent.name,
                    data::share(sum.cost(), cost_total),
                    row.sessions
                ),
                11.5,
                p.muted,
            ))
            .child(
                h_flex()
                    .mt(px(10.0))
                    .gap(px(8.0))
                    .children(tiles.into_iter().map(|(title, value)| {
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(9.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(p.line)
                            .child(label(title, 11.0, p.muted))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.ink)
                                    .child(value),
                            )
                    })),
            )
            .child(bars)
            .child(render_by_type(
                &sum,
                Metric::Cost,
                p,
                "Cost by type",
                "Cost by type",
            ))
            .child(render_by_type(
                &sum,
                Metric::Tokens,
                p,
                "Tokens by type",
                "Tokens by type",
            ))
            .child(
                h_flex()
                    .mt(px(12.0))
                    .gap(px(8.0))
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child(if sum.unpriced > 0.0 {
                        format!("{} tokens have no known price", data::tokens(sum.unpriced))
                    } else if own {
                        "Priced with your own prices".to_string()
                    } else if view.list_prices.contains_key(&model) {
                        "Priced at the public API list".to_string()
                    } else if sum.cost() == 0.0 {
                        // A model the list lacks whose agent recorded a real 0 (only Empryo's
                        // local models count a 0 as free, usage_summary.rs).
                        "Free, as the agent recorded it".to_string()
                    } else {
                        // A model the list lacks, priced with the cost its agent recorded.
                        "Priced at the cost the agent recorded".to_string()
                    })
                    .child(div().flex_1())
                    .child(
                        button("usage-model-set-price", "Set price", false, p).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let view = this.view();
                                this.open_prices(model_for_prices.clone(), &view, window, cx);
                            }),
                        ),
                    ),
            );
        Some(overlay("usage-model-overlay", panel, cx, |this, cx| {
            this.model_detail = None;
            cx.notify();
        }))
    }

    fn render_prices(&self, view: &View, p: Ink, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.prices.as_ref()?;
        let selected = editor.model.clone();
        let models: Vec<(String, bool)> = {
            let mut list: Vec<(String, bool)> = view
                .models
                .iter()
                .map(|m| (m.model.clone(), m.priced || m.sum.cost() > 0.0))
                .collect();
            for model in view.own_prices.keys() {
                if !list.iter().any(|(m, _)| m.eq_ignore_ascii_case(model)) {
                    list.push((model.clone(), true));
                }
            }
            if !selected.is_empty() && !list.iter().any(|(m, _)| *m == selected) {
                list.push((selected.clone(), false));
            }
            list
        };
        let price_text = |model: &str| -> [String; 3] {
            let own = view.own_prices.get(&model.to_ascii_lowercase());
            let list = view.list_prices.get(model);
            match own.or(list) {
                Some(price) => {
                    if own.is_none() {
                        return ["Automatic".into(), String::new(), String::new()];
                    }
                    let f = |k: &str| {
                        price[k]
                            .as_f64()
                            .map(|v| format!("{v:.2}"))
                            .unwrap_or_default()
                    };
                    [f("input"), f("output"), f("cacheRead")]
                }
                None => ["No price".into(), String::new(), String::new()],
            }
        };
        let table_cell = |text: String, w: f32| {
            div()
                .w(px(w))
                .flex_shrink_0()
                .text_size(px(12.0))
                .whitespace_nowrap()
                .child(text)
        };
        let header = h_flex()
            .py(px(3.0))
            .border_b_1()
            .border_color(p.line)
            .text_color(p.muted)
            .child(div().flex_1().text_size(px(10.5)).child("Model"))
            .child(table_cell("Input".into(), 70.0).text_size(px(10.5)))
            .child(table_cell("Output".into(), 70.0).text_size(px(10.5)))
            .child(table_cell("Cache read".into(), 74.0).text_size(px(10.5)));
        let rows: Vec<AnyElement> = models
            .into_iter()
            .enumerate()
            .map(|(index, (model, _priced))| {
                let [input, output, cache] = price_text(&model);
                let on = model == selected;
                let pick = model.clone();
                let automatic = input == "Automatic" || input == "No price";
                h_flex()
                    .id(("usage-price-row", index))
                    .py(px(5.0))
                    .px(px(4.0))
                    .rounded(px(6.0))
                    .border_b_1()
                    .border_color(p.line)
                    .text_color(p.ink)
                    .when(on, |this| this.bg(p.selected))
                    .cursor_pointer()
                    .hover(move |this| this.bg(p.raised))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .child(model),
                    )
                    .child(table_cell(input, 70.0).when(automatic, |this| this.text_color(p.muted)))
                    .child(table_cell(output, 70.0))
                    .child(table_cell(cache, 74.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let view = this.view();
                        this.open_prices(pick.clone(), &view, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let field = |index: usize, title: &'static str| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(label(title, 11.0, p.muted))
                .child(
                    div()
                        .h(px(28.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.raised)
                        .child(
                            Input::new(&editor.fields[index])
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .w_full()
                                .text_size(px(12.5)),
                        ),
                )
        };
        let has_own = view.own_prices.contains_key(&selected.to_ascii_lowercase());
        let unpriced = view.total.unpriced;
        let panel = card(p)
            .w(px(520.0))
            .px(px(16.0))
            .py(px(14.0))
            .bg(gpui::Hsla::from(chrome_color(0x17181b, 0xffffff)))
            .shadow_lg()
            .child(
                h_flex()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child("Model prices"),
                    )
                    .child(div().flex_1())
                    .child(label("$ per 1M tokens", 11.5, p.muted))
                    .child(div().w(px(8.0)))
                    .child(close_button("usage-prices-close", p, cx, |this, cx| {
                        this.prices = None;
                        cx.notify();
                    })),
            )
            .child(v_flex().mt(px(8.0)).child(header).children(rows))
            .child(
                div()
                    .mt(px(12.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink)
                    .child(if selected.is_empty() {
                        "Pick a model above".to_string()
                    } else {
                        selected.clone()
                    }),
            )
            .child(
                h_flex()
                    .mt(px(6.0))
                    .gap(px(8.0))
                    .child(field(0, "Input"))
                    .child(field(1, "Output"))
                    .child(field(2, "Cache read"))
                    .child(field(3, "Cache write")),
            )
            .when_some(editor.error.clone(), |this, error| {
                this.child(
                    div()
                        .mt(px(6.0))
                        .text_size(px(11.5))
                        .text_color(gpui::Hsla::from(chrome_color(0xf07171, 0xc0392b)))
                        .child(error),
                )
            })
            .child(
                h_flex()
                    .mt(px(12.0))
                    .gap(px(8.0))
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child(if unpriced > 0.0 {
                        format!("{} tokens have no known price", data::tokens(unpriced))
                    } else {
                        "Every model has a price".to_string()
                    })
                    .child(div().flex_1())
                    .when(has_own, |this| {
                        this.child(
                            button("usage-prices-automatic", "Automatic", false, p).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.save_prices(true, cx)
                                }),
                            ),
                        )
                    })
                    .child(
                        button(
                            "usage-prices-save",
                            if editor.saving { "Saving…" } else { "Save" },
                            true,
                            p,
                        )
                        .when(
                            !selected.is_empty() && !editor.saving,
                            |this| {
                                this.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.save_prices(false, cx)
                                }))
                            },
                        ),
                    ),
            );
        Some(overlay("usage-prices-overlay", panel, cx, |this, cx| {
            this.prices = None;
            cx.notify();
        }))
    }

    /// The numbers as drawn now (handlers need them too).
    pub(super) fn view(&self) -> View {
        data::build(
            &self.computers,
            &self.chosen_computers,
            &self.hidden_agents,
            self.metric,
        )
    }
}

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn cell(right: bool, text: String) -> gpui::Div {
    let base = if right {
        div().w(px(90.0)).flex_shrink_0().flex().justify_end()
    } else if text.len() <= 3 && text.chars().all(|c| c.is_ascii_digit() || c == '#') {
        div().w(px(28.0)).flex_shrink_0()
    } else {
        div().flex_1().min_w_0().truncate()
    };
    base.whitespace_nowrap().child(text)
}

fn row(icon: AnyElement, name: String, sub: String, value: String, p: Ink) -> AnyElement {
    h_flex()
        .w_full()
        .gap(px(8.0))
        .py(px(6.0))
        .border_t_1()
        .border_color(p.line)
        .child(icon)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.ink)
                        .child(name),
                )
                .child(div().text_size(px(11.0)).text_color(p.muted).child(sub)),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .text_color(p.ink)
                .child(value),
        )
        .into_any_element()
}

fn render_totals(total: &Sum, p: Ink) -> AnyElement {
    let cells = [
        ("Processed tokens", data::tokens(total.tokens())),
        ("Cached input", data::tokens(total.cache_read)),
        (
            "Uncached input",
            data::tokens(total.input + total.cache_write),
        ),
        ("Output", data::tokens(total.output)),
        ("Cache savings", data::money(total.savings)),
    ];
    card(p)
        .mt(px(14.0))
        .child(
            h_flex().children(
                cells
                    .into_iter()
                    .enumerate()
                    .map(|(index, (title, value))| {
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(8.0))
                            .when(index > 0, |this| this.border_l_1().border_color(p.line))
                            .child(label(title, 11.0, p.muted).whitespace_nowrap())
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.ink)
                                    .child(value),
                            )
                    }),
            ),
        )
        .into_any_element()
}

/// The thin bar split by type, with its legend.
fn render_by_type(
    sum: &Sum,
    metric: Metric,
    p: Ink,
    cost_title: &'static str,
    tokens_title: &'static str,
) -> AnyElement {
    let parts = sum.by_type();
    let values: Vec<f64> = parts
        .iter()
        .map(|(_, cost, tokens)| {
            if metric == Metric::Tokens {
                *tokens
            } else {
                *cost
            }
        })
        .collect();
    let whole: f64 = values.iter().sum();
    let shades = [p.ink, p.muted, p.dim, p.ink.opacity(0.16)];
    v_flex()
        .mt(px(12.0))
        .child(
            div()
                .mb(px(5.0))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(
                    if metric == Metric::Tokens {
                        tokens_title
                    } else {
                        cost_title
                    }
                    .to_uppercase(),
                ),
        )
        .child(
            h_flex()
                .h(px(6.0))
                .w_full()
                .gap(px(2.0))
                .rounded(px(3.0))
                .overflow_hidden()
                .bg(p.raised)
                .children(values.iter().enumerate().filter(|(_, v)| **v > 0.0).map(
                    |(index, value)| {
                        div()
                            .h_full()
                            .w(relative((value / whole.max(f64::MIN_POSITIVE)) as f32))
                            .bg(shades[index])
                    },
                )),
        )
        .child(h_flex().mt(px(5.0)).gap(px(14.0)).flex_wrap().children(
            parts.iter().enumerate().map(|(index, (name, _, _))| {
                h_flex()
                    .gap(px(5.0))
                    .child(div().size(px(7.0)).rounded(px(2.0)).bg(shades[index]))
                    .child(label(
                        format!("{name} {}", data::share(values[index], whole)),
                        11.0,
                        p.muted,
                    ))
            }),
        ))
        .into_any_element()
}

fn button(
    id: &'static str,
    text: &'static str,
    primary: bool,
    p: Ink,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(11.0))
        .py(px(4.0))
        .rounded(px(7.0))
        .text_size(px(12.5))
        .cursor_pointer()
        .when(primary, |this| {
            this.bg(p.ink)
                .text_color(gpui::Hsla::from(chrome_color(0x17181b, 0xffffff)))
        })
        .when(!primary, |this| {
            this.bg(p.raised)
                .border_1()
                .border_color(p.line)
                .text_color(p.ink)
                .hover(move |this| this.bg(p.selected))
        })
        .child(text)
}

fn close_button(
    id: &'static str,
    p: Ink,
    cx: &mut Context<UsageWindowRoot>,
    on_close: impl Fn(&mut UsageWindowRoot, &mut Context<UsageWindowRoot>) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(move |this| this.bg(p.raised))
        .child(titlebar_svg_icon("titlebar/x.svg", 14.0, p.muted))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_close(this, cx)))
        .into_any_element()
}

/// A dimmed layer over the window with `panel` in its middle; a click on the layer closes it.
fn overlay(
    id: &'static str,
    panel: gpui::Div,
    cx: &mut Context<UsageWindowRoot>,
    on_close: impl Fn(&mut UsageWindowRoot, &mut Context<UsageWindowRoot>) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().opacity(0.35))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_close(this, cx)))
        .child(
            div()
                .id("usage-overlay-panel")
                // A click inside the panel stays there.
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(panel),
        )
        .into_any_element()
}

/// The turning loader a computer that is being read shows.
fn spinner(id: impl Into<gpui::ElementId>, size: f32, color: Hsla) -> AnyElement {
    gpui::svg()
        .path("titlebar/loader2.svg")
        .flex_shrink_0()
        .size(px(size))
        .text_color(color)
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_millis(900))
                .repeat()
                .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
            |svg, delta| {
                svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// A counted computer's check, an outdated one's warning, a silent one's cross.
fn state_icon(phase: Phase, p: Ink) -> AnyElement {
    let (icon, color) = match phase {
        Phase::Counted => ("titlebar/check.svg", p.good),
        Phase::Outdated => ("titlebar/alert-circle.svg", p.warm),
        _ => ("titlebar/x.svg", p.muted),
    };
    titlebar_svg_icon(icon, 14.0, color).into_any_element()
}

/// A small row button whose label is worked out at draw time (Update, Check for updates).
fn button_owned(
    id: impl Into<gpui::ElementId>,
    text: String,
    busy: bool,
    p: Ink,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(9.0))
        .py(px(3.0))
        .rounded(px(7.0))
        .text_size(px(12.0))
        .bg(p.raised)
        .border_1()
        .border_color(p.line)
        .text_color(if busy { p.muted } else { p.ink })
        .when(!busy, |this| {
            this.cursor_pointer().hover(move |this| this.bg(p.selected))
        })
        .child(text)
}

/// A grey block where a figure will be.
fn placeholder(width: gpui::DefiniteLength, height: f32, p: Ink) -> gpui::Div {
    div().w(width).h(px(height)).rounded(px(5.0)).bg(p.raised)
}

/// The total, its line and the Agents list, as grey shapes until a computer answers.
fn placeholder_left(p: Ink) -> AnyElement {
    v_flex()
        .mt(px(16.0))
        .gap(px(8.0))
        .child(placeholder(px(130.0).into(), 28.0, p))
        .child(placeholder(px(150.0).into(), 11.0, p))
        .child(
            div()
                .mt(px(10.0))
                .child(placeholder(px(60.0).into(), 9.0, p)),
        )
        .child(card(p).children((0..3).map(|index| {
            h_flex()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(10.0))
                .when(index > 0, |this| this.border_t_1().border_color(p.line))
                .child(placeholder(px(16.0).into(), 16.0, p))
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(6.0))
                        .child(placeholder(relative(0.45), 10.0, p))
                        .child(placeholder(relative(0.8), 8.0, p)),
                )
                .child(placeholder(px(44.0).into(), 12.0, p))
        })))
        .into_any_element()
}

/// The chart until a computer answers: a skeleton laid out as `render_chart` draws it (title and
/// legend, the axis figures, the gridlines, two soft lines over their area and the dates), in the
/// placeholders' grey.
///
/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User, of the flat grey box that stood for the chart while Usage loads ("looks good" with one change): it should be a skeleton of the real chart, shaped like the loaded one: faint title and legend dots, the y-axis label stubs and gridlines, a couple of soft placeholder lines and area in the chart body, and the x-axis date stubs, all in the same muted placeholder colour. The phone's chart placeholder (src/usage/CostView.tsx `ChartSkeleton`) matches.
fn placeholder_chart(p: Ink) -> AnyElement {
    let (line, grey) = (p.line, p.raised);
    let plot = gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            for step in 0..4 {
                let y = y0 + h * step as f32 / 3.0;
                let mut grid = gpui::PathBuilder::stroke(px(1.0));
                grid.move_to(point(px(x0), px(y)));
                grid.line_to(point(px(x0 + w), px(y)));
                if let Ok(path) = grid.build() {
                    window.paint_path(path, line);
                }
            }
            for shape in SKELETON_LINES {
                let at = |i: usize| {
                    point(
                        px(x0 + w * i as f32 / (SKELETON_POINTS - 1) as f32),
                        px(y0 + h * (1.0 - skeleton_height(shape, i))),
                    )
                };
                let mut area = gpui::PathBuilder::fill();
                area.move_to(point(px(x0), px(y0 + h)));
                for i in 0..SKELETON_POINTS {
                    area.line_to(at(i));
                }
                area.line_to(point(px(x0 + w), px(y0 + h)));
                area.close();
                if let Ok(path) = area.build() {
                    window.paint_path(path, grey);
                }
                let mut stroke = gpui::PathBuilder::stroke(px(2.0));
                stroke.move_to(at(0));
                for i in 1..SKELETON_POINTS {
                    stroke.line_to(at(i));
                }
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, line);
                }
            }
        },
    )
    .size_full();
    card(p)
        .flex_1()
        .min_w_0()
        .px(px(12.0))
        .pt(px(10.0))
        .pb(px(8.0))
        .child(
            h_flex()
                .h(px(17.0))
                .items_center()
                .gap(px(12.0))
                .child(placeholder(px(64.0).into(), 11.0, p))
                .children([40.0, 36.0, 52.0].map(|width| {
                    h_flex()
                        .gap(px(5.0))
                        .child(div().size(px(8.0)).rounded_full().bg(grey))
                        .child(placeholder(px(width).into(), 9.0, p))
                })),
        )
        .child(
            h_flex()
                .mt(px(8.0))
                .h(px(CHART_HEIGHT))
                .gap(px(8.0))
                .child(
                    v_flex()
                        .h_full()
                        .w(px(44.0))
                        .flex_shrink_0()
                        .justify_between()
                        .items_end()
                        .children((0..4).map(|_| placeholder(px(28.0).into(), 8.0, p))),
                )
                .child(div().flex_1().min_w_0().h_full().child(plot)),
        )
        .child(
            h_flex()
                .mt(px(6.0))
                .ml(px(52.0))
                .justify_between()
                .children((0..3).map(|_| placeholder(px(34.0).into(), 8.0, p))),
        )
        .into_any_element()
}

/// The chart skeleton's two lines: (base height, how far it swings, how fast), each a share of
/// the plot's height across `SKELETON_POINTS` points.
const SKELETON_LINES: [(f32, f32, f32); 2] = [(0.58, 0.12, 0.55), (0.28, 0.07, 0.8)];
const SKELETON_POINTS: usize = 24;

fn skeleton_height((base, swing, pace): (f32, f32, f32), i: usize) -> f32 {
    let x = i as f32;
    base + swing * (x * pace).sin() + swing * 0.5 * (x * pace * 2.3 + 1.0).sin()
}

/// A round top for the chart's axis: 1, 2 or 5 times a power of ten at or above `value`.
fn nice_ceiling(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let power = 10f64.powf(value.log10().floor());
    // Each a multiple of 3 at its scale, so the axis's three steps are round figures too.
    for step in [1.5, 3.0, 4.5, 6.0, 7.5, 9.0] {
        if power * step >= value {
            return power * step;
        }
    }
    power * 15.0
}
