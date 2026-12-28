//! What gxserver says about Media Gen (`/api/readMediaGen`, server/src/media/runner.rs
//! `local_read_state`), as the page reads it. A computer on an older Ghostex leaves some of it out.
use super::super::super::fields::dollars;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The three rows of "Which model makes it", in the catalog's words.
pub(super) const KINDS: [(&str, &str); 3] = [
    ("image", "Pictures"),
    ("edit", "Edits"),
    ("video", "Videos"),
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

    /// "In your plan", "$0.04" or "$0.25 for 5 s".
    pub(super) fn price(&self, kind: &str) -> String {
        if self.included_in_plan {
            ghostex_i18n::tr("In your plan").to_string()
        } else if kind == "video" {
            five_seconds(self.est_cost_per_sec_usd)
                .map(|usd| format!("{} for 5 s", dollars(usd)))
                .unwrap_or_default()
        } else {
            self.est_cost_usd.map(dollars).unwrap_or_default()
        }
    }
}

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

impl Snapshot {
    pub(super) fn service(&self, id: &str) -> Option<&Service> {
        self.providers.iter().find(|service| service.id == id)
    }

    fn choice(&self, kind: &str) -> &Choice {
        match kind {
            "edit" => &self.config.edit,
            "video" => &self.config.video,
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

    /// Only what a plan says about its sign-in decides whether this is a first visit.
    pub(super) fn waits_for_sign_in(&self) -> bool {
        self.untouched()
            && !self.first_visit()
            && (self.plans()).any(|plan| plan.configured && plan.signed_in.is_none())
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
