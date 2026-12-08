//! Shared GPUI elements from the desktop's `element/`; the native-only ones wrap CEF surfaces and window corners.
pub(crate) mod clip_above;
pub(crate) mod count_badge;
/// The work area card and its glass gutter (the desktop's file); the page draws the same frame.
#[allow(dead_code)]
pub(crate) mod work_area_frame;
#[allow(unused_imports)]
pub(crate) use clip_above::*;
#[allow(unused_imports)]
pub(crate) use count_badge::*;
#[allow(unused_imports)]
pub(crate) use work_area_frame::*;

/// The desktop's page cover marker (element/page_cover.rs); the browser has no native pages to step
/// aside, so it marks nothing.
pub(crate) fn page_cover() -> impl gpui::IntoElement {
    gpui::Empty
}
