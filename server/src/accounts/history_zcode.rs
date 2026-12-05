//! ZCode's token counts for the Usage window (usage_summary.rs): read from the database it keeps
//! on the computer, read only, never from a provider.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! ZCode keeps one database (session_chat_zcode.rs `zcode_database_path`, by default
//! `~/.zcode/cli/db/db.sqlite`) with a `model_usage` row per model request (table and columns seen
//! on Windows with ZCode 3.14.4, 2026-12-05, while it held no rows; their meaning comes from
//! ZCode's own code, UNVERIFIED against real rows): `input_tokens` (the whole prompt, cache
//! included), `cache_read_input_tokens`, `cache_creation_input_tokens`, `output_tokens`
//! (reasoning included), `provider_total_tokens`, `model_id`, `session_id` and `started_at`
//! (milliseconds). The row `id` stays when ZCode rewrites a row, so it keys the record. ZCode
//! treats input as uncached when the provider's total says so, and so does this. ZCode deletes
//! rows older than 30 days, so what was read is kept while gxserver runs (usage_summary.rs) and
//! older days count only from then on. ZCode records no cost.
//! SEE-ALSO: session_chat_zcode.rs, history_opencode.rs (`open_read_only`).

use std::{collections::BTreeMap, fs, io, path::PathBuf};

use chrono::{Local, TimeZone, Utc};

use super::{
    history_opencode::{failed, missing_table, open_read_only},
    history_parser::{Entry, Parts},
};

/// The database, when it exists.
pub(super) fn database_files() -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let path = crate::session_chat_zcode::zcode_database_path(None);
    match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => (BTreeMap::from([(path, metadata)]), false),
        Ok(_) => (BTreeMap::new(), false),
        Err(error) => (BTreeMap::new(), error.kind() != io::ErrorKind::NotFound),
    }
}

/// The uncached part of a request's prompt (ZCode's own `inputSideTokensFromStoredUsage`): input
/// includes the cache, unless the provider's total shows it did not.
fn uncached(input: u64, cache: u64, output: u64, provider_total: Option<u64>) -> u64 {
    let excludes_cache = provider_total.is_some_and(|total| {
        input > 0
            && cache > 0
            && total.abs_diff(input + cache + output) < total.abs_diff(input + output)
    });
    if excludes_cache {
        input
    } else {
        input.saturating_sub(cache)
    }
}

/// Every model request since `oldest` (Unix seconds).
pub(super) fn read(path: &std::path::Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let connection = open_read_only(path)?;
    let mut statement = match connection.prepare(
        "SELECT id, session_id, model_id, started_at, input_tokens, output_tokens, \
         cache_read_input_tokens, cache_creation_input_tokens, provider_total_tokens \
         FROM model_usage WHERE started_at >= ?1",
    ) {
        Ok(statement) => statement,
        // An older ZCode keeps no usage table.
        Err(error) if missing_table(&error) => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    let count = |value: Option<i64>| value.unwrap_or(0).max(0) as u64;
    let rows = statement
        .query_map([oldest.saturating_mul(1000)], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(3)?,
                [
                    count(row.get(4)?),
                    count(row.get(5)?),
                    count(row.get(6)?),
                    count(row.get(7)?),
                ],
                row.get::<_, Option<i64>>(8)?,
            ))
        })
        .map_err(failed)?;
    let mut entries = Vec::new();
    for row in rows {
        let (id, session, model, started, [input, output, cache_read, cache_write], total) =
            row.map_err(failed)?;
        let parts = Parts {
            input: uncached(
                input,
                cache_read + cache_write,
                output,
                total.map(|t| t.max(0) as u64),
            ),
            cache_read,
            cache_write,
            output,
        };
        let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
        let Some(at) = Utc.timestamp_millis_opt(started).single() else {
            continue;
        };
        if tokens == 0 {
            continue;
        }
        entries.push(Entry {
            key: format!("zcode:{id}"),
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model: model.unwrap_or_default(),
            session: session.unwrap_or_default(),
            parts,
            own_cost: None,
        });
    }
    Ok(entries)
}
