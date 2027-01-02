//! The header of a chat that stands on a line of its own among Ghostex Classic's projects (gx-core
//! `sidebar_view/placed_chats.rs`), and its mark.

use std::rc::Rc;

use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use serde_json::json;

use ghostex_gx_core::ProjectTooltip;

use super::appearance::SidebarAppearance;
use super::model::NativeSidebarGroup;
use super::project_header::{
    LaneHeader, PROJECT_HEADER_CHEVRON_GUTTER, PROJECT_HEADER_CHEVRON_LEFT,
};
use super::threads;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

type Fold = Rc<dyn Fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>)>;

impl GhostexGpuiApp {
    /// `None` for what is no chat's own line.
    pub(super) fn own_line_header(
        &self,
        group: &NativeSidebarGroup,
        hovered: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<LaneHeader> {
        let view = group.lane.clone()?;
        let shown = view.lead.as_ref()?;
        let row = &shown.row;
        let lead = row.sidebar_session_id.clone();
        let (focused, visible) =
            self.gx_store_sidebar_row_focus(&lead, false, shown.is_focused, shown.is_visible);
        let tooltip = ProjectTooltip {
            title: group.title.clone(),
            ..Default::default()
        };
        let (folds, opens) = (lead.clone(), lead.clone());
        let fold: Fold = Rc::new(move |app, cx| {
            let toggle = json!({ "type": "toggleCoordinator", "sessionId": folds });
            app.dispatch_native_sidebar_ui(toggle, cx);
        });
        Some(LaneHeader {
            mark: self.lane_mark(group, hovered, !row.is_coordinator, fold, appearance, cx),
            focused,
            highlighted: focused || view.holds_focus,
            visible,
            tooltip,
            open: Rc::new(move |app, window, cx| app.open_own_line(&opens, window, cx)),
            lead,
            view,
        })
    }

    /// Opens the chat as a click on its row does (sessions.rs).
    pub(super) fn open_own_line(
        &mut self,
        session_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close_sidebar_extension_view(window, cx);
        self.note_row_click(session_id, window.modifiers().alt);
        let select = json!({ "type": "selectSession", "sessionId": session_id, "mode": "focus" });
        self.dispatch_native_sidebar_ui(select, cx);
        let _ = self.react_to_native_sidebar_session_click(session_id, cx);
        self.reveal_opened_session(session_id, cx);
    }

    /// The crown in the chevron's place (`is_chat`: the icon of a chat), which is the fold's button
    /// too, since a click on the header opens the coordinator: on hover it turns into the chevron, as
    /// a coordinator's does among the chats.
    fn lane_mark(
        &self,
        group: &NativeSidebarGroup,
        hovered: bool,
        is_chat: bool,
        fold: Fold,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let view = group.lane.as_deref();
        let folds = !group.sections.is_empty();
        let lead = view.and_then(|view| view.lead.as_ref());
        let plain =
            |icon| titlebar_svg_icon(icon, 15.0 * scale, appearance.muted).into_any_element();
        let icon = if hovered && folds {
            threads::coordinator_fold_chevron(group.collapsed, appearance)
        } else if view.is_some_and(|view| view.holds_focus) && !hovered {
            threads::contains_active_marker(appearance)
        } else if is_chat {
            plain("titlebar/message.svg")
        } else if let Some(lead) = lead {
            threads::coordinator_icon(appearance, false, lead.row.is_main_coordinator)
        } else {
            plain(threads::COORDINATOR_ROW_ICON)
        };
        let slot = lane_mark_slot(&group.group_id, scale);
        let waits =
            lead.and_then(|lead| self.waiting_ring(&lead.row.sidebar_session_id, appearance));
        let slot = slot.child(waits.unwrap_or(icon));
        if !folds {
            return slot.into_any_element();
        }
        as_fold_button(slot, group.collapsed, appearance)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                fold(app, cx);
            }))
            .into_any_element()
    }
}

/// The fold's button in the place of a project's chevron, on a header whose click opens a chat.
pub(super) fn fold_slot(
    group_id: &str,
    collapsed: bool,
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    as_fold_button(
        lane_mark_slot(group_id, appearance.scale),
        collapsed,
        appearance,
    )
}

fn as_fold_button(
    slot: gpui::Stateful<gpui::Div>,
    collapsed: bool,
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    slot.cursor_pointer()
        .hover(|slot| slot.bg(button_hover(appearance)))
        .role(gpui::Role::Button)
        .aria_label(match collapsed {
            true => "Show chats",
            false => "Hide chats",
        })
}

fn lane_mark_slot(group_id: &str, scale: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::SharedString::from(format!("lane-crown-{group_id}")))
        .absolute()
        .left(px((PROJECT_HEADER_CHEVRON_LEFT - 1.0) * scale))
        .top(px(6.0 * scale))
        .size(px(PROJECT_HEADER_CHEVRON_GUTTER * scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0 * scale))
}

fn button_hover(appearance: &SidebarAppearance) -> gpui::Hsla {
    match (appearance.light, appearance.glass) {
        (true, true) => gpui::Hsla::from(gpui::rgb(0xffffff)).opacity(0.85),
        (true, false) => gpui::rgb(0xe4e4e7).into(),
        _ => appearance.hover,
    }
}
