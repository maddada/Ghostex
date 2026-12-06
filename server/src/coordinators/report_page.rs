//! The status page Ghostex builds itself when a coordinator or thread ends a turn with a long reply
//! and no Live page (the fallback in stop_guard.rs). It takes everything from what is already
//! written: the title from the thread's task (a coordinator's from a heading in its reply, else its
//! name), the chips from the reply's handover sections, "What's left" from its Untested, Read this
//! and Blocked sections, and the whole reply under a closed Details fold. It writes no summary text
//! of its own.

use crate::visual_pages::{generic_title_refusal, render_status_page, StatusPage};

/// Longest title taken as it is; a longer heading or line falls back to the session's name rather
/// than being cut mid-sentence.
const TITLE_MAX_CHARS: usize = 80;

/// Longest lede taken from the reply's opening paragraph.
const LEDE_MAX_CHARS: usize = 240;

/// Longest Done bullet shown whole on the page; a longer one shows its bold label, if it has one.
const POINT_MAX_CHARS: usize = 200;

/// Bullets and "What's left" items shown before the rest is left to the Details fold.
const LIST_MAX_ITEMS: usize = 4;

/// The page's title and HTML for a long `reply`.
///
/// CDXC:SessionChat 2026-12-06 DECISION:
/// User picked "B. Headline and chips" (Q686) for status pages, replacing the fallback that wrapped the raw reply in one card under a title cut from its first sentence: the title comes from the thread's task, the chips from the handover sections (Done, the number of PR links, "Nothing needs you" when the reply asks nothing), "What's left" from the Untested and Read this sections, the whole reply under a closed Details fold, and no invented summary text.
/// SEE-ALSO: server/src/visual_pages/status_page.rs (the layout, shared with `ghostex visual build`).
pub(super) fn fallback_status_page(
    task: Option<&str>,
    session_title: &str,
    reply: &str,
) -> (String, String) {
    let parsed = parse_handover(reply);
    let title = page_title(task, session_title, reply);
    let eyebrow = (!session_title.trim().eq_ignore_ascii_case(title.trim()))
        .then(|| session_title.trim().to_string());

    let mut chips = Vec::new();
    for (labels, chip) in [
        (&["done"][..], "Done"),
        (&["shipped"][..], "Shipped"),
        (&["in progress", "kicked off"][..], "In progress"),
        (&["blocked"][..], "Blocked"),
    ] {
        if parsed.has_any(labels) {
            chips.push(chip.to_string());
        }
    }
    match pull_request_count(reply) {
        0 => {}
        1 => chips.push("1 PR".to_string()),
        count => chips.push(format!("{count} PRs")),
    }
    if parsed.has_any(&["needs you", "open questions"]) {
        chips.push("Needs you".to_string());
    } else if !asks_a_question(reply) {
        chips.push("Nothing needs you".to_string());
    }

    let page = StatusPage {
        eyebrow,
        title: title.clone(),
        lede: parsed.lede(),
        chips,
        bullets: done_points(&parsed),
        left: whats_left(&parsed),
        details: Some(reply.trim().to_string()),
        generator: None,
    };
    (title, render_status_page(&page))
}

/// The thread's task heading (or its first line, when short); a coordinator's first heading in
/// the reply; otherwise the session's name.
fn page_title(task: Option<&str>, session_title: &str, reply: &str) -> String {
    let from_task = task.and_then(|task| first_heading(task).or_else(|| first_line(task)));
    let candidate = from_task
        .or_else(|| first_heading(reply))
        .unwrap_or_else(|| session_title.trim().to_string());
    if generic_title_refusal(&candidate).is_none() {
        return candidate;
    }
    let named = format!("{}: {candidate}", session_title.trim());
    if generic_title_refusal(&named).is_none() {
        named
    } else {
        format!("{} report", session_title.trim())
    }
}

fn first_heading(text: &str) -> Option<String> {
    prose_lines(text)
        .into_iter()
        .map(str::trim)
        .filter(|line| line.starts_with('#'))
        .map(|line| clean_line(line.trim_start_matches('#')))
        .find(|line| usable_title(line))
}

fn first_line(text: &str) -> Option<String> {
    prose_lines(text)
        .into_iter()
        .map(|line| clean_line(line))
        .find(|line| !line.is_empty())
        .filter(|line| usable_title(line))
}

fn usable_title(line: &str) -> bool {
    let count = line.chars().count();
    (6..=TITLE_MAX_CHARS).contains(&count) && section_label(line).is_none()
}

/// A reply split at its handover section labels ("✅ **Done:**", "## 🧪 Untested").
#[derive(Default)]
struct Handover {
    /// Prose before the first section label.
    preamble: Vec<String>,
    /// Each section's label (lower case) and its top-level bullets.
    sections: Vec<(String, Vec<String>)>,
}

impl Handover {
    fn has_any(&self, labels: &[&str]) -> bool {
        self.sections
            .iter()
            .any(|(label, items)| labels.contains(&label.as_str()) && !items.is_empty())
    }

    fn items(&self, labels: &[&str]) -> Vec<(&str, &str)> {
        self.sections
            .iter()
            .filter(|(label, _)| labels.contains(&label.as_str()))
            .flat_map(|(label, items)| {
                items
                    .iter()
                    .map(move |item| (label.as_str(), item.as_str()))
            })
            .collect()
    }

    /// The reply's own opening paragraph, when it is one short paragraph.
    fn lede(&self) -> Option<String> {
        let paragraph: Vec<&str> = self
            .preamble
            .iter()
            .map(|line| line.trim())
            .skip_while(|line| line.is_empty())
            .take_while(|line| !line.is_empty())
            .collect();
        let rest_has_text = self
            .preamble
            .iter()
            .map(|line| line.trim())
            .skip_while(|line| line.is_empty())
            .skip_while(|line| !line.is_empty())
            .any(|line| !line.is_empty());
        if paragraph.is_empty() || rest_has_text || self.sections.is_empty() {
            return None;
        }
        if paragraph
            .iter()
            .any(|line| line.starts_with('#') || list_item(line).is_some() || line.starts_with('|'))
        {
            return None;
        }
        let text = without_code_spans(&paragraph.join(" "));
        (clean_line(&text).chars().count() <= LEDE_MAX_CHARS).then_some(text)
    }
}

fn parse_handover(reply: &str) -> Handover {
    let mut parsed = Handover::default();
    let mut current: Option<(String, Vec<String>)> = None;
    for line in prose_lines(reply) {
        let trimmed = line.trim();
        if let Some(label) = section_label(trimmed).filter(|_| list_item(trimmed).is_none()) {
            if let Some(done) = current.replace((label, Vec::new())) {
                parsed.sections.push(done);
            }
            continue;
        }
        let Some((_, items)) = current.as_mut() else {
            parsed.preamble.push(line.to_string());
            continue;
        };
        let indent = line.len() - line.trim_start().len();
        match list_item(trimmed) {
            Some(item) if indent <= 1 => items.push(item.to_string()),
            Some(_) => {}
            None if !trimmed.is_empty() && indent <= 3 => {
                // A wrapped line of the bullet above it.
                if let Some(last) = items.last_mut() {
                    last.push(' ');
                    last.push_str(trimmed);
                }
            }
            None => {}
        }
    }
    if let Some(done) = current {
        parsed.sections.push(done);
    }
    parsed
}

/// Done and Shipped bullets: whole when short, else their bold label; one with neither is counted
/// in "N more in Details", so the page never shows a bullet cut mid-sentence.
fn done_points(parsed: &Handover) -> Vec<String> {
    let items = parsed.items(&["done", "shipped"]);
    let mut points = Vec::new();
    let mut skipped = 0usize;
    for (_, item) in &items {
        let item = without_code_spans(item);
        let label_only = bold_label(&item).filter(|label| {
            clean_line(&item).trim_end_matches(':') == clean_line(label).trim_end_matches(':')
        });
        if let Some(label) = label_only {
            points.push(label);
        } else if clean_line(&item).chars().count() <= POINT_MAX_CHARS {
            points.push(item);
        } else if let Some(label) = bold_label(&item) {
            points.push(label);
        } else {
            skipped += 1;
        }
    }
    if points.is_empty() {
        return points;
    }
    let mut points = shorten_list(points);
    if skipped > 0 {
        let more = match points.last().and_then(|last| more_count(last)) {
            Some(count) => {
                points.pop();
                count + skipped
            }
            None if points.len() == LIST_MAX_ITEMS => {
                points.pop();
                1 + skipped
            }
            None => skipped,
        };
        points.push(format!("{more} more in Details"));
    }
    points
}

/// `N` from a "N more in Details" line `shorten_list` added.
fn more_count(line: &str) -> Option<usize> {
    line.strip_suffix(" more in Details")?.parse().ok()
}

/// Untested, Read this and Blocked items, each named by its bold label when it has one.
fn whats_left(parsed: &Handover) -> Vec<String> {
    let items = parsed.items(&["untested", "read this", "caveats", "blocked"]);
    let left = items
        .iter()
        .map(|(label, item)| {
            let item = without_code_spans(item);
            let text = bold_label(&item).unwrap_or(item);
            let kind = match *label {
                "untested" => "Not tested",
                "blocked" => "Blocked",
                _ => "Read this",
            };
            format!("{kind}: {text}")
        })
        .collect();
    shorten_list(left)
}

fn shorten_list(mut items: Vec<String>) -> Vec<String> {
    if items.len() > LIST_MAX_ITEMS {
        let more = items.len() - (LIST_MAX_ITEMS - 1);
        items.truncate(LIST_MAX_ITEMS - 1);
        items.push(format!("{more} more in Details"));
    }
    items
}

/// `Label` from an item that starts with `**Label:**` (or `**Label**:`).
fn bold_label(item: &str) -> Option<String> {
    let rest = item.trim().strip_prefix("**")?;
    let end = rest.find("**")?;
    let label = rest[..end].trim().trim_end_matches(':').trim();
    (!label.is_empty()).then(|| label.to_string())
}

/// The text of a list item line (`- x`, `* x`, `+ x`, `1. x`).
fn list_item(line: &str) -> Option<&str> {
    let line = line.trim_start();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest.trim());
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        if let Some(rest) = line[digits..]
            .strip_prefix(". ")
            .or_else(|| line[digits..].strip_prefix(") "))
        {
            return Some(rest.trim());
        }
    }
    None
}

/// The handover section a line names on its own ("✅ **Done:**", "## Needs you"), in lower case.
fn section_label(line: &str) -> Option<String> {
    let cleaned = clean_line(line.trim_start_matches('#')).to_ascii_lowercase();
    matches!(
        cleaned.as_str(),
        "done"
            | "shipped"
            | "comms"
            | "kicked off"
            | "in progress"
            | "parked"
            | "held for release"
            | "untested"
            | "read this"
            | "caveats"
            | "blocked"
            | "suggestions"
            | "needs you"
            | "open questions"
    )
    .then_some(cleaned)
}

/// Whether a prose line (outside code) ends in a question mark.
fn asks_a_question(reply: &str) -> bool {
    prose_lines(reply)
        .into_iter()
        .any(|line| line.trim().trim_end_matches(['*', '_']).ends_with('?'))
}

/// Distinct GitHub pull request links in the reply.
fn pull_request_count(reply: &str) -> usize {
    let mut seen: Vec<String> = Vec::new();
    for (at, _) in reply.match_indices("github.com/") {
        let rest = &reply[at + "github.com/".len()..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\''))
            .unwrap_or(rest.len());
        let parts: Vec<&str> = rest[..end].split('/').collect();
        if parts.len() >= 4 && parts[2] == "pull" {
            let number: String = parts[3].chars().take_while(char::is_ascii_digit).collect();
            if !number.is_empty() {
                let key = format!("{}/{}#{number}", parts[0], parts[1]).to_ascii_lowercase();
                if !seen.contains(&key) {
                    seen.push(key);
                }
            }
        }
    }
    seen.len()
}

/// The lines outside fenced code blocks.
fn prose_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.push(line);
        }
    }
    out
}

/// A status page shows no inline code: the words stay, the backticks go.
fn without_code_spans(text: &str) -> String {
    text.replace('`', "")
}

/// A line's plain words: no leading emoji or marks, no Markdown links, bold or code marks, no
/// trailing colon.
fn clean_line(raw: &str) -> String {
    let mut text = raw
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '`' && c != '[' && c != '*')
        .trim()
        .to_string();
    while let Some(open) = text.find('[') {
        let Some(mid) = text[open..].find("](").map(|p| open + p) else {
            break;
        };
        let Some(close) = text[mid + 2..].find(')').map(|p| mid + 2 + p) else {
            break;
        };
        let label = text[open + 1..mid].to_string();
        text.replace_range(open..=close, &label);
    }
    text = text.replace("**", "").replace("__", "").replace('`', "");
    text.trim_start_matches(|c: char| !c.is_alphanumeric())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches([':', '.', ';'])
        .trim()
        .to_string()
}
