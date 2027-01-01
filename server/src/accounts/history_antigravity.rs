//! Antigravity's token counts for the Usage window (usage_summary.rs): read from the plain step log
//! agy writes for every conversation and from local SQLite conversation stores (`conversations/*.db`
//! `gen_metadata` + `steps`) across `~/.gemini/antigravity`, `~/.gemini/antigravity-cli`,
//! `~/.gemini/antigravity-ide` and Ghostex's private profile, never from Google.
//!
//! CDXC:AgentProviders 2026-12-04 WHY:
//! User, on the Usage window showing only Claude and Codex: "we need to have antigravity usage
//! here". agy (1.5.23, seen on Windows) writes each model answer to
//! `<app data>/brain/<conversation>/.system_generated/logs/transcript_full.jsonl` (and the older
//! `transcript.jsonl`, the same steps) with `model`, `input_tokens` (the uncached prompt),
//! `cache_read_tokens` and `output_tokens` (thinking included), the same numbers its SQLite
//! conversation store keeps in `gen_metadata`. That log is plain JSON lines and only grows, so it
//! is read like the Claude and Codex transcripts. Antigravity IDE conversations (and migrated
//! conversations under `~/.gemini/antigravity` / `~/.gemini/antigravity-ide`, plus older CLI
//! conversations without JSONL token fields) keep their token counts only in `conversations/*.db`,
//! so those databases are also read (read-only, skipping encrypted `.db`/`.pb` files cleanly and
//! deduplicating by conversation id so a conversation present in two roots or in both a step log
//! and a database is counted once). This is local history only: no quota or limit read (the
//! 2026-11-29 and 2026-12-03 decisions in usage_only/antigravity.rs keep those to `agy usage`, at
//! their own times).
//!
//! The `conversations/*.db` protobuf wire-format decoder (`decode_usage`, `decode_timestamp`) and
//! multi-root deduplication order are adapted from `gvastethecreator/tokenusage`
//! (`src/TokenUsage.Providers/Antigravity/AntigravityUsageEventSource.cs`), MIT License,
//! Copyright (c) 2026 gvastethecreator.
//! SEE-ALSO: session_chat_antigravity_mirror.rs (the chat reads the same log),
//! acp/antigravity_profile.rs (the private profile's own app data folder).

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::{
    history_opencode::{failed, missing_table, open_read_only, stamp},
    history_parser::{Entry, Parts},
};
use crate::session_chat_antigravity_mirror::{
    antigravity_app_data_dir, is_safe_antigravity_session_id, ANTIGRAVITY_TRANSCRIPT_FILE_NAMES,
};

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const MAX_DB_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BLOB_BYTES: i64 = 64 * 1024 * 1024;
const MAX_DB_ROWS: i64 = 1_000_000;
const MAX_PROTO_DEPTH: usize = 32;
const MAX_PROTO_FIELDS: i64 = 200_000;
const MAX_PLAUSIBLE_TOKENS: u64 = 2_000_000;
const EARLIEST_TIMESTAMP_SECS: i64 = 946_684_800; // 2000-01-01T00:00:00Z
const LATEST_TIMESTAMP_SECS: i64 = 4_102_444_800; // 2100-01-01T00:00:00Z

/// Whether a step log line may carry token counts (most lines are tool output).
pub(super) fn relevant(line: &[u8]) -> bool {
    match std::str::from_utf8(line) {
        Ok(text) => text.contains("\"output_tokens\"") || text.contains("\"input_tokens\""),
        Err(_) => [&b"\"output_tokens\""[..], b"\"input_tokens\""]
            .iter()
            .any(|key| line.windows(key.len()).any(|w| w == *key)),
    }
}

/// Whether `path` is a conversation SQLite store (`conversations/<id>.db`) rather than a step log.
pub(super) fn is_db_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
}

/// The conversation a step log belongs to: `…/brain/<id>/.system_generated/logs/<file>`.
fn conversation(path: &Path) -> Option<String> {
    let id = path.ancestors().nth(3)?.file_name()?.to_str()?;
    is_safe_antigravity_session_id(id).then(|| id.to_owned())
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// One model answer's usage record, keyed by conversation and step so the two log files of a
/// conversation (and a conversation seen in two folders) count once.
pub(super) fn observe(line: &[u8], file: &str) -> Option<Entry> {
    let record: Value = serde_json::from_slice(line).ok()?;
    let parts = Parts {
        input: number(&record, "input_tokens"),
        cache_read: number(&record, "cache_read_tokens"),
        cache_write: 0,
        output: number(&record, "output_tokens"),
    };
    let tokens = parts
        .input
        .saturating_add(parts.cache_read)
        .saturating_add(parts.output);
    if tokens == 0 {
        return None;
    }
    let timestamp = DateTime::parse_from_rfc3339(record["created_at"].as_str()?).ok()?;
    let session = conversation(Path::new(file)).unwrap_or_else(|| file.to_owned());
    let key = match record["step_index"].as_u64() {
        Some(step) => format!("antigravity:{session}:{step}"),
        None => hex::encode(Sha256::digest(line)),
    };
    Some(Entry {
        key,
        day: timestamp.with_timezone(&Local).date_naive(),
        tokens,
        sidechain: false,
        at: timestamp.timestamp(),
        model: record["model"].as_str().unwrap_or_default().to_owned(),
        session,
        parts,
        own_cost: None,
    })
}

/// Antigravity's app data folders on this computer in priority order: the unified/migrated
/// `antigravity` root, `antigravity-cli`, `antigravity-ide`, and Ghostex's private profile.
fn app_data_dirs() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let gemini = home.join(".gemini");
    let mut dirs = Vec::new();
    let mut push_unique = |dir: PathBuf| {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    push_unique(gemini.join("antigravity"));
    push_unique(antigravity_app_data_dir());
    push_unique(gemini.join("antigravity-ide"));
    let profile = crate::acp::antigravity_profile::app_data_dir(&home);
    if profile.is_dir() {
        push_unique(profile);
    }
    dirs
}

/// Every conversation's step log and SQLite conversation store that `scope` counts and that was
/// written to on or after `first`, with whether some folder could not be read.
pub(super) fn transcript_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let mut files = BTreeMap::new();
    let mut partial = false;
    let mut seen_brain = HashSet::new();
    let mut seen_db = HashSet::new();
    for dir in app_data_dirs() {
        // 1. Plain JSONL step logs under brain/<id>/.system_generated/logs/
        let brain = dir.join("brain");
        match fs::read_dir(&brain) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(id) = name
                        .to_str()
                        .filter(|id| is_safe_antigravity_session_id(id))
                    else {
                        continue;
                    };
                    if !scope.is_all() && !scope.allows(id) {
                        continue;
                    }
                    let logs = entry.path().join(".system_generated").join("logs");
                    let Some((path, metadata)) =
                        ANTIGRAVITY_TRANSCRIPT_FILE_NAMES.iter().find_map(|file| {
                            let path = logs.join(file);
                            let metadata =
                                fs::metadata(&path).ok().filter(fs::Metadata::is_file)?;
                            Some((path, metadata))
                        })
                    else {
                        continue;
                    };
                    if !seen_brain.insert(id.to_ascii_lowercase()) {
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
            }
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
            }
        }

        // 2. Local SQLite conversation stores under conversations/<id>.db (IDE + migrated + CLI)
        let conversations = dir.join("conversations");
        match fs::read_dir(&conversations) {
            Ok(entries) => {
                let mut paths: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| is_db_file(path))
                    .collect();
                paths.sort();
                for path in paths {
                    let Some(id) = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .filter(|id| is_safe_antigravity_session_id(id))
                    else {
                        continue;
                    };
                    if !scope.is_all() && !scope.allows(id) {
                        continue;
                    }
                    let Ok(link_meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    if link_meta.file_type().is_symlink() || !link_meta.is_file() {
                        continue;
                    }
                    if link_meta.len() == 0 || link_meta.len() > MAX_DB_BYTES {
                        continue;
                    }
                    // The IDE migrated its conversations into `antigravity` and left copies in
                    // `antigravity-ide`: count each conversation from the first root that holds it.
                    if !seen_db.insert(id.to_ascii_lowercase()) {
                        continue;
                    }
                    let (_, modified) = stamp(&path, &link_meta);
                    if modified.is_some_and(|t| DateTime::<Local>::from(t).date_naive() < first) {
                        continue;
                    }
                    files.insert(path, link_meta);
                }
            }
            Err(error) => {
                partial |= error.kind() != io::ErrorKind::NotFound;
            }
        }
    }
    (files, partial)
}

fn looks_like_sqlite(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 16];
    let read = file.read(&mut header)?;
    Ok(read == SQLITE_MAGIC.len() && &header == SQLITE_MAGIC)
}

fn table_has_columns(
    connection: &rusqlite::Connection,
    table: &str,
    expected: &[&str],
) -> rusqlite::Result<bool> {
    let mut stmt = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    Ok(expected.iter().all(|col| cols.contains(*col)))
}

/// Reads generation token counts from one unencrypted Antigravity `conversations/<id>.db` store.
/// Encrypted `.db` files (non-SQLite header) are skipped cleanly with an empty list.
pub(super) fn read_db(path: &Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let meta = fs::metadata(path)?;
    if meta.len() == 0 || meta.len() > MAX_DB_BYTES {
        return Ok(Vec::new());
    }
    if !looks_like_sqlite(path)? {
        return Ok(Vec::new());
    }
    let connection = open_read_only(path)?;
    if !table_has_columns(&connection, "gen_metadata", &["idx", "data"]).unwrap_or(false)
        || !table_has_columns(&connection, "steps", &["idx", "step_payload"]).unwrap_or(false)
    {
        return Ok(Vec::new());
    }
    let session = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_owned();
    let mut statement = match connection.prepare(
        "SELECT g.idx, g.data, s.step_payload \
         FROM gen_metadata g \
         LEFT JOIN steps s ON s.idx = g.idx \
         WHERE length(g.data) <= ?1 AND length(s.step_payload) <= ?1 \
         ORDER BY g.idx \
         LIMIT ?2",
    ) {
        Ok(statement) => statement,
        Err(error) if missing_table(&error) => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    let mut rows = statement
        .query(rusqlite::params![MAX_BLOB_BYTES, MAX_DB_ROWS])
        .map_err(failed)?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next().map_err(failed)? {
        let Some(idx) = row.get::<_, Option<i64>>(0).map_err(failed)? else {
            continue;
        };
        let Some(metadata) = row.get::<_, Option<Vec<u8>>>(1).map_err(failed)? else {
            continue;
        };
        let Some(step_payload) = row.get::<_, Option<Vec<u8>>>(2).map_err(failed)? else {
            continue;
        };
        let Some((parts, model)) = decode_usage(&metadata) else {
            continue;
        };
        let tokens = parts
            .input
            .saturating_add(parts.cache_read)
            .saturating_add(parts.output);
        if tokens == 0 {
            continue;
        }
        let Some(timestamp_secs) = decode_timestamp(&step_payload) else {
            continue;
        };
        if timestamp_secs < oldest {
            continue;
        }
        let Some(at) = Utc.timestamp_opt(timestamp_secs, 0).single() else {
            continue;
        };
        entries.push(Entry {
            key: format!("antigravity:{session}:{idx}"),
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model: model.unwrap_or_default(),
            session: session.clone(),
            parts,
            own_cost: None,
        });
    }
    Ok(entries)
}

// ---------------------------------------------------------------------------
// Protobuf wire-format decoder for Antigravity `gen_metadata` & `steps`
// Adapted from gvastethecreator/tokenusage (MIT License).
// ---------------------------------------------------------------------------

struct WireField {
    number: u32,
    wire_type: u8,
    varint: u64,
    offset: usize,
    length: usize,
}

fn read_varint(data: &[u8], offset: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    while shift < 64 && *offset < data.len() {
        let byte = data[*offset];
        *offset += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Some(value);
        }
        shift += 7;
    }
    None
}

fn read_fields(data: &[u8], fields_remaining: &mut i64, output: &mut Vec<WireField>) -> bool {
    let mut offset = 0usize;
    while offset < data.len() {
        *fields_remaining -= 1;
        if *fields_remaining < 0 {
            return false;
        }
        let Some(tag) = read_varint(data, &mut offset) else {
            return false;
        };
        let raw_number = tag >> 3;
        let wire_type = (tag & 7) as u8;
        if raw_number == 0 || raw_number > 100_000 {
            return false;
        }
        let number = raw_number as u32;
        match wire_type {
            0 => {
                let Some(value) = read_varint(data, &mut offset) else {
                    return false;
                };
                output.push(WireField {
                    number,
                    wire_type,
                    varint: value,
                    offset: 0,
                    length: 0,
                });
            }
            1 => {
                if data.len() - offset < 8 {
                    return false;
                }
                offset += 8;
                output.push(WireField {
                    number,
                    wire_type,
                    varint: 0,
                    offset: 0,
                    length: 0,
                });
            }
            2 => {
                let Some(raw_len) = read_varint(data, &mut offset) else {
                    return false;
                };
                let Ok(length) = usize::try_from(raw_len) else {
                    return false;
                };
                if length > data.len() - offset {
                    return false;
                }
                output.push(WireField {
                    number,
                    wire_type,
                    varint: 0,
                    offset,
                    length,
                });
                offset += length;
            }
            5 => {
                if data.len() - offset < 4 {
                    return false;
                }
                offset += 4;
                output.push(WireField {
                    number,
                    wire_type,
                    varint: 0,
                    offset: 0,
                    length: 0,
                });
            }
            _ => return false,
        }
    }
    !output.is_empty()
}

fn find_varint(fields: &[WireField], number: u32) -> Option<u64> {
    fields
        .iter()
        .find(|field| field.number == number && field.wire_type == 0)
        .map(|field| field.varint)
}

/// The first length-delimited field at `path` inside `data`, one field number per nesting level.
pub(crate) fn field_bytes<'a>(data: &'a [u8], path: &[u32]) -> Option<&'a [u8]> {
    let mut found = data;
    for number in path {
        let mut fields = Vec::new();
        if !read_fields(found, &mut { MAX_PROTO_FIELDS }, &mut fields) {
            return None;
        }
        let field = fields
            .iter()
            .find(|field| field.number == *number && field.wire_type == 2)?;
        found = &found[field.offset..field.offset + field.length];
    }
    Some(found)
}

/// The first varint field `number` of `data`.
pub(crate) fn field_varint(data: &[u8], number: u32) -> Option<u64> {
    let mut fields = Vec::new();
    read_fields(data, &mut { MAX_PROTO_FIELDS }, &mut fields)
        .then(|| find_varint(&fields, number))
        .flatten()
}

fn decode_model(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > 64 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.chars().any(char::is_alphabetic) || text.chars().any(char::is_control) {
        return None;
    }
    Some(text.to_owned())
}

/// Decodes one `gen_metadata.data` blob: field 1 holds the generation, whose field 4 is the usage
/// block (field 2 input, field 3 output, field 5 cache_read) and field 19 is the served model.
fn decode_usage(data: &[u8]) -> Option<(Parts, Option<String>)> {
    let mut fields_remaining = MAX_PROTO_FIELDS;
    let mut record = Vec::new();
    if !read_fields(data, &mut fields_remaining, &mut record) {
        return None;
    }
    let generation_field = record
        .iter()
        .find(|field| field.number == 1 && field.wire_type == 2)?;
    let generation =
        &data[generation_field.offset..generation_field.offset + generation_field.length];
    let mut generation_fields = Vec::new();
    if !read_fields(generation, &mut fields_remaining, &mut generation_fields) {
        return None;
    }
    let usage_field = generation_fields
        .iter()
        .find(|field| field.number == 4 && field.wire_type == 2)?;
    if usage_field.length == 0 {
        return None;
    }
    let model = generation_fields
        .iter()
        .find(|field| field.number == 19 && field.wire_type == 2)
        .and_then(|field| decode_model(&generation[field.offset..field.offset + field.length]));
    let usage_bytes = &generation[usage_field.offset..usage_field.offset + usage_field.length];
    let mut usage_fields = Vec::new();
    if !read_fields(usage_bytes, &mut fields_remaining, &mut usage_fields) {
        return None;
    }
    if !usage_fields
        .iter()
        .any(|field| matches!(field.number, 2 | 3 | 5))
    {
        return None;
    }
    if usage_fields.iter().any(|field| {
        matches!(field.number, 2 | 3 | 4 | 5)
            && (field.wire_type != 0 || field.varint > MAX_PLAUSIBLE_TOKENS)
    }) {
        return None;
    }
    let input = find_varint(&usage_fields, 2).unwrap_or(0);
    let output = find_varint(&usage_fields, 3).unwrap_or(0);
    let cache_read = find_varint(&usage_fields, 5).unwrap_or(0);
    if input.saturating_add(output) > MAX_PLAUSIBLE_TOKENS {
        return None;
    }
    Some((
        Parts {
            input,
            cache_read,
            cache_write: 0,
            output,
        },
        model,
    ))
}

fn decode_timestamp_message(fields: &[WireField]) -> Option<i64> {
    if fields.is_empty() || fields.len() > 2 {
        return None;
    }
    if fields
        .iter()
        .any(|field| field.wire_type != 0 || !matches!(field.number, 1 | 2))
    {
        return None;
    }
    let raw_seconds = find_varint(fields, 1)?;
    let seconds = i64::try_from(raw_seconds).ok()?;
    if seconds <= EARLIEST_TIMESTAMP_SECS || seconds >= LATEST_TIMESTAMP_SECS {
        return None;
    }
    if let Some(nanos) = find_varint(fields, 2) {
        if nanos >= 1_000_000_000 {
            return None;
        }
    }
    Some(seconds)
}

fn walk_timestamp(
    data: &[u8],
    depth: usize,
    fields_remaining: &mut i64,
    earliest: &mut Option<i64>,
) -> bool {
    if depth > MAX_PROTO_DEPTH {
        return false;
    }
    let mut fields = Vec::new();
    if !read_fields(data, fields_remaining, &mut fields) {
        return false;
    }
    if let Some(candidate) = decode_timestamp_message(&fields) {
        if earliest.is_none_or(|current| candidate < current) {
            *earliest = Some(candidate);
        }
    }
    for field in fields.iter().filter(|field| field.wire_type == 2) {
        let _ = walk_timestamp(
            &data[field.offset..field.offset + field.length],
            depth + 1,
            fields_remaining,
            earliest,
        );
    }
    true
}

/// Finds the earliest protobuf `Timestamp` in `steps.step_payload`.
fn decode_timestamp(data: &[u8]) -> Option<i64> {
    let mut fields_remaining = MAX_PROTO_FIELDS;
    let mut earliest = None;
    let parsed = walk_timestamp(data, 0, &mut fields_remaining, &mut earliest);
    parsed.then_some(earliest).flatten()
}
