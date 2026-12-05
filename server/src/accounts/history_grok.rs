//! Grok Build's token counts for the Usage window (usage_summary.rs): read from the usage file
//! Grok keeps in each conversation's folder, never from xAI.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! Grok Build (1.0.89) keeps `usage.json` (what `grok usage <id>` prints) in
//! `$GROK_HOME/sessions/<encoded-cwd>/<conversation>/` (default `~/.grok`): `sessionId`,
//! `updatedAt`, `session` (the conversation's totals) and `turns`, each turn with `turnNumber`,
//! `endedAt` (RFC 3339) and its counts flattened in: `inputTokens` (the whole prompt, cache reads
//! included, unlike `grok -p --output-format json`), `cachedReadTokens`, `cacheCreationTokens`,
//! `outputTokens` (reasoning included), `costUsdTicks` (Grok's own cost, 1e10 ticks a dollar) and
//! `modelUsage` (the same counts per model, keyed by the billed id such as `grok-4.7-build`).
//! Seen in one single-turn conversation on Windows (2026-12-05). A conversation's totals include
//! what it inherited by resume or fork (Grok's guide, `17-sessions.md`), so only turns are
//! counted, keyed by when they ended rather than by conversation, which counts a turn a fork
//! carries over once if it keeps its time. Not seen yet: a resumed or forked conversation, cache
//! writes, and whether a subagent (a conversation of its own) is also in its parent's numbers.
//! The file is rewritten, not appended, and its `.lock` stays after the conversation ends, so it is
//! read whole whenever it changes and a half-written one is read again on the next scan.
//! SEE-ALSO: session_chat_paths.rs (`find_grok_session_file`, the same folders),
//! accounts/usage_only/grok.rs (`GROK_HOME`).

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde_json::Value;

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

const USAGE_FILE: &str = "usage.json";
/// Grok's usage files are small; a bigger one is not read.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// One usage summary's tokens, with the cached part taken out of the prompt.
fn parts(summary: &Value) -> Parts {
    let cache_read = number(summary, "cachedReadTokens");
    let cache_write = number(summary, "cacheCreationTokens");
    Parts {
        input: number(summary, "inputTokens")
            .saturating_sub(cache_read)
            .saturating_sub(cache_write),
        cache_read,
        cache_write,
        output: number(summary, "outputTokens"),
    }
}

fn push(
    entries: &mut Vec<Entry>,
    key: String,
    session: &str,
    at: DateTime<Utc>,
    model: &str,
    summary: &Value,
    turn: &Value,
) {
    let parts = parts(summary);
    let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
    if tokens == 0 {
        return;
    }
    entries.push(Entry {
        key,
        day: at.with_timezone(&Local).date_naive(),
        tokens,
        sidechain: false,
        at: at.timestamp(),
        model: model.to_owned(),
        session: session.to_owned(),
        parts,
        // Grok marks a cost it could not work out for every call (`costIsPartial`,
        // `costMissingCalls`, on the model's counts or on the turn's); that one is not the agent's
        // price, and neither is a 0, so the tokens count as unpriced instead.
        own_cost: summary["costUsdTicks"]
            .as_f64()
            .filter(|ticks| {
                *ticks > 0.0
                    && [summary, turn].iter().all(|counts| {
                        counts["costIsPartial"] != true && number(counts, "costMissingCalls") == 0
                    })
            })
            .map(|ticks| ticks / 10_000_000_000.0),
    });
}

/// Every turn's usage in one conversation's `usage.json`, one record per turn and model.
pub(super) fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("Grok usage file too large"));
    }
    let file: Value = serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)?;
    let session = file["sessionId"]
        .as_str()
        .or_else(|| {
            path.parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
        })
        .unwrap_or_default()
        .to_owned();
    let mut entries = Vec::new();
    for turn in file["turns"].as_array().into_iter().flatten() {
        let Some(ended) = turn["endedAt"].as_str() else {
            continue;
        };
        let Ok(at) = DateTime::parse_from_rfc3339(ended).map(|t| t.with_timezone(&Utc)) else {
            continue;
        };
        let turn_key = format!("grok:{ended}:{}", number(turn, "turnNumber"));
        match turn["modelUsage"].as_object().filter(|m| !m.is_empty()) {
            Some(models) => {
                for (model, usage) in models {
                    push(
                        &mut entries,
                        format!("{turn_key}:{model}"),
                        &session,
                        at,
                        model,
                        usage,
                        turn,
                    );
                }
            }
            None => {
                let model = turn["primaryModelId"].as_str().unwrap_or_default();
                push(&mut entries, turn_key, &session, at, model, turn, turn);
            }
        }
    }
    Ok(entries)
}

/// Every conversation's usage file `scope` counts that was written to on or after `first`.
pub(super) fn usage_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let root = crate::session_chat_paths::configured_agent_directory("GROK_HOME", ".grok")
        .join("sessions");
    let mut files = BTreeMap::new();
    let mut partial = false;
    let workspaces = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) => return (files, error.kind() != io::ErrorKind::NotFound),
    };
    for workspace in workspaces.flatten() {
        if !workspace.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(conversations) = fs::read_dir(workspace.path()) else {
            partial = true;
            continue;
        };
        for conversation in conversations.flatten() {
            let name = conversation.file_name();
            let Some(id) = name
                .to_str()
                .filter(|id| crate::session_chat_paths::is_safe_grok_session_id(id))
            else {
                continue;
            };
            if !scope.is_all() && !scope.allows(id) {
                continue;
            }
            let path = conversation.path().join(USAGE_FILE);
            let Some(metadata) = fs::metadata(&path).ok().filter(fs::Metadata::is_file) else {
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
