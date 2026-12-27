//! Screen 1, Pick your agents: four big cards, the More agents card under them (every other agent
//! Ghostex supports, model.rs `more_agents_from_hud_answer`), how often agents run in a terminal
//! under a separator line (terminal_row.rs), Next.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "If the picked agent isn't installed, Next installs it automatically. Show a loading screen that says 'Setting your agents up' while that runs." And, of the Discord report where Codex picked in onboarding never became the default: "After onboarding, the picked agent must be the default, be on, and a chat must open." Next saves the first agent picked as `defaultPromptAgentId` and turns every picked agent on for new chats before anything else (setting_up.rs); Finish remembers the default as the agent new chats start with (app/onboarding_modal_lifecycle.rs). Supersedes CDXC:Onboarding 2026-11-21 (Q4369), which saved whichever installed agent the old Agents step showed. Superseded for failed installs by CDXC:Onboarding 2026-12-15 in setting_up.rs (Q1590: Continue without it, Set up agents later).
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User, on the More agents Live page (W169): "allow picking multiple from that page and say that they can install more in settings at any time". Every card on this screen and in More agents toggles, with a check mark, and Next sets up each agent picked in turn (Setting your agents up, then Sign in for each). The first one picked is the default, marked Default while more than one is picked. One line under the title says more agents can be installed in Settings > Agents at any time.
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (agent screens): "we should set the default agent (star on the icon of the agent they want to default to, use it for title gen and for ghostex ai and for the first sessions they create but keep eveyrthing else in the app as it is basically like when in a project i change the pick for the agent then when i create new session we use the latest i picked in that project u know)". Each card's logo carries a star; pressing it picks the agent and makes it the default (the first of `picked`). Next saves it as Settings > Agents > Default agent (`defaultAgentId`, 2026-12-20: new sessions until a project remembers its own last pick) and as `defaultPromptAgentId` (Ghostex AI) and as the Quick tasks model's agent (`sessionTitleGenerationAgent`, setting_up.rs) when that agent can run quick tasks.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    BoundPress, ModalPalette, a11y_toggled, bind_press, hsla, modal_icon, stopping_press,
};
use super::model::{AgentFace, MoreAgent, OFFERED_AGENTS, OfferedAgent, offered_agent};
use super::{GpuiOnboardingWindow, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

const CHEVRON_RIGHT: &str = "modals/settings/chevron-right.svg";
/// Cards per row in the More agents list.
const MORE_COLUMNS: usize = 3;
/// How many logos the More agents card stacks before its label.
const MORE_LOGO_STACK: usize = 5;

impl GpuiOnboardingWindow {
    /// The first installed agent becomes the pick when the stored default is not installed, until
    /// the user picks or unpicks a card themselves.
    pub(super) fn pick_installed_when_untouched(&mut self) {
        if self.picked_by_user {
            return;
        }
        if self
            .default_pick()
            .and_then(|agent_id| self.agent(agent_id))
            .is_some_and(|agent| agent.installed)
        {
            return;
        }
        if let Some(installed) = OFFERED_AGENTS.iter().find(|offered| {
            self.agent(offered.agent_id)
                .is_some_and(|agent| agent.installed)
        }) {
            self.picked = vec![installed.agent_id.to_string()];
        }
    }

    /// The agent new chats start with: the first one picked.
    pub(super) fn default_pick(&self) -> Option<&str> {
        self.picked.first().map(String::as_str)
    }

    pub(super) fn is_picked(&self, agent_id: &str) -> bool {
        self.picked.iter().any(|picked| picked == agent_id)
    }

    /// A card press: picks the agent, or unpicks it when it was picked.
    pub(super) fn toggle_pick(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.picked.iter().position(|picked| picked == agent_id) {
            self.picked.remove(index);
        } else {
            self.picked.push(agent_id.to_string());
        }
        self.picked_by_user = true;
        self.checkpoint();
        cx.notify();
    }

    /// The star on a logo: picks the agent (when it was not) and makes it the default.
    fn make_default(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        self.picked.retain(|picked| picked != agent_id);
        self.picked.insert(0, agent_id.to_string());
        self.picked_by_user = true;
        self.checkpoint();
        cx.notify();
    }

    /// The logo tile with its star in the corner: filled on the default agent.
    fn starred_logo(
        &self,
        face: &AgentFace,
        agent_id: &str,
        tile: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let default = self.default_pick() == Some(agent_id);
        let owned = agent_id.to_string();
        div()
            .flex_none()
            .relative()
            .child(ui::logo_tile(face, tile, &p))
            .child(
                div()
                    .absolute()
                    .top(px(-7.0))
                    .right(px(-7.0))
                    .child(star_button(
                        &p,
                        SharedString::from(format!("onboarding-star-{agent_id}")),
                        default,
                        stopping_press(bind_press(cx, move |this: &mut Self, _, cx| {
                            this.make_default(&owned, cx)
                        })),
                    )),
            )
    }

    fn open_more(&mut self, cx: &mut Context<Self>) {
        self.more_open = true;
        self.checkpoint();
        cx.notify();
    }

    /// The arrows move the keyboard between the cards (two to a row, or four in More agents);
    /// Space or Enter on a card picks or unpicks it.
    pub(super) fn move_pick_focus(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let columns = if self.more_open { MORE_COLUMNS } else { 2 };
        let (steps, forward) = match key {
            "left" => (1, false),
            "right" => (1, true),
            "up" => (columns, false),
            _ => (columns, true),
        };
        for _ in 0..steps {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
        }
    }

    /// The More agents the list shows: an agent Ghostex has no way to install here only once the
    /// agent check finds it installed (CDXC:Onboarding 2026-12-09 in model.rs), and one that only
    /// runs in a terminal only for those who use agents there (terminal_row.rs).
    fn more_agents_shown(&self) -> Vec<&MoreAgent> {
        let terminal_shown = self
            .settings
            .agents_in_terminal
            .is_none_or(|answer| answer.shows_agents_in_terminal());
        self.more_agents
            .iter()
            .flatten()
            .filter(|agent| terminal_shown || !agent.terminal_only)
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

    /// The card is the default among several picked agents.
    fn shows_default(&self, agent_id: &str) -> bool {
        self.default_pick() == Some(agent_id)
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
                let picked = self.is_picked(agent_id);
                ui::choice_card(
                    &p,
                    format!("onboarding-agent-{agent_id}"),
                    group.clone(),
                    picked,
                    bind_press(cx, move |this: &mut Self, _, cx| {
                        this.toggle_pick(agent_id, cx)
                    }),
                )
                .role(gpui::Role::CheckBox)
                .aria_toggled(a11y_toggled(picked))
                .aria_label(SharedString::from(agent.name))
                .w_full()
                .h(px(96.0))
                .px(px(20.0))
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(self.starred_logo(&AgentFace::offered(agent), agent_id, 48.0, cx))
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
                        .children(status_line(&p, status, self.shows_default(agent_id), 13.0)),
                )
                .child(ui::check_mark(&p, picked, 20.0))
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
            .child(ui::title("Pick your agents"))
            .child(
                ui::subtitle(
                    &p,
                    "Pick one or more, and star the one new chats start with. You can install more in Settings > Agents at any time.",
                )
                .mt(px(6.0)),
            )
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
            .child(self.render_terminal_row(cx))
            .child(div().flex_1())
            .children(self.render_background_notice())
            .into_any_element();
        (body, self.pick_footer(false, cx))
    }

    /// The card under the four that opens the More agents list. Once More agents are picked it
    /// shows them, picked: one by its name and status, several by their names.
    fn render_more_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let more = self.more_agents_shown();
        if more.is_empty() {
            return None;
        }
        let p = self.palette;
        let picked: Vec<&MoreAgent> = self
            .picked
            .iter()
            .filter_map(|agent_id| self.more_agent(agent_id))
            .collect();
        let card = ui::choice_card(
            &p,
            "onboarding-more-agents",
            "onboarding-more-agents",
            !picked.is_empty(),
            bind_press(cx, |this: &mut Self, _, cx| this.open_more(cx)),
        )
        .aria_label(SharedString::from("More agents"))
        .w_full()
        .h(px(64.0))
        .px(px(20.0))
        .flex()
        .items_center()
        .gap(px(14.0));
        let stack = |agents: &[&MoreAgent], fill| {
            div().flex_none().flex().items_center().children(
                agents
                    .iter()
                    .take(MORE_LOGO_STACK)
                    .enumerate()
                    .map(move |(index, agent)| {
                        div()
                            .when(index > 0, |this| this.ml(px(-8.0)))
                            .size(px(32.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(hsla(p.raised))
                            .border_2()
                            .border_color(hsla(fill))
                            .child(ui::agent_logo(&AgentFace::more(agent), 16.0, &p))
                    }),
            )
        };
        let (card, trailing) = match picked.as_slice() {
            [] => (
                card.child(stack(&more, p.panel)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(card_name(tr_text("More agents"), 15.0)),
                ),
                format!("{} more", more.len()),
            ),
            [agent] => (
                card.child(ui::logo_tile(&AgentFace::more(agent), 40.0, &p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(card_name(agent.name.clone(), 15.0))
                            .children(status_line(
                                &p,
                                self.card_status(&agent.agent_id),
                                self.shows_default(&agent.agent_id),
                                13.0,
                            )),
                    ),
                "More agents".to_string(),
            ),
            several => (
                card.child(stack(several, p.card_picked_fill())).child(
                    div().flex_1().min_w_0().child(card_name(
                        several
                            .iter()
                            .map(|agent| agent.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        15.0,
                    )),
                ),
                "More agents".to_string(),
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
                let picked = self.is_picked(&agent.agent_id);
                ui::choice_card(
                    &p,
                    key.clone(),
                    key,
                    picked,
                    bind_press(cx, move |this: &mut Self, _, cx| {
                        this.toggle_pick(&agent_id, cx)
                    }),
                )
                .role(gpui::Role::CheckBox)
                .aria_toggled(a11y_toggled(picked))
                .aria_label(SharedString::from(agent.name.clone()))
                .w_full()
                .h(px(60.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(self.starred_logo(&AgentFace::more(agent), &agent.agent_id, 32.0, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(card_name(agent.name.clone(), 13.5))
                        .children(status_line(
                            &p,
                            self.card_status(&agent.agent_id),
                            self.shows_default(&agent.agent_id),
                            12.0,
                        )),
                )
                .child(ui::check_mark(&p, picked, 16.0))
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
                    "Every other agent Ghostex works with. Next installs the ones you pick.",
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

    /// Back and Continue (off while nothing is picked).
    fn pick_footer(&self, _more: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let back = ui::back_button(
            &p,
            "onboarding-pick-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        footer_row(
            Some(back),
            vec![ui::continue_button(
                &p,
                "onboarding-pick-next",
                "Continue",
                false,
                self.picked.is_empty(),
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
                    "macOS says Ghostex can run in the background. That's expected.",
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
pub(super) fn grid_rows(cards: Vec<AnyElement>, columns: usize, gap: f32) -> Vec<AnyElement> {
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

/// The line under a card's name: Installed with a green dot, Not installed, or Checking…, and
/// Default on the default of several picked agents. None for an agent the scan does not cover and
/// that is not the default, so its name sits in the middle.
fn status_line(p: &ModalPalette, status: &'static str, default: bool, size: f32) -> Option<Div> {
    if status.is_empty() && !default {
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
        .when(!status.is_empty(), |this| this.child(tr_text(status)))
        .when(!status.is_empty() && default, |this| this.child("·"))
        .when(default, |this| {
            this.child(
                div()
                    .text_color(hsla(p.foreground))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr_text("Default")),
            )
        });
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

/// The star on a logo tile: a small round button, filled on the default agent.
fn star_button(p: &ModalPalette, id: SharedString, on: bool, press: BoundPress) -> AnyElement {
    let hover = super::super::native_modal_kit::css_mix(p.foreground, 0.08, p.surface);
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(if on {
            "Default agent"
        } else {
            "Make this the default agent"
        }))
        .size(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(hsla(p.surface))
        .border_1()
        .border_color(hsla(p.hairline))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        .on_click(move |_, window, app| press(window, app))
        .child(modal_icon(
            if on {
                "modals/settings/star-filled.svg"
            } else {
                "modals/settings/star.svg"
            },
            13.0,
            if on { gpui::rgb(0xf5b301) } else { p.muted },
        ))
        .into_any_element()
}
