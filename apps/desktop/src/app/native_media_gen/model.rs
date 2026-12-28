//! State and gxserver RPC calls for the native GPUI Media Gen view (Desktop + Web).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use ghostex_gx_protocol::media_sound::SoundFacts;
use gpui::{AppContext as _, Context, Entity, FocusHandle, Image, ImageFormat, WeakEntity, Window};
use gpui_component::input::InputState;
use serde_json::{Value, json};

use super::sound::{SoundForm, sound_key};
use crate::GhostexGpuiApp;
use crate::app::gx_store::{GxRpcError, gx_rpc, gx_rpc_with_timeout};

pub(super) const GENERATE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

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
            Self::Image => "Image",
            Self::Edit => "Edit",
            Self::Video => "Video",
            Self::Audio => "Audio",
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
    pub(super) fn kind_param(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Image => Some("image"),
            Self::Edit => Some("edit"),
            Self::Video => Some("video"),
            Self::Audio => Some("audio"),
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

    pub(super) fn cost_text(&self) -> String {
        if self.included_in_plan {
            "Included".to_string()
        } else {
            let c = self.actual_cost_usd.unwrap_or(self.est_cost_usd);
            format!("${c:.3}")
        }
    }
}

pub(crate) struct MediaGenPage {
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,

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

    // Quick-generate bar state
    pub(super) kind: GenKind,
    pub(super) prompt_input: Entity<InputState>,
    pub(super) ref_image_input: Entity<InputState>,
    pub(super) custom_model_input: Entity<InputState>,
    pub(super) selected_model: Option<String>,
    pub(super) video_duration: u32,
    pub(super) video_resolution: &'static str,
    pub(super) sound: SoundForm,
    pub(super) generating: bool,
    pub(super) banner: Option<(bool, String)>,

    // Gallery state
    pub(super) filter: GalleryFilter,
    pub(super) search_input: Entity<InputState>,
    pub(super) loading: bool,
    pub(super) items: Vec<GalleryItem>,
    pub(super) selected_id: Option<String>,
    pub(super) thumbs: HashMap<String, Arc<Image>>,
    pub(super) thumbs_loading: HashSet<String>,
    /// Whether it went well, and the words.
    pub(super) copied_note: Option<(bool, String)>,
    pub(super) downloading: bool,
}

impl MediaGenPage {
    pub(crate) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prompt_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Describe the image, edit, or video you want to generate...")
        });
        let ref_image_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Reference image path (required for Edit, optional for Video)")
        });
        let custom_model_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(
                "Or type any provider:model (e.g. openrouter:black-forest-labs/flux.2-pro)",
            )
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter gallery by prompt, model, or computer...")
        });

        Self {
            app,
            focus: cx.focus_handle(),
            main_name: "This computer".to_string(),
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
            prompt_input,
            ref_image_input,
            custom_model_input,
            selected_model: None,
            video_duration: 5,
            video_resolution: "720p",
            sound: SoundForm::new(window, cx),
            generating: false,
            banner: None,
            filter: GalleryFilter::All,
            search_input,
            loading: false,
            items: Vec::new(),
            selected_id: None,
            thumbs: HashMap::new(),
            thumbs_loading: HashSet::new(),
            copied_note: None,
            downloading: false,
        }
    }

    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();

        let search = self.search_input.read(cx).value().trim().to_string();
        let kind_param = self.filter.kind_param();

        cx.spawn(async move |this, cx| {
            let state_res = gx_rpc(None, "/api/readMediaGen", json!({})).await;
            let mut hist_params = json!({ "limit": 80 });
            if let Some(k) = kind_param {
                hist_params["kind"] = json!(k);
            }
            if !search.is_empty() {
                hist_params["search"] = json!(search);
            }
            let hist_res = gx_rpc(None, "/api/listMediaHistory", hist_params).await;

            let _ = this.update(cx, |page, cx| {
                page.loading = false;
                if let Ok(state) = state_res {
                    page.apply_state(&state);
                }
                match hist_res {
                    Ok(hist) => {
                        let parsed: Vec<GalleryItem> = hist["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(GalleryItem::from_value)
                            .collect();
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

    pub(super) fn models_for_active_kind(&self) -> Vec<&ModelOption> {
        let k = self.kind.id();
        let fits = |m: &&ModelOption| {
            m.kinds.iter().any(|mk| mk == k)
                && (self.kind != GenKind::Audio
                    || m.sound
                        .as_ref()
                        .is_some_and(|facts| facts.can_make(self.sound.sound)))
        };
        let ready: Vec<&ModelOption> = self.models.iter().filter(|m| m.ready && fits(m)).collect();
        let pool: Vec<&ModelOption> = if ready.is_empty() {
            self.models.iter().filter(fits).collect()
        } else {
            ready
        };
        // Round-robin across providers so OpenRouter, fal.ai, Google AI Studio, and subscription
        // workers are all represented in the quick-pick chips (especially important for Video!).
        let mut by_provider: Vec<(&str, Vec<&ModelOption>)> = Vec::new();
        for m in pool {
            if let Some((_, list)) = by_provider
                .iter_mut()
                .find(|(p, _)| *p == m.provider.as_str())
            {
                list.push(m);
            } else {
                by_provider.push((m.provider.as_str(), vec![m]));
            }
        }
        let mut out = Vec::new();
        let mut round = 0usize;
        while out.len() < 9 {
            let mut added = false;
            for (_, list) in &by_provider {
                if let Some(m) = list.get(round) {
                    out.push(*m);
                    added = true;
                    if out.len() >= 9 {
                        break;
                    }
                }
            }
            if !added {
                break;
            }
            round += 1;
        }
        out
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
        self.banner = None;
        cx.notify();
    }

    pub(super) fn set_filter(&mut self, filter: GalleryFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.reload(cx);
    }

    pub(super) fn generate_now(&mut self, save_as_default: bool, cx: &mut Context<Self>) {
        if self.kind == GenKind::Audio {
            return self.generate_sound(save_as_default, false, cx);
        }
        if self.generating {
            return;
        }
        let prompt = self.prompt_input.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            self.banner = Some((false, "Type a prompt first.".to_string()));
            cx.notify();
            return;
        }
        let custom_model = self.custom_model_input.read(cx).value().trim().to_string();
        let chosen_model = if !custom_model.is_empty() {
            Some(custom_model)
        } else {
            self.selected_model
                .clone()
                .or_else(|| self.active_default_spec().map(str::to_string))
        };

        if chosen_model.is_none() {
            self.banner = Some((
                false,
                if self.kind == GenKind::Video {
                    "Pick a video model option below (prices & quality vary across OpenRouter, fal.ai, and Google AI Studio) or type one."
                        .to_string()
                } else {
                    "Pick a model below (or type provider:model) — you can also click Save & Generate to remember it as your default."
                        .to_string()
                },
            ));
            cx.notify();
            return;
        }

        let ref_img = self.ref_image_input.read(cx).value().trim().to_string();
        if self.kind == GenKind::Edit && ref_img.is_empty() {
            self.banner = Some((
                false,
                "Image editing needs a reference image path.".to_string(),
            ));
            cx.notify();
            return;
        }

        let kind = self.kind;
        let model_spec = chosen_model.clone().unwrap_or_default();
        let duration = self.video_duration;
        let resolution = self.video_resolution;

        self.generating = true;
        self.banner = Some((
            true,
            format!(
                "Generating {} with {model_spec}...",
                kind.label().to_lowercase()
            ),
        ));
        cx.notify();

        cx.spawn(async move |this, cx| {
            if save_as_default && !model_spec.is_empty() {
                let _ = gx_rpc(
                    None,
                    "/api/setMediaGenConfig",
                    json!({
                        "kind": kind.id(),
                        "primary": model_spec,
                    }),
                )
                .await;
            }

            let mut params = json!({
                "kind": kind.id(),
                "prompt": prompt,
                "model": model_spec,
                "spendApproved": true,
            });
            if kind == GenKind::Video {
                params["durationSecs"] = json!(duration);
                params["resolution"] = json!(resolution);
            }
            if !ref_img.is_empty() {
                params["inputImages"] = json!([ref_img]);
            }

            let res =
                gx_rpc_with_timeout(None, "/api/generateMedia", params, GENERATE_TIMEOUT).await;

            let _ = this.update(cx, |page, cx| page.generation_finished(res, cx));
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
                            None => format!(
                                "The first model couldn't make it, so the second one did: {why}"
                            ),
                        },
                        None => "Saved in your pictures, videos and sounds.".to_string(),
                    },
                ));
                if let Some(id) = new_id {
                    page.selected_id = Some(id);
                }
                page.reload(cx);
            }
            Err(err) => {
                page.banner = Some((false, err.to_string()));
                cx.notify();
            }
        }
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
        let to_fetch: Vec<String> = self
            .items
            .iter()
            .filter(|it| {
                it.status == "completed"
                    && !matches!(it.kind.as_str(), "video" | "audio")
                    && !self.thumbs.contains_key(&it.id)
                    && !self.thumbs_loading.contains(&it.id)
            })
            .take(24)
            .map(|it| it.id.clone())
            .collect();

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
                    if let Some(img) = decoded {
                        page.thumbs.insert(id, img);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
}
