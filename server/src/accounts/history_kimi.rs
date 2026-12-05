//! Kimi Code's token counts for the Usage window (usage_summary.rs): read from the wire logs it
//! keeps on the computer, never from Moonshot.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! UNVERIFIED (no Kimi Code log on the computer this was written on; from Kimi Code's source and
//! docs). Kimi Code keeps `$KIMI_CODE_HOME` (else `~/.kimi-code`, Windows too)
//! `/sessions/<workspace>/<session>/agents/<agent>/wire.jsonl`, one file per agent (the main one
//! and each subagent, each its own model calls). Every finished request is a `usage.record` line
//! (`agentId`, `model`, `usage` {`inputOther` (uncached), `inputCacheRead`, `inputCacheCreation`,
//! `output`}, `time` in milliseconds). Its `model` is the configured alias
//! (`kimi-code/kimi-for-coding`), so the real model comes from the `llm.request` line before it
//! (`model`, `modelAlias`, `agentId`). The same counts are on `step.end` lines too, which are not
//! read, so a step counts once. A fork copies earlier lines unchanged into the new session, and
//! the lines carry no id, so a record is keyed by its agent, time, alias and counts.
//! SEE-ALSO: agent_hooks/resolution.rs (`KIMI_CODE_HOME`).

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use chrono::{Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

/// What a wire log said before the line being read: the real model of each agent's last request.
#[derive(Default)]
pub(super) struct State {
    models: HashMap<String, (String, String)>,
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// A model name Kimi writes in place of one it read from the environment (`__kimi_env_model__`).
fn placeholder(model: &str) -> bool {
    model.starts_with("__") && model.ends_with("__")
}

pub(super) fn relevant(line: &[u8]) -> bool {
    let prefix = &line[..line.len().min(160)];
    [b"\"usage.record\"".as_slice(), b"\"llm.request\""]
        .iter()
        .any(|kind| prefix.windows(kind.len()).any(|w| w == *kind))
}

/// The agent folder a wire log belongs to (`agents/<agent>/wire.jsonl`) and its session
/// (the folder above `agents`).
fn owners(file: &str) -> (String, String) {
    let path = Path::new(file);
    let name = |path: Option<&Path>| {
        path.and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned()
    };
    let agent_dir = path.parent();
    let session_dir = agent_dir.and_then(Path::parent).and_then(Path::parent);
    (name(agent_dir), name(session_dir))
}

pub(super) fn observe(state: &mut State, line: &[u8], file: &str) -> Option<Entry> {
    let record: Value = serde_json::from_slice(line).ok()?;
    let agent = record["agentId"].as_str().unwrap_or("main").to_owned();
    match record["type"].as_str()? {
        "llm.request" => {
            let model = record["model"].as_str().filter(|m| !placeholder(m))?;
            let alias = record["modelAlias"].as_str().unwrap_or_default();
            state
                .models
                .insert(agent, (alias.to_owned(), model.to_owned()));
            None
        }
        "usage.record" => {
            let (folder, session) = owners(file);
            // A wire log can carry another agent's lines; each agent's own file counts them.
            if !folder.is_empty() && agent != folder {
                return None;
            }
            let usage = &record["usage"];
            let parts = Parts {
                input: number(usage, "inputOther"),
                cache_read: number(usage, "inputCacheRead"),
                cache_write: number(usage, "inputCacheCreation"),
                output: number(usage, "output"),
            };
            let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
            if tokens == 0 {
                return None;
            }
            let at = Utc
                .timestamp_millis_opt(record["time"].as_i64()?)
                .single()?;
            let alias = record["model"].as_str().unwrap_or_default();
            let model = match state.models.get(&agent) {
                Some((request_alias, model))
                    if request_alias.is_empty() || request_alias == alias =>
                {
                    model.clone()
                }
                _ if placeholder(alias) => String::new(),
                _ => alias.strip_prefix("kimi-code/").unwrap_or(alias).to_owned(),
            };
            Some(Entry {
                key: format!(
                    "kimi:{agent}:{}:{alias}:{}:{}:{}:{}",
                    at.timestamp_millis(),
                    parts.input,
                    parts.cache_read,
                    parts.cache_write,
                    parts.output
                ),
                day: at.with_timezone(&Local).date_naive(),
                tokens,
                sidechain: false,
                at: at.timestamp(),
                model,
                session,
                parts,
                own_cost: None,
            })
        }
        _ => None,
    }
}

/// Every wire log `scope` counts that was written to on or after `first`.
pub(super) fn wire_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, std::fs::Metadata>, bool) {
    let root =
        crate::session_chat_paths::configured_agent_directory("KIMI_CODE_HOME", ".kimi-code")
            .join("sessions");
    let (mut files, partial) = super::history::jsonl_files(vec![root], false, scope, first);
    files.retain(|path, _| path.file_name().is_some_and(|name| name == "wire.jsonl"));
    (files, partial)
}
