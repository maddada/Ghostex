//! The Usage window's numbers for this computer: every usage record of the last 90 days of each
//! agent it reads (Claude, Codex, Antigravity, OpenCode, Grok Build, OpenClaude, Pi, OMP, Kimi
//! Code, Command Code, CodeBuddy, DeepSeek Harness, ZCode, Hermes, Empryo, Amp, Cursor, Copilot,
//! Goose and Mux; `agent_files`), added up per hour or day, agent and model, with tokens by type and the cost at API prices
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
//!
//! CDXC:AgentProviders 2026-12-04 WHY:
//! The phone shows the same Cost and Tokens (user, picking design A: "Limits | Cost | Tokens"
//! tabs on the phone), so the adding-up lives here, once: `totals` carries this computer's sums
//! per agent and per model, each with one sum per bucket, every sum split by token type with its
//! cost. Clients only add computers together (the desktop's data.rs, the phone's
//! src/usage/costSummary.ts); a computer whose answer has no `totals` (12.9.x) is shown as
//! "Update Ghostex on <computer>", never added up a second way. `rows` and `models` stay for the
//! 12.9 desktops and are left out when the client asks with `rows: false`. Antigravity
//! (history_antigravity.rs) is one more `provider` id, "antigravity", listed only on a computer that
//! has its records; clients that know only "claude" and "codex" (12.9, and the desktop and phone of
//! 2026-12-04) skip ids they do not know. Each `totals.agents` entry also carries the agent's
//! `name`, `color`, `colorLight` and `icon` (history_parser.rs `Source::colors`), so clients since
//! 2026-12-05 list whatever agents a computer sends without knowing them.
//! SEE-ALSO: apps/desktop/src/app/window/usage_window/ (the window), history.rs (the walk and the
//! parser this shares; its 30-day calendar keeps its own cache), the phone's
//! src/usage/costSummary.ts.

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
    history::{jsonl_files, merge, transcript_files, update_file, CachedFile},
    history_amp, history_antigravity, history_codebuddy, history_commandcode, history_copilot,
    history_cursor, history_dsh, history_empryo, history_goose, history_grok, history_hermes,
    history_kimi, history_mux, history_opencode,
    history_parser::{Entry, Source},
    history_pi, history_zcode,
    model::Provider,
    usage_prices,
};

/// Each agent's usage files on this computer that `scope` counts and that changed on or after
/// `first`, with whether some folder could not be read.
///
/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User, picking the research page's recommended set ("do the 6 u recommend"): Usage's Cost and
/// Tokens also count OpenCode, Grok Build, OpenClaude, Pi and OMP, on the computer and the phone.
/// Only files the agents keep on this computer are read (never a provider's server or quota
/// endpoint, never an agent program), and Cost stays Ghostex's API-price estimate for every
/// agent; an agent's own recorded cost counts only for a model with no price (usage_prices.rs).
/// User, 2026-12-05 (through the coordinator, part 2 of the same research order): also Kimi Code,
/// Command Code, CodeBuddy, DeepSeek Harness, ZCode, Hermes and Empryo, the same way, with the
/// colours the user approved (history_parser.rs `Source::colors`).
/// SEE-ALSO: history_opencode.rs, history_grok.rs, history_pi.rs, history_kimi.rs,
/// history_commandcode.rs, history_codebuddy.rs, history_dsh.rs, history_zcode.rs,
/// history_hermes.rs, history_empryo.rs.
fn agent_files(
    source: Source,
    scope: &SessionScope,
    first: chrono::NaiveDate,
) -> (BTreeMap<PathBuf, std::fs::Metadata>, bool) {
    match source {
        Source::Claude => transcript_files(Provider::Claude, scope, first),
        Source::Codex => transcript_files(Provider::Codex, scope, first),
        Source::Antigravity => history_antigravity::transcript_files(scope, first),
        Source::OpenCode => history_opencode::database_files(),
        Source::Grok => history_grok::usage_files(scope, first),
        // OpenClaude writes Claude's transcripts under its own folder (agent_hooks/resolution.rs).
        Source::OpenClaude => {
            let home = crate::resume_lookup::home_dir();
            jsonl_files(
                vec![home.join(".openclaude").join("projects")],
                false,
                scope,
                first,
            )
        }
        Source::Pi | Source::Omp => history_pi::session_files(source, scope, first),
        Source::Kimi => history_kimi::wire_files(scope, first),
        Source::CommandCode => history_commandcode::log_files(scope, first),
        Source::CodeBuddy => history_codebuddy::log_files(scope, first),
        Source::Dsh => history_dsh::session_logs(scope, first),
        Source::ZCode => history_zcode::database_files(),
        Source::Hermes => history_hermes::database_files(),
        Source::Empryo => history_empryo::ledger_files(scope, first),
        Source::Amp => history_amp::ledger_files(scope, first),
        Source::Cursor => history_cursor::database_files(),
        Source::Copilot => history_copilot::session_files(scope, first),
        Source::Goose => history_goose::database_files(),
        Source::Mux => history_mux::usage_files(scope, first),
    }
}

/// A file of an agent whose files are read whole (`Source::read_whole`): every record in it, and
/// for a store that deletes whole conversations (Hermes), the conversations it still holds, whose
/// earlier records this read replaces.
fn read_whole(
    source: Source,
    path: &std::path::Path,
    oldest: i64,
) -> std::io::Result<(Vec<Entry>, Option<HashSet<String>>)> {
    let plain = |read: std::io::Result<Vec<Entry>>| read.map(|entries| (entries, None));
    match source {
        Source::Antigravity => plain(history_antigravity::read_db(path, oldest)),
        Source::OpenCode => plain(history_opencode::read(path, oldest)),
        Source::Grok => plain(history_grok::read(path)),
        Source::CommandCode => plain(history_commandcode::read(path)),
        Source::Dsh => plain(history_dsh::read(path)),
        Source::ZCode => plain(history_zcode::read(path, oldest)),
        Source::Hermes => {
            history_hermes::read(path, oldest).map(|(entries, held)| (entries, Some(held)))
        }
        Source::Amp => plain(history_amp::read(path, oldest)),
        Source::Cursor => plain(history_cursor::read(path, oldest)),
        Source::Copilot => plain(history_copilot::read(path, oldest)),
        Source::Goose => plain(history_goose::read(path, oldest)),
        Source::Mux => plain(history_mux::read(path, oldest)),
        _ => Ok((Vec::new(), None)),
    }
}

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

struct CachedSource {
    entries: Arc<Vec<Entry>>,
    partial: bool,
    min_at: Option<i64>,
    file_count: usize,
}

#[derive(Default)]
struct Scan {
    running: bool,
    started: Option<Instant>,
    files: BTreeMap<(Source, PathBuf), CachedFile>,
    sources: HashMap<Source, CachedSource>,
    scope: Option<SessionScope>,
}

#[derive(Default)]
struct Records {
    by_source: Vec<(Source, Arc<Vec<Entry>>)>,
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
        let mut sources = std::mem::take(&mut scan.sources);
        if scope_changed {
            sources.clear();
        }
        let generation = self.current().generation;
        let runtime = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("gx-usage-summary".to_string())
            .spawn(move || {
                let today = Utc::now().date_naive();
                // A day's margin each way for the caller's time zone.
                let first = today - chrono::Duration::days(WINDOW_DAYS + 1);
                let oldest = (Utc::now() - chrono::Duration::days(WINDOW_DAYS + 2)).timestamp();
                let mut by_source: Vec<(Source, Arc<Vec<Entry>>)> =
                    Vec::with_capacity(Source::ALL.len());
                let mut partial = false;
                for source in Source::ALL {
                    let (found, walk_partial) = agent_files(source, &scope, first);
                    let found_len = found.len();
                    let mut source_changed = false;
                    files.retain(|(s, path), _| {
                        if *s != source {
                            return true;
                        }
                        let keep = found.contains_key(path);
                        if !keep {
                            source_changed = true;
                        }
                        keep
                    });
                    // For Antigravity, read JSONL step logs before `.db` stores so any conversation
                    // already covered by its step log is not double-counted from `conversations/*.db`.
                    let mut ordered: Vec<(PathBuf, std::fs::Metadata)> =
                        found.into_iter().collect();
                    if source == Source::Antigravity {
                        ordered.sort_by_key(|(path, _)| history_antigravity::is_db_file(path));
                    }
                    let mut source_partial = walk_partial;
                    for (path, metadata) in &ordered {
                        let is_new = !files.contains_key(&(source, path.clone()));
                        let cached = files.entry((source, path.clone())).or_default();
                        let is_antigravity_db =
                            source == Source::Antigravity && history_antigravity::is_db_file(path);
                        let (size, modified) = if source.shared_store() || is_antigravity_db {
                            history_opencode::stamp(path, metadata)
                        } else {
                            (metadata.len(), metadata.modified().ok())
                        };
                        if is_new || cached.size != size || cached.modified != modified {
                            source_changed = true;
                            let read = if source.read_whole() || is_antigravity_db {
                                // Rewritten or a database: read whole, in place of what was read
                                // (added to it where the agent deletes old usage).
                                read_whole(source, path, oldest).map(|(read, replaces)| {
                                    if !source.keeps_pruned() {
                                        *cached = CachedFile::default();
                                    }
                                    if let Some(sessions) = replaces {
                                        cached
                                            .entries
                                            .retain(|_, entry| !sessions.contains(&entry.session));
                                    }
                                    for entry in read {
                                        merge(&mut cached.entries, entry);
                                    }
                                })
                            } else {
                                // Logs that only grow go on from where the last read stopped
                                // (`update_file` verifies identity + head/tail seam and resets on
                                // shrink, swap, or in-place rewrite).
                                update_file(source, path, size, cached)
                            };
                            if read.is_err() {
                                source_partial = true;
                            } else {
                                cached.size = size;
                                cached.modified = modified;
                            }
                        }
                        source_partial |= cached.partial;
                    }
                    // Reuse this source's merged 90-day entry list when no file was added, removed,
                    // or modified and no cached entry aged past `oldest`.
                    let can_reuse = !source_changed
                        && sources.get(&source).is_some_and(|cached| {
                            cached.file_count == found_len
                                && cached.partial == source_partial
                                && cached.min_at.is_none_or(|min_at| min_at >= oldest)
                        });
                    let source_entries = if can_reuse {
                        Arc::clone(&sources[&source].entries)
                    } else {
                        let mut unique: HashMap<String, Entry> = HashMap::new();
                        let mut antigravity_log_sessions: HashSet<String> = HashSet::new();
                        for (path, _) in &ordered {
                            let Some(cached) = files.get_mut(&(source, path.clone())) else {
                                continue;
                            };
                            let is_antigravity_db = source == Source::Antigravity
                                && history_antigravity::is_db_file(path);
                            cached.entries.retain(|_, entry| entry.at >= oldest);
                            for entry in cached.entries.values() {
                                // A shared store holds every conversation; the others' files were
                                // already chosen by conversation.
                                if source.shared_store()
                                    && !scope.is_all()
                                    && !scope.allows(&entry.session)
                                {
                                    continue;
                                }
                                if is_antigravity_db
                                    && antigravity_log_sessions.contains(&entry.session)
                                {
                                    continue;
                                }
                                if source == Source::Antigravity && !is_antigravity_db {
                                    antigravity_log_sessions.insert(entry.session.clone());
                                }
                                merge(&mut unique, entry.clone());
                            }
                        }
                        let merged: Vec<Entry> = unique.into_values().collect();
                        let min_at = merged.iter().map(|entry| entry.at).min();
                        let shared = Arc::new(merged);
                        sources.insert(
                            source,
                            CachedSource {
                                entries: Arc::clone(&shared),
                                partial: source_partial,
                                min_at,
                                file_count: found_len,
                            },
                        );
                        shared
                    };
                    partial |= source_partial;
                    by_source.push((source, source_entries));
                }
                {
                    let mut records = runtime.records.write().unwrap_or_else(|e| e.into_inner());
                    *records = Arc::new(Records {
                        by_source,
                        partial,
                        scanned_at: Some(SystemTime::now()),
                        generation: generation + 1,
                    });
                }
                let mut scan = runtime.scan.lock().unwrap_or_else(|e| e.into_inner());
                scan.files = files;
                scan.sources = sources;
                scan.running = false;
            });
        if spawned.is_err() {
            scan.running = false;
            return None;
        }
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
    /// (the asking app's time zone, so every computer's buckets line up), `refresh`, and `rows: false`
    /// to get only `totals`.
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
        // `rows: false` (a client that reads `totals`) leaves out the 12.9 shape's `rows` and
        // `models`, which `totals` replaces; older desktops never send it and still get them.
        let with_rows = params.get("rows").and_then(Value::as_bool) != Some(false);
        let mut answer = aggregate(&records, &prices, days, offset_minutes, with_rows);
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

#[derive(Clone, Default)]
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

impl Row {
    fn add(&mut self, other: &Row) {
        self.input += other.input;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.output += other.output;
        self.cost_input += other.cost_input;
        self.cost_cache_read += other.cost_cache_read;
        self.cost_cache_write += other.cost_cache_write;
        self.cost_output += other.cost_output;
        self.savings += other.savings;
        self.unpriced += other.unpriced;
        self.records += other.records;
    }

    /// A sum in `totals`: tokens by type, their cost, the cache savings and the unpriced tokens,
    /// with zero figures left out (an empty bucket is `{}`), so a 90-day answer stays small.
    fn sum_json(&self) -> Value {
        let mut sum = Map::new();
        for (key, value) in [
            ("input", self.input),
            ("cacheRead", self.cache_read),
            ("cacheWrite", self.cache_write),
            ("output", self.output),
            ("unpriced", self.unpriced),
        ] {
            if value > 0 {
                sum.insert(key.into(), json!(value));
            }
        }
        for (key, value) in [
            ("costInput", self.cost_input),
            ("costCacheRead", self.cost_cache_read),
            ("costCacheWrite", self.cost_cache_write),
            ("costOutput", self.cost_output),
            ("savings", self.savings),
        ] {
            if value > 0.0 {
                sum.insert(key.into(), json!(value));
            }
        }
        Value::Object(sum)
    }
}

/// An answer's own cost (one figure, from the agent) split over its token types as
/// [input, cache read, cache write, output], so Cost by type still adds up to it.
///
/// CDXC:AgentProviders 2026-12-05 WHY:
/// Agents that record a cost record one figure per answer, not one per token type. Split by token
/// count, cache reads (most of the tokens, the cheapest) would take most of it; so each type is
/// weighted by how API prices usually relate (cache read 0.1, input 1, cache write 1.25, output
/// 5). The total is the agent's own; only the split is an estimate.
fn split_own_cost(cost: f64, parts: &super::history_parser::Parts) -> [f64; 4] {
    let weights = [
        parts.input as f64,
        parts.cache_read as f64 * 0.1,
        parts.cache_write as f64 * 1.25,
        parts.output as f64 * 5.0,
    ];
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return [0.0, 0.0, 0.0, cost];
    }
    weights.map(|weight| cost * weight / total)
}

fn aggregate(
    records: &Records,
    prices: &usage_prices::PriceBook,
    days: i64,
    offset_minutes: i64,
    with_rows: bool,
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
    let mut rows: BTreeMap<(String, Source, String), Row> = BTreeMap::new();
    let mut sessions: BTreeMap<Source, HashSet<&str>> = BTreeMap::new();
    let mut model_sessions: BTreeMap<(Source, &str), HashSet<&str>> = BTreeMap::new();
    let mut price_cache: HashMap<&str, Option<usage_prices::Price>> = HashMap::new();
    for (provider, entries) in &records.by_source {
        for entry in entries.iter() {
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
                    let rates =
                        price.for_prompt(parts.input + parts.cache_read + parts.cache_write);
                    row.cost_input += parts.input as f64 * rates.input;
                    row.cost_cache_read += parts.cache_read as f64 * rates.cache_read;
                    row.cost_cache_write += parts.cache_write as f64 * rates.cache_write;
                    row.cost_output += parts.output as f64 * rates.output;
                    row.savings +=
                        parts.cache_read as f64 * (rates.input - rates.cache_read).max(0.0);
                }
                // CDXC:AgentProviders 2026-12-05 WHY: the coordinators' call (Arch PM, after review;
                // supersedes "every recorded 0 is free"): a recorded 0 counts as $0 only where the agent
                // is known to write a real 0 for a free model (Empryo's local LM Studio and Ollama
                // models). Pi, OMP, OpenCode and the others also write 0 for a model they have no price
                // for, so their readers leave `own_cost` empty for a 0 and the tokens stay Unpriced.
                None => match entry
                    .own_cost
                    .filter(|cost| cost.is_finite() && *cost >= 0.0)
                {
                    Some(cost) => {
                        let [input, cache_read, cache_write, output] = split_own_cost(cost, &parts);
                        row.cost_input += input;
                        row.cost_cache_read += cache_read;
                        row.cost_cache_write += cache_write;
                        row.cost_output += output;
                    }
                    None => {
                        row.unpriced +=
                            parts.input + parts.cache_read + parts.cache_write + parts.output;
                    }
                },
            }
        }
    }
    let slot: HashMap<&str, usize> = buckets
        .iter()
        .enumerate()
        .map(|(i, b)| (b.as_str(), i))
        .collect();
    let empty = || vec![Row::default(); buckets.len()];
    let mut agents: BTreeMap<Source, (Row, Vec<Row>)> = [Source::Claude, Source::Codex]
        .into_iter()
        .map(|provider| (provider, (Row::default(), empty())))
        .collect();
    let mut by_model: BTreeMap<(Source, String), (Row, Vec<Row>)> = BTreeMap::new();
    for ((bucket, provider, model), row) in &rows {
        let at = slot.get(bucket.as_str()).copied();
        let (agent_sum, agent_buckets) = agents
            .entry(*provider)
            .or_insert_with(|| (Row::default(), empty()));
        agent_sum.add(row);
        let (model_sum, model_buckets) = by_model
            .entry((*provider, model.clone()))
            .or_insert_with(|| (Row::default(), empty()));
        model_sum.add(row);
        if let Some(at) = at {
            agent_buckets[at].add(row);
            model_buckets[at].add(row);
        }
    }
    let session_count = |source: Source| sessions.get(&source).map_or(0, HashSet::len);
    let model_json = |provider: Source, model: &str| {
        json!({
            "provider": provider.id(),
            "model": model,
            "sessions": model_sessions.get(&(provider, model)).map_or(0, HashSet::len),
            "listPrice": prices.list_json(model),
            "priced": prices.price(model).is_some(),
        })
    };
    let per_bucket = |rows: &[Row]| rows.iter().map(Row::sum_json).collect::<Vec<_>>();
    let totals = json!({
        "agents": agents
            .iter()
            .map(|(provider, (sum, buckets))| json!({
                "provider": provider.id(),
                "name": provider.name(),
                "color": provider.colors().0,
                "colorLight": provider.colors().1,
                "icon": provider.icon(),
                "sessions": session_count(*provider),
                "sum": sum.sum_json(),
                "perBucket": per_bucket(buckets),
            }))
            .collect::<Vec<_>>(),
        "models": by_model
            .iter()
            .map(|((provider, model), (sum, buckets))| {
                let mut entry = model_json(*provider, model);
                // A model the agent's own cost covered counts as priced.
                if sum.unpriced == 0 {
                    entry["priced"] = json!(true);
                }
                entry["sum"] = sum.sum_json();
                entry["perBucket"] = json!(per_bucket(buckets));
                entry
            })
            .collect::<Vec<_>>(),
    });
    let mut answer = json!({
        "days": days,
        "resolution": if hourly { "hour" } else { "day" },
        "buckets": buckets,
        "sessions": {
            "claude": session_count(Source::Claude),
            "codex": session_count(Source::Codex),
        },
        "totals": totals,
    });
    // Other agents only where this computer has their records.
    for source in sessions.keys() {
        answer["sessions"][source.id()] = json!(session_count(*source));
    }
    if with_rows {
        answer["rows"] = rows
            .iter()
            .map(|((bucket, provider, model), row)| {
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
        answer["models"] = by_model
            .keys()
            .map(|(provider, model)| model_json(*provider, model))
            .collect();
    }
    answer
}
