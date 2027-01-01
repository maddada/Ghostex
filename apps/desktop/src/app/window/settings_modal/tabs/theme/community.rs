//! Community themes: the themes people submitted to Ghostex extensions, read from gxserver's
//! community catalog (`/api/theme` `communityList`), applying one (`communityApply`), and a
//! saved theme's Submit to Community themes (`communitySubmit`).
//!
//! gxserver owns the catalog, the downloads and their hash check, and applying (artwork included);
//! this page lists what gxserver answers, draws each theme from its settings (mini_window.rs) and
//! asks gxserver to apply or submit. Only the cards on show ask for a small copy of their artwork
//! (`communityThumbnail`), because the first ask downloads that artwork; a card is drawn in the
//! theme's colours alone until it is there.
//! SEE-ALSO: server/src/theme/ (the community ops), library.rs (the cards), submit.rs (the form).
use super::super::super::store::{SettingsValues, store_gxserver_rpc};
use super::ThemeTab;
use super::mini_window::community_theme_values;
use base64::Engine as _;
use gpui::{Context, Image, ImageFormat};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const THEME_ENDPOINT: &str = "/api/theme";
/// The catalog read may fetch it from GitHub first.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// Applying downloads the theme's artwork, checks it and saves the settings.
const APPLY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the settings must stay unchanged before the list is read again.
const REREAD_SETTLE: Duration = Duration::from_millis(700);
pub(super) const SUBMIT_TIMEOUT: Duration = Duration::from_secs(30);
/// The first ask for a thumbnail downloads the artwork, for which gxserver takes up to two minutes.
const THUMBNAIL_TIMEOUT: Duration = Duration::from_secs(130);

/// One theme of the community catalog.
#[derive(Clone)]
pub(crate) struct CommunityTheme {
    pub(crate) id: String,
    pub(crate) version: String,
    pub(crate) name: String,
    pub(crate) author: String,
    pub(crate) description: String,
    /// The credit line, like "Colours from the Catppuccin project (MIT).".
    pub(crate) credits: Option<String>,
    pub(crate) dark: bool,
    /// gxserver's own answer: the settings show this theme now.
    pub(crate) applied: bool,
    /// Whether it comes with an artwork.
    pub(crate) artwork: bool,
    /// What the settings show with it applied, for its little window.
    pub(crate) values: SettingsValues,
}

impl CommunityTheme {
    fn from_json(raw: &Value) -> Option<Self> {
        let text = |key: &str| {
            raw.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let id = text("id");
        let name = text("name");
        if id.is_empty() || name.is_empty() {
            return None;
        }
        let credits = text("credits");
        let dark = text("mode") != "light";
        let artwork = raw.get("artwork").is_some_and(Value::is_object);
        let changes = raw.get("changes").and_then(Value::as_object)?;
        let values = community_theme_values(changes, dark, artwork);
        Some(Self {
            id,
            version: text("version"),
            name,
            author: text("author"),
            description: text("description"),
            credits: (!credits.is_empty()).then_some(credits),
            dark,
            applied: raw.get("applied").and_then(Value::as_bool) == Some(true),
            artwork,
            values,
        })
    }
}

/// Where the catalog read is.
#[derive(Default)]
pub(super) enum CatalogState {
    /// Not asked yet.
    #[default]
    Idle,
    Loading,
    Ready(Vec<CommunityTheme>),
    /// The computer's Ghostex answers "Unknown theme op".
    TooOld,
    Failed(String),
}

/// What the Community tab is doing: the catalog, whether it was fetched fresh on this page and the
/// theme being applied.
#[derive(Default)]
pub(super) struct Community {
    pub(super) catalog: CatalogState,
    refreshed: bool,
    pub(super) busy: Option<String>,
    /// The settings the catalog's `applied` flags were read against: when they change, the list
    /// is read again (from gxserver's copy, no download) so the flags stay true.
    read_against: Option<u64>,
    /// A re-read after a settings change is waiting for the changes to settle.
    reread_pending: bool,
    /// The small copies of the artworks asked for on this page, by theme id and version.
    thumbnails: HashMap<(String, String), Thumbnail>,
}

enum Thumbnail {
    OnItsWay,
    Ready(Arc<Image>),
    /// It could not be had. Asked for again with a fresh list and when the tab is opened again.
    Failed,
}

impl Community {
    pub(super) fn themes(&self) -> &[CommunityTheme] {
        match &self.catalog {
            CatalogState::Ready(themes) => themes,
            _ => &[],
        }
    }

    /// Whether the list has been read, or won't be: what is applied is known then.
    pub(super) fn is_read(&self) -> bool {
        !matches!(self.catalog, CatalogState::Idle | CatalogState::Loading)
    }

    pub(super) fn is_ready(&self) -> bool {
        matches!(self.catalog, CatalogState::Ready(_))
    }

    pub(super) fn forget_failed_thumbnails(&mut self) {
        self.thumbnails
            .retain(|_, thumbnail| !matches!(thumbnail, Thumbnail::Failed));
    }

    /// The community theme the settings show now.
    pub(super) fn applied_theme(&self) -> Option<&CommunityTheme> {
        self.themes().iter().find(|theme| theme.applied)
    }
}

/// A fingerprint of the settings, to notice a change since the last list read.
fn settings_fingerprint(values: &SettingsValues) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(values.map())
        .unwrap_or_default()
        .hash(&mut hasher);
    hasher.finish()
}

impl ThemeTab {
    /// The settings changed: once they settle, the list is read again from gxserver's copy so
    /// its Applied follows the look on screen.
    pub(super) fn community_settings_changed(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.community.catalog, CatalogState::Ready(_))
            || self.community.reread_pending
        {
            return;
        }
        let fingerprint = settings_fingerprint(&self.store.read(cx).values());
        if self.community.read_against == Some(fingerprint) {
            return;
        }
        self.community.reread_pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REREAD_SETTLE).await;
            let _ = this.update(cx, |page, cx| {
                page.community.reread_pending = false;
                page.load_community(false, cx);
            });
        })
        .detach();
    }

    /// Try again after a failed read: fetched fresh.
    pub(super) fn retry_community(&mut self, cx: &mut Context<Self>) {
        self.community.refreshed = false;
        self.load_community(true, cx);
    }

    /// Reads the community catalog: from gxserver's copy when the page opens, fetched fresh
    /// (`refresh`) the first time the Community tab shows on this page, and again from the copy
    /// when the settings changed since the last read (so Applied follows the look on screen).
    pub(super) fn load_community(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if matches!(self.community.catalog, CatalogState::Loading) {
            return;
        }
        let refresh = refresh && !self.community.refreshed;
        let fingerprint = settings_fingerprint(&self.store.read(cx).values());
        let stale = self.community.read_against != Some(fingerprint);
        let again = match self.community.catalog {
            CatalogState::Idle => true,
            CatalogState::Ready(_) => refresh || stale,
            CatalogState::Failed(_) => refresh,
            CatalogState::TooOld | CatalogState::Loading => false,
        };
        if !again {
            return;
        }
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.community.catalog = CatalogState::Failed(
                "Community themes show when Ghostex is connected to this computer.".to_string(),
            );
            return;
        }
        if refresh {
            self.community.refreshed = true;
            self.community.forget_failed_thumbnails();
        }
        self.community.read_against = Some(fingerprint);
        // A re-read keeps the cards on screen while it runs.
        if !matches!(self.community.catalog, CatalogState::Ready(_)) {
            self.community.catalog = CatalogState::Loading;
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            json!({ "op": "communityList", "refresh": refresh, "pictures": false }),
            LIST_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.community.catalog = match result {
                        Ok(answer) => {
                            let themes = answer["themes"]
                                .as_array()
                                .map(|list| {
                                    list.iter().filter_map(CommunityTheme::from_json).collect()
                                })
                                .unwrap_or_default();
                            CatalogState::Ready(themes)
                        }
                        Err(message) if message.contains("Unknown theme op") => {
                            CatalogState::TooOld
                        }
                        Err(message) => CatalogState::Failed(short_line(&message)),
                    };
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    /// The small copy of the artwork of community theme `id` in `version`, for a card on show: asked
    /// for the first time that card is drawn, `None` until it is here.
    pub(super) fn community_thumbnail(
        &mut self,
        id: &str,
        version: &str,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Image>> {
        let key = (id.to_string(), version.to_string());
        if let Some(known) = self.community.thumbnails.get(&key) {
            return match known {
                Thumbnail::Ready(picture) => Some(picture.clone()),
                Thumbnail::OnItsWay | Thumbnail::Failed => None,
            };
        }
        self.community
            .thumbnails
            .insert(key.clone(), Thumbnail::OnItsWay);
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            json!({ "op": "communityThumbnail", "theme": id }),
            THUMBNAIL_TIMEOUT,
            move |result, cx| {
                let picture = result
                    .ok()
                    .and_then(|answer| answer["bytesBase64"].as_str().and_then(decode_picture));
                let _ = this.update(cx, |page, cx| {
                    let thumbnail = picture.map_or(Thumbnail::Failed, Thumbnail::Ready);
                    page.community.thumbnails.insert(key, thumbnail);
                    cx.notify();
                });
            },
            cx,
        );
        None
    }

    /// Applies community theme `id` through gxserver, which downloads and checks its artwork first.
    pub(super) fn apply_community_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.community.busy.is_some() || self.prompt_gallery.busy.is_some() {
            return;
        }
        let Some(theme) = self
            .community
            .themes()
            .iter()
            .find(|theme| theme.id == id)
            .cloned()
        else {
            return;
        };
        self.community.busy = Some(theme.id.clone());
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            json!({ "op": "communityApply", "theme": theme.id, "keepAppearance": true }),
            APPLY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.community.busy = None;
                    page.theme_answered(result.is_ok(), cx);
                    match result {
                        Ok(_) => {
                            // gxserver's Applied changed even if the new settings haven't reached
                            // this page yet.
                            page.community.read_against = None;
                            page.load_community(false, cx);
                        }
                        Err(message) => store.update(cx, |store, cx| {
                            store.toast("warning", "Theme not applied", &short_line(&message), cx)
                        }),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }
}

/// A picture gxserver sent as base64, when it is one.
fn decode_picture(encoded: &str) -> Option<Arc<Image>> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    picture_format(&bytes).map(|format| Arc::new(Image::from_bytes(format, bytes)))
}

/// The picture's format from its first bytes (the catalog ships WebP; PNG and JPEG are accepted).
pub(super) fn picture_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else {
        None
    }
}

/// The first sentence of an answer's first line, for a notice.
pub(super) fn short_line(message: &str) -> String {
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
