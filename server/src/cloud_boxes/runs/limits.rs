//! The daily limit of the boxes commands run on, and what they cost today.
//!
//! CDXC:CloudBoxes 2026-12-25 DECISION:
//! User: "Make it 20 by default and allow agent to show me a ping to change it if needed if i accept
//! it raises". A number they set themselves stays. Yes on the card counts for that day; "Keep from now
//! on" beside it changes the limit for good. Only their click in the app or on their phone raises it
//! (`raise.rs`): the token file doesn't, since an agent's shell can read it.

use ghostex_gx_cloud::run_box::{awake_hours, cost_usd};
use serde::{Deserialize, Serialize};

use super::super::costs::{Known, Used};
use super::store::{self, now_ms, Answer};
use crate::paths::GxserverPaths;

/// The limit for every day.
const LIMIT: &str = "dailyLimitUsd";
/// [`Raised`], as JSON; empty when there is none.
const RAISED: &str = "raisedForDay";
const DEFAULT_LIMIT_USD: f64 = 20.0;
/// The highest limit there is.
pub(super) const MOST_USD: f64 = 1000.0;
/// No new box from this part of the limit on, so the ones that work can finish.
const NEW_BOX_PART: f64 = 0.85;
/// Everything stops here, a little before the limit: a box still costs while it goes to sleep.
const STOP_PART: f64 = 0.97;

/// A higher limit for one day.
#[derive(Serialize, Deserialize)]
struct Raised {
    /// On this computer's calendar.
    day: String,
    usd: f64,
}

/// The limit as it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Limit {
    /// For every day.
    pub kept: f64,
    /// Today's, when it was raised for today only.
    pub raised: Option<f64>,
}

impl Limit {
    pub(super) fn today(&self) -> f64 {
        self.raised.unwrap_or(self.kept)
    }

    pub(super) fn read(paths: &GxserverPaths) -> Self {
        let saved = |key| store::setting(paths, key).ok().flatten();
        let good = |usd: &f64| usd.is_finite() && (0.0..=MOST_USD).contains(usd);
        let kept = saved(LIMIT)
            .and_then(|text| text.parse::<f64>().ok())
            .filter(good)
            .unwrap_or(DEFAULT_LIMIT_USD);
        let raised = saved(RAISED)
            .and_then(|text| serde_json::from_str::<Raised>(&text).ok())
            .filter(|raised| raised.day == today() && good(&raised.usd) && raised.usd > kept)
            .map(|raised| raised.usd);
        Self { kept, raised }
    }

    fn save(paths: &GxserverPaths, kept: f64, raised: Option<f64>) -> Answer<()> {
        let raised = match raised.filter(|usd| *usd > kept) {
            Some(usd) => {
                serde_json::to_string(&Raised { day: today(), usd }).map_err(|e| e.to_string())?
            }
            None => String::new(),
        };
        // A raise for today that can't be saved must not leave the lasting one changed alone.
        store::save_setting(paths, RAISED, &raised)?;
        store::save_setting(paths, LIMIT, &kept.to_string())
    }
}

static CHANGES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn today() -> String {
    chrono::Local::now().date_naive().to_string()
}

pub(super) fn daily_limit(paths: &GxserverPaths) -> f64 {
    Limit::read(paths).today()
}

pub(super) fn is_amount(usd: f64) -> bool {
    usd.is_finite() && (0.0..=MOST_USD).contains(&usd)
}

/// Sets the limit. `owner`: the gate knows this is the owner's own click, so it may go up, and it is
/// for every day. Anyone else only lowers it, and lowering a day's higher limit never touches the
/// lasting one, or two calls would turn a yes for today into one for good.
pub(super) fn set_daily_limit(paths: &GxserverPaths, usd: f64, owner: bool) -> Answer<()> {
    if !is_amount(usd) {
        return Err(format!(
            "Give the daily limit in dollars, from 0 to {MOST_USD:.0}."
        ));
    }
    let _one = CHANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Limit::read(paths);
    if owner {
        return Limit::save(paths, usd, None);
    }
    if usd > now.today() {
        return Err(format!(
            "The daily limit is ${:.2} now. Asking for more: `ghostex cloud limit {usd} --why \"<reason>\"`.",
            now.today()
        ));
    }
    if usd >= now.kept {
        Limit::save(paths, now.kept, Some(usd))
    } else {
        Limit::save(paths, usd, None)
    }
}

/// The owner said yes to `usd`: for today, or for good with `keep`. Never lowers what they set
/// while the card waited.
pub(super) fn raise(paths: &GxserverPaths, usd: f64, keep: bool) -> Answer<()> {
    if !is_amount(usd) {
        return Err("The limit asked for isn't an amount.".to_string());
    }
    let _one = CHANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Limit::read(paths);
    if keep {
        Limit::save(paths, now.kept.max(usd), now.raised)
    } else {
        Limit::save(paths, now.kept, Some(now.today().max(usd)))
    }
}

/// Midnight on this computer, in ms.
pub(super) fn today_ms() -> i64 {
    midnight_ms(0)
}

/// The midnight `days` after today's.
pub(in crate::cloud_boxes) fn midnight_ms(days: i64) -> i64 {
    let now = chrono::Local::now();
    (now.date_naive() + chrono::Duration::days(days))
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| midnight.and_local_timezone(chrono::Local).earliest())
        .map_or(now.timestamp_millis(), |midnight| {
            midnight.timestamp_millis()
        })
}

/// What a box cost since `since`, by Ghostex's own record of when it was in use.
pub(super) fn box_cost(row: &store::RunBox, since: i64, now: i64) -> f64 {
    cost_usd(
        &row.size,
        row.created_ms,
        row.deleted_ms,
        &uses(row, now),
        since,
        now,
    )
}

/// The boxes of the last days with what they cost since `today` and `week`.
pub(in crate::cloud_boxes) fn known_boxes(
    paths: &GxserverPaths,
    today: i64,
    week: i64,
) -> Vec<Known> {
    let now = now_ms();
    store::boxes(paths, week)
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            let used = [today, week].map(|since| Used {
                usd: box_cost(&row, since, now),
                hours: awake_hours(row.deleted_ms, &uses(&row, now), since, now),
            });
            Known {
                name: row.name,
                project: row.project_name,
                provider: row.provider,
                provider_box_id: row.provider_box_id,
                size: row.size.label(),
                usd_per_hour: row.size.usd_per_hour,
                created_ms: row.created_ms,
                deleted: row.deleted_ms.is_some(),
                record: Some(used),
            }
        })
        .collect()
}

/// When the box was in use, with the time it stays awake that the service didn't hear the end of.
pub(super) fn uses(row: &store::RunBox, now: i64) -> Vec<ghostex_gx_cloud::run_box::Span> {
    let mut uses = row.uses.clone();
    // The service didn't hear yet that the command ended, so the box is still awake.
    if let Some((_, Some(until))) = uses.last_mut() {
        *until = row.awake_until_ms.min(now).max(*until);
    }
    uses
}

pub(super) fn spent_today(paths: &GxserverPaths) -> Answer<f64> {
    let (since, now) = (today_ms(), now_ms());
    Ok(store::boxes(paths, since)?
        .iter()
        .map(|row| box_cost(row, since, now))
        .fold(0.0, |total, cost| total + cost))
}

/// Whether a command may start now, on a box that has to be made when `new_box`.
pub(super) fn check(paths: &GxserverPaths, new_box: bool) -> Answer<()> {
    let (limit, spent) = (daily_limit(paths), spent_today(paths)?);
    let part = if new_box { NEW_BOX_PART } else { STOP_PART };
    if spent < limit * part {
        return Ok(());
    }
    Err(format!(
        "Today's cloud boxes cost ${spent:.2} of the ${limit:.2} daily limit, so {}. It starts again at midnight. If the work can't wait or run here, ask the user for more: `ghostex cloud limit <dollars> --why \"<reason>\"`.",
        if new_box {
            "no new box starts"
        } else {
            "nothing more runs on them"
        }
    ))
}

pub(super) fn reached(paths: &GxserverPaths) -> bool {
    spent_today(paths).is_ok_and(|spent| spent >= daily_limit(paths) * STOP_PART)
}
