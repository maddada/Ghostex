mod caption;
#[cfg(target_os = "linux")]
use ghostex_desktop_base::app::window::remote_screen::decoder;
mod files_panel;
#[cfg(target_os = "linux")]
mod native_sound;
#[cfg(target_os = "linux")]
pub(crate) mod native_viewer;
#[cfg(target_os = "linux")]
use ghostex_desktop_base::app::window::remote_screen::picture;
use ghostex_desktop_base::app::window::remote_screen::screen_keys;
use ghostex_desktop_base::app::window::remote_screen::screen_link;
mod scroll_direction;
pub(crate) mod shared_bar;
mod sound_control;
mod top_bar;
#[cfg(not(target_os = "linux"))]
pub(crate) use ghostex_desktop_base::app::window::remote_screen::web_view;
pub(crate) mod window;
