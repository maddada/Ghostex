//! What says that some computers are left out: the line above the projects for the whole sidebar,
//! and "2 of 3" after a project's name for that project. Both open the list that left them out.
//!
//! CDXC:RemoteMachines 2027-01-01 SEE-ALSO: packages/gx-core/src/sidebar_view/computers.rs (the
//! decision), packages/gx-core/src/sidebar_menu/computers.rs (the list).

use ghostex_gx_core::{COMPUTERS_LIST_KEY, PICK_COMPUTERS, computers_shown};
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, Rgba,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use serde_json::{Value, json};

use super::appearance::SidebarAppearance;
use super::menus::{MenuOwner, SidebarMenuOpener, press_position, record_menu_owner};
use super::model::{NativeSidebarGroup, NativeSidebarSnapshot};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// The line's height, before the zoom.
const LINE_HEIGHT: f32 = 28.0;
/// The tallest the list gets, before the zoom: a long one scrolls.
pub(super) const COMPUTERS_MENU_HEIGHT: f32 = 440.0;

/// How many computers show while some are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComputersLeftOut {
    pub(crate) shown: usize,
    pub(crate) all: usize,
    /// The most urgent wait among the chats left out: `approval`, `question` or `attention`.
    pub(crate) wait: Option<String>,
}

/// The colour of a hidden chat's wait, as its row's own status dot has it.
pub(super) fn wait_color(wait: &str) -> Rgba {
    match wait {
        "approval" => rgb(super::status::APPROVAL_COLOR),
        "question" => rgb(super::status::QUESTION_COLOR),
        _ => rgb(0x95d7f6),
    }
}

pub(super) fn wait_dot(wait: &str, scale: f32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(7.0 * scale))
        .rounded_full()
        .bg(wait_color(wait))
}

/// The rows of the list named `key` somewhere in `menu`: the whole sidebar's is named "", a
/// project's by its group id.
pub(super) fn computers_list<'a>(menu: &'a Value, key: &str) -> Option<&'a Value> {
    menu.as_array()?.iter().find_map(|item| {
        let children = item.get("children")?;
        match children[0][COMPUTERS_LIST_KEY].as_str() {
            Some(found) if found == key => Some(children),
            _ => computers_list(children, key),
        }
    })
}

impl NativeSidebarGroup {
    /// What the project itself leaves out of the computers the sidebar shows.
    pub(super) fn computers_left_out(&self) -> Option<ComputersLeftOut> {
        let hidden = || self.machine_names.iter().filter(|chip| chip.hidden);
        let count = hidden().count();
        (count > 0).then(|| ComputersLeftOut {
            shown: self.machine_names.len() - count,
            all: self.machine_names.len(),
            wait: ["approval", "question", "attention"]
                .into_iter()
                .find(|wait| hidden().any(|chip| chip.hidden_needs_you.as_deref() == Some(wait)))
                .map(str::to_owned),
        })
    }
}

impl GhostexGpuiApp {
    /// The line above the projects, while computers are left out of the whole sidebar.
    pub(super) fn render_native_sidebar_computers_line(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let left_out = snapshot.computers_left_out.as_ref()?;
        let menu = computers_list(&snapshot.more_menu, "")?.clone();
        let machines = menu[0]["tools"][0]["command"]["machines"].clone();
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let text = tr_args(
            "{shown} of {all} computers",
            &[
                ("shown", &left_out.shown.to_string()),
                ("all", &left_out.all.to_string()),
            ],
        );
        let says = match &left_out.wait {
            Some(_) => format!("{text}. {}", tr("A hidden chat needs you")),
            None => text.clone(),
        };
        let hover = appearance.session_hover;
        let owner: MenuOwner = Default::default();
        let opens = owner.clone();
        let open = h_flex()
            .id("native-sidebar-computers-line")
            .role(gpui::Role::Button)
            .aria_label(says)
            .flex_1()
            .min_w_0()
            .h_full()
            .pl(px(super::top_rows::TOP_ROW_PADDING * scale))
            .gap(px(super::top_rows::TOP_ROW_ICON_GAP * scale))
            .cursor_pointer()
            .child(titlebar_svg_icon(
                gpui_sidebar_command_icon_asset_path(Some("filter")),
                super::top_rows::TOP_ROW_ICON * scale,
                appearance.chrome_icon,
            ))
            .child(div().min_w_0().truncate().child(text))
            .children((left_out.wait.as_deref()).map(|wait| wait_dot(wait, scale)))
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                let Some(owner) = opens.get() else { return };
                Self::show_native_sidebar_menu_from(
                    &menu,
                    SidebarMenuOpener::below(owner)
                        .toggled_by("native-sidebar-computers-line", press_position(event))
                        .capped(COMPUTERS_MENU_HEIGHT),
                    scale,
                    window,
                    cx,
                );
            });
        let open = self.sidebar_focus_stop(
            open,
            "computers-line",
            super::focus_order::SidebarStopPlace::Fixed,
            appearance,
            cx,
        );
        let show_all = h_flex()
            .id("native-sidebar-computers-line-all")
            .role(gpui::Role::Button)
            .aria_label(tr("Show every computer"))
            .flex_none()
            .size(px(LINE_HEIGHT * scale))
            .justify_center()
            .cursor_pointer()
            .rounded(px(6.0 * scale))
            .hover(move |button| button.bg(hover))
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(tr("Show every computer")).build(window, cx)
            })
            .child(titlebar_svg_icon(
                gpui_sidebar_command_icon_asset_path(Some("x")),
                13.0 * scale,
                appearance.chrome_icon,
            ))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                let command = json!({
                    "type": PICK_COMPUTERS, "pick": "all", "machines": machines,
                });
                app.dispatch_native_sidebar_ui(command, cx);
            }));
        let line = h_flex()
            .on_prepaint(record_menu_owner(&owner))
            .w_full()
            .h(px(LINE_HEIGHT * scale))
            .rounded(px(6.0 * scale))
            .bg(hover)
            .text_size(px(super::top_rows::TOP_ROW_TEXT * scale))
            .child(open)
            .child(show_all);
        Some(super::top_rows::top_row_in_sidebar(insets, line).into_any_element())
    }

    /// "2 of 3" after a project's name, while it leaves computers out.
    pub(super) fn render_project_computers_left_out(
        &self,
        group: &NativeSidebarGroup,
        appearance: &SidebarAppearance,
    ) -> Option<AnyElement> {
        let left_out = group.computers_left_out()?;
        let menu = computers_list(&group.menu, &group.group_id)?.clone();
        let scale = appearance.scale;
        let text = computers_shown(left_out.shown, left_out.all);
        let hover = appearance.session_hover;
        let owner: MenuOwner = Default::default();
        let opens = owner.clone();
        let trigger = format!("native-project-computers-{}", group.group_id);
        let button = h_flex()
            .on_prepaint(record_menu_owner(&owner))
            .id(trigger.clone())
            .role(gpui::Role::Button)
            .aria_label(tr_args(
                "{shown} of {all} computers",
                &[
                    ("shown", &left_out.shown.to_string()),
                    ("all", &left_out.all.to_string()),
                ],
            ))
            .flex_none()
            .gap(px(4.0 * scale))
            .px(px(3.0 * scale))
            .rounded(px(3.0 * scale))
            .cursor_pointer()
            .hover(move |button| button.bg(hover))
            .text_size(px(11.5 * scale))
            .text_color(appearance.muted)
            .children((left_out.wait.as_deref()).map(|wait| wait_dot(wait, scale)))
            .child(text)
            // The header's own press starts a drag and its click folds the project.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                let Some(owner) = opens.get() else { return };
                Self::show_native_sidebar_menu_from(
                    &menu,
                    SidebarMenuOpener::below(owner)
                        .toggled_by(trigger.clone(), press_position(event))
                        .capped(COMPUTERS_MENU_HEIGHT),
                    scale,
                    window,
                    cx,
                );
            });
        Some(button.into_any_element())
    }

    /// Folds or unfolds the rows at the end of the open menu (the offline computers).
    pub(super) fn fold_native_sidebar_menu_rows(&mut self, cx: &mut gpui::Context<Self>) {
        let panel = (self.native_sidebar.menu.as_mut()).and_then(|menu| menu.panels.last_mut());
        if let Some(panel) = panel {
            panel.toggle_fold();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_found_by_its_name_wherever_it_is() {
        let list = |key: &str| json!([{ COMPUTERS_LIST_KEY: key }]);
        let menu = json!([
            { "label": "Add Project" },
            { "label": "Sort & Filter", "children": [{ "label": "Computers", "children": list("") }] },
            { "label": "Computers", "children": list("project:a") },
        ]);
        assert_eq!(computers_list(&menu, ""), Some(&list("")));
        assert_eq!(computers_list(&menu, "project:a"), Some(&list("project:a")));
        assert_eq!(computers_list(&menu, "project:b"), None);
    }
}
