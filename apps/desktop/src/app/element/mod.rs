// C1 wave-2: gpui Element implementations moved verbatim out of main.rs.
// Glob-re-exported here so existing unqualified call sites keep resolving.
pub(crate) mod cef_surface;
pub(crate) mod clip_above;
pub(crate) mod count_badge;
pub(crate) mod deferred_in_clip;
// A windowless web page drawn as a picture (chat extension slots); needs the CEF shell.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod offscreen_page;
pub(crate) mod on_screen;
// Draws a windowless page's frames and forwards input to it (offscreen_page.rs, cef_surface.rs).
pub(crate) mod page_cover;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod page_frame;
pub(crate) mod page_tooltip;
pub(crate) mod rows_on_screen;
pub(crate) mod sign_in_window;
// A focused windowless page gets its keys before Ghostex's shortcuts (page_frame.rs's pages).
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod page_keys;
pub(crate) mod window_corner_pane;
pub(crate) mod work_area_frame;

pub(crate) use cef_surface::*;
pub(crate) use clip_above::*;
pub(crate) use count_badge::*;
pub(crate) use deferred_in_clip::*;
pub(crate) use on_screen::{FollowsFocus, on_screen};
pub(crate) use page_cover::page_cover;
pub(crate) use rows_on_screen::{RowHeights, RowKind, RowKinds, rows_on_screen};
pub(crate) use window_corner_pane::*;
pub(crate) use work_area_frame::*;
