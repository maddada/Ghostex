//! The row above a page that asks whether its site may use the microphone or the camera: of the
//! Browser's panes, and of a page in an island.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;

use crate::app::consts::*;
use crate::app::helpers::browser::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::browser_toolbar_and_media::*;

pub(crate) fn media_permission_bar<V: 'static>(
    id: &str,
    prompt: &GpuiBrowserMediaPermissionPrompt,
    answer: impl Fn(&mut V, bool, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let icon = if prompt.pending.microphone {
        BROWSER_ICON_MICROPHONE
    } else {
        BROWSER_ICON_CAMERA
    };
    let message = format!(
        "{} wants to use {}",
        gpui_browser_media_permission_display_origin(&prompt.origin),
        gpui_browser_media_permission_kinds_label(prompt.pending),
    );
    let block = answer.clone();
    h_flex()
        .id(format!("ghostex-gpui-browser-media-permission-bar-{id}"))
        .flex_shrink_0()
        .w_full()
        .h(px(BROWSER_MEDIA_PERMISSION_BAR_HEIGHT))
        .items_center()
        .gap(px(8.0))
        .px(px(BROWSER_TOOLBAR_HORIZONTAL_PADDING))
        .bg(browser_toolbar_background())
        .border_b_1()
        .border_color(chrome_color(0x252525, 0xd4d4d4))
        .child(titlebar_svg_icon(
            icon,
            15.0,
            browser_toolbar_button_icon_color(),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.5))
                .text_color(chrome_ink().opacity(0.88))
                .child(crate::app::screenshot_mode::masked_string(message)),
        )
        .child(page_bar_button(
            format!("ghostex-gpui-browser-media-permission-block-{id}"),
            "Block",
            false,
            move |this, _window, cx| block(this, false, cx),
            cx,
        ))
        .child(page_bar_button(
            format!("ghostex-gpui-browser-media-permission-allow-{id}"),
            "Allow",
            true,
            move |this, _window, cx| answer(this, true, cx),
            cx,
        ))
        .into_any_element()
}

/// A button of a row above a page.
pub(crate) fn page_bar_button<V: 'static>(
    id: String,
    label: &'static str,
    primary: bool,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let (background, hover_background, border, text) = if primary {
        (0.16, 0.22, 0.28, 0.95)
    } else {
        (0.06, 0.11, 0.16, 0.8)
    };

    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .h(px(24.0))
        .items_center()
        .justify_center()
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
        .border_1()
        .border_color(chrome_ink().opacity(border))
        .bg(chrome_ink().opacity(background))
        .px(px(12.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(chrome_ink().opacity(text))
        .cursor_pointer()
        .hover(|this| this.bg(chrome_ink().opacity(hover_background)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _event: &MouseUpEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                on_click(this, window, cx);
            }),
        )
        .child(label)
        .into_any_element()
}
