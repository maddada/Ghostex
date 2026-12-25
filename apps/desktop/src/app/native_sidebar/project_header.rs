use super::drag::SidebarDropTarget;
use super::drag_source::SidebarDragSource;
use super::{appearance::SidebarAppearance, drag::SidebarDrag, model::NativeSidebarGroup};
use crate::{
    GhostexGpuiApp,
    app::{consts::*, helpers::*},
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext as _, InteractiveElement, IntoElement, MouseButton, ParentElement,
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

/// What the header of a lane of Ghostex Flow (flow/lane_header.rs) or of a chat on its own line
/// (own_line.rs) has that a project's has not.
pub(super) struct LaneHeader {
    pub(super) view: Arc<ghostex_gx_core::LaneView>,
    /// The session the header stands for, a sidebar session id.
    pub(super) lead: Option<String>,
    /// In the chevron's place.
    pub(super) mark: AnyElement,
    /// Its name is being typed.
    pub(super) is_naming: bool,
    /// What it is dragged as; the chats without a lane stay where they are.
    pub(super) drag: Option<(&'static str, String)>,
    pub(super) focused: bool,
    pub(super) highlighted: bool,
    pub(super) visible: bool,
    /// Nothing is in it.
    pub(super) quiet: bool,
    pub(super) tooltip: Rc<
        dyn Fn(
            &gpui::App,
        ) -> Option<(
            ghostex_gx_core::ProjectTooltip,
            Vec<super::project_tooltip::TooltipComputer>,
        )>,
    >,
    /// Its right-click menu, made as it opens.
    pub(super) menu: LaneMenu,
    pub(super) open:
        Rc<dyn Fn(&mut GhostexGpuiApp, &mut gpui::Window, &mut gpui::Context<GhostexGpuiApp>)>,
}

type LaneMenu =
    Rc<dyn Fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>) -> Option<Value>>;

/// Between a lane's tile and its name.
const LANE_TILE_GAP: f32 = 7.0;

/// A hidden lane while Show Hidden lists it.
const HIDDEN_LANE_OPACITY: f32 = 0.55;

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
        // The home project's header is Main Hub (chief.rs): the flower and "Main Hub", Start Chief of Staff
        // over the project's menu before its first open, and its card beside the sidebar; everything else is
        // the project header's own, its click folding it like any project's.
        let home = self.native_sidebar.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .home_headers
                .iter()
                .find(|home| home.group_id == group.group_id)
                .cloned()
        });
        let menu = match &home {
            Some(home) => {
                let mut items = self
                    .native_sidebar_home_menu(&home.machine_id)
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let project_rows = group.menu.as_array().cloned().unwrap_or_default();
                if !items.is_empty() && !project_rows.is_empty() {
                    items.push(json!({ "separator": true }));
                }
                items.extend(project_rows);
                std::sync::Arc::new(Value::Array(items))
            }
            None => group.menu.clone(),
        };
        let home_title = home
            .as_ref()
            .map(|_| super::chief_row_view::HOME_LABEL.to_string());
        let hovered = self.native_sidebar.hovered_group.as_ref() == Some(&id);
        #[cfg(not(ghostex_web))]
        let of_flow = self.lane_header(group, hovered, appearance, cx);
        #[cfg(ghostex_web)]
        let of_flow: Option<LaneHeader> = None;
        let mut lane = of_flow.or_else(|| self.own_line_header(group, hovered, appearance, cx));
        // None at all in a Space whose tile shows its first project's icon, so the names line up
        // at the left, as with Project icons off (CDXC:Spaces 2026-12-22 in gx-protocol space_icon.rs).
        // What a lane has instead is its tile; Home's two rows in Ghostex Flow have Classic's.
        let at_home = lane.as_ref().map(|lane| &lane.view.plan);
        let is_ghostex_ai = home.is_some() || at_home.is_some_and(|plan| plan.home);
        let is_no_project = group.is_no_project || at_home.is_some_and(|plan| plan.no_lane);
        let show_icon = (lane.is_none() || is_ghostex_ai || is_no_project)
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
        let icon_image = group
            .project_context
            .as_ref()
            .and_then(|project| {
                project
                    .get("iconDataUrl")
                    .or_else(|| project.get("discoveredIconDataUrl"))
            })
            .and_then(Value::as_str)
            .and_then(super::images::sidebar_image);
        // CDXC:MultiRepo 2026-11-27: a project that spans several repos draws stacked folders in
        // its icon's place (a favicon still wins). Its repo count is on the title's tooltip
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
        // User chose "Keep the folder": a user-made session group's header draws a folder instead of its title's first letter, which made "Group 6" and a project named "g…" look alike. The letter tile (CDXC:Icons 2026-09-24 below) stays for projects only.
        let folder_icon = group.owner_group_id.is_some();
        // A collapsed project draws as active when the focused session is in it, its session
        // groups included, which fold away with it.
        // A lane's header is a chat's row too, so it says itself when the user is there.
        let collapsed_active = lane.is_none()
            && group.collapsed
            && (group.is_active || group.holds_active_session_group);
        let highlighted = lane.as_ref().is_some_and(|lane| lane.highlighted);
        let shown_beside = lane.as_ref().is_some_and(|lane| lane.visible) && !highlighted;
        let is_hidden = lane.as_ref().is_some_and(|lane| lane.view.plan.hidden);
        let is_naming = lane.as_ref().is_some_and(|lane| lane.is_naming);
        // CDXC:Sidebar 2026-11-10 DECISION: Discord request (a user with many experimental projects): Advanced > Dim inactive projects fades the header of a project whose sessions are all asleep or closed, none working or waiting on the user, or that has none. Like a dimmed sleeping session, hovering the header brings it back to full strength so its buttons stay readable. The rule is gx-core `GroupSummary::inactive`; a session group, Main Hub and the project holding the focused session never dim.
        let dim_inactive = !hovered
            && home.is_none()
            && lane.is_none()
            && !folder_icon
            && !group.is_active
            && !group.holds_active_session_group
            && group.summary["inactive"].as_bool() == Some(true)
            && hud["settings"]["dimInactiveProjects"].as_bool() == Some(true);
        let (drag_kind, drags_as) = match lane.as_ref().and_then(|lane| lane.drag.clone()) {
            Some(lane) => lane,
            None => ("group", id.clone()),
        };
        let can_drag = !is_naming && lane.as_ref().is_none_or(|lane| lane.drag.is_some());
        let dragged = SidebarDrag {
            kind: drag_kind,
            preview: super::drag::SidebarDragPreview::Row(super::row_drag::RowDragPreview {
                identity: match &lane {
                    Some(lane) => super::row_drag::RowDragIdentity::Lane {
                        tile: lane.view.plan.tile.clone(),
                    },
                    None => super::row_drag::RowDragIdentity::Project {
                        image: icon_image.clone(),
                        show_icon,
                    },
                },
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
            }),
            id: drags_as,
            title: group.title.clone(),
            scale,
            refused: Default::default(),
            hint: Default::default(),
            panes_only: false,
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
        // What stands at Home has a name of Ghostex's own.
        let title_text = match lane.as_ref().is_some_and(|lane| lane.drag.is_none()) {
            true => ghostex_i18n::tr(&group.title).to_string(),
            false => group.title.clone(),
        };
        let tooltip = match &group.title_tooltip {
            Some(tooltip) => Some(tooltip.clone()),
            None if !computers.is_empty() => Some(ghostex_gx_core::ProjectTooltip {
                title: group.title.clone(),
                ..Default::default()
            }),
            None => None,
        };
        let title = if let Some(editor) =
            self.native_sidebar.name_editor.as_ref().filter(|editor| {
                is_naming
                    || home.is_none()
                        && matches!(editor.kind, "group" | "project")
                        && editor.id == id
            }) {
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
                            home_title.clone().unwrap_or_else(|| title_text.clone()),
                        )),
                )
                // The user is in a chat this fold hides (gx-core `RowNesting::contains_active_session`).
                // A coordinator's row says it in the crown's place, where a lane keeps its tile.
                .when(
                    lane.as_ref()
                        .is_some_and(|lane| lane.view.holds_focus && lane.view.plan.tile.is_some()),
                    |title| {
                        title.child(
                            div()
                                .flex_shrink_0()
                                .pl(px(2.0 * scale))
                                .child(super::threads::contains_active_marker(appearance)),
                        )
                    },
                )
                .when_some(
                    lane.as_ref().map(|lane| lane.tooltip.clone()),
                    |title, says| {
                        title.when(
                            self.native_sidebar.pointer_inside
                                && self.native_sidebar.menu.is_none()
                                && !cx.has_active_drag(),
                            |row| {
                                row.managed_discrete_tooltip_with_placement(
                                    tooltip_span.placement(),
                                    appearance.tooltip_delay,
                                    move |window, cx| match says(cx) {
                                        Some((tooltip, computers)) => {
                                            super::project_tooltip::project_tooltip(
                                                tooltip,
                                                computers,
                                                tooltip_span,
                                                scale,
                                                window,
                                                cx,
                                            )
                                        }
                                        None => cx.new(|_| gpui::Empty).into(),
                                    },
                                )
                            },
                        )
                    },
                )
                // CDXC:RemoteMachines 2026-11-21 DECISION:
                // User, of Main Hub's header: "why dont i see the machine icons here so i can click to toggle each machine pls". Main Hub's header draws the same per-computer icons as a project's (the homes are one merged entry since Q1993, so gx-core fills its chips and hides a computer's chats there, its Chief of Staff included), with the same rules: shown while another computer is in the list, clickable only when more than one computer has a Main Hub. Main Hub's title keeps no tooltip of its own; its card opens on hover.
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
                .when(home.is_none(), |title| {
                    title.children(self.render_project_folder_mark(
                        group,
                        tooltip_span,
                        appearance,
                        cx,
                    ))
                })
                // The folder count chip of a project with extra folders (project_folders.rs).
                .when(home.is_none(), |title| {
                    title.children(self.render_project_folders_chip(
                        group,
                        tooltip_span,
                        appearance,
                        cx,
                    ))
                })
                .when_some(tooltip.filter(|_| home.is_none()), |title, tooltip| {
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
        // Borrowed, not copied: the buttons are drawn only while the header is hovered. Ghostex AI's
        // header has only its ⋯ (gx-core sidebar_menu/header.rs, Q5299), which opens the same menu
        // as a right click, Ghostex AI's own items first.
        let home_actions;
        let always_new = header_new_session_always_shown(hud);
        let actions = match &home {
            Some(_) if hovered => {
                home_actions = group
                    .header_actions
                    .iter()
                    .map(|item| match item.get("children") {
                        Some(_) => {
                            let mut item = item.clone();
                            item["children"] = menu.as_ref().clone();
                            item
                        }
                        None => item.clone(),
                    })
                    .collect::<Vec<Value>>();
                &home_actions
            }
            _ => group.header_actions.as_ref(),
        };
        let has_tile = lane
            .as_ref()
            .is_some_and(|lane| lane.view.plan.tile.is_some());
        let mark = lane
            .as_mut()
            .map(|lane| std::mem::replace(&mut lane.mark, div().into_any_element()));
        let lane_menu = lane.as_ref().map(|lane| lane.menu.clone());
        let open_lane = lane.as_ref().map(|lane| lane.open.clone());
        // Where this header (or its pinned copy) was painted: its menus hang below it (menus.rs).
        let header_bounds = Rc::new(Cell::new(None::<gpui::Bounds<gpui::Pixels>>));
        // CDXC:Projects 2026-09-18 DECISION:
        // User: the project header row has the same insets, side padding, rounding, and hover fill as a session card.
        h_flex()
            .id(format!("native-sidebar-project-{id}"))
            .role(gpui::Role::TreeItem)
            .aria_label(match &lane {
                Some(lane) if lane.drag.is_some() && !lane.view.plan.among_projects => {
                    match is_hidden {
                        true => format!("{title_text} lane, hidden"),
                        false => format!("{title_text} lane"),
                    }
                }
                _ => home_title.clone().unwrap_or_else(|| title_text.clone()),
            })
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
            .aria_expanded(!group.collapsed)
            .relative()
            .h(px(30.0 * scale))
            .ml(px(-PROJECT_HEADER_CHEVRON_INSET * scale))
            .mr(px(3.0 * scale))
            .pl(px((5.0 + PROJECT_HEADER_CHEVRON_GUTTER) * scale))
            .when(has_tile, |row| {
                row.pl(px((super::own_line::LANE_TILE_LEFT
                    + super::own_line::LANE_TILE
                    + LANE_TILE_GAP)
                    * scale))
            })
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
            .when(lane.as_ref().is_some_and(|lane| lane.quiet), |row| {
                row.text_color(chrome_color(0xd8d8d8, 0x292929).opacity(0.34))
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
                    .filter(|(revealed, _)| {
                        let lead = lane.as_ref().and_then(|lane| lane.lead.as_ref());
                        lead == Some(revealed)
                    })
                    .map(|(_, start)| *start),
                |row, start| row.child(super::scroll::reveal_flash(start, scale)),
            )
            .when(lane.is_some() && !pinned, |row| {
                row.on_prepaint(self.lane_header_probe(
                    &id,
                    lane.as_ref().and_then(|lane| lane.lead.clone()),
                    scale,
                    cx,
                ))
            })
            .on_prepaint({
                let header_bounds = header_bounds.clone();
                let (hint_rows, id) = (self.native_sidebar.hint_rows.clone(), id.clone());
                move |bounds, _, _| {
                    header_bounds.set(Some(bounds));
                    hint_rows.note(&id, bounds);
                }
            })
            // Resting on Main Hub's header opens its card beside the sidebar (chief.rs).
            .when(home.is_some(), |row| {
                let header_bounds = header_bounds.clone();
                let card_key = id.clone();
                row.on_prepaint(self.main_hub_card_row_probe(&card_key))
                    .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                        let top = header_bounds.get().map(|bounds| bounds.top().as_f32());
                        app.hover_main_hub_row(card_key.clone(), top, *hovered, cx);
                    }))
                    .on_any_mouse_down(cx.listener(|app, _, _, cx| app.dismiss_main_hub_card(cx)))
            })
            .child(self.native_sidebar.header_hover.probe(hover_id))
            // Its popover hangs under the list's header, not the pinned copy (folder_mark.rs).
            .when(!pinned, |row| {
                row.children(self.render_project_folder_popover(group, appearance, cx))
            })
            // Where the pick-an-agent menu of this computer's Chief hangs (chief.rs).
            .when(
                home.as_ref()
                    .is_some_and(|home| home.machine_id == ghostex_gx_core::LOCAL_MACHINE_ID),
                |row| {
                    row.on_prepaint(super::menus::record_menu_owner(
                        &self.native_sidebar.chief_row_bounds,
                    ))
                },
            )
            // CDXC:Projects 2026-10-06 DECISION:
            // User: "Make the chevron to the left of the project part of the button, not outside it". The chevron sits inside the header's hover/selected box at its left edge and is not a hit area of its own: a click on it is the row's click, which expands/collapses the project, and a drag from it moves the project. This supersedes the 2026-09-19 separate chevron button hanging outside the row.
            .child(match mark {
                Some(mark) => mark,
                None => div()
                    .absolute()
                    .left_0()
                    .top(px(7.0 * scale))
                    .child(
                        gpui::svg()
                            .path(COMMAND_ICON_CHEVRON_RIGHT)
                            .size(px(16.0 * scale))
                            .text_color(appearance.muted)
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                if group.collapsed { 0.0 } else { 0.25 },
                            ))),
                    )
                    .into_any_element(),
            })
            .when(lane.as_ref().is_some_and(|lane| lane.view.draft), |row| {
                let dot = super::decorations::composer_draft_dot(scale);
                row.child(match has_tile {
                    // On the tile's corner, clear of its letters.
                    true => dot.left(px(20.5 * scale)).top(px(2.5 * scale)),
                    false => dot,
                })
            })
            .when(show_icon, |row| {
                row.child(match icon_image {
                    _ if is_ghostex_ai => gpui::svg()
                        .path(super::chief_row_view::FLOWER_ICON)
                        .size(px(16.0 * scale))
                        .flex_shrink_0()
                        .text_color(appearance.muted)
                        .into_any_element(),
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
                    Some(image) => img(image)
                        .size(px(16.0 * scale))
                        .flex_shrink_0()
                        .into_any_element(),
                    // CDXC:Icons 2026-09-24 DECISION: User: when a project has no favicon, show a square with the first letter of its name instead of the folder icon. Projects only: since 2026-10-24 a session group's header keeps the folder (CDXC:Icons 2026-10-24 above).
                    None => letter_tile(
                        &group.title,
                        appearance.muted.opacity(0.12),
                        appearance.muted,
                        scale,
                    ),
                })
            })
            .when(dim_inactive, |row| row.opacity(0.5))
            .when(collapsed_active, |row| {
                row.bg(appearance.selected)
                    .child(super::decorations::selected_outline(appearance))
            })
            .when(self.native_sidebar_group_drop_target(&id), |row| {
                super::sections::section_drop_highlight(row, scale)
            })
            .child(title)
            .when_some(bot_status, |row, status| {
                row.child(super::bots::bot_status_dot(status, appearance))
            })
            .when(!hovered && bot_status.is_none(), |row| {
                // The status dots' ring is the fill the header sits on (status.rs
                // `session_row_ring`): the sidebar, a collapsed active project's selection or a
                // drop target's blue.
                let base = titlebar_background();
                let ring = if self.native_sidebar_group_drop_target(&id) {
                    base.blend(rgb(0x60a5fa).opacity(0.18).into())
                } else if collapsed_active {
                    base.blend(appearance.selected)
                } else {
                    base
                };
                match &lane {
                    Some(lane) => {
                        let status = &lane.view.status;
                        row.when(status.any() && !is_naming, |row| {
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
            .when((hovered || always_new) && !is_naming, |row| {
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
                                    let lane_menu = lane
                                        .as_ref()
                                        .filter(|_| item["opensLaneMenu"] == true)
                                        .map(|lane| lane.menu.clone());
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
                                        let children = match &lane_menu {
                                            Some(menu) => menu(app, cx),
                                            None => children.clone(),
                                        };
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
                                            if command["type"] == "flowMenu" {
                                                app.handle_native_sidebar_action(
                                                    &super::actions::NativeSidebarAction {
                                                        command,
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                app.dispatch_native_sidebar_ui(command, cx);
                                            }
                                        }
                                    },
                                ))
                                }),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let of_lane = match &lane_menu {
                        Some(menu) => match menu(app, cx) {
                            Some(menu) => Some(menu),
                            None => return,
                        },
                        None => None,
                    };
                    Self::show_native_sidebar_context_menu(
                        of_lane.as_ref().unwrap_or(&menu),
                        header_bounds.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .when(can_drag, |row| row.sidebar_drag_source(dragged, cx))
            .sidebar_drop_target("group", drag_id, None, cx)
            .on_click(
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let Some(open) = &open_lane else {
                        let toggle = json!({"type": "toggleGroup", "groupId": id});
                        app.dispatch_native_sidebar_ui(toggle, cx);
                        return;
                    };
                    // Selecting is for the chats under it.
                    let modifiers = event.modifiers();
                    if !(modifiers.shift || modifiers.platform || modifiers.control) {
                        open(app, window, cx);
                    }
                }),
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
            for row in lead.iter().chain([&group_id]) {
                crate::app::window::toast::note_sidebar_row(window, row, bounds);
            }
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

/// The first letter of a row's name on a colored square, in the project icon's slot and size.
pub(in crate::app::native_sidebar) fn letter_tile(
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
                .w(px(icon.width(12.0 * scale, scale) + 4.0 * scale))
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
                            12.0 * scale,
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
