//! Settings > Appearance > Interface scale: one Scale for the sidebar, the chat, Files and the
//! terminal font, unless Scale areas separately gives each its own value.
//!
//! CDXC:Settings 2026-11-05 DECISION:
//! User (issue #425, option B): Settings > Appearance gets an Interface scale section with one Scale slider and a Scale areas separately switch, off by default, that reveals Sidebar, Chat, Files and Terminal (font size) sliders. Only those four areas scale; the header, tabs, menus and dialogs keep their size (no window-wide zoom). Off, Scale sets all four together; on, each area uses only its own slider. Off, Cmd/Ctrl + = / - / 0 step Scale everywhere; on, they keep each area's own zoom.
//! CDXC:Settings 2026-12-28 DECISION:
//! User, asked whether Cmd + = should also grow menus, dialogs and Classic's header: "Everything grows too". This replaces what the 2026-11-05 decision above says about them keeping their size: while the areas scale together, Scale is the zoom of the whole app (`app_zoom_percent`, gpui's `App::set_zoom`), so every window and everything in it grows at once and no part reads it by itself. Web pages keep their own zoom, and the window keeps its place and size.
//! With Scale areas separately on, the app stays at 100% and each area uses its own slider. Then Flow's bars and the notifications list go by the chat's (`chat_scale`), from the user's "flow title and buttons on the top right of flow pane and notifications dropdown aren't affected in the main window of ghostex by me doing cmd + = and cmd + - please fix".
//! The per-area values stay in their old keys (`agentManagerZoomPercent`, `sessionChatZoomPercent`, `filesZoomPercent`, `terminalFontSize`), so a settings file that never saved the switch reads it as on when any of them differs from its default: nobody's sizes change on update.
//! CDXC:PlatformSupport 2026-11-08 DECISION:
//! User (issue #503, option B): on Linux, Interface scale sits on top of a Display scale the app takes from the desktop (COSMIC included, which announces it only through XSETTINGS). Settings shows a Linux-only Display scale row with what Ghostex detected, and Automatic or a fixed scale; a fixed one wins after a restart. Interface scale keeps its 70% to 200% range.
//! SEE-ALSO: packages/gx-core/src/hud/settings.rs (sidebar), apps/desktop/src/app/native_chat/zoom.rs (chat, Flow's bars, the notifications dropdown), apps/desktop/src/ui_fonts.rs (Files), apps/desktop/src/shared_settings/ghostty_config_values.rs and snapshot.rs (terminal), apps/desktop/src/app/interface_scale_zoom.rs (the zoom keys), apps/desktop/src/app/window/settings_modal/tabs/theme/interface_scale.rs (the section).

use serde_json::{Map, Value};

/// Settings > Appearance > Interface scale > Scale (%).
pub const INTERFACE_SCALE_SETTING: &str = "interfaceScalePercent";
/// Settings > Appearance > Interface scale > Scale areas separately.
pub const SCALE_AREAS_SEPARATELY_SETTING: &str = "interfaceScaleAreasSeparately";
/// Settings > Appearance > Interface scale > Display scale (Linux only): `auto`, or a percentage
/// such as `"150"` that replaces the scale Ghostex takes from the desktop after a restart
/// (apps/desktop/src/linux_x11_scale.rs reads it before the window opens).
pub const LINUX_DISPLAY_SCALE_SETTING: &str = "linuxDisplayScale";
/// Display scale's choices: Automatic, then the fixed scales.
pub const LINUX_DISPLAY_SCALE_OPTIONS: &[crate::json::Opt] = &[
    crate::json::opt("Automatic", "auto"),
    crate::json::opt("100%", "100"),
    crate::json::opt("125%", "125"),
    crate::json::opt("150%", "150"),
    crate::json::opt("175%", "175"),
    crate::json::opt("200%", "200"),
    crate::json::opt("250%", "250"),
    crate::json::opt("300%", "300"),
];
/// The terminal's area value: a font size in points, not a percentage.
pub const TERMINAL_FONT_SIZE_SETTING: &str = "terminalFontSize";
/// The areas Scale drives, each by its own key: three percentages and the terminal font size.
pub const SCALED_AREA_SETTINGS: [&str; 4] = [
    "agentManagerZoomPercent",
    "sessionChatZoomPercent",
    "filesZoomPercent",
    TERMINAL_FONT_SIZE_SETTING,
];

/// Scale's range, the chat zoom's.
pub const MIN_INTERFACE_SCALE_PERCENT: f64 = 70.0;
pub const MAX_INTERFACE_SCALE_PERCENT: f64 = 200.0;
/// The terminal font size range, in points; the desktop clamps the same way
/// (`MIN_TERMINAL_FONT_SIZE`/`MAX_TERMINAL_FONT_SIZE` in apps/desktop/src/shared_settings/defaults.rs).
pub const TERMINAL_FONT_SIZE_RANGE: (f64, f64) = (8.0, 32.0);
/// The sidebar's own range, wider than Scale's.
pub const SIDEBAR_ZOOM_RANGE: (f64, f64) = (
    crate::data::MIN_AGENT_MANAGER_ZOOM_PERCENT,
    crate::data::MAX_AGENT_MANAGER_ZOOM_PERCENT,
);

fn default_number(key: &str) -> f64 {
    match crate::default_value(key) {
        Some(crate::json::J::Num(value)) => *value,
        _ => 100.0,
    }
}

/// Whether each area uses its own value. A saved switch wins; otherwise it reads as on exactly
/// when an area was already set away from its default.
pub fn scale_areas_separately(settings: &Map<String, Value>) -> bool {
    if let Some(saved) = settings
        .get(SCALE_AREAS_SEPARATELY_SETTING)
        .and_then(Value::as_bool)
    {
        return saved;
    }
    SCALED_AREA_SETTINGS.iter().any(|key| {
        settings
            .get(*key)
            .and_then(Value::as_f64)
            .is_some_and(|value| (value - default_number(key)).abs() > 0.001)
    })
}

/// Scale as a percentage, clamped to its range.
pub fn interface_scale_percent(settings: &Map<String, Value>) -> f64 {
    settings
        .get(INTERFACE_SCALE_SETTING)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(100.0)
        .clamp(MIN_INTERFACE_SCALE_PERCENT, MAX_INTERFACE_SCALE_PERCENT)
}

/// The fixed Display scale as a factor (1.5 for 150%), or `None` for Automatic. A saved number is
/// read the same as its text; anything outside 50% to 400% counts as Automatic.
pub fn linux_display_scale_override(settings: &Map<String, Value>) -> Option<f64> {
    let percent = match settings.get(LINUX_DISPLAY_SCALE_SETTING)? {
        Value::String(text) => text.trim().parse::<f64>().ok()?,
        Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    (percent.is_finite() && (50.0..=400.0).contains(&percent)).then(|| percent / 100.0)
}

/// Whether Interface scale makes the sidebar, chat, Files or terminal text bigger than their
/// defaults: Scale above 100%, or with Scale areas separately on, any area above its own default.
pub fn interface_scale_raised(settings: &Map<String, Value>) -> bool {
    if scale_areas_separately(settings) {
        SCALED_AREA_SETTINGS.iter().any(|key| {
            settings
                .get(*key)
                .and_then(Value::as_f64)
                .is_some_and(|value| value > default_number(key) + 0.001)
        })
    } else {
        interface_scale_percent(settings) > 100.0 + 0.001
    }
}

/// The value an area at `percent` Scale has: the percentage itself, or for the terminal the
/// default font size scaled by it.
pub fn area_value_at_scale(key: &str, percent: f64) -> f64 {
    if key == TERMINAL_FONT_SIZE_SETTING {
        // Tenths of a point, so the Settings slider and the terminal config show a clean size.
        (default_number(key) * percent / 100.0 * 10.0).round() / 10.0
    } else {
        percent
    }
}

/// The patch that turns Scale areas separately on: each area starts at the size it has now.
pub fn separate_areas_patch(settings: &Map<String, Value>) -> Map<String, Value> {
    let mut patch = Map::new();
    if !scale_areas_separately(settings) {
        let scale = interface_scale_percent(settings);
        for key in SCALED_AREA_SETTINGS {
            patch.insert(key.into(), Value::from(area_value_at_scale(key, scale)));
        }
    }
    patch.insert(SCALE_AREAS_SEPARATELY_SETTING.into(), Value::Bool(true));
    patch
}

/// The patch that sets only the terminal's font size, from the Terminal page.
///
/// CDXC:Settings 2026-12-27 DECISION:
/// The terminal's size is always usable on Settings > Terminal (the font, its size and the cursor are the rows in front there). While one Scale drives every area, changing it turns Scale areas separately on and gives the sidebar, chat and Files the size they have, so nothing else changes.
pub fn terminal_font_size_patch(settings: &Map<String, Value>, size: f64) -> Map<String, Value> {
    let mut patch = separate_areas_patch(settings);
    let (min, max) = TERMINAL_FONT_SIZE_RANGE;
    patch.insert(
        TERMINAL_FONT_SIZE_SETTING.into(),
        Value::from(size.clamp(min, max)),
    );
    patch
}

/// How much bigger the whole app is drawn (gpui's `App::set_zoom`), as a percentage: Scale, or
/// 100% when areas scale separately, where each area has its own.
pub fn app_zoom_percent(settings: &Map<String, Value>) -> f64 {
    if scale_areas_separately(settings) {
        100.0
    } else {
        interface_scale_percent(settings)
    }
}

/// The value an area draws with inside the zoomed app: its own saved value when areas scale
/// separately (`None` when it is not saved, so the reader keeps its own default), else its
/// default, which `app_zoom_percent` makes bigger with everything else. Each reader still applies
/// its own range.
pub fn scaled_area_value(settings: &Map<String, Value>, key: &str) -> Option<f64> {
    if scale_areas_separately(settings) {
        settings.get(key).and_then(Value::as_f64)
    } else {
        Some(default_number(key))
    }
}

/// The size an area has on screen, to show in Settings: `scaled_area_value` with Scale in it.
pub fn area_value_on_screen(settings: &Map<String, Value>, key: &str) -> Option<f64> {
    if scale_areas_separately(settings) {
        scaled_area_value(settings, key)
    } else {
        Some(area_value_at_scale(key, interface_scale_percent(settings)))
    }
}
