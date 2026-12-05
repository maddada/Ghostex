//! Empryo's token counts for the Usage window (usage_summary.rs): read from the usage ledger it
//! keeps on the computer, never from a provider.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! UNVERIFIED (no Empryo ledger on the computer this was written on; from public usage counters,
//! as Empryo 3 is closed source). Empryo appends every model request, the main conversation's,
//! subagents' and the namer's, to `<Empryo's home>/usage/usage-<YYYY-MM>.jsonl` (agent_hooks
//! config.rs `empryo_home`): `modelId` (`<provider>/<model>`), `provider`, `input` (the whole
//! prompt, cache included), `cacheRead`, `cacheWrite`, `output`, `cost` (dollars: Empryo's price,
//! or the provider's when it reported one) and `ts` (milliseconds). It is the only record that
//! names the model of every request; its lines carry no id and no conversation, so each line is
//! its own record (two alike in one millisecond are two requests) and Empryo's usage is counted
//! only when every conversation is (usage_summary.rs). A cost of 0 is Empryo's price only for a
//! local model (LM Studio, Ollama); elsewhere it may mean Empryo had no price, so it is left out.
//! SEE-ALSO: agent_hooks/config.rs (`empryo_home`).

use std::{collections::BTreeMap, path::PathBuf};

use chrono::{Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

pub(super) fn relevant(line: &[u8]) -> bool {
    let prefix = &line[..line.len().min(400)];
    prefix.windows(4).any(|w| w == b"\"ts\"")
}

/// One ledger line; `index` is the line's place among the file's ledger lines, so the same line
/// keeps its key when the file is read again.
pub(super) fn observe(line: &[u8], file: &str, index: u64) -> Option<Entry> {
    let record: Value = serde_json::from_slice(line).ok()?;
    let cache_read = number(&record, "cacheRead");
    let cache_write = number(&record, "cacheWrite");
    let parts = Parts {
        input: number(&record, "input")
            .saturating_sub(cache_read)
            .saturating_sub(cache_write),
        cache_read,
        cache_write,
        output: number(&record, "output"),
    };
    let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
    if tokens == 0 {
        return None;
    }
    let at = Utc.timestamp_millis_opt(record["ts"].as_i64()?).single()?;
    let provider = record["provider"].as_str().unwrap_or_default();
    let model_id = record["modelId"].as_str().unwrap_or_default();
    let model = model_id
        .strip_prefix(provider)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|_| !provider.is_empty())
        .unwrap_or(model_id)
        .to_owned();
    let local = matches!(provider, "lmstudio" | "ollama");
    let own_cost = record["cost"]
        .as_f64()
        .filter(|cost| *cost > 0.0 || (local && *cost == 0.0));
    let name = std::path::Path::new(file)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(file);
    Some(Entry {
        key: format!("empryo:{name}:{index}"),
        day: at.with_timezone(&Local).date_naive(),
        tokens,
        sidechain: false,
        at: at.timestamp(),
        model,
        session: String::new(),
        parts,
        own_cost,
    })
}

/// Every monthly ledger written to on or after `first`; none unless `scope` counts every
/// conversation, as the ledger cannot tell them apart.
pub(super) fn ledger_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, std::fs::Metadata>, bool) {
    if !scope.is_all() {
        return (BTreeMap::new(), false);
    }
    let hook_paths =
        crate::agent_hooks::config::HookPaths::from_paths(&crate::paths::get_gxserver_paths(None));
    let folder = crate::agent_hooks::config::empryo_home(&hook_paths).join("usage");
    let (mut files, partial) = super::history::jsonl_files(vec![folder], false, scope, first);
    files.retain(|path, _| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("usage-"))
    });
    (files, partial)
}
