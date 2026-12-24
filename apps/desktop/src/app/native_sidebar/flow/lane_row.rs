//! A lane's row: its coordinator's crown, the lane's name and how the coordinator is doing. It has
//! the measures and the fills of the chats' rows (sessions.rs).

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, InteractiveElement, IntoElement, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::input::{Escape, Input};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{ElementExt as _, h_flex};

use ghostex_gx_core::ProjectTooltip;
use ghostex_gx_core::flow_lanes::{FlowFold, FlowLaneRow};

use super::drag::LANE_DRAG;
use super::state::lane_row_id;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use crate::app::native_sidebar::drag::{SidebarDrag, SidebarDragPreview};
use crate::app::native_sidebar::drag_source::SidebarDragSource;
use crate::app::native_sidebar::focus_order::{SidebarStopPlace, session_stop_key};
use crate::app::native_sidebar::row_drag::{RowDragIdentity, RowDragPreview};
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X, SESSION_SPACING};
use crate::app::native_sidebar::{decorations, menus, project_tooltip, status, threads, tooltips};

/// What `native_sidebar.name_editor` calls a lane's name being typed.
pub(in crate::app::native_sidebar) const LANE_NAME: &str = "flow-lane";
/// The hover buttons' and their icons' sizes, the chats' (hover_actions.rs).
const BUTTON: f32 = 20.0;
const BUTTON_ICON: f32 = 14.0;
/// A hidden lane while Show Hidden lists it.
const HIDDEN: f32 = 0.55;

impl GhostexGpuiApp {
    pub(super) fn render_flow_lane_row(
        &self,
        lane: &FlowLaneRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let row_id = lane_row_id(&lane.id);
        let hovered = self.native_sidebar.hovered_session.as_deref() == Some(row_id.as_str())
            && !cx.has_active_drag();
        let coordinator = lane
            .coordinator
            .as_ref()
            .map(|chat| chat.row.sidebar_session_id.clone());
        let (focused, visible) = coordinator.as_deref().map_or((false, false), |id| {
            self.gx_store_sidebar_row_focus(id, false, false, false)
        });
        let highlighted = focused || lane.holds_focus;
        let naming = self
            .native_sidebar
            .name_editor
            .as_ref()
            .filter(|editor| editor.kind == LANE_NAME && editor.id == lane.id)
            .map(|editor| editor.input.clone());
        let name = crate::app::screenshot_mode::masked_string(&lane.name);
        let owner = menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let dragged = SidebarDrag {
            kind: LANE_DRAG,
            id: lane.id.clone(),
            title: lane.name.clone(),
            scale,
            preview: SidebarDragPreview::Row(RowDragPreview {
                identity: RowDragIdentity::Lane,
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
            }),
            refused: Default::default(),
            hint: Default::default(),
            panes_only: false,
        };
        let state = [
            ("waiting for approval", lane.status.approval),
            ("needs an answer", lane.status.question),
            ("finished", lane.status.attention),
            ("working", lane.status.working),
        ];
        let state = state.into_iter().find(|(_, is)| *is);
        let (open_id, menu_id) = (lane.id.clone(), lane.id.clone());
        // On every row, as in Classic: a row scrolled away under the pointer takes its tooltip along.
        let rests = naming.is_none()
            && self.native_sidebar.pointer_inside
            && self.native_sidebar.menu.is_none()
            && !cx.has_active_drag();
        let (tooltip_of, app) = (lane.id.clone(), cx.weak_entity());
        let card = self.native_sidebar.session_card_bounds.get(&row_id);
        let span = card.map_or_else(
            || self.native_sidebar_tooltip_span(scale),
            |card| tooltips::SidebarTooltipSpan {
                left: card.left().as_f32(),
                right: card.right().as_f32(),
            },
        );
        let row = div()
            .id(gpui::SharedString::from(row_id.clone()))
            .on_prepaint(menus::record_menu_owner(&owner))
            .role(gpui::Role::TreeItem)
            .aria_label(match lane.hidden {
                true => format!("{name} lane, hidden"),
                false => format!("{name} lane"),
            })
            .when_some(state, |row, (state, _)| row.aria_description(state))
            .aria_selected(focused)
            .when(lane.folds, |row| row.aria_expanded(lane.open))
            .relative()
            .h(px(SESSION_HEIGHT * scale))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .cursor_default()
            .text_color(chrome_color(0xd8d8d8, 0x292929))
            .when(lane.hidden && !hovered, |row| row.opacity(HIDDEN))
            .when(
                self.native_sidebar.is_dragging(LANE_DRAG, &lane.id),
                |row| row.opacity(0.2),
            )
            .when(visible && !highlighted, |row| row.bg(appearance.visible))
            .when(!highlighted, |row| {
                row.hover(|row| row.bg(appearance.session_hover))
            })
            .when(highlighted, |row| {
                row.bg(appearance.session_selected)
                    .child(decorations::session_outline(appearance))
            })
            .child(self.render_flow_lane_crown(lane, hovered, appearance, cx))
            .when(lane.draft, |row| {
                row.child(decorations::composer_draft_dot(0.0, scale))
            })
            .child(match &naming {
                Some(input) => div()
                    .flex_1()
                    .min_w_0()
                    // The field's own right-click menu opens, not the row's.
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(|app, _: &Escape, _, cx| {
                        cx.stop_propagation();
                        app.finish_native_sidebar_rename(false, cx);
                    }))
                    .child(
                        // No ring: the list would cut it off on its first row.
                        Input::new(input).focus_bordered(false).h(px(24.0 * scale)),
                    )
                    .into_any_element(),
                None => div()
                    .id(gpui::SharedString::from(format!("{row_id}-title")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(div().min_w_0().truncate().child(name))
                    .when(rests, |title| {
                        title.managed_discrete_tooltip_with_placement(
                            span.placement(),
                            appearance.tooltip_delay,
                            move |window, cx| {
                                let says = app
                                    .upgrade()
                                    .and_then(|app| app.read(cx).flow_lane_tooltip(&tooltip_of));
                                match says {
                                    Some((tooltip, computers)) => project_tooltip::project_tooltip(
                                        tooltip, computers, span, scale, window, cx,
                                    ),
                                    None => cx.new(|_| gpui::Empty).into(),
                                }
                            },
                        )
                    })
                    .into_any_element(),
            });
        let row = match (&naming, hovered) {
            (Some(_), _) => row,
            (None, true) => row.child(self.render_flow_lane_buttons(lane, &owner, appearance, cx)),
            (None, false) => row.when(lane.status.any(), |row| {
                row.child(status::folded_status_indicator(
                    lane.status.working,
                    lane.status.attention,
                    lane.status.background_work,
                    lane.status.question,
                    lane.status.approval,
                    scale,
                    status::session_row_ring(appearance, highlighted, visible, None, false),
                ))
            }),
        };
        let row = row
            .when(
                naming.is_none() && self.native_sidebar.menu.is_none(),
                |row| row.sidebar_drag_source(dragged, cx),
            )
            .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let modifiers = event.modifiers();
                if modifiers.shift || modifiers.platform || modifiers.control {
                    return;
                }
                app.open_flow_lane(&open_id, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let Some(menu) = app.flow_lane_menu(&menu_id, cx) else {
                        return;
                    };
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    session_stop_key(&row_id),
                    SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            });
        div()
            .w_full()
            .pb(px(SESSION_SPACING * scale))
            .px(px(SESSION_INSET_X * scale))
            .child(row)
            .into_any_element()
    }

    /// What resting the pointer on a lane says, as Classic says it of a project.
    fn flow_lane_tooltip(
        &self,
        lane: &str,
    ) -> Option<(ProjectTooltip, Vec<project_tooltip::TooltipComputer>)> {
        let (tooltip, machines) = self.gx_store_flow_lane_tooltip(lane)?;
        // Only while more than one computer is in the sidebar.
        let computers = machines
            .iter()
            .filter_map(|machine| self.sidebar_machine_mark(machine));
        let computers = computers.map(|(icon, name)| project_tooltip::TooltipComputer {
            name: name.to_string(),
            icon,
            hidden: false,
        });
        Some((tooltip, computers.collect()))
    }

    /// The crown, which is the fold's button too: on hover it turns into the chevron, as a
    /// coordinator's does in Classic.
    fn render_flow_lane_crown(
        &self,
        lane: &FlowLaneRow,
        hovered: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let icon = if hovered && lane.folds {
            threads::coordinator_fold_chevron(!lane.open, appearance)
        } else if lane.holds_focus {
            threads::contains_active_marker(appearance)
        } else if let Some(coordinator) = &lane.coordinator {
            threads::coordinator_icon(appearance, false, coordinator.row.is_main_coordinator)
        } else {
            titlebar_svg_icon(
                threads::COORDINATOR_ROW_ICON,
                15.0 * scale,
                appearance.muted,
            )
            .into_any_element()
        };
        let slot = div()
            .id(gpui::SharedString::from(format!("flow-crown-{}", lane.id)))
            .size(px(18.0 * scale))
            .m(px(-1.5 * scale))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0 * scale))
            .child(icon);
        if !lane.folds {
            return slot.into_any_element();
        }
        let (fold, open) = (FlowFold::Lane(lane.id.clone()), lane.open);
        slot.cursor_pointer()
            .hover(|slot| slot.bg(button_hover(appearance)))
            .role(gpui::Role::Button)
            .aria_label(if open { "Hide chats" } else { "Show chats" })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.gx_store_set_flow_fold(fold.clone(), !open, cx);
            }))
            .into_any_element()
    }

    fn render_flow_lane_buttons(
        &self,
        lane: &FlowLaneRow,
        row: &menus::MenuOwner,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let (chat_in, menu_of) = (lane.id.clone(), lane.id.clone());
        let trigger = format!("flow-lane-menu:{}", lane.id);
        let button_owner = menus::MenuOwner::default();
        let (owner, anchor) = (row.clone(), button_owner.clone());
        h_flex()
            .id(gpui::SharedString::from(format!(
                "flow-lane-buttons-{}",
                lane.id
            )))
            .h_full()
            .flex_shrink_0()
            .gap(px(2.0 * scale))
            // As in Classic (hover_actions.rs): reaching them closes the name's tooltip.
            .on_hover(|hovered, window, cx| {
                if *hovered {
                    gpui_component::Root::hide_tooltip(window, cx);
                }
            })
            .child(
                flow_row_button("New chat here", "titlebar/plus.svg", &lane.id, appearance)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.new_flow_chat(&chat_in, cx);
                    })),
            )
            .child(
                flow_row_button("More", "titlebar/dots.svg", &lane.id, appearance)
                    .on_prepaint(menus::record_menu_owner(&button_owner))
                    .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let Some(menu) = app.flow_lane_menu(&menu_of, cx) else {
                            return;
                        };
                        Self::show_native_sidebar_menu_hung(
                            &menu,
                            owner.get(),
                            anchor.get(),
                            Some((trigger.clone(), menus::press_position(event))),
                            event.position(),
                            scale,
                            window,
                            cx,
                        );
                    })),
            )
            .into_any_element()
    }
}

fn button_hover(appearance: &SidebarAppearance) -> gpui::Hsla {
    match (appearance.light, appearance.glass) {
        (true, true) => gpui::Hsla::from(gpui::rgb(0xffffff)).opacity(0.85),
        (true, false) => gpui::rgb(0xe4e4e7).into(),
        _ => appearance.hover,
    }
}

/// A row's hover button, as the chats' have them.
pub(super) fn flow_row_button(
    label: &'static str,
    icon: &'static str,
    lane: &str,
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    let scale = appearance.scale;
    let hover = button_hover(appearance);
    div()
        .id(gpui::SharedString::from(format!("flow-{icon}-{lane}")))
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(BUTTON * scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0 * scale))
        .cursor_pointer()
        .hover(move |button| button.bg(hover))
        .child(titlebar_svg_icon(
            icon,
            BUTTON_ICON * scale,
            appearance.muted,
        ))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
