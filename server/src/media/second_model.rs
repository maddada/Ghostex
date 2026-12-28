//! When the first model can't make a picture, video or sound: whether the second one may step in by
//! itself, and what the user is told about its price.

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{json, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::server::AppState;

use super::providers::Failure;
use super::store;
use super::types::{about_dollars, dollars, CatalogModel, MediaConfig, MediaKind, ModelRef};

/// What one picture, video or sound may cost before the user is asked.
#[derive(Debug)]
pub(crate) struct Limits {
    pub(super) ask_above: f64,
    pub(super) a_day: f64,
    /// `None` when it can't be read: then every paid one is asked about.
    pub(super) spent_today: Option<f64>,
    /// What the paid ones that are being made right now may cost.
    pub(super) running: f64,
}

impl Limits {
    pub(super) fn of(config: &MediaConfig, spent_today: Option<f64>) -> Self {
        Self {
            ask_above: config.confirm_above_usd,
            a_day: config.daily_cap_usd,
            spent_today,
            running: 0.0,
        }
    }

    pub(super) fn over_today(&self, cost: f64) -> bool {
        self.spent_today
            .is_none_or(|spent| spent + self.running + cost > self.a_day + 1e-6)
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
        let Some(spent_today) = self.spent_today else {
            return "Ghostex can't read what was spent today, so it asks before each paid one."
                .to_string();
        };
        if self.over_today(cost) {
            let running = if self.running > 1e-6 {
                format!(" and {} more is being made", dollars(self.running))
            } else {
                String::new()
            };
            format!(
                "You have spent {} today{running}, and your limit is {} a day.",
                dollars(spent_today),
                dollars(self.a_day)
            )
        } else {
            format!("You asked to be asked above {}.", dollars(self.ask_above))
        }
    }

    /// The answer of the computer that makes it, for the one that can ask the user: the first model
    /// said `why`, and the second one waits for their yes.
    pub(super) fn ask_first(&self, why: &str) -> Value {
        let mut answer = spent_answer(self.spent_today);
        answer["modelFailed"] = json!(why);
        answer["runningUsd"] = json!(self.running);
        answer
    }
}

/// Today's spending in an answer. Pages expect a number, so not knowing it is said beside it.
pub(super) fn spent_answer(spent_today: Option<f64>) -> Value {
    let mut answer = json!({ "todaySpendUsd": spent_today.unwrap_or(0.0) });
    if spent_today.is_none() {
        answer["spendUnknown"] = json!(true);
    }
    answer
}

/// Reads [`spent_answer`] back.
pub(super) fn spent_in(answer: &Value) -> Option<f64> {
    if answer["spendUnknown"].as_bool() == Some(true) {
        return None;
    }
    Some(answer["todaySpendUsd"].as_f64().unwrap_or(0.0))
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
#[derive(Debug)]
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
        spent_today: impl FnOnce() -> Option<f64>,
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

/// Counts money that is gone though there is nothing to show for it. Where it can't be written down,
/// `paid_try` keeps counting until gxserver ends.
pub(super) fn count_spent(
    paths: &GxserverPaths,
    paid_try: Option<PaidTry>,
    model: &CatalogModel,
    cost: f64,
) {
    // An id of its own: noted under the item's, the next one with that id would replace it.
    let id = format!("lost-{}", uuid::Uuid::new_v4().simple());
    if store::note_spend(paths, &id, model.provider, cost).is_err() {
        std::mem::forget(paid_try);
    }
}

/// A try that failed: counts it when it may be paid for all the same, before anything else is
/// started, and gives back why it failed, with that said.
pub(super) fn count_failed(
    paths: &GxserverPaths,
    paid_try: Option<PaidTry>,
    model: &CatalogModel,
    cost: f64,
    failure: Failure,
) -> String {
    if !failure.maybe_paid || model.included_in_plan || cost <= 0.0 {
        return failure.why;
    }
    count_spent(paths, paid_try, model, cost);
    let stop = if failure.why.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    format!(
        "{}{stop} It may be charged all the same, so {} counts toward today.",
        failure.why,
        about_dollars(cost)
    )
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

    /// They share what is being made right now.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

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
            spent_today: Some(spent_today),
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
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let paid = model("openrouter:google/gemini-3.1-flash-image-preview");
        let config = MediaConfig::default();
        let start = || PaidTry::start_second(&paid, 0.04, &config, || Some(4.9));
        let first = start().expect("4.94 is inside $5");
        let second = start().expect("4.98 is inside $5");
        assert!(start().is_err_and(|limits| (limits.running - 0.08).abs() < 1e-6));
        drop(first);
        let third = start().expect("one is done");
        drop((second, third));
    }

    /// A lost answer can't be had on demand from a real service, and it would cost money.
    #[test]
    fn a_first_try_that_was_lost_counts_before_the_second_one_starts() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let config = MediaConfig::default();
        let first = model("fal:fal-ai/flux-pro/v1.1");
        let second = model("openrouter:google/gemini-3.1-flash-image-preview");
        // $4.50 of $5 is spent, and the first one costs $0.60.
        let after = |failure: Failure| {
            let home = tempfile::tempdir().expect("a folder");
            let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
            store::note_spend(&paths, "earlier", first.provider, 4.5).expect("noted");
            let running = PaidTry::start(&first, 0.6);
            let why = count_failed(&paths, running, &first, 0.6, failure);
            let start =
                PaidTry::start_second(&second, 0.04, &config, || store::today_spend(&paths));
            (why, start, store::today_spend(&paths))
        };

        let (why, start, spent) = after("It took too long.".to_string().into());
        let limits = start.expect_err("$5.10 is over the day's limit, so the user is asked");
        assert_eq!(limits.spent_today, Some(5.1));
        assert!(limits.running.abs() < 1e-6);
        assert_eq!(spent, Some(5.1));
        assert_eq!(
            why,
            "It took too long. It may be charged all the same, so about $0.60 counts toward today."
        );

        let (why, start, spent) = after(Failure::unpaid("No key."));
        assert!(start.is_ok_and(|paid_try| paid_try.is_some()));
        assert_eq!((why.as_str(), spent), ("No key.", Some(4.5)));
    }

    /// Two lost tries for one picture, and one that is deleted, are all still spent.
    #[test]
    fn lost_tries_never_replace_each_other() {
        let home = tempfile::tempdir().expect("a folder");
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        let paid = model("fal:fal-ai/flux-pro/v1.1");
        for _ in 0..2 {
            count_failed(&paths, None, &paid, 0.6, "Lost.".to_string().into());
        }
        assert_eq!(store::today_spend(&paths), Some(1.2));
        let plan = model("codex:gpt-image");
        count_failed(&paths, None, &plan, 0.6, "Lost.".to_string().into());
        assert_eq!(store::today_spend(&paths), Some(1.2));
    }

    /// A gallery that can't be read or written is not a day without spending.
    #[test]
    fn a_gallery_that_cant_be_read_means_asking() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let home = tempfile::tempdir().expect("a folder");
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        let paid = model("fal:fal-ai/flux-pro/v1.1");
        store::note_spend(&paths, "earlier", paid.provider, 1.0).expect("noted");
        store::break_gallery_for_test(&paths);
        assert_eq!(store::today_spend(&paths), None);
        let config = MediaConfig::default();
        let limits = PaidTry::start_second(&paid, 0.01, &config, || store::today_spend(&paths))
            .expect_err("asked");
        assert_eq!(spent_in(&limits.ask_first("Lost.")), None);
        assert_eq!(spent_in(&spent_answer(Some(1.0))), Some(1.0));

        // What can't be written down keeps counting as being made.
        let running = PaidTry::start(&paid, 0.6);
        count_failed(&paths, running, &paid, 0.6, "Lost.".to_string().into());
        let mut kept = RUNNING_USD.lock().unwrap_or_else(PoisonError::into_inner);
        assert!((*kept - 0.6).abs() < 1e-6);
        *kept = 0.0;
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
