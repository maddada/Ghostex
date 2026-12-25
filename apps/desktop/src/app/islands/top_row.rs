//! The slim row over the strip: which project it is, New pane, and the project's Start, Open and
//! Commit, which are the ones of Classic's header (render/workarea_header/action_buttons.rs).
//!
//! CDXC:Islands 2026-12-25 DECISION:
//! User (Q135, "One strip per project", on a page that showed "One slim row: New pane, Start, Open, Commit"): the row is there in every strip. Supersedes New pane at the top of Flow's own sidebar, which is gone. Start, Open and Commit always show here unless Settings hides them: Classic's pins only choose between its header and its ⋯ menu, and this row has no such menu.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseButton,
    ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use gpui_component::h_flex;

use crate::GhostexGpuiApp;
use crate::app::consts::{TITLEBAR_CONTROL_HEIGHT, WORKAREA_HEADER_TITLE_TEXT_SIZE};
use crate::app::helpers::*;
use crate::app::render::window_drag_region::window_drag_region;

pub(super) const TOP_ROW_HEIGHT: f32 = 36.0;
/// Narrower than this the buttons are icons, as Classic's are.
const LABELS_FROM: f32 = 640.0;
/// From the strip's edge to the project's icon, which lines up with what an island's bar starts with.
const INSET: f32 = 10.0;
/// A longer name must not push the buttons out.
const NAME_WIDEST: f32 = 260.0;
const COMPUTER_WIDEST: f32 = 120.0;

impl GhostexGpuiApp {
    /// `left` is where the strip rests from the sidebar's edge, `past_lights` how far the window's
    /// lights reach in from there.
    pub(super) fn render_islands_top_row(
        &self,
        left: f32,
        past_lights: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let beside = self.sidebar_rail_width() + self.panel_motion.sidebar.frame().extent;
        let width = window.viewport_size().width.as_f32() - beside - left;
        let compact = width < LABELS_FROM;
        // Named by what the buttons work in: in a worktree's chat that is the worktree.
        let project = self.islands_row_project();
        let icon = project
            .and_then(|snapshot| snapshot.project_icon_data_url.as_deref())
            .and_then(gpui_project_icon_image_from_data_url);
        let name = match project {
            Some(project) => project.display_name.clone(),
            None => self.islands_window_name(cx).unwrap_or_default(),
        };
        let computer = project.and_then(|_| self.islands_row_computer());
        // The strips without a project have no folder to run, open or commit anything in.
        let buttons = match project {
            Some(_) => self.render_project_buttons(compact, |_| true, window, cx),
            None => Vec::new(),
        };
        let row = h_flex()
            .id("islands-top-row")
            .flex_shrink_0()
            .w_full()
            .h(px(TOP_ROW_HEIGHT))
            .items_center()
            .pl(px(left + past_lights + INSET))
            .pr(px(WORK_AREA_FRAME_MARGIN))
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.0))
                    .mr(px(8.0))
                    .text_size(px(WORKAREA_HEADER_TITLE_TEXT_SIZE))
                    .children(icon.map(|icon| {
                        img(icon)
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(4.0))
                            .object_fit(ObjectFit::Fill)
                    }))
                    .when(!name.is_empty(), |place| {
                        place.child(
                            div()
                                .id("islands-top-row-project")
                                .max_w(px(NAME_WIDEST))
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(titlebar_project_text_color())
                                .child(crate::app::screenshot_mode::masked_string(name)),
                        )
                    })
                    .children(computer.map(|computer| {
                        div()
                            .id("islands-top-row-computer")
                            .max_w(px(COMPUTER_WIDEST))
                            .flex_shrink_0()
                            .truncate()
                            .text_color(titlebar_inactive_text_color())
                            .child(crate::app::screenshot_mode::masked_string(computer))
                    })),
            )
            .child(self.render_new_pane_button(compact, cx))
            .child(div().flex_1())
            .children(buttons);
        window_drag_region(row).into_any_element()
    }

    fn render_new_pane_button(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = ghostex_i18n::tr("New pane");
        titlebar_split_button_frame(h_flex().id("islands-new-pane"), TITLEBAR_CONTROL_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .gap(px(6.0))
            .px(px(if compact { 7.0 } else { 9.0 }))
            .role(gpui::Role::Button)
            .aria_label(label.to_string())
            .text_size(px(12.5))
            .text_color(titlebar_icon_color())
            .cursor_default()
            .hover(|button| {
                button
                    .bg(titlebar_split_button_hover_color())
                    .text_color(titlebar_split_button_hover_text_color())
            })
            .child(titlebar_svg_icon(
                "titlebar/layout-board-split.svg",
                15.0,
                titlebar_icon_color(),
            ))
            .when(!compact, |button| button.child(label.to_string()))
            .when(compact, |button| {
                button.tooltip(move |window, cx| {
                    let label = SharedString::from(ghostex_i18n::tr("New pane").to_string());
                    titlebar_tooltip(label, window, cx)
                })
            })
            // Off the row, which moves the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.islands_open_new_pane(cx);
            }))
            .into_any_element()
    }
}
