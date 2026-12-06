#[cfg(target_os = "linux")]
pub(crate) mod native_viewer;
#[cfg(not(target_os = "linux"))]
pub(crate) mod web_view;
pub(crate) mod window;
