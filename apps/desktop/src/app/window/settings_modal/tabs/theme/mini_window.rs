//! A theme's preview, drawn from its own settings: a little Ghostex window (sidebar with session
//! rows, a reply, your message in the accent and the chat box) in the theme's colours, over its
//! artwork when it has one and over nothing when it doesn't. Every card of the themes library
//! (library.rs: built-in, community and saved themes) and the setup window's theme tiles draw it,
//! so every theme is shown in the same layout.
//!
//! CDXC:Theming 2026-12-10 DECISION:
//! User: "I hate how our themes have different images they are not the same consistent image please instead of showing a preview I think for the theme previews let's just do a simple sidebar/rail/chatbox/ etc that shows how the theme looks programatically with the art behind or not behind so we don't need to take and update screenshots like we do now". Every built-in theme's tile is drawn in code from the theme's settings over its artwork's bundled thumbnail; the per-theme screenshots (assets/modals/settings/theme-previews) are gone. Supersedes the 2026-11-21 decision that every tile shows a screenshot of the app in that theme.
//!
//! CDXC:Theming 2026-12-28 DECISION:
//! User: "for all community theme in settings make them look like the built in themes in the preview there". A community theme's card is this little window too, from the theme's own settings over a small copy of its artwork, instead of its author's screenshot. The artwork is drawn in the theme's own style (ASCII, Dither, Black and white), so a theme is recognised by it.
//! SEE-ALSO: apps/mobile/app/src/screens/settings/ThemeLibrary.tsx (the phone draws the same little window).
use super::super::super::super::native_modal_kit::*;
use super::super::super::super::window_art_style::{
    ArtStyle, ArtTone, art_dim, art_tone, styled_thumbnail,
};
use super::super::super::store::SettingsValues;
use super::artwork::{Backdrop, art_key, backdrop, file_preview, your_image_path};
use super::colours::{Rgb, accent_for_tint, preset_controls, preview_colours};
use super::gallery;
use super::prompt_gallery::{GalleryTheme, picture_preview};
use super::role_defaults::role_default;
use super::roles::{hex_of, saved_role};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Image, ImageSource, IntoElement, ObjectFit, ParentElement as _, RenderImage,
    Styled as _, StyledImage as _, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

/// `#rrggbb` (or `#rrggbbaa`) as a colour.
fn colour_of(hex: &str) -> gpui::Rgba {
    let digits = hex.trim().trim_start_matches('#');
    let channel = |start: usize| {
        digits
            .get(start..start + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .map_or(0.0, |value| f32::from(value) / 255.0)
    };
    gpui::Rgba {
        r: channel(0),
        g: channel(2),
        b: channel(4),
        a: 1.0,
    }
}

fn rgb_u32(colour: Rgb) -> u32 {
    let [r, g, b] = colour
        .0
        .map(|channel| channel.round().clamp(0.0, 255.0) as u32);
    (r << 16) | (g << 8) | b
}

/// What a theme's little window paints: its sidebar, work area, text and accent, and how much of
/// the backdrop each area hides (1 when the window is solid).
struct MiniColours {
    sidebar: gpui::Rgba,
    work: gpui::Rgba,
    ink: gpui::Rgba,
    accent: gpui::Rgba,
    sidebar_cover: f32,
    work_cover: f32,
}

fn mini_colours(values: &SettingsValues, dark: bool, backdrop_shows: bool) -> MiniColours {
    let (chrome, work, ink) = preview_colours(values, dark);
    let light = !dark;
    let roles = values.value(ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING);
    let accent = saved_role(&roles, light, "accent")
        .or_else(|| role_default(&roles, "accent", light))
        .map(|role| colour_of(&hex_of(role, light, rgb_u32(chrome))))
        .unwrap_or_else(|| {
            let preset_key = if dark {
                "darkThemePreset"
            } else {
                "lightThemePreset"
            };
            let preset = values.string(preset_key);
            let tint = if preset == "custom" {
                values.string(if dark {
                    "customSidebarTitlebarBackgroundTintColor"
                } else {
                    "customSidebarTitlebarLightBackgroundTintColor"
                })
            } else {
                preset_controls(dark, &preset)
                    .map(|(_, tint)| tint)
                    .unwrap_or_default()
            };
            accent_for_tint(&tint, light).gpui()
        });
    let cover = |key: &str| (values.f64(key) / 100.0).clamp(0.0, 1.0) as f32;
    // Over artwork the little window's panels are kept lighter than the window's own tints, so
    // the artwork reads at 80x48 and the tile is recognisable at a glance.
    let cover = |key: &str| cover(key) * 0.6;
    let (sidebar_cover, work_cover) = if backdrop_shows {
        if dark {
            (
                cover("windowGlassSidebarOpacityDark"),
                cover("windowGlassWorkAreaTintDark"),
            )
        } else {
            (
                cover("windowGlassSidebarOpacityLight"),
                cover("windowGlassWorkAreaTintLight"),
            )
        }
    } else {
        (1.0, 1.0)
    };
    MiniColours {
        sidebar: chrome.gpui(),
        work: work.gpui(),
        ink: ink.gpui(),
        accent,
        sidebar_cover,
        work_cover,
    }
}

/// The settings theme `theme` shows when applied with the background it starts with, over the
/// catalog's defaults (not the user's own settings), so its preview looks the same for everyone.
/// The gallery writes every value as text (`ghostex theme set`); each is read back as the type of
/// its catalog default, and `dark.<role>`/`light.<role>` go into `themeRoles`.
pub(crate) fn gallery_theme_values(theme: &GalleryTheme) -> SettingsValues {
    gallery_theme_values_with(theme, theme.default_background.as_deref(), &Map::new())
}

/// `gallery_theme_values` with `background` (one of the theme's `backgrounds`) instead of the one
/// it starts with, and `overrides` (setting keys) over what it changes.
pub(crate) fn gallery_theme_values_with(
    theme: &GalleryTheme,
    background: Option<&str>,
    overrides: &Map<String, Value>,
) -> SettingsValues {
    theme_values(&theme.apply_changes_with(background), theme.dark, overrides)
}

/// The settings community theme `changes` (gxserver's list) show when applied, `artwork` when it
/// comes with one: the dimming, style and tints the theme leaves out are the ones gxserver applies
/// it with.
pub(crate) fn community_theme_values(
    changes: &Map<String, Value>,
    dark: bool,
    artwork: bool,
) -> SettingsValues {
    let mut all = changes.clone();
    if artwork {
        for (key, value) in ghostex_settings_catalog::art_background_defaults(dark) {
            all.entry(key).or_insert_with(|| json!(value));
        }
        all.insert(
            art_key(dark).into(),
            json!(ghostex_settings_catalog::YOUR_IMAGE_ART_ID),
        );
    } else {
        all.insert(art_key(dark).into(), json!("none"));
        all.entry("windowGlassSource")
            .or_insert_with(|| json!("desktopAndWindows"));
    }
    theme_values(&all, dark, &Map::new())
}

/// A `dark` (or light) theme's `changes`, as `ghostex theme set` takes them, as settings.
fn theme_values(
    changes: &Map<String, Value>,
    dark: bool,
    overrides: &Map<String, Value>,
) -> SettingsValues {
    use super::super::super::catalog::settings_catalog;
    let mut changes = ghostex_settings_catalog::setups::setup_changes(changes, !dark, &Map::new());
    changes.extend(overrides.clone());
    let mut map = Map::new();
    let mut roles = Map::new();
    for (key, value) in changes {
        if let Some((appearance @ ("dark" | "light"), role)) = key.split_once('.') {
            if let Value::Object(entries) = roles
                .entry(appearance.to_string())
                .or_insert_with(|| Value::Object(Map::new()))
            {
                entries.insert(role.to_string(), value);
            }
            continue;
        }
        let typed = match (&value, settings_catalog().default_value(&key)) {
            (Value::String(text), Some(Value::Number(_))) => text
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map_or(value.clone(), Value::Number),
            (Value::String(text), Some(Value::Bool(_))) => Value::Bool(text.trim() == "true"),
            _ => value,
        };
        map.insert(key, typed);
    }
    if !roles.is_empty() {
        map.insert(
            ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING.to_string(),
            Value::Object(roles),
        );
    }
    SettingsValues::from_map(map)
}

/// A theme's preview in `dark` (or light) mode, `height` tall with `corner` rounding: the little
/// window in `values`' colours over its backdrop (its artwork's thumbnail from `artwork`, Your
/// image's picture or its Live poster), or over nothing when it paints a plain window.
pub(crate) fn theme_preview(
    values: &SettingsValues,
    dark: bool,
    artwork: &mut dyn FnMut(&str) -> Option<Arc<Image>>,
    height: f32,
    corner: f32,
) -> AnyElement {
    let backdrop_element = match backdrop(values, dark) {
        Backdrop::Artwork(id) => artwork(id).map(|picture| art_backdrop(picture, values, dark)),
        Backdrop::YourImage => your_image_path(values, dark).map(|path| file_preview(path, false)),
        Backdrop::Live => {
            let style = values.string(if dark {
                "windowGlassLiveStyleDark"
            } else {
                "windowGlassLiveStyleLight"
            });
            gallery::poster(if style == "video" { "ink" } else { &style }, !dark)
                .map(|poster| picture_preview(poster, false))
        }
        Backdrop::None => None,
    };
    preview_over(values, dark, backdrop_element, height, corner)
}

/// A community theme's preview: its little window over `artwork`, a small copy of its artwork
/// (`None` while that is on its way, and for a theme without one).
pub(crate) fn community_theme_preview(
    values: &SettingsValues,
    dark: bool,
    artwork: Option<Arc<Image>>,
    height: f32,
    corner: f32,
) -> AnyElement {
    match artwork {
        Some(picture) => {
            let backdrop = art_backdrop(picture, values, dark);
            preview_over(values, dark, Some(backdrop), height, corner)
        }
        // Your image without a picture paints nothing, so this is the theme's plain window.
        None => theme_preview(values, dark, &mut |_| None, height, corner),
    }
}

fn preview_over(
    values: &SettingsValues,
    dark: bool,
    backdrop: Option<AnyElement>,
    height: f32,
    corner: f32,
) -> AnyElement {
    let colours = mini_colours(values, dark, backdrop.is_some());
    mini_window_scaled(&colours, backdrop, height / 48.0, corner)
}

/// The dimming most themes show their artwork with. The little window shows artwork undimmed up to
/// here, so it reads at a card's size, and fades it by what a theme dims beyond it.
const USUAL_DIM: f32 = 45.0;

/// `picture` behind the little window as `values` draw it: in their style (ASCII, Dither, Black
/// and white), the plain picture for a coloured Picture.
fn art_backdrop(picture: Arc<Image>, values: &SettingsValues, dark: bool) -> AnyElement {
    let tone = art_tone(values.map(), !dark);
    let dim = f32::from(art_dim(values.map(), !dark));
    let styled = (tone.style != ArtStyle::Picture || tone.monochrome)
        .then(|| styled_picture(&picture, tone, !dark))
        .flatten();
    let source: ImageSource = match styled {
        Some(styled) => styled.into(),
        None => picture.into(),
    };
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .opacity(1.0 - (dim - USUAL_DIM).max(0.0) / 100.0)
        .child(
            img(source)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(ObjectFit::Cover),
        )
        .into_any_element()
}

/// How many styled thumbnails are kept: a few pages of cards.
const STYLED_KEEP: usize = 24;

type StyledKey = (u64, ArtTone, bool);

/// The thumbnails drawn in a style, oldest first, so each is drawn once and not on every frame.
static STYLED: Mutex<Vec<(StyledKey, Option<Arc<RenderImage>>)>> = Mutex::new(Vec::new());

fn styled_picture(picture: &Image, tone: ArtTone, light: bool) -> Option<Arc<RenderImage>> {
    let key = (picture.id(), tone, light);
    let mut kept = STYLED.lock().ok()?;
    if let Some((_, drawn)) = kept.iter().find(|(known, _)| *known == key) {
        return drawn.clone();
    }
    let drawn = styled_thumbnail(picture.bytes(), tone, light);
    if kept.len() >= STYLED_KEEP {
        kept.remove(0);
    }
    kept.push((key, drawn.clone()));
    drawn
}

/// A low-fidelity Ghostex window in a theme's colours, drawn `scale` times its 48-tall size with
/// `corner` rounding: the sidebar with the window's lights and three session rows (the first
/// selected), the work area with a reply, your message in the accent, a shorter reply and the chat
/// box with its send button, over the theme's backdrop.
fn mini_window_scaled(
    colours: &MiniColours,
    backdrop: Option<AnyElement>,
    scale: f32,
    corner: f32,
) -> AnyElement {
    let s = |value: f32| px(value * scale);
    let ink = hsla(colours.ink);
    let accent = hsla(colours.accent);
    let bar = |width: f32, alpha: f32| {
        div()
            .h(s(2.0))
            .w(gpui::relative(width))
            .rounded(s(1.0))
            .bg(ink.opacity(alpha))
    };
    let session_row = |selected: bool, width: f32, dot: gpui::Hsla| {
        h_flex()
            .w_full()
            .h(s(5.5))
            .px(s(1.5))
            .gap(s(1.5))
            .rounded(s(1.5))
            .when(selected, |row| row.bg(ink.opacity(0.12)))
            .child(div().flex_shrink_0().size(s(2.0)).rounded_full().bg(dot))
            .child(bar(width, if selected { 0.5 } else { 0.24 }))
    };
    let sidebar = v_flex()
        .w(s(26.0))
        .h_full()
        .flex_shrink_0()
        .px(s(2.5))
        .py(s(3.0))
        .gap(s(1.5))
        .bg(hsla(colours.sidebar).opacity(colours.sidebar_cover))
        .border_r_1()
        .border_color(ink.opacity(0.08))
        .child(
            h_flex()
                .gap(s(1.2))
                .mb(s(1.0))
                .children((0..3).map(|_| div().size(s(2.0)).rounded_full().bg(ink.opacity(0.3)))),
        )
        .child(bar(0.45, 0.16))
        .child(session_row(true, 0.75, accent))
        .child(session_row(false, 0.6, ink.opacity(0.3)))
        .child(session_row(false, 0.7, ink.opacity(0.3)));
    let work = v_flex()
        .flex_1()
        .h_full()
        .min_w_0()
        .p(s(4.0))
        .gap(s(2.5))
        .bg(hsla(colours.work).opacity(colours.work_cover))
        .child(bar(0.75, 0.34))
        .child(bar(0.55, 0.22))
        .child(
            h_flex().w_full().justify_end().child(
                div()
                    .w(gpui::relative(0.5))
                    .h(s(6.0))
                    .rounded(s(2.5))
                    .bg(accent.opacity(0.4))
                    .border_1()
                    .border_color(accent.opacity(0.8)),
            ),
        )
        .child(bar(0.45, 0.22))
        .child(
            h_flex()
                .mt_auto()
                .w_full()
                .h(s(8.0))
                .px(s(2.0))
                .justify_end()
                .rounded(s(3.0))
                .border_1()
                .border_color(ink.opacity(0.2))
                .bg(ink.opacity(0.05))
                .child(div().size(s(3.5)).rounded_full().bg(accent)),
        );
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(px(corner))
        .bg(hsla(colours.work))
        .children(backdrop)
        .child(
            h_flex()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(sidebar)
                .child(work),
        )
        .into_any_element()
}
