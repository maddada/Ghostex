//! Live glass: an animated style the window's glass draws in place of a picture or video, painted
//! in the current theme's colours (Metal on macOS, WGPU on Linux).

use std::sync::atomic::Ordering;

use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::chrome_tints::*;

/// The Live slot value that plays the user's own video (`windowGlassVideoDark` /
/// `windowGlassVideoLight`) instead of one of the animations.
pub(crate) const LIVE_STYLE_VIDEO: &str = "video";

/// CDXC:Theming 2026-09-26 DECISION:
/// User: "let's hide videos and merge videos with live / make videos just take from custom video user picks or the animations we did / also remove the ability to read from macos flyovers, they don't look good blurred". Live holds both: each mode's slot is one of the animations or `video`, the user's own file, which plays in the same backdrop and cross-fades with the animations (`retire_backdrop_view` in the GPUI macOS window). Speed and Brightness apply to the animations only; a video plays as the user made it. Supersedes the separate Video choice and its aerial wallpapers; a saved Video choice is carried into Live (`live_slot_style`).
///
/// CDXC:Theming 2026-09-26 DECISION:
/// User, after rendering the glass videos live was proposed instead of downloading mp4 files ("how about if we just render them in the bg behind the app? not as mp4 vids?"): "pls implement the shaders thing"; then "the animations can't jump at all they need to loop and never break", "can just be 2 mins only as long as it loops", and "the brightness of those animations is too high btw we need a way to control dim them and they need to be dimmer by default not so bright by default". Glass shows has a Live choice: one of the app's animated styles (`windowGlassLiveStyleDark` / `windowGlassLiveStyleLight`, "Dark only" shows only the dark one) drawn behind the glass at `windowGlassLiveSpeed` and `windowGlassLiveBrightness` (60% by default since 2026-09-27, when 45% proved invisible behind the default tints; every style evened out to the same brightness), in the current theme's colours and Colourfulness, so switching themes recolours it. It loops every two minutes without a seam and never jumps: speed changes the rate, pauses hold it, and a new style, colours or brightness cross-fade (`window_live.rs` in the GPUI macOS crate). It pauses under the same rules as a video (`windowGlassVideoOnlyOnPower` covers both) and shows a still frame under Reduce Motion.
static WINDOW_GLASS_LIVE: std::sync::Mutex<WindowGlassLive> =
    std::sync::Mutex::new(WindowGlassLive {
        live: false,
        style_dark: String::new(),
        style_light: String::new(),
        speed: 1.0,
        brightness: 0.80,
        only_on_power: true,
        colors_dark: [[0.0; 3]; 3],
        colors_light: [[0.0; 3]; 3],
    });

struct WindowGlassLive {
    live: bool,
    style_dark: String,
    style_light: String,
    speed: f32,
    brightness: f32,
    only_on_power: bool,
    colors_dark: [[f32; 3]; 3],
    colors_light: [[f32; 3]; 3],
}

/// Reads the live glass settings and the theme colours it paints with. Called from
/// `refresh_window_glass`, which every settings change and appearance switch goes through.
pub(crate) fn refresh_window_glass_live(object: &serde_json::Map<String, serde_json::Value>) {
    let Ok(mut live) = WINDOW_GLASS_LIVE.lock() else {
        return;
    };
    let text = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    // A style never saved is the catalog's default (Aurora in dark mode, Drift in light), the one
    // Settings shows as chosen; read as empty, Live showed nothing until a style was picked.
    let style = |key: &str| {
        let saved = text(key);
        if !saved.is_empty() {
            return saved;
        }
        ghostex_settings_catalog::availability::default_value_on(
            ghostex_settings_catalog::Platform::current(),
            key,
        )
        .and_then(ghostex_settings_catalog::J::as_str)
        .unwrap_or_default()
        .to_string()
    };
    // A key the file does not hold reads as the catalog's default (Animated, 1.0 and 80 since
    // 2026-11-22), not a copy of an older one.
    let catalog_default = |key: &str| {
        ghostex_settings_catalog::availability::default_value_on(
            ghostex_settings_catalog::Platform::current(),
            key,
        )
    };
    let number = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .or_else(|| catalog_default(key).and_then(ghostex_settings_catalog::J::as_f64))
            .filter(|value| value.is_finite())
    };
    let source = object
        .get("windowGlassSource")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            catalog_default("windowGlassSource").and_then(ghostex_settings_catalog::J::as_str)
        });
    live.live = matches!(source, Some("live" | "video"));
    let legacy_video = source == Some("video");
    live.style_dark = live_slot_style(
        style("windowGlassLiveStyleDark"),
        &text("windowGlassVideoDark"),
        legacy_video,
    );
    live.style_light = live_slot_style(
        style(crate::shared_settings::window_glass_light_key(
            object,
            "windowGlassLiveStyleLight",
        )),
        &text(crate::shared_settings::window_glass_light_key(
            object,
            "windowGlassVideoLight",
        )),
        legacy_video,
    );
    // Speed and brightness are the shown setup's own (CDXC:Theming 2026-12-03 in the settings
    // catalog's setups.rs).
    let shown_light = CHROME_LIGHT_APPEARANCE.load(Ordering::Relaxed);
    let setup = |key: &'static str| ghostex_settings_catalog::setups::setup_key(key, shown_light);
    live.speed =
        number(setup("windowGlassLiveSpeed")).map_or(1.0, |speed| speed.clamp(0.25, 2.0) as f32);
    live.brightness = number(setup("windowGlassLiveBrightness")).map_or(0.50, |brightness| {
        (brightness.clamp(10.0, 100.0) / 100.0) as f32
    });
    live.only_on_power = object
        .get("windowGlassVideoOnlyOnPower")
        .and_then(serde_json::Value::as_bool)
        != Some(false);
    let (_, dark_tint) = dark_chrome_controls(object);
    let (_, light_tint) = light_chrome_controls(object);
    live.colors_dark = live_background_colors(
        dark_tint,
        accent_color_for_tint(dark_tint, false),
        false,
        theme_contrast_offset(object, false),
    );
    live.colors_light = live_background_colors(
        light_tint,
        accent_color_for_tint(light_tint, true),
        true,
        theme_contrast_offset(object, true),
    );
}

/// What a mode's Live slot shows. A settings file saved before Live took over the videos may still
/// say Video: there each mode keeps its chosen file as its own video, and a mode without a playable
/// file (an aerial or library video, now gone) shows its saved animation.
fn live_slot_style(style: String, video: &str, legacy_video: bool) -> String {
    if legacy_video {
        return if super::window_glass_video::resolve_glass_video(video).is_some() {
            LIVE_STYLE_VIDEO.to_string()
        } else {
            style
        };
    }
    style
}

/// Whether the current appearance's Live slot plays the user's own video.
pub(crate) fn window_glass_live_plays_video(light: bool) -> bool {
    WINDOW_GLASS_LIVE.lock().is_ok_and(|live| {
        live.live
            && if light {
                live.style_light == LIVE_STYLE_VIDEO
            } else {
                live.style_dark == LIVE_STYLE_VIDEO
            }
    })
}

/// The animation the main window's glass draws in the current appearance, when Glass shows is
/// Live and that mode's slot holds an animation.
pub(crate) fn window_glass_live() -> Option<gpui::LiveBackground> {
    let live = WINDOW_GLASS_LIVE.lock().ok()?;
    if !live.live {
        return None;
    }
    let light = CHROME_LIGHT_APPEARANCE.load(Ordering::Relaxed);
    let style = if light {
        &live.style_light
    } else {
        &live.style_dark
    };
    if style.is_empty() || style == LIVE_STYLE_VIDEO {
        return None;
    }
    Some(gpui::LiveBackground {
        style: style.clone().into(),
        colors: if light {
            live.colors_light
        } else {
            live.colors_dark
        },
        speed: live.speed,
        brightness: live.brightness,
        only_on_power: live.only_on_power,
    })
}

/// Whether Glass shows is Live (with or without a style for the current appearance).
pub(crate) fn window_glass_live_mode() -> bool {
    WINDOW_GLASS_LIVE.lock().is_ok_and(|live| live.live)
}

/// CDXC:Theming 2026-09-26 WHY:
/// The style is seen through the sidebar and work area tints, so its colours are the theme's own hue at a brightness that still reads through them: a deep base, the theme's hue, and a lighter second hue (the theme's accent, or the hue turned a little further when the accent matches it). Colourfulness (the sidebar contrast points, -12 vivid to 4 subtle) sets how saturated they are. A neutral theme (Graphite, Black, White) takes its hue from its accent, and a neutral accent too falls back to a quiet blue.
fn live_background_colors(
    tint: u32,
    accent: u32,
    light: bool,
    contrast_points: f64,
) -> [[f32; 3]; 3] {
    let vivid = ((4.0 - contrast_points) / 16.0).clamp(0.0, 1.0) as f32;
    // CDXC:Theming 2026-11-22 DECISION: User: "Make the effect for Animated more noticeable by
    // default: it's super not apparent now by default." Supersedes the 2026-11-21 70% saturation
    // cap; keeps the theme's own hues vivid enough to read clearly through the default glass tints
    // in both dark and light mode while keeping text readable.
    let saturation = 0.50 + 0.45 * vivid;
    let (tint_hue, tint_saturation, _) = hsl_of(tint);
    let (accent_hue, accent_saturation, _) = hsl_of(accent);
    let (hue, second_hue, saturation) = if tint_saturation >= 0.08 {
        let second = if accent_saturation >= 0.1 && hue_distance(accent_hue, tint_hue) > 0.02 {
            accent_hue
        } else {
            tint_hue + 0.1
        };
        (tint_hue, second, saturation)
    } else if accent_saturation >= 0.08 {
        (accent_hue, accent_hue + 0.08, saturation * 0.65)
    } else {
        (0.6, 0.66, saturation * 0.5)
    };
    if light {
        [
            rgb_of_hsl(hue, saturation * 0.35, 0.94),
            rgb_of_hsl(hue, saturation * 0.85, 0.72),
            rgb_of_hsl(second_hue, saturation * 0.95, 0.55),
        ]
    } else {
        [
            rgb_of_hsl(hue, saturation * 0.5, 0.09),
            rgb_of_hsl(hue, saturation, 0.52),
            rgb_of_hsl(second_hue, saturation, 0.72),
        ]
    }
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let distance = (a - b).rem_euclid(1.0);
    distance.min(1.0 - distance)
}

fn hsl_of(rgb: u32) -> (f32, f32, f32) {
    let red = ((rgb >> 16) & 0xff) as f32 / 255.0;
    let green = ((rgb >> 8) & 0xff) as f32 / 255.0;
    let blue = (rgb & 0xff) as f32 / 255.0;
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let lightness = (max + min) / 2.0;
    let chroma = max - min;
    if chroma <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }
    let saturation = chroma / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if max == red {
        ((green - blue) / chroma).rem_euclid(6.0)
    } else if max == green {
        (blue - red) / chroma + 2.0
    } else {
        (red - green) / chroma + 4.0
    } / 6.0;
    (hue, saturation, lightness)
}

fn rgb_of_hsl(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let hue = hue.rem_euclid(1.0);
    let saturation = saturation.clamp(0.0, 1.0);
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue * 6.0;
    let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (red, green, blue) = match sector as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let offset = lightness - chroma / 2.0;
    [red + offset, green + offset, blue + offset]
}
