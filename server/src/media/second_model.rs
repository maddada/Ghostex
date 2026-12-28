//! When the first model can't make a picture, video or sound: whether the second one may step in by
//! itself, and what the user is told about its price.

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

use super::types::{about_dollars, dollars, CatalogModel, MediaConfig, MediaKind, ModelRef};

/// What one picture, video or sound may cost before the user is asked.
#[derive(Debug)]
pub(crate) struct Limits {
    pub(super) ask_above: f64,
    pub(super) a_day: f64,
    pub(super) spent_today: f64,
    /// What the paid ones that are being made right now may cost.
    pub(super) running: f64,
}

impl Limits {
    pub(super) fn of(config: &MediaConfig, spent_today: f64) -> Self {
        Self {
            ask_above: config.confirm_above_usd,
            a_day: config.daily_cap_usd,
            spent_today,
            running: 0.0,
        }
    }

    pub(super) fn over_today(&self, cost: f64) -> bool {
        self.spent_today + self.running + cost > self.a_day + 1e-6
    }

    /// Whether the user is asked first.
    ///
    /// CDXC:MediaGen 2026-12-28 DECISION: User, on the Media Gen page review, about a paid model stepping in when the one in a plan fails: "within my limits", which read "Yes, within my limits: Up to $0.25 it goes ahead, and you see what it cost. Above that, or once the day's limit is reached, the agent asks you first." So the second model is held to the same two limits as the first. Before this it ran without asking at any price.
    pub(super) fn needs_ok(&self, model: &CatalogModel, cost: f64) -> bool {
        !model.included_in_plan && (cost > self.ask_above + 1e-6 || self.over_today(cost))
    }

    /// [`Self::needs_ok`] for the model that steps in: a yes to the first one's price is no yes to
    /// this one, and one whose price is a guess can't be held to a limit, so the user is asked.
    pub(super) fn second_needs_ok(&self, model: &CatalogModel, cost: f64) -> bool {
        model.price_is_a_guess || self.needs_ok(model, cost)
    }

    /// "Nano Banana 3 on OpenRouter can, for about $0.04. You asked to be asked above $0.01."
    pub(super) fn offer(&self, second: &CatalogModel, cost: f64) -> String {
        if second.price_is_a_guess {
            format!(
                "{} can, but Ghostex doesn't know what it costs.",
                second.maker()
            )
        } else {
            format!(
                "{} can, for {}. {}",
                second.maker(),
                about_dollars(cost),
                self.reason(cost)
            )
        }
    }

    /// Why the user is asked, as one sentence.
    pub(super) fn reason(&self, cost: f64) -> String {
        if self.over_today(cost) {
            let running = if self.running > 1e-6 {
                format!(" and {} more is being made", dollars(self.running))
            } else {
                String::new()
            };
            format!(
                "You have spent {} today{running}, and your limit is {} a day.",
                dollars(self.spent_today),
                dollars(self.a_day)
            )
        } else {
            format!("You asked to be asked above {}.", dollars(self.ask_above))
        }
    }
}

/// The one that steps in when the first model can't make it.
pub(super) struct SecondModel {
    pub(super) model: ModelRef,
    pub(super) info: CatalogModel,
    pub(super) cost: f64,
    /// It is above the user's limits already, so it isn't started without their yes.
    pub(super) needs_ok: bool,
}

/// What the paid tries that are being made right now may cost.
static RUNNING_USD: Mutex<f64> = Mutex::new(0.0);

/// Counts one paid try until it is dropped, which is after its cost was saved.
pub(super) struct PaidTry(f64);

impl PaidTry {
    pub(super) fn start(model: &CatalogModel, cost: f64) -> Option<Self> {
        (!model.included_in_plan).then(|| {
            *RUNNING_USD.lock().unwrap_or_else(PoisonError::into_inner) += cost;
            Self(cost)
        })
    }

    /// The second model's try, or where the limits stand when the user has to be asked first.
    /// `spent_today` is read here, with the tries that are still running: pictures made at the
    /// same time can't pass the day's limit together.
    pub(super) fn start_second(
        model: &CatalogModel,
        cost: f64,
        config: &MediaConfig,
        spent_today: impl FnOnce() -> f64,
    ) -> Result<Option<Self>, Limits> {
        let mut running = RUNNING_USD.lock().unwrap_or_else(PoisonError::into_inner);
        let limits = Limits {
            running: running.max(0.0),
            ..Limits::of(config, spent_today())
        };
        if limits.second_needs_ok(model, cost) {
            return Err(limits);
        }
        if model.included_in_plan {
            return Ok(None);
        }
        *running += cost;
        Ok(Some(Self(cost)))
    }
}

impl Drop for PaidTry {
    fn drop(&mut self) {
        *RUNNING_USD.lock().unwrap_or_else(PoisonError::into_inner) -= self.0;
    }
}

/// Outside a chat nobody can press a button, so the caller hears the price. `ghostex media`
/// adds how to say yes.
pub(super) fn needs_yes(message: String) -> DomainStateError {
    DomainStateError {
        code: "spendApprovalRequired",
        message,
    }
}

/// `Some((title, detail))` when a paid model made it because the first one couldn't: "Picture
/// made for $0.04" and "Antigravity couldn't make it, so Nano Banana 3 on OpenRouter did. $1.24
/// of $5 spent today." `second` is the one that was meant to step in.
pub(super) fn stepped_in(
    first: &CatalogModel,
    second: Option<&CatalogModel>,
    result: &Value,
    kind: MediaKind,
) -> Option<(String, String)> {
    let item = &result["item"];
    if item["fallbackFrom"].as_str().is_none() || item["includedInPlan"].as_bool() == Some(true) {
        return None;
    }
    let cost = item["actualCostUsd"]
        .as_f64()
        .or_else(|| item["estCostUsd"].as_f64())?;
    let used: ModelRef = serde_json::from_value(serde_json::json!({
        "provider": item["provider"],
        "model": item["model"],
    }))
    .ok()?;
    let used = match second.filter(|second| second.spec == used.to_spec()) {
        Some(second) => second.clone(),
        None => super::catalog::lookup_or_synthesize(&used, kind),
    };
    let made = match kind {
        MediaKind::Image => "Picture made",
        MediaKind::Edit => "Picture edited",
        MediaKind::Video => "Video made",
        MediaKind::Audio => "Sound made",
    };
    let mut detail = format!(
        "{} couldn't make it, so {} did.",
        first.maker(),
        used.maker()
    );
    if let (Some(today), Some(limit)) = (
        result["todaySpendUsd"].as_f64(),
        result["dailyCapUsd"].as_f64(),
    ) {
        detail.push_str(&format!(
            " {} of {} spent today.",
            dollars(today),
            dollars(limit)
        ));
    }
    let price = paid(&used, item["actualCostUsd"].as_f64(), cost);
    Some((format!("{made} for {price}"), detail))
}

/// "$0.04", unless the service didn't say and the price in the list is only a guess.
pub(super) fn paid(model: &CatalogModel, told: Option<f64>, cost: f64) -> String {
    if model.price_is_a_guess && told.is_none() {
        "a price Ghostex doesn't know".to_string()
    } else {
        dollars(cost)
    }
}

/// Puts [`stepped_in`] in the chat that asked for the picture, once for each paid one.
pub(super) async fn tell_chat(
    state: &Arc<AppState>,
    project_id: String,
    session_id: String,
    title: String,
    detail: String,
) {
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
            return;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let _ = crate::session_needs_you::add_auto_status_note_with_extras(
            &state,
            &db,
            &repository,
            &project_id,
            &session_id,
            &title,
            &detail,
            "",
            "",
            "",
            // The next one at the same price is money too.
            crate::session_needs_you::StatusNoteExtras {
                allow_same_title: true,
                ..Default::default()
            },
        );
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model(spec: &str) -> CatalogModel {
        let model = ModelRef::parse(spec, None).expect("a known service");
        crate::media::catalog::lookup_or_synthesize(&model, MediaKind::Image)
    }

    /// Trying this for real costs money.
    #[test]
    fn a_paid_model_is_held_to_both_limits_and_a_plan_to_none() {
        let paid = model("openrouter:google/gemini-3.1-flash-image-preview");
        let plan = model("codex:gpt-image");
        let limits = |spent_today| Limits {
            ask_above: 0.25,
            a_day: 5.0,
            spent_today,
            running: 0.0,
        };
        assert!(!limits(1.2).needs_ok(&paid, 0.04));
        assert!(!limits(1.2).needs_ok(&paid, 0.25));
        assert!(limits(1.2).needs_ok(&paid, 0.26));
        assert!(!limits(4.96).needs_ok(&paid, 0.04));
        assert!(limits(4.97).needs_ok(&paid, 0.04));
        assert!(!limits(9.0).second_needs_ok(&plan, 0.0));
        assert!(!limits(1.2).second_needs_ok(&paid, 0.04));
        let typed = model("openrouter:someone/new-model");
        assert!(limits(0.0).second_needs_ok(&typed, 0.05));
    }

    /// Ten pictures at once can't be timed by hand.
    #[test]
    fn paid_tries_made_at_the_same_time_share_the_days_limit() {
        let paid = model("openrouter:google/gemini-3.1-flash-image-preview");
        let config = MediaConfig::default();
        let start = || PaidTry::start_second(&paid, 0.04, &config, || 4.9);
        let first = start().expect("4.94 is inside $5");
        let second = start().expect("4.98 is inside $5");
        assert!(start().is_err_and(|limits| (limits.running - 0.08).abs() < 1e-6));
        drop(first);
        let third = start().expect("one is done");
        drop((second, third));
    }

    #[test]
    fn a_paid_second_model_says_what_it_cost() {
        let first = model("antigravity:nano-banana");
        let made = |included: bool| {
            json!({
                "item": {
                    "provider": "openrouter", "model": "google/gemini-3.1-flash-image-preview",
                    "fallbackFrom": "antigravity:nano-banana (no answer)",
                    "estCostUsd": 0.04, "actualCostUsd": null, "includedInPlan": included,
                },
                "todaySpendUsd": 1.24, "dailyCapUsd": 5.0,
            })
        };
        assert_eq!(
            stepped_in(&first, None, &made(false), MediaKind::Image),
            Some((
                "Picture made for $0.04".to_string(),
                "Antigravity couldn't make it, so Nano Banana 3 on OpenRouter did. $1.24 of $5 spent today.".to_string(),
            ))
        );
        assert_eq!(
            stepped_in(&first, None, &made(true), MediaKind::Image),
            None
        );
    }
}
