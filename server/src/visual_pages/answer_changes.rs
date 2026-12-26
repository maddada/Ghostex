//! What is different between the answers a page sent before and the ones it sends now, in the words
//! the agent gets (take_back.rs).

use serde_json::Value;

use super::questions::PageQuestion;

const NOTE_SUFFIX: &str = ghostex_gx_visual::questions::NOTE_SUFFIX;
const NOTES_KEY: &str = ghostex_gx_visual::questions::NOTES_KEY;
/// A text longer than this is not quoted whole when only a part of it changed.
const QUOTE_WHOLE_CHARS: usize = 200;

/// What changed, a line each, and the names of what did not.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Changes {
    pub(super) lines: Vec<String>,
    pub(super) unchanged: Vec<String>,
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => {
            let text = text.trim();
            text.is_empty() || text == ghostex_gx_visual::questions::SKIPPED
        }
        Value::Array(items) => items.iter().all(is_blank),
        Value::Object(fields) => fields.values().all(is_blank),
        _ => false,
    }
}

fn same(was: &Value, now: &Value) -> bool {
    match (was, now) {
        (Value::String(was), Value::String(now)) => was.trim() == now.trim(),
        // Ticks have no order of their own.
        (Value::Array(was), Value::Array(now)) => {
            was.len() == now.len() && was.iter().all(|item| now.contains(item))
        }
        _ => (is_blank(was) && is_blank(now)) || was == now,
    }
}

fn quoted(text: &str) -> String {
    format!("\u{201c}{}\u{201d}", text.trim())
}

/// A pick as words: the choice, the ticked choices, or "no answer".
fn picked(value: &Value) -> String {
    if is_blank(value) {
        return "no answer".to_string();
    }
    match value {
        Value::String(text) => quoted(text),
        Value::Array(items) => items.iter().map(picked).collect::<Vec<_>>().join(", "),
        Value::Bool(yes) => if *yes { "yes" } else { "no" }.to_string(),
        other => other.to_string(),
    }
}

/// The pictures of a text (`[Image #1](/path)`, as the kit and the chat box write them) and the text
/// without them.
fn split_pictures(text: &str) -> (Vec<String>, String) {
    let mut pictures = Vec::new();
    let mut words = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("[Image #") {
        let tail = &rest[at..];
        let found = tail.find("](").and_then(|open| {
            let number = &tail["[Image #".len()..open];
            let end = open + 2 + tail[open + 2..].find(')')?;
            (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| (tail[open + 2..end].to_string(), end + 1))
        });
        match found {
            Some((path, end)) => {
                words.push_str(&rest[..at]);
                pictures.push(path);
                rest = &tail[end..];
            }
            None => {
                let next = at + "[Image #".len();
                words.push_str(&rest[..next]);
                rest = &rest[next..];
            }
        }
    }
    words.push_str(rest);
    (
        pictures,
        words.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

/// The one stretch of words that differs: what left and what came.
fn differing_words(was: &str, now: &str) -> (String, String) {
    let (was, now): (Vec<&str>, Vec<&str>) = (was.split(' ').collect(), now.split(' ').collect());
    let start = was
        .iter()
        .zip(&now)
        .take_while(|(was, now)| was == now)
        .count();
    let end = was[start..]
        .iter()
        .rev()
        .zip(now[start..].iter().rev())
        .take_while(|(was, now)| was == now)
        .count();
    (
        was[start..was.len() - end].join(" "),
        now[start..now.len() - end].join(" "),
    )
}

/// How a text changed: its words, then its pictures.
fn text_changes(was: &str, now: &str) -> Vec<String> {
    let (old_pictures, old_words) = split_pictures(was);
    let (new_pictures, new_words) = split_pictures(now);
    let mut out = Vec::new();
    if old_words != new_words {
        out.push(if old_words.is_empty() {
            format!("added {}", quoted(&new_words))
        } else if new_words.is_empty() {
            format!("removed {}", quoted(&old_words))
        } else {
            let (gone, came) = differing_words(&old_words, &new_words);
            let short = |text: &str| text.chars().count() <= QUOTE_WHOLE_CHARS;
            match (gone.is_empty(), came.is_empty()) {
                (true, false) => format!("added {}", quoted(&came)),
                (false, true) => format!("removed {}", quoted(&gone)),
                _ if short(&old_words) && short(&new_words) => {
                    format!("was {}, now {}", quoted(&old_words), quoted(&new_words))
                }
                _ => format!("{} is now {}", quoted(&gone), quoted(&came)),
            }
        });
    }
    let missing = |from: &[String], other: &[String]| -> Vec<String> {
        from.iter()
            .filter(|path| !other.contains(path))
            .cloned()
            .collect()
    };
    for (word, paths) in [
        ("added", missing(&new_pictures, &old_pictures)),
        ("removed", missing(&old_pictures, &new_pictures)),
    ] {
        if !paths.is_empty() {
            let what = if paths.len() == 1 {
                "picture"
            } else {
                "pictures"
            };
            out.push(format!("{what} {word}: {}", paths.join(", ")));
        }
    }
    if out.is_empty() {
        // The same words and pictures in another order.
        out.push(format!("now {}", quoted(now)));
    }
    out
}

/// The question an answer's key belongs to, its name for the agent, and whether the key is a note.
fn describe(key: &str, questions: &[PageQuestion]) -> (String, bool) {
    let is_note = key != NOTES_KEY && key.ends_with(NOTE_SUFFIX);
    let question = questions
        .iter()
        .filter(|question| super::cards::belongs_to(key, &question.key))
        .max_by_key(|question| question.key.len());
    let Some(question) = question else {
        return (key.trim_end_matches(NOTE_SUFFIX).to_string(), is_note);
    };
    let title = question.title.trim();
    let title = if title.is_empty() {
        &question.key
    } else {
        title
    };
    let tag = question.tag.trim();
    let mut name =
        if tag.is_empty() || super::question_numbers::is_placeholder(tag) || title.starts_with(tag)
        {
            title.to_string()
        } else {
            format!("{tag} {title}")
        };
    // A note under one of the question's choices (`<key> · <choice> (note)`).
    if let Some(choice) = key
        .strip_prefix(question.key.as_str())
        .and_then(|rest| rest.strip_prefix(" \u{b7} "))
        .and_then(|rest| rest.strip_suffix(NOTE_SUFFIX))
    {
        name = format!("{name}, {choice}");
    }
    (name, is_note)
}

/// Whether the question under `key` is answered in words rather than with a pick.
fn is_text(key: &str, value: &Value, questions: &[PageQuestion]) -> bool {
    let picks = questions
        .iter()
        .find(|question| question.key == key)
        .is_some_and(|question| !question.choices.is_empty());
    !picks && value.is_string()
}

/// Compares the answers sent before with the ones sent now.
pub(super) fn changes(was: &Value, now: &Value, questions: &[PageQuestion]) -> Changes {
    let (Some(old), Some(new)) = (was.as_object(), now.as_object()) else {
        // A page with its own script that sends no object.
        return Changes {
            lines: if same(was, now) {
                Vec::new()
            } else {
                vec![format!("was {}, now {}", picked(was), picked(now))]
            },
            unchanged: Vec::new(),
        };
    };
    let mut keys: Vec<&String> = old.keys().collect();
    keys.extend(new.keys().filter(|key| !old.contains_key(*key)));
    // In the page's order, a question's pick before its notes.
    let place = |key: &str| {
        questions
            .iter()
            .position(|question| super::cards::belongs_to(key, &question.key))
            .unwrap_or(usize::MAX)
    };
    keys.sort_by_key(|key| (place(key), describe(key, questions).1));
    let mut out = Changes::default();
    let mut changed_names: Vec<String> = Vec::new();
    let mut same_names: Vec<String> = Vec::new();
    for key in keys {
        let was = old.get(key).unwrap_or(&Value::Null);
        let now = new.get(key).unwrap_or(&Value::Null);
        let (name, is_note) = describe(key, questions);
        if same(was, now) {
            // A note left empty both times is nothing to name; a question left open is.
            if !(is_note || key == NOTES_KEY) || !is_blank(now) {
                same_names.push(name);
            }
            continue;
        }
        let label = if is_note {
            format!("{name} (note)")
        } else {
            name.clone()
        };
        let texts = is_note
            || key == NOTES_KEY
            || is_text(key, was, questions)
            || is_text(key, now, questions);
        if let (true, Some(was), Some(now)) = (texts, text_of(was), text_of(now)) {
            for line in text_changes(was, now) {
                out.lines.push(format!("{label}: {line}"));
            }
        } else if let (Some(was), Some(now)) = (was.as_object(), now.as_object()) {
            // A row of menus: each menu by its name.
            let mut menus: Vec<&String> = was.keys().collect();
            menus.extend(now.keys().filter(|menu| !was.contains_key(*menu)));
            for menu in menus {
                let was = was.get(menu).unwrap_or(&Value::Null);
                let now = now.get(menu).unwrap_or(&Value::Null);
                if !same(was, now) {
                    out.lines.push(format!(
                        "{label}, {menu}: was {}, now {}",
                        picked(was),
                        picked(now)
                    ));
                }
            }
        } else {
            out.lines
                .push(format!("{label}: was {}, now {}", picked(was), picked(now)));
        }
        changed_names.push(name);
    }
    for name in same_names {
        if !changed_names.contains(&name) && !out.unchanged.contains(&name) {
            out.unchanged.push(name);
        }
    }
    out
}

/// A text answer, `""` for one left out or skipped.
fn text_of(value: &Value) -> Option<&str> {
    if is_blank(value) {
        return Some("");
    }
    value.as_str()
}
