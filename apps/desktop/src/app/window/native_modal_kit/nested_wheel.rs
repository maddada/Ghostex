//! The wheel over a box that scrolls inside something that scrolls itself: the chat's nested boxes
//! (native_chat/nested_scroll.rs) and the dialogs' Markdown box (`markdown_box.rs`).
use gpui::{
    DispatchPhase, HitboxBehavior, IntoElement, ScrollEvent, Styled as _, canvas, point, px,
};
use gpui_component::scroll::ScrollbarHandle;

/// An invisible sibling laid over the box `handle` tracks, inside a `relative()` parent: the wheel
/// over it moves the box and stops there, and reaches the area around it once the box is at its
/// edge in that direction (or does not overflow).
///
/// It listens on the capture pass because GPUI's own scroll listeners never stop the event: on the
/// bubble pass the page around the box would take the same delta and slide it from under the
/// pointer.
pub(crate) fn nested_wheel<H: ScrollbarHandle>(handle: H) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                    return;
                }
                let delta = event.delta.pixel_delta(window.line_height()).y;
                let offset = handle.offset();
                let overflow = (handle.content_size().height
                    - handle.viewport_bounds().size.height)
                    .max(px(0.0));
                let next = (offset.y + delta).clamp(-overflow, px(0.0));
                if next == offset.y {
                    return;
                }
                handle.set_offset(point(offset.x, next));
                cx.stop_propagation();
                window.refresh();
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
