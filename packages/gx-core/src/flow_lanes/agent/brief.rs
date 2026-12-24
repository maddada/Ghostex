//! The lanes as the model reads them: numbered (`L1`), with their projects and what their last
//! chats were about.

use std::collections::HashSet;

use super::super::list::{FlowChat, FlowLane};

/// Lanes one question lists, the ones used last. More than this is more than anybody keeps in use.
const MOST_LANES: usize = 120;
/// Titles a lane is told by, fewer when the question would get too long.
const TITLES: [usize; 4] = [4, 2, 1, 0];
const TITLE_CHARS: usize = 60;
const NAME_CHARS: usize = 60;
const PROJECTS: usize = 6;

/// Names every coordinator starts with, which say nothing about its lane.
const SAYS_NOTHING: [&str; 4] = ["coordinator", "new chat", "chat", "untitled"];

/// The lanes of one question, by their numbers in it.
pub(super) struct LaneBrief<'a> {
    lanes: Vec<&'a FlowLane>,
    titles: usize,
}

impl<'a> LaneBrief<'a> {
    /// The lanes used last, as many as `chars` has room for.
    pub(super) fn new(lanes: impl Iterator<Item = &'a FlowLane>, chars: usize) -> Self {
        let mut lanes: Vec<&FlowLane> = lanes.collect();
        lanes.sort_by(|left, right| {
            right
                .last_used_ms
                .cmp(&left.last_used_ms)
                .then_with(|| left.id.cmp(&right.id))
        });
        lanes.truncate(MOST_LANES);
        let mut brief = Self { lanes, titles: 0 };
        for titles in TITLES {
            brief.titles = titles;
            if brief.text(|_| "").len() <= chars {
                return brief;
            }
        }
        while !brief.lanes.is_empty() && brief.text(|_| "").len() > chars {
            brief.lanes.pop();
        }
        brief
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }

    pub(super) fn lanes(&self) -> &[&'a FlowLane] {
        &self.lanes
    }

    /// `L3` for the lane's id.
    pub(super) fn label(&self, lane: &str) -> Option<String> {
        let at = self.lanes.iter().position(|known| known.id == lane)?;
        Some(format!("L{}", at + 1))
    }

    /// One line per lane; `note` adds a word to the ones it has one for.
    pub(super) fn text(&self, note: impl Fn(&FlowLane) -> &'static str) -> String {
        let mut text = String::new();
        for (at, lane) in self.lanes.iter().enumerate() {
            text.push_str(&format!("L{}. {}", at + 1, plain(&lane.name, NAME_CHARS)));
            text.push_str(note(lane));
            let projects: Vec<String> = lane
                .projects
                .iter()
                .filter(|project| project.label != lane.name)
                .take(PROJECTS)
                .map(|project| plain(&project.label, NAME_CHARS))
                .collect();
            if !projects.is_empty() {
                text.push_str(&format!(" (projects: {})", projects.join(", ")));
            }
            let titles = last_titles(lane, self.titles);
            if !titles.is_empty() {
                text.push_str(&format!(": {}", titles.join("; ")));
            }
            text.push('\n');
        }
        text
    }
}

/// The lane number `L3` or `3` says, from 0.
pub(super) fn numbered(letter: char, text: &str) -> Option<usize> {
    let text = text.trim().trim_end_matches('.');
    let digits = text
        .strip_prefix(letter)
        .or_else(|| text.strip_prefix(letter.to_ascii_lowercase()))
        .unwrap_or(text);
    digits.trim().parse::<usize>().ok()?.checked_sub(1)
}

/// What the lane's last chats were about, threads included, each once.
fn last_titles(lane: &FlowLane, most: usize) -> Vec<String> {
    fn add<'a>(out: &mut Vec<&'a FlowChat>, chat: &'a FlowChat) {
        out.push(chat);
        chat.threads.iter().for_each(|thread| add(out, thread));
    }
    let mut chats = Vec::new();
    for chat in lane.coordinator.iter().chain(&lane.chats) {
        add(&mut chats, chat);
    }
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.last_used_ms));
    let mut said: HashSet<String> = HashSet::from([lane.name.to_lowercase()]);
    chats
        .into_iter()
        .map(|chat| plain(&chat.title, TITLE_CHARS))
        .filter(|title| {
            let title = title.to_lowercase();
            !title.is_empty() && !SAYS_NOTHING.contains(&title.as_str()) && said.insert(title)
        })
        .take(most)
        .collect()
}

/// `text` on one line of at most `most` characters, without the sign the answers are split at.
pub(super) fn plain(text: &str, most: usize) -> String {
    let line = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/");
    if line.chars().count() <= most {
        return line;
    }
    let cut: String = line.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// The parts of an answer's line, split at `|`, without the marks a model likes to put around
/// them.
pub(super) fn parts(line: &str) -> Vec<&str> {
    line.trim()
        .trim_start_matches(['-', '*', '•', ' '])
        .split('|')
        .map(|part| part.trim().trim_matches(['`', '*', '"', '\'', ' ']))
        .collect()
}
