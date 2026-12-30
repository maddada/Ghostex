//! A panel's icons: a Tabler name from the app's own icon set (`titlebar/<name>.svg`), or a
//! one-colour SVG of the extension's (`/ext/<id>/<file>.svg` or a path in its folder), tinted like
//! the sidebar's own icons.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{AnyElement, Hsla, Image, IntoElement, Styled, px};

use crate::app::helpers::gpui_sidebar_command_icon_asset_path;

/// A panel icon at `size` points, or `None` for a block that names none.
pub(super) fn panel_icon(
    icon: Option<&str>,
    extension_id: &str,
    size: f32,
    color: Hsla,
) -> Option<AnyElement> {
    let icon = icon?.trim();
    if icon.is_empty() {
        return None;
    }
    if !icon.to_ascii_lowercase().ends_with(".svg") {
        return Some(
            gpui::svg()
                .size(px(size))
                .flex_shrink_0()
                .path(gpui_sidebar_command_icon_asset_path(Some(icon)))
                .text_color(color)
                .into_any_element(),
        );
    }
    Some(match panel_svg(extension_id, icon, color) {
        Some(image) => gpui::img(gpui::ImageSource::Image(image))
            .size(px(size))
            .flex_shrink_0()
            .into_any_element(),
        // The page has no access to the extension's folder (the web build draws no panels yet,
        // Q27), and a file that won't load or draw keeps the row's place.
        None => gpui::svg()
            .size(px(size))
            .flex_shrink_0()
            .path(gpui_sidebar_command_icon_asset_path(Some("puzzle")))
            .text_color(color)
            .into_any_element(),
    })
}

/// The extensions' icons by file and tint.
fn tinted_icons() -> &'static Mutex<HashMap<(String, u32), Option<Arc<Image>>>> {
    static ICONS: OnceLock<Mutex<HashMap<(String, u32), Option<Arc<Image>>>>> = OnceLock::new();
    ICONS.get_or_init(Default::default)
}

/// An extension was installed, updated or removed: its icons are read again when next drawn.
#[cfg(not(ghostex_web))]
pub(crate) fn forget_extension_icons() {
    if let Ok(mut icons) = tinted_icons().lock() {
        icons.clear();
    }
}

/// An extension's own SVG with its `currentColor` drawn in `color`; `None` for a name from the
/// app's icon set and for a file that is missing or draws nothing.
pub(super) fn panel_svg(extension_id: &str, icon: &str, color: Hsla) -> Option<Arc<Image>> {
    let icon = icon.trim();
    if !icon.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    let relative = icon
        .strip_prefix(&format!("/ext/{extension_id}/"))
        .unwrap_or(icon);
    let tint = u32::from(gpui::Rgba::from(color));
    let key = (format!("{extension_id}/{relative}"), tint);
    let cache = tinted_icons();
    if let Some(found) = cache.lock().ok()?.get(&key) {
        return found.clone();
    }
    let loaded = load_extension_svg(extension_id, relative, tint);
    if let Ok(mut cache) = cache.lock() {
        cache.insert(key, loaded.clone());
    }
    loaded
}

#[cfg(not(ghostex_web))]
fn load_extension_svg(extension_id: &str, relative: &str, tint: u32) -> Option<Arc<Image>> {
    use std::path::{Component, Path};
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::RootDir))
    {
        return None;
    }
    let bytes = std::fs::read(
        crate::shared_settings::ghostex_storage_paths()
            .extensions_dir()
            .join("installed")
            .join(extension_id)
            .join(path),
    )
    .ok()?;
    if bytes.is_empty() || bytes.len() > 256 * 1024 {
        return None;
    }
    let svg = String::from_utf8(bytes)
        .ok()?
        .replace("currentColor", &format!("#{tint:08x}"));
    // A damaged or empty drawing would leave its button blank.
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).ok()?;
    if !tree.root().has_children() {
        return None;
    }
    Some(Arc::new(Image::from_bytes(
        gpui::ImageFormat::Svg,
        svg.into_bytes(),
    )))
}

#[cfg(ghostex_web)]
fn load_extension_svg(_extension_id: &str, _relative: &str, _tint: u32) -> Option<Arc<Image>> {
    None
}
