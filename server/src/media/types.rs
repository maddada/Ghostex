//! Shared types for Ghostex Media Gen: providers, model references, defaults, catalog rows,
//! generation records, and spend guardrails.

use serde::{Deserialize, Serialize};

/// What kind of media is being generated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
    Image,
    Edit,
    Video,
}

impl MediaKind {
    pub const ALL: [Self; 3] = [Self::Image, Self::Edit, Self::Video];

    pub fn id(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Edit => "edit",
            Self::Video => "video",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Edit => "Image edit",
            Self::Video => "Video",
        }
    }

    /// "Make this picture?" and "Picture made".
    pub fn noun(self) -> &'static str {
        match self {
            Self::Image | Self::Edit => "picture",
            Self::Video => "video",
        }
    }

    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "image" | "images" | "img" | "photo" => Some(Self::Image),
            "edit" | "edits" | "image-edit" | "imageedit" => Some(Self::Edit),
            "video" | "videos" | "vid" => Some(Self::Video),
            _ => None,
        }
    }
}

/// Supported Media Gen providers (direct API + subscription worker CLIs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaProviderId {
    Openrouter,
    Gemini,
    Fal,
    Antigravity,
    Codex,
}

impl MediaProviderId {
    pub const ALL: [Self; 5] = [
        Self::Openrouter,
        Self::Gemini,
        Self::Fal,
        Self::Antigravity,
        Self::Codex,
    ];

    pub const API_PROVIDERS: [Self; 3] = [Self::Openrouter, Self::Gemini, Self::Fal];
    pub const WORKER_PROVIDERS: [Self; 2] = [Self::Antigravity, Self::Codex];

    pub fn id(self) -> &'static str {
        match self {
            Self::Openrouter => "openrouter",
            Self::Gemini => "gemini",
            Self::Fal => "fal",
            Self::Antigravity => "antigravity",
            Self::Codex => "codex",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Openrouter => "OpenRouter",
            Self::Gemini => "Google AI Studio",
            Self::Fal => "fal.ai",
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
        }
    }

    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openrouter" | "open-router" | "or" => Some(Self::Openrouter),
            "gemini" | "google" | "aistudio" | "ai-studio" | "google-ai-studio" => {
                Some(Self::Gemini)
            }
            "fal" | "fal.ai" | "fal-ai" => Some(Self::Fal),
            "antigravity" | "agy" => Some(Self::Antigravity),
            "codex" | "openai-codex" => Some(Self::Codex),
            _ => None,
        }
    }

    pub fn is_worker(self) -> bool {
        matches!(self, Self::Antigravity | Self::Codex)
    }

    pub fn is_direct_api(self) -> bool {
        !self.is_worker()
    }

    pub fn supports(self, kind: MediaKind) -> bool {
        match self {
            Self::Openrouter | Self::Gemini | Self::Fal => true,
            Self::Antigravity | Self::Codex => matches!(kind, MediaKind::Image | MediaKind::Edit),
        }
    }

    pub fn cost_badge(self) -> &'static str {
        match self {
            Self::Antigravity => "Included in Antigravity plan",
            Self::Codex => "Included in ChatGPT / Codex plan",
            Self::Gemini => "Monthly AI Pro/Ultra credits or paid",
            Self::Openrouter => "Costs money per use",
            Self::Fal => "Costs money per use",
        }
    }

    pub fn mode_label(self) -> &'static str {
        if self.is_worker() {
            "Subscription worker"
        } else {
            "Direct API"
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::Openrouter => {
                "50+ image models and async video (Veo, Kling, Wan, FLUX, Nano Banana, GPT Image) under one API key."
            }
            Self::Gemini => {
                "Nano Banana 3 images/edits and Veo 3.1 video. Paid personal Google AI Pro/Ultra plans include monthly Cloud credits usable in AI Studio."
            }
            Self::Fal => {
                "Fast FLUX images, FLUX Kontext edits, and Kling / Wan / Veo 3 video via queue API."
            }
            Self::Antigravity => {
                "Runs the official agy CLI headless using its built-in Nano Banana image generator. Uses plan quota, never reads OAuth tokens."
            }
            Self::Codex => {
                "Runs the official codex CLI headless using its built-in GPT Image tool. Uses your ChatGPT Plus/Pro quota, never reads OAuth tokens."
            }
        }
    }
}

/// A fully-qualified model selection (`provider:model`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRef {
    pub provider: MediaProviderId,
    pub model: String,
}

impl ModelRef {
    pub fn new(provider: MediaProviderId, model: impl Into<String>) -> Self {
        Self {
            provider,
            model: model.into().trim().to_string(),
        }
    }

    pub fn to_spec(&self) -> String {
        format!("{}:{}", self.provider.id(), self.model)
    }

    /// Parses `"provider:model"` or falls back to an optional default provider.
    pub fn parse(raw: &str, default_provider: Option<MediaProviderId>) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some((prefix, rest)) = trimmed.split_once(':') {
            if let Some(provider) = MediaProviderId::from_str_id(prefix) {
                let model = rest.trim();
                if !model.is_empty() {
                    return Some(Self::new(provider, model));
                }
                return Some(Self::new(provider, default_model_for_provider(provider)));
            }
        }
        if let Some(provider) = MediaProviderId::from_str_id(trimmed) {
            return Some(Self::new(provider, default_model_for_provider(provider)));
        }
        if let Some(provider) = default_provider {
            return Some(Self::new(provider, trimmed));
        }
        // Infer provider from well-known prefixes when caller omitted `provider:`.
        if trimmed.starts_with("fal-ai/") {
            return Some(Self::new(MediaProviderId::Fal, trimmed));
        }
        if trimmed.contains('/') {
            return Some(Self::new(MediaProviderId::Openrouter, trimmed));
        }
        if trimmed.starts_with("gemini-") || trimmed.starts_with("veo-") {
            return Some(Self::new(MediaProviderId::Gemini, trimmed));
        }
        None
    }
}

fn default_model_for_provider(provider: MediaProviderId) -> &'static str {
    match provider {
        MediaProviderId::Antigravity => "nano-banana",
        MediaProviderId::Codex => "gpt-image",
        MediaProviderId::Gemini => "gemini-3.1-flash-image-preview",
        MediaProviderId::Openrouter => "google/gemini-3.1-flash-image-preview",
        MediaProviderId::Fal => "fal-ai/flux/schnell",
    }
}

/// Primary + secondary fallback models for one media kind.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KindModelChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary: Option<ModelRef>,
}

/// Main-computer Media Gen configuration (`<root_dir>/media/config.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaConfig {
    #[serde(default)]
    pub image: KindModelChoice,
    #[serde(default)]
    pub edit: KindModelChoice,
    #[serde(default)]
    pub video: KindModelChoice,
    /// When true (default), `ghostex media video` without an explicit `--model` asks the user to
    /// choose from available OpenRouter / fal.ai / Google AI Studio video models with prices.
    #[serde(default = "default_true")]
    pub video_ask_before_pick: bool,
    #[serde(default = "default_true")]
    pub antigravity_enabled: bool,
    #[serde(default = "default_true")]
    pub codex_enabled: bool,
    /// Agents ask before one that costs more than this (default $0.25).
    #[serde(default = "default_confirm_above_usd")]
    pub confirm_above_usd: f64,
    /// Once this is spent in a day, agents ask before each paid one (default $5).
    #[serde(default = "default_daily_cap_usd")]
    pub daily_cap_usd: f64,
    /// Optional custom save directory on the main computer (defaults to `<root>/media/files`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_confirm_above_usd() -> f64 {
    0.25
}

fn default_daily_cap_usd() -> f64 {
    5.0
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            image: KindModelChoice::default(),
            edit: KindModelChoice::default(),
            video: KindModelChoice::default(),
            video_ask_before_pick: true,
            antigravity_enabled: true,
            codex_enabled: true,
            confirm_above_usd: default_confirm_above_usd(),
            daily_cap_usd: default_daily_cap_usd(),
            output_dir: None,
        }
    }
}

impl MediaConfig {
    pub fn choice(&self, kind: MediaKind) -> &KindModelChoice {
        match kind {
            MediaKind::Image => &self.image,
            MediaKind::Edit => &self.edit,
            MediaKind::Video => &self.video,
        }
    }

    pub fn choice_mut(&mut self, kind: MediaKind) -> &mut KindModelChoice {
        match kind {
            MediaKind::Image => &mut self.image,
            MediaKind::Edit => &mut self.edit,
            MediaKind::Video => &mut self.video,
        }
    }

    pub fn worker_enabled(&self, provider: MediaProviderId) -> bool {
        match provider {
            MediaProviderId::Antigravity => self.antigravity_enabled,
            MediaProviderId::Codex => self.codex_enabled,
            _ => true,
        }
    }
}

/// One model row in the catalog (curated or fetched live from OpenRouter).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub provider: MediaProviderId,
    pub id: String,
    pub spec: String,
    pub label: String,
    pub kinds: Vec<MediaKind>,
    pub quality_tier: String,
    pub price_label: String,
    pub included_in_plan: bool,
    /// Estimated cost per image/edit (0.0 for plan-included workers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub est_cost_usd: Option<f64>,
    /// Estimated cost per second of video (for `Video` models).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub est_cost_per_sec_usd: Option<f64>,
    pub notes: String,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub live: bool,
}

impl CatalogModel {
    /// The tier of a model that was typed in and is in no list.
    pub const NOT_IN_CATALOG: &'static str = "Custom model";

    /// Nobody told Ghostex what it costs: its price here is a guess.
    pub fn price_is_a_guess(&self) -> bool {
        !self.included_in_plan && self.quality_tier == Self::NOT_IN_CATALOG
    }

    /// The model's own name: "Nano Banana 3" of the label "Nano Banana 3 (OpenRouter)".
    pub fn name(&self) -> &str {
        let label = self.label.trim();
        match label.rsplit_once(" (") {
            Some((name, service)) if service.starts_with(self.provider.label()) => name,
            _ => label,
        }
    }

    /// Who makes it, as the user is told: a plan by its own name, else "Nano Banana 3 on
    /// OpenRouter".
    pub fn maker(&self) -> String {
        if self.included_in_plan {
            self.provider.label().to_string()
        } else {
            format!("{} on {}", self.name(), self.provider.label())
        }
    }

    /// Estimates cost in USD for a call of `kind` with optional video `duration_secs` and `resolution`.
    pub fn estimate_cost_usd(
        &self,
        kind: MediaKind,
        duration_secs: Option<u32>,
        resolution: Option<&str>,
    ) -> f64 {
        if self.included_in_plan {
            return 0.0;
        }
        match kind {
            MediaKind::Video => {
                let secs = duration_secs.unwrap_or(5).max(1) as f64;
                let base_per_sec = self.est_cost_per_sec_usd.unwrap_or(0.10);
                let res_mult = match resolution.map(|r| r.trim().to_ascii_lowercase()).as_deref() {
                    Some("1080p") => 1.35,
                    Some("480p") => 0.75,
                    _ => 1.0,
                };
                ((base_per_sec * secs * res_mult) * 100.0).round() / 100.0
            }
            MediaKind::Image | MediaKind::Edit => self.est_cost_usd.unwrap_or(0.04),
        }
    }
}

/// One saved generation in the main computer's SQLite gallery.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaGeneration {
    pub id: String,
    pub kind: MediaKind,
    pub prompt: String,
    pub provider: MediaProviderId,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<String>,
    /// `completed` | `failed`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub has_thumb: bool,
    #[serde(default)]
    pub bytes_len: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    pub est_cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_cost_usd: Option<f64>,
    pub included_in_plan: bool,
    pub origin_computer: String,
    pub origin_server_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub created_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_ms: Option<u64>,
}

/// Incoming generation parameters from CLI, UI, or phone.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateInput {
    pub kind: Option<MediaKind>,
    pub prompt: String,
    /// Optional explicit `"provider:model"` or bare model ID.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional provider filter (`openrouter`, `gemini`, `fal`, `antigravity`, `codex`).
    #[serde(default)]
    pub provider: Option<String>,
    /// Optional size or aspect ratio (e.g. `"1024x1024"`, `"16:9"`, `"1:1"`).
    #[serde(default)]
    pub size: Option<String>,
    /// Optional video aspect ratio (`16:9`, `9:16`, `1:1`).
    #[serde(default)]
    pub aspect: Option<String>,
    /// Optional video duration in seconds (default 5).
    #[serde(default)]
    pub duration_secs: Option<u32>,
    /// Optional video resolution (`480p`, `720p`, `1080p`; default `720p`).
    #[serde(default)]
    pub resolution: Option<String>,
    /// Optional input image file paths (for `Edit` or image-to-video).
    #[serde(default)]
    pub input_images: Vec<String>,
    /// Inline base64 input images when forwarded from another computer or phone.
    #[serde(default)]
    pub input_images_base64: Vec<InlineImage>,
    /// Optional desired output path on the calling computer.
    #[serde(default)]
    pub out_path: Option<String>,
    /// Force interactive model picker card even if defaults exist.
    #[serde(default)]
    pub ask: bool,
    /// User already confirmed spend (e.g. from UI button or `--yes` in own terminal).
    #[serde(default)]
    pub spend_approved: bool,
    /// Calling session identity for interactive chat cards (when called by an agent).
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    /// Origin computer name & id (populated automatically by gxserver).
    #[serde(default)]
    pub origin_computer: Option<String>,
    #[serde(default)]
    pub origin_server_id: Option<String>,
}

/// "$0.04", "$5", or "under $0.01".
pub fn dollars(usd: f64) -> String {
    let cents = (usd * 100.0).round();
    if usd > 0.0 && cents < 1.0 {
        "under $0.01".to_string()
    } else if cents % 100.0 == 0.0 {
        format!("${:.0}", cents / 100.0)
    } else {
        format!("${:.2}", cents / 100.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineImage {
    pub mime_type: String,
    pub data_base64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}
