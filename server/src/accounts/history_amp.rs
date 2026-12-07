//! Amp's token counts for the Usage window (usage_summary.rs): read from Amp's local `ledger.jsonl`,
//! never opening threads and never contacting Amp's servers.
//!
//! Record parsing and duplicate `to_message_id` merging are adapted from
//! `gvastethecreator/tokenusage` (`src/TokenUsage.Providers/Amp/AmpUsageEventSource.cs`),
//! MIT License, Copyright (c) 2026 gvastethecreator.

use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 200_000;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

/// Candidate locations of Amp's `ledger.jsonl` on this computer.
fn ledger_paths() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let mut dirs = Vec::new();
    let mut push = |dir: PathBuf| {
        let path = dir.join("amp").join("ledger.jsonl");
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    };
    if cfg!(windows) {
        if let Some(roaming) = env_dir("APPDATA") {
            push(roaming);
        }
        push(home.join("AppData").join("Roaming"));
    } else if cfg!(target_os = "macos") {
        push(home.join("Library").join("Application Support"));
        if let Some(xdg_data) = env_dir("XDG_DATA_HOME") {
            push(xdg_data);
        }
        push(home.join(".local").join("share"));
        if let Some(xdg_config) = env_dir("XDG_CONFIG_HOME") {
            push(xdg_config);
        }
        push(home.join(".config"));
    } else {
        if let Some(xdg_data) = env_dir("XDG_DATA_HOME") {
            push(xdg_data);
        }
        push(home.join(".local").join("share"));
        if let Some(xdg_config) = env_dir("XDG_CONFIG_HOME") {
            push(xdg_config);
        }
        push(home.join(".config"));
    }
    dirs
}

/// Amp's `ledger.jsonl` file(s) written on or after `first`; none unless `scope` counts every
/// conversation, as the ledger keys records by message id rather than conversation id.
pub(super) fn ledger_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    if !scope.is_all() {
        return (BTreeMap::new(), false);
    }
    let mut files = BTreeMap::new();
    let mut partial = false;
    for path in ledger_paths() {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
                continue;
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        if metadata.len() == 0 || metadata.len() > MAX_FILE_BYTES {
            continue;
        }
        if metadata
            .modified()
            .ok()
            .is_some_and(|t| DateTime::<Local>::from(t).date_naive() < first)
        {
            continue;
        }
        files.insert(path, metadata);
    }
    (files, partial)
}

fn read_token(bag: &Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| bag.get(*key)?.as_u64())
        .unwrap_or(0)
}

fn read_str<'a>(root: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        root.get(*key)?
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    })
}

struct LedgerRecord {
    message_id: String,
    model: String,
    at: DateTime<Utc>,
    parts: Parts,
}

fn parse_record(line: &str) -> Option<LedgerRecord> {
    let root: Value = serde_json::from_str(line).ok()?;
    if !root.is_object() {
        return None;
    }
    let message_id = read_str(&root, &["to_message_id", "toMessageId"])?;
    if message_id.len() > 500 {
        return None;
    }
    let timestamp_text = read_str(&root, &["timestamp", "created_at", "createdAt"])?;
    let at = DateTime::parse_from_rfc3339(timestamp_text)
        .ok()?
        .with_timezone(&Utc);
    let bag = root
        .get("tokens")
        .filter(|value| value.is_object())
        .or_else(|| root.get("usage").filter(|value| value.is_object()))?;
    let parts = Parts {
        input: read_token(bag, &["input", "input_tokens", "inputTokens"]),
        cache_read: read_token(
            bag,
            &[
                "cache_read",
                "cache_read_input_tokens",
                "cacheReadInputTokens",
            ],
        ),
        cache_write: read_token(
            bag,
            &[
                "cache_write",
                "cache_creation_input_tokens",
                "cacheCreationInputTokens",
            ],
        ),
        output: read_token(bag, &["output", "output_tokens", "outputTokens"]),
    };
    let total = parts
        .input
        .saturating_add(parts.cache_read)
        .saturating_add(parts.cache_write)
        .saturating_add(parts.output);
    if total == 0 {
        return None;
    }
    let model = read_str(&root, &["model"]).unwrap_or_default().to_owned();
    Some(LedgerRecord {
        message_id: message_id.to_owned(),
        model,
        at,
        parts,
    })
}

/// Reads all deduplicated message usage entries from one Amp `ledger.jsonl` file since `oldest`.
pub(super) fn read(path: &Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let meta = fs::metadata(path)?;
    if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return Ok(Vec::new());
    }
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut records: HashMap<String, LedgerRecord> = HashMap::new();
    let mut line = String::new();
    let mut rows = 0usize;
    loop {
        line.clear();
        let bytes = reader.read_line(&mut line)?;
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        rows += 1;
        if rows > MAX_RECORDS {
            break;
        }
        if trimmed.len() > MAX_LINE_BYTES {
            continue;
        }
        let Some(record) = parse_record(trimmed) else {
            continue;
        };
        match records.get_mut(&record.message_id) {
            Some(existing) => {
                if existing.model.is_empty() && !record.model.is_empty() {
                    existing.model = record.model;
                }
                if record.at < existing.at {
                    existing.at = record.at;
                }
                existing.parts.input = existing.parts.input.max(record.parts.input);
                existing.parts.cache_read = existing.parts.cache_read.max(record.parts.cache_read);
                existing.parts.cache_write =
                    existing.parts.cache_write.max(record.parts.cache_write);
                existing.parts.output = existing.parts.output.max(record.parts.output);
            }
            None => {
                records.insert(record.message_id.clone(), record);
            }
        }
    }
    let mut entries = Vec::new();
    for record in records.into_values() {
        let at_secs = record.at.timestamp();
        if at_secs < oldest {
            continue;
        }
        let tokens = record
            .parts
            .input
            .saturating_add(record.parts.cache_read)
            .saturating_add(record.parts.cache_write)
            .saturating_add(record.parts.output);
        if tokens == 0 {
            continue;
        }
        let key_hash = hex::encode(Sha256::digest(
            format!("amp\0{}", record.message_id).as_bytes(),
        ));
        entries.push(Entry {
            key: format!("amp:{key_hash}"),
            day: record.at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at_secs,
            model: record.model,
            session: String::new(),
            parts: record.parts,
            own_cost: None,
        });
    }
    Ok(entries)
}
