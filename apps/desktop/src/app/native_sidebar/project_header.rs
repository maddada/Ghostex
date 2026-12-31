use super::drag::SidebarDropTarget;
use super::drag_source::SidebarDragSource;
use super::drop_lines::LineRow;
use super::project_tile::{ProjectMark, project_icon_element};
use super::{appearance::SidebarAppearance, drag::SidebarDrag, model::NativeSidebarGroup};
use crate::{
    GhostexGpuiApp,
    app::{consts::*, helpers::*},
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, img, px, rgb,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc, sync::Arc};

/// Width of the chevron slot at the header box's left edge: 16px glyph plus 2px, the 18px that used to hang outside the row.
pub(super) const PROJECT_HEADER_CHEVRON_GUTTER: f32 = 18.0;
/// How far the header box reaches left of where its parent places a row: the chevron slot minus the old 3px side margin, so the icon and name stay where they were.
pub(super) const PROJECT_HEADER_CHEVRON_INSET: f32 = PROJECT_HEADER_CHEVRON_GUTTER - 3.0;
/// Where the chevron's 16px box starts in the header box.
///
/// CDXC:Sidebar 2026-12-27 DECISION:
/// User: "please this chevron is too close to the left border edge of this item outline in the sidebar". The chevron keeps the room to the outline's left edge that the status dots have to its right edge; the icon and the name stay where they were. The Chief row (chief_row_view.rs) and the tree line under the chevron (session_group_tree.rs) follow it.
pub(super) const PROJECT_HEADER_CHEVRON_LEFT: f32 = 5.0;
/// How far a chat on its own line moves its title right to make room for its mark, which is centred where a project's chevron is (own_line.rs).
const LANE_TITLE_SHIFT: f32 = 3.0;

/// What the header of a chat on its own line (own_line.rs) has that a project's has not.
pub(super) struct LaneHeader {
    pub(super) view: Arc<ghostex_gx_core::LaneView>,
    /// The session the header stands for, a sidebar session id. It is dragged as that one.
    pub(super) lead: String,
    /// In the chevron's place.
    pub(super) mark: AnyElement,
    pub(super) focused: bool,
    pub(super) highlighted: bool,
    pub(super) visible: bool,
    pub(super) tooltip: ghostex_gx_core::ProjectTooltip,
    pub(super) open:
        Rc<dyn Fn(&mut GhostexGpuiApp, &mut gpui::Window, &mut gpui::Context<GhostexGpuiApp>)>,
}

/// A hidden lane while Show Hidden lists it.
const HIDDEN_LANE_OPACITY: f32 = 0.55;

/// How faint the chevron of a project with nothing to unfold is.
const DIMMED_CHEVRON_OPACITY: f32 = 0.35;

impl GhostexGpuiApp {
    /// CDXC:Projects 2026-09-17 DECISION:
    /// User: expanded projects show the same right-facing chevron rotated down, shifted 2px left.
    pub(crate) fn render_native_project_header(
        &self,
        group: &NativeSidebarGroup,
        hud: &Value,
        appearance: &SidebarAppearance,
        pinned: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let id = group.group_id.clone();
        let hover_id = id.clone();
        let drag_id = id.clone();
        let scale = appearance.scale;
        let gbot = group.gbot();
        let menu = match &gbot {
            Some(look) => {
                let mut spaces = self.native_sidebar.listed().map(|list| list.spaces.iter());
                let star = ghostex_gx_core::ACTIVE_SPACE_ID;
                let under_star = (spaces.as_mut())
                    .is_some_and(|spaces| spaces.any(|space| space.selected && space.id == star));
                super::gbots_rows::bot_header_menu(look, group, under_star)
            }
            None => group.menu.clone(),
        };
        let hovered = self.native_sidebar.hovered_group.as_ref() == Some(&id);
        let mut lane = self.own_line_header(group, hovered, appearance, cx);
        // None at all in a Space whose tile shows its first project's icon, so the names line up
        // at the left, as with Project icons off (CDXC:Spaces 2026-12-22 in gx-protocol space_icon.rs).
        let is_no_project = group.is_no_project;
        // A bot keeps its face, the one thing that tells it from a project.
        let show_icon = gbot.is_some()
            || (lane.is_none() || is_no_project)
                && hud["settings"]["showProjectIcons"].as_bool() != Some(false)
                && !self
                    .native_sidebar
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.hide_project_icons);
        let tooltip_span = self
            .native_sidebar
            .group_bounds
            .get(&id)
            .map(|header| super::tooltips::SidebarTooltipSpan {
                left: header.left().as_f32(),
                right: header.right().as_f32(),
            })
            .unwrap_or_else(|| self.native_sidebar_tooltip_span(scale));
        let icon_mark = ProjectMark::of_context(group.project_context.as_ref());
        // CDXC:MultiRepo 2026-11-27: a project that spans several repos draws stacked folders in
        // its icon's place (a favicon or an icon the user chose still wins). Its repo count is on the title's tooltip
        // (CDXC:MultiRepo 2026-12-05 in gx-core sidebar_view/project_tooltip.rs), not after the name.
        let repo_count = group
            .project_context
            .as_ref()
            .and_then(|project| project.get("repos"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        // Set only on a bot's row, which draws a gateway dot instead of git stats and counts.
        let bot_status = group.bot_status();
        // CDXC:Icons 2026-10-24 DECISION:
        // User chose "Keep the folder": a user-made session group's header draws a folder instead of its title's first letter, which made "Group 6" and a project named "g…" look alike. The letter tile (CDXC:Icons 2026-12-25 in project_tile.rs) stays for projects only.
        let folder_icon = group.owner_group_id.is_some();
        // A collapsed project draws as active when the focused session is in it, its session
        // groups included, which fold away with it.
        // A lane's header is a chat's row too, so it says itself when the user is there.
        let collapsed_active = lane.is_none()
            && group.collapsed
            && (group.is_active || group.holds_active_session_group);
        let highlighted = lane.as_ref().is_some_and(|lane| lane.highlighted);
        let shown_beside = lane.as_ref().is_some_and(|lane| lane.visible) && !highlighted;
        let look = super::open_in_flow::look();
        let hides_open = !collapsed_active && self.sidebar_project_hides_open(group);
        let is_hidden = lane.as_ref().is_some_and(|lane| lane.view.plan.hidden);
        // CDXC:Sidebar 2026-11-10 DECISION: Discord request (a user with many experimental projects): Advanced > Dim inactive projects fades the header of a project whose sessions are all asleep or closed, none working or waiting on the user, or that has none. Like a dimmed sleeping session, hovering the header brings it back to full strength so its buttons stay readable. The rule is gx-core `GroupSummary::inactive`; a session group, Main Hub and the project holding the focused session never dim.
        let dim_inactive = !hovered
            && lane.is_none()
            && !folder_icon
            && !group.is_active
            && !group.holds_active_session_group
            && group.summary["inactive"].as_bool() == Some(true)
            && hud["settings"]["dimInactiveProjects"].as_bool() == Some(true);
        let muted = group.summary["muted"] == true;
        let (drag_kind, drags_as) = match &lane {
            Some(lane) => ("session", lane.lead.clone()),
            None => ("group", id.clone()),
        };
        let dragged = SidebarDrag {
            kind: drag_kind,
            preview: super::drag::SidebarDragPreview::Row(super::row_drag::RowDragPreview {
                identity: match &lane {
                    Some(_) => super::row_drag::RowDragIdentity::Lane,
                    None => super::row_drag::RowDragIdentity::Project {
                        mark: icon_mark.clone(),
                        lettered: !(folder_icon || is_no_project || repo_count > 0),
                        show_icon,
                    },
                },
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
                count: 0,
            }),
            id: drags_as,
            title: group.title.clone(),
            scale,
            refused: Default::default(),
            hint: Default::default(),
            panes_only: false,
            selection: Default::default(),
        };
        // The chips draw each computer's icon (CDXC:RemoteMachines 2026-11-12 in gx-core
        // computer_icons.rs); the title's tooltip names the computers on its "On" row, each with
        // that icon (CDXC:Projects 2026-12-06 in gx-core sidebar_view/project_tooltip.rs).
        let computers: Vec<super::project_tooltip::TooltipComputer> = group
            .machine_names
            .iter()
            .map(|chip| super::project_tooltip::TooltipComputer {
                name: chip.name.clone(),
                icon: self
                    .sidebar_machine_icon_asset(&chip.machine_id)
                    .unwrap_or(crate::app::window::native_modal_kit::ComputerGlyph::PLAIN),
                hidden: chip.hidden,
            })
            .collect();
        let title_text = group.title.clone();
        let tooltip = match &group.title_tooltip {
            _ if gbot.is_some() => gbot.as_ref().map(|look| ghostex_gx_core::ProjectTooltip {
                title: super::gbots_space::header_tooltip(look, group),
                ..Default::default()
            }),
            Some(tooltip) => Some(tooltip.clone()),
            None if !computers.is_empty() => Some(ghostex_gx_core::ProjectTooltip {
                title: group.title.clone(),
                ..Default::default()
            }),
            None => None,
        };
        let title = if let Some(editor) = self
            .native_sidebar
            .name_editor
            .as_ref()
            .filter(|editor| matches!(editor.kind, "group" | "project") && editor.id == id)
        {
            div()
                .flex_1()
                .min_w_0()
                // The field's own right-click menu opens, not the row's (window/text_field_menu.rs).
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_action(
                    cx.listener(|app, _: &gpui_component::input::Escape, _, cx| {
                        cx.stop_propagation();
                        app.finish_native_sidebar_rename(false, cx);
                    }),
                )
                .child(gpui_component::input::Input::new(&editor.input).h(px(24.0 * scale)))
                .into_any_element()
        } else {
            div()
                .id(format!("native-project-title-{id}"))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .font_weight(gpui::FontWeight::LIGHT)
                .gap(px(5.0 * scale))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        // Masked in Broadcast mode like session titles (sessions.rs).
                        .child(crate::app::screenshot_mode::masked_string(
                            title_text.clone(),
                        )),
                )
                .when_some(
                    lane.as_ref().map(|lane| lane.tooltip.clone()),
                    |title, tooltip| {
                        title.when(
                            self.native_sidebar.pointer_inside
                                && self.native_sidebar.menu.is_none()
                                && !cx.has_active_drag(),
                            |row| {
                                row.managed_discrete_tooltip_with_placement(
                                    tooltip_span.placement(),
                                    appearance.tooltip_delay,
                                    move |window, cx| {
                                        super::project_tooltip::project_tooltip(
                                            tooltip.clone(),
                                            Vec::new(),
                                            tooltip_span,
                                            scale,
                                            window,
                                            cx,
                                        )
                                    },
                                )
                            },
                        )
                    },
                )
                .children(self.only_coordinator_crown(group, tooltip_span, appearance, cx))
                .children(group.machine_names.iter().filter_map(|chip| {
                    let visible =
                        !super::computer_mark::hide_computer_icon_until_hover(hud) || hovered;
                    self.project_machine_toggle(
                        &id,
                        chip,
                        group.machine_names.len() > 1,
                        visible,
                        tooltip_span,
                        appearance,
                        cx,
                    )
                }))
                // The slashed computer of a project whose folder is missing (folder_mark.rs).
                .children(self.render_project_folder_mark(group, tooltip_span, appearance, cx))
                // The folder count chip of a project with extra folders (project_folders.rs).
                .children(self.render_project_folders_chip(group, tooltip_span, appearance, cx))
                .when_some(tooltip, |title, tooltip| {
                    title.when(
                        self.native_sidebar.pointer_inside
                            && self.native_sidebar.menu.is_none()
                            // The missing folder's popover hangs right under it (folder_mark.rs).
                            && self.native_sidebar.folder_popover.is_none()
                            && !cx.has_active_drag(),
                        |row| {
                            row.managed_discrete_tooltip_with_placement(
                                tooltip_span.placement(),
                                appearance.tooltip_delay,
                                move |window, cx| {
                                    super::project_tooltip::project_tooltip(
                                        tooltip.clone(),
                                        computers.clone(),
                                        tooltip_span,
                                        scale,
                                        window,
                                        cx,
                                    )
                                },
                            )
                        },
                    )
                })
                .into_any_element()
        };
        let always_new = header_new_session_always_shown(hud);
        let actions = match &gbot {
            Some(look) => super::gbots_rows::bot_header_actions(look, group, &menu),
            None => group.header_actions.clone(),
        };
        // Its first click goes there, so its chevron is the fold's own button.
        let goes_there = group.click_goes_there(hud);
        let mark = lane
            .as_mut()
            .map(|lane| std::mem::replace(&mut lane.mark, div().into_any_element()));
        let open_lane = lane.as_ref().map(|lane| lane.open.clone());
        let only_coordinator = group.only_coordinator.clone();
        let opens_coordinator = only_coordinator.clone();
        let nothing_to_unfold = group.nothing_to_unfold;
        // The project's coordinator has no row to go to then, so the header is its row.
        let stands_for = lane
            .as_ref()
            .map(|lane| lane.lead.clone())
            .or_else(|| only_coordinator.clone().filter(|_| nothing_to_unfold));
        let fold_toggle = json!({"type": "toggleGroup", "groupId": id});
        let arrow_toggle = fold_toggle.clone();
        // Where this header (or its pinned copy) was painted: its menus hang below it (menus.rs).
        let header_bounds = Rc::new(Cell::new(None::<gpui::Bounds<gpui::Pixels>>));
        // CDXC:Projects 2026-09-18 DECISION:
        // User: the project header row has the same insets, side padding, rounding, and hover fill as a session card.
        h_flex()
            .id(format!("native-sidebar-project-{id}"))
            .role(gpui::Role::TreeItem)
            .aria_label(title_text.clone())
            .when_some(lane.as_ref(), |row, lane| {
                let status = &lane.view.status;
                let says = [
                    ("waiting for approval", status.approval),
                    ("needs an answer", status.question),
                    ("finished", status.attention),
                    ("working", status.working),
                ];
                let says = says.into_iter().find(|(_, is)| *is);
                row.aria_selected(lane.focused)
                    .when_some(says, |row, (says, _)| row.aria_description(says))
            })
            .when(!nothing_to_unfold, |row| {
                row.aria_expanded(!group.collapsed)
            })
            .relative()
            .h(px(30.0 * scale))
            .ml(px(-PROJECT_HEADER_CHEVRON_INSET * scale))
            .mr(px(3.0 * scale))
            .pl(px((5.0
                + PROJECT_HEADER_CHEVRON_GUTTER
                + if lane.is_some() && !show_icon {
                    LANE_TITLE_SHIFT
                } else {
                    0.0
                })
                * scale))
            .pr(px(6.0 * scale))
            .gap(px(10.0 * scale))
            .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
            .cursor_default()
            .when(group.is_stale, |row| row.opacity(0.55))
            .when(is_hidden && !hovered, |row| {
                row.opacity(HIDDEN_LANE_OPACITY)
            })
            .when(lane.is_some(), |row| {
                row.text_color(chrome_color(0xd8d8d8, 0x292929))
            })
            .when(!highlighted, |row| {
                row.hover(|row| row.bg(appearance.session_hover))
            })
            .when(shown_beside, |row| row.bg(appearance.visible))
            .when(highlighted, |row| {
                row.bg(appearance.session_selected)
                    .child(super::decorations::session_outline(appearance))
            })
            .when_some(
                self.native_sidebar
                    .reveal_flash
                    .as_ref()
                    .filter(|(revealed, _)| stands_for.as_ref() == Some(revealed))
                    .map(|(_, start)| *start),
                |row, start| row.child(super::scroll::reveal_flash(start, scale)),
            )
            .when(stands_for.is_some() && !pinned, |row| {
                row.on_prepaint(self.lane_header_probe(&id, stands_for.clone(), scale, cx))
            })
            .on_prepaint({
                let header_bounds = header_bounds.clone();
                let (hint_rows, id) = (self.native_sidebar.hint_rows.clone(), id.clone());
                move |bounds, _, _| {
                    header_bounds.set(Some(bounds));
                    hint_rows.note(&id, bounds);
                }
            })
            .child(self.native_sidebar.header_hover.probe(hover_id))
            // Its popover hangs under the list's header, not the pinned copy (folder_mark.rs).
            .when(!pinned, |row| {
                row.children(self.render_project_folder_popover(group, appearance, cx))
            })
            // CDXC:Projects 2026-10-06 DECISION:
            // User: "Make the chevron to the left of the project part of the button, not outside it". The chevron sits inside the header's hover/selected box at its left edge and is not a hit area of its own: a click on it is the row's click, which expands/collapses the project, and a drag from it moves the project. This supersedes the 2026-09-19 separate chevron button hanging outside the row.
            // Since 2026-12-28 the chevron is the fold's own button on a project whose click opens its only chat (CDXC:Projects in gx-core sidebar_view/assemble.rs `mark_only_coordinators`), as on a chat's own line; a drag from it still moves the project. With nothing to unfold it is dimmed and part of the row again (CDXC:Projects 2026-12-29 there).
            .child(match mark {
                Some(mark) => mark,
                None => {
                    let chevron = gpui::svg()
                        .path(COMMAND_ICON_CHEVRON_RIGHT)
                        .size(px(16.0 * scale))
                        .text_color(appearance.muted)
                        .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                            if group.collapsed { 0.0 } else { 0.25 },
                        )));
                    match &only_coordinator {
                        _ if nothing_to_unfold => self
                            .dimmed_chevron(group, chevron, tooltip_span, appearance, cx)
                            .into_any_element(),
                        _ if goes_there || only_coordinator.is_some() => {
                            super::own_line::fold_slot(&group.group_id, group.collapsed, appearance)
                                .child(chevron)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.dispatch_native_sidebar_ui(fold_toggle.clone(), cx);
                                }))
                                .into_any_element()
                        }
                        _ => div()
                            .absolute()
                            .left(px(PROJECT_HEADER_CHEVRON_LEFT * scale))
                            .top(px(7.0 * scale))
                            .child(chevron)
                            .into_any_element(),
                    }
                }
            })
            .when(lane.as_ref().is_some_and(|lane| lane.view.draft), |row| {
                row.child(super::decorations::composer_draft_dot(scale))
            })
            .when(show_icon, |row| {
                row.child(match icon_mark.as_ref() {
                    // CDXC:Projects 2026-11-27 DECISION: User approved the option C mockup: No project's header draws the outlined chat bubble (message.svg), not a letter tile.
                    _ if is_no_project => gpui::svg()
                        .path("titlebar/message.svg")
                        .size(px(16.0 * scale))
                        .flex_shrink_0()
                        .text_color(appearance.muted)
                        .into_any_element(),
                    _ if folder_icon => gpui::svg()
                        .path("titlebar/folder.svg")
                        .size(px(16.0 * scale))
                        .flex_shrink_0()
                        .text_color(appearance.muted)
                        .into_any_element(),
                    None if repo_count > 0 => gpui::svg()
                        .path("titlebar/folders.svg")
                        .size(px(16.0 * scale))
                        .flex_shrink_0()
                        .text_color(appearance.muted)
                        .into_any_element(),
                    _ if bot_status.is_some() => letter_tile(
                        &group.title,
                        super::bots::hermes_color(),
                        rgb(0x111111).into(),
                        scale,
                    ),
                    // Projects only: since 2026-10-24 a session group's header keeps the folder (CDXC:Icons 2026-10-24 above).
                    mark => project_icon_element(mark, &group.title, appearance.light, scale),
                })
            })
            .when(dim_inactive, |row| row.opacity(0.5))
            .when(muted && !hovered && !dim_inactive, |row| {
                row.opacity(super::muted::MUTED_OPACITY)
            })
            .when(collapsed_active, |row| {
                row.bg(appearance.selected)
                    .child(super::decorations::selected_outline(appearance))
            })
            .when(
                hides_open && look == super::open_in_flow::Look::Box,
                |row| {
                    row.bg(super::open_in_flow::open_fill(appearance, hovered))
                        .child(super::open_in_flow::open_outline(appearance))
                },
            )
            .when(
                (hides_open || collapsed_active) && look == super::open_in_flow::Look::Bar,
                |row| row.child(super::open_in_flow::open_bar(appearance, collapsed_active)),
            )
            .when(cx.has_active_drag(), |row| {
                let header = LineRow::Header {
                    group: id.clone(),
                    pinned,
                };
                row.child(self.native_sidebar.drop_lines.note(header, scale, 0.0, 0.0))
            })
            .child(title)
            .when(muted && !hovered, |row| {
                row.child(super::muted::crossed_bell(13.0 * scale, appearance.muted))
            })
            .when_some(bot_status, |row, status| {
                row.child(super::bots::bot_status_dot(status, appearance))
            })
            .when(!hovered && bot_status.is_none(), |row| {
                // The status dots' ring is the fill the header sits on (status.rs
                // `session_row_ring`): the sidebar or a collapsed active project's selection.
                let base = titlebar_background();
                let ring = if collapsed_active {
                    base.blend(appearance.selected)
                } else {
                    base
                };
                match &lane {
                    Some(lane) => {
                        let status = &lane.view.status;
                        row.when(status.any(), |row| {
                            row.child(super::status::folded_status_indicator(
                                status.working,
                                status.attention,
                                status.background_work,
                                status.question,
                                status.approval,
                                scale,
                                super::status::session_row_ring(
                                    appearance,
                                    highlighted,
                                    lane.visible,
                                    None,
                                    false,
                                ),
                            ))
                        })
                    }
                    None => row.children(super::project_status::project_status(
                        group, hud, appearance, ring,
                    )),
                }
            })
            .when(hovered || always_new, |row| {
                row.child(
                    h_flex()
                        .id(format!("native-project-actions-{id}"))
                        .h_full()
                        .gap(px(2.0 * scale))
                        .flex_shrink_0()
                        // Same as the session card's buttons (hover_actions.rs): reaching them closes the title's tooltip.
                        .on_hover(|hovered, window, cx| {
                            if *hovered {
                                gpui_component::Root::hide_tooltip(window, cx);
                            }
                        })
                        .children(
                            actions
                                .iter()
                                .enumerate()
                                .filter(|(_, item)| {
                                    hovered || item["startsSession"].as_bool() == Some(true)
                                })
                                .map(|(index, item)| {
                                    let label = item["label"].as_str().unwrap_or("").to_owned();
                                    let command = item.get("command").cloned();
                                    let children = item.get("children").cloned();
                                    let header_bounds = header_bounds.clone();
                                    let button_owner = super::menus::MenuOwner::default();
                                    let trigger_id = format!("project:{id}:{label}");
                                    // CDXC:AgentLauncher 2026-09-18 DECISION:
                                    // User: no gap between the last-used agent button and the Select agent chevron; the two halves join into one split button like the React header (24px action, 17px chevron, only the outer corners rounded).
                                    let split = item["split"].as_str();
                                    let row_menu = item["icon"] == "dots";
                                    let image = item["imageDataUrl"].as_str().and_then(|value| {
                                        super::images::agent_image(
                                            value,
                                            item["agentIcon"].as_str(),
                                            appearance.light,
                                        )
                                    });
                                    let glyph = match image {
                                        Some(image) => {
                                            img(image).size(px(14.0 * scale)).into_any_element()
                                        }
                                        None => gpui::svg()
                                            .path(gpui_sidebar_command_icon_asset_path(
                                                item["icon"].as_str(),
                                            ))
                                            .size(px(14.0 * scale))
                                            .text_color(appearance.muted)
                                            .into_any_element(),
                                    };
                                    div()
                                .on_prepaint(super::menus::record_menu_owner(&button_owner))
                                .id(format!("native-project-action-{id}-{index}"))
                                .role(gpui::Role::Button)
                                .aria_label(label.clone())
                                .h(px(22.0 * scale))
                                .w(px(match split {
                                    Some("start") => 24.0,
                                    Some("end") => 17.0,
                                    _ => 22.0,
                                } * scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .map(|button| match split {
                                    Some("start") => button.rounded_l(px(4.0 * scale)),
                                    Some("end") => {
                                        button.rounded_r(px(4.0 * scale)).ml(px(-2.0 * scale))
                                    }
                                    _ => button.rounded(px(4.0 * scale)),
                                })
                                .cursor_pointer()
                                .hover(|button| button.bg(appearance.hover))
                                .child(glyph)
                                .when(
                                    self.native_sidebar.pointer_inside
                                        && self.native_sidebar.menu.is_none()
                                        && !cx.has_active_drag(),
                                    |row| {
                                        // CDXC:Sidebar 2026-09-23 DECISION: User: header button tooltips "appear below and aligned to the left not to the right (so they stay within the bounds of the sidebar)". The bubble's right edge lines up with the button and it grows leftward; the session card's buttons (hover_actions.rs) do the same.
                                        // The binding is read here, not in gx-core, so it follows the user's Settings > Hotkeys.
                                        let tooltip = match item["hotkey"].as_str().and_then(
                                            crate::app::hotkeys::gpui_configured_hotkey_label,
                                        ) {
                                            Some(shortcut) => format!("{label} ({shortcut})"),
                                            None => label.clone(),
                                        };
                                        row.managed_discrete_tooltip_with_placement(
                                            ManagedTooltipPlacement::BelowLeft,
                                            appearance.tooltip_delay,
                                            move |window, cx| {
                                                super::tooltips::sidebar_style_tooltip(
                                                    tooltip.clone(),
                                                    window,
                                                    cx,
                                                )
                                            },
                                        )
                                    },
                                )
                                .on_click(cx.listener(
                                    move |app, event: &gpui::ClickEvent, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(children) = &children {
                                            Self::show_native_sidebar_menu_hung(
                                                children,
                                                header_bounds.get(),
                                                // The ⋯ opens the row's own menu, where a right-click opens it.
                                                if row_menu {
                                                    None
                                                } else {
                                                    button_owner.get()
                                                },
                                                Some((
                                                    trigger_id.clone(),
                                                    super::menus::press_position(event),
                                                )),
                                                event.position(),
                                                scale,
                                                window,
                                                cx,
                                            );
                                        } else if let Some(command) = &command {
                                            let command = command.clone();
                                            app.dispatch_native_sidebar_ui(command, cx);
                                        }
                                    },
                                ))
                                }),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        header_bounds.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .sidebar_drag_source(dragged, cx)
            .sidebar_drop_target("group", drag_id, None, cx)
            .on_click(
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    // Selecting is for the chats under it.
                    let modifiers = event.modifiers();
                    let selecting = !nothing_to_unfold
                        && (modifiers.shift || modifiers.platform || modifiers.control);
                    if let Some(open) = &open_lane {
                        if !selecting {
                            open(app, window, cx);
                        }
                        return;
                    }
                    if goes_there && !selecting && app.go_to_header(&id, window, cx) {
                        app.sidebar_keyboard_follow_opened(event, window, cx);
                        return;
                    }
                    let opens = opens_coordinator.as_ref();
                    let Some(coordinator) =
                        opens.filter(|_| !selecting && (!goes_there || nothing_to_unfold))
                    else {
                        let toggle = json!({"type": "toggleGroup", "groupId": id});
                        app.dispatch_native_sidebar_ui(toggle, cx);
                        return;
                    };
                    app.open_own_line(coordinator, window, cx);
                    app.sidebar_keyboard_follow_opened(event, window, cx);
                }),
            )
            // Enter and Space are the click, which opens the chat here, so Left and Right fold.
            .when(
                goes_there || only_coordinator.is_some() && !nothing_to_unfold,
                |row| {
                    let (collapsed, toggle) = (group.collapsed, arrow_toggle);
                    row.on_key_down(cx.listener(move |app, event: &gpui::KeyDownEvent, _, cx| {
                        let folds = match event.keystroke.key.as_str() {
                            "left" => !collapsed,
                            "right" => collapsed,
                            _ => return,
                        };
                        if !event.keystroke.modifiers.modified() {
                            cx.stop_propagation();
                            if folds {
                                app.dispatch_native_sidebar_ui(toggle.clone(), cx);
                            }
                        }
                    }))
                },
            )
            // The header in the list is the stop; its pinned copy only mirrors it (sticky.rs).
            .when(!pinned, |row| {
                self.sidebar_focus_stop(
                    row,
                    super::focus_order::project_header_stop_key(&group.group_id),
                    super::focus_order::SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// The crown of a project whose click opens its coordinator, its only chat (CDXC:Projects
    /// 2026-12-29 in gx-core sidebar_view/assemble.rs `mark_only_coordinators`). A click on it is
    /// the row's; a right-click opens the coordinator's own menu, which has no row while the
    /// project is folded.
    fn only_coordinator_crown(
        &self,
        group: &NativeSidebarGroup,
        tooltip_span: super::tooltips::SidebarTooltipSpan,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        // Unfolded, the coordinator's own row below has it.
        let only = group
            .only_coordinator
            .as_ref()
            .filter(|_| group.collapsed)?;
        let session = group.sessions.iter().find(|row| &row.session_id == only)?;
        let scale = appearance.scale;
        let main = super::threads::is_main_coordinator(session);
        let says = match main {
            true => "Showing main coordinator",
            false => "Showing coordinator",
        };
        let row = session.clone();
        let crown = div()
            .id(format!("native-project-crown-{}", group.group_id))
            .size(px(16.0 * scale))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .aria_label(says)
            .child(super::threads::coordinator_icon(appearance, false, main))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // The selection's menu would open instead, as on a chat's own row.
                    let clear = json!({
                        "type": "selectSession", "mode": "clear", "sessionId": row.session_id,
                    });
                    app.dispatch_native_sidebar_ui(clear, cx);
                    let menu = row.details.get("menu").unwrap_or(&Value::Null);
                    let at = event.position;
                    Self::show_native_sidebar_context_menu(menu, None, at, scale, window, cx);
                }),
            );
        Some(
            self.header_hint(crown, says, tooltip_span, appearance, cx)
                .into_any_element(),
        )
    }

    /// The chevron of a project with nothing to unfold: no button, a click on it is the row's.
    fn dimmed_chevron(
        &self,
        group: &NativeSidebarGroup,
        chevron: gpui::Svg,
        tooltip_span: super::tooltips::SidebarTooltipSpan,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let slot = div()
            .id(format!("native-project-no-fold-{}", group.group_id))
            .absolute()
            .left(px(PROJECT_HEADER_CHEVRON_LEFT * appearance.scale))
            .top(px(7.0 * appearance.scale))
            .child(chevron.opacity(DIMMED_CHEVRON_OPACITY));
        let says = "Only the coordinator is in here";
        self.header_hint(slot, says, tooltip_span, appearance, cx)
    }

    fn header_hint(
        &self,
        element: gpui::Stateful<gpui::Div>,
        says: &'static str,
        tooltip_span: super::tooltips::SidebarTooltipSpan,
        appearance: &SidebarAppearance,
        cx: &gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = appearance.scale;
        let shows = self.native_sidebar.pointer_inside
            && self.native_sidebar.menu.is_none()
            && !cx.has_active_drag();
        element.when(shows, |element| {
            element.managed_discrete_tooltip_with_placement(
                tooltip_span.placement(),
                appearance.tooltip_delay,
                move |window, cx| {
                    let says = ghostex_i18n::tr(says).to_string();
                    super::tooltips::sidebar_tooltip(says, tooltip_span, scale, window, cx)
                },
            )
        })
    }

    /// A lane's header is the row of its `lead`: a notice about that session sits beside it, and
    /// bringing the session on screen brings the header there. So does going to a chat that is
    /// folded away in the lane, which is asked for by the lane's group.
    fn lane_header_probe(
        &self,
        group_id: &str,
        lead: Option<String>,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static {
        let (view, group_id) = (cx.weak_entity(), group_id.to_string());
        move |bounds, window, cx| {
            let _ = view.update(cx, |app, cx| {
                if let Some(lead) = &lead {
                    let known = &mut app.native_sidebar.session_card_bounds;
                    known.insert(lead.clone(), bounds);
                }
                for row in lead.iter().chain([&group_id]) {
                    app.reveal_lane_header(row, &group_id, bounds, scale, window, cx);
                }
            });
        }
    }
}

/// Whether a header's new-session buttons show at rest (`sidebarHeaderNewSessionAlwaysShown`, off
/// by default): the Project sidebar's project and group headers, and the Unified sidebar's project
/// headers and the project headings inside its status groups.
///
/// CDXC:Sidebar 2026-12-07 DECISION:
/// The reporter of #1353: "every project (and group) header should have a new session button that is always visible, not only while hovering the header. Then a new session always starts where I clicked." With Settings > Sidebar > Always show new session on headers on, a header keeps the buttons gx-core marks `startsSession` (the new chat split button and its menu, a group's Create a Terminal, a bot's "+", No project's New Chat) beside its status at rest; the rest of its buttons (the ⋯ menu) still show only on hover. Off, the header behaves as before.
pub(crate) fn header_new_session_always_shown(hud: &Value) -> bool {
    hud["settings"]["sidebarHeaderNewSessionAlwaysShown"].as_bool() == Some(true)
}

/// The first letter of a bot's name on a colored square, in the project icon's slot and size.
fn letter_tile(
    title: &str,
    background: gpui::Hsla,
    foreground: gpui::Hsla,
    scale: f32,
) -> AnyElement {
    div()
        .size(px(16.0 * scale))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0 * scale))
        .bg(background)
        .text_color(foreground)
        .text_size(px(11.0 * scale))
        .line_height(px(16.0 * scale))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(
            title
                .trim()
                .chars()
                .next()
                .map(|letter| letter.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_owned()),
        )
        .into_any_element()
}

/// A computer's icon after a project's name, as large as the row's other buttons draw theirs.
const COMPUTER_ICON_SIZE: f32 = 14.0;

impl GhostexGpuiApp {
    /// One computer's icon after a project's name, as a button that hides or shows that
    /// computer's sessions in this project (CDXC:RemoteMachines 2026-11-15 in gx-core
    /// `sidebar_view/merged.rs`). A hidden computer's icon draws dimmed; while a row it hides
    /// waits on the user, the icon carries that row's status dot at its top right.
    ///
    /// With one computer (`toggles` false) the icon is only a label: no hover, pointer or click,
    /// and its tooltip just names the computer (CDXC:RemoteMachines 2026-11-18 in gx-core
    /// `sidebar_view/merged.rs`).
    fn project_machine_toggle(
        &self,
        group_id: &str,
        chip: &super::model::SidebarMachineChip,
        toggles: bool,
        visible: bool,
        tooltip_span: super::tooltips::SidebarTooltipSpan,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let scale = appearance.scale;
        let icon = self
            .sidebar_machine_icon_asset(&chip.machine_id)
            .unwrap_or(crate::app::window::native_modal_kit::ComputerGlyph::PLAIN);
        let dot = chip
            .hidden_needs_you
            .as_deref()
            .filter(|_| chip.hidden)
            .map(|wait| match wait {
                "approval" => rgb(super::status::APPROVAL_COLOR),
                "question" => rgb(super::status::QUESTION_COLOR),
                _ => rgb(0x95d7f6),
            });
        // CDXC:RemoteMachines 2026-11-24: hidden hover-only machine icons are omitted from layout
        // at rest so they reserve no width beside the project name and diff stats; only a hidden
        // machine carrying a needs-you dot stays visible at rest.
        if !visible && dot.is_none() {
            return None;
        }
        let tooltip = match (chip.hidden, dot.is_some()) {
            _ if !toggles => format!("On {}", chip.name),
            (true, true) => format!(
                "{}: sessions hidden, one needs you. Click to show",
                chip.name
            ),
            (true, false) => format!("{}: sessions hidden, click to show", chip.name),
            (false, _) => format!("{}: click to hide its sessions here", chip.name),
        };
        let command = json!({
            "type": "toggleProjectMachine",
            "groupId": group_id,
            "machineId": chip.machine_id,
        });
        let hover = appearance.session_hover;
        Some(
            div()
                .id(format!(
                    "native-project-machine-{group_id}-{}",
                    chip.machine_id
                ))
                .relative()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .h(px(16.0 * scale))
                .w(px(
                    icon.width(COMPUTER_ICON_SIZE * scale, scale) + 4.0 * scale
                ))
                .rounded(px(3.0 * scale))
                .aria_label(tooltip.clone())
                .when(toggles, |icon| {
                    icon.cursor_pointer()
                        .role(gpui::Role::Button)
                        .hover(move |chip| chip.bg(hover))
                })
                .child(
                    div()
                        .when(chip.hidden, |icon| icon.opacity(0.35))
                        // The computer you're on has its dot (computer_mark.rs `with_here_dot`).
                        .child(super::computer_mark::computer_icon(
                            icon,
                            COMPUTER_ICON_SIZE * scale,
                            scale,
                            appearance.muted,
                            chip.machine_id == ghostex_gx_core::LOCAL_MACHINE_ID
                                && crate::app::gx_chat::session_directory::mark_this_computer(),
                            appearance.muted,
                        )),
                )
                .when_some(dot, |chip, color| {
                    chip.child(
                        div()
                            .absolute()
                            .top(px(0.0))
                            .right(px(0.0))
                            .size(px(5.0 * scale))
                            .rounded_full()
                            .bg(color),
                    )
                })
                // The header's own press starts a drag and its click folds the project; a click on
                // the icon does neither. A label icon lets both through, like the title.
                .when(toggles, |icon| {
                    icon.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.dispatch_native_sidebar_ui(command.clone(), cx);
                        }))
                })
                .when(
                    self.native_sidebar.pointer_inside
                        && self.native_sidebar.menu.is_none()
                        && !cx.has_active_drag(),
                    |row| {
                        row.managed_discrete_tooltip_with_placement(
                            tooltip_span.placement(),
                            appearance.tooltip_delay,
                            move |window, cx| {
                                super::tooltips::sidebar_tooltip(
                                    tooltip.clone(),
                                    tooltip_span,
                                    scale,
                                    window,
                                    cx,
                                )
                            },
                        )
                    },
                )
                .into_any_element(),
        )
    }
}
