mod caption;
#[cfg(target_os = "linux")]
mod decoder;
mod files_panel;
#[cfg(target_os = "linux")]
mod native_sound;
#[cfg(target_os = "linux")]
pub(crate) mod native_viewer;
#[cfg(target_os = "linux")]
mod picture;
mod screen_keys;
mod screen_link;
mod scroll_direction;
pub(crate) mod shared_bar;
mod sound_control;
mod top_bar;
#[cfg(not(target_os = "linux"))]
pub(crate) mod web_view;
pub(crate) mod window;
