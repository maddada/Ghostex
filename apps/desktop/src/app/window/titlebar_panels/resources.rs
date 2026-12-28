//! Minimal Resources panel powered by gxserver's canonical `/api/readResources` snapshot
//! (CDXC:Resources 2026-12-17 DECISION: W582, Q1778–Q1781, Q1787–Q1789).
//!
//! Approved layout (`resources-popup-design.html`):
//! - Header + thin 3px memory meter (`Q1787`), amber dot only while memory is tight, hover on
//!   metrics shows RAM / `/tmp` / swap / free breakdown.
//! - Header buttons (`Q1788`): `i` (hover explains real PSS/footprint memory), Moon (1-click Sleep
//!   idle agents with GB estimate on hover), and `⋯` menu (Sort: Heaviest first / By project,
//!   Ask an agent…, Snooze alerts 2h when tight, Refresh).
//! - Quiet monochrome rows matching Ghostex's exact spacing (`656px`, `34px` header, `44px` rows,
//!   `22px` square action icons with hover tooltips explaining exactly what each button does).

use super::resources_tooltips::ResourceTooltipSpec;
use super::*;

/// Width of one action button slot in a resource row.
const RESOURCE_ACTION_SLOT_WIDTH: f32 = 24.0;
/// Agents visible above the collapsible "N more" bar in Heaviest first mode.
const VISIBLE_AGENTS_COLLAPSED: usize = 3;
/// Chats listed under an opened connector before its "N more chats" line.
const VISIBLE_CONNECTOR_CHATS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResourcesSortMode {
    Heaviest,
    ByProject,
}

#[derive(Clone, Debug)]
pub(crate) enum ResourceRowStatus {
    Pending(&'static str),
    Done(String),
}

struct ResourceSectionView<'a> {
    label: String,
    info_tip: Option<(&'static str, &'static str)>,
    rows: Vec<&'a ServerResourceRow>,
    extra_rows: Vec<&'a ServerResourceRow>,
}

impl GpuiTitlebarReadingPanel {
    pub(super) fn render_resources(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let GpuiTitlebarReadingPanelState::Resources {
            snapshot,
            loading,
            load_error,
            menu_open,
            toast,
            ..
        } = &self.state
        else {
            unreachable!();
        };

        let mut root = v_flex()
            .id("ghostex-gpui-resources-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                    if let GpuiTitlebarReadingPanelState::Resources { menu_open, .. } =
                        &mut this.state
                        && *menu_open
                    {
                        *menu_open = false;
                        cx.notify();
                    }
                }),
            )
            .child(self.render_resources_header(cx));

        if let Some(error) = load_error {
            let error_msg = error.clone();
            root = root.child(
                div().flex_shrink_0().p(px(10.0)).pb_0().child(
                    super::native_modal_kit::NoticeCard::new(
                        "ghostex-gpui-titlebar-resources-load-error",
                        "titlebar/alert-circle.svg",
                        "Couldn't read resources",
                    )
                    .body(error_msg)
                    .action(super::native_modal_kit::NoticeAction::primary(
                        "Try again",
                        super::native_modal_kit::bind_press(cx, |this: &mut Self, _window, cx| {
                            this.refresh_server_resources(true, cx);
                        }),
                    ))
                    .render(&resource_notice_colors()),
                ),
            );
        }

        let body_children = if let Some(snapshot) = snapshot {
            self.render_server_resource_sections(snapshot, cx)
        } else if *loading {
            vec![
                div()
                    .p(px(6.0))
                    .py(px(14.0))
                    .text_size(px(12.0))
                    .text_color(chrome_ink().opacity(0.54))
                    .child("Reading real memory usage…")
                    .into_any_element(),
            ]
        } else {
            vec![
                div()
                    .p(px(6.0))
                    .py(px(14.0))
                    .text_size(px(12.0))
                    .text_color(chrome_ink().opacity(0.54))
                    .child("No active processes found.")
                    .into_any_element(),
            ]
        };

        root = root
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .child(
                        v_flex()
                            .id("ghostex-gpui-titlebar-resources-scroll-area")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll_handle)
                            .p(px(10.0))
                            .pt(px(8.0))
                            .children(body_children),
                    )
                    .child(
                        Scrollbar::vertical(&self.scroll_handle)
                            .thickness(px(TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH)),
                    ),
            )
            .when(*menu_open, |this| {
                this.child(self.render_resources_more_menu(cx))
            })
            .when_some(toast.clone(), |this, message| {
                this.child(
                    div()
                        .absolute()
                        .bottom(px(12.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(RESOURCE_CARD_RADIUS))
                                .border_1()
                                .border_color(titlebar_popup_menu_border_color())
                                .bg(titlebar_popup_menu_background())
                                .shadow_md()
                                .text_size(px(12.0))
                                .text_color(chrome_ink().opacity(0.88))
                                .child(message),
                        ),
                )
            });

        root.into_any_element()
    }

    fn render_resources_header(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let GpuiTitlebarReadingPanelState::Resources {
            computer_name,
            snapshot,
            menu_open,
            idle_sleeping,
            ..
        } = &self.state
        else {
            unreachable!();
        };

        let host_label = snapshot
            .as_ref()
            .map(|s| s.machine.computer_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| computer_name.clone());

        let (idle_count, idle_mb, total_cpu, apps_mb, total_ram_mb, tight) = match snapshot {
            Some(s) => (
                s.machine.idle_sleep_count,
                s.machine.idle_sleep_mb,
                s.machine.total_cpu,
                s.machine.apps_and_agents_mb,
                s.machine.total_ram_mb,
                s.machine.memory_tight,
            ),
            None => (0, 0.0, 0.0, 0.0, 0.0, false),
        };

        let sleep_enabled = idle_count > 0 && !*idle_sleeping;
        let sleep_tip = if sleep_enabled {
            let noun = if idle_count == 1 {
                "1 idle agent".to_string()
            } else {
                format!("{idle_count} idle agents")
            };
            ResourceTooltipSpec::simple(
                format!("Sleep {noun}"),
                Some(format!(
                    "Frees about {}. Each wakes when you open it.",
                    format_gpui_resource_memory_compact(idle_mb)
                )),
            )
        } else {
            ResourceTooltipSpec::title_only("No idle agents")
        };

        let info_tip = ResourceTooltipSpec::simple(
            "Real memory",
            Some("Shared memory is counted once, so the rows add up to the total.".to_string()),
        );

        let metrics_tip = match snapshot {
            Some(s) => {
                let mut kv = vec![(
                    "Apps and agents".to_string(),
                    format_gpui_resource_memory_compact(s.machine.apps_and_agents_mb),
                )];
                if s.machine.tmpfs_is_ram && s.machine.tmpfs_mb >= 1.0 {
                    kv.push((
                        "/tmp files".to_string(),
                        format_gpui_resource_memory_compact(s.machine.tmpfs_mb),
                    ));
                }
                if s.machine.swap_used_mb >= 1.0 {
                    let swap_value = if s.machine.swap_total_mb >= 1.0 {
                        format!(
                            "{} / {}",
                            format_gpui_resource_memory_compact(s.machine.swap_used_mb),
                            format_gpui_resource_memory_compact(s.machine.swap_total_mb)
                        )
                    } else {
                        format_gpui_resource_memory_compact(s.machine.swap_used_mb)
                    };
                    kv.push(("Swap in use".to_string(), swap_value));
                }
                if s.machine.available_ram_mb >= 1.0 {
                    kv.push((
                        "Free".to_string(),
                        format_gpui_resource_memory_compact(s.machine.available_ram_mb),
                    ));
                }
                ResourceTooltipSpec {
                    title: if s.machine.memory_tight {
                        "Memory is tight".to_string()
                    } else {
                        "Memory is fine".to_string()
                    },
                    amber_dot: s.machine.memory_tight,
                    detail: None,
                    kv,
                }
            }
            None => ResourceTooltipSpec::title_only("Reading memory…"),
        };

        let header_used_mb = match snapshot {
            Some(s) if s.machine.used_ram_mb > 0.0 => s.machine.used_ram_mb,
            _ => apps_mb,
        };

        let memory_label = if total_ram_mb >= 1024.0 {
            format!(
                "{} / {}",
                format_gb_one_decimal(header_used_mb),
                format_gpui_resource_memory_compact(total_ram_mb)
            )
        } else {
            format_gpui_resource_memory_compact(header_used_mb)
        };

        let fill_fraction = if total_ram_mb > 0.0 {
            (header_used_mb / total_ram_mb).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let amber = if chrome_uses_light_appearance() {
            rgb(0xa8790a)
        } else {
            rgb(0xd2a024)
        };

        v_flex()
            .flex_shrink_0()
            .w_full()
            .child(
                h_flex()
                    .relative()
                    .h(px(TITLEBAR_POPUP_READING_HEADER_HEIGHT))
                    .flex_shrink_0()
                    .items_stretch()
                    .child(
                        resource_heading()
                            .child(titlebar_svg_icon(
                                TITLEBAR_ICON_DEVICE_DESKTOP,
                                18.0,
                                chrome_ink().opacity(0.96).into(),
                            ))
                            .child(ghostex_i18n::tr("Resources"))
                            .when(!host_label.is_empty(), |this| {
                                this.child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(chrome_ink().opacity(0.45))
                                        .child(crate::app::screenshot_mode::masked_string(
                                            host_label,
                                        )),
                                )
                            }),
                    )
                    .child(self.render_resource_header_icon_button(
                        "gpui-resources-info",
                        TITLEBAR_ICON_INFO,
                        false,
                        true,
                        info_tip,
                        cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                    ))
                    .child(self.render_resource_header_icon_button(
                        "gpui-resources-sleep-idle",
                        COMMAND_ICON_MOON,
                        false,
                        sleep_enabled,
                        sleep_tip,
                        cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_resources_sleep_idle(cx);
                        }),
                    ))
                    .child(self.render_resource_header_icon_button(
                        "gpui-resources-more",
                        "titlebar/dots.svg",
                        *menu_open,
                        true,
                        ResourceTooltipSpec::title_only("More"),
                        cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            if let GpuiTitlebarReadingPanelState::Resources { menu_open, .. } =
                                &mut this.state
                            {
                                *menu_open = !*menu_open;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(
                        h_flex()
                            .id("gpui-resources-header-metrics")
                            .flex_shrink_0()
                            .h_full()
                            .items_center()
                            .gap(px(12.0))
                            .border_l_1()
                            .border_color(chrome_ink().opacity(0.12))
                            .px(px(12.0))
                            .text_size(px(12.0))
                            .text_color(chrome_ink().opacity(0.72))
                            .tooltip(move |window, cx| metrics_tip.clone().build(window, cx))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(titlebar_svg_icon(
                                        "titlebar/cpu.svg",
                                        13.0,
                                        chrome_ink().opacity(0.62).into(),
                                    ))
                                    .child(format_gpui_resource_cpu_compact(total_cpu)),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .when(tight, |this| {
                                        this.child(
                                            div()
                                                .flex_shrink_0()
                                                .size(px(6.0))
                                                .rounded_full()
                                                .bg(amber),
                                        )
                                    })
                                    .child(titlebar_svg_icon(
                                        TITLEBAR_ICON_DEVICE_DESKTOP,
                                        13.0,
                                        chrome_ink().opacity(0.62).into(),
                                    ))
                                    .child(memory_label),
                            ),
                    ),
            )
            // Thin 3px memory meter directly beneath the header (Q1787: Header + thin meter).
            .child(
                div()
                    .w_full()
                    .h(px(3.0))
                    .bg(chrome_ink().opacity(0.10))
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(fill_fraction))
                            .rounded_r(px(2.0))
                            .bg(chrome_ink().opacity(0.50)),
                    ),
            )
            .into_any_element()
    }

    fn render_resource_header_icon_button(
        &self,
        id: &'static str,
        icon: &'static str,
        active: bool,
        enabled: bool,
        tooltip: ResourceTooltipSpec,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        h_flex()
            .id(id)
            .flex_shrink_0()
            .h_full()
            .w(px(TITLEBAR_POPUP_READING_HEADER_HEIGHT))
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(chrome_ink().opacity(0.12))
            .tooltip(move |window, cx| tooltip.clone().build(window, cx))
            .when(active, |this| this.bg(chrome_ink().opacity(0.14)))
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(chrome_ink().opacity(0.14)))
                    .on_mouse_down(MouseButton::Left, listener)
            })
            .when(!enabled, |this| this.opacity(0.45))
            .child(titlebar_svg_icon(
                icon,
                TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE,
                chrome_ink().opacity(0.82).into(),
            ))
            .into_any_element()
    }

    fn render_resources_more_menu(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let GpuiTitlebarReadingPanelState::Resources {
            sort,
            snapshot,
            machine_id,
            ..
        } = &self.state
        else {
            unreachable!();
        };
        let heavy = *sort == ResourcesSortMode::Heaviest;
        let tight = snapshot.as_ref().is_some_and(|s| s.machine.memory_tight);
        let ask_machine_id = machine_id.clone();

        let menu_item =
            |id: &'static str,
             icon: Option<&'static str>,
             label: &'static str,
             listener: Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>| {
                h_flex()
                    .id(id)
                    .h(px(28.0))
                    .px(px(10.0))
                    .gap(px(8.0))
                    .items_center()
                    .rounded(px(RESOURCE_CARD_RADIUS))
                    .text_size(px(13.0))
                    .text_color(chrome_ink().opacity(0.90))
                    .cursor_pointer()
                    .hover(|this| this.bg(chrome_ink().opacity(0.08)))
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        listener(event, window, cx);
                    })
                    .child(match icon {
                        Some(path) => {
                            titlebar_svg_icon(path, 15.0, chrome_ink().opacity(0.75).into())
                                .into_any_element()
                        }
                        None => div().flex_shrink_0().size(px(15.0)).into_any_element(),
                    })
                    .child(label)
            };

        let separator = || {
            div()
                .w_full()
                .h(px(13.0))
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.0)).bg(chrome_ink().opacity(0.12)))
        };

        v_flex()
            .id("gpui-resources-more-menu")
            .absolute()
            .top(px(TITLEBAR_POPUP_READING_HEADER_HEIGHT + 4.0))
            .right(px(120.0))
            .w(px(216.0))
            .p(px(6.0))
            .rounded(px(RESOURCE_PANEL_RADIUS))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .bg(titlebar_popup_menu_background())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(
                div()
                    .h(px(24.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .text_color(chrome_ink().opacity(0.55))
                    .child("Sort"),
            )
            .child(menu_item(
                "gpui-resources-sort-heavy",
                heavy.then_some("titlebar/check.svg"),
                "Heaviest first",
                Box::new(cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                    if let GpuiTitlebarReadingPanelState::Resources {
                        sort, menu_open, ..
                    } = &mut this.state
                    {
                        *sort = ResourcesSortMode::Heaviest;
                        *menu_open = false;
                        cx.notify();
                    }
                })),
            ))
            .child(menu_item(
                "gpui-resources-sort-project",
                (!heavy).then_some("titlebar/check.svg"),
                "By project",
                Box::new(cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                    if let GpuiTitlebarReadingPanelState::Resources {
                        sort, menu_open, ..
                    } = &mut this.state
                    {
                        *sort = ResourcesSortMode::ByProject;
                        *menu_open = false;
                        cx.notify();
                    }
                })),
            ))
            .child(separator())
            .child(menu_item(
                "gpui-resources-ask-agent",
                Some("titlebar/sparkles.svg"),
                "Ask an agent…",
                Box::new(
                    cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                        if let GpuiTitlebarReadingPanelState::Resources { menu_open, .. } =
                            &mut this.state
                        {
                            *menu_open = false;
                        }
                        let machine_id = ask_machine_id.clone();
                        defer_to_main_app(&this.main_app, cx, move |app, _window, cx| {
                            app.ask_agent_free_memory(&machine_id, cx);
                        });
                        this.close_popup(window, cx);
                    }),
                ),
            ))
            .when(tight, |this| {
                this.child(menu_item(
                    "gpui-resources-snooze-2h",
                    Some(COMMAND_ICON_MOON),
                    "Snooze alerts 2h",
                    Box::new(cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                        if let GpuiTitlebarReadingPanelState::Resources { menu_open, .. } =
                            &mut this.state
                        {
                            *menu_open = false;
                        }
                        this.run_resources_snooze_2h(cx);
                    })),
                ))
            })
            .child(menu_item(
                "gpui-resources-refresh",
                Some("titlebar/refresh.svg"),
                "Refresh",
                Box::new(cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                    if let GpuiTitlebarReadingPanelState::Resources { menu_open, .. } =
                        &mut this.state
                    {
                        *menu_open = false;
                    }
                    this.refresh_server_resources(true, cx);
                    this.show_resources_toast("Updated just now", cx);
                })),
            ))
            .into_any_element()
    }

    fn render_server_resource_sections(
        &self,
        snapshot: &ServerResourcesSnapshot,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let GpuiTitlebarReadingPanelState::Resources {
            sort,
            removed_ids,
            more_agents_open,
            ..
        } = &self.state
        else {
            unreachable!();
        };

        let active_rows: Vec<&ServerResourceRow> = snapshot
            .rows
            .iter()
            .filter(|row| !removed_ids.contains(&row.id))
            .collect();

        let sections: Vec<ResourceSectionView<'_>> = match sort {
            ResourcesSortMode::Heaviest => {
                let mut out = Vec::new();
                let tmp: Vec<&ServerResourceRow> = active_rows
                    .iter()
                    .copied()
                    .filter(|r| r.kind == ServerResourceRowKind::Tmp)
                    .collect();
                if !tmp.is_empty() {
                    out.push(ResourceSectionView {
                        label: "TEMP FILES".to_string(),
                        info_tip: Some((
                            "Temp files",
                            "/tmp lives in RAM on this computer, so its files use memory until removed.",
                        )),
                        rows: tmp,
                        extra_rows: Vec::new(),
                    });
                }
                let builds: Vec<&ServerResourceRow> = active_rows
                    .iter()
                    .copied()
                    .filter(|r| r.kind == ServerResourceRowKind::Build)
                    .collect();
                if !builds.is_empty() {
                    out.push(ResourceSectionView {
                        label: "BUILDS".to_string(),
                        info_tip: Some((
                            "Builds",
                            "Compilers and long commands agents started, detached rebuilds too.",
                        )),
                        rows: builds,
                        extra_rows: Vec::new(),
                    });
                }
                let apps: Vec<&ServerResourceRow> = active_rows
                    .iter()
                    .copied()
                    .filter(|r| r.kind == ServerResourceRowKind::App)
                    .collect();
                if !apps.is_empty() {
                    out.push(ResourceSectionView {
                        label: "APPS".to_string(),
                        info_tip: None,
                        rows: apps,
                        extra_rows: Vec::new(),
                    });
                }
                if !snapshot.connectors.is_empty() {
                    out.push(ResourceSectionView {
                        label: "CONNECTORS".to_string(),
                        info_tip: Some((
                            "Connectors",
                            "Every chat starts its own copy of each connector. Sleeping a chat ends its copies.",
                        )),
                        rows: snapshot.connectors.iter().collect(),
                        extra_rows: Vec::new(),
                    });
                }
                let agents: Vec<&ServerResourceRow> = active_rows
                    .iter()
                    .copied()
                    .filter(|r| {
                        matches!(
                            r.kind,
                            ServerResourceRowKind::Agent | ServerResourceRowKind::Orphan
                        )
                    })
                    .collect();
                if !agents.is_empty() {
                    let (visible, extra) = if agents.len() > VISIBLE_AGENTS_COLLAPSED {
                        (
                            agents[..VISIBLE_AGENTS_COLLAPSED].to_vec(),
                            agents[VISIBLE_AGENTS_COLLAPSED..].to_vec(),
                        )
                    } else {
                        (agents, Vec::new())
                    };
                    out.push(ResourceSectionView {
                        label: "AGENTS".to_string(),
                        info_tip: None,
                        rows: visible,
                        extra_rows: extra,
                    });
                }
                out
            }
            ResourcesSortMode::ByProject => {
                let mut by_project: HashMap<String, (String, Vec<&ServerResourceRow>)> =
                    HashMap::new();
                let mut this_computer: Vec<&ServerResourceRow> = Vec::new();
                for row in active_rows {
                    if let Some(project_id) = &row.project_id {
                        let title = row
                            .project_title
                            .clone()
                            .unwrap_or_else(|| "Project".to_string());
                        by_project
                            .entry(project_id.clone())
                            .or_insert_with(|| (title, Vec::new()))
                            .1
                            .push(row);
                    } else {
                        this_computer.push(row);
                    }
                }
                this_computer.extend(snapshot.connectors.iter());
                let mut grouped: Vec<(String, Vec<&ServerResourceRow>, f64)> = by_project
                    .into_values()
                    .map(|(title, rows)| {
                        let total_mb: f64 = rows.iter().map(|r| r.shown_memory_mb()).sum();
                        (title, rows, total_mb)
                    })
                    .collect();
                grouped.sort_by(|a, b| {
                    b.2.partial_cmp(&a.2)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.0.cmp(&b.0))
                });
                let mut out: Vec<ResourceSectionView<'_>> = grouped
                    .into_iter()
                    .map(|(title, rows, _)| ResourceSectionView {
                        label: title.to_uppercase(),
                        info_tip: None,
                        rows,
                        extra_rows: Vec::new(),
                    })
                    .collect();
                if !this_computer.is_empty() {
                    out.push(ResourceSectionView {
                        label: "THIS COMPUTER".to_string(),
                        info_tip: None,
                        rows: this_computer,
                        extra_rows: Vec::new(),
                    });
                }
                out
            }
        };

        if sections.is_empty() {
            return vec![
                div()
                    .p(px(4.0))
                    .py(px(10.0))
                    .text_size(px(12.0))
                    .text_color(chrome_ink().opacity(0.54))
                    .child("No active processes found.")
                    .into_any_element(),
            ];
        }

        let mut elements = Vec::with_capacity(sections.len());
        let mut row_index = 0usize;
        for (sec_idx, section) in sections.into_iter().enumerate() {
            let total_count = section.rows.len() + section.extra_rows.len();
            let total_mb: f64 = section
                .rows
                .iter()
                .chain(section.extra_rows.iter())
                .map(|r| self.effective_row_memory_mb(r))
                .sum();
            let has_cpu = section
                .rows
                .iter()
                .chain(section.extra_rows.iter())
                .any(|r| r.cpu.is_some());
            let total_cpu: f64 = section
                .rows
                .iter()
                .chain(section.extra_rows.iter())
                .filter_map(|r| self.effective_row_cpu(r))
                .sum();

            let mut row_els: Vec<AnyElement> = Vec::new();
            for row in &section.rows {
                row_els.push(self.render_server_resource_row(row, row_index, cx));
                row_index += 1;
            }
            if !section.extra_rows.is_empty() {
                if *more_agents_open {
                    for row in &section.extra_rows {
                        row_els.push(self.render_server_resource_row(row, row_index, cx));
                        row_index += 1;
                    }
                }
                let extra_count = section.extra_rows.len();
                let extra_mb: f64 = section
                    .extra_rows
                    .iter()
                    .map(|r| self.effective_row_memory_mb(r))
                    .sum();
                let open = *more_agents_open;
                row_els.push(
                    h_flex()
                        .id("gpui-resources-more-agents")
                        .h(px(30.0))
                        .px(px(9.0))
                        .gap(px(8.0))
                        .items_center()
                        .rounded(px(RESOURCE_CARD_RADIUS))
                        .text_size(px(12.0))
                        .text_color(chrome_ink().opacity(0.58))
                        .cursor_pointer()
                        .hover(|this| this.bg(chrome_ink().opacity(0.05)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                if let GpuiTitlebarReadingPanelState::Resources {
                                    more_agents_open,
                                    ..
                                } = &mut this.state
                                {
                                    *more_agents_open = !*more_agents_open;
                                    cx.notify();
                                }
                            }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .size(px(20.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(titlebar_svg_icon(
                                    if open {
                                        TITLEBAR_ICON_CHEVRON_DOWN
                                    } else {
                                        BROWSER_ICON_CHEVRON_RIGHT
                                    },
                                    12.0,
                                    chrome_ink().opacity(0.55).into(),
                                )),
                        )
                        .child(div().flex_1().child(if open {
                            "Show fewer".to_string()
                        } else {
                            format!("{extra_count} more")
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(106.0))
                                .flex()
                                .justify_center()
                                .child(format_gpui_resource_memory_compact(extra_mb)),
                        )
                        .into_any_element(),
                );
            }

            let info_icon = section.info_tip.map(|(title, detail)| {
                let spec = ResourceTooltipSpec::simple(title, Some(detail.to_string()));
                div()
                    .id(format!("gpui-resources-sec-info-{sec_idx}"))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .tooltip(move |window, cx| spec.clone().build(window, cx))
                    .child(titlebar_svg_icon(
                        TITLEBAR_ICON_INFO,
                        13.0,
                        chrome_ink().opacity(0.42).into(),
                    ))
            });

            elements.push(
                v_flex()
                    .w_full()
                    .when(sec_idx > 0, |this| this.mt(px(8.0)))
                    .child(
                        resource_section_heading()
                            .child(crate::app::screenshot_mode::masked_string(section.label))
                            .children(info_icon)
                            .child(
                                h_flex()
                                    .ml_auto()
                                    .gap(px(10.0))
                                    .text_color(chrome_ink().opacity(0.52))
                                    .when(has_cpu, |this| {
                                        this.child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(titlebar_svg_icon(
                                                    "titlebar/cpu.svg",
                                                    12.0,
                                                    chrome_ink().opacity(0.52).into(),
                                                ))
                                                .child(format_gpui_resource_cpu_compact(total_cpu)),
                                        )
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(titlebar_svg_icon(
                                                TITLEBAR_ICON_DEVICE_DESKTOP,
                                                12.0,
                                                chrome_ink().opacity(0.52).into(),
                                            ))
                                            .child(format_gpui_resource_memory_compact(total_mb)),
                                    )
                                    .child(
                                        div()
                                            .text_color(chrome_ink().opacity(0.38))
                                            .child(format!("{total_count}")),
                                    ),
                            ),
                    )
                    .child(v_flex().w_full().gap(px(7.0)).children(row_els))
                    .into_any_element(),
            );
        }
        elements
    }

    fn effective_row_memory_mb(&self, row: &ServerResourceRow) -> f64 {
        if let GpuiTitlebarReadingPanelState::Resources { row_statuses, .. } = &self.state
            && matches!(row_statuses.get(&row.id), Some(ResourceRowStatus::Done(_)))
            && row.kind != ServerResourceRowKind::Tmp
        {
            return 0.0;
        }
        row.shown_memory_mb()
    }

    fn effective_row_cpu(&self, row: &ServerResourceRow) -> Option<f64> {
        if let GpuiTitlebarReadingPanelState::Resources { row_statuses, .. } = &self.state
            && matches!(row_statuses.get(&row.id), Some(ResourceRowStatus::Done(_)))
        {
            return Some(0.0);
        }
        row.cpu
    }

    fn render_server_resource_row(
        &self,
        row: &ServerResourceRow,
        row_index: usize,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let GpuiTitlebarReadingPanelState::Resources {
            expanded_keys,
            row_statuses,
            confirm_sleep_row,
            machine_id,
            ..
        } = &self.state
        else {
            unreachable!();
        };

        let status = row_statuses.get(&row.id).cloned();
        let is_pending = matches!(status, Some(ResourceRowStatus::Pending(_)));
        let is_done = matches!(status, Some(ResourceRowStatus::Done(_)));
        let is_confirming_sleep = confirm_sleep_row.as_deref() == Some(row.id.as_str());
        let hide_chips = is_done && row.kind != ServerResourceRowKind::Tmp;
        // An agent's connectors have their own rows under CONNECTORS.
        let children: Vec<&ServerResourceChild> =
            row.children.iter().filter(|c| !c.connector).collect();
        let expandable = !children.is_empty() && !is_done;
        let open = expandable && expanded_keys.contains(&row.id);

        let subtitle = match &status {
            Some(ResourceRowStatus::Pending(msg)) => (*msg).to_string(),
            Some(ResourceRowStatus::Done(msg)) => msg.clone(),
            None if is_confirming_sleep => {
                "Active build running — click Sleep again to confirm".to_string()
            }
            None => row.subtitle.clone(),
        };

        let avatar = if let Some(agent_icon) =
            row.agent_id.as_deref().and_then(resources_agent_icon_key)
            && let Some(icon_path) = workspace_tab_agent_icon_path(agent_icon)
        {
            svg()
                .path(icon_path)
                .size(px(15.0))
                .text_color(chrome_agent_icon_color(agent_icon))
                .into_any_element()
        } else {
            titlebar_svg_icon(
                resources_row_icon_path(&row.icon),
                15.0,
                chrome_ink().opacity(0.82).into(),
            )
            .into_any_element()
        };

        let mut action_buttons: Vec<AnyElement> = Vec::new();
        if !is_pending {
            let row_clone = row.clone();
            let machine = machine_id.clone();

            // 1. Focus / Go to agent
            if row.can_focus && !(is_done && row.kind == ServerResourceRowKind::Build) {
                let focus_machine = machine.clone();
                let focus_project = row.owner_project_id.clone();
                let focus_session = row.owner_session_id.clone();
                let tip_detail = if row.kind == ServerResourceRowKind::Build {
                    row.owner_title
                        .as_ref()
                        .map(|t| format!("Opens {t}, which started it."))
                } else {
                    Some("Opens this agent.".to_string())
                };
                if let (Some(project_id), Some(session_id)) = (focus_project, focus_session) {
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-focus-{row_index}"),
                        "titlebar/focus-2.svg",
                        false,
                        ResourceTooltipSpec::simple("Go to agent", tip_detail),
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let machine = focus_machine.clone();
                            let project_id = project_id.clone();
                            let session_id = session_id.clone();
                            defer_to_main_app(&this.main_app, cx, move |app, _window, cx| {
                                app.focus_resources_session(&machine, project_id, session_id, cx);
                            });
                            this.close_popup(window, cx);
                        }),
                    ));
                }
            }

            if !is_done {
                // 2. Open /tmp (local only)
                if row.can_open_tmp && machine == ghostex_gx_core::LOCAL_MACHINE_ID {
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-open-tmp-{row_index}"),
                        "titlebar/folder-open.svg",
                        false,
                        ResourceTooltipSpec::title_only("Open /tmp"),
                        cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let _ = gpui_spawn_os_open(std::ffi::OsStr::new("/tmp"));
                            this.show_resources_toast("Opened /tmp", cx);
                        }),
                    ));
                }

                // 3. Clean safe /tmp files
                if row.can_clean_tmp {
                    let row_id = row.id.clone();
                    let tip = ResourceTooltipSpec::simple(
                        "Clean safe files",
                        row.clean_tooltip.clone().or_else(|| {
                            Some(
                                "Removes stale Ghostex and package caches. Files in use stay."
                                    .to_string(),
                            )
                        }),
                    );
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-clean-{row_index}"),
                        "titlebar/trash.svg",
                        false,
                        tip,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_resources_clean_tmp(row_id.clone(), cx);
                        }),
                    ));
                }

                // 4. Stop build
                if row.can_stop_build {
                    let stop_row = row_clone.clone();
                    let tip = ResourceTooltipSpec::simple(
                        "Stop build",
                        row.stop_tooltip
                            .clone()
                            .or_else(|| Some("Ends this build and tells its agent.".to_string())),
                    );
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-stop-{row_index}"),
                        "titlebar/player-stop.svg",
                        true,
                        tip,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_resources_stop_build(stop_row.clone(), cx);
                        }),
                    ));
                }

                // 5. Restart bloated agent (> 1 GB)
                if row.can_restart_agent {
                    let restart_row = row_clone.clone();
                    let tip = ResourceTooltipSpec::simple(
                        "Restart agent",
                        row.restart_tooltip
                            .clone()
                            .or_else(|| Some("Restarts this agent on the same chat.".to_string())),
                    );
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-restart-{row_index}"),
                        "titlebar/refresh.svg",
                        false,
                        tip,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_resources_restart_agent(restart_row.clone(), cx);
                        }),
                    ));
                }

                // 6. Sleep agent (terminal AND native chat, Q1780)
                if row.can_sleep {
                    let sleep_row = row_clone.clone();
                    let mem = format_gpui_resource_memory_compact(row.memory_mb);
                    let detail = if row.native_chat && row.has_active_build {
                        format!("Frees {mem}. Has an active build — click twice to confirm.")
                    } else {
                        format!("Frees {mem}. Wakes on the same chat when you open it.")
                    };
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-sleep-{row_index}"),
                        COMMAND_ICON_MOON,
                        false,
                        ResourceTooltipSpec::simple("Sleep", Some(detail)),
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_resources_sleep_session(sleep_row.clone(), cx);
                        }),
                    ));
                }

                // 7. Close agent (CDXC:Resources 2026-09-08 DECISION)
                if row.can_close {
                    let close_row = row_clone.clone();
                    action_buttons.push(self.render_resource_action_btn(
                        format!("gpui-res-close-{row_index}"),
                        COMMAND_ICON_XMARK,
                        true,
                        ResourceTooltipSpec::simple(
                            "Close agent",
                            Some("Ends it and closes its terminal.".to_string()),
                        ),
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_resources_close_session(close_row.clone(), cx);
                        }),
                    ));
                }
            }
        }

        let action_rail = h_flex()
            .flex_shrink_0()
            .min_w(px(RESOURCE_ACTION_SLOT_WIDTH * 3.0))
            .items_center()
            .justify_end()
            .children(action_buttons.into_iter().map(|button| {
                div()
                    .flex_shrink_0()
                    .flex()
                    .w(px(RESOURCE_ACTION_SLOT_WIDTH))
                    .items_center()
                    .justify_center()
                    .child(button)
            }));

        let toggle_key = row.id.clone();
        resource_row_frame()
            .id(format!("gpui-titlebar-resource-{row_index}"))
            .when(is_pending, |this| this.opacity(0.30))
            .when(is_done, |this| this.opacity(0.52))
            .child(
                resource_row_content()
                    .when(expandable, |this| {
                        this.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event: &MouseDownEvent, _window, cx| {
                                if let GpuiTitlebarReadingPanelState::Resources {
                                    expanded_keys,
                                    menu_open,
                                    ..
                                } = &mut this.state
                                {
                                    if *menu_open {
                                        *menu_open = false;
                                        cx.notify();
                                        return;
                                    }
                                    if !expanded_keys.remove(&toggle_key) {
                                        expanded_keys.insert(toggle_key.clone());
                                    }
                                    cx.notify();
                                }
                            }),
                        )
                    })
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .size(px(20.0))
                                    .items_center()
                                    .justify_center()
                                    .children(expandable.then(|| {
                                        titlebar_svg_icon(
                                            if open {
                                                TITLEBAR_ICON_CHEVRON_DOWN
                                            } else {
                                                BROWSER_ICON_CHEVRON_RIGHT
                                            },
                                            12.0,
                                            chrome_ink().opacity(0.55).into(),
                                        )
                                    })),
                            )
                            .child(resource_avatar_tile().child(avatar))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.0))
                                    .child(resource_name_text().child(
                                        crate::app::screenshot_mode::masked_string(
                                            row.title.clone(),
                                        ),
                                    ))
                                    .child(resource_detail_text().child(
                                        crate::app::screenshot_mode::masked_string(subtitle),
                                    )),
                            ),
                    )
                    .child(action_rail)
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .w(px(200.0))
                            .gap(px(8.0))
                            .child(match row.cpu {
                                Some(cpu) if !hide_chips => resource_metric_chip(
                                    "titlebar/cpu.svg",
                                    format_gpui_resource_cpu_compact(cpu),
                                    86.0,
                                ),
                                _ => div()
                                    .flex_shrink_0()
                                    .w(px(86.0))
                                    .h(px(24.0))
                                    .into_any_element(),
                            })
                            .child(if hide_chips {
                                div()
                                    .flex_shrink_0()
                                    .w(px(106.0))
                                    .h(px(24.0))
                                    .into_any_element()
                            } else {
                                resource_metric_chip(
                                    TITLEBAR_ICON_DEVICE_DESKTOP,
                                    format_gpui_resource_memory_compact(row.shown_memory_mb()),
                                    106.0,
                                )
                            }),
                    ),
            )
            .when(open, |this| {
                let all_key = format!("{}:all", row.id);
                let is_connector = children.iter().any(|c| c.owner_session_id.is_some());
                let shown = if is_connector && !expanded_keys.contains(&all_key) {
                    VISIBLE_CONNECTOR_CHATS
                } else {
                    children.len()
                };
                let hidden = children.get(shown..).unwrap_or_default();
                let more = (!hidden.is_empty()).then(|| {
                    let hidden_mb: f64 = hidden.iter().map(|c| c.memory_mb).sum();
                    h_flex()
                        .id(format!("gpui-resources-more-chats-{row_index}"))
                        .min_h(px(24.0))
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(12.0))
                        .text_color(chrome_ink().opacity(0.58))
                        .cursor_pointer()
                        .hover(|this| this.text_color(chrome_ink().opacity(0.86)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                if let GpuiTitlebarReadingPanelState::Resources {
                                    expanded_keys,
                                    ..
                                } = &mut this.state
                                {
                                    expanded_keys.insert(all_key.clone());
                                    cx.notify();
                                }
                            }),
                        )
                        .child(div().flex_1().child(format!("{} more chats", hidden.len())))
                        .child(resource_metric_chip(
                            TITLEBAR_ICON_DEVICE_DESKTOP,
                            format_gpui_resource_memory_compact(hidden_mb),
                            106.0,
                        ))
                });
                this.child(
                    v_flex()
                        .w_full()
                        .pb(px(8.0))
                        .pr(px(8.0))
                        .pl(px(64.0))
                        .children(children.iter().take(shown).enumerate().map(
                            |(child_index, child)| {
                                let go_to_chat = child
                                    .owner_project_id
                                    .clone()
                                    .zip(child.owner_session_id.clone())
                                    .map(|(project_id, session_id)| {
                                        let machine = machine_id.clone();
                                        self.render_resource_action_btn(
                                            format!("gpui-res-chat-{row_index}-{child_index}"),
                                            "titlebar/focus-2.svg",
                                            false,
                                            ResourceTooltipSpec::title_only("Go to agent"),
                                            cx.listener(
                                                move |this, _event: &MouseDownEvent, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    let machine = machine.clone();
                                                    let project_id = project_id.clone();
                                                    let session_id = session_id.clone();
                                                    defer_to_main_app(
                                                        &this.main_app,
                                                        cx,
                                                        move |app, _window, cx| {
                                                            app.focus_resources_session(
                                                                &machine, project_id, session_id,
                                                                cx,
                                                            );
                                                        },
                                                    );
                                                    this.close_popup(window, cx);
                                                },
                                            ),
                                        )
                                    });
                                let suffix = if let Some(pid) = child.pid {
                                    Some(format!("pid {pid}"))
                                } else {
                                    child.subtitle.clone()
                                };
                                h_flex()
                                    .min_h(px(24.0))
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .min_w_0()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(12.0))
                                            .text_color(chrome_ink().opacity(0.58))
                                            .child(crate::app::screenshot_mode::masked_string(
                                                child.label.clone(),
                                            ))
                                            .when_some(suffix, |this, s| {
                                                this.child(
                                                    div()
                                                        .ml(px(5.0))
                                                        .text_color(chrome_ink().opacity(0.40))
                                                        .child(s),
                                                )
                                            }),
                                    )
                                    .children(go_to_chat)
                                    .child(match child.cpu {
                                        Some(cpu) => resource_metric_chip(
                                            "titlebar/cpu.svg",
                                            format_gpui_resource_cpu_compact(cpu),
                                            86.0,
                                        ),
                                        None => div()
                                            .flex_shrink_0()
                                            .w(px(86.0))
                                            .h(px(24.0))
                                            .into_any_element(),
                                    })
                                    .child(resource_metric_chip(
                                        TITLEBAR_ICON_DEVICE_DESKTOP,
                                        format_gpui_resource_memory_compact(child.memory_mb),
                                        106.0,
                                    ))
                            },
                        ))
                        .children(more),
                )
            })
            .into_any_element()
    }

    fn render_resource_action_btn(
        &self,
        id: String,
        icon: &'static str,
        danger: bool,
        tooltip: ResourceTooltipSpec,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let light = chrome_uses_light_appearance();
        let button = if danger {
            h_flex()
                .id(id)
                .flex_shrink_0()
                .size(px(22.0))
                .items_center()
                .justify_center()
                .rounded(px(RESOURCE_CONTROL_RADIUS))
                .border_1()
                .border_color(chrome_ink().opacity(0.16))
                .bg(chrome_ink().opacity(0.14))
                .cursor_pointer()
                .hover(move |this| {
                    this.bg(rgb(0xdc2626).opacity(if light { 0.16 } else { 0.28 }))
                        .border_color(chrome_color(0xf87171, 0xc23b3b).opacity(0.45))
                })
        } else {
            resource_square_button(id)
        };
        button
            .tooltip(move |window, cx| tooltip.clone().build(window, cx))
            .on_mouse_down(MouseButton::Left, listener)
            .child(titlebar_svg_icon(
                icon,
                12.0,
                chrome_ink().opacity(0.90).into(),
            ))
            .into_any_element()
    }

    pub(crate) fn refresh_server_resources(&mut self, fresh: bool, cx: &mut gpui::Context<Self>) {
        let GpuiTitlebarReadingPanelState::Resources {
            machine_id,
            target,
            loading,
            load_error,
            ..
        } = &mut self.state
        else {
            return;
        };
        let machine_id = machine_id.clone();
        let target = target.clone();
        *loading = true;
        *load_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { fetch_server_resources_snapshot(&target, fresh) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let GpuiTitlebarReadingPanelState::Resources {
                    snapshot,
                    loading,
                    load_error,
                    ..
                } = &mut this.state
                {
                    *loading = false;
                    match result {
                        Ok(next) => {
                            store_server_resources_snapshot(&machine_id, &next);
                            *snapshot = Some(next);
                            *load_error = None;
                        }
                        Err(err) => {
                            *load_error = Some(err);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn show_resources_toast(&mut self, message: impl Into<String>, cx: &mut gpui::Context<Self>) {
        let message = message.into();
        if let GpuiTitlebarReadingPanelState::Resources {
            toast, toast_epoch, ..
        } = &mut self.state
        {
            *toast_epoch += 1;
            let epoch = *toast_epoch;
            *toast = Some(message);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(2200))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let GpuiTitlebarReadingPanelState::Resources {
                        toast, toast_epoch, ..
                    } = &mut this.state
                        && *toast_epoch == epoch
                    {
                        *toast = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn run_resources_stop_build(&mut self, row: ServerResourceRow, cx: &mut gpui::Context<Self>) {
        let GpuiTitlebarReadingPanelState::Resources {
            target,
            row_statuses,
            expanded_keys,
            ..
        } = &mut self.state
        else {
            return;
        };
        if matches!(
            row_statuses.get(&row.id),
            Some(ResourceRowStatus::Pending(_))
        ) {
            return;
        }
        let target = target.clone();
        row_statuses.insert(row.id.clone(), ResourceRowStatus::Pending("Stopping…"));
        expanded_keys.remove(&row.id);
        cx.notify();

        let payload = serde_json::json!({
            "action": "stopBuild",
            "label": row.title,
            "members": row.members,
            "projectId": row.owner_project_id,
            "sessionId": row.owner_session_id,
        });
        let row_id = row.id.clone();
        let fallback_mb = row.memory_mb;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_server_resources_action(&target, &payload) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let GpuiTitlebarReadingPanelState::Resources { row_statuses, .. } =
                    &mut this.state
                {
                    match result {
                        Ok(val) => {
                            let stopped_count = val["stoppedCount"].as_u64().unwrap_or(0);
                            let still_running = val["stillRunning"].as_u64().unwrap_or(0);
                            let freed_mb = val["freedBytes"]
                                .as_u64()
                                .map(|b| b as f64 / (1024.0 * 1024.0))
                                .unwrap_or(0.0);
                            if still_running > 0 {
                                row_statuses.remove(&row_id);
                                this.show_resources_toast(
                                    format!(
                                        "Stopped {stopped_count} processes; {still_running} still running"
                                    ),
                                    cx,
                                );
                            } else if stopped_count == 0 {
                                row_statuses.remove(&row_id);
                                this.show_resources_toast("Build already finished", cx);
                            } else {
                                let shown_mb = if freed_mb > 0.5 { freed_mb } else { fallback_mb };
                                row_statuses.insert(
                                    row_id,
                                    ResourceRowStatus::Done(format!(
                                        "Stopped · {} freed",
                                        format_gpui_resource_memory_compact(shown_mb)
                                    )),
                                );
                            }
                            this.refresh_server_resources(true, cx);
                        }
                        Err(err) => {
                            row_statuses.remove(&row_id);
                            this.show_resources_toast(format!("Couldn't stop: {err}"), cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_resources_clean_tmp(&mut self, row_id: String, cx: &mut gpui::Context<Self>) {
        let GpuiTitlebarReadingPanelState::Resources {
            target,
            row_statuses,
            ..
        } = &mut self.state
        else {
            return;
        };
        if matches!(
            row_statuses.get(&row_id),
            Some(ResourceRowStatus::Pending(_))
        ) {
            return;
        }
        let target = target.clone();
        row_statuses.insert(row_id.clone(), ResourceRowStatus::Pending("Cleaning…"));
        cx.notify();

        let payload = serde_json::json!({ "action": "cleanTmp" });
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_server_resources_action(&target, &payload) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let GpuiTitlebarReadingPanelState::Resources { row_statuses, .. } =
                    &mut this.state
                {
                    match result {
                        Ok(val) => {
                            let freed_mb = val["freedBytes"]
                                .as_u64()
                                .map(|b| b as f64 / (1024.0 * 1024.0))
                                .unwrap_or(0.0);
                            row_statuses.insert(
                                row_id,
                                ResourceRowStatus::Done(format!(
                                    "{} cleaned",
                                    format_gpui_resource_memory_compact(freed_mb)
                                )),
                            );
                            this.refresh_server_resources(true, cx);
                        }
                        Err(err) => {
                            row_statuses.remove(&row_id);
                            this.show_resources_toast(format!("Couldn't clean /tmp: {err}"), cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_resources_restart_agent(
        &mut self,
        row: ServerResourceRow,
        cx: &mut gpui::Context<Self>,
    ) {
        let (Some(project_id), Some(session_id)) =
            (row.owner_project_id.clone(), row.owner_session_id.clone())
        else {
            return;
        };
        let GpuiTitlebarReadingPanelState::Resources {
            target,
            row_statuses,
            ..
        } = &mut self.state
        else {
            return;
        };
        if matches!(
            row_statuses.get(&row.id),
            Some(ResourceRowStatus::Pending(_))
        ) {
            return;
        }
        let target = target.clone();
        row_statuses.insert(row.id.clone(), ResourceRowStatus::Pending("Restarting…"));
        cx.notify();

        let payload = serde_json::json!({
            "action": "restartAgent",
            "projectId": project_id,
            "sessionId": session_id,
            "leftoverMembers": row.members,
        });
        let row_id = row.id.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_server_resources_action(&target, &payload) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let GpuiTitlebarReadingPanelState::Resources { row_statuses, .. } =
                    &mut this.state
                {
                    match result {
                        Ok(_) => {
                            row_statuses
                                .insert(row_id, ResourceRowStatus::Done("Restarted".to_string()));
                            this.refresh_server_resources(true, cx);
                        }
                        Err(err) => {
                            row_statuses.remove(&row_id);
                            this.show_resources_toast(format!("Couldn't restart: {err}"), cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_resources_sleep_session(
        &mut self,
        row: ServerResourceRow,
        cx: &mut gpui::Context<Self>,
    ) {
        let (Some(project_id), Some(session_id)) =
            (row.owner_project_id.clone(), row.owner_session_id.clone())
        else {
            return;
        };
        let GpuiTitlebarReadingPanelState::Resources {
            target,
            row_statuses,
            expanded_keys,
            confirm_sleep_row,
            ..
        } = &mut self.state
        else {
            return;
        };
        if matches!(
            row_statuses.get(&row.id),
            Some(ResourceRowStatus::Pending(_))
        ) {
            return;
        }
        // Q1780: ask first before sleeping a native-chat session with an active build running.
        let already_confirmed = confirm_sleep_row.as_deref() == Some(row.id.as_str());
        if row.native_chat && row.has_active_build && !already_confirmed {
            *confirm_sleep_row = Some(row.id.clone());
            cx.notify();
            return;
        }
        *confirm_sleep_row = None;
        let target = target.clone();
        row_statuses.insert(row.id.clone(), ResourceRowStatus::Pending("Sleeping…"));
        expanded_keys.remove(&row.id);
        cx.notify();

        let payload = serde_json::json!({
            "action": "sleepSession",
            "projectId": project_id,
            "sessionId": session_id,
            "confirmed": already_confirmed,
        });
        let row_id = row.id.clone();
        let mem_mb = row.memory_mb;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_server_resources_action(&target, &payload) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let GpuiTitlebarReadingPanelState::Resources {
                    row_statuses,
                    confirm_sleep_row,
                    ..
                } = &mut this.state
                {
                    match result {
                        Ok(val) => {
                            if val["needsConfirm"].as_bool() == Some(true) {
                                row_statuses.remove(&row_id);
                                *confirm_sleep_row = Some(row_id);
                                this.show_resources_toast(
                                    "Active build running — click Sleep again to confirm",
                                    cx,
                                );
                            } else if val["slept"].as_bool() == Some(false) {
                                row_statuses.remove(&row_id);
                                this.show_resources_toast("Agent stayed awake", cx);
                                this.refresh_server_resources(true, cx);
                            } else {
                                row_statuses.insert(
                                    row_id,
                                    ResourceRowStatus::Done(format!(
                                        "Asleep · {} freed",
                                        format_gpui_resource_memory_compact(mem_mb)
                                    )),
                                );
                                this.refresh_server_resources(true, cx);
                            }
                        }
                        Err(err) => {
                            row_statuses.remove(&row_id);
                            this.show_resources_toast(format!("Couldn't sleep: {err}"), cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_resources_close_session(
        &mut self,
        row: ServerResourceRow,
        cx: &mut gpui::Context<Self>,
    ) {
        let GpuiTitlebarReadingPanelState::Resources {
            machine_id,
            row_statuses,
            removed_ids,
            expanded_keys,
            ..
        } = &mut self.state
        else {
            return;
        };
        if matches!(
            row_statuses.get(&row.id),
            Some(ResourceRowStatus::Pending(_))
        ) {
            return;
        }
        let machine = machine_id.clone();
        let row_id = row.id.clone();
        if machine == ghostex_gx_core::LOCAL_MACHINE_ID
            && let Some(session_id) = row.session_id.clone()
        {
            let panel = cx.weak_entity();
            // Once this click is over: drawn inside the main window, the panel holds it.
            defer_to_main_app(&self.main_app, cx, move |app, _window, cx| {
                if app.close_gpui_titlebar_resource_session(&session_id, cx) {
                    let _ = panel.update(cx, |panel, cx| panel.forget_closed_session(row_id, cx));
                }
            });
            return;
        }
        if let (Some(project_id), Some(session_id)) = (row.owner_project_id, row.owner_session_id) {
            row_statuses.insert(row_id.clone(), ResourceRowStatus::Pending("Closing…"));
            cx.notify();
            defer_to_main_app(&self.main_app, cx, move |app, _window, cx| {
                app.close_resources_remote_session(&machine, &project_id, &session_id, cx);
            });
            removed_ids.insert(row_id);
            cx.notify();
        }
    }

    /// The chat of `row_id` closed: its row goes.
    fn forget_closed_session(&mut self, row_id: String, cx: &mut gpui::Context<Self>) {
        if let GpuiTitlebarReadingPanelState::Resources {
            removed_ids,
            expanded_keys,
            ..
        } = &mut self.state
        {
            expanded_keys.remove(&row_id);
            removed_ids.insert(row_id);
            cx.notify();
        }
    }

    fn run_resources_sleep_idle(&mut self, cx: &mut gpui::Context<Self>) {
        let GpuiTitlebarReadingPanelState::Resources {
            target,
            idle_sleeping,
            ..
        } = &mut self.state
        else {
            return;
        };
        if *idle_sleeping {
            return;
        }
        *idle_sleeping = true;
        let target = target.clone();
        cx.notify();

        let payload = serde_json::json!({ "action": "sleepIdle" });
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_server_resources_action(&target, &payload) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let GpuiTitlebarReadingPanelState::Resources { idle_sleeping, .. } =
                    &mut this.state
                {
                    *idle_sleeping = false;
                }
                match result {
                    Ok(val) => {
                        let count = val["sleptCount"].as_u64().unwrap_or(0);
                        let mb = val["estimatedFreedMb"].as_f64().unwrap_or(0.0);
                        if count > 0 {
                            let noun = if count == 1 { "agent" } else { "agents" };
                            this.show_resources_toast(
                                format!(
                                    "{count} idle {noun} asleep · {} freed",
                                    format_gpui_resource_memory_compact(mb)
                                ),
                                cx,
                            );
                        } else {
                            this.show_resources_toast("No idle agents to sleep", cx);
                        }
                        this.refresh_server_resources(true, cx);
                    }
                    Err(err) => {
                        this.show_resources_toast(format!("Couldn't sleep idle: {err}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_resources_snooze_2h(&mut self, cx: &mut gpui::Context<Self>) {
        let GpuiTitlebarReadingPanelState::Resources { target, .. } = &self.state else {
            return;
        };
        let target = target.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { snooze_computer_load_memory(&target, 120) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        crate::app::computer_load_warning::refresh_soon();
                        this.show_resources_toast("Memory alerts snoozed for 2 hours", cx);
                    }
                    Err(err) => {
                        this.show_resources_toast(format!("Couldn't snooze: {err}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn format_gb_one_decimal(memory_mb: f64) -> String {
    let gb = (memory_mb.max(0.0) / 1024.0 * 10.0).round() / 10.0;
    format!("{gb:.1}")
}

fn resources_agent_icon_key(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "antigravity" => Some("antigravity-cli"),
        "opencode" => Some("opencode"),
        "neon-hub" => Some("neon"),
        "cursor" => Some("cursor-cli"),
        "copilot" => Some("copilot"),
        "grok" => Some("grok-build"),
        "hermes" => Some("hermes-agent"),
        "pi" => Some("pi"),
        "muse" => Some("muse"),
        _ => None,
    }
}

fn resources_row_icon_path(icon: &str) -> &'static str {
    match icon {
        "folder" => "titlebar/folder.svg",
        "cpu" => "titlebar/cpu.svg",
        "ghostex" => "titlebar/ghostex.svg",
        "desktop" => TITLEBAR_ICON_DEVICE_DESKTOP,
        "plug" => "modals/settings/plug-connected.svg",
        _ => "titlebar/terminal-2.svg",
    }
}
