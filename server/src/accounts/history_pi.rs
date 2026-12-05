//! Pi's and OMP's token counts for the Usage window (usage_summary.rs): read from the session logs
//! each keeps on the computer, never from a provider.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! Pi (`$PI_CODING_AGENT_DIR`, else `~/.pi/agent`) and OMP, its fork (`$PI_CONFIG_DIR/agent`, else
//! `~/.omp/agent`), write each conversation to `sessions/<project>/<time>_<id>.jsonl`. Every
//! model answer is a `"type":"message"` line whose `message` (role `assistant`) carries the
//! `provider`, the `model` and `usage`: `input` (the uncached prompt), `cacheRead`, `cacheWrite`,
//! `output` and the dollars Pi worked out itself (`cost.total`). Checked against a real Pi log on
//! Windows (2026-12-05); OMP's layout is Pi's (session_chat_paths.rs reads both the same way).
//! SEE-ALSO: session_chat_paths.rs (`find_pi_family_chat_transcript`, the same folders).

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts, Source};

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// The conversation a log belongs to: its file is `<time>_<id>.jsonl` (older logs `<id>.jsonl`).
fn conversation(file: &str) -> String {
    let stem = Path::new(file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file);
    stem.rsplit_once('_')
        .map(|(_, id)| id)
        .unwrap_or(stem)
        .to_owned()
}

/// One model answer's usage. Keyed by the line's own id and time, so the answers a forked or
/// branched conversation copies into a new log count once.
pub(super) fn observe(line: &[u8], file: &str) -> Option<Entry> {
    let record: Value = serde_json::from_slice(line).ok()?;
    if record["type"] != "message" {
        return None;
    }
    let message = &record["message"];
    if message["role"] != "assistant" {
        return None;
    }
    let usage = &message["usage"];
    let parts = Parts {
        input: number(usage, "input"),
        cache_read: number(usage, "cacheRead"),
        cache_write: number(usage, "cacheWrite"),
        output: number(usage, "output"),
    };
    let tokens = parts
        .input
        .saturating_add(parts.cache_read)
        .saturating_add(parts.cache_write)
        .saturating_add(parts.output);
    if tokens == 0 {
        return None;
    }
    let at = record["timestamp"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
        .or_else(|| {
            message["timestamp"]
                .as_i64()
                .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
        })?;
    let key = match record["id"].as_str() {
        Some(id) => format!("pi:{id}:{}", at.timestamp_millis()),
        None => hex::encode(Sha256::digest(line)),
    };
    Some(Entry {
        key,
        day: at.with_timezone(&Local).date_naive(),
        tokens,
        sidechain: false,
        at: at.timestamp(),
        model: message["model"].as_str().unwrap_or_default().to_owned(),
        session: conversation(file),
        parts,
        // Pi writes 0 for a model missing from its price list, so a 0 is no price, not free.
        own_cost: usage["cost"]["total"].as_f64().filter(|cost| *cost > 0.0),
    })
}

/// Pi's or OMP's agent folder, as session_chat_paths.rs finds it.
fn agent_dir(source: Source) -> PathBuf {
    if source == Source::Omp {
        std::env::var("PI_CONFIG_DIR")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .map(|value| crate::resume_lookup::expand_home(&value).join("agent"))
            .unwrap_or_else(|| crate::resume_lookup::home_dir().join(".omp/agent"))
    } else {
        crate::session_chat_paths::configured_agent_directory("PI_CODING_AGENT_DIR", ".pi/agent")
    }
}

/// Every Pi (or OMP) session log `scope` counts that was written to on or after `first`.
pub(super) fn session_files(
    source: Source,
    scope: &SessionScope,
    first: NaiveDate,
) -> (std::collections::BTreeMap<PathBuf, std::fs::Metadata>, bool) {
    let sessions = agent_dir(source).join("sessions");
    super::history::jsonl_files(vec![sessions], false, scope, first)
}
