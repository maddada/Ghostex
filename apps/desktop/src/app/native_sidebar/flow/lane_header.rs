//! What a lane has in its header that a project has not (project_header.rs draws both): the crown
//! of the coordinator it stands for, how that one is doing, and what a click and its menu do.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use serde_json::{Value, json};

use ghostex_gx_core::ProjectTooltip;
use ghostex_gx_core::flow_lanes::{FLOW_GHOSTEX_AI_GROUP, FlowFold, flow_lane_of_group};

use super::drag::LANE_DRAG;
use super::menus::TYPE;
use crate::GhostexGpuiApp;
use crate::app::consts::{COMMAND_ICON_CHEVRON_DOWN, COMMAND_ICON_CHEVRON_RIGHT};
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::model::NativeSidebarGroup;
use crate::app::native_sidebar::own_line::{button_hover, lane_mark_slot};
use crate::app::native_sidebar::project_header::LaneHeader;
use crate::app::native_sidebar::tooltips::sidebar_style_tooltip;
use crate::app::native_sidebar::{project_tooltip, threads};
use crate::app::window::native_modal_kit::{UI_RADIUS_SMALL, UI_TEXT_MIN};

/// What `native_sidebar.name_editor` calls a lane's name being typed.
pub(in crate::app::native_sidebar) const LANE_NAME: &str = "flow-lane";
/// A row's hover button and its icon, the chats' (hover_actions.rs).
const BUTTON: f32 = 20.0;
const BUTTON_ICON: f32 = 14.0;

/// The buttons of a lane's header, in the places a project's has them (gx-core
/// `sidebar_menu/header.rs`): More, New chat here and, from its main `project`, the menu of
/// everything else that can be started; just More while its computer is out of reach. The chats without a lane have just the new chat, and
/// Ghostex AI has none.
pub(crate) fn lane_header_actions(
    group_id: &str,
    project: &[Value],
    can_start: bool,
) -> Vec<Value> {
    if group_id == FLOW_GHOSTEX_AI_GROUP {
        return Vec::new();
    }
    let lane = flow_lane_of_group(group_id);
    let new_chat = |does: &str| {
        json!({
            "label": "New chat here",
            "icon": "message",
            "startsSession": true,
            "command": { "type": TYPE, "do": does, "lane": lane },
        })
    };
    if lane.is_none() {
        return vec![new_chat("newLooseChat")];
    }
    let more = json!({ "label": "More", "icon": "dots", "opensLaneMenu": true });
    if !can_start {
        return vec![more];
    }
    let mut new_chat = new_chat("newChat");
    let launcher = project.iter().find(|item| item["split"] == "end");
    if launcher.is_some() {
        new_chat["split"] = json!("start");
    }
    let own = [more, new_chat].into_iter();
    own.chain(launcher.cloned()).collect()
}

impl GhostexGpuiApp {
    /// `None` for a project.
    pub(in crate::app::native_sidebar) fn lane_header(
        &self,
        group: &NativeSidebarGroup,
        hovered: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<LaneHeader> {
        let view = group.lane.clone();
        let view = view.filter(|view| !view.plan.among_projects)?;
        let lane = flow_lane_of_group(&group.group_id).map(str::to_string);
        let lead = view.lead.as_ref();
        let lead = lead.map(|lead| lead.row.sidebar_session_id.clone());
        let (focused, visible) = lead.as_deref().map_or((false, false), |id| {
            self.gx_store_sidebar_row_focus(id, false, false, false)
        });
        let app = cx.weak_entity();
        let (of_tooltip, of_menu, of_click) = (lane.clone(), lane.clone(), lane.clone());
        let fold = self.gx_store_flow_fold_of(&group.group_id);
        // Its chat can't be opened then, as its row in Classic.
        let is_stale = group.is_stale;
        let joins = lane.as_deref().zip(view.plan.joins.as_deref());
        Some(LaneHeader {
            chip: joins.map(|(lane, into)| self.join_chip(lane, into, appearance, cx)),
            mark: self.lane_header_mark(group, lane.as_deref(), hovered, appearance, cx),
            is_naming: lane.as_ref().is_some_and(|lane| {
                let editor = self.native_sidebar.name_editor.as_ref();
                editor.is_some_and(|editor| editor.kind == LANE_NAME && editor.id == *lane)
            }),
            drag: lane.map(|lane| (LANE_DRAG, lane)),
            focused,
            highlighted: focused || view.holds_focus,
            visible,
            // Without a lane there is nothing but the chats it lists.
            quiet: view.plan.recent.is_some()
                && group.sessions.is_empty()
                && view.plan.pages.is_empty(),
            tooltip: Rc::new(move |cx: &App| {
                let app = app.upgrade()?;
                app.read(cx).flow_lane_tooltip(of_tooltip.as_deref()?)
            }),
            menu: Rc::new(move |app, cx| app.flow_lane_menu(of_menu.as_deref()?, cx)),
            open: Rc::new(move |app, window, cx| match (&of_click, &fold) {
                (Some(lane), _) if !is_stale => app.open_flow_lane(lane, window, cx),
                (_, Some(fold)) => app.toggle_flow_fold(fold.clone(), cx),
                (_, None) => {}
            }),
            lead,
            view,
        })
    }

    /// Join, on a lane whose project another chat leads the lane of.
    fn join_chip(
        &self,
        lane: &str,
        into: &str,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let hover = button_hover(appearance);
        let into = crate::app::screenshot_mode::masked_string(into);
        let says = ghostex_i18n::tr_args("Join {lane}", &[("lane", &into)]);
        let lane = lane.to_string();
        div()
            .id(gpui::SharedString::from(format!("flow-join-{lane}")))
            .role(gpui::Role::Button)
            .aria_label(says.clone())
            .h(px(BUTTON * scale))
            .px(px(7.0 * scale))
            .flex_shrink_0()
            .flex()
            .items_center()
            .rounded(px(UI_RADIUS_SMALL * scale))
            .border_1()
            .border_color(appearance.muted.opacity(0.35))
            .text_size(px(UI_TEXT_MIN * scale))
            .text_color(appearance.muted)
            .cursor_pointer()
            .hover(move |chip| chip.bg(hover))
            .child(ghostex_i18n::tr("Join"))
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::BelowLeft,
                appearance.tooltip_delay,
                move |window, cx| sidebar_style_tooltip(says.clone(), window, cx),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.join_flow_lane(&lane, cx);
            }))
            .into_any_element()
    }

    fn toggle_flow_fold(&mut self, fold: FlowFold, cx: &mut gpui::Context<Self>) {
        let open = self.gx_store_flow_fold_is_open(&fold);
        self.gx_store_set_flow_fold(fold, !open, cx);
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

    /// What stands in the chevron's place: own_line.rs's, or for the chats without a lane just the
    /// chevron, like a project.
    fn lane_header_mark(
        &self,
        group: &NativeSidebarGroup,
        lane: Option<&str>,
        hovered: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let view = group.lane.as_deref();
        if let Some(lane) = lane {
            let lead = view.and_then(|view| view.lead.as_ref());
            let is_chat = lead.is_some_and(|lead| !lead.row.is_coordinator)
                && self.gx_store_flow_lane_is_own(lane);
            let fold = FlowFold::Lane(lane.to_string());
            let fold = Rc::new(move |app: &mut Self, cx: &mut gpui::Context<Self>| {
                app.toggle_flow_fold(fold.clone(), cx);
            });
            return self.lane_mark(group, hovered, is_chat, fold, appearance, cx);
        }
        let scale = appearance.scale;
        let icon = if view.is_some_and(|view| view.holds_focus) && !hovered {
            Some(threads::contains_active_marker(appearance))
        } else {
            // Ghostex AI has a row of its own before its first chat (chief.rs).
            let folds = !group.sections.is_empty() || view.is_some_and(|view| view.plan.home);
            folds.then(|| {
                let chevron = match group.collapsed {
                    true => COMMAND_ICON_CHEVRON_RIGHT,
                    false => COMMAND_ICON_CHEVRON_DOWN,
                };
                titlebar_svg_icon(chevron, 14.0 * scale, appearance.muted).into_any_element()
            })
        };
        let slot = lane_mark_slot(&group.group_id, scale);
        slot.children(icon).into_any_element()
    }
}

/// The hover button of a row on its own above the list, as the chats' have them.
pub(super) fn flow_row_button(
    label: &'static str,
    icon: &'static str,
    row: &str,
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    let scale = appearance.scale;
    let hover = button_hover(appearance);
    div()
        .id(gpui::SharedString::from(format!("flow-{icon}-{row}")))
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
