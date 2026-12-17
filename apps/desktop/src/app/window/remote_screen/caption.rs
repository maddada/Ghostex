//! The remote screen window's own minimize, maximize and close at the right end of its top bar,
//! where the app's other windows have them: on Windows, and on Linux where nothing else draws a
//! title bar (CDXC:Titlebar 2026-11-15 in app/helpers/titlebar/window_caption.rs).

use gpui::{AnyElement, Context, Window};

use super::top_bar::ScreenBar;

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn caption_buttons(_: &Window, _: &mut Context<ScreenBar>) -> Option<AnyElement> {
    None
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(super) fn caption_buttons(window: &Window, cx: &mut Context<ScreenBar>) -> Option<AnyElement> {
    use crate::GpuiWindowCaptionControl as Control;
    use gpui::{IntoElement as _, ParentElement as _, Styled as _, div, px};

    if window.is_fullscreen() || !crate::app::helpers::app_draws_window_caption(window) {
        return None;
    }
    let minimize = crate::app::helpers::window_minimize_available(window)
        .then(|| caption_button(Control::Minimize, cx));
    let maximize = if window.is_maximized() {
        Control::Restore
    } else {
        Control::Maximize
    };
    Some(
        div()
            .flex_none()
            .h_full()
            .flex()
            .ml(px(6.0))
            // Into the window's corner, past the bar's own padding.
            .mr(px(-super::top_bar::BAR_PADDING))
            .children(minimize)
            .child(caption_button(maximize, cx))
            .child(caption_button(Control::Close, cx))
            .into_any_element(),
    )
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn caption_button(
    control: crate::GpuiWindowCaptionControl,
    cx: &mut Context<ScreenBar>,
) -> AnyElement {
    use gpui::{
        InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb,
        rgba, svg,
    };

    let windows_close =
        cfg!(target_os = "windows") && matches!(control, crate::GpuiWindowCaptionControl::Close);
    let button = div()
        .id(control.element_id())
        .flex_none()
        .h_full()
        .w(px(crate::TITLEBAR_WINDOW_BUTTON_WIDTH))
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .hover(move |this| {
            this.bg(if windows_close {
                rgb(0xc42b1c)
            } else {
                rgba(0xffffff1f)
            })
        })
        .child(
            svg()
                .path(control.icon_path())
                .size(px(control.icon_size()))
                .text_color(rgb(super::top_bar::ICON)),
        );
    #[cfg(target_os = "windows")]
    {
        let _ = cx;
        button
            .window_control_area(control.window_control_area())
            .into_any_element()
    }
    #[cfg(target_os = "linux")]
    {
        use crate::GpuiWindowCaptionControl as Control;
        use gpui::StatefulInteractiveElement as _;
        button
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, _, window, cx| match control {
                Control::Minimize => window.minimize_window(),
                Control::Maximize | Control::Restore => {
                    window.zoom_window();
                    cx.notify();
                }
                Control::Close => cx.emit(super::top_bar::BarEvent::Close),
            }))
            .into_any_element()
    }
}
