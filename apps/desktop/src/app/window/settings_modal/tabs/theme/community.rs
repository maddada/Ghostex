//! Community themes: the themes people submitted to Ghostex extensions, read from gxserver's
//! community catalog (`/api/theme` `communityList`), Apply (`communityApply`) and its Undo, and a
//! saved theme's Submit to Community themes (`communitySubmit`).
//!
//! gxserver owns the catalog, the downloads and their hash check, and applying (artwork included);
//! this page lists what gxserver answers, draws the pictures it sends and asks it to apply or
//! submit. A card the list sent without its picture (a first visit to a large catalog answers
//! before every picture is downloaded; one list call carries at most 8 MB of them) asks for it with
//! `communityPreview`.
//! SEE-ALSO: server/src/theme/ (the community ops), library.rs (the cards), submit.rs (the form).
use super::super::super::store::{SettingsValues, store_gxserver_rpc};
use super::ThemeTab;
use base64::Engine as _;
use gpui::{Context, Image, ImageFormat};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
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
/// How many `communityPreview` calls run at once.
const PREVIEWS_AT_ONCE: usize = 4;

/// One theme of the community catalog.
#[derive(Clone)]
pub(crate) struct CommunityTheme {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) author: String,
    pub(crate) description: String,
    /// The credit line, like "Colours from the Catppuccin project (MIT).".
    pub(crate) credits: Option<String>,
    pub(crate) dark: bool,
    /// gxserver's own answer: the settings show this theme now.
    pub(crate) applied: bool,
    /// Its checked picture, when gxserver had one.
    pub(crate) picture: Option<Arc<Image>>,
    /// The tint it paints the window with, for a card without a picture.
    pub(crate) tint: Option<String>,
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
        let picture = raw
            .get("previewBase64")
            .and_then(Value::as_str)
            .and_then(decode_picture);
        let tint_key = if dark {
            "customSidebarTitlebarBackgroundTintColor"
        } else {
            "customSidebarTitlebarLightBackgroundTintColor"
        };
        Some(Self {
            id,
            name,
            author: text("author"),
            description: text("description"),
            credits: (!credits.is_empty()).then_some(credits),
            dark,
            applied: raw.get("applied").and_then(Value::as_bool) == Some(true),
            picture,
            tint: raw["changes"][tint_key].as_str().map(str::to_string),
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

/// What the Community tab is doing: the catalog, whether it was fetched fresh on this page, the
/// theme being applied, and the last one applied here with its change (for Undo).
#[derive(Default)]
pub(super) struct Community {
    pub(super) catalog: CatalogState,
    refreshed: bool,
    pub(super) busy: Option<String>,
    pub(super) applied: Option<(String, String)>,
    /// The settings the catalog's `applied` flags were read against: when they change, the list
    /// is read again (from gxserver's copy, no download) so the flags stay true.
    read_against: Option<u64>,
    /// A re-read after a settings change is waiting for the changes to settle.
    reread_pending: bool,
    /// Themes whose picture is still to be asked for, the ones asked for on this page (each once),
    /// and how many calls are out.
    preview_queue: VecDeque<String>,
    preview_asked: HashSet<String>,
    previews_out: usize,
}

impl Community {
    pub(super) fn themes(&self) -> &[CommunityTheme] {
        match &self.catalog {
            CatalogState::Ready(themes) => themes,
            _ => &[],
        }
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
            json!({ "op": "communityList", "refresh": refresh, "inline": true }),
            LIST_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.community.catalog = match result {
                        Ok(answer) => {
                            let mut themes: Vec<CommunityTheme> = answer["themes"]
                                .as_array()
                                .map(|list| {
                                    list.iter().filter_map(CommunityTheme::from_json).collect()
                                })
                                .unwrap_or_default();
                            // A re-read keeps the pictures this page already has.
                            for theme in themes.iter_mut().filter(|theme| theme.picture.is_none()) {
                                theme.picture = page
                                    .community
                                    .themes()
                                    .iter()
                                    .find(|old| old.id == theme.id)
                                    .and_then(|old| old.picture.clone());
                            }
                            CatalogState::Ready(themes)
                        }
                        Err(message) if message.contains("Unknown theme op") => {
                            CatalogState::TooOld
                        }
                        Err(message) => CatalogState::Failed(short_line(&message)),
                    };
                    page.queue_missing_previews(cx);
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    /// Asks for the pictures the list came without, each theme once per page.
    fn queue_missing_previews(&mut self, cx: &mut Context<Self>) {
        let missing: Vec<String> = self
            .community
            .themes()
            .iter()
            .filter(|theme| theme.picture.is_none())
            .map(|theme| theme.id.clone())
            .collect();
        for id in missing {
            if self.community.preview_asked.insert(id.clone()) {
                self.community.preview_queue.push_back(id);
            }
        }
        self.ask_next_previews(cx);
    }

    fn ask_next_previews(&mut self, cx: &mut Context<Self>) {
        while self.community.previews_out < PREVIEWS_AT_ONCE {
            let Some(id) = self.community.preview_queue.pop_front() else {
                return;
            };
            self.community.previews_out += 1;
            let this = cx.weak_entity();
            store_gxserver_rpc(
                &self.store,
                THEME_ENDPOINT,
                json!({ "op": "communityPreview", "theme": id, "inline": true }),
                LIST_TIMEOUT,
                move |result, cx| {
                    let _ = this.update(cx, |page, cx| {
                        page.community.previews_out -= 1;
                        let picture = result.ok().and_then(|answer| {
                            answer["bytesBase64"].as_str().and_then(decode_picture)
                        });
                        if let (Some(picture), CatalogState::Ready(themes)) =
                            (picture, &mut page.community.catalog)
                        {
                            if let Some(theme) = themes.iter_mut().find(|theme| theme.id == id) {
                                theme.picture = Some(picture);
                            }
                        }
                        page.ask_next_previews(cx);
                        cx.notify();
                    });
                },
                cx,
            );
        }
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
        if !theme.dark {
            self.picked_light = true;
        }
        self.community.busy = Some(theme.id.clone());
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            json!({ "op": "communityApply", "theme": theme.id }),
            APPLY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.community.busy = None;
                    match result {
                        Ok(answer) => {
                            if let Some(change) = answer["change"]["changeId"]
                                .as_str()
                                .filter(|change| !change.is_empty())
                            {
                                page.community.applied =
                                    Some((theme.id.clone(), change.to_string()));
                                // The built-in themes' Undo belongs to the change before this one.
                                page.prompt_gallery_forget_applied();
                            }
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

    /// Undoes the community theme last applied here (the same theme history as the built-in
    /// themes).
    pub(super) fn undo_community_theme(&mut self, cx: &mut Context<Self>) {
        let Some((id, change)) = self.community.applied.clone() else {
            return;
        };
        if self.community.busy.is_some() {
            return;
        }
        self.community.busy = Some(id);
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store,
            THEME_ENDPOINT,
            json!({ "op": "undo", "change": change }),
            APPLY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.community.busy = None;
                    match result {
                        Ok(_) => {
                            page.community.applied = None;
                            page.community.read_against = None;
                            page.load_community(false, cx);
                        }
                        Err(message) => store.update(cx, |store, cx| {
                            store.toast(
                                "warning",
                                "Couldn\u{2019}t undo the theme",
                                &short_line(&message),
                                cx,
                            )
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
