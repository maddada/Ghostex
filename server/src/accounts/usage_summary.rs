//! The Usage window's numbers for this computer: every Claude and Codex usage record of the last 90
//! days, added up per hour or day, agent and model, with tokens by type and the cost at API prices
//! (usage_prices.rs). The desktop asks each connected computer and adds their answers together.
//!
//! CDXC:AgentProviders 2026-12-03 DECISION:
//! User (Q5826 "window", with the note "See the one in [the other agent GUI] we need a button in
//! the rail to show same thing basically with all the features there"; Q5864, every part:
//! "core", "totals", "breakdown", "limits", "model details", "own prices", "keys"): a Usage window
//! of its own, fed from every computer. Each computer adds up its own records (earlier requirement:
//! "This needs to read my usage on all my machines for claude and codex"), so this answer carries
//! the buckets, not the records. Q5865 "same window": with CLIProxyAPI the same records are read,
//! since Claude and Codex still write them when they go through the hub.
//! SEE-ALSO: apps/desktop/src/app/usage_window/ (the window), history.rs (the walk and the parser
//! this shares; its 30-day calendar keeps its own cache).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};

use chrono::{FixedOffset, TimeZone, Utc};
use serde_json::{json, Map, Value};

use ghostex_find::scan::SessionScope;

use super::{
    history::{merge, transcript_files, update_file, CachedFile},
    history_parser::Entry,
    model::Provider,
    usage_prices,
};

/// How far back the window can look (its longest period).
const WINDOW_DAYS: i64 = 90;
/// A read older than this starts a new scan; the window's Refresh starts one at once.
const RESCAN_EVERY: Duration = Duration::from_secs(60);
/// How long one ask waits for a scan it started (or the first scan) before answering with what
/// there is, marked as still reading.
const WAIT_FOR_SCAN: Duration = Duration::from_secs(25);

#[derive(Default)]
pub(crate) struct UsageSummaryRuntime {
    scan: Mutex<Scan>,
    records: RwLock<Arc<Records>>,
}

#[derive(Default)]
struct Scan {
    running: bool,
    started: Option<Instant>,
    files: BTreeMap<(Provider, PathBuf), CachedFile>,
    scope: Option<SessionScope>,
}

#[derive(Default)]
struct Records {
    entries: Vec<(Provider, Entry)>,
    partial: bool,
    /// None until the first scan finished.
    scanned_at: Option<SystemTime>,
    generation: u64,
}

impl UsageSummaryRuntime {
    /// Starts a scan when none runs and the last is stale (or `force`); returns the generation the
    /// caller waits past, None when no scan was started.
    fn start_scan(self: &Arc<Self>, scope: SessionScope, force: bool) -> Option<u64> {
        let mut scan = self.scan.lock().unwrap_or_else(|e| e.into_inner());
        let scope_changed = scan.scope.as_ref() != Some(&scope);
        if scan.running {
            return None;
        }
        let due =
            force || scope_changed || scan.started.is_none_or(|t| t.elapsed() >= RESCAN_EVERY);
        if !due {
            return None;
        }
        scan.running = true;
        scan.started = Some(Instant::now());
        scan.scope = Some(scope.clone());
        let mut files = std::mem::take(&mut scan.files);
        let generation = self.current().generation;
        let runtime = Arc::clone(self);
        std::thread::spawn(move || {
            let today = Utc::now().date_naive();
            // A day's margin each way for the caller's time zone.
            let first = today - chrono::Duration::days(WINDOW_DAYS + 1);
            let oldest = (Utc::now() - chrono::Duration::days(WINDOW_DAYS + 2)).timestamp();
            let mut entries = Vec::new();
            let mut partial = false;
            for provider in [Provider::Claude, Provider::Codex] {
                let (found, walk_partial) = transcript_files(provider, &scope, first);
                partial |= walk_partial;
                files.retain(|(p, path), _| *p != provider || found.contains_key(path));
                let mut unique: HashMap<String, Entry> = HashMap::new();
                for (path, metadata) in found {
                    let cached = files.entry((provider, path.clone())).or_default();
                    if cached.size != metadata.len() || cached.modified != metadata.modified().ok()
                    {
                        if metadata.len() <= cached.size {
                            *cached = CachedFile::default();
                        }
                        if update_file(provider, &path, metadata.len(), cached).is_err() {
                            partial = true;
                        } else {
                            cached.size = metadata.len();
                            cached.modified = metadata.modified().ok();
                        }
                    }
                    partial |= cached.partial;
                    cached.entries.retain(|_, entry| entry.at >= oldest);
                    for entry in cached.entries.values() {
                        merge(&mut unique, entry.clone());
                    }
                }
                entries.extend(unique.into_values().map(|entry| (provider, entry)));
            }
            {
                let mut records = runtime.records.write().unwrap_or_else(|e| e.into_inner());
                *records = Arc::new(Records {
                    entries,
                    partial,
                    scanned_at: Some(SystemTime::now()),
                    generation: generation + 1,
                });
            }
            let mut scan = runtime.scan.lock().unwrap_or_else(|e| e.into_inner());
            scan.files = files;
            scan.running = false;
        });
        Some(generation)
    }

    fn current(&self) -> Arc<Records> {
        self.records
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn scanning(&self) -> bool {
        self.scan.lock().unwrap_or_else(|e| e.into_inner()).running
    }

    /// The answer to the window's ask (`usageSummary`): `days` (1, 7, 30 or 90), `utcOffsetMinutes`
    /// (the asking app's time zone, so every computer's buckets line up), `refresh`.
    pub fn summary(
        self: &Arc<Self>,
        paths: &crate::paths::GxserverPaths,
        scope: SessionScope,
        params: &Map<String, Value>,
    ) -> Value {
        let days = params
            .get("days")
            .and_then(Value::as_i64)
            .filter(|d| matches!(d, 1 | 7 | 30 | 90))
            .unwrap_or(30);
        let offset_minutes = params
            .get("utcOffsetMinutes")
            .and_then(Value::as_i64)
            .filter(|m| m.abs() <= 18 * 60)
            .unwrap_or_else(|| i64::from(chrono::Local::now().offset().local_minus_utc() / 60));
        let force = params.get("refresh").and_then(Value::as_bool) == Some(true);
        let started = self.start_scan(scope, force);
        let first_scan = self.current().scanned_at.is_none();
        if started.is_some() || first_scan {
            let since = started.unwrap_or(0);
            let deadline = Instant::now() + WAIT_FOR_SCAN;
            while Instant::now() < deadline {
                let records = self.current();
                if records.scanned_at.is_some() && (started.is_none() || records.generation > since)
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let records = self.current();
        let prices = usage_prices::book(paths, Duration::from_secs(15));
        let mut answer = aggregate(&records, &prices, days, offset_minutes);
        answer["status"] = json!(if records.scanned_at.is_none() {
            "scanning"
        } else if self.scanning() {
            "refreshing"
        } else if records.partial {
            "partial"
        } else {
            "ready"
        });
        answer["scannedAt"] = json!(records
            .scanned_at
            .map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339()));
        answer["prices"] = json!({
            "source": "LiteLLM",
            "updatedAt": prices.list_updated.map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339()),
            "own": prices.overrides_json(),
        });
        answer
    }
}

#[derive(Default)]
struct Row {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    cost_input: f64,
    cost_cache_read: f64,
    cost_cache_write: f64,
    cost_output: f64,
    savings: f64,
    unpriced: u64,
    records: u64,
}

fn aggregate(
    records: &Records,
    prices: &usage_prices::PriceBook,
    days: i64,
    offset_minutes: i64,
) -> Value {
    let zone = FixedOffset::east_opt((offset_minutes * 60) as i32)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC is a valid offset"));
    let now = Utc::now().with_timezone(&zone);
    let today = now.date_naive();
    let first_day = today - chrono::Duration::days(days - 1);
    let start = zone
        .from_local_datetime(&first_day.and_hms_opt(0, 0, 0).expect("midnight exists"))
        .single()
        .map(|t| t.timestamp())
        .unwrap_or(0);
    let hourly = days == 1;
    let buckets: Vec<String> = if hourly {
        (0..24).map(|h| format!("{today}T{h:02}")).collect()
    } else {
        (0..days)
            .map(|n| (first_day + chrono::Duration::days(n)).to_string())
            .collect()
    };
    let mut rows: BTreeMap<(String, Provider, String), Row> = BTreeMap::new();
    let mut sessions: BTreeMap<Provider, HashSet<&str>> = BTreeMap::new();
    let mut model_sessions: BTreeMap<(Provider, &str), HashSet<&str>> = BTreeMap::new();
    let mut price_cache: HashMap<&str, Option<usage_prices::Price>> = HashMap::new();
    for (provider, entry) in &records.entries {
        if entry.at < start || entry.at > now.timestamp() + 60 {
            continue;
        }
        let local = Utc
            .timestamp_opt(entry.at, 0)
            .single()
            .map(|t| t.with_timezone(&zone));
        let Some(local) = local else { continue };
        let bucket = if hourly {
            local.format("%Y-%m-%dT%H").to_string()
        } else {
            local.date_naive().to_string()
        };
        let model = if entry.model.is_empty() {
            "unknown"
        } else {
            entry.model.as_str()
        };
        sessions
            .entry(*provider)
            .or_default()
            .insert(entry.session.as_str());
        model_sessions
            .entry((*provider, model))
            .or_default()
            .insert(entry.session.as_str());
        let price = price_cache
            .entry(model)
            .or_insert_with(|| prices.price(model));
        let parts = entry.parts;
        let row = rows
            .entry((bucket, *provider, model.to_string()))
            .or_default();
        row.input += parts.input;
        row.cache_read += parts.cache_read;
        row.cache_write += parts.cache_write;
        row.output += parts.output;
        row.records += 1;
        match price {
            Some(price) => {
                let rates = price.for_prompt(parts.input + parts.cache_read + parts.cache_write);
                row.cost_input += parts.input as f64 * rates.input;
                row.cost_cache_read += parts.cache_read as f64 * rates.cache_read;
                row.cost_cache_write += parts.cache_write as f64 * rates.cache_write;
                row.cost_output += parts.output as f64 * rates.output;
                row.savings += parts.cache_read as f64 * (rates.input - rates.cache_read).max(0.0);
            }
            None => {
                row.unpriced += parts.input + parts.cache_read + parts.cache_write + parts.output;
            }
        }
    }
    let mut models_seen: BTreeMap<(Provider, String), ()> = BTreeMap::new();
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|((bucket, provider, model), row)| {
            models_seen.insert((provider, model.clone()), ());
            json!({
                "bucket": bucket,
                "provider": provider.id(),
                "model": model,
                "input": row.input,
                "cacheRead": row.cache_read,
                "cacheWrite": row.cache_write,
                "output": row.output,
                "costInput": row.cost_input,
                "costCacheRead": row.cost_cache_read,
                "costCacheWrite": row.cost_cache_write,
                "costOutput": row.cost_output,
                "savings": row.savings,
                "unpriced": row.unpriced,
                "records": row.records,
            })
        })
        .collect();
    let models: Vec<Value> = models_seen
        .keys()
        .map(|(provider, model)| {
            json!({
                "provider": provider.id(),
                "model": model,
                "sessions": model_sessions.get(&(*provider, model.as_str())).map_or(0, HashSet::len),
                "listPrice": prices.list_json(model),
                "priced": prices.price(model).is_some(),
            })
        })
        .collect();
    json!({
        "days": days,
        "resolution": if hourly { "hour" } else { "day" },
        "buckets": buckets,
        "rows": rows,
        "models": models,
        "sessions": {
            "claude": sessions.get(&Provider::Claude).map_or(0, HashSet::len),
            "codex": sessions.get(&Provider::Codex).map_or(0, HashSet::len),
        },
    })
}
