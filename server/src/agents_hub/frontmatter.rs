//! Reading and changing a SKILL.md's front matter and a skill's `agents/openai.yaml`, line by
//! line, so everything else in the files stays as the author wrote it.

use std::fs;
use std::path::Path;

/// The front matter's lines (between the first two `---` lines), if the file has any.
fn front_matter(text: &str) -> Option<Vec<&str>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let body: Vec<&str> = lines.take_while(|line| line.trim_end() != "---").collect();
    Some(body)
}

/// The value of `key:` in the front matter. One that runs over several lines, folded (`>-`, `|`) or
/// not, is joined into one.
pub(crate) fn value(text: &str, key: &str) -> Option<String> {
    let lines = front_matter(text)?;
    let prefix = format!("{key}:");
    let index = lines.iter().position(|line| line.starts_with(&prefix))?;
    let first = lines[index][prefix.len()..].trim();
    let folded = matches!(first, ">" | ">-" | "|" | "|-" | ">+" | "|+");
    // Between quotes and in folded text a line may start with `#`; anywhere else it is a comment.
    let comments = !folded && !first.starts_with(['"', '\'']);
    let value = lines[index + 1..]
        .iter()
        .take_while(|line| line.starts_with(' ') || line.starts_with('\t') || line.is_empty())
        .map(|line| line.trim())
        .filter(|line| !(comments && line.starts_with('#')));
    let value = std::iter::once(if folded { "" } else { first })
        .chain(value)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let value = if folded { value } else { unquoted(value) };
    (!value.is_empty()).then_some(value)
}

/// `value` without the quotes around it.
fn unquoted(value: String) -> String {
    let inside = |quote: char| {
        value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
    };
    if let Some(inside) = inside('"') {
        return inside.replace("\\\"", "\"");
    }
    if let Some(inside) = inside('\'') {
        return inside.replace("''", "'");
    }
    value
}

/// A skill's `name:` and `description:`, read from its SKILL.md.
pub(crate) fn name_and_description(skill_file: &Path) -> (Option<String>, String) {
    let Ok(text) = fs::read_to_string(skill_file) else {
        return (None, String::new());
    };
    (
        value(&text, "name"),
        value(&text, "description").unwrap_or_default(),
    )
}

pub(crate) fn manual_only(text: &str) -> bool {
    value(text, "disable-model-invocation").is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// `text` with `disable-model-invocation: true` set (`manual`) or removed. Text without front
/// matter gets one holding only that line.
pub(crate) fn with_manual_only(text: &str, manual: bool) -> String {
    let key = "disable-model-invocation:";
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let has_front_matter = lines.first().is_some_and(|line| line.trim_end() == "---")
        && lines.iter().skip(1).any(|line| line.trim_end() == "---");
    if !has_front_matter {
        if !manual {
            return text.to_string();
        }
        let mut out = format!("---\n{key} true\n---\n");
        out.push_str(text);
        return out;
    }
    let end = lines
        .iter()
        .skip(1)
        .position(|line| line.trim_end() == "---")
        .map(|offset| offset + 1)
        .unwrap_or(lines.len());
    let existing = (1..end).find(|&index| lines[index].starts_with(key));
    match (existing, manual) {
        (Some(index), true) => lines[index] = format!("{key} true"),
        (Some(index), false) => {
            lines.remove(index);
        }
        (None, true) => lines.insert(end, format!("{key} true")),
        (None, false) => {}
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Whether a skill's `agents/openai.yaml` keeps Codex from using it on its own.
pub(crate) fn codex_manual_only(skill_dir: &Path) -> bool {
    fs::read_to_string(skill_dir.join("agents").join("openai.yaml")).is_ok_and(|text| {
        text.lines().any(|line| {
            let line = line.trim();
            line.starts_with("allow_implicit_invocation:")
                && line
                    .trim_start_matches("allow_implicit_invocation:")
                    .trim()
                    .eq_ignore_ascii_case("false")
        })
    })
}

/// `agents/openai.yaml` text with `policy.allow_implicit_invocation: false` set (`manual`) or
/// that line removed. `None` when nothing needs writing.
pub(crate) fn openai_yaml_with_manual_only(existing: Option<&str>, manual: bool) -> Option<String> {
    let key = "allow_implicit_invocation:";
    let Some(text) = existing else {
        return manual.then(|| format!("policy:\n  {key} false\n"));
    };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let current = lines.iter().position(|line| line.trim().starts_with(key));
    match (current, manual) {
        (Some(index), true) => {
            let indent: String = lines[index]
                .chars()
                .take_while(|ch| ch.is_whitespace())
                .collect();
            lines[index] = format!("{indent}{key} false");
        }
        (Some(index), false) => {
            lines.remove(index);
            // A `policy:` left with nothing under it goes too.
            if let Some(policy) = lines.iter().position(|line| line.trim_end() == "policy:") {
                let empty = lines
                    .get(policy + 1)
                    .is_none_or(|next| !next.starts_with(' ') && !next.starts_with('\t'));
                if empty {
                    lines.remove(policy);
                }
            }
        }
        (None, true) => match lines.iter().position(|line| line.trim_end() == "policy:") {
            Some(policy) => lines.insert(policy + 1, format!("  {key} false")),
            None => {
                lines.push("policy:".to_string());
                lines.push(format!("  {key} false"));
            }
        },
        (None, false) => return None,
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Some(out)
}
