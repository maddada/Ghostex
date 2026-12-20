//! The slim rows docked at the sidebar's bottom (Connect a Phone in phone_card.rs, Report a bug or
//! feedback in feedback_bar.rs, and a computer short of room): one shape, [`bottom_bar_row`], and
//! the low-room rows themselves, one per computer (`app/computer_load_warning.rs` keeps what they
//! say and starts the fix a click asks for).

use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;

use super::appearance::SidebarAppearance;
use crate::app::helpers::*;
use crate::*;

/// The low-room row's × (CDXC:Resources 2026-12-16 in server/src/computer_load/notice.rs).
const HIDE_LABEL: &str = "Hide until there's room again";

impl GhostexGpuiApp {
    /// One slim bottom row: 28px, the icon at 13px and the label in 12px muted text, inset like
    /// the session rows, with the hover wash while `clickable`. Callers add the click, the
    /// accessibility words and any trailing button.
    pub(crate) fn native_sidebar_bottom_bar_row(
        &self,
        id: impl Into<ElementId>,
        icon: &'static str,
        label: impl Into<SharedString>,
        top_margin: f32,
        clickable: bool,
        appearance: &SidebarAppearance,
    ) -> Stateful<gpui::Div> {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        h_flex()
            .id(id)
            .flex_shrink_0()
            .ml(px(insets.left))
            .mr(px(insets.right))
            .mt(px(top_margin * scale))
            .mb(px(4.0 * scale))
            .h(px(28.0 * scale))
            .pl(px(8.0 * scale))
            .pr(px(4.0 * scale))
            .gap(px(7.0 * scale))
            .items_center()
            .rounded(px(7.0 * scale))
            .text_size(px(12.0 * scale))
            .text_color(appearance.muted)
            .when(clickable, |row| {
                row.cursor_pointer().hover(|row| row.bg(appearance.hover))
            })
            .occlude()
            .child(titlebar_svg_icon(icon, 13.0 * scale, appearance.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(crate::app::screenshot_mode::masked_string(label.into())),
            )
    }

    /// One row per computer short of memory or disk, gone by itself once it has room again
    /// (CDXC:Resources 2026-12-16 in app/computer_load_warning.rs).
    pub(crate) fn render_native_sidebar_computer_load_rows(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let tooltip_delay = appearance.tooltip_delay;
        let scale = appearance.scale;
        crate::app::computer_load_warning::current()
            .into_iter()
            .map(|warning| {
                let clickable = warning.fix_draft.is_some()
                    || warning.machine_id == ghostex_gx_core::LOCAL_MACHINE_ID;
                let detail = warning.detail.clone();
                let machine_id = warning.machine_id.clone();
                let dismiss_machine_id = warning.machine_id.clone();
                self.native_sidebar_bottom_bar_row(
                    SharedString::from(format!(
                        "native-sidebar-computer-load-{}",
                        warning.machine_id
                    )),
                    "titlebar/alert-triangle.svg",
                    warning.label.clone(),
                    2.0,
                    clickable,
                    appearance,
                )
                .role(gpui::Role::Button)
                .aria_label(format!("{}. {}", warning.label, warning.detail))
                .on_click(cx.listener(move |app, _, window, cx| {
                    cx.stop_propagation();
                    app.activate_computer_load_row(&machine_id, window, cx);
                }))
                .managed_discrete_tooltip_with_placement(
                    ManagedTooltipPlacement::Right,
                    tooltip_delay,
                    move |window, cx| {
                        super::tooltips::sidebar_style_tooltip(detail.clone(), window, cx)
                    },
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "native-sidebar-computer-load-hide-{}",
                            warning.machine_id
                        )))
                        .flex_shrink_0()
                        .size(px(20.0 * scale))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                        .cursor_pointer()
                        .hover(|button| button.bg(appearance.hover))
                        .role(gpui::Role::Button)
                        .aria_label(HIDE_LABEL)
                        .tooltip(|window, cx| {
                            crate::app::screenshot_mode::tooltip(HIDE_LABEL).build(window, cx)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.dismiss_computer_load_row(&dismiss_machine_id, cx);
                        }))
                        .child(titlebar_svg_icon(
                            "titlebar/x.svg",
                            11.0 * scale,
                            appearance.muted,
                        )),
                )
                .into_any_element()
            })
            .collect()
    }
}
