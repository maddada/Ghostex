//! The parts that are a page of their own: Needs attention, Hooks, and Sharing between agents (the
//! Agent Sync view, kept whole under its new name).
use super::library_ui::*;
use super::model::*;
use super::widgets::*;
use super::window::GpuiAgentsHubModalWindow;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::v_flex;

fn file_target(path: &str, title: &str, subtitle: String) -> HubFileTarget {
    HubFileTarget {
        path: path.to_string(),
        title: title.to_string(),
        subtitle,
        readers: Vec::new(),
        instructions: false,
        ..HubFileTarget::default()
    }
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

impl GpuiAgentsHubModalWindow {
    pub(crate) fn render_attention(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let library = self.library.clone().unwrap_or_default();
        let mut rows = self.attention_rows(&library, cx);
        if rows.is_empty() {
            rows.push(plain_row(&hp, RowParts::new("Nothing needs attention")));
        }
        page_column()
            .child(detail_head(
                &hp,
                Some(lead_icon(&hp, ICON_ALERT)),
                "Needs attention",
                "What keeps an agent from reading your rules or skills.",
                Vec::new(),
            ))
            .child(div().pt(px(10.0)).child(card(&hp, rows)))
            .into_any_element()
    }

    pub(crate) fn render_hooks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let Some(library) = self.library.clone() else {
            return page_column().into_any_element();
        };
        let mut column = page_column().child(detail_head(
            &hp,
            Some(lead_icon(&hp, ICON_BOLT)),
            "Hooks",
            "Commands your agents run on their own at set moments, like before a tool runs or when they finish.",
            Vec::new(),
        ));
        let yours: Vec<AnyElement> = if library.hooks.yours.is_empty() {
            vec![plain_row(
                &hp,
                RowParts::new("None yet")
                    .sub("Hooks you add to an agent's settings file show here."),
            )]
        } else {
            library
                .hooks
                .yours
                .iter()
                .enumerate()
                .map(|(index, hook)| {
                    let agent = library.agent(&hook.agent_id).cloned().unwrap_or_default();
                    let target =
                        file_target(&hook.path, &file_name(&hook.path), agent.name.clone());
                    self.nav_row(
                        SharedString::from(format!("agents-hub-hook-{index}")),
                        RowParts::new(hook.event.clone())
                            .lead(lead_logo(&hp, &agent.icon, &agent.name))
                            .sub(format!("{} · {}", agent.name, hook.command)),
                        move |this, window, cx| {
                            this.open_view(HubView::File(target.clone()), window, cx)
                        },
                        cx,
                    )
                })
                .collect()
        };
        column = column
            .child(section(
                &hp,
                "Yours",
                Some(library.hooks.yours.len()),
                None,
                None,
            ))
            .child(card(&hp, yours));
        if !library.hooks.ghostex.is_empty() {
            let rows = library
                .hooks
                .ghostex
                .iter()
                .map(|hooks| {
                    let agent = library.agent(&hooks.agent_id).cloned().unwrap_or_default();
                    let state = match hooks.state.as_str() {
                        "installed" => "Set up",
                        "outdated" => "Out of date",
                        _ => "Not set up",
                    };
                    let mut parts = RowParts::new(agent.name.clone())
                        .lead(lead_logo(&hp, &agent.icon, &agent.name))
                        .sub(state);
                    if hooks.state != "installed" {
                        let problem = HubProblem {
                            id: format!("hooks-{}", hooks.agent_id),
                            agent_id: Some(hooks.agent_id.clone()),
                            action: Some("repairHooks".into()),
                            ..HubProblem::default()
                        };
                        let busy = self.busy.contains(&problem.id);
                        parts = parts.right(
                            hub_button(
                                &hp,
                                SharedString::from(format!("agents-hub-hooks-{}", hooks.agent_id)),
                                HubButtonVariant::Quiet,
                                HubButtonSize::Small,
                                None,
                                Some(SharedString::from(if hooks.state == "outdated" {
                                    "Update"
                                } else {
                                    "Set up"
                                })),
                                busy,
                                move |this: &mut Self, _window, cx| {
                                    this.run_problem_action(problem.clone(), cx)
                                },
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                    plain_row(&hp, parts)
                })
                .collect();
            column = column
                .child(section(
                    &hp,
                    "Ghostex status updates",
                    None,
                    None,
                    Some("They tell Ghostex when an agent is working, waiting for you or done."),
                ))
                .child(card(&hp, rows));
        }
        column.into_any_element()
    }

    /// Sharing between agents: the Agent Sync view under its name.
    pub(crate) fn render_sharing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        v_flex()
            .size_full()
            .min_h_0()
            .gap(px(10.0))
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px(px(8.0))
                    .pt(px(6.0))
                    .gap(px(8.0))
                    .child(detail_head(
                        &hp,
                        Some(icon(ICON_LINK, 20.0, hp.muted)),
                        "Sharing between agents",
                        "Shared skills and rules live in one place, and every agent reads them from there.",
                        Vec::new(),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(self.render_sync_tab(window, cx)),
            )
            .into_any_element()
    }
}
