//! Where a Claude conversation goes back to when a safety check stopped it: before the message that was stopped, or, in a long job, before the last step.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! Claude never says what set the check off, and the row it stopped at names no reason. What came last is the best guess: a turn stopped before any tool ran was stopped by its message, one stopped later by what the last tool brought back. Tried on Claude Code 2.1.358: with that step still in the conversation the next message is stopped too, and `--resume-session-at` the row before it loads the earlier steps without it. A row that calls a tool can't be that row (Claude answers the call with an error), so a step goes back whole, from the first row of the answer that called its tools.

use std::io::{Read, Seek, SeekFrom};

use super::*;

/// How much of the transcript's end is read first; it grows fourfold until the step is in it.
const FIRST_READ_BYTES: u64 = 4 * 1024 * 1024;

/// What going back takes out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StoppedPart {
    /// The message, with its text as it was typed.
    Message { text: String },
    /// Only the last step of the work on a message.
    LastStep,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoppedAt {
    /// The row the conversation ends on afterwards; `None` before its first message.
    pub(crate) leaf_id: Option<String>,
    pub(crate) part: StoppedPart,
}

/// What a row is to the search. `Skip` rows (attachments, notices, hidden notes) say nothing.
enum Kind {
    Prompt(String),
    /// A turn Ghostex or Claude started itself, such as a finished background task.
    Note,
    /// What a compaction left.
    Summary,
    Result,
    /// Part of an answer, by the answer's id: Claude writes one row per block.
    Answer(String),
    Skip,
}

struct Row {
    parent: Option<String>,
    kind: Kind,
    /// The note a restarted Claude writes.
    start_hook: bool,
}

enum Search {
    Found(StoppedAt),
    /// The conversation starts, or was compacted, right there.
    Nothing,
    /// The rows read so far end first.
    NeedsMore,
}

/// Where the conversation in `path` was stopped. BLOCKING.
pub(crate) fn stopped_at(path: &Path) -> Option<StoppedAt> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut window = FIRST_READ_BYTES;
    loop {
        let start = len.saturating_sub(window);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = Vec::new();
        (&mut file).take(len - start).read_to_end(&mut bytes).ok()?;
        let (rows, leaf) = read_rows(&String::from_utf8_lossy(&bytes), start > 0);
        match search(&rows, leaf) {
            Search::Found(found) => return Some(found),
            Search::Nothing => return None,
            Search::NeedsMore if start == 0 => return None,
            Search::NeedsMore => window = window.saturating_mul(4),
        }
    }
}

/// Whether the conversation in `path` went on after `offset`, more than the notes a resumed Claude
/// writes on its own. BLOCKING.
pub(crate) fn went_on_since(path: &Path, offset: u64) -> bool {
    let read = || {
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        Some(read_rows(&String::from_utf8_lossy(&bytes), false).0)
    };
    read().is_some_and(|rows| rows.values().any(|row| !matches!(row.kind, Kind::Skip)))
}

fn read_rows(text: &str, cut: bool) -> (HashMap<String, Row>, Option<String>) {
    let mut rows = HashMap::new();
    let mut leaf = None;
    for line in text.lines().skip(usize::from(cut)) {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if record.get("isSidechain") == Some(&Value::Bool(true)) {
            continue;
        }
        let field = |key: &str| record.get(key).and_then(Value::as_str);
        let (Some(id), Some(row_type)) = (field("uuid"), field("type")) else {
            continue;
        };
        if !matches!(row_type, "user" | "assistant" | "system" | "attachment") {
            continue;
        }
        rows.insert(
            id.to_string(),
            Row {
                parent: field("parentUuid").map(str::to_string),
                kind: kind_of(&record, row_type, line),
                start_hook: record
                    .pointer("/attachment/hookEvent")
                    .and_then(Value::as_str)
                    == Some("SessionStart"),
            },
        );
        leaf = Some(id.to_string());
    }
    (rows, leaf)
}

fn kind_of(record: &Value, row_type: &str, line: &str) -> Kind {
    let is = |key: &str| record.get(key) == Some(&Value::Bool(true));
    match row_type {
        "assistant" if !is("isApiErrorMessage") => Kind::Answer(
            record
                .pointer("/message/id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
        "user" if is("isCompactSummary") => Kind::Summary,
        "user" if is("isMeta") => Kind::Skip,
        "user" => {
            let has_result = record
                .pointer("/message/content")
                .and_then(Value::as_array)
                .is_some_and(|blocks| {
                    blocks.iter().any(|block| {
                        block.get("type").and_then(Value::as_str) == Some("tool_result")
                    })
                });
            if has_result {
                return Kind::Result;
            }
            decode_claude_transcript_line_as_typed(line, "")
                .and_then(|message| claude_rewind_prompt_text(&message))
                .map_or(Kind::Note, Kind::Prompt)
        }
        _ => Kind::Skip,
    }
}

/// The last step, while its rows are walked from the newest up.
#[derive(Default)]
struct Step {
    answer: Option<String>,
    parent: Option<String>,
}

fn search(rows: &HashMap<String, Row>, leaf: Option<String>) -> Search {
    // Those notes stand after an earlier stopped message, which would show again (`row_before`).
    let found = |mut leaf_id: Option<String>, part: StoppedPart| {
        while let Some(above) = leaf_id
            .as_ref()
            .and_then(|id| rows.get(id))
            .filter(|row| row.start_hook)
            .and_then(|row| row.parent.clone())
        {
            leaf_id = Some(above);
        }
        Search::Found(StoppedAt { leaf_id, part })
    };
    let mut step: Option<Step> = None;
    let mut cursor = leaf;
    while let Some(id) = cursor {
        let Some(row) = rows.get(&id) else {
            return Search::NeedsMore;
        };
        match (&mut step, &row.kind) {
            (_, Kind::Skip) => {}
            // The first step goes with its message: nothing else would be left of the work.
            (_, Kind::Prompt(text)) => {
                return found(
                    row.parent.clone(),
                    StoppedPart::Message { text: text.clone() },
                )
            }
            (None, Kind::Note) => return found(row.parent.clone(), StoppedPart::LastStep),
            (None, Kind::Summary) => return Search::Nothing,
            (None, Kind::Result) => step = Some(Step::default()),
            // An answer that was cut off before it called a tool.
            (None, Kind::Answer(_)) => {}
            (Some(step), Kind::Result) if step.answer.is_none() => {}
            (Some(step), Kind::Answer(answer))
                if step.answer.as_ref().is_none_or(|known| known == answer) =>
            {
                step.answer = Some(answer.clone());
                step.parent = row.parent.clone();
            }
            // Something earlier than the step: it stays.
            (Some(step), _) => return found(step.parent.take(), StoppedPart::LastStep),
        }
        cursor = row.parent.clone();
    }
    Search::Nothing
}
