//! Add an agent, below the list: a tile per agent that is off and was never used, with Your own
//! agent and its form as the last one; and the one-time offer to turn off agents that are on but
//! were never used.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, settings_button_sized, settings_icon, settings_section,
    settings_section_heading, settings_text_width, skeleton, tooltip_text, waiting_name,
};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::icons;
use super::logos::agent_icon;
use super::model::AgentButton;
use super::status::emerald;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The offer shows only once; this setting remembers it was answered.
const TIDY_UP_DISMISSED: &str = "agentsTidyUpOfferDismissed";
/// The offer needs at least this many unused agents to be worth showing.
const TIDY_UP_MIN: usize = 3;
/// Between the tiles of Add an agent.
const TILE_GAP: f32 = 8.0;
/// What the Your own agent tile holds beside its name: border, padding, icon, plus and gaps.
const TILE_AROUND_NAME: f32 = 2.0 * (1.0 + 12.0) + 18.0 + 14.0 + 2.0 * 10.0 + 1.0;

impl AgentsTab {
    /// Add an agent: a tile per agent that is off and was never used (a click turns it on), and
    /// Your own agent as the last one, which opens the form right below the tiles.
    pub(super) fn render_add_agent(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agents = self.unlisted_agents(cx);
        let mut tiles: Vec<AnyElement> = if self.agents_unknown(cx) {
            // Some of these are on: which ones, isn't known yet.
            let count = agents.len().saturating_sub(self.rows_to_come(0, cx));
            (0..count).map(|index| waiting_tile(p, index)).collect()
        } else {
            agents
                .iter()
                .map(|agent| self.render_agent_chip(p, agent, cx))
                .collect()
        };
        let hover = p.raised_hover;
        tiles.push(
            self.add_tile(
                p,
                "agents-add-custom".into(),
                "Add your own agent".into(),
                "Your own command, or a built-in agent with other options".into(),
            )
            .border_dashed()
            .hover(move |this| this.bg(hsla(hover)))
            .on_press(cx, |page, window, cx| {
                page.open_editor(None, window, cx);
                cx.notify();
            })
            .child(settings_icon("modals/settings/terminal-2.svg", 18.0, p.muted).flex_shrink_0())
            .child(tile_name(p, ghostex_i18n::tr("Your own agent").to_string()))
            .child(settings_icon(icons::PLUS, 14.0, p.muted).flex_shrink_0())
            .into_any_element(),
        );
        let width = self.list_width.get().map_or(800.0, f32::from);
        let most: u16 = match width {
            width if width < 560.0 => 2,
            width if width < 800.0 => 3,
            _ => 4,
        };
        // Fewer to a line where the last tile's name is longer in the app's language.
        let own = TILE_AROUND_NAME
            + settings_text_width(
                ghostex_i18n::tr("Your own agent"),
                14.0,
                gpui::FontWeight::NORMAL,
                window,
            );
        let columns = (2..=most)
            .rev()
            .find(|columns| {
                let columns = f32::from(*columns);
                (width - TILE_GAP * (columns - 1.0)) / columns >= own
            })
            .unwrap_or(2);
        let form = self.editor.is_some().then(|| {
            let form = self.render_editor(p, window, cx);
            settings_section(
                p,
                "New agent of your own",
                None,
                None,
                form.into_iter().collect(),
            )
        });
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(settings_section_heading(p, "Add an agent", None, None))
            .child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols(columns)
                    .gap(px(TILE_GAP))
                    .children(tiles),
            )
            .children(form.flatten().map(|form| form.pt(px(12.0))))
            .into_any_element()
    }

    /// The frame every tile of Add an agent shares.
    fn add_tile(
        &self,
        p: &SettingsPalette,
        id: SharedString,
        label: SharedString,
        tip: SharedString,
    ) -> gpui::Stateful<gpui::Div> {
        tile_frame(p)
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .tooltip(tooltip_text(tip))
    }

    fn render_agent_chip(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = self.cli_found(&self.cli_agent_id(agent));
        let (_, dot) = emerald(p);
        let target = agent.clone();
        let hover = p.raised_hover;
        self.add_tile(
            p,
            SharedString::from(format!("agent-chip-{}", agent.agent_id)),
            SharedString::from(ghostex_i18n::tr_args(
                "Turn on {name}",
                &[("name", &agent.name)],
            )),
            SharedString::from(if found {
                ghostex_i18n::tr_args(
                    "Turn on {name} (already on this computer)",
                    &[("name", &agent.name)],
                )
            } else {
                ghostex_i18n::tr_args("Turn on {name}", &[("name", &agent.name)])
            }),
        )
        .hover(move |this| this.bg(hsla(hover)))
        .on_press(cx, move |page, _window, cx| {
            page.turn_on_agent(&target, cx);
        })
        .child(agent_icon(agent.icon.as_deref(), p))
        .child(tile_name(p, agent.name.clone()))
        .when(found, |this| {
            this.child(
                div()
                    .flex_shrink_0()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(hsla(dot)),
            )
        })
        .child(settings_icon(icons::PLUS, 14.0, p.muted).flex_shrink_0())
        .into_any_element()
    }

    /// The one-time offer: shown when some agent was used here and at least a few built-in
    /// agents that are on never were. Nothing turns off unless the user says so.
    pub(super) fn render_tidy_up(
        &mut self,
        p: &SettingsPalette,
        agents: &[AgentButton],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.roster.is_none() || self.store.read(cx).values().bool(TIDY_UP_DISMISSED) {
            return None;
        }
        if !agents.iter().any(AgentButton::used_before) {
            return None;
        }
        // The agents Ghostex starts by itself stay on.
        let (default_agent, prompt_agent, title_agent) = {
            let values = self.store.read(cx).values();
            (
                values.string("defaultAgentId"),
                values.string("defaultPromptAgentId"),
                values.string("sessionTitleGenerationAgent"),
            )
        };
        let unused: Vec<String> = agents
            .iter()
            .filter(|agent| agent.enabled && agent.is_default && !agent.used_before())
            .filter(|agent| {
                ![&default_agent, &prompt_agent, &title_agent].contains(&&agent.agent_id)
            })
            .map(|agent| agent.agent_id.clone())
            .collect();
        if unused.len() < TIDY_UP_MIN {
            return None;
        }
        let on = agents.iter().filter(|agent| agent.enabled).count();
        let count = unused.len();
        let turn_off = settings_button_sized(
            p,
            "agents-tidy-turn-off",
            ghostex_i18n::tr_args(
                "Turn off {count} unused agents",
                &[("count", &count.to_string())],
            ),
            None,
            ButtonVariant::Default,
            ButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.set_agents_enabled(unused.clone(), false, cx);
                page.save(TIDY_UP_DISMISSED, json!(true), cx);
            },
            cx,
        );
        let keep = settings_button_sized(
            p,
            "agents-tidy-keep",
            "Keep all",
            None,
            ButtonVariant::Ghost,
            ButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.save(TIDY_UP_DISMISSED, json!(true), cx),
            cx,
        );
        Some(
            h_flex()
                .id("agents-tidy-up")
                .m(px(12.0))
                .p(px(12.0))
                .gap(px(12.0))
                .items_start()
                .rounded(px(10.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(css_fade(p.raised_hover, 0.6)))
                .child(settings_icon(icons::SPARKLES, 16.0, p.settings_accent).flex_shrink_0())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(hsla(p.foreground))
                                .child(ghostex_i18n::tr_args("You have {on} agents turned on, and {count} of them were never used here", &[("on", &on.to_string()), ("count", &count.to_string())])),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(hsla(p.muted))
                                .child(ghostex_i18n::tr("Turning them off keeps the New session menu short. They stay one click away under Add an agent.")),
                        )
                        .child(
                            h_flex()
                                .pt(px(8.0))
                                .gap(px(8.0))
                                .child(turn_off)
                                .child(keep),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn tile_frame(p: &SettingsPalette) -> gpui::Div {
    h_flex()
        .min_w_0()
        .h(px(40.0))
        .px(px(12.0))
        .gap(px(10.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised))
}

/// A tile while it isn't known which agents have one.
fn waiting_tile(p: &SettingsPalette, index: usize) -> AnyElement {
    tile_frame(p)
        .child(skeleton(p, div().size(px(18.0))).flex_shrink_0())
        .child(waiting_name(p, index, 20.0))
        .into_any_element()
}

fn tile_name(p: &SettingsPalette, name: String) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .child(name)
}
