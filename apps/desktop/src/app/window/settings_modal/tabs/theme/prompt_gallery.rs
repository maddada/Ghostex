//! The looks of the Themes page's library: Default, the art themes (dark, then light) and the
//! agent-made looks (`theme_gallery` in packages/settings-catalog/src/data/theme_gallery.rs) are
//! the Built-in themes tab's cards (library.rs): a press applies one, and its hover button, Make it
//! your own, opens a Help chat with its prompt as the draft.
//!
//! CDXC:Theming 2026-11-20 DECISION:
//! User, of the presets row and the "Theme it in your words" card with its "A few starting points" gallery under it: "why do we have these 2 when they pretty much do very similar thing, pls fix". They are one gallery now: the six looks join the presets first, as their own family, drawn like a preset; a press applies one through `/api/theme` `set` like `ghostex theme set` (one change in the theme history). Make it your own replaces Copy prompt. Supersedes the 2026-11-18 card of framed pictures with Apply and Copy prompt (docs/2026-11-18/theme-by-prompt/index.html). The card's starter prompt, a Describe a look row until 2026-12-06, is the AI card at the top of the page since then (CDXC:Theming 2026-12-06 in ai_card.rs).
//! SEE-ALSO: server/src/theme/endpoint.rs (the change and its Undo), apps/desktop/src/app/titlebar/help_menu.rs (`ask_ghostex_help`, the chat Make it your own opens).
use super::super::super::catalog::{module, settings_catalog};
use super::super::super::store::{SettingsValues, post_store_message, store_gxserver_rpc};
use super::ThemeTab;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Image, ImageFormat, IntoElement, ObjectFit, ParentElement as _,
    Styled as _, StyledImage as _, Window, div, img, px,
};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

const THEME_ENDPOINT: &str = "/api/theme";
/// `/api/theme` waits up to 15s for the app to save, then 3s for the file to show it.
const THEME_TIMEOUT: Duration = Duration::from_secs(20);

/// One theme of the row (`theme_gallery` in packages/settings-catalog/src/data/themes.rs).
#[derive(Clone, Debug)]
pub(crate) struct GalleryTheme {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) prompt: String,
    /// The word under its tile, when it is not the name's first word.
    pub(crate) label: Option<String>,
    /// `default`, `art` or `look`.
    pub(crate) kind: String,
    /// An art theme: its own artwork is its first background.
    pub(crate) art: bool,
    pub(crate) dark: bool,
    pub(crate) changes: Map<String, Value>,
    /// The backgrounds it offers (art, live, transparent, solid) and the one it starts with.
    pub(crate) backgrounds: Vec<String>,
    pub(crate) default_background: Option<String>,
    pub(crate) background_changes: Map<String, Value>,
}

impl GalleryTheme {
    /// What `background` changes.
    pub(crate) fn background_patch(&self, background: &str) -> Map<String, Value> {
        self.background_changes
            .get(background)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// Everything applying it with the background it starts with changes. A light theme's own
    /// changes switch the app to Light; a dark theme leaves that to the caller.
    pub(crate) fn apply_changes(&self) -> Map<String, Value> {
        self.apply_changes_with(self.default_background.as_deref())
    }

    /// Everything applying it with `background` (one of `backgrounds`) changes.
    pub(crate) fn apply_changes_with(&self, background: Option<&str>) -> Map<String, Value> {
        let mut changes = self.changes.clone();
        if let Some(background) = background {
            changes.extend(self.background_patch(background));
        }
        changes
    }

    /// The background it starts with when artwork is off: an art theme's Glass (`transparent`,
    /// when `glass`) or Solid instead of its artwork; any other theme keeps its own.
    pub(crate) fn background_without_artwork(&self, glass: bool) -> Option<String> {
        if self.default_background.as_deref() != Some("art") {
            return self.default_background.clone();
        }
        let wanted = if glass { "transparent" } else { "solid" };
        self.backgrounds
            .iter()
            .find(|background| background.as_str() == wanted)
            .cloned()
            .or_else(|| self.default_background.clone())
    }
}

/// The row's themes in the catalog's order: Default, the art themes (dark, then light), then the
/// agent-made looks.
pub(crate) fn gallery_themes() -> Vec<GalleryTheme> {
    let text = |entry: &Value, key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let object = |entry: &Value, key: &str| {
        entry
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    settings_catalog()
        .module_value(module::SETTINGS, "THEME_GALLERY")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(|entry| GalleryTheme {
                    id: text(entry, "id"),
                    name: text(entry, "name"),
                    prompt: text(entry, "prompt"),
                    label: entry
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    kind: text(entry, "kind"),
                    art: entry.get("art").and_then(Value::as_bool) == Some(true),
                    dark: text(entry, "mode") != "light",
                    changes: object(entry, "changes"),
                    backgrounds: entry
                        .get("backgrounds")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    default_background: entry
                        .get("defaultBackground")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    background_changes: object(entry, "backgroundChanges"),
                })
                .collect()
        })
        .unwrap_or_default()
}

macro_rules! bundled {
    ($dir:literal, $name:literal) => {
        include_bytes!(concat!(
            "../../../../../../assets/modals/settings/",
            $dir,
            "/",
            $name,
            ".webp"
        ))
    };
}

macro_rules! bundled_table {
    ($dir:literal; $($name:literal),* $(,)?) => {
        |id: &str| -> Option<&'static [u8]> {
            match id {
                $($name => Some(bundled!($dir, $name)),)*
                _ => None,
            }
        }
    };
}

/// The small thumbnail of artwork `id` (`ARTWORKS`), for the Backgrounds gallery; the artwork
/// itself downloads when it is shown (helpers/window_art.rs).
pub(crate) fn artwork_thumbnail_bytes(id: &str) -> Option<&'static [u8]> {
    let table = bundled_table!("theme-art";
        "moonwater", "glasshouse", "red-earth", "deep-current", "night-garden", "nocturne-canyon",
        "inkstone", "firefly-forest", "ember-forge", "synthwave-84", "polar-night", "polar-floe",
        "orchid-dusk", "morning-tide", "sage-hill", "lilac-hour", "rice-paper", "gm-light",
    );
    table(id)
}

/// What the gallery is doing: the theme whose Apply or Undo is on its way, and the Artwork row's
/// page (artwork.rs).
#[derive(Default)]
pub(super) struct PromptGallery {
    pub(super) busy: Option<String>,
    /// The Artwork row's page of artworks, from 0.
    pub(super) artworks_page: usize,
    /// The setup (dark or not) and the picked tile the Artwork row last showed the page of.
    pub(super) artworks_opened_for: Option<(bool, usize)>,
    /// The Artwork row's width at the last paint, for how many tiles a page holds.
    pub(super) artworks_width: std::rc::Rc<std::cell::Cell<f32>>,
}

/// One short line of a failed theme call for its notice: the first sentence of the answer's first
/// line. gxserver's answer can list one line per refused setting, which is for agents, not a notice.
fn short_reason(message: &str) -> String {
    let line = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Ghostex didn\u{2019}t answer.");
    match line.find(". ") {
        Some(end) => line[..=end].to_string(),
        None => line.to_string(),
    }
}

/// Whether a theme colour is saved the way a theme wants it (`default`: none saved).
pub(super) fn same_role(saved: Option<&str>, wanted: &str) -> bool {
    use ghostex_settings_catalog::theme_roles::{format_role_value, parse_role_value};
    match (saved, wanted) {
        (None, "default") => true,
        (Some(a), b) => match (parse_role_value(a), parse_role_value(b)) {
            (Ok(a), Ok(b)) => format_role_value(a) == format_role_value(b),
            _ => false,
        },
        (None, _) => false,
    }
}

/// The theme whose colours are the ones set now (every theme colour it sets, "default" meaning
/// none saved), with how many it sets and whether Your messages is one. Of the themes that match,
/// the one most of whose other settings still hold wins (Default and Inkstone share colours).
pub(crate) fn applied_theme<'a>(
    themes: &'a [GalleryTheme],
    values: &SettingsValues,
) -> Option<(&'a GalleryTheme, usize, bool)> {
    let roles = values.value("themeRoles");
    let mut best: Option<(usize, (&GalleryTheme, usize, bool))> = None;
    for theme in themes {
        let mut colours = 0;
        let mut mine = false;
        let mut others = 0;
        let mut matches = true;
        for (key, value) in &theme.changes {
            let wanted = value.as_str().unwrap_or_default();
            if let Some((appearance @ ("dark" | "light"), role)) = key.split_once('.') {
                let saved = roles
                    .get(appearance)
                    .and_then(|roles| roles.get(role))
                    .and_then(Value::as_str);
                if !same_role(saved, wanted) {
                    matches = false;
                    break;
                }
                if wanted != "default" {
                    colours += 1;
                    mine |= role == "userMessage";
                }
                continue;
            }
            let now = match values.value(key) {
                Value::String(text) => text,
                Value::Null => String::new(),
                other => other.to_string(),
            };
            if now.eq_ignore_ascii_case(wanted) {
                others += 1;
            }
        }
        if matches && colours > 0 && best.is_none_or(|(top, _)| others > top) {
            best = Some((others, (theme, colours, mine)));
        }
    }
    best.map(|(_, found)| found)
}

impl ThemeTab {
    /// Asks an agent: a Help chat opens with `draft` as its draft, and Settings closes so the chat
    /// shows. The window is removed here, as the shell's own close does (settings_modal/shell.rs):
    /// the store's close only tells the app the modal is gone.
    pub(super) fn ask_agent_to_theme(
        &mut self,
        draft: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        post_store_message(
            &self.store,
            json!({ "type": "askGhostexHelp", "question": draft }),
            cx,
        );
        window.remove_window();
        let store = self.store.clone();
        store.update(cx, |store, cx| store.close(cx));
    }

    /// Applies theme `id` as one theme change, with the background it starts with. A dark theme
    /// switches an app showing light mode to Dark; a light theme switches it to Light (its own
    /// changes) and counts as light mode's colour picked on purpose.
    pub(super) fn apply_gallery_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(theme) = gallery_themes().into_iter().find(|theme| theme.id == id) else {
            return;
        };
        // No theme names a font (CDXC:Theming 2026-11-21 in theme_gallery.rs): the user's fonts stay.
        // The library lists only the setup on show's themes, so the theme fills that setup and
        // Ghostex uses stays as it is (CDXC:Theming 2026-12-03 in the settings catalog's setups.rs).
        let raw = self.store.read(cx).raw_values();
        let mut changes = ghostex_settings_catalog::setups::setup_changes(
            &theme.apply_changes(),
            !theme.dark,
            raw.map(),
        );
        changes.remove("sidebarTheme");
        self.theme_call(
            id,
            json!({ "op": "set", "changes": changes }),
            "Theme not applied",
            cx,
        );
    }

    /// One `/api/theme` call for theme `id`'s tile; a failure shows as a notice titled `failed`.
    pub(super) fn theme_call(
        &mut self,
        id: &str,
        params: Value,
        failed: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_gallery.busy.is_some() {
            return;
        }
        self.prompt_gallery.busy = Some(id.to_string());
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            params,
            THEME_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.prompt_gallery.busy = None;
                    page.theme_answered(result.is_ok(), cx);
                    if let Err(message) = result {
                        let reason = short_reason(&message);
                        store.update(cx, |store, cx| store.toast("warning", failed, &reason, cx))
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Artwork `id`'s thumbnail, decoded once per page.
    pub(super) fn artwork_thumbnail(&mut self, id: &str) -> Option<Arc<Image>> {
        self.bundled_picture("theme-art", id, artwork_thumbnail_bytes)
    }

    fn bundled_picture(
        &mut self,
        kind: &str,
        id: &str,
        bytes: fn(&str) -> Option<&'static [u8]>,
    ) -> Option<Arc<Image>> {
        let key = format!("{kind}-{id}");
        if let Some(picture) = self.posters.get(&key) {
            return Some(picture.clone());
        }
        let picture = Arc::new(Image::from_bytes(ImageFormat::Webp, bytes(id)?.to_vec()));
        self.posters.insert(key, picture.clone());
        Some(picture)
    }
}

/// A picture (an artwork's thumbnail or a Live poster) filling a tile's preview.
pub(super) fn picture_preview(picture: Arc<Image>, busy: bool) -> AnyElement {
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(px(7.0))
        .when(busy, |this| this.opacity(0.5))
        .child(
            img(picture)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(ObjectFit::Cover),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The onboarding's Artwork switch (look_step.rs): hidden, every art theme falls back to its
    /// own Glass or Solid background, which paints no artwork, and other themes keep theirs.
    #[test]
    fn background_without_artwork_drops_only_artwork() {
        let themes = gallery_themes();
        assert!(
            themes
                .iter()
                .any(|theme| theme.default_background.as_deref() == Some("art"))
        );
        for theme in themes {
            for (glass, wanted) in [(true, "transparent"), (false, "solid")] {
                let background = theme.background_without_artwork(glass);
                if theme.default_background.as_deref() == Some("art") {
                    assert_eq!(background.as_deref(), Some(wanted), "{}", theme.id);
                    let changes = theme.apply_changes_with(background.as_deref());
                    let art_key = if theme.dark {
                        "windowArt"
                    } else {
                        "windowArtLight"
                    };
                    assert_eq!(
                        changes.get(art_key),
                        Some(&Value::String("none".into())),
                        "{}",
                        theme.id
                    );
                } else {
                    assert_eq!(background, theme.default_background, "{}", theme.id);
                }
            }
        }
    }
}
