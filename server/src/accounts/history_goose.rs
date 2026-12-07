//! Goose's token counts for the Usage window (usage_summary.rs): read-only query of Goose's local
//! `sessions.db` (`sessions` table aggregate counters), never selecting messages or session
//! content and never contacting a provider.
//!
//! SQL projection and cache/reasoning breakdown rules are adapted from
//! `gvastethecreator/tokenusage` (`src/TokenUsage.Providers/Goose/GooseUsageEventSource.cs`),
//! MIT License, Copyright (c) 2026 gvastethecreator.

use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rusqlite::{types::ValueRef, Connection};
use sha2::{Digest, Sha256};

use super::{
    history_opencode::{failed, missing_table, open_read_only},
    history_parser::{Entry, Parts},
};

const MAX_DB_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ROWS: i64 = 100_000;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

/// Candidate locations of Goose's `sessions.db` on this computer.
fn database_candidates() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let mut candidates = Vec::new();
    let mut push = |path: PathBuf| {
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    };
    if let Some(root) = env_dir("GOOSE_PATH_ROOT") {
        push(root.join("data").join("sessions").join("sessions.db"));
    }
    if cfg!(windows) {
        if let Some(roaming) = env_dir("APPDATA") {
            push(
                roaming
                    .join("Block")
                    .join("goose")
                    .join("sessions")
                    .join("sessions.db"),
            );
            push(roaming.join("goose").join("sessions").join("sessions.db"));
        }
        let roaming = home.join("AppData").join("Roaming");
        push(
            roaming
                .join("Block")
                .join("goose")
                .join("sessions")
                .join("sessions.db"),
        );
        push(roaming.join("goose").join("sessions").join("sessions.db"));
    } else if cfg!(target_os = "macos") {
        let support = home.join("Library").join("Application Support");
        push(
            support
                .join("Block")
                .join("goose")
                .join("sessions")
                .join("sessions.db"),
        );
        push(support.join("goose").join("sessions").join("sessions.db"));
        if let Some(xdg_data) = env_dir("XDG_DATA_HOME") {
            push(xdg_data.join("goose").join("sessions").join("sessions.db"));
        }
        push(
            home.join(".local")
                .join("share")
                .join("goose")
                .join("sessions")
                .join("sessions.db"),
        );
    } else {
        if let Some(xdg_data) = env_dir("XDG_DATA_HOME") {
            push(xdg_data.join("goose").join("sessions").join("sessions.db"));
        }
        push(
            home.join(".local")
                .join("share")
                .join("goose")
                .join("sessions")
                .join("sessions.db"),
        );
        if let Some(xdg_config) = env_dir("XDG_CONFIG_HOME") {
            push(
                xdg_config
                    .join("goose")
                    .join("sessions")
                    .join("sessions.db"),
            );
        }
        push(
            home.join(".config")
                .join("goose")
                .join("sessions")
                .join("sessions.db"),
        );
    }
    candidates
}

/// Goose's `sessions.db` database, when present (shared store; rows filtered by session in
/// `usage_summary.rs`).
pub(super) fn database_files() -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let mut partial = false;
    for path in database_candidates() {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
                continue;
            }
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if meta.len() == 0 || meta.len() > MAX_DB_BYTES {
            continue;
        }
        return (BTreeMap::from([(path, meta)]), partial);
    }
    (BTreeMap::new(), partial)
}

fn table_columns(connection: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    Ok(cols)
}

fn parse_timestamp(value: ValueRef<'_>) -> Option<DateTime<Utc>> {
    match value {
        ValueRef::Integer(n) => {
            if n > 10_000_000_000 {
                Utc.timestamp_millis_opt(n).single()
            } else {
                Utc.timestamp_opt(n, 0).single()
            }
        }
        ValueRef::Text(bytes) => {
            let text = std::str::from_utf8(bytes).ok()?.trim();
            if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
                return Some(dt.with_timezone(&Utc));
            }
            for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S"] {
                if let Ok(ndt) = NaiveDateTime::parse_from_str(text, fmt) {
                    return Some(ndt.and_utc());
                }
            }
            if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
                return date.and_hms_opt(0, 0, 0).map(|ndt| ndt.and_utc());
            }
            None
        }
        _ => None,
    }
}

fn read_non_neg_u64(row: &rusqlite::Row<'_>, idx: usize) -> Option<u64> {
    match row.get_ref(idx).ok()? {
        ValueRef::Null => Some(0),
        ValueRef::Integer(n) if n >= 0 => Some(n as u64),
        _ => None,
    }
}

fn read_cost(row: &rusqlite::Row<'_>, idx: usize) -> Option<f64> {
    match row.get_ref(idx).ok()? {
        ValueRef::Real(n) if n.is_finite() && n > 0.0 => Some(n),
        ValueRef::Integer(n) if n > 0 => Some(n as f64),
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.0),
        _ => None,
    }
}

/// Reads session token and cost aggregates since `oldest` (Unix seconds) from Goose's `sessions.db`.
pub(super) fn read(path: &Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let connection = open_read_only(path)?;
    let columns = match table_columns(&connection, "sessions") {
        Ok(cols) => cols,
        Err(error) if missing_table(&error) => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    if !["id", "created_at", "model_config_json"]
        .iter()
        .all(|col| columns.contains(*col))
    {
        return Ok(Vec::new());
    }
    let pick = |preferred: &'static str, fallback: &'static str| -> &'static str {
        if columns.contains(preferred) {
            preferred
        } else if columns.contains(fallback) {
            fallback
        } else {
            "NULL"
        }
    };
    let input_col = pick("accumulated_input_tokens", "input_tokens");
    let output_col = pick("accumulated_output_tokens", "output_tokens");
    let total_col = pick("accumulated_total_tokens", "total_tokens");
    let cost_col = if columns.contains("accumulated_cost") {
        "accumulated_cost"
    } else {
        "NULL"
    };
    let cache_read_col = if columns.contains("accumulated_cache_read_tokens") {
        "accumulated_cache_read_tokens"
    } else {
        "NULL"
    };
    let cache_write_col = if columns.contains("accumulated_cache_write_tokens") {
        "accumulated_cache_write_tokens"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT
           id,
           created_at,
           CASE WHEN json_valid(model_config_json) THEN COALESCE(
             json_extract(model_config_json, '$.model_name'),
             json_extract(model_config_json, '$.model'),
             json_extract(model_config_json, '$.name')) END,
           {input_col},
           {output_col},
           {total_col},
           {cost_col},
           {cache_read_col},
           {cache_write_col}
         FROM sessions
         WHERE model_config_json IS NOT NULL
           AND model_config_json != ''
         ORDER BY created_at
         LIMIT ?1"
    );
    let mut stmt = connection.prepare(&sql).map_err(failed)?;
    let mut rows = stmt.query([MAX_ROWS]).map_err(failed)?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next().map_err(failed)? {
        let Some(session_id) = row
            .get::<_, Option<String>>(0)
            .ok()
            .flatten()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s.len() <= 500)
        else {
            continue;
        };
        let Some(at) = row.get_ref(1).ok().and_then(parse_timestamp) else {
            continue;
        };
        if at.timestamp() < oldest {
            continue;
        }
        let Some(model) = row
            .get::<_, Option<String>>(2)
            .ok()
            .flatten()
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty() && m.len() <= 200)
        else {
            continue;
        };
        let (Some(input), Some(output), Some(total), Some(rec_cache_read), Some(rec_cache_write)) = (
            read_non_neg_u64(row, 3),
            read_non_neg_u64(row, 4),
            read_non_neg_u64(row, 5),
            read_non_neg_u64(row, 7),
            read_non_neg_u64(row, 8),
        ) else {
            continue;
        };
        let reasoning = total.saturating_sub(input.saturating_add(output));
        let cache_read = input.min(rec_cache_read);
        let cache_write = input.saturating_sub(cache_read).min(rec_cache_write);
        let parts = Parts {
            input: input.saturating_sub(cache_read).saturating_sub(cache_write),
            cache_read,
            cache_write,
            output: output.saturating_add(reasoning),
        };
        let tokens = parts
            .input
            .saturating_add(parts.cache_read)
            .saturating_add(parts.cache_write)
            .saturating_add(parts.output);
        let own_cost = read_cost(row, 6);
        if tokens == 0 && own_cost.is_none() {
            continue;
        }
        let digest = hex::encode(Sha256::digest(format!("goose\0{session_id}").as_bytes()));
        entries.push(Entry {
            key: format!("goose:{digest}"),
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model,
            session: session_id,
            parts,
            own_cost,
        });
    }
    Ok(entries)
}
