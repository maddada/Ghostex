//! The last lines a worktree's setup command printed while it runs, by the worktree's folder, so
//! the new chat's setup card can show it moving (`server/worktree_ops/draft_worktree.rs` reads it
//! into each step of a move).
//!
//! CDXC:Worktrees 2026-12-03 DECISION:
//! User (Q5409, "Worktree setup progress card", Build now on 28 Nov and again on 3 Dec): starting
//! a chat in a new worktree shows each setup step (create the worktree, the project's setup
//! command, start the agent) with its time and the last lines of output, instead of the one line
//! "Creating a worktree from main", because a long setup command looked frozen. The look is the
//! Cloud Box start card's, steps only at first, with a chevron on the running step that opens its
//! last 3 lines of output (User, Q5903 "Steps with output": "A but make it look like B by default
//! until i click on chevron to expand the current step").
//! Only the tail is kept, never the whole output, and only while the command runs plus a short
//! while after, so nothing here grows with a chatty command.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How many lines the card shows.
pub(crate) const TAIL_LINES: usize = 3;
/// A line longer than this is cut, so one minified line can't fill the card.
const LINE_CHARS: usize = 200;
/// A finished command's tail stays readable this long (a failed step shows it).
const KEEP_AFTER_END: Duration = Duration::from_secs(10 * 60);

struct Tail {
    lines: VecDeque<String>,
    ended: Option<Instant>,
}

fn tails() -> &'static Mutex<HashMap<String, Tail>> {
    static TAILS: OnceLock<Mutex<HashMap<String, Tail>>> = OnceLock::new();
    TAILS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One line could be anything the command printed; the card shows it as plain text, so control
/// characters and colour codes are dropped.
fn clean_line(line: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            // An escape sequence: `ESC [ ... letter`, or a two-character one.
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        if ch == '\t' {
            out.push(' ');
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    let trimmed = out.trim_end();
    if trimmed.trim().is_empty() {
        return None;
    }
    Some(if trimmed.chars().count() > LINE_CHARS {
        let mut cut: String = trimmed.chars().take(LINE_CHARS - 1).collect();
        cut.push('…');
        cut
    } else {
        trimmed.to_string()
    })
}

/// A setup command starts in `folder`: its earlier tail goes.
pub(crate) fn begin(folder: &str) {
    if let Ok(mut tails) = tails().lock() {
        tails.retain(|_, tail| tail.ended.is_none_or(|at| at.elapsed() < KEEP_AFTER_END));
        tails.insert(
            folder.to_string(),
            Tail {
                lines: VecDeque::new(),
                ended: None,
            },
        );
    }
}

/// One line the setup command in `folder` printed.
pub(crate) fn push_line(folder: &str, line: &str) {
    let Some(line) = clean_line(line) else {
        return;
    };
    if let Ok(mut tails) = tails().lock() {
        if let Some(tail) = tails.get_mut(folder) {
            tail.lines.push_back(line);
            while tail.lines.len() > TAIL_LINES {
                tail.lines.pop_front();
            }
        }
    }
}

/// The setup command in `folder` ended.
pub(crate) fn end(folder: &str) {
    if let Ok(mut tails) = tails().lock() {
        if let Some(tail) = tails.get_mut(folder) {
            tail.ended = Some(Instant::now());
        }
    }
}

/// The last lines the setup command in `folder` printed, oldest first.
pub(crate) fn tail(folder: &str) -> Vec<String> {
    tails()
        .lock()
        .ok()
        .and_then(|tails| {
            tails
                .get(folder)
                .map(|tail| tail.lines.iter().cloned().collect())
        })
        .unwrap_or_default()
}
