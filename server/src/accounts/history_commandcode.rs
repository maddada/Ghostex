//! Command Code's token counts for the Usage window (usage_summary.rs): read from the conversation
//! logs it keeps on the computer, never from its servers.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! UNVERIFIED (no Command Code log on the computer this was written on; from the 1.95.0 package).
//! Command Code keeps `<home>/.commandcode/projects/<key>/<conversation>.jsonl` (beside
//! `.checkpoints.jsonl`, `.prompts.jsonl` and other side files, not read) in Pi's tree format:
//! a `session` line, then entries with `id` and `parentId`. An answer is an assistant `message`
//! entry with `usage` (`inputTokens` includes the cache reads and writes, `cacheReadTokens`,
//! `cacheWriteTokens`, `outputTokens`, and `costUsd`, Command Code's own estimate, missing for a
//! model it has no price for) and `model`. Answers the user rewound stay in the file off the
//! active branch, which runs back from the file's last entry; like Command Code's own `/stats`,
//! only that branch counts, so the file is read whole whenever it changes. A fork copies entries
//! with their `meta.messageId`, which keys a record so it counts once.
//! SEE-ALSO: session_chat_commandcode.rs (the same folders), session_chat_decode_commandcode.rs.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde_json::Value;

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

/// A conversation log bigger than this is not read.
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// What one log line says that Usage needs; the rest of the line (the message's text, tool
/// calls) is dropped as soon as it is read.
enum Line {
    Session(String),
    ModelChange(String),
    Answer(Answer),
    Other,
}

struct Answer {
    at: DateTime<Utc>,
    message_id: Option<String>,
    model: Option<String>,
    parts: Parts,
    cost: Option<f64>,
}

struct Node {
    id: Option<String>,
    parent: Option<String>,
    line: Line,
}

fn node(record: &Value) -> Node {
    let id = text(&record["id"]).map(str::to_owned);
    let parent = text(&record["parentId"]).map(str::to_owned);
    let line = match record["type"].as_str().unwrap_or_default() {
        "session" => Line::Session(id.clone().unwrap_or_default()),
        "model_change" => {
            text(&record["model"]).map_or(Line::Other, |model| Line::ModelChange(model.to_owned()))
        }
        "message" => answer(record).map_or(Line::Other, Line::Answer),
        _ => Line::Other,
    };
    Node { id, parent, line }
}

fn answer(record: &Value) -> Option<Answer> {
    let message = &record["message"];
    let usage = if record["usage"].is_object() {
        &record["usage"]
    } else {
        &message["usage"]
    };
    if !usage.is_object()
        || message["role"]
            .as_str()
            .is_some_and(|role| role != "assistant")
    {
        return None;
    }
    let cache_read = number(usage, "cacheReadTokens");
    let cache_write = number(usage, "cacheWriteTokens");
    let parts = Parts {
        input: number(usage, "inputTokens")
            .saturating_sub(cache_read)
            .saturating_sub(cache_write),
        cache_read,
        cache_write,
        output: number(usage, "outputTokens"),
    };
    if parts.input + parts.cache_read + parts.cache_write + parts.output == 0 {
        return None;
    }
    let at = text(&record["timestamp"])
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())?
        .with_timezone(&Utc);
    Some(Answer {
        at,
        message_id: text(&message["meta"]["messageId"])
            .or_else(|| text(&record["meta"]["messageId"]))
            .map(str::to_owned),
        model: text(&record["model"])
            .or_else(|| text(&message["model"]))
            .map(str::to_owned),
        parts,
        // A 0 is not taken as free: Command Code may leave a model it has no price for at 0.
        cost: usage["costUsd"].as_f64().filter(|cost| *cost > 0.0),
    })
}

/// The ids on the branch that ends at the file's last entry (the last line with an id that is
/// not the session line), or None when a parent is missing (a line that did not parse), in which
/// case nothing is left out.
fn active_branch(nodes: &[Node]) -> Option<HashSet<&str>> {
    let tree = || {
        nodes
            .iter()
            .filter(|node| !matches!(node.line, Line::Session(_)))
    };
    let parents: HashMap<&str, Option<&str>> = tree()
        .filter_map(|node| Some((node.id.as_deref()?, node.parent.as_deref())))
        .collect();
    let mut current = tree().rev().find_map(|node| node.id.as_deref());
    let mut branch = HashSet::new();
    while let Some(id) = current {
        if !branch.insert(id) {
            break;
        }
        current = match parents.get(id) {
            Some(parent) => *parent,
            None => return None,
        };
    }
    Some(branch)
}

/// Every answer on the conversation's active branch.
pub(super) fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("Command Code log too large"));
    }
    let mut reader = BufReader::new(file);
    let mut nodes = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        // A last line without its newline may still be being written; it is read next time.
        if line.last() != Some(&b'\n') {
            break;
        }
        if let Ok(record) = serde_json::from_slice::<Value>(&line) {
            nodes.push(node(&record));
        }
    }
    let session = nodes
        .iter()
        .find_map(|node| match &node.line {
            Line::Session(id) if !id.is_empty() => Some(id.clone()),
            _ => None,
        })
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let branch = active_branch(&nodes);
    let on_branch = |node: &Node| {
        branch
            .as_ref()
            .is_none_or(|branch| node.id.as_deref().is_some_and(|id| branch.contains(id)))
    };
    let mut model = String::new();
    let mut found = Vec::new();
    for node in &nodes {
        if !on_branch(node) {
            continue;
        }
        let answer = match &node.line {
            Line::ModelChange(changed) => {
                model = changed.clone();
                continue;
            }
            Line::Answer(answer) => answer,
            _ => continue,
        };
        let key = match &answer.message_id {
            Some(message_id) => format!("commandcode:{message_id}"),
            None => format!(
                "commandcode:{session}:{}:{}",
                node.id.as_deref().unwrap_or_default(),
                answer.at.timestamp_millis()
            ),
        };
        found.push(Entry {
            key,
            day: answer.at.with_timezone(&Local).date_naive(),
            tokens: answer.parts.input
                + answer.parts.cache_read
                + answer.parts.cache_write
                + answer.parts.output,
            sidechain: false,
            at: answer.at.timestamp(),
            model: answer.model.clone().unwrap_or_else(|| model.clone()),
            session: session.clone(),
            parts: answer.parts,
            own_cost: answer.cost,
        });
    }
    Ok(found)
}

/// Every conversation log `scope` counts that was written to on or after `first`; side files
/// (`<id>.checkpoints.jsonl` and the like) are left out.
pub(super) fn log_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let root = crate::resume_lookup::home_dir()
        .join(".commandcode")
        .join("projects");
    let (mut files, partial) = super::history::jsonl_files(vec![root], false, scope, first);
    files.retain(|path, _| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| !stem.contains('.'))
    });
    (files, partial)
}
