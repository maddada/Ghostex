//! Ghostex Capture: a floating Ghostex button over every app that shows how many sessions are
//! working, waiting for the user, or asking a question, and lets the user screenshot an area, the
//! current app or the full screen, mark it up, and send a prompt to any project or session without
//! switching to Ghostex.
//!
//! SEE-ALSO: apps/desktop/native/macos/GpuiGhostexCapture.m, packages/gx-core/src/indicators.rs
//! (the counts), docs/2026-09-30/ghostex-capture/ (the mockups the user approved).

mod capture;
mod drafts;
pub(crate) mod editor;
pub(crate) mod glass;
pub(crate) mod grab;
#[cfg(target_os = "linux")]
pub(crate) mod grab_wayland;
mod hotkeys;
mod icon_window;
mod lifecycle;
mod machine_sections;
mod model;
mod note;
mod overlay;
pub(crate) mod own_window;
mod panel_window;
mod persistence;
pub(crate) mod placement;
pub(crate) use ghostex_desktop_base::app::ghostex_capture::platform;
use ghostex_desktop_base::app::ghostex_capture::project_list;
mod prompt;
pub(crate) use ghostex_desktop_base::app::ghostex_capture::save;
mod screen_access;
pub(crate) mod send;
mod targets;
mod tooltip;
pub(crate) mod window_picture;

pub(crate) use editor::ChatMarkup;
pub(crate) use icon_window::app_icon_image;
pub(crate) use model::GhostexCaptureState;
