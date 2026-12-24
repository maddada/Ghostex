//! What a lane has in its header that a project has not (project_header.rs draws both): the crown
//! of the coordinator it stands for, how that one is doing, and what a click and its menu do.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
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
use crate::app::native_sidebar::project_header::{LaneHeader, PROJECT_HEADER_CHEVRON_GUTTER};
use crate::app::native_sidebar::{project_tooltip, threads};

/// What `native_sidebar.name_editor` calls a lane's name being typed.
pub(in crate::app::native_sidebar) const LANE_NAME: &str = "flow-lane";
/// A row's hover button and its icon, the chats' (hover_actions.rs).
const BUTTON: f32 = 20.0;
const BUTTON_ICON: f32 = 14.0;

/// The buttons of a lane's header, in the places a project's has them (gx-core
/// `sidebar_menu/header.rs`): More, New chat here and, from its main `project`, the menu of
/// everything else that can be started. The chats without a lane have just the new chat, and
/// Ghostex AI has none.
pub(crate) fn lane_header_actions(group_id: &str, project: &[Value]) -> Vec<Value> {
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
    let mut new_chat = new_chat("newChat");
    let launcher = project.iter().find(|item| item["split"] == "end");
    if launcher.is_some() {
        new_chat["split"] = json!("start");
    }
    let more = json!({ "label": "More", "icon": "dots", "opensLaneMenu": true });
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
        let view = group.lane.clone()?;
        let lane = flow_lane_of_group(&group.group_id).map(str::to_string);
        let lead = view.lead.as_ref();
        let lead = lead.map(|lead| lead.row.sidebar_session_id.clone());
        let (focused, visible) = lead.as_deref().map_or((false, false), |id| {
            self.gx_store_sidebar_row_focus(id, false, false, false)
        });
        let app = cx.weak_entity();
        let (of_tooltip, of_menu, of_click) = (lane.clone(), lane.clone(), lane.clone());
        let fold = self.gx_store_flow_fold_of(&group.group_id);
        Some(LaneHeader {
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
                (Some(lane), _) => app.open_flow_lane(lane, window, cx),
                (None, Some(fold)) => app.toggle_flow_fold(fold.clone(), cx),
                (None, None) => {}
            }),
            lead,
            view,
        })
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

    /// The crown in the chevron's place (a chat's own lane has the icon of a chat when that one is no
    /// coordinator), which is the fold's button too, since a click on the
    /// header opens the coordinator: on hover it turns into the chevron, as a coordinator's does
    /// among the chats. The chats without a lane have just the chevron, like a project.
    fn lane_header_mark(
        &self,
        group: &NativeSidebarGroup,
        lane: Option<&str>,
        hovered: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let view = group.lane.as_deref();
        let folds = !group.sections.is_empty();
        let holds_focus = view.is_some_and(|view| view.holds_focus);
        let slot = div()
            .id(gpui::SharedString::from(format!(
                "lane-crown-{}",
                group.group_id
            )))
            .absolute()
            .left(px(1.0 * scale))
            .top(px(6.0 * scale))
            .size(px(PROJECT_HEADER_CHEVRON_GUTTER * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0 * scale));
        let icon = if holds_focus && !hovered {
            Some(threads::contains_active_marker(appearance))
        } else if lane.is_none() {
            folds.then(|| {
                let chevron = match group.collapsed {
                    true => COMMAND_ICON_CHEVRON_RIGHT,
                    false => COMMAND_ICON_CHEVRON_DOWN,
                };
                titlebar_svg_icon(chevron, 14.0 * scale, appearance.muted).into_any_element()
            })
        } else if hovered && folds {
            Some(threads::coordinator_fold_chevron(
                group.collapsed,
                appearance,
            ))
        } else if let Some(lead) = view.and_then(|view| view.lead.as_ref())
            && !lead.row.is_coordinator
            && lane.is_some_and(|lane| self.gx_store_flow_lane_is_own(lane))
        {
            let icon = "titlebar/message.svg";
            Some(titlebar_svg_icon(icon, 15.0 * scale, appearance.muted).into_any_element())
        } else if let Some(lead) = view.and_then(|view| view.lead.as_ref()) {
            let main = lead.row.is_main_coordinator;
            Some(threads::coordinator_icon(appearance, false, main))
        } else {
            let icon = threads::COORDINATOR_ROW_ICON;
            Some(titlebar_svg_icon(icon, 15.0 * scale, appearance.muted).into_any_element())
        };
        let slot = slot.children(icon);
        let Some(lane) = lane.filter(|_| folds) else {
            return slot.into_any_element();
        };
        let fold = FlowFold::Lane(lane.to_string());
        slot.cursor_pointer()
            .hover(|slot| slot.bg(button_hover(appearance)))
            .role(gpui::Role::Button)
            .aria_label(match group.collapsed {
                true => "Show chats",
                false => "Hide chats",
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.toggle_flow_fold(fold.clone(), cx);
            }))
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
