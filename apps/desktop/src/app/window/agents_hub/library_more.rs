//! More's views: hooks, subagents and commands, agents' settings files, and Sharing between
//! agents (the Agent Sync view, kept whole under its new name).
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
    pub(crate) fn render_hooks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let back = self.render_back(cx);
        let Some(library) = self.library.clone() else {
            return page_column().child(back).into_any_element();
        };
        let mut column = page_column().child(back).child(detail_head(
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
                    nav_row(
                        &hp,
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

    pub(crate) fn render_commands(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let back = self.render_back(cx);
        let Some(library) = self.library.clone() else {
            return page_column().child(back).into_any_element();
        };
        let mut column = page_column().child(back).child(detail_head(
            &hp,
            Some(lead_icon(&hp, ICON_ROBOT)),
            "Subagents and commands",
            "Subagents are helpers an agent hands work to. Commands are prompts you start with /name.",
            Vec::new(),
        ));
        for (kind, title, empty) in [
            ("subagent", "Subagents", "No subagents yet."),
            ("command", "Commands", "No commands yet."),
        ] {
            let items: Vec<&HubCommand> = library
                .commands
                .iter()
                .filter(|command| command.kind == kind)
                .collect();
            let rows: Vec<AnyElement> = if items.is_empty() {
                vec![plain_row(&hp, RowParts::new(empty))]
            } else {
                items
                    .iter()
                    .map(|command| {
                        let agent = library
                            .agent(&command.agent_id)
                            .cloned()
                            .unwrap_or_default();
                        let label = if kind == "command" {
                            format!("/{}", command.name)
                        } else {
                            command.name.clone()
                        };
                        let place = if command.scope == "project" {
                            "this project"
                        } else {
                            "every project"
                        };
                        let target =
                            file_target(&command.path, &label, format!("{} · {place}", agent.name));
                        nav_row(
                            &hp,
                            SharedString::from(format!("agents-hub-command-{}", command.path)),
                            RowParts::new(label)
                                .lead(lead_logo(&hp, &agent.icon, &agent.name))
                                .sub(format!("{} · {place}", agent.name)),
                            move |this, window, cx| {
                                this.open_view(HubView::File(target.clone()), window, cx)
                            },
                            cx,
                        )
                    })
                    .collect()
            };
            column = column
                .child(section(&hp, title, Some(items.len()), None, None))
                .child(card(&hp, rows));
        }
        column.into_any_element()
    }

    pub(crate) fn render_settings_files(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let back = self.render_back(cx);
        let Some(library) = self.library.clone() else {
            return page_column().child(back).into_any_element();
        };
        let row = |file: &HubSettingsFile, cx: &mut Context<Self>| {
            let agent = library.agent(&file.agent_id).cloned().unwrap_or_default();
            let target = file_target(&file.path, &file.name, agent.name.clone());
            nav_row(
                &hp,
                SharedString::from(format!("agents-hub-settings-{}", file.path)),
                RowParts::new(file.name.clone())
                    .lead(lead_logo(&hp, &agent.icon, &agent.name))
                    .sub(format!("{} · {}", agent.name, file.path)),
                move |this, window, cx| this.open_view(HubView::File(target.clone()), window, cx),
                cx,
            )
        };
        let mine: Vec<AnyElement> = library
            .settings_files
            .iter()
            .filter(|file| !file.internal)
            .map(|file| row(file, cx))
            .collect();
        let internal: Vec<&HubSettingsFile> = library
            .settings_files
            .iter()
            .filter(|file| file.internal)
            .collect();
        let mut column = page_column()
            .child(back)
            .child(detail_head(
                &hp,
                Some(lead_icon(&hp, ICON_SETTINGS)),
                "Agent settings files",
                "Each agent's own settings: its model, permissions, hooks and the servers it reaches.",
                Vec::new(),
            ))
            .child(div().pt(px(10.0)).child(card(&hp, mine)));
        if !internal.is_empty() {
            let open = self.internal_files_open;
            let hover = super::super::native_modal_kit::hsla(hp.raised_hover);
            let toggle = div()
                .id("agents-hub-settings-internal")
                .w_full()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    this.internal_files_open = !this.internal_files_open;
                    cx.notify();
                }))
                .child(plain_row(
                    &hp,
                    RowParts::new(format!("Files agents keep for themselves · {}", internal.len()))
                        .lead(icon(
                            if open { ICON_CHEVRON_DOWN } else { ICON_CHEVRON_RIGHT },
                            16.0,
                            hp.muted,
                        ))
                        .sub("Agents write these on their own. Change them only when you know what they hold."),
                ))
                .into_any_element();
            let mut rows = vec![toggle];
            if open {
                rows.extend(internal.into_iter().map(|file| row(file, cx)));
            }
            column = column.child(div().pt(px(14.0)).child(card(&hp, rows)));
        }
        column.into_any_element()
    }

    /// Sharing between agents: the Agent Sync view under a back link.
    pub(crate) fn render_sharing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let back = self.render_back(cx);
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
                    .child(back)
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
