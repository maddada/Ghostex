//! A project's folders on its header: the folder count chip after the name, and the folder rows it
//! unfolds above the project's chats (the main folder starred, then each extra folder). A click on
//! a row opens the folder; a right-click opens its menu (gx-core `project_folder_menu`).
//!
//! CDXC:Projects 2026-12-15 DECISION: user (Q1584 to Q1586, "Projects with several folders"): a
//! project keeps a main folder plus extra folders, shown behind a folder count chip on the project
//! header that unfolds the folder rows ("Count chip, folders on expand"), on the desktop and the
//! phone. The chip shows only while the project has extra folders; its count is every folder, the
//! main one included. Whether the rows are unfolded is kept per project like the other folds
//! (`expandedProjectFoldersById`).
//! SEE-ALSO: server/src/domain/project_folders.rs, packages/gx-core/src/sidebar_menu/project_folders.rs,
//! apps/desktop/src/app/gx_store/project_folders.rs (the calls), apps/mobile/app/src/components/sessions/ProjectFolders.tsx.

use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};

use super::appearance::SidebarAppearance;
use super::model::NativeSidebarGroup;
use crate::{GhostexGpuiApp, app::helpers::*};

const FOLDERS_ICON: &str = "titlebar/folders.svg";
const FOLDER_ICON: &str = "titlebar/folder.svg";
const MAIN_FOLDER_ICON: &str = "titlebar/star-filled.svg";

/// One folder row: its path, its label, and the menu a right-click opens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NativeProjectFolder {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) main: bool,
    pub(crate) missing: bool,
    pub(crate) menu: Value,
    /// What a click does: open the folder (`None` for a missing one).
    pub(crate) open: Option<Value>,
}

/// A project's folders, present only while it has extra folders.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NativeProjectFolders {
    pub(crate) folders: Vec<NativeProjectFolder>,
}

impl NativeProjectFolders {
    pub(crate) fn from_project(
        group_id: &str,
        project: &ghostex_gx_core::ProjectContextView,
    ) -> Option<Arc<Self>> {
        if project.extra_folders.is_empty() {
            return None;
        }
        let menu = |folder: Option<&str>| {
            ghostex_gx_core::menu_to_json(&ghostex_gx_core::project_folder_menu(
                group_id, project, folder,
            ))
        };
        let mut folders = vec![NativeProjectFolder {
            path: project.path.clone(),
            name: ghostex_gx_core::folder_display_name(&project.path).to_string(),
            main: true,
            missing: false,
            menu: menu(None),
            open: Some(json!({
                "type": "command",
                "message": { "type": "openWorkspaceProjectInFinderForGroup", "groupId": group_id },
            })),
        }];
        for extra in &project.extra_folders {
            let missing = project.missing_extra_folders.contains(extra);
            folders.push(NativeProjectFolder {
                path: extra.clone(),
                name: ghostex_gx_core::folder_display_name(extra).to_string(),
                main: false,
                missing,
                menu: menu(Some(extra)),
                open: (!missing).then(|| {
                    json!({
                        "type": "command",
                        "message": {
                            "type": "openProjectFolderPath",
                            "groupId": group_id,
                            "folder": extra,
                        },
                    })
                }),
            });
        }
        Some(Arc::new(Self { folders }))
    }
}

impl GhostexGpuiApp {
    /// The folder count chip after the project's name; nothing for a one-folder project.
    pub(super) fn render_project_folders_chip(
        &self,
        group: &NativeSidebarGroup,
        tooltip_span: super::tooltips::SidebarTooltipSpan,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let folders = group.folders.as_ref()?;
        let scale = appearance.scale;
        let expanded = group.folders_expanded;
        let storage_id = group.storage_id.clone();
        let tooltip = if expanded {
            "Hide folders"
        } else {
            "Show folders"
        };
        let hover = appearance.session_hover;
        let muted = appearance.muted;
        Some(
            h_flex()
                .id(format!("native-project-folders-chip-{}", group.group_id))
                .flex_shrink_0()
                .h(px(18.0 * scale))
                .px(px(5.0 * scale))
                .gap(px(3.0 * scale))
                .items_center()
                .rounded(px(9.0 * scale))
                .border_1()
                .border_color(muted.opacity(0.35))
                .cursor_pointer()
                .role(gpui::Role::Button)
                .aria_label(gpui::SharedString::from(tooltip))
                .aria_expanded(expanded)
                .when(expanded, |chip| chip.bg(hover))
                .hover(move |chip| chip.bg(hover))
                .text_size(px(11.0 * scale))
                .text_color(muted)
                .child(titlebar_svg_icon(FOLDERS_ICON, 12.0 * scale, muted))
                .child(folders.folders.len().to_string())
                // The header's press starts a drag and its click folds the project; a click on the
                // chip does neither.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.dispatch_native_sidebar_ui(
                        json!({ "type": "toggleProjectFolders", "groupId": storage_id }),
                        cx,
                    );
                }))
                .when(
                    self.native_sidebar.pointer_inside
                        && self.native_sidebar.menu.is_none()
                        && !cx.has_active_drag(),
                    |chip| {
                        use gpui_component::tooltip::ManagedTooltipExt as _;
                        chip.managed_discrete_tooltip_with_placement(
                            tooltip_span.placement(),
                            appearance.tooltip_delay,
                            move |window, cx| {
                                super::tooltips::sidebar_tooltip(
                                    tooltip.to_string(),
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

    /// The unfolded folder rows under the header: the main folder first, starred and marked
    /// "main", then each extra folder.
    pub(super) fn render_project_folder_rows(
        &self,
        group: &NativeSidebarGroup,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let folders = group.folders.as_ref().filter(|_| group.folders_expanded)?;
        let scale = appearance.scale;
        let muted = appearance.muted;
        let hover = appearance.session_hover;
        let tooltip_span = self.native_sidebar_tooltip_span(scale);
        let rows = folders.folders.iter().enumerate().map(|(index, folder)| {
            let menu = Arc::new(folder.menu.clone());
            let open = folder.open.clone();
            let icon = if folder.main {
                MAIN_FOLDER_ICON
            } else {
                FOLDER_ICON
            };
            let path = folder.path.clone();
            let owner = super::menus::MenuOwner::default();
            let note = if folder.main {
                Some("main")
            } else if folder.missing {
                Some("missing")
            } else {
                None
            };
            h_flex()
                .on_prepaint(super::menus::record_menu_owner(&owner))
                .id(format!("native-project-folder-{}-{index}", group.group_id))
                .w_full()
                .min_w_0()
                .h(px(26.0 * scale))
                .pl(px(26.0 * scale))
                .pr(px(6.0 * scale))
                .gap(px(6.0 * scale))
                .items_center()
                .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .text_size(px(13.0 * scale))
                .role(gpui::Role::Button)
                .aria_label(gpui::SharedString::from(folder.name.clone()))
                .when(folder.missing, |row| row.opacity(0.6))
                .when(open.is_some(), |row| row.cursor_pointer())
                .hover(move |row| row.bg(hover))
                .child(titlebar_svg_icon(icon, 13.0 * scale, muted))
                .child(div().min_w_0().truncate().child(
                    crate::app::screenshot_mode::masked_string(folder.name.clone()),
                ))
                .children(note.map(|note| {
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.0 * scale))
                        .text_color(muted)
                        .child(note)
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(open) = &open {
                        app.dispatch_native_sidebar_ui(open.clone(), cx);
                    }
                }))
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                })
                // The row shows the folder's name; its full path is the tooltip.
                .when(
                    self.native_sidebar.pointer_inside
                        && self.native_sidebar.menu.is_none()
                        && !cx.has_active_drag(),
                    |row| {
                        use gpui_component::tooltip::ManagedTooltipExt as _;
                        row.managed_discrete_tooltip_with_placement(
                            tooltip_span.placement(),
                            appearance.tooltip_delay,
                            move |window, cx| {
                                super::tooltips::sidebar_tooltip(
                                    path.clone(),
                                    tooltip_span,
                                    scale,
                                    window,
                                    cx,
                                )
                            },
                        )
                    },
                )
        });
        Some(
            gpui_component::v_flex()
                .w_full()
                .flex_shrink_0()
                .pb(px(2.0 * scale))
                .text_color(appearance.foreground)
                .children(rows)
                .into_any_element(),
        )
    }
}
