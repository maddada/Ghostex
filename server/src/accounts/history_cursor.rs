//! Cursor (Grok Build desktop) token counts for the Usage window (usage_summary.rs): read-only
//! scalar projection from Cursor's local `state.vscdb` (`cursorDiskKV` `bubbleId:*` per-turn
//! counters, falling back to `composerData:*` context estimates for composers without per-turn
//! counts), never reading prompts, responses, transcripts, or credentials.
//!
//! SQL scalar projections and precedence rules are adapted from `gvastethecreator/tokenusage`
//! (`src/TokenUsage.Providers/Cursor/CursorUsageEventSource.cs`), MIT License,
//! Copyright (c) 2026 gvastethecreator.

use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, TimeZone, Utc};
use rusqlite::{types::ValueRef, Connection};
use sha2::{Digest, Sha256};

use super::{
    history_opencode::{failed, missing_table, open_read_only},
    history_parser::{Entry, Parts},
};

const MAX_VALUE_BYTES: i64 = 16 * 1024 * 1024;
const MAX_ROWS: i64 = 100_000;
const MAX_PLAUSIBLE_TOKENS: u64 = 16 * 1024 * 1024;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

/// Cursor desktop's `state.vscdb` path on this computer.
fn state_db_paths() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let mut paths = Vec::new();
    let mut push = |base: PathBuf| {
        let path = base
            .join("Cursor")
            .join("User")
            .join("globalStorage")
            .join("state.vscdb");
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    if cfg!(windows) {
        if let Some(roaming) = env_dir("APPDATA") {
            push(roaming);
        }
        push(home.join("AppData").join("Roaming"));
    } else if cfg!(target_os = "macos") {
        push(home.join("Library").join("Application Support"));
    } else {
        if let Some(xdg_config) = env_dir("XDG_CONFIG_HOME") {
            push(xdg_config);
        }
        push(home.join(".config"));
    }
    paths
}

/// Cursor's `state.vscdb` database, when present (shared store; rows filtered by session in
/// `usage_summary.rs`).
pub(super) fn database_files() -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let mut files = BTreeMap::new();
    let mut partial = false;
    for path in state_db_paths() {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
                continue;
            }
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
            continue;
        }
        files.insert(path, meta);
    }
    (files, partial)
}

fn has_columns(connection: &Connection, table: &str, expected: &[&str]) -> rusqlite::Result<bool> {
    let mut stmt = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    Ok(expected.iter().all(|col| cols.contains(*col)))
}

fn parse_timestamp_value(value: ValueRef<'_>) -> Option<DateTime<Utc>> {
    let from_ms = |ms: i64| {
        let at = Utc.timestamp_millis_opt(ms).single()?;
        let year = at.format("%Y").to_string().parse::<i32>().ok()?;
        (2000..=2100).contains(&year).then_some(at)
    };
    match value {
        ValueRef::Integer(ms) => from_ms(ms),
        ValueRef::Real(ms) if ms.is_finite() && ms >= 0.0 && ms <= i64::MAX as f64 => {
            from_ms(ms as i64)
        }
        ValueRef::Text(bytes) => {
            let text = std::str::from_utf8(bytes).ok()?.trim();
            if let Ok(ms) = text.parse::<i64>() {
                if ms >= 0 {
                    return from_ms(ms);
                }
            }
            let at = DateTime::parse_from_rfc3339(text).ok()?.with_timezone(&Utc);
            let year = at.format("%Y").to_string().parse::<i32>().ok()?;
            (2000..=2100).contains(&year).then_some(at)
        }
        _ => None,
    }
}

fn read_non_negative(row: &rusqlite::Row<'_>, idx: usize) -> Option<u64> {
    match row.get_ref(idx).ok()? {
        ValueRef::Integer(n) if n >= 0 => Some(n as u64),
        ValueRef::Real(n) if n.is_finite() && n >= 0.0 && n <= u64::MAX as f64 => Some(n as u64),
        _ => None,
    }
}

fn bubble_composer_id(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("bubbleId:")?;
    let composer = match rest.find(':') {
        Some(idx) => &rest[..idx],
        None => rest,
    };
    let composer = composer.trim();
    (!composer.is_empty() && composer.len() <= 200 && !composer.chars().any(char::is_control))
        .then_some(composer)
}

fn hash_key(prefix: &str, key: &str) -> String {
    let digest = hex::encode(Sha256::digest(
        format!("cursor\0{prefix}\0{key}").as_bytes(),
    ));
    format!("cursor:{prefix}:{digest}")
}

/// Reads Cursor usage records since `oldest` (Unix seconds) from `state.vscdb`.
pub(super) fn read(path: &Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let connection = open_read_only(path)?;
    if !has_columns(&connection, "cursorDiskKV", &["key", "value"]).unwrap_or(false) {
        return Ok(Vec::new());
    }
    let cutoff_ms = oldest.saturating_mul(1000);
    let mut entries = Vec::new();
    let mut composers_with_bubbles = HashSet::new();

    // 1. Per-turn bubble counters (take precedence over composer context estimates).
    let bubble_sql = "
        WITH bubble_rows AS (
          SELECT
            ROWID AS row_id,
            key,
            json_extract(value, '$.createdAt') AS created_at,
            json_extract(value, '$.modelInfo.modelName') AS model_name,
            json_extract(value, '$.tokenCount.inputTokens') AS input_tokens,
            json_extract(value, '$.tokenCount.outputTokens') AS output_tokens,
            CASE
              WHEN json_type(value, '$.createdAt') IN ('integer', 'real') THEN
                CAST(json_extract(value, '$.createdAt') AS INTEGER)
              WHEN json_type(value, '$.createdAt') = 'text'
                AND length(trim(CAST(json_extract(value, '$.createdAt') AS TEXT))) BETWEEN 10 AND 16
                AND trim(CAST(json_extract(value, '$.createdAt') AS TEXT)) NOT GLOB '*[^0-9]*' THEN
                CAST(json_extract(value, '$.createdAt') AS INTEGER)
              WHEN json_type(value, '$.createdAt') = 'text' THEN
                unixepoch(json_extract(value, '$.createdAt')) * 1000
              ELSE NULL
            END AS created_at_ms
          FROM cursorDiskKV
          WHERE key GLOB 'bubbleId:*'
            AND length(value) <= ?1
            AND json_valid(value)
        )
        SELECT key, created_at, model_name, input_tokens, output_tokens
        FROM bubble_rows
        WHERE COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) > 0
          AND created_at_ms >= ?2
        ORDER BY row_id DESC
        LIMIT ?3
    ";
    match connection.prepare(bubble_sql) {
        Ok(mut stmt) => {
            let mut rows = stmt
                .query(rusqlite::params![MAX_VALUE_BYTES, cutoff_ms, MAX_ROWS])
                .map_err(failed)?;
            while let Some(row) = rows.next().map_err(failed)? {
                let Ok(key) = row.get::<_, String>(0) else {
                    continue;
                };
                let Some(composer_id) = bubble_composer_id(&key) else {
                    continue;
                };
                let Some(at) = row.get_ref(1).ok().and_then(parse_timestamp_value) else {
                    continue;
                };
                if at.timestamp() < oldest {
                    continue;
                }
                let input = read_non_negative(row, 3).unwrap_or(0);
                let output = read_non_negative(row, 4).unwrap_or(0);
                let total = input.saturating_add(output);
                if total == 0 || input > MAX_PLAUSIBLE_TOKENS || output > MAX_PLAUSIBLE_TOKENS {
                    continue;
                }
                let model = row
                    .get::<_, Option<String>>(2)
                    .ok()
                    .flatten()
                    .map(|m| m.trim().to_owned())
                    .filter(|m| !m.is_empty() && m.len() <= 200)
                    .unwrap_or_else(|| "cursor-auto".to_owned());
                composers_with_bubbles.insert(composer_id.to_owned());
                entries.push(Entry {
                    key: hash_key("bubble", &key),
                    day: at.with_timezone(&Local).date_naive(),
                    tokens: total,
                    sidechain: false,
                    at: at.timestamp(),
                    model,
                    session: composer_id.to_owned(),
                    parts: Parts {
                        input,
                        cache_read: 0,
                        cache_write: 0,
                        output,
                    },
                    own_cost: None,
                });
            }
        }
        Err(error) if missing_table(&error) => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    }

    // 2. Fallback composer context snapshots for conversations with no bubble counters.
    let composer_sql = "
        WITH raw_composer_rows AS (
          SELECT
            key,
            json_extract(value, '$.conversationCheckpointLastUpdatedAt') AS checkpoint_at,
            json_extract(value, '$.lastUpdatedAt') AS last_updated_at,
            json_extract(value, '$.createdAt') AS created_at,
            json_extract(value, '$.modelConfig.modelName') AS model_name,
            json_extract(value, '$.promptTokenBreakdown.totalUsedTokens') AS breakdown_tokens,
            json_extract(value, '$.contextTokensUsed') AS context_tokens
          FROM cursorDiskKV
          WHERE key GLOB 'composerData:*'
            AND length(value) <= ?1
            AND json_valid(value)
        ),
        composer_rows AS (
          SELECT
            *,
            CASE
              WHEN typeof(checkpoint_at) IN ('integer', 'real') THEN CAST(checkpoint_at AS INTEGER)
              WHEN typeof(checkpoint_at) = 'text'
                AND length(trim(CAST(checkpoint_at AS TEXT))) BETWEEN 10 AND 16
                AND trim(CAST(checkpoint_at AS TEXT)) NOT GLOB '*[^0-9]*'
                THEN CAST(checkpoint_at AS INTEGER)
              WHEN typeof(checkpoint_at) = 'text' THEN unixepoch(checkpoint_at) * 1000
              ELSE NULL
            END AS checkpoint_at_ms,
            CASE
              WHEN typeof(last_updated_at) IN ('integer', 'real') THEN CAST(last_updated_at AS INTEGER)
              WHEN typeof(last_updated_at) = 'text'
                AND length(trim(CAST(last_updated_at AS TEXT))) BETWEEN 10 AND 16
                AND trim(CAST(last_updated_at AS TEXT)) NOT GLOB '*[^0-9]*'
                THEN CAST(last_updated_at AS INTEGER)
              WHEN typeof(last_updated_at) = 'text' THEN unixepoch(last_updated_at) * 1000
              ELSE NULL
            END AS last_updated_at_ms,
            CASE
              WHEN typeof(created_at) IN ('integer', 'real') THEN CAST(created_at AS INTEGER)
              WHEN typeof(created_at) = 'text'
                AND length(trim(CAST(created_at AS TEXT))) BETWEEN 10 AND 16
                AND trim(CAST(created_at AS TEXT)) NOT GLOB '*[^0-9]*'
                THEN CAST(created_at AS INTEGER)
              WHEN typeof(created_at) = 'text' THEN unixepoch(created_at) * 1000
              ELSE NULL
            END AS created_at_ms
          FROM raw_composer_rows
        )
        SELECT key, checkpoint_at, last_updated_at, created_at, model_name, breakdown_tokens, context_tokens
        FROM composer_rows
        WHERE model_name IS NOT NULL
          AND (checkpoint_at_ms >= ?2 OR last_updated_at_ms >= ?2 OR created_at_ms >= ?2)
        ORDER BY key
        LIMIT ?3
    ";
    let mut stmt = connection.prepare(composer_sql).map_err(failed)?;
    let mut rows = stmt
        .query(rusqlite::params![MAX_VALUE_BYTES, cutoff_ms, MAX_ROWS])
        .map_err(failed)?;
    while let Some(row) = rows.next().map_err(failed)? {
        let Ok(key) = row.get::<_, String>(0) else {
            continue;
        };
        let Some(composer_id) = key
            .strip_prefix("composerData:")
            .map(str::trim)
            .filter(|id| !id.is_empty() && id.len() <= 200)
        else {
            continue;
        };
        if composers_with_bubbles.contains(composer_id) {
            continue;
        }
        let Some(model) = row
            .get::<_, Option<String>>(4)
            .ok()
            .flatten()
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty() && m.len() <= 200)
        else {
            continue;
        };
        let Some(tokens) = read_non_negative(row, 5)
            .or_else(|| read_non_negative(row, 6))
            .filter(|t| *t > 0 && *t <= MAX_PLAUSIBLE_TOKENS)
        else {
            continue;
        };
        let Some(at) =
            (1..=3).find_map(|idx| row.get_ref(idx).ok().and_then(parse_timestamp_value))
        else {
            continue;
        };
        if at.timestamp() < oldest {
            continue;
        }
        entries.push(Entry {
            key: hash_key("composer", &key),
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model,
            session: composer_id.to_owned(),
            parts: Parts {
                input: tokens,
                cache_read: 0,
                cache_write: 0,
                output: 0,
            },
            own_cost: None,
        });
    }
    Ok(entries)
}
