//! The system's text replacements for every text field: macOS reads them from
//! `native/macos/GpuiTextReplacements.m` and hands them to the text input
//! (`gpui_component::input::TextReplacements`), which applies them as the user types. Read at
//! start and whenever a window comes forward, so a replacement added in System Settings works
//! after switching back. Other platforms have no system list, so nothing is set there.

use gpui::App;

#[cfg(target_os = "macos")]
pub(crate) fn refresh_text_replacements(cx: &mut App) {
    use gpui_component::input::TextReplacements;
    unsafe extern "C" {
        fn GhostexTextReplacementsJson() -> *mut std::ffi::c_char;
        fn GhostexTextReplacementsFree(buffer: *mut std::ffi::c_char);
    }
    let buffer = unsafe { GhostexTextReplacementsJson() };
    let pairs: Vec<(String, String)> = if buffer.is_null() {
        Vec::new()
    } else {
        let json = unsafe { std::ffi::CStr::from_ptr(buffer) }
            .to_string_lossy()
            .into_owned();
        unsafe { GhostexTextReplacementsFree(buffer) };
        serde_json::from_str(&json).unwrap_or_default()
    };
    cx.set_global(TextReplacements::new(pairs));
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn refresh_text_replacements(_cx: &mut App) {}
