//! What each box cost today and in the last seven days (`costs`), so an agent can answer the user who
//! asks. Nothing is collected for it: the services are asked with the saved key, and what they don't
//! say comes from the record Ghostex keeps of its own runs.
//!
//! CDXC:CloudBoxes 2026-12-25 DECISION:
//! User: "We might need to collect analytics about the boxes so agent can share with the user. Maybe
//! no need cuz agent has key And can get this info from their dashboards".

use std::collections::BTreeMap;

use ghostex_gx_cloud::{agent37, boat, instabox, prices};
use ghostex_gx_protocol::cloud_box::{CloudBoxState, CloudProviderId};
use serde_json::{json, Value};

use super::http::call;
use super::time::{iso_from_millis, parse_millis};
use super::{connect, runs, store};
use crate::server::AppState;

/// How many boxes are asked about at the same time.
const AT_ONCE: usize = 8;

/// Dollars and hours awake.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Used {
    pub usd: f64,
    pub hours: f64,
}

/// A box of the last seven days, as Ghostex knows it.
pub(super) struct Known {
    pub name: String,
    pub project: String,
    pub provider: CloudProviderId,
    pub provider_box_id: String,
    pub size: String,
    pub usd_per_hour: f64,
    pub created_ms: i64,
    pub deleted: bool,
    /// Today and the week by Ghostex's own record, for a box that has one.
    pub record: Option<[Used; 2]>,
}

/// Where a box's numbers are from.
#[derive(Clone, Copy, PartialEq)]
enum From {
    Service,
    /// The service's hours at the list price.
    Hours,
    Ghostex,
}

/// The boxes agents' sessions run in.
fn session_boxes(state: &AppState, week: i64) -> Vec<Known> {
    store::list_boxes(&state.paths)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|stored| {
            let row = stored.row;
            let deleted = row.state == CloudBoxState::Deleted;
            let millis = |iso: &Option<String>| iso.as_deref().and_then(parse_millis);
            let last = millis(&row.stopped_at).or(millis(&row.last_active_at));
            if deleted && last.is_none_or(|last| last < week) {
                return None;
            }
            Some(Known {
                name: row.name,
                project: row.project_key.rsplit('/').next()?.to_string(),
                provider: row.provider,
                provider_box_id: row.provider_box_id?,
                size: row.size.unwrap_or_default(),
                usd_per_hour: row.usd_per_hour.unwrap_or(0.0),
                created_ms: millis(&row.created_at).unwrap_or(0),
                deleted,
                record: None,
            })
        })
        .filter(|known| known.provider != CloudProviderId::Local)
        .collect()
}

/// What the service says one box used since then. Agent 37 says it for all at once ([`agent37_days`]).
fn asked(key: &str, known: &Known, since: i64) -> Option<(Used, From)> {
    let (id, since) = (&known.provider_box_id, iso_from_millis(since));
    match known.provider {
        CloudProviderId::Boat => call(boat::usage_since_request(key, id, &since), |answer| {
            boat::parse_usage_since(answer)
        })
        .ok()
        .map(|(usd, hours)| (Used { usd, hours }, From::Service)),
        CloudProviderId::Instabox => call(
            instabox::machine_usage_request(key, id, &since),
            instabox::parse_running_seconds,
        )
        .ok()
        .map(|seconds| {
            let used = Used {
                usd: prices::estimate_usd(seconds, known.usd_per_hour),
                hours: seconds as f64 / 3600.0,
            };
            (used, From::Hours)
        }),
        _ => None,
    }
}

/// The whole account's dollars of the last `days`, and each box's. This service counts in UTC days.
fn agent37_days(key: &str, days: i64) -> Option<(f64, BTreeMap<String, Used>)> {
    let now = chrono::Utc::now().date_naive();
    let from = now - chrono::Duration::days(days - 1);
    let request = agent37::usage_between(key, &from.to_string(), &now.to_string());
    let (total, boxes) = call(request, agent37::parse_usage_by_box).ok()?;
    let boxes = boxes
        .into_iter()
        .map(|(id, usd, hours)| (id, Used { usd, hours }))
        .collect();
    Some((total, boxes))
}

/// Blocking.
pub(super) fn read(state: &AppState) -> Value {
    let (today, week) = (runs::midnight_ms(0), runs::midnight_ms(-6));
    let mut known = runs::known_boxes(&state.paths, today, week);
    known.extend(session_boxes(state, week));
    let key = |provider| connect::provider_key(&state.paths, provider).ok();
    let keys: Vec<Option<String>> = known.iter().map(|known| key(&known.provider)).collect();
    let agent37 = key(&CloudProviderId::Agent37)
        .and_then(|key| Some([agent37_days(&key, 1)?, agent37_days(&key, 7)?]));

    let one = |known: &Known, key: &Option<String>| -> Option<([Used; 2], From)> {
        if known.provider == CloudProviderId::Agent37 {
            let [day, all] = agent37.as_ref()?;
            let all = all.1.get(&known.provider_box_id)?;
            let day = day.1.get(&known.provider_box_id).copied();
            return Some(([day.unwrap_or_default(), *all], From::Service));
        }
        let key = key.as_ref()?;
        let (all, from) = asked(key, known, week)?;
        // One made today used it all today.
        let day = if known.created_ms >= today {
            all
        } else {
            asked(key, known, today)?.0
        };
        Some(([day, all], from))
    };
    let pairs: Vec<(&Known, &Option<String>)> = known.iter().zip(&keys).collect();
    let mut answers = Vec::new();
    for some in pairs.chunks(AT_ONCE) {
        std::thread::scope(|scope| {
            let asked: Vec<_> = some
                .iter()
                .map(|(known, key)| scope.spawn(|| one(known, key)))
                .collect();
            answers.extend(asked.into_iter().map(|one| one.join().ok().flatten()));
        });
    }

    let mut sum = [0.0; 2];
    let mut agent37_known = [0.0; 2];
    let mut boxes = Vec::new();
    for (known, answer) in known.iter().zip(answers) {
        // A service can be behind (Agent 37 up to two hours): the record is ahead of it then.
        let record = known.record.map(|record| (record, From::Ghostex));
        let best = match (answer, record) {
            (Some(answer), Some(record)) if answer.0[1].usd == 0.0 => Some(record),
            (answer, record) => answer.or(record),
        };
        if let Some((used, from)) = best {
            for (at, used) in used.iter().enumerate() {
                sum[at] += used.usd;
                if known.provider == CloudProviderId::Agent37 && from == From::Service {
                    agent37_known[at] += used.usd;
                }
            }
        }
        boxes.push(json!({
            "name": known.name,
            "project": known.project,
            "provider": known.provider,
            "size": known.size,
            "deleted": known.deleted,
            "createdMs": known.created_ms,
            "todayUsd": best.map(|(used, _)| used[0].usd),
            "weekUsd": best.map(|(used, _)| used[1].usd),
            "weekHours": best.map(|(used, _)| used[1].hours),
            "from": best.map(|(_, from)| match from {
                From::Service => "service",
                From::Hours => "hours",
                From::Ghostex => "ghostex",
            }),
        }));
    }
    let others = agent37.as_ref().map(|[day, all]| {
        let [day, all] =
            [day.0 - agent37_known[0], all.0 - agent37_known[1]].map(|usd| usd.max(0.0));
        json!({ "provider": CloudProviderId::Agent37, "todayUsd": day, "weekUsd": all })
    });
    json!({
        "boxes": boxes,
        // What else that account paid for: boxes made without Ghostex, saved images, AI calls.
        "others": others.into_iter().collect::<Vec<_>>(),
        "todayUsd": sum[0],
        "weekUsd": sum[1],
    })
}
