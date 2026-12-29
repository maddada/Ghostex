//! The window's sizes and icons.

/// Width and height of the Themes pop-up. A screen with less room gets a shorter one, which
/// scrolls. Wide enough for two theme cards beside each other.
/// SEE-ALSO: `GpuiAppModalKind::ThemeEditor` in app/model/app_modal_kind.rs has the same size.
pub(crate) const THEME_EDITOR_WIDTH: f32 = 420.0;
pub(crate) const THEME_EDITOR_HEIGHT: f32 = 760.0;

pub(super) const HEADER_HEIGHT: f32 = 40.0;
pub(super) const FOOTER_HEIGHT: f32 = 38.0;
pub(super) const DRAG_THRESHOLD: f32 = 3.0;

pub(super) const ICON_GRIP: &str = "modals/settings/grip-vertical.svg";
pub(super) const ICON_UNDO: &str = "modals/settings/arrow-back-up.svg";
pub(super) const ICON_CLOSE: &str = "modals/settings/x.svg";
pub(super) const ICON_SETTINGS: &str = "modals/settings/settings.svg";
pub(super) const ICON_RESET: &str = "modals/settings/refresh.svg";
