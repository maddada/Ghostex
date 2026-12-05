//! Antigravity's token counts for the Usage window (usage_summary.rs): read from the plain step log
//! agy writes for every conversation, never from Google.
//!
//! CDXC:AgentProviders 2026-12-04 WHY:
//! User, on the Usage window showing only Claude and Codex: "we need to have antigravity usage
//! here". agy (1.5.23, seen on Windows) writes each model answer to
//! `<app data>/brain/<conversation>/.system_generated/logs/transcript_full.jsonl` (and the older
//! `transcript.jsonl`, the same steps) with `model`, `input_tokens` (the uncached prompt),
//! `cache_read_tokens` and `output_tokens` (thinking included), the same numbers its SQLite
//! conversation store keeps in `gen_metadata`. That log is plain JSON lines and only grows, so it
//! is read like the Claude and Codex transcripts; the store is not opened. This is local history
//! only: no quota or limit read (the 2026-11-29 and 2026-12-03 decisions in
//! usage_only/antigravity.rs keep those to `agy usage`, at their own times).
//! SEE-ALSO: session_chat_antigravity_mirror.rs (the chat reads the same log),
//! acp/antigravity_profile.rs (the private profile's own app data folder).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};
use crate::session_chat_antigravity_mirror::{
    antigravity_app_data_dir, is_safe_antigravity_session_id, ANTIGRAVITY_TRANSCRIPT_FILE_NAMES,
};

/// Whether a step log line may carry token counts (most lines are tool output).
pub(super) fn relevant(line: &[u8]) -> bool {
    match std::str::from_utf8(line) {
        Ok(text) => text.contains("\"output_tokens\"") || text.contains("\"input_tokens\""),
        Err(_) => [&b"\"output_tokens\""[..], b"\"input_tokens\""]
            .iter()
            .any(|key| line.windows(key.len()).any(|w| w == *key)),
    }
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

/// agy's app data folders on this computer: the user's own and the private profile's.
fn app_data_dirs() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let mut dirs = vec![antigravity_app_data_dir()];
    let profile = crate::acp::antigravity_profile::app_data_dir(&home);
    if profile.is_dir() {
        dirs.push(profile);
    }
    dirs
}

/// Every conversation's step log that `scope` counts and that was written to on or after `first`
/// (the full log where agy wrote one), with whether some folder could not be read.
pub(super) fn transcript_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let mut files = BTreeMap::new();
    let mut partial = false;
    for brain in app_data_dirs().into_iter().map(|dir| dir.join("brain")) {
        let entries = match fs::read_dir(&brain) {
            Ok(entries) => entries,
            Err(error) => {
                partial |= error.kind() != std::io::ErrorKind::NotFound;
                continue;
            }
        };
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
                    let metadata = fs::metadata(&path).ok().filter(fs::Metadata::is_file)?;
                    Some((path, metadata))
                })
            else {
                continue;
            };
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
    (files, partial)
}
