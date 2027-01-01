//! Memory recall: when work reaches a GBot (a task handed to it, a routine run, a new chat with a
//! task), gxserver matches the task's words against the bot's topic notes and its archive and adds
//! one line naming the notes that may matter. No model call. `MEMORY.md` is not searched: it
//! already loads into every chat. Off with the bot's "Keeps memory on its own" switch.
//!
//! CDXC:GBots 2026-12-11 DECISION:
//! User (Q1254 "Build it: background pass"): "when a task or message reaches a GBot, Ghostex matches its words against the bot's topic notes and archive (no model call) and adds one line naming the notes that may matter." Supersedes the 2026-11-09 Q-C A rule "no automatic recall" (memory/mod.rs) for the moment a task arrives; messages the user types into a chat are left as typed.

use std::collections::HashSet;
use std::path::Path;

use super::entries::parse;
use super::topics;
use crate::gbots::folder::bot_folder;
use crate::gbots::record::Bot;
use crate::paths::GxserverPaths;

/// How every recall line starts, so a message is never given two.
pub(crate) const RECALL_PREFIX: &str = "From your memory, may matter here:";
const TOPICS_SHOWN: usize = 3;
const ARCHIVE_SHOWN: usize = 2;
const ARCHIVE_NOTE_MAX_CHARS: usize = 140;
const ARCHIVE_FILE: &str = "memory/archive.md";

const STOP_WORDS: &[&str] = &[
    "about",
    "after",
    "again",
    "also",
    "because",
    "been",
    "before",
    "being",
    "could",
    "does",
    "done",
    "each",
    "from",
    "have",
    "into",
    "just",
    "like",
    "make",
    "more",
    "need",
    "only",
    "other",
    "over",
    "please",
    "same",
    "should",
    "some",
    "such",
    "than",
    "that",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "very",
    "want",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "will",
    "with",
    "would",
    "your",
    "you're",
    "here",
    "today",
    "assignment",
    "gbots",
    "ghostex",
    "task",
    "work",
    "message",
    "final",
    "report",
    "routine",
    "handed",
    "answer",
];

/// The task's distinct words worth matching: four letters or more, not a filler word.
fn words(text: &str) -> HashSet<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 4 && !STOP_WORDS.contains(&word.as_str()))
        .collect()
}

fn overlap(task: &HashSet<String>, text: &str) -> usize {
    words(text).intersection(task).count()
}

fn clipped(text: &str) -> String {
    if text.chars().count() <= ARCHIVE_NOTE_MAX_CHARS {
        return text.to_string();
    }
    let cut: String = text.chars().take(ARCHIVE_NOTE_MAX_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The recall line for `task` from the memory in `folder`, if any note matches.
pub(crate) fn line_for(folder: &Path, task: &str) -> Option<String> {
    let wanted = words(task);
    if wanted.is_empty() {
        return None;
    }
    let mut scored: Vec<(usize, topics::Topic)> = topics::list(folder)
        .into_iter()
        .filter_map(|topic| {
            let head = format!("{} {} {}", topic.stem, topic.title, topic.description);
            let body = std::fs::read_to_string(&topic.path).unwrap_or_default();
            // Its name or description naming the task's words counts double.
            let score = overlap(&wanted, &head) * 2 + overlap(&wanted, &body);
            (score >= 2).then_some((score, topic))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.stem.cmp(&b.1.stem)));
    let mut parts: Vec<String> = scored
        .iter()
        .take(TOPICS_SHOWN)
        .map(|(_, topic)| format!("memory/{}.md ({})", topic.stem, topic.title))
        .collect();
    let archive = std::fs::read_to_string(folder.join(ARCHIVE_FILE)).unwrap_or_default();
    let mut notes: Vec<(usize, String)> = parse(&archive)
        .into_iter()
        .filter(|entry| !entry.struck)
        .filter_map(|entry| {
            let score = overlap(&wanted, &entry.text);
            (score >= 2).then(|| (score, clipped(&entry.text)))
        })
        .collect();
    notes.sort_by(|a, b| b.0.cmp(&a.0));
    parts.extend(
        notes
            .into_iter()
            .take(ARCHIVE_SHOWN)
            .map(|(_, text)| format!("archived note \"{text}\"")),
    );
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "{RECALL_PREFIX} {}. Read what fits before you start.",
        parts.join("; ")
    ))
}

/// The recall line for `task`, when `bot` keeps memory on its own and a note matches.
pub(crate) fn recall_line(paths: &GxserverPaths, bot: &Bot, task: &str) -> Option<String> {
    if !bot.memory_enabled || task.contains(RECALL_PREFIX) {
        return None;
    }
    line_for(&bot_folder(paths, &bot.bot_id), task)
}

/// `message` with the recall line for `task` after it (`task` is what the words are matched on,
/// without the wrapping a message may add).
pub(crate) fn with_recall(paths: &GxserverPaths, bot: &Bot, task: &str, message: &str) -> String {
    if message.contains(RECALL_PREFIX) {
        return message.to_string();
    }
    match recall_line(paths, bot, task) {
        Some(line) => format!("{}\n\n{line}", message.trim_end()),
        None => message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_queue_runtime::ghostex_mark_check::shows;

    #[test]
    fn a_chat_shows_the_task_without_the_recall_line() {
        let folder = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(folder.path().join("memory")).expect("memory folder");
        std::fs::write(
            folder.path().join("memory/vendors.md"),
            "# Vendors\n\nAcme and Globex are the two vendors we compare.\n",
        )
        .expect("topic");
        let task = "Compare the vendors Acme and Globex.";
        let line = line_for(folder.path(), task).expect("a recall line");
        shows(&format!("{task}\n\n{line}"), task);
    }
}
