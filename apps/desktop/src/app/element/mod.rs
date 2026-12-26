// C1 wave-2: gpui Element implementations moved verbatim out of main.rs.
// Glob-re-exported here so existing unqualified call sites keep resolving.
pub(crate) mod cef_surface;
pub(crate) use ghostex_desktop_base::app::element::clip_above;
pub(crate) mod count_badge;
// A windowless web page drawn as a picture (chat extension slots); needs the CEF shell.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod offscreen_page;
// Draws a windowless page's frames and forwards input to it (offscreen_page.rs, cef_surface.rs).
pub(crate) use ghostex_desktop_base::app::element::page_cover;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod page_frame;
pub(crate) mod page_tooltip;
pub(crate) mod sign_in_window;
// A focused windowless page gets its keys before Ghostex's shortcuts (page_frame.rs's pages).
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod page_keys;
pub(crate) mod window_corner_pane;
pub(crate) mod work_area_frame;

pub(crate) use cef_surface::*;
pub(crate) use clip_above::*;
pub(crate) use count_badge::*;
pub(crate) use window_corner_pane::*;
pub(crate) use work_area_frame::*;
