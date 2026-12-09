//! Screen 1, Pick your agent: four big cards, the More agents card under them (every other agent
//! Ghostex supports, model.rs `more_agents_from_hud_answer`), Next.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "If the picked agent isn't installed, Next installs it automatically. Show a loading screen that says 'Setting your agents up' while that runs." And, of the Discord report where Codex picked in onboarding never became the default: "After onboarding, the picked agent must be the default, be on, and a chat must open." Next saves the pick as `defaultPromptAgentId` and turns the agent on for new chats before anything else (setting_up.rs); Finish remembers it as the agent new chats start with (app/onboarding_modal_lifecycle.rs). Supersedes CDXC:Onboarding 2026-11-21 (Q4369), which saved whichever installed agent the old Agents step showed.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{ModalButtonTone, ModalPalette, bind_press, hsla, modal_icon};
use super::model::{AgentFace, MoreAgent, OFFERED_AGENTS, OfferedAgent, offered_agent};
use super::{GpuiOnboardingWindow, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

const CHEVRON_RIGHT: &str = "modals/settings/chevron-right.svg";
/// Cards per row in the More agents list.
const MORE_COLUMNS: usize = 4;
/// How many logos the More agents card stacks before its label.
const MORE_LOGO_STACK: usize = 5;

impl GpuiOnboardingWindow {
    /// The first installed agent becomes the pick when the stored default is not installed, until
    /// the user picks a card themselves.
    pub(super) fn pick_installed_when_untouched(&mut self) {
        if self.picked_by_user {
            return;
        }
        if self
            .agent(&self.picked)
            .is_some_and(|agent| agent.installed)
        {
            return;
        }
        if let Some(installed) = OFFERED_AGENTS.iter().find(|offered| {
            self.agent(offered.agent_id)
                .is_some_and(|agent| agent.installed)
        }) {
            self.picked = installed.agent_id.to_string();
        }
    }

    fn pick(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        self.picked = agent_id.to_string();
        self.picked_by_user = true;
        cx.notify();
    }

    fn open_more(&mut self, cx: &mut Context<Self>) {
        self.more_open = true;
        cx.notify();
    }

    /// The arrows move the pick around the 2x2 grid, or around the More agents list.
    pub(super) fn move_pick(&mut self, key: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = if self.more_open {
            self.more_agents_shown()
                .into_iter()
                .map(|agent| agent.agent_id.clone())
                .collect()
        } else {
            OFFERED_AGENTS
                .iter()
                .map(|agent| agent.agent_id.to_string())
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        let columns = if self.more_open { MORE_COLUMNS } else { 2 };
        let index = ids.iter().position(|id| *id == self.picked).unwrap_or(0);
        let next = match key {
            "left" => index.saturating_sub(1),
            "right" => (index + 1).min(ids.len() - 1),
            "up" if index >= columns => index - columns,
            "down" if index + columns < ids.len() => index + columns,
            _ => index,
        };
        self.pick(&ids[next], cx);
    }

    /// The More agents the list shows: an agent Ghostex has no way to install here only once the
    /// agent check finds it installed (CDXC:Onboarding 2026-12-09 in model.rs).
    fn more_agents_shown(&self) -> Vec<&MoreAgent> {
        self.more_agents
            .iter()
            .flatten()
            .filter(|agent| {
                agent.can_install != Some(false)
                    || self
                        .agent(&agent.agent_id)
                        .is_some_and(|found| found.installed)
            })
            .collect()
    }

    /// What a card says under the name. Empty for an agent the scan does not cover.
    fn card_status(&self, agent_id: &str) -> &'static str {
        match self.agent(agent_id) {
            Some(found) if found.installed => "Installed",
            Some(_) => "Not installed",
            None if self.agents_loading => "Checking…",
            None if offered_agent(agent_id).is_some() => "Not installed",
            None => "",
        }
    }

    pub(super) fn render_pick(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        if self.more_open {
            return self.render_more_list(cx);
        }
        let p = self.palette;
        let cards: Vec<AnyElement> = OFFERED_AGENTS
            .iter()
            .map(|agent| {
                let agent_id = agent.agent_id;
                let group = SharedString::from(format!("onboarding-agent-{agent_id}"));
                let status = self.card_status(agent_id);
                let installed = status == "Installed";
                let picked = self.picked == agent_id;
                ui::choice_card(
                    &p,
                    format!("onboarding-agent-{agent_id}"),
                    group.clone(),
                    picked,
                    bind_press(cx, move |this: &mut Self, _, cx| this.pick(agent_id, cx)),
                )
                .aria_label(SharedString::from(agent.name))
                .w_full()
                .h(px(124.0))
                .px(px(20.0))
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(ui::logo_tile(&AgentFace::offered(agent), 52.0, &p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(17.0))
                                        .line_height(px(22.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(agent.name),
                                )
                                .children(agent.formerly.map(|formerly| {
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.0))
                                        .line_height(px(16.0))
                                        .text_color(hsla(p.muted))
                                        .child(tr_text(formerly))
                                })),
                        )
                        .children(status_line(&p, status, 13.0)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(10.0))
                        .right(px(10.0))
                        .child(ui::info_icon(
                            &p,
                            format!("onboarding-agent-info-{agent_id}"),
                            group,
                            installed_info(agent, installed),
                        )),
                )
                .into_any_element()
            })
            .collect();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title("Pick your agent"))
            .child(ui::subtitle(&p, "You can add more agents later.").mt(px(6.0)))
            .child(
                div()
                    .mt(px(28.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .children(grid_rows(cards, 2, 14.0))
                    .children(self.render_more_card(cx)),
            )
            .child(div().flex_1())
            .children(self.render_background_notice())
            .into_any_element();
        (body, self.pick_footer(false, cx))
    }

    /// The card under the four that opens the More agents list. Once a More agent is picked it
    /// shows that agent, picked.
    fn render_more_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let more = self.more_agents_shown();
        if more.is_empty() {
            return None;
        }
        let p = self.palette;
        let picked = self.more_agent(&self.picked);
        let card = ui::choice_card(
            &p,
            "onboarding-more-agents",
            "onboarding-more-agents",
            picked.is_some(),
            bind_press(cx, |this: &mut Self, _, cx| this.open_more(cx)),
        )
        .aria_label(SharedString::from("More agents"))
        .w_full()
        .h(px(64.0))
        .px(px(20.0))
        .flex()
        .items_center()
        .gap(px(14.0));
        let (card, trailing) = match picked {
            Some(agent) => (
                card.child(ui::logo_tile(&AgentFace::more(agent), 40.0, &p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(card_name(agent.name.clone(), 15.0))
                            .children(status_line(&p, self.card_status(&agent.agent_id), 13.0)),
                    ),
                "More agents".to_string(),
            ),
            None => (
                card.child(
                    div().flex_none().flex().items_center().children(
                        more.iter()
                            .take(MORE_LOGO_STACK)
                            .enumerate()
                            .map(|(index, agent)| {
                                div()
                                    .when(index > 0, |this| this.ml(px(-8.0)))
                                    .size(px(32.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(hsla(p.raised))
                                    .border_2()
                                    .border_color(hsla(p.panel))
                                    .child(ui::agent_logo(&AgentFace::more(agent), 16.0, &p))
                            }),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(card_name(tr_text("More agents"), 15.0)),
                ),
                format!("{} more", more.len()),
            ),
        };
        Some(
            card.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(trailing))
                    .child(modal_icon(CHEVRON_RIGHT, 16.0, p.muted)),
            )
            .into_any_element(),
        )
    }

    /// More agents: every other agent Ghostex supports, smaller cards that scroll. Back returns to
    /// the four cards with the pick kept.
    fn render_more_list(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let cards: Vec<AnyElement> = self
            .more_agents_shown()
            .into_iter()
            .map(|agent| {
                let agent_id = agent.agent_id.clone();
                let key = format!("onboarding-more-{agent_id}");
                ui::choice_card(
                    &p,
                    key.clone(),
                    key,
                    self.picked == agent.agent_id,
                    bind_press(cx, move |this: &mut Self, _, cx| this.pick(&agent_id, cx)),
                )
                .aria_label(SharedString::from(agent.name.clone()))
                .w_full()
                .h(px(60.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(ui::logo_tile(&AgentFace::more(agent), 32.0, &p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(card_name(agent.name.clone(), 13.5))
                        .children(status_line(&p, self.card_status(&agent.agent_id), 12.0)),
                )
                .into_any_element()
            })
            .collect();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title("More agents"))
            .child(
                ui::subtitle(
                    &p,
                    "Every other agent Ghostex works with. Next installs the one you pick.",
                )
                .mt(px(6.0)),
            )
            .child(
                div()
                    .id("onboarding-more-list")
                    .mt(px(24.0))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .children(grid_rows(cards, MORE_COLUMNS, 10.0)),
                    ),
            )
            .into_any_element();
        (body, self.pick_footer(true, cx))
    }

    /// Next on the right; Back too on the More agents list.
    fn pick_footer(&self, with_back: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let back = with_back.then(|| {
            ui::big_button(
                &p,
                "onboarding-more-back",
                "Back",
                ModalButtonTone::Neutral,
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
            )
        });
        footer_row(
            back,
            vec![ui::big_button(
                &p,
                "onboarding-pick-next",
                "Next",
                ModalButtonTone::Primary,
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.start_setup(cx)),
            )],
        )
    }

    /// CDXC:Onboarding 2026-12-08 DECISION:
    /// User picked "Warn in onboarding": the first time Ghostex starts, macOS shows a notice that software from Ghostex's developer can run in the background (gxserver's LaunchAgent and the login recovery helper, CDXC:BackgroundItems). The first screen of the automatic first run on macOS says this is coming, in one line with the why behind its info icon (2026-12-09, v2's less text).
    fn render_background_notice(&self) -> Option<AnyElement> {
        if !self.background_notice {
            return None;
        }
        let p = self.palette;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(tr_text(
                    "macOS will say Ghostex can run in the background. That's expected.",
                ))
                .child(ui::info_icon_shown(
                    &p,
                    "onboarding-background-info",
                    "That's Ghostex's server, which keeps your agents running when you close the window. You can turn it off any time in Login Items.",
                ))
                .into_any_element(),
        )
    }
}

/// Cards in rows of `columns` equal widths; a short last row keeps the same widths.
fn grid_rows(cards: Vec<AnyElement>, columns: usize, gap: f32) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let row: Vec<AnyElement> = cards.by_ref().take(columns).collect();
        let empty = columns - row.len();
        rows.push(
            div()
                .w_full()
                .flex()
                .gap(px(gap))
                .children(
                    row.into_iter()
                        .map(|card| div().flex_1().min_w_0().child(card)),
                )
                .children((0..empty).map(|_| div().flex_1().min_w_0()))
                .into_any_element(),
        );
    }
    rows
}

fn card_name(name: impl IntoElement, size: f32) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(size))
        .line_height(px(size + 5.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(name)
}

/// The line under a card's name: Installed with a green dot, Not installed, or Checking…. None for
/// an agent the scan does not cover, so its name sits in the middle.
fn status_line(p: &ModalPalette, status: &'static str, size: f32) -> Option<Div> {
    if status.is_empty() {
        return None;
    }
    let line = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(size))
        .line_height(px(size + 5.0))
        .text_color(hsla(p.muted))
        .when(status == "Installed", |this| {
            this.child(div().size(px(7.0)).rounded_full().bg(hsla(p.success)))
        })
        .child(tr_text(status));
    Some(line)
}

/// The card's info text: what the agent is, and what Next does when it is missing.
fn installed_info(agent: &OfferedAgent, installed: bool) -> String {
    if installed {
        agent.about.to_string()
    } else {
        format!("{} Next installs it for you.", agent.about)
    }
}
