//! The daily limit of the boxes commands run on, and what they cost today.

use ghostex_gx_cloud::run_box::cost_usd;

use super::store::{self, now_ms, Answer};
use crate::paths::GxserverPaths;

const LIMIT: &str = "dailyLimitUsd";
/// Low on purpose: one box working all day costs less.
const DEFAULT_LIMIT_USD: f64 = 5.0;
/// No new box from this part of the limit on, so the ones that work can finish.
const NEW_BOX_PART: f64 = 0.85;
/// Everything stops here, a little before the limit: a box still costs while it goes to sleep.
const STOP_PART: f64 = 0.97;

pub(super) fn daily_limit(paths: &GxserverPaths) -> f64 {
    store::setting(paths, LIMIT)
        .ok()
        .flatten()
        .and_then(|text| text.parse::<f64>().ok())
        .filter(|usd| usd.is_finite() && *usd >= 0.0)
        .unwrap_or(DEFAULT_LIMIT_USD)
}

/// `raise`: the owner was asked for a higher one (`project::approval_for`).
pub(super) fn set_daily_limit(paths: &GxserverPaths, usd: f64, raise: bool) -> Answer<()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !usd.is_finite() || !(0.0..=1000.0).contains(&usd) {
        return Err("Give the daily limit in dollars, from 0 to 1000.".to_string());
    }
    let now = daily_limit(paths);
    if usd > now && !raise {
        return Err(format!("The daily limit is ${now:.2} now. Raising it asks the user: `ghostex cloud limit {usd}`."));
    }
    store::save_setting(paths, LIMIT, &usd.to_string())
}

/// Midnight on this computer, in ms.
pub(super) fn today_ms() -> i64 {
    let now = chrono::Local::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| midnight.and_local_timezone(chrono::Local).earliest())
        .map_or(now.timestamp_millis(), |midnight| {
            midnight.timestamp_millis()
        })
}

pub(super) fn spent_today(paths: &GxserverPaths) -> Answer<f64> {
    let (since, now) = (today_ms(), now_ms());
    Ok(store::boxes(paths, since)?
        .iter()
        .map(|row| {
            let mut uses = row.uses.clone();
            // The service didn't hear yet that the command ended, so the box is still awake.
            if let Some((_, Some(until))) = uses.last_mut() {
                *until = row.awake_until_ms.min(now).max(*until);
            }
            cost_usd(&row.size, row.created_ms, row.deleted_ms, &uses, since, now)
        })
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
        "Today's cloud boxes cost ${spent:.2} of the ${limit:.2} daily limit, so {}. It starts again at midnight. The user can raise it: `ghostex cloud limit <dollars>`.",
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
