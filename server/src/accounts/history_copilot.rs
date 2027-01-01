//! GitHub Copilot Chat token counts for the Usage window (usage_summary.rs): read from VS Code,
//! Code - Insiders, and VSCodium local chat session snapshots (`.json`) and operation logs
//! (`.jsonl`), projecting only allowlisted request IDs, timestamps, model IDs, token counters, and
//! AI credits. Never reads credentials, message text, or logs.
//!
//! Operation-log replay and allowlisted request projection are adapted from
//! `gvastethecreator/tokenusage`
//! (`src/TokenUsage.Providers/CopilotVsCode/CopilotChatSessionReader.cs` and
//! `CopilotVsCodeUsageEventSource.cs`), MIT License, Copyright (c) 2026 gvastethecreator.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

const PRODUCT_DIRS: [&str; 3] = ["Code", "Code - Insiders", "VSCodium"];
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FILES: usize = 5_000;
const MAX_REQUEST_INDEX: usize = 100_000;
const MAX_MODEL_TOTALS: usize = 64;
const MAX_PLAUSIBLE_TOKENS: u64 = 1u64 << 36;
const MAX_PLAUSIBLE_CREDITS: f64 = 1_000_000.0;
const USD_PER_CREDIT: f64 = 0.01;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

/// The `User` directories of VS Code, Code - Insiders, and VSCodium on this computer.
fn user_dirs() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let mut bases = Vec::new();
    let mut push_base = |dir: PathBuf| {
        if !bases.contains(&dir) {
            bases.push(dir);
        }
    };
    if cfg!(windows) {
        if let Some(roaming) = env_dir("APPDATA") {
            push_base(roaming);
        }
        push_base(home.join("AppData").join("Roaming"));
    } else if cfg!(target_os = "macos") {
        push_base(home.join("Library").join("Application Support"));
    } else {
        if let Some(xdg_config) = env_dir("XDG_CONFIG_HOME") {
            push_base(xdg_config);
        }
        push_base(home.join(".config"));
    }
    let mut dirs = Vec::new();
    for base in bases {
        for product in PRODUCT_DIRS {
            dirs.push(base.join(product).join("User"));
        }
    }
    dirs
}

fn is_plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
}

fn collect_session_files_in(
    dir: &Path,
    scope: &SessionScope,
    first: NaiveDate,
    files: &mut BTreeMap<PathBuf, fs::Metadata>,
    partial: &mut bool,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            *partial |= error.kind() != io::ErrorKind::NotFound;
            return;
        }
    };
    for entry in entries.flatten() {
        if files.len() >= MAX_FILES {
            *partial = true;
            return;
        }
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("jsonl") && !ext.eq_ignore_ascii_case("json") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
            continue;
        }
        if meta
            .modified()
            .ok()
            .is_some_and(|t| DateTime::<Local>::from(t).date_naive() < first)
        {
            continue;
        }
        if !scope.is_all() {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if !scope.allows(stem) {
                continue;
            }
        }
        files.insert(path, meta);
    }
}

/// Every VS Code Copilot chat session file written on or after `first` that `scope` counts.
pub(super) fn session_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let mut files = BTreeMap::new();
    let mut partial = false;
    for user_dir in user_dirs() {
        if !is_plain_dir(&user_dir) {
            continue;
        }
        let workspace_storage = user_dir.join("workspaceStorage");
        if is_plain_dir(&workspace_storage) {
            match fs::read_dir(&workspace_storage) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let ws = entry.path();
                        let sessions = ws.join("chatSessions");
                        if is_plain_dir(&ws) && is_plain_dir(&sessions) {
                            collect_session_files_in(
                                &sessions,
                                scope,
                                first,
                                &mut files,
                                &mut partial,
                            );
                        }
                    }
                }
                Err(error) => {
                    partial |= error.kind() != io::ErrorKind::NotFound;
                }
            }
        }
        let empty_window = user_dir
            .join("globalStorage")
            .join("emptyWindowChatSessions");
        if is_plain_dir(&empty_window) {
            collect_session_files_in(&empty_window, scope, first, &mut files, &mut partial);
        }
    }
    (files, partial)
}

#[derive(Default)]
struct ModelTotal {
    model: String,
    input_tokens: u64,
    cached_tokens: u64,
    output_tokens: u64,
}

#[derive(Default)]
struct ChatRequest {
    request_id: Option<String>,
    timestamp_ms: Option<i64>,
    picker_model: Option<String>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    copilot_credits: Option<f64>,
    model_totals: Option<Vec<ModelTotal>>,
    model_state: Option<i64>,
    completed_at_ms: Option<i64>,
    has_result: bool,
    resolved_model: Option<String>,
    metadata_prompt_tokens: Option<u64>,
    metadata_output_tokens: Option<u64>,
}

#[derive(Default)]
struct ChatSession {
    version: Option<i64>,
    session_id: Option<String>,
    requests: Vec<Option<ChatRequest>>,
}

fn short_id(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.len() <= 200 && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

fn non_neg_u64(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n);
    }
    let f = value.as_f64()?;
    (f.is_finite() && f >= 0.0 && f < i64::MAX as f64).then_some(f as u64)
}

fn non_neg_i64(value: &Value) -> Option<i64> {
    non_neg_u64(value).and_then(|n| i64::try_from(n).ok())
}

fn non_neg_f64(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

fn parse_model_totals(value: &Value) -> Option<Vec<ModelTotal>> {
    let array = value.as_array()?;
    let mut totals = Vec::new();
    for item in array.iter().take(MAX_MODEL_TOTALS) {
        let Some(model) = short_id(&item["model"]) else {
            continue;
        };
        let (Some(input_tokens), Some(output_tokens)) = (
            non_neg_u64(&item["inputTokens"]),
            non_neg_u64(&item["outputTokens"]),
        ) else {
            continue;
        };
        let cached_tokens = non_neg_u64(&item["cachedTokens"]).unwrap_or(0);
        totals.push(ModelTotal {
            model,
            input_tokens,
            cached_tokens,
            output_tokens,
        });
    }
    (!totals.is_empty()).then_some(totals)
}

fn apply_request_field(req: &mut ChatRequest, field: &str, value: &Value) {
    match field {
        "requestId" => req.request_id = short_id(value),
        "timestamp" => req.timestamp_ms = non_neg_i64(value),
        "modelId" => req.picker_model = short_id(value),
        "promptTokens" => req.prompt_tokens = non_neg_u64(value),
        "completionTokens" => req.completion_tokens = non_neg_u64(value),
        "copilotCredits" => req.copilot_credits = non_neg_f64(value),
        "modelTotals" => req.model_totals = parse_model_totals(value),
        "modelState" => {
            req.model_state = value["value"].as_i64();
            req.completed_at_ms = non_neg_i64(&value["completedAt"]);
        }
        "result" => {
            req.has_result = value.is_object();
            if req.has_result {
                let meta = &value["metadata"];
                req.resolved_model = short_id(&meta["resolvedModel"]);
                req.metadata_prompt_tokens = non_neg_u64(&meta["promptTokens"]);
                req.metadata_output_tokens = non_neg_u64(&meta["outputTokens"]);
            } else {
                req.resolved_model = None;
                req.metadata_prompt_tokens = None;
                req.metadata_output_tokens = None;
            }
        }
        _ => {}
    }
}

fn clear_request_field(req: &mut ChatRequest, field: &str) {
    apply_request_field(req, field, &Value::Null);
}

fn parse_request(value: &Value) -> Option<ChatRequest> {
    let map = value.as_object()?;
    let mut req = ChatRequest::default();
    for (field, field_val) in map {
        apply_request_field(&mut req, field, field_val);
    }
    Some(req)
}

fn parse_request_array(value: &Value, target: &mut Vec<Option<ChatRequest>>) {
    let Some(array) = value.as_array() else {
        return;
    };
    for item in array {
        if target.len() > MAX_REQUEST_INDEX {
            break;
        }
        target.push(parse_request(item));
    }
}

fn parse_session_value(value: &Value) -> Option<ChatSession> {
    let map = value.as_object()?;
    let mut session = ChatSession {
        version: map.get("version").and_then(Value::as_i64),
        session_id: map.get("sessionId").and_then(short_id),
        requests: Vec::new(),
    };
    if let Some(requests) = map.get("requests") {
        parse_request_array(requests, &mut session.requests);
    }
    Some(session)
}

fn apply_mutation_line(line: &str, session: &mut Option<ChatSession>) {
    let Ok(entry) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Some(kind) = entry["kind"].as_i64() else {
        return;
    };
    let v = entry.get("v");
    if kind == 0 {
        if let Some(v) = v {
            *session = parse_session_value(v);
        }
        return;
    }
    let Some(sess) = session.as_mut() else {
        return;
    };
    let Some(path) = entry["k"].as_array() else {
        return;
    };
    let Some(root) = path.first().and_then(Value::as_str) else {
        return;
    };
    match kind {
        // Set
        1 => {
            let Some(v) = v else { return };
            match (root, path.len()) {
                ("version", 1) => sess.version = v.as_i64(),
                ("sessionId", 1) => sess.session_id = short_id(v),
                ("requests", 1) => {
                    sess.requests.clear();
                    parse_request_array(v, &mut sess.requests);
                }
                ("requests", 2) => {
                    if let Some(idx) = path[1]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|idx| *idx <= MAX_REQUEST_INDEX)
                    {
                        if sess.requests.len() <= idx {
                            sess.requests.resize_with(idx + 1, || None);
                        }
                        sess.requests[idx] = parse_request(v);
                    }
                }
                ("requests", 3) => {
                    if let (Some(idx), Some(field)) = (
                        path[1].as_u64().and_then(|n| usize::try_from(n).ok()),
                        path[2].as_str(),
                    ) {
                        if let Some(Some(req)) = sess.requests.get_mut(idx) {
                            apply_request_field(req, field, v);
                        }
                    }
                }
                _ => {}
            }
        }
        // Push
        2 => {
            if root != "requests" || path.len() != 1 {
                return;
            }
            if let Some(truncate_at) = entry["i"].as_u64().and_then(|n| usize::try_from(n).ok()) {
                if truncate_at < sess.requests.len() {
                    sess.requests.truncate(truncate_at);
                }
            }
            if let Some(v) = v {
                parse_request_array(v, &mut sess.requests);
            }
        }
        // Delete
        3 => match (root, path.len()) {
            ("version", 1) => sess.version = None,
            ("sessionId", 1) => sess.session_id = None,
            ("requests", 1) => sess.requests.clear(),
            ("requests", 2) => {
                if let Some(idx) = path[1].as_u64().and_then(|n| usize::try_from(n).ok()) {
                    if let Some(slot) = sess.requests.get_mut(idx) {
                        *slot = None;
                    }
                }
            }
            ("requests", 3) => {
                if let (Some(idx), Some(field)) = (
                    path[1].as_u64().and_then(|n| usize::try_from(n).ok()),
                    path[2].as_str(),
                ) {
                    if let Some(Some(req)) = sess.requests.get_mut(idx) {
                        clear_request_field(req, field);
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
}

fn strip_copilot_prefix(model: &str) -> &str {
    match model.split_at_checked(8) {
        Some((prefix, rest)) if !rest.is_empty() && prefix.eq_ignore_ascii_case("copilot/") => rest,
        _ => model,
    }
}

fn parse_ms(ms: Option<i64>) -> Option<DateTime<Utc>> {
    let at = Utc.timestamp_millis_opt(ms?).single()?;
    let year = at.format("%Y").to_string().parse::<i32>().ok()?;
    (2000..=2100).contains(&year).then_some(at)
}

/// Reads all completed/cancelled/failed requests from one VS Code Copilot chat session file.
pub(super) fn read(path: &Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let meta = fs::metadata(path)?;
    if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return Ok(Vec::new());
    }
    let bytes = fs::read(path)?;
    let text = std::str::from_utf8(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes))
        .map_err(|_| io::Error::other("Copilot chat session is not UTF-8"))?;
    let is_jsonl = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"));
    let session = if is_jsonl {
        let mut session = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                apply_mutation_line(trimmed, &mut session);
            }
        }
        session
    } else {
        serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|value| parse_session_value(&value))
    };
    let Some(session) = session else {
        return Ok(Vec::new());
    };
    if !matches!(session.version, Some(1 | 2 | 3)) {
        return Ok(Vec::new());
    }
    let session_id = session.session_id.unwrap_or_else(|| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned()
    });
    let mut entries = Vec::new();
    for request in session.requests.into_iter().flatten() {
        let state = request
            .model_state
            .unwrap_or(if request.has_result { 1 } else { 0 });
        if !matches!(state, 1 | 2 | 3) {
            continue;
        }
        let Some(request_id) = request.request_id.as_deref() else {
            continue;
        };
        let Some(at) = parse_ms(request.completed_at_ms).or_else(|| parse_ms(request.timestamp_ms))
        else {
            continue;
        };
        if at.timestamp() < oldest {
            continue;
        }
        let parts = if let Some(totals) = request.model_totals.as_deref().filter(|t| !t.is_empty())
        {
            let mut input = 0u64;
            let mut cache_read = 0u64;
            let mut output = 0u64;
            let mut valid = true;
            for total in totals {
                if total.input_tokens > MAX_PLAUSIBLE_TOKENS
                    || total.output_tokens > MAX_PLAUSIBLE_TOKENS
                {
                    valid = false;
                    break;
                }
                let cached = total.cached_tokens.min(total.input_tokens);
                input = input.saturating_add(total.input_tokens - cached);
                cache_read = cache_read.saturating_add(cached);
                output = output.saturating_add(total.output_tokens);
            }
            if !valid {
                continue;
            }
            Parts {
                input,
                cache_read,
                cache_write: 0,
                output,
            }
        } else {
            let input = request
                .prompt_tokens
                .or(request.metadata_prompt_tokens)
                .unwrap_or(0);
            let output = request
                .completion_tokens
                .or(request.metadata_output_tokens)
                .unwrap_or(0);
            if input > MAX_PLAUSIBLE_TOKENS || output > MAX_PLAUSIBLE_TOKENS {
                continue;
            }
            Parts {
                input,
                cache_read: 0,
                cache_write: 0,
                output,
            }
        };
        let tokens = parts
            .input
            .saturating_add(parts.cache_read)
            .saturating_add(parts.output);
        let own_cost = request
            .copilot_credits
            .filter(|credits| *credits > 0.0 && *credits <= MAX_PLAUSIBLE_CREDITS)
            .map(|credits| credits * USD_PER_CREDIT);
        if tokens == 0 && own_cost.is_none() {
            continue;
        }
        let model = request
            .resolved_model
            .as_deref()
            .or_else(|| {
                request
                    .model_totals
                    .as_deref()
                    .and_then(|totals| (totals.len() == 1).then(|| totals[0].model.as_str()))
            })
            .or_else(|| request.picker_model.as_deref().map(strip_copilot_prefix))
            .unwrap_or_default()
            .to_owned();
        let digest = hex::encode(Sha256::digest(
            format!("copilot-vscode\0chat-request-v1\0{session_id}\0{request_id}").as_bytes(),
        ));
        entries.push(Entry {
            key: format!("copilot:{digest}"),
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model,
            session: session_id.clone(),
            parts,
            own_cost,
        });
    }
    Ok(entries)
}
