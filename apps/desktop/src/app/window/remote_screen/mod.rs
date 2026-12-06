#[cfg(target_os = "linux")]
pub(crate) mod native_viewer;
pub(crate) mod shared_bar;
#[cfg(not(target_os = "linux"))]
pub(crate) mod web_view;
pub(crate) mod window;
