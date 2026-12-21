//! The Settings window's backdrop, for big panels in the work area.
use crate::app::helpers::*;
use crate::app::window::native_modal_kit::ModalPalette;
use crate::app::window::settings_modal::palette::SettingsPalette;
use gpui::{Hsla, prelude::*, px};

/// The colours of the Settings window: its surface (clear over an art theme, where the frosted
/// artwork shows instead), its cards and rail, and its hairline.
///
/// CDXC:DesignSystem 2026-12-14 DECISION:
/// User, of the Remote page's flat grey panels next to the Settings window: "i don't like the way the bg looks like here ... it looks much better here (behind the sidebar of settings and behind the main area cards in settings i mean) ... pls adjust this everywhere", confirmed on the backdrop page (W461). Big panels in the work area (the Agents Hub panes, the Changes commit bar) take the Settings window's frosted glass and hairline, and pages whose cards took the chat's card and input tones with window glass off (Automate, the Board, Beads) take Settings' surface and panel colours. Supersedes the chat box fill for the Agents Hub panes (CDXC:AgentLauncher 2026-12-10).
#[derive(Clone, Copy)]
pub(crate) struct SettingsBackdrop {
    pub(crate) surface: Hsla,
    pub(crate) card: Hsla,
    pub(crate) line: Hsla,
    pub(crate) light: bool,
}

impl SettingsBackdrop {
    /// Resolved the way the Settings window resolves its own palette.
    pub(crate) fn current() -> Self {
        let p = SettingsPalette::resolve(&settings_panel_palette());
        Self {
            surface: p.surface.into(),
            card: p.raised.into(),
            line: p.hairline.into(),
            light: p.light,
        }
    }

    /// A square-cornered band drawn like the Settings window (a toolbar strip such as the
    /// Changes commit bar): the frosted artwork on an art theme, otherwise the Settings surface.
    pub(crate) fn strip(&self) -> gpui::Div {
        gpui::div()
            .relative()
            .overflow_hidden()
            .bg(self.surface)
            .children(art_window_glass_backdrop(
                gpui::Corners::default(),
                self.light,
            ))
    }

    /// A rounded panel drawn like the Settings window: the frosted artwork on an art theme,
    /// otherwise the Settings surface, edged with its hairline. Children paint over the frost.
    pub(crate) fn panel(&self, radius: f32) -> gpui::Div {
        gpui::div()
            .relative()
            .overflow_hidden()
            .rounded(px(radius))
            .border_1()
            .border_color(self.line)
            .bg(self.surface)
            .children(art_window_glass_backdrop(
                gpui::Corners::all(px(radius)),
                self.light,
            ))
    }
}

/// The modal palette the Settings window is built from (`gpui_native_panel_palette`).
fn settings_panel_palette() -> ModalPalette {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let palette = ModalPalette::resolve(
        crate::CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed),
        settings
            .object()
            .get("sidebarTheme")
            .and_then(serde_json::Value::as_str),
    )
    .tinted(modal_surface_background().into())
    .with_theme_roles();
    if !window_glass_active() {
        return palette;
    }
    palette.frosted_dialog(frosted_panel_fill(palette.surface.into()).into())
}
