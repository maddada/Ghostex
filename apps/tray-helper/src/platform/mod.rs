//! Showing the tray: a StatusNotifierItem or Omarchy's bar widget on Linux, `tray-icon` on macOS
//! and Windows.

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod desktop;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod omarchy;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use desktop::run;
#[cfg(target_os = "linux")]
pub use linux::run;
