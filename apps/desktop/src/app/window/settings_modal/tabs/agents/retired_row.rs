//! The row of an agent that is no longer offered for new chats (Cursor CLI): its icon, name and
//! command, the note "Now part of Grok Build. New chats can't start it." and a Use Grok Build
//! button in place of the switch and the options chevron.
//!
//! CDXC:AgentLauncher 2026-12-03 DECISION:
//! The user, on the Cursor CLI page (Q5984 B, as drawn there): Settings > Agents keeps Cursor
//! CLI's row for someone who used it or had it turned on, with that note and Use Grok Build, and
//! no popup of its own. gxserver sends the row only to them, switched off and marked
//! `retiredFor: "grok"` (server/src/sidebar_hud/roster.rs, server/src/agents/retired.rs).
//! Use Grok Build turns Grok Build on, which opens its Install CLI step when its CLI is missing,
//! or opens Grok Build's row when it is on already.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::tooltip_text;
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::logos::agent_icon_tile;
use super::model::AgentButton;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The note under the row's command.
const NOTE: &str = "Now part of Grok Build. New chats can't start it.";

impl AgentsTab {
    pub(super) fn render_retired_agent_row(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        grip: AnyElement,
        target: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agent_id = agent.agent_id.clone();
        let command = agent
            .command
            .as_deref()
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .unwrap_or_default()
            .to_string();
        let target_name = self
            .all_agents(cx)
            .into_iter()
            .find(|candidate| candidate.agent_id == target)
            .map(|candidate| candidate.name)
            .unwrap_or_else(|| "Grok Build".to_string());
        let label = SharedString::from(format!("Use {target_name}"));
        let fills = neutral_button_fills(p.light);
        let target_id = target.to_string();
        let button = h_flex()
            .id(SharedString::from(format!("agent-retired-use-{agent_id}")))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .flex_shrink_0()
            .h(px(28.0))
            .px(px(10.0))
            .items_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(transparent())
            .bg(hsla(fills.rest))
            .cursor_pointer()
            .text_size(px(12.5))
            .line_height(px(16.0))
            .text_color(hsla(p.foreground))
            .whitespace_nowrap()
            .hover(move |this| this.bg(hsla(fills.hover)))
            .active(move |this| this.bg(hsla(fills.pressed)))
            .tooltip(tooltip_text(format!("Turn on {target_name} for new chats")))
            .on_press(cx, move |page, _window, cx| {
                page.use_agent_instead(&target_id, cx)
            })
            .child(label)
            .into_any_element();
        let main = h_flex()
            .flex_1()
            .min_w_0()
            .p(px(8.0))
            .gap(px(12.0))
            .items_center()
            .child(agent_icon_tile(agent.icon.as_deref(), p))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .text_color(hsla(p.foreground))
                            .child(agent.name.clone()),
                    )
                    .when(!command.is_empty(), |column| {
                        column.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(13.0))
                                .line_height(px(18.5714))
                                .text_color(hsla(p.muted))
                                .font_family(MODAL_MONO_FONT)
                                .child(command),
                        )
                    })
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(NOTE),
                    ),
            );
        let hover = p.raised_hover;
        h_flex()
            .id(SharedString::from(format!("agent-row-{agent_id}")))
            .mx(px(-16.0))
            .px(px(16.0))
            .py(px(6.0))
            .min_h(px(56.0))
            .gap(px(10.0))
            .items_center()
            .hover(move |this| this.bg(hsla(hover)))
            .child(grip)
            .child(main)
            .child(button)
            .into_any_element()
    }

    /// Use Grok Build: turns the agent on (its row then offers Install CLI when its CLI is
    /// missing), or opens its row when it is on already.
    fn use_agent_instead(&mut self, target: &str, cx: &mut Context<Self>) {
        let Some(agent) = self
            .all_agents(cx)
            .into_iter()
            .find(|agent| agent.agent_id == target)
        else {
            return;
        };
        if !agent.enabled {
            self.turn_on_agent(&agent, cx);
        } else if !self.expanded.iter().any(|id| id == target) {
            self.toggle_expanded(target, cx);
        }
        cx.notify();
    }
}
