//! What gxserver says about Media Gen (`/api/readMediaGen`, server/src/media/runner.rs
//! `local_read_state`), as the page reads it. A computer on an older Ghostex leaves some of it out.
use super::super::super::fields::dollars;
use ghostex_gx_protocol::media_sound::{SoundFacts, SoundType};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The rows of "Which model makes it", in the catalog's words.
pub(super) const KINDS: [(&str, &str); 4] = [
    ("image", "Pictures"),
    ("edit", "Edits"),
    ("video", "Videos"),
    ("audio", "Sounds"),
];

/// The groups of the paid sound models: each by the first kind of sound it makes.
pub(super) const SOUND_GROUPS: [(SoundType, &str); 3] = [
    (SoundType::Voice, "Voice"),
    (SoundType::Effect, "Sound effect"),
    (SoundType::Music, "Music"),
];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Snapshot {
    pub(super) config: Config,
    pub(super) providers: Vec<Service>,
    pub(super) models: Vec<Model>,
    pub(super) today_spend_usd: f64,
    pub(super) today_by_provider: BTreeMap<String, f64>,
    pub(super) month_by_provider: BTreeMap<String, f64>,
    /// `None` from an older Ghostex, which counts the tries that failed too (`total_count`).
    pub(super) made_count: Option<u64>,
    pub(super) total_count: u64,
    pub(super) effective_output_dir: String,
    pub(super) paused: bool,
    pub(super) media_main: Option<MainComputer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Config {
    image: Choice,
    edit: Choice,
    video: Choice,
    /// `None` from an older Ghostex, which makes no sound.
    audio: Option<Choice>,
    pub(super) video_ask_before_pick: bool,
    pub(super) confirm_above_usd: f64,
    pub(super) daily_cap_usd: f64,
    pub(super) output_dir: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Choice {
    primary: Option<ModelRef>,
    secondary: Option<ModelRef>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ModelRef {
    pub(super) provider: String,
    pub(super) model: String,
}

impl ModelRef {
    pub(super) fn spec(&self) -> String {
        format!("{}:{}", self.provider, self.model)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Service {
    pub(super) id: String,
    pub(super) label: String,
    /// `api` (the user's key) or `worker` (a plan's own CLI).
    pub(super) mode: String,
    /// A key is saved, or the plan's CLI is installed.
    pub(super) configured: bool,
    pub(super) ready: bool,
    pub(super) unreadable: bool,
    pub(super) enabled: bool,
    /// The 1Password address a key is read from.
    pub(super) reference: Option<String>,
    /// Whether the plan's CLI is signed in; `None` until it was asked, or when it can't say.
    pub(super) signed_in: Option<bool>,
}

impl Service {
    /// It can make something now.
    pub(super) fn works(&self) -> bool {
        self.ready && self.signed_in != Some(false)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Model {
    pub(super) provider: String,
    pub(super) spec: String,
    label: String,
    kinds: Vec<String>,
    included_in_plan: bool,
    est_cost_usd: Option<f64>,
    est_cost_per_sec_usd: Option<f64>,
    recommended: bool,
    /// From OpenRouter's own list, not one Ghostex knows.
    live: bool,
    sound: Option<SoundFacts>,
}

impl Model {
    pub(super) fn makes(&self, kind: &str) -> bool {
        self.kinds.iter().any(|known| known == kind)
    }

    /// "Nano Banana 3 · OpenRouter".
    pub(super) fn name(&self, service: &str) -> String {
        let name = match self.label.rsplit_once(" (") {
            Some((name, of)) if of.starts_with(service) => name,
            _ => self.label.as_str(),
        };
        format!("{name} · {service}")
    }

    pub(super) fn sound_group(&self) -> Option<&'static str> {
        let first = self.sound.as_ref()?.makes.first()?;
        SOUND_GROUPS
            .iter()
            .find(|(sound, _)| sound == first)
            .map(|(_, group)| *group)
    }

    /// "In your plan", "$0.04" or "$0.25 for 5 s". A voice is priced for one minute of speech.
    pub(super) fn price(&self, kind: &str) -> String {
        if self.included_in_plan {
            ghostex_i18n::tr("In your plan").to_string()
        } else if kind == "video" {
            five_seconds(self.est_cost_per_sec_usd)
                .map(|usd| price_for(usd, 5))
                .unwrap_or_default()
        } else if let Some(facts) = &self.sound {
            let Some(sound) = facts.makes.first().copied() else {
                return String::new();
            };
            let (usd, seconds) = if sound == SoundType::Voice {
                (
                    facts.estimate_usd(sound, &"a".repeat(MINUTE_OF_SPEECH), None),
                    60,
                )
            } else {
                let seconds = facts.seconds_for(sound, None).unwrap_or_default();
                (facts.estimate_usd(sound, "", None), seconds)
            };
            price_for(usd, seconds)
        } else {
            self.est_cost_usd.map(dollars).unwrap_or_default()
        }
    }
}

fn price_for(usd: f64, seconds: u32) -> String {
    ghostex_i18n::tr_args(
        "{price} for {seconds} s",
        &[("price", &dollars(usd)), ("seconds", &seconds.to_string())],
    )
}

/// The characters `spoken_seconds` counts as a minute.
const MINUTE_OF_SPEECH: usize = 720;

/// Five seconds of video, as gxserver counts them, in whole cents.
fn five_seconds(per_second: Option<f64>) -> Option<f64> {
    per_second.map(|usd| (usd * 500.0).round() / 100.0)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct MainComputer {
    pub(super) server_id: String,
    pub(super) name: String,
    pub(super) this_computer: bool,
    pub(super) pick: String,
    /// `here`, `there`, `paused` (it can't be reached) or `older` (its Ghostex has no Media Gen).
    pub(super) state: String,
    pub(super) sync_main: Option<ComputerChoice>,
    pub(super) choices: Vec<ComputerChoice>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ComputerChoice {
    pub(super) server_id: String,
    pub(super) name: String,
    pub(super) this_computer: bool,
    pub(super) connected: bool,
}

static NO_CHOICE: Choice = Choice {
    primary: None,
    secondary: None,
};

/// What is known of the page before its first answer.
pub(super) struct Likely {
    /// Nothing is set up: the page shows what to start with.
    pub(super) start: bool,
    /// How many services have a key.
    pub(super) keys: usize,
    /// There is another computer that could keep everything.
    pub(super) other_computers: bool,
}

impl Snapshot {
    /// A page like most: only for the size of its skeletons, never shown.
    pub(super) fn likely(known: Likely) -> Self {
        let keys = if known.start { 0 } else { known.keys };
        let service = |id: &str, mode: &str, configured: bool| Service {
            id: id.to_string(),
            mode: mode.to_string(),
            configured,
            enabled: true,
            ..Service::default()
        };
        let models = ["openrouter", "fal", "gemini"].into_iter().map(|id| Model {
            provider: id.to_string(),
            kinds: vec!["image".to_string(), "video".to_string()],
            recommended: true,
            est_cost_usd: Some(0.04),
            est_cost_per_sec_usd: Some(0.05),
            ..Model::default()
        });
        Self {
            config: Config {
                audio: Some(Choice::default()),
                daily_cap_usd: 5.0,
                confirm_above_usd: 0.25,
                ..Config::default()
            },
            providers: vec![
                service("openrouter", "api", keys > 0),
                service("fal", "api", keys > 1),
                service("gemini", "api", keys > 2),
                service("antigravity", "worker", !known.start),
                service("codex", "worker", !known.start),
            ],
            models: models.collect(),
            total_count: if known.start { 0 } else { 48 },
            effective_output_dir: "/home/name/.ghostex/media/files".to_string(),
            media_main: known.other_computers.then(|| MainComputer {
                choices: vec![ComputerChoice::default(); 2],
                ..MainComputer::default()
            }),
            ..Self::default()
        }
    }

    pub(super) fn has_sound(&self) -> bool {
        self.config.audio.is_some()
    }

    pub(super) fn service(&self, id: &str) -> Option<&Service> {
        self.providers.iter().find(|service| service.id == id)
    }

    fn choice(&self, kind: &str) -> &Choice {
        match kind {
            "edit" => &self.config.edit,
            "video" => &self.config.video,
            "audio" => self.config.audio.as_ref().unwrap_or(&NO_CHOICE),
            _ => &self.config.image,
        }
    }

    /// The model that comes first, `None` while the user is asked instead.
    pub(super) fn first(&self, kind: &str) -> Option<&ModelRef> {
        self.choice(kind)
            .primary
            .as_ref()
            .filter(|_| kind != "video" || !self.config.video_ask_before_pick)
    }

    pub(super) fn second(&self, kind: &str) -> Option<&ModelRef> {
        self.choice(kind).secondary.as_ref()
    }

    pub(super) fn made(&self) -> u64 {
        self.made_count.unwrap_or(self.total_count)
    }

    fn plans(&self) -> impl Iterator<Item = &Service> {
        self.providers
            .iter()
            .filter(|service| service.mode == "worker")
    }

    /// Nothing can make a picture yet and nothing was ever set up here: the page shows what to
    /// start with instead.
    pub(super) fn first_visit(&self) -> bool {
        self.untouched()
            && self
                .plans()
                .all(|plan| !plan.configured || plan.signed_in == Some(false))
    }

    /// [`Self::first_visit`] as the first answer after a start says it: whether the plans are signed
    /// in is asked later.
    pub(super) fn starts_empty(&self) -> bool {
        self.untouched() && self.plans().all(|plan| !plan.configured)
    }

    /// How many services have a key that works.
    pub(super) fn keys(&self) -> usize {
        self.providers
            .iter()
            .filter(|service| service.mode == "api" && service.configured)
            .count()
    }

    /// The computers to choose from; `None` while there is only this one.
    pub(super) fn computers(&self) -> Option<&MainComputer> {
        self.media_main
            .as_ref()
            .filter(|main| main.choices.len() > 1 || !main.this_computer)
    }

    /// Puts a change that is being saved in place (`/api/setMediaGenConfig`'s words).
    pub(super) fn change(&mut self, patch: &serde_json::Value) {
        let usd = |key: &str| patch[key].as_f64();
        let config = &mut self.config;
        config.daily_cap_usd = usd("dailyCapUsd").unwrap_or(config.daily_cap_usd);
        config.confirm_above_usd = usd("confirmAboveUsd").unwrap_or(config.confirm_above_usd);
        if let Some(ask) = patch["videoAskBeforePick"].as_bool() {
            config.video_ask_before_pick = ask;
        }
        let choice = match patch["kind"].as_str() {
            Some("image") => Some(&mut config.image),
            Some("edit") => Some(&mut config.edit),
            Some("video") => Some(&mut config.video),
            Some("audio") => config.audio.as_mut(),
            _ => None,
        };
        if let Some(choice) = choice {
            for (key, model) in [
                ("primary", &mut choice.primary),
                ("secondary", &mut choice.secondary),
            ] {
                if let Some(spec) = patch.get(key) {
                    *model = (spec.as_str()).and_then(|spec| spec.split_once(':')).map(
                        |(provider, model)| ModelRef {
                            provider: provider.to_string(),
                            model: model.to_string(),
                        },
                    );
                }
            }
        }
        for service in &mut self.providers {
            if let Some(on) = patch[format!("{}Enabled", service.id)].as_bool() {
                service.enabled = on;
            }
        }
    }

    fn untouched(&self) -> bool {
        self.made() == 0
            && KINDS
                .iter()
                .all(|(kind, _)| self.choice(kind).primary.is_none())
            && self.providers.iter().all(|service| {
                if service.mode == "worker" {
                    service.enabled
                } else {
                    !service.configured && !service.unreadable
                }
            })
    }

    pub(super) fn limit_reached(&self) -> bool {
        self.today_spend_usd > 0.0 && self.today_spend_usd + 0.005 >= self.config.daily_cap_usd
    }

    /// What a service asks for a picture and for 5 seconds of video: its recommended picture
    /// model, and its cheapest video model.
    pub(super) fn prices(&self, service: &str) -> Option<(f64, f64)> {
        let known = || {
            self.models
                .iter()
                .filter(|model| model.provider == service && !model.live)
        };
        let picture = known()
            .filter(|model| model.makes("image") && model.recommended)
            .find_map(|model| model.est_cost_usd)?;
        let video = known()
            .filter(|model| model.makes("video"))
            .filter_map(|model| five_seconds(model.est_cost_per_sec_usd))
            .min_by(f64::total_cmp)?;
        Some((picture, video))
    }

    /// "Studio PC", or "this computer".
    pub(super) fn keeper(&self) -> String {
        match &self.media_main {
            Some(main) if !main.this_computer && main.state != "older" => main.name.clone(),
            _ => ghostex_i18n::tr("this computer").to_string(),
        }
    }

    /// Another computer keeps the keys, and its plans are used.
    pub(super) fn kept_elsewhere(&self) -> Option<&MainComputer> {
        self.media_main
            .as_ref()
            .filter(|main| !main.this_computer && main.state != "older")
    }
}
