//! Screen 1, Pick your agent: four big cards, Next.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "If the picked agent isn't installed, Next installs it automatically. Show a loading screen that says 'Setting your agents up' while that runs." And, of the Discord report where Codex picked in onboarding never became the default: "After onboarding, the picked agent must be the default, be on, and a chat must open." Next saves the pick as `defaultPromptAgentId` and turns the agent on for new chats before anything else (setting_up.rs); Finish remembers it as the agent new chats start with (app/onboarding_modal_lifecycle.rs). Supersedes CDXC:Onboarding 2026-11-21 (Q4369), which saved whichever installed agent the old Agents step showed.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{ModalButtonTone, bind_press, hsla};
use super::model::{OFFERED_AGENTS, OfferedAgent};
use super::{GpuiOnboardingWindow, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

impl GpuiOnboardingWindow {
    /// The first installed agent becomes the pick when the stored default is not installed, until
    /// the user picks a card themselves.
    pub(super) fn pick_installed_when_untouched(&mut self) {
        if self.picked_by_user {
            return;
        }
        if self.agent(self.picked).is_some_and(|agent| agent.installed) {
            return;
        }
        if let Some(installed) = OFFERED_AGENTS.iter().find(|offered| {
            self.agent(offered.agent_id)
                .is_some_and(|agent| agent.installed)
        }) {
            self.picked = installed.agent_id;
        }
    }

    fn pick(&mut self, agent_id: &'static str, cx: &mut Context<Self>) {
        self.picked = agent_id;
        self.picked_by_user = true;
        cx.notify();
    }

    /// The arrows move the pick around the 2x2 grid.
    pub(super) fn move_pick(&mut self, key: &str, cx: &mut Context<Self>) {
        let index = OFFERED_AGENTS
            .iter()
            .position(|agent| agent.agent_id == self.picked)
            .unwrap_or(0);
        let next = match key {
            "left" => index.saturating_sub(1),
            "right" => (index + 1).min(OFFERED_AGENTS.len() - 1),
            "up" if index >= 2 => index - 2,
            "down" if index + 2 < OFFERED_AGENTS.len() => index + 2,
            _ => index,
        };
        self.pick(OFFERED_AGENTS[next].agent_id, cx);
    }

    /// What a card says under the name.
    fn card_status(&self, agent: &OfferedAgent) -> &'static str {
        match self.agent(agent.agent_id) {
            Some(found) if found.installed => "Installed",
            None if self.agents_loading => "Checking…",
            _ => "Not installed",
        }
    }

    pub(super) fn render_pick(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let cards: Vec<AnyElement> = OFFERED_AGENTS
            .iter()
            .map(|agent| {
                let agent_id = agent.agent_id;
                let group = SharedString::from(format!("onboarding-agent-{agent_id}"));
                let installed = self.card_status(agent) == "Installed";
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
                .child(ui::logo_tile(agent, 52.0, &p))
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(hsla(p.muted))
                                .when(installed, |this| {
                                    this.child(
                                        div().size(px(7.0)).rounded_full().bg(hsla(p.success)),
                                    )
                                })
                                .child(tr_text(self.card_status(agent))),
                        ),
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
        let mut rows = Vec::new();
        let mut cards = cards.into_iter();
        while let Some(first) = cards.next() {
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .gap(px(14.0))
                    .child(div().flex_1().min_w_0().child(first))
                    .child(div().flex_1().min_w_0().children(cards.next()))
                    .into_any_element(),
            );
        }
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
                    .children(rows),
            )
            .child(div().flex_1())
            .children(self.render_background_notice())
            .into_any_element();
        let footer = footer_row(
            None,
            vec![ui::big_button(
                &p,
                "onboarding-pick-next",
                "Next",
                ModalButtonTone::Primary,
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.start_setup(cx)),
            )],
        );
        (body, footer)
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

/// The card's info text: what the agent is, and what Next does when it is missing.
fn installed_info(agent: &OfferedAgent, installed: bool) -> String {
    if installed {
        agent.about.to_string()
    } else {
        format!("{} Next installs it for you.", agent.about)
    }
}
