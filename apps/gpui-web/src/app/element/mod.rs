//! Shared GPUI elements from the desktop's `element/`; the native-only ones wrap CEF surfaces and window corners.
pub(crate) mod clip_above;
pub(crate) mod count_badge;
pub(crate) mod deferred_in_clip;
pub(crate) mod on_screen;
pub(crate) mod rows_on_screen;
/// The work area card and its glass gutter (the desktop's file); the page draws the same frame.
#[allow(dead_code)]
pub(crate) mod work_area_frame;
#[allow(unused_imports)]
pub(crate) use clip_above::*;
#[allow(unused_imports)]
pub(crate) use count_badge::*;
pub(crate) use deferred_in_clip::*;
pub(crate) use on_screen::{FollowsFocus, on_screen};
pub(crate) use rows_on_screen::{RowHeights, RowKind, RowKinds, rows_on_screen};
#[allow(unused_imports)]
pub(crate) use work_area_frame::*;

/// The desktop's page cover marker (element/page_cover.rs). The browser's one page over the canvas is
/// Catch up's frame, which opens a hole for every mark it overlaps (native_chat/catch_up_page.rs).
pub(crate) fn page_cover() -> impl gpui::IntoElement {
    use gpui::Styled as _;
    gpui::canvas(
        |bounds, window, _| {
            let bounds = bounds.intersect(&window.content_mask().bounds);
            window.cover_native_views(bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    // Without a corner it would be laid out below the parent's other children.
    .top_0()
    .left_0()
    .size_full()
}
