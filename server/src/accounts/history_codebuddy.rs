//! CodeBuddy Code's token counts for the Usage window (usage_summary.rs): read from the logs it
//! keeps on the computer, never from Tencent.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! UNVERIFIED (no CodeBuddy log on the computer this was written on; from the 2.189.0 package).
//! CodeBuddy keeps `$CODEBUDDY_CONFIG_DIR` (else `~/.codebuddy`) `/projects/<key>/<session>.jsonl`,
//! with subagents under `<session>/subagents/`. Only the folders look like Claude's: each line is
//! an OpenAI Agents SDK item whose `providerData` carries the answer's `messageId`, `model`
//! (`requestModelId` when set) and its usage, on the answer's last item (a tool call or the
//! message), sometimes again on a `model-usage` item, so records are keyed by `messageId`.
//! `providerData.usage` is the SDK's (`inputTokens`, `outputTokens`), `rawUsage` the provider's
//! own; cache counts come from whichever names them, in CodeBuddy's own order. When `rawUsage` is
//! OpenAI- or DeepSeek-shaped, `inputTokens` includes the cache and the cache is taken out;
//! Anthropic-shaped input is already uncached. `credit-usage` items repeat a subagent's credits in
//! its leader's log and are skipped. CodeBuddy records credits, not dollars.
//! SEE-ALSO: agent_hooks/resolution.rs (`CODEBUDDY_CONFIG_DIR`).

use std::{collections::BTreeMap, path::PathBuf};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

fn first_count(values: &[&Value]) -> u64 {
    values
        .iter()
        .filter_map(|value| value.as_u64())
        .find(|count| *count > 0)
        .unwrap_or(0)
}

pub(super) fn relevant(line: &[u8]) -> bool {
    match std::str::from_utf8(line) {
        Ok(text) => text.contains("\"usage\"") || text.contains("\"rawUsage\""),
        Err(_) => false,
    }
}

pub(super) fn observe(line: &[u8], file: &str) -> Option<Entry> {
    let record: Value = serde_json::from_slice(line).ok()?;
    if record["type"] == "credit-usage" {
        return None;
    }
    if record["status"]
        .as_str()
        .is_some_and(|status| status != "completed")
    {
        return None;
    }
    let data = &record["providerData"];
    let (usage, raw) = (&data["usage"], &data["rawUsage"]);
    // An older item shape kept Claude-like `usage` on the item itself.
    let legacy = &record["usage"];
    if !usage.is_object() && !raw.is_object() && !legacy.is_object() {
        return None;
    }
    let cached_detail = usage["inputTokensDetails"]
        .as_array()
        .and_then(|details| details.first())
        .map(|detail| &detail["cached_tokens"])
        .unwrap_or(&Value::Null);
    let cache_read = first_count(&[
        &raw["cache_read_input_tokens"],
        &raw["cacheReadInputTokens"],
        cached_detail,
        &raw["prompt_tokens_details"]["cached_tokens"],
        &raw["prompt_cache_hit_tokens"],
        &legacy["cache_read_input_tokens"],
    ]);
    let cache_write = first_count(&[
        &raw["cache_creation_input_tokens"],
        &raw["cacheCreationInputTokens"],
        &raw["prompt_cache_write_tokens"],
        &legacy["cache_creation_input_tokens"],
    ]);
    let input = first_count(&[
        &usage["inputTokens"],
        &raw["prompt_tokens"],
        &raw["input_tokens"],
        &legacy["input_tokens"],
    ]);
    // Anthropic-shaped input is already uncached; OpenAI- and DeepSeek-shaped input, and the
    // SDK's own `inputTokensDetails` when the provider's shape is unknown, include the cache.
    let anthropic = [
        "input_tokens",
        "cache_read_input_tokens",
        "cacheReadInputTokens",
        "cache_creation_input_tokens",
        "cacheCreationInputTokens",
    ]
    .iter()
    .any(|key| !raw[*key].is_null());
    let includes_cache = !anthropic
        && ([
            "prompt_tokens",
            "prompt_tokens_details",
            "prompt_cache_hit_tokens",
            "prompt_cache_miss_tokens",
        ]
        .iter()
        .any(|key| !raw[*key].is_null())
            || !usage["inputTokensDetails"].is_null());
    let parts = Parts {
        input: if includes_cache {
            input.saturating_sub(cache_read).saturating_sub(cache_write)
        } else {
            input
        },
        cache_read,
        cache_write,
        output: first_count(&[
            &usage["outputTokens"],
            &raw["completion_tokens"],
            &raw["output_tokens"],
            &legacy["output_tokens"],
        ]),
    };
    let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
    if tokens == 0 {
        return None;
    }
    let at = match &record["timestamp"] {
        Value::Number(ms) => Utc.timestamp_millis_opt(ms.as_i64()?).single()?,
        Value::String(text) => DateTime::parse_from_rfc3339(text).ok()?.with_timezone(&Utc),
        _ => return None,
    };
    let model = [
        &data["requestModelId"],
        &data["model"],
        &raw["quota"]["model"],
    ]
    .iter()
    .find_map(|value| value.as_str().filter(|m| !m.is_empty()))
    .unwrap_or_default()
    .to_owned();
    let key = match data["messageId"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => format!("codebuddy:{id}"),
        None => hex::encode(Sha256::digest(line)),
    };
    let session = record["sessionId"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            std::path::Path::new(file)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    Some(Entry {
        key,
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

/// Every CodeBuddy log `scope` counts that was written to on or after `first`.
pub(super) fn log_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, std::fs::Metadata>, bool) {
    let root =
        crate::session_chat_paths::configured_agent_directory("CODEBUDDY_CONFIG_DIR", ".codebuddy")
            .join("projects");
    super::history::jsonl_files(vec![root], false, scope, first)
}
