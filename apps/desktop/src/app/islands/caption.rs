//! Minimize, maximize and close where Ghostex draws them itself: Windows, and Linux windows without
//! a title bar of their own (`app_draws_window_caption`). Classic has them in its header, which Flow
//! does not draw, so here they lie in the window's top right corner, and what reaches under them
//! steps around them (`Place::caption`, `IslandsStage::step`).
//!
//! CDXC:Islands 2026-12-28 DECISION:
//! User: "Please align the buttons for the window with the buttons for the panes", and of the pane's X beside the window's: "The guy got confused, and he kept closing his Ghostex window instead of closing just the pane." On the page with both questions they picked "One line, window's buttons stay wide" and "B + C": the window's buttons have the centre line, icon size and stroke of a pane's and grow with its bar, each stays 46 wide as in other Windows apps, they get a corner of their own that the pane steps around, as it does around the macOS lights, and the X asks first (close_window.rs). A pane's own X stays at its top right (bar.rs). Classic keeps its buttons as they are: it has no second X beside them.

use ghostex_islands_core::metrics::HEADER_H;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgb, svg,
};

use super::bar::{BUTTON, RADIUS};
use crate::app::consts::TITLEBAR_WINDOW_BUTTON_WIDTH;
use crate::app::helpers::{
    WORK_AREA_FRAME_MARGIN, app_draws_window_caption, titlebar_button_hover_color,
    titlebar_icon_color, titlebar_icon_hover_color, window_minimize_available,
};
use crate::app::native_chat::zoom::chat_scale;
use crate::{GhostexGpuiApp, GpuiWindowCaptionControl};

/// A pane's own buttons have icons of this size.
pub(super) const ICON: f32 = 15.0;
/// What the corner has left of its first button.
const BEFORE: f32 = 6.0;

impl GhostexGpuiApp {
    /// How far the corner with the window's buttons reaches into the strip from its right edge.
    pub(crate) fn islands_caption_width(&self, window: &Window) -> f32 {
        if !app_draws_window_caption(window) {
            return 0.0;
        }
        let buttons = if window_minimize_available(window) {
            3.0
        } else {
            2.0
        };
        (buttons * TITLEBAR_WINDOW_BUTTON_WIDTH + BEFORE) * chat_scale() - WORK_AREA_FRAME_MARGIN
    }

    /// They reach the window's very corner, past the strip's margin, so throwing the pointer there
    /// lands on Close (CDXC:Titlebar 2026-10-03 in titlebar/open_targets_and_window_controls.rs).
    pub(crate) fn render_islands_caption(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use GpuiWindowCaptionControl as Control;
        if !app_draws_window_caption(window) {
            return None;
        }
        let size = match window.is_maximized() {
            true => Control::Restore,
            false => Control::Maximize,
        };
        let minimize = window_minimize_available(window).then_some(Control::Minimize);
        let controls = minimize.into_iter().chain([size, Control::Close]);
        // A window with a rounded frame of its own would have its corner painted over.
        let fills = !matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        ) || cfg!(target_os = "windows");
        let buttons = controls
            .map(|control| self.islands_caption_button(control, fills, cx))
            .collect::<Vec<_>>();
        Some(
            div()
                .id("islands-window-buttons")
                .absolute()
                .top(px(-WORK_AREA_FRAME_MARGIN))
                .right_0()
                .h(px(WORK_AREA_FRAME_MARGIN + HEADER_H * chat_scale()))
                .flex()
                .children(buttons)
                .into_any_element(),
        )
    }

    fn islands_caption_button(
        &self,
        control: GpuiWindowCaptionControl,
        fills: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = chat_scale();
        let group = control.element_id();
        let red = cfg!(target_os = "windows") && matches!(control, GpuiWindowCaptionControl::Close);
        // The very X of a pane.
        let icon = match control {
            GpuiWindowCaptionControl::Close => "titlebar/x.svg",
            _ => control.icon_path(),
        };
        let ink = match red {
            true => gpui::white(),
            false => titlebar_icon_hover_color(),
        };
        let wash = div()
            .id("wash")
            .absolute()
            .map(|wash| match fills {
                true => wash.inset_0(),
                false => {
                    let side = |whole: f32| px((whole - BUTTON) * 0.5 * scale);
                    wash.left(side(TITLEBAR_WINDOW_BUTTON_WIDTH))
                        .top(px(WORK_AREA_FRAME_MARGIN) + side(HEADER_H))
                        .size(px(BUTTON * scale))
                        .rounded(px(RADIUS * scale))
                }
            })
            .group_hover(group, move |wash| match red {
                true => wash.bg(rgb(0xC42B1C)),
                false => wash.bg(titlebar_button_hover_color()),
            })
            .when(red, |wash| {
                wash.group_active(group, |wash| wash.bg(rgb(0xB22A1B)))
            });
        let button = div()
            .id(group)
            .group(group)
            .role(Role::Button)
            .aria_label(ghostex_i18n::tr(match control {
                GpuiWindowCaptionControl::Minimize => "Minimize window",
                GpuiWindowCaptionControl::Maximize => "Maximize window",
                GpuiWindowCaptionControl::Restore => "Restore window",
                GpuiWindowCaptionControl::Close => "Close window",
            }))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(TITLEBAR_WINDOW_BUTTON_WIDTH * scale))
            .h_full()
            .pt(px(WORK_AREA_FRAME_MARGIN))
            .occlude()
            .cursor_default()
            .child(wash)
            .child(
                svg()
                    .size(px(ICON * scale))
                    .path(icon)
                    .text_color(titlebar_icon_color())
                    .group_hover(group, move |icon| icon.text_color(ink)),
            );
        #[cfg(target_os = "windows")]
        let button = button
            .window_control_area(control.window_control_area())
            .when(red, |button| {
                // Windows closes the window itself once this click is let through.
                button.on_click(cx.listener(|this, _, window, cx| {
                    if this.islands_ask_before_window_close(window, cx) {
                        cx.stop_propagation();
                    }
                }))
            });
        #[cfg(target_os = "linux")]
        let button = button.on_click(cx.listener(move |this, _, window, cx| match control {
            GpuiWindowCaptionControl::Minimize => window.minimize_window(),
            // Hyprland's maximize can leave the window's size unchanged, so the icon is redrawn
            // from the new state rather than a resize.
            GpuiWindowCaptionControl::Maximize | GpuiWindowCaptionControl::Restore => {
                window.zoom_window();
                cx.notify();
            }
            GpuiWindowCaptionControl::Close => {
                if !this.islands_ask_before_window_close(window, cx)
                    && this.workspace_window_should_close(window, cx)
                {
                    window.remove_window();
                }
            }
        }));
        button.into_any_element()
    }
}
