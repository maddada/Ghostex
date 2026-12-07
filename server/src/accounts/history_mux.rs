//! Mux / Xum's token counts for the Usage window (usage_summary.rs): read from aggregate
//! `session-usage.json` files under Xum/Mux's sessions folder, never opening transcripts and never
//! contacting a provider.
//!
//! Root precedence (matching Xum v0.32.1) and `rolledUpFrom` overlap exclusion are adapted from
//! `gvastethecreator/tokenusage` (`src/TokenUsage.Providers/Mux/MuxUsageEventSource.cs`),
//! MIT License, Copyright (c) 2026 gvastethecreator.

use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 10_000;
const MAX_MARKER_BYTES: u64 = 64;

fn has_entries(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => true,
    }
}

/// Resolves the active Xum/Mux root directory matching Xum v0.32.1 precedence.
fn resolve_root() -> PathBuf {
    for var in ["XUM_ROOT", "MUX_ROOT"] {
        if let Some(value) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return PathBuf::from(value);
        }
    }
    let home = crate::resume_lookup::home_dir();
    let suffix = if std::env::var("NODE_ENV").is_ok_and(|v| v == "development") {
        "-dev"
    } else {
        ""
    };
    let canonical = home.join(format!(".xum{suffix}"));
    if canonical.is_dir() && has_entries(&canonical) {
        return canonical;
    }
    let legacy_names: &[&str] = if suffix.is_empty() {
        &[".mux", ".cmux"]
    } else {
        &[".mux-dev"]
    };
    let marker = home.join(format!(".xum{suffix}.legacy-fallback"));
    if let Ok(meta) = fs::symlink_metadata(&marker) {
        if !meta.file_type().is_symlink() && meta.is_file() && meta.len() <= MAX_MARKER_BYTES {
            if let Ok(text) = fs::read_to_string(&marker) {
                let name = text.trim();
                if legacy_names.contains(&name) {
                    let legacy = home.join(name);
                    if legacy.is_dir() {
                        return legacy;
                    }
                }
            }
        }
    }
    if canonical.is_dir() {
        return canonical;
    }
    for name in legacy_names {
        let legacy = home.join(name);
        if legacy.is_dir() {
            return legacy;
        }
    }
    canonical
}

/// Every `session-usage.json` file under Xum/Mux's `sessions/` folder written on or after `first`
/// that `scope` counts.
pub(super) fn usage_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let sessions_dir = resolve_root().join("sessions");
    let mut files = BTreeMap::new();
    let mut partial = false;
    let mut pending = vec![sessions_dir];
    let mut visited = HashSet::new();
    while let Some(dir) = pending.pop() {
        let canonical = match fs::canonicalize(&dir) {
            Ok(path) => path,
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
                continue;
            }
        };
        if !visited.insert(canonical.clone()) {
            continue;
        }
        let entries = match fs::read_dir(&canonical) {
            Ok(entries) => entries,
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                partial = true;
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                pending.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            if path.file_name().and_then(|n| n.to_str()) != Some("session-usage.json") {
                continue;
            }
            if files.len() >= MAX_FILES {
                partial = true;
                break;
            }
            if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            if meta
                .modified()
                .ok()
                .is_some_and(|t| DateTime::<Local>::from(t).date_naive() < first)
            {
                continue;
            }
            if !scope.is_all() {
                let session = path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if !scope.allows(session) {
                    continue;
                }
            }
            files.insert(path, meta);
        }
    }
    (files, partial)
}

#[derive(Default)]
struct Bucket {
    tokens: u64,
    cost_usd: f64,
    has_cost: bool,
}

fn read_bucket(model_usage: &Value, key: &str) -> Bucket {
    let Some(obj) = model_usage.get(key).and_then(Value::as_object) else {
        return Bucket::default();
    };
    let tokens = obj.get("tokens").and_then(Value::as_u64).unwrap_or(0);
    let cost = obj
        .get("cost_usd")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite() && *c >= 0.0);
    Bucket {
        tokens,
        cost_usd: cost.unwrap_or(0.0),
        has_cost: cost.is_some(),
    }
}

fn split_model_key(key: &str) -> Option<&str> {
    let model = match key.split_once(':') {
        Some((_, rest)) => rest.trim(),
        None => key.trim(),
    };
    (!model.is_empty() && model.len() <= 200).then_some(model)
}

/// Reads per-model usage aggregates from one `session-usage.json` file since `oldest` (Unix
/// seconds). Skips parent snapshots with non-empty `rolledUpFrom` metadata to avoid overlapping
/// retained child usage.
pub(super) fn read(path: &Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let meta = fs::metadata(path)?;
    if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return Ok(Vec::new());
    }
    let root: Value = serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)?;
    let Some(by_model) = root.get("byModel").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    if let Some(rolled_up) = root.get("rolledUpFrom") {
        if !rolled_up.as_object().is_some_and(|map| map.is_empty()) {
            return Ok(Vec::new());
        }
    }
    let at = root
        .get("lastRequest")
        .and_then(|req| req.get("timestamp"))
        .and_then(Value::as_i64)
        .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
        .or_else(|| meta.modified().ok().map(DateTime::<Utc>::from))
        .unwrap_or_else(Utc::now);
    if at.timestamp() < oldest {
        return Ok(Vec::new());
    }
    let session_id = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .unwrap_or("session")
        .to_owned();
    let mut entries = Vec::new();
    for (model_key, model_usage) in by_model {
        let Some(model) = split_model_key(model_key) else {
            continue;
        };
        let input = read_bucket(model_usage, "input");
        let cached = read_bucket(model_usage, "cached");
        let cache_create = read_bucket(model_usage, "cacheCreate");
        let output = read_bucket(model_usage, "output");
        let reasoning = read_bucket(model_usage, "reasoning");
        let parts = Parts {
            input: input.tokens,
            cache_read: cached.tokens,
            cache_write: cache_create.tokens,
            output: output.tokens.saturating_add(reasoning.tokens),
        };
        let tokens = parts
            .input
            .saturating_add(parts.cache_read)
            .saturating_add(parts.cache_write)
            .saturating_add(parts.output);
        if tokens == 0 {
            continue;
        }
        let has_reported_cost = input.has_cost
            || cached.has_cost
            || cache_create.has_cost
            || output.has_cost
            || reasoning.has_cost;
        let cost_usd = input.cost_usd
            + cached.cost_usd
            + cache_create.cost_usd
            + output.cost_usd
            + reasoning.cost_usd;
        let own_cost =
            (has_reported_cost && cost_usd.is_finite() && cost_usd > 0.0).then_some(cost_usd);
        let digest = hex::encode(Sha256::digest(
            format!("mux\0{session_id}\0{model_key}").as_bytes(),
        ));
        entries.push(Entry {
            key: format!("mux:{digest}"),
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model: model.to_owned(),
            session: session_id.clone(),
            parts,
            own_cost,
        });
    }
    Ok(entries)
}
