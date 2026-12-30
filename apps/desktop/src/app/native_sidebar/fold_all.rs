//! The button before the bell in the sidebar's top row: one press folds every project of the Space
//! on screen, the next opens them again.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;
use serde_json::{Value, json};

use super::appearance::SidebarAppearance;
use super::navigation::{
    SIDEBAR_TOP_ROW_BUTTON_HEIGHT, SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH, SIDEBAR_TOP_ROW_BUTTON_RADIUS,
    SIDEBAR_TOP_ROW_BUTTON_WIDTH,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::{titlebar_disabled_text_color, titlebar_svg_icon};
use crate::app::native_inbox::fold_all_picture;

/// What the next press does to the projects on screen.
pub(super) struct ProjectsFold {
    any_open: bool,
    label: &'static str,
    picture: &'static str,
    action: &'static str,
}

impl ProjectsFold {
    fn new(any_open: bool, unified: bool) -> Self {
        let (label, picture) = fold_all_picture(any_open);
        Self {
            any_open,
            // The Unified groups all open again, whichever were open before.
            label: match unified && !any_open {
                true => "Expand All",
                false => label,
            },
            picture,
            action: match unified {
                true => ghostex_gx_core::UNIFIED_TOGGLE_GROUPS_ACTION,
                false => ghostex_gx_core::TOGGLE_PROJECTS_ACTION,
            },
        }
    }

    /// Whether `row` of the sidebar's menu is Collapse All.
    fn is_menu_row(row: &Value) -> bool {
        row["command"]["type"] == "sidebarAction"
            && [
                ghostex_gx_core::UNIFIED_TOGGLE_GROUPS_ACTION,
                ghostex_gx_core::TOGGLE_PROJECTS_ACTION,
            ]
            .iter()
            .any(|action| row["command"]["action"] == *action)
    }
}

impl GhostexGpuiApp {
    /// What the next press on Collapse All does, or `None` while no projects that fold are on
    /// screen. Whether the list has any is the menu's own answer: gx-core gives it a Collapse All
    /// row only then (`more_menu`).
    pub(super) fn native_sidebar_projects_fold(&self) -> Option<ProjectsFold> {
        let sidebar = &self.native_sidebar;
        let snapshot = sidebar.snapshot.as_ref()?;
        let row =
            (snapshot.more_menu.as_array()?.iter()).find(|row| ProjectsFold::is_menu_row(row))?;
        if let Some(unified) = &sidebar.unified {
            let folded = &self.gx_store.unified_sidebar.saved.folded_groups;
            let mut groups = unified.groups.iter();
            return (!unified.groups.is_empty()).then(|| {
                ProjectsFold::new(groups.any(|group| !folded.contains(&group.repo_key)), true)
            });
        }
        let other_list = snapshot.bots_mode
            || snapshot.gbots_mode
            || snapshot.autopilot_mode
            || self.native_extension_sidebar_view().active.is_some();
        let any_open = row["icon"] == ghostex_gx_core::COLLAPSE_ALL_ICON;
        (!other_list).then(|| ProjectsFold::new(any_open, false))
    }

    /// Leaves Collapse All out of the menu while the top row has its button or no projects are on
    /// screen, and else has it say what the next press does: the Unified groups fold without the
    /// menu being rebuilt.
    pub(super) fn settle_collapse_all_menu_row(&self, rows: &mut Vec<Value>, button_in_row: bool) {
        let fold = (!button_in_row)
            .then(|| self.native_sidebar_projects_fold())
            .flatten();
        let Some(fold) = fold else {
            rows.retain(|row| !ProjectsFold::is_menu_row(row));
            return;
        };
        for row in rows.iter_mut().filter(|row| ProjectsFold::is_menu_row(row)) {
            row["label"] = Value::from(fold.label);
            row["icon"] = Value::from(match fold.any_open {
                true => ghostex_gx_core::COLLAPSE_ALL_ICON,
                false => ghostex_gx_core::EXPAND_ALL_ICON,
            });
        }
    }

    /// CDXC:Sidebar 2026-12-30 DECISION:
    /// User (issue #3382): "let's move it to the menu itself at the very top, and then move "Collapse and Expand" out to where this "Add Project" button was (because I always like to collapse and expand all of my projects, and I use it often). [...] the collapse and expand should just be an icon and should change the icon based on the state of the project, basically in the current space that is being shown in the sidebar. [...] if I open Gbots or whatever and it takes over my sidebar, then it doesn't make sense to show this button for expand and collapse. It should be just disabled in that case, faded out." So Add Project is always the menu's first row, and this button keeps its place in every list, faded and dead while no projects are on screen. This supersedes the 2026-11-11 decisions that put Add project in the top row (Q2420, Q2502) and Collapse All in the menu (Q2500).
    pub(super) fn render_native_sidebar_fold_all_button(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        // Claude's header draws this row while the sidebar, and so its projects, are hidden.
        let fold = (self.native_sidebar.focus_stops.recording())
            .then(|| self.native_sidebar_projects_fold())
            .flatten();
        let enabled = fold.is_some();
        let ProjectsFold {
            label,
            picture,
            action,
            ..
        } = fold.unwrap_or_else(|| ProjectsFold::new(true, false));
        let color = match enabled {
            true => appearance.chrome_icon,
            false => titlebar_disabled_text_color(),
        };
        div()
            .id("native-sidebar-fold-all")
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label))
            .when(cfg!(target_os = "windows"), |button| button.occlude())
            .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .w(px(SIDEBAR_TOP_ROW_BUTTON_WIDTH * scale))
            .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .flex()
            .flex_shrink(1.0)
            .min_w(px(SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH * scale))
            .items_center()
            .justify_center()
            .cursor_default()
            .child(titlebar_svg_icon(picture, 15.0 * scale, color))
            .when(enabled, |button| {
                button
                    .hover(|button| button.bg(appearance.hover))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.dispatch_native_sidebar_ui(
                            json!({"type": "sidebarAction", "action": action}),
                            cx,
                        );
                    }))
                    .map(|button| {
                        self.sidebar_focus_stop(
                            button,
                            "navigation:fold-all",
                            super::focus_order::SidebarStopPlace::Fixed,
                            appearance,
                            cx,
                        )
                    })
            })
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Right,
                appearance.tooltip_delay,
                move |window, cx| {
                    super::tooltips::sidebar_style_tooltip(
                        ghostex_i18n::tr(label).to_string(),
                        window,
                        cx,
                    )
                },
            )
            .into_any_element()
    }
}
