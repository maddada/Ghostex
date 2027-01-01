mod caption;
mod clipboard_sync;
#[cfg(target_os = "linux")]
mod decoder;
mod files_panel;
pub(crate) mod key_map;
pub(crate) mod keys_dialog;
mod local_clipboard;
#[cfg(target_os = "macos")]
pub(crate) use local_clipboard::run_mac_helper_instead_of_app;
#[cfg(target_os = "linux")]
mod native_keys;
#[cfg(target_os = "linux")]
mod native_sound;
#[cfg(target_os = "linux")]
pub(crate) mod native_viewer;
#[cfg(not(target_os = "linux"))]
mod page_clipboard;
#[cfg(target_os = "linux")]
mod picture;
mod screen_keys;
mod screen_link;
mod scroll_direction;
pub(crate) mod shared_bar;
mod sound_control;
#[cfg(target_os = "windows")]
mod system_keys;
mod top_bar;
#[cfg(not(target_os = "linux"))]
pub(crate) mod web_view;
pub(crate) mod window;
