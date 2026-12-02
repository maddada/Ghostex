//! CDXC:AgentProviders 2026-11-28 DECISION:
//! User: Command Code's chat shows the model it is running now and switches it from the chat, with the reasoning efforts that model offers. Command Code caches its model catalog (`~/.commandcode/cache/model-catalog/v1/*.json`, each model's `id`, `name` and `reasoningEfforts`), so the lineup is read from that file instead of starting the CLI. The model and effort in effect are the last ones the session's transcript recorded (`model_change`, `effort_change`, and each reply's `model` and `effort`); before the first message they are Command Code's own defaults in `~/.commandcode/config.json` (`model`, `reasoningEffort[<model>]`), which `/model` and `/effort` also write.
//! SEE-ALSO: server/src/session_chat_commandcode_picker.rs types a pick, packages/gx-chat-core/src/menus/option_catalog.rs builds the menu from this catalog.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::server::read_runtime_text;
use crate::session_chat_options::{
    SessionChatDetectedChoice, SessionChatDetectedSelection, SessionChatOptionEvidence,
};

/// Command Code's reasoning levels, lowest first; the menu lists a model's levels in this order.
const COMMANDCODE_EFFORTS: [&str; 6] = ["off", "low", "medium", "high", "xhigh", "max"];
const CATALOG_UPDATED_AT: &str = "2026-11-28";

fn commandcode_home() -> PathBuf {
    crate::resume_lookup::home_dir().join(".commandcode")
}

/// The newest cached catalog file.
fn catalog_file() -> Option<(PathBuf, SystemTime)> {
    std::fs::read_dir(commandcode_home().join("cache/model-catalog/v1"))
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json"))
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?.modified().ok()?)))
        .max_by_key(|(_, modified)| *modified)
}

static CATALOG: Mutex<Option<(PathBuf, SystemTime, Option<String>, Option<Value>)>> =
    Mutex::new(None);

/// The chat's model catalog for Command Code, rebuilt only when the cached file or default model
/// changes.
pub(crate) fn commandcode_model_catalog() -> Option<Value> {
    let (path, modified) = catalog_file()?;
    let default_model = configured_model();
    if let Ok(cache) = CATALOG.lock() {
        if let Some((cached_path, cached_at, cached_default, catalog)) = cache.as_ref() {
            if *cached_path == path && *cached_at == modified && *cached_default == default_model {
                return catalog.clone();
            }
        }
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return None;
    };
    let catalog = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|file| build_catalog(&file, default_model.as_deref()));
    if let Ok(mut cache) = CATALOG.lock() {
        *cache = Some((path, modified, default_model, catalog.clone()));
    }
    catalog
}

/// The cached catalog's `body.data` as the chat's catalog document: one row per visible model,
/// in the order and groups `commandcode --list-models` shows (`display.order`, `display.group`),
/// with the levels it takes in Command Code's order.
fn build_catalog(file: &Value, default: Option<&str>) -> Option<Value> {
    let mut models: Vec<&Value> = file.pointer("/body/data")?.as_array()?.iter().collect();
    models.sort_by_key(|model| {
        model
            .pointer("/display/order")
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX)
    });
    let mut groups: Vec<Value> = Vec::new();
    let mut seen_groups: Vec<String> = Vec::new();
    let mut all_efforts: Vec<&str> = Vec::new();
    let mut rows = Vec::new();
    for model in models {
        if model.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(id) = model
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let display = |key: &str| {
            model
                .pointer(&format!("/display/{key}"))
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        };
        let group = display("group")
            .or_else(|| id.split_once('/').map(|(provider, _)| provider))
            .unwrap_or("Other");
        if !seen_groups.iter().any(|seen| seen == group) {
            seen_groups.push(group.to_string());
            groups.push(json!({ "id": group, "label": group }));
        }
        let offered: Vec<&str> = model
            .get("reasoningEfforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let efforts: Vec<&str> = COMMANDCODE_EFFORTS
            .iter()
            .copied()
            .filter(|level| offered.contains(level))
            .collect();
        for effort in &efforts {
            if !all_efforts.contains(effort) {
                all_efforts.push(effort);
            }
        }
        let is_default = default == Some(id);
        let mut row = json!({
            "value": id,
            "label": display("label")
                .or_else(|| model.get("name").and_then(Value::as_str))
                .unwrap_or(id),
            "description": display("description").unwrap_or(id),
            "default": is_default,
            "efforts": efforts,
            "group": group,
        });
        if let Some(tokens) = model.get("context_length").and_then(Value::as_u64) {
            row["contextWindow"] = json!(tokens);
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return None;
    }
    let efforts: Vec<&str> = COMMANDCODE_EFFORTS
        .iter()
        .copied()
        .filter(|level| all_efforts.contains(level))
        .collect();
    let mut agent = Map::new();
    agent.insert("name".into(), json!("Command Code"));
    agent.insert("efforts".into(), json!(efforts));
    agent.insert("groups".into(), Value::Array(groups));
    agent.insert("models".into(), Value::Array(rows));
    Some(json!({
        "schemaVersion": 1,
        "updatedAt": CATALOG_UPDATED_AT,
        "effortLabels": {},
        "agents": { "command-code": Value::Object(agent) },
    }))
}

fn read_config() -> Option<Value> {
    serde_json::from_slice(&std::fs::read(commandcode_home().join("config.json")).ok()?).ok()
}

/// Command Code's default model (`config.json` `model`), which a new session starts on.
pub(crate) fn configured_model() -> Option<String> {
    read_config()?
        .get("model")?
        .as_str()
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

/// The level Command Code keeps for `model` (`config.json` `reasoningEffort[<model>]`).
pub(crate) fn configured_effort(model: &str) -> Option<String> {
    read_config()?
        .get("reasoningEffort")?
        .get(model)?
        .as_str()
        .filter(|effort| !effort.is_empty())
        .map(str::to_string)
}

type RecordedSelection = (Option<String>, Option<String>);

/// What one transcript recorded up to `parsed_to`, and the file as it was then.
#[derive(Clone)]
struct RecordedTranscript {
    version: (u64, Option<SystemTime>),
    parsed_to: u64,
    selection: RecordedSelection,
}

static RECORDED: Mutex<Option<std::collections::HashMap<PathBuf, RecordedTranscript>>> =
    Mutex::new(None);

/// The model and effort a Command Code transcript last recorded: `model_change` and
/// `effort_change` entries, and the `model` and `effort` each reply carries. The chat asks for
/// every reading of the session's options, and a model pick asks many times a second while it
/// waits for Command Code to record it, so an unchanged file is not read, and a file that grew is
/// read from where the last reading ended (Command Code only appends once the file exists).
pub(crate) fn transcript_model_and_effort(path: &Path) -> RecordedSelection {
    let Ok(version) = std::fs::metadata(path).map(|meta| (meta.len(), meta.modified().ok())) else {
        return (None, None);
    };
    let cached = RECORDED
        .lock()
        .ok()
        .and_then(|cache| cache.as_ref()?.get(path).cloned());
    if let Some(cached) = cached.as_ref().filter(|cached| cached.version == version) {
        return cached.selection.clone();
    }
    let (start, mut selection) = match cached {
        Some(cached) if cached.version.0 < version.0 => (cached.parsed_to, cached.selection),
        _ => (0, (None, None)),
    };
    let Ok(parsed_to) = fold_transcript_records(path, start, &mut selection) else {
        return selection;
    };
    if let Ok(mut cache) = RECORDED.lock() {
        let cache = cache.get_or_insert_with(Default::default);
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(
            path.to_path_buf(),
            RecordedTranscript {
                version,
                parsed_to,
                selection: selection.clone(),
            },
        );
    }
    selection
}

/// Folds the complete lines of `path` from byte `start` into `selection`; answers where the last
/// complete line ended.
fn fold_transcript_records(
    path: &Path,
    start: u64,
    selection: &mut RecordedSelection,
) -> std::io::Result<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let Some(last_newline) = bytes.iter().rposition(|byte| *byte == b'\n') else {
        return Ok(start);
    };
    let complete = last_newline + 1;
    for record in String::from_utf8_lossy(&bytes[..complete])
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let text = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        match record.get("type").and_then(Value::as_str) {
            Some("model_change") => selection.0 = text("model").or(selection.0.take()),
            Some("effort_change") => selection.1 = text("effort").or(selection.1.take()),
            Some("message") => {
                selection.0 = text("model").or(selection.0.take());
                selection.1 = text("effort").or(selection.1.take());
            }
            _ => {}
        }
    }
    Ok(start + complete as u64)
}

/// The stored reading of a Command Code session: the lineup, and the model and effort in effect.
pub fn read_commandcode_selection(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> Option<SessionChatDetectedSelection> {
    let catalog = commandcode_model_catalog();
    let session = repository.get_session(project_id, session_id).ok()??;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        crate::session_chat::SessionChatTranscriptAgent::CommandCode,
        read_runtime_text(&session, "agentSessionId").as_deref(),
        read_runtime_text(&session, "agentSessionPath").as_deref(),
    );
    let (recorded_model, recorded_effort) = path
        .as_deref()
        .map(transcript_model_and_effort)
        .unwrap_or((None, None));
    let (model, model_source) = match recorded_model {
        Some(model) => (Some(model), SessionChatOptionEvidence::Transcript),
        None => (configured_model(), SessionChatOptionEvidence::Launch),
    };
    let effort = recorded_effort.or_else(|| model.as_deref().and_then(configured_effort));
    if catalog.is_none() && model.is_none() {
        return None;
    }
    let label = |value: &str| {
        catalog
            .as_ref()
            .and_then(|catalog| catalog.pointer("/agents/command-code/models")?.as_array())
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row.get("value").and_then(Value::as_str) == Some(value))
            })
            .and_then(|row| row.get("label")?.as_str().map(str::to_string))
            .unwrap_or_else(|| value.to_string())
    };
    Some(SessionChatDetectedSelection {
        model: model.map(|value| SessionChatDetectedChoice {
            label: label(&value),
            value,
            source: model_source,
        }),
        effort: effort.map(|value| SessionChatDetectedChoice {
            label: value.clone(),
            value,
            source: model_source,
        }),
        model_catalog: catalog,
        ..SessionChatDetectedSelection::default()
    })
}
