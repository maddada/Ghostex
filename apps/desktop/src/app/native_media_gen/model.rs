//! State and gxserver RPC calls of Media Gen (Desktop + Web).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use ghostex_gx_protocol::media_sound::SoundFacts;
use ghostex_i18n::{tr, tr_args};
use gpui::{AppContext as _, Context, Entity, Image, ImageFormat, WeakEntity, Window};
use gpui_component::input::InputState;
use serde_json::{Value, json};

use super::sound::{SoundForm, sound_key};
use crate::GhostexGpuiApp;
use crate::app::gx_store::{GxRpcError, gx_rpc, gx_rpc_with_timeout};

pub(super) const GENERATE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const THUMBS_AT_ONCE: usize = 24;
/// The most gxserver answers with (server/src/media/store.rs `list_history`).
const HISTORY_AT_ONCE: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GenKind {
    Image,
    Edit,
    Video,
    Audio,
}

impl GenKind {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Edit => "edit",
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Image => tr("Image"),
            Self::Edit => tr("Edit"),
            Self::Video => tr("Video"),
            Self::Audio => tr("Audio"),
        }
    }

    pub(super) fn filter(self) -> GalleryFilter {
        match self {
            Self::Image => GalleryFilter::Image,
            Self::Edit => GalleryFilter::Edit,
            Self::Video => GalleryFilter::Video,
            Self::Audio => GalleryFilter::Audio,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GalleryFilter {
    All,
    Image,
    Edit,
    Video,
    Audio,
}

impl GalleryFilter {
    /// The Library's kind of file under this tab. An edit starts from any picture, so its tab
    /// shows them all.
    pub(super) fn library_kind(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Image | Self::Edit => Some("pictures"),
            Self::Video => Some("films"),
            Self::Audio => Some("sounds"),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ModelOption {
    pub(super) spec: String,
    pub(super) label: String,
    pub(super) provider: String,
    pub(super) price_label: String,
    pub(super) quality_tier: String,
    pub(super) included_in_plan: bool,
    pub(super) est_cost_usd: Option<f64>,
    /// The computer doesn't know the price, and the ones here are only a guess.
    pub(super) price_is_a_guess: bool,
    pub(super) est_cost_per_sec_usd: Option<f64>,
    pub(super) kinds: Vec<String>,
    pub(super) sound: Option<SoundFacts>,
    pub(super) ready: bool,
}

impl ModelOption {
    pub(super) fn est_for_video(&self, duration_secs: u32, resolution: &str) -> f64 {
        if self.included_in_plan {
            return 0.0;
        }
        let per_sec = self.est_cost_per_sec_usd.unwrap_or(0.10);
        let mult = match resolution {
            "1080p" => 1.35,
            "480p" => 0.75,
            _ => 1.0,
        };
        ((per_sec * duration_secs as f64 * mult) * 100.0).round() / 100.0
    }
}

#[derive(Clone, Debug)]
pub(super) struct GalleryItem {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) prompt: String,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) fallback_from: Option<String>,
    pub(super) status: String,
    pub(super) error: Option<String>,
    pub(super) file_name: Option<String>,
    pub(super) file_path: Option<String>,
    pub(super) mime_type: Option<String>,
    pub(super) has_thumb: bool,
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) duration_secs: Option<u32>,
    pub(super) resolution: Option<String>,
    pub(super) sound_type: Option<String>,
    pub(super) voice: Option<String>,
    pub(super) est_cost_usd: f64,
    pub(super) actual_cost_usd: Option<f64>,
    pub(super) included_in_plan: bool,
    pub(super) origin_computer: String,
    pub(super) created_at_ms: u64,
}

impl GalleryItem {
    fn all(answer: &Value) -> Vec<Self> {
        let rows = answer["items"].as_array().into_iter().flatten();
        rows.filter_map(Self::from_value).collect()
    }

    fn from_value(v: &Value) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        Some(Self {
            id,
            kind: v["kind"].as_str().unwrap_or("image").to_string(),
            prompt: v["prompt"].as_str().unwrap_or("").to_string(),
            provider: v["provider"].as_str().unwrap_or("").to_string(),
            model: v["model"].as_str().unwrap_or("").to_string(),
            fallback_from: v["fallbackFrom"].as_str().map(str::to_string),
            status: v["status"].as_str().unwrap_or("completed").to_string(),
            error: v["error"].as_str().map(str::to_string),
            file_name: v["fileName"].as_str().map(str::to_string),
            file_path: v["filePath"].as_str().map(str::to_string),
            mime_type: v["mimeType"].as_str().map(str::to_string),
            has_thumb: v["hasThumb"].as_bool().unwrap_or(false),
            width: v["width"].as_u64().map(|n| n as u32),
            height: v["height"].as_u64().map(|n| n as u32),
            duration_secs: v["durationSecs"].as_u64().map(|n| n as u32),
            resolution: v["resolution"].as_str().map(str::to_string),
            sound_type: v["soundType"].as_str().map(str::to_string),
            voice: v["voice"].as_str().map(str::to_string),
            est_cost_usd: v["estCostUsd"].as_f64().unwrap_or(0.0),
            actual_cost_usd: v["actualCostUsd"].as_f64(),
            included_in_plan: v["includedInPlan"].as_bool().unwrap_or(false),
            origin_computer: v["originComputer"].as_str().unwrap_or("").to_string(),
            created_at_ms: v["createdAtMs"].as_u64().unwrap_or(0),
        })
    }

    pub(super) fn is_picture(&self) -> bool {
        self.status == "completed" && !matches!(self.kind.as_str(), "video" | "audio")
    }

    pub(super) fn cost_text(&self) -> String {
        if self.included_in_plan {
            tr("Included").to_string()
        } else {
            let c = self.actual_cost_usd.unwrap_or(self.est_cost_usd);
            format!("${c:.3}")
        }
    }
}

pub(crate) struct MediaGenPage {
    pub(super) app: WeakEntity<GhostexGpuiApp>,

    // Setup snapshot from main computer
    pub(super) main_name: String,
    pub(super) main_state: String,
    pub(super) pause_message: Option<String>,
    pub(super) today_spend_usd: f64,
    pub(super) daily_cap_usd: f64,
    pub(super) confirm_above_usd: f64,
    pub(super) default_image_primary: Option<String>,
    pub(super) default_image_secondary: Option<String>,
    pub(super) default_edit_primary: Option<String>,
    pub(super) default_edit_secondary: Option<String>,
    pub(super) default_video_primary: Option<String>,
    pub(super) default_video_secondary: Option<String>,
    pub(super) default_audio_primary: Option<String>,
    pub(super) default_audio_secondary: Option<String>,
    /// Off while the main computer runs a Ghostex from before sound.
    pub(super) sound_ready: bool,
    pub(super) models: Vec<ModelOption>,
    pub(super) ready_provider_count: usize,

    // What is asked for
    pub(super) kind: GenKind,
    pub(super) ref_image_input: Entity<InputState>,
    /// A model typed as provider:model that Ghostex has no line for.
    pub(super) typed_model: Option<String>,
    pub(super) selected_model: Option<String>,
    pub(super) video_duration: u32,
    pub(super) video_resolution: &'static str,
    pub(super) sound: SoundForm,
    pub(super) generating: bool,
    pub(super) banner: Option<(bool, String)>,

    // What it made. The Library lists it; the details need more than the Library knows.
    pub(super) filter: GalleryFilter,
    /// Counts the reloads, so that a slow answer never replaces a newer one.
    reloads: u64,
    pub(super) items: Vec<GalleryItem>,
    /// Something was made or deleted since the Library last asked.
    pub(super) made: bool,
    pub(super) selected_id: Option<String>,
    pub(super) thumbs: HashMap<String, Arc<Image>>,
    pub(super) thumbs_loading: HashSet<String>,
    thumbs_failed: HashSet<String>,
    /// Whether it went well, and the words.
    pub(super) copied_note: Option<(bool, String)>,
    pub(super) downloading: bool,
    pub(super) bar: super::bar::BarState,
}

impl MediaGenPage {
    pub(crate) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ref_image_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Or paste where it is")));
        Self {
            app,
            main_name: tr("this computer").to_string(),
            main_state: "here".to_string(),
            pause_message: None,
            today_spend_usd: 0.0,
            daily_cap_usd: 5.0,
            confirm_above_usd: 0.25,
            default_image_primary: None,
            default_image_secondary: None,
            default_edit_primary: None,
            default_edit_secondary: None,
            default_video_primary: None,
            default_video_secondary: None,
            default_audio_primary: None,
            default_audio_secondary: None,
            sound_ready: true,
            models: Vec::new(),
            ready_provider_count: 0,
            kind: GenKind::Image,
            ref_image_input,
            typed_model: None,
            selected_model: None,
            video_duration: 5,
            video_resolution: "720p",
            sound: SoundForm::new(window, cx),
            generating: false,
            banner: None,
            filter: GalleryFilter::All,
            reloads: 0,
            items: Vec::new(),
            made: false,
            selected_id: None,
            thumbs: HashMap::new(),
            thumbs_loading: HashSet::new(),
            thumbs_failed: HashSet::new(),
            copied_note: None,
            downloading: false,
            bar: super::bar::BarState::new(window, cx),
        }
    }

    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.reloads += 1;
        let turn = self.reloads;
        self.thumbs_failed.clear();

        cx.spawn(async move |this, cx| {
            let state_res = gx_rpc(None, "/api/readMediaGen", json!({})).await;
            let params = json!({ "limit": HISTORY_AT_ONCE });
            let hist_res = gx_rpc(None, "/api/listMediaHistory", params).await;

            let _ = this.update(cx, |page, cx| {
                if page.reloads != turn {
                    return;
                }
                if let Ok(state) = state_res {
                    page.apply_state(&state);
                }
                match hist_res {
                    Ok(hist) => {
                        let mut parsed = GalleryItem::all(&hist);
                        // An older one that was picked lies further back than this answer goes.
                        if parsed.len() >= HISTORY_AT_ONCE
                            && let Some(picked) = page.selected()
                            && !parsed.iter().any(|item| item.id == picked.id)
                        {
                            parsed.push(picked.clone());
                        }
                        page.items = parsed;
                        if let Some(spend) = hist["todaySpendUsd"].as_f64() {
                            page.today_spend_usd = spend;
                        }
                        if page
                            .selected_id
                            .as_ref()
                            .is_some_and(|sel| !page.items.iter().any(|it| &it.id == sel))
                        {
                            page.selected_id = None;
                        }
                        page.fetch_missing_thumbs(cx);
                    }
                    Err(err) => {
                        if page.pause_message.is_none() {
                            page.banner = Some((false, err.to_string()));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_state(&mut self, state: &Value) {
        if let Some(name) = state.pointer("/mediaMain/name").and_then(Value::as_str) {
            self.main_name = name.to_string();
        }
        if let Some(st) = state.pointer("/mediaMain/state").and_then(Value::as_str) {
            self.main_state = st.to_string();
        }
        self.pause_message = if state["paused"].as_bool() == Some(true) {
            state["pauseMessage"].as_str().map(str::to_string)
        } else {
            None
        };
        self.today_spend_usd = state["todaySpendUsd"].as_f64().unwrap_or(0.0);
        self.daily_cap_usd = state
            .pointer("/config/dailyCapUsd")
            .and_then(Value::as_f64)
            .unwrap_or(5.0);
        self.confirm_above_usd = state
            .pointer("/config/confirmAboveUsd")
            .and_then(Value::as_f64)
            .unwrap_or(0.25);

        let read_spec = |ptr: &str| -> Option<String> {
            let obj = state.pointer(ptr)?.as_object()?;
            let p = obj.get("provider")?.as_str()?;
            let m = obj.get("model")?.as_str()?;
            (!p.is_empty() && !m.is_empty()).then(|| format!("{p}:{m}"))
        };
        self.default_image_primary = read_spec("/config/image/primary");
        self.default_image_secondary = read_spec("/config/image/secondary");
        self.default_edit_primary = read_spec("/config/edit/primary");
        self.default_edit_secondary = read_spec("/config/edit/secondary");
        self.default_video_primary = read_spec("/config/video/primary");
        self.default_video_secondary = read_spec("/config/video/secondary");
        self.default_audio_primary = read_spec("/config/audio/primary");
        self.default_audio_secondary = read_spec("/config/audio/secondary");
        self.sound_ready = state.pointer("/config/audio").is_some();

        let ready_set: HashSet<String> = state["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["ready"].as_bool() == Some(true))
            .filter_map(|p| p["id"].as_str().map(str::to_string))
            .collect();
        self.ready_provider_count = ready_set.len();

        self.models = state["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let provider = m["provider"].as_str()?.to_string();
                let ready = ready_set.contains(&provider);
                Some(ModelOption {
                    spec: m["spec"].as_str()?.to_string(),
                    label: m["label"].as_str().unwrap_or("").to_string(),
                    provider,
                    price_label: m["priceLabel"].as_str().unwrap_or("").to_string(),
                    quality_tier: m["qualityTier"].as_str().unwrap_or("").to_string(),
                    included_in_plan: m["includedInPlan"].as_bool().unwrap_or(false),
                    est_cost_usd: m["estCostUsd"].as_f64(),
                    price_is_a_guess: m["priceIsAGuess"].as_bool().unwrap_or(false),
                    est_cost_per_sec_usd: m["estCostPerSecUsd"].as_f64(),
                    kinds: m["kinds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect(),
                    sound: serde_json::from_value(m["sound"].clone()).ok(),
                    ready,
                })
            })
            .collect();
    }

    pub(super) fn active_default_spec(&self) -> Option<&str> {
        match self.kind {
            GenKind::Image => self.default_image_primary.as_deref(),
            GenKind::Edit => self.default_edit_primary.as_deref(),
            GenKind::Video => self.default_video_primary.as_deref(),
            GenKind::Audio => self.default_audio_primary.as_deref(),
        }
    }

    pub(super) fn set_kind(&mut self, kind: GenKind, cx: &mut Context<Self>) {
        self.kind = kind;
        self.selected_model = None;
        self.typed_model = None;
        self.banner = None;
        if matches!(kind, GenKind::Edit | GenKind::Video) && self.bar.sources.is_empty() {
            self.load_sources(cx);
        }
        cx.notify();
    }

    pub(super) fn set_filter(&mut self, filter: GalleryFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        cx.notify();
    }

    pub(super) fn selected(&self) -> Option<&GalleryItem> {
        let picked = self.selected_id.as_deref()?;
        self.items.iter().find(|item| item.id == picked)
    }

    /// Shows the details of what the Library has as `id`, looking further back in the history
    /// until it is found.
    pub(crate) fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.copied_note = None;
        self.selected_id = Some(id.clone());
        cx.notify();
        if self.selected().is_some() {
            self.fetch_missing_thumbs(cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut offset = 0;
            loop {
                let params = json!({ "limit": HISTORY_AT_ONCE, "offset": offset });
                let Ok(answer) = gx_rpc(None, "/api/listMediaHistory", params).await else {
                    return;
                };
                let items = GalleryItem::all(&answer);
                let more = items.len() >= HISTORY_AT_ONCE;
                let found = items.into_iter().find(|item| item.id == id);
                let still = this.update(cx, |page, cx| {
                    if page.selected_id.as_deref() != Some(id.as_str()) {
                        return false;
                    }
                    let Some(item) = found else {
                        return more;
                    };
                    page.items.push(item);
                    page.fetch_missing_thumbs(cx);
                    cx.notify();
                    false
                });
                if !still.unwrap_or(false) {
                    return;
                }
                offset += HISTORY_AT_ONCE;
            }
        })
        .detach();
    }

    pub(super) fn generate_now(&mut self, cx: &mut Context<Self>) {
        if self.kind == GenKind::Audio {
            return self.generate_sound(false, cx);
        }
        if self.generating {
            return;
        }
        let prompt = self.prompt_text(cx);
        let source = self.ref_image_input.read(cx).value().trim().to_string();
        let model = self.first_spec();
        let missing = if prompt.is_empty() {
            Some(tr("Write what you want first."))
        } else if self.kind == GenKind::Edit && source.is_empty() {
            Some(tr("Choose the picture to change first."))
        } else if model.is_none() {
            Some(tr("Choose a model first."))
        } else {
            None
        };
        if let Some(words) = missing {
            self.banner = Some((false, words.to_string()));
            cx.notify();
            return;
        }

        let kind = self.kind;
        let count = self.count_now();
        let mut params = json!({
            "kind": kind.id(),
            "prompt": prompt,
            "model": model,
            // The price was on the button.
            "spendApproved": true,
        });
        if kind == GenKind::Video {
            params["durationSecs"] = json!(self.video_duration);
            params["resolution"] = json!(self.video_resolution);
        } else if let Some(shape) = self.bar.shape {
            params["size"] = json!(shape);
        }
        // An image is made from words alone, whatever Edit had chosen.
        if kind != GenKind::Image && !source.is_empty() {
            params["inputImages"] = json!([source]);
        }

        self.generating = true;
        self.banner = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            for made in 0..count {
                if count > 1 {
                    let words = tr_args(
                        "Making {now} of {count}...",
                        &[
                            ("now", &(made + 1).to_string()),
                            ("count", &count.to_string()),
                        ],
                    );
                    let _ = this.update(cx, |page, cx| {
                        page.banner = Some((true, words));
                        cx.notify();
                    });
                }
                let answer = gx_rpc_with_timeout(
                    None,
                    "/api/generateMedia",
                    params.clone(),
                    GENERATE_TIMEOUT,
                )
                .await;
                let failed = answer.is_err();
                let last = failed || made + 1 == count;
                let gone = this
                    .update(cx, |page, cx| {
                        if last {
                            page.generation_finished(answer, cx);
                        }
                        if failed && made > 0 {
                            let so_far = tr_args(
                                "{made} of {count} were made.",
                                &[("made", &made.to_string()), ("count", &count.to_string())],
                            );
                            if let Some((_, why)) = &mut page.banner {
                                *why = format!("{so_far} {why}");
                            }
                            // The next press makes only what is left.
                            if page.bar.count == count {
                                page.bar.count = count - made;
                            }
                        }
                        // After the last one generation_finished reads the list again.
                        if !last {
                            page.made = true;
                            page.reload(cx);
                        }
                    })
                    .is_err();
                if last || gone {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn generation_finished(
        &mut self,
        res: Result<Value, GxRpcError>,
        cx: &mut Context<Self>,
    ) {
        let page = self;
        page.generating = false;
        page.made = true;
        match res {
            Ok(val) => {
                let new_id = val
                    .pointer("/item/id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let fb = val.pointer("/item/fallbackFrom").and_then(Value::as_str);
                page.banner = Some((
                    true,
                    match fb {
                        Some(why) => match val.get("costNote").and_then(Value::as_str) {
                            Some(note) => note.to_string(),
                            None => tr_args(
                                "The first model couldn't make it, so the second one did: {why}",
                                &[("why", why)],
                            ),
                        },
                        None => tr("Saved in your pictures, videos and sounds.").to_string(),
                    },
                ));
                // In a narrow pane the details would cover the gallery.
                if let Some(id) = new_id.filter(|_| !page.narrow()) {
                    page.selected_id = Some(id);
                }
            }
            Err(err) => page.banner = Some((false, err.to_string())),
        }
        cx.notify();
        page.reload(cx);
    }

    /// The pictures an edit or a video can start from, whatever the gallery shows now.
    pub(super) fn load_sources(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Ok(answer) = gx_rpc(None, "/api/listMediaHistory", json!({ "limit": 80 })).await
            else {
                return;
            };
            let sources = GalleryItem::all(&answer)
                .into_iter()
                .filter(|item| item.is_picture() && item.file_path.is_some())
                .take(24)
                .collect();
            let _ = this.update(cx, |page, cx| {
                page.bar.sources = sources;
                page.fetch_missing_thumbs(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn delete_item(&mut self, id: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let res = gx_rpc(None, "/api/deleteMediaItem", json!({ "id": id })).await;
            let _ = this.update(cx, |page, cx| match res {
                Ok(_) => {
                    if page.selected_id.as_deref() == Some(id.as_str()) {
                        page.selected_id = None;
                    }
                    page.thumbs.remove(&id);
                    page.made = true;
                    crate::app::sound_player::stop_sound(&sound_key(&id), cx);
                    page.reload(cx);
                }
                Err(err) => {
                    page.banner = Some((false, err.to_string()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn open_media_settings(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.update(cx, |app, cx| {
            app.open_app_modal_from_bridge(
                json!({
                    "type": "open",
                    "modal": "settings",
                    "initialTab": "mediaGen"
                }),
                cx,
            );
        });
    }

    fn fetch_missing_thumbs(&mut self, cx: &mut Context<Self>) {
        let room = THUMBS_AT_ONCE.saturating_sub(self.thumbs_loading.len());
        let mut to_fetch: Vec<String> = Vec::new();
        for item in self.selected().into_iter().chain(&self.bar.sources) {
            if to_fetch.len() == room {
                break;
            }
            if item.is_picture()
                && !self.thumbs.contains_key(&item.id)
                && !self.thumbs_loading.contains(&item.id)
                && !self.thumbs_failed.contains(&item.id)
                && !to_fetch.contains(&item.id)
            {
                to_fetch.push(item.id.clone());
            }
        }

        for id in to_fetch {
            self.thumbs_loading.insert(id.clone());
            cx.spawn(async move |this, cx| {
                let res = gx_rpc(
                    None,
                    "/api/readMediaFile",
                    json!({ "id": id, "thumb": true }),
                )
                .await;
                let decoded = res.ok().and_then(|val| {
                    let b64 = val.get("dataBase64")?.as_str()?;
                    let mime = val
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("image/png");
                    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
                    let fmt = match mime {
                        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
                        "image/webp" => ImageFormat::Webp,
                        "image/gif" => ImageFormat::Gif,
                        _ => ImageFormat::Png,
                    };
                    Some(Arc::new(Image::from_bytes(fmt, bytes)))
                });
                let _ = this.update(cx, |page, cx| {
                    page.thumbs_loading.remove(&id);
                    match decoded {
                        Some(img) => {
                            page.thumbs.insert(id, img);
                        }
                        None => {
                            page.thumbs_failed.insert(id);
                        }
                    }
                    page.fetch_missing_thumbs(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}
