//! The one Download button: the same sign on a sound, a picture, a file card, in the picture
//! viewers and in Media Gen. A press runs the owner's download (`native_docs/download.rs`) and
//! nothing under the button.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Hsla, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px, svg,
};

pub(crate) const DOWNLOAD_ICON: &str = "titlebar/download.svg";

/// What a Download button says and does.
#[derive(Clone)]
pub(crate) struct DownloadPress {
    /// Its words when the tooltip opens: Download, or Cancel Download while the file comes.
    pub(crate) label: Rc<dyn Fn() -> &'static str>,
    pub(crate) press: Rc<dyn Fn(&mut App)>,
}

/// The button in a row beside what it saves, always visible.
pub(crate) fn download_button(
    id: impl Into<SharedString>,
    name: &str,
    color: Hsla,
    scale: f32,
    press: DownloadPress,
) -> AnyElement {
    button(id.into(), name, color, scale, press)
        .hover(move |button| button.bg(color.opacity(0.16)))
        .into_any_element()
}

/// The button on a picture's top right corner, there while the pointer is over `group`, the
/// picture's own hover group. The picture's element must be `relative`.
///
/// SEE-ALSO: the picture viewers' toolbar has the same fill (`in_window_bubble`).
pub(crate) fn picture_download_button(
    id: impl Into<SharedString>,
    name: &str,
    group: impl Into<SharedString>,
    scale: f32,
    glass: bool,
    press: DownloadPress,
) -> AnyElement {
    let look = crate::app::native_sidebar::tooltips::in_window_bubble(glass);
    let color = super::titlebar_popup_menu_foreground();
    let hover = look.fill.blend(color.opacity(0.14));
    button(id.into(), name, color, scale, press)
        .absolute()
        .top(px(4.0 * scale))
        .right(px(4.0 * scale))
        .bg(look.fill)
        .border_1()
        .border_color(look.border)
        .opacity(0.0)
        .group_hover(group, |button| button.opacity(1.0))
        .hover(move |button| button.bg(hover))
        .into_any_element()
}

fn button(
    id: SharedString,
    name: &str,
    color: Hsla,
    scale: f32,
    press: DownloadPress,
) -> gpui::Stateful<gpui::Div> {
    let DownloadPress { label, press } = press;
    let said = ghostex_i18n::tr("Download");
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!("{said} {name}")))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(26.0 * scale))
        .rounded(px(6.0 * scale))
        .cursor_pointer()
        .child(
            svg()
                .path(DOWNLOAD_ICON)
                .size(px(15.0 * scale))
                .flex_none()
                .text_color(color),
        )
        .tooltip(move |window, cx| crate::app::screenshot_mode::tooltip(label()).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            press(cx);
        })
}
