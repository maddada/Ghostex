//! The status page Ghostex builds itself when a coordinator or thread ends a turn with a long reply
//! and no Live page (the fallback in stop_guard.rs). It takes everything from what is already
//! written: the title from the thread's task or a heading in the reply (no title, and no page, when
//! neither gives one that names more than the session), the lede from the reply's opening paragraph, the chips from the reply's handover sections,
//! the bullets from its Done section (else its own top-level bullets, else its headings), "What's
//! left" from its Untested, Read this and Blocked sections. It writes no summary text of its own
//! and has no Details fold: the full report stays in the chat.

use crate::visual_pages::{generic_title_refusal, render_status_page, StatusPage};

/// Whether `reply` is a progress update from work still running: it has a non-empty In progress or
/// Kicked off handover section (stop_guard.rs then asks for no page and moves the item's In progress
/// line instead, progress_row.rs).
pub(crate) fn reply_still_working(reply: &str) -> bool {
    parse_handover(reply).has_any(&["in progress", "kicked off"])
}

/// Whether `reply` indicates a mid-step update with work still remaining (either an `In progress` /
/// `Kicked off` handover section, a "What's left" / "Next steps" / "Remaining" section, or an
/// explicit incomplete progress ratio such as "Round 2 of 3" or "Step 1 of 4").
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1107 `block-fallback-midstep`):
/// User: "whenever he asks for something and it has a bunch of steps, the middle steps are also
/// sending messages to him, which shouldn't appear in the inbox. We should only show a message in
/// the inbox when the whole task is done." Never auto-wrap a long reply into an Inbox
/// Finished/Seen status page while work is still left.
pub(super) fn reply_signals_remaining_work(reply: &str) -> bool {
    let parsed = parse_handover(reply);
    if parsed.has_any(&["in progress", "kicked off", "parked"]) {
        return true;
    }
    if parsed.headings.iter().any(|heading| {
        let lower = heading.to_ascii_lowercase();
        lower.contains("what's left")
            || lower.contains("whats left")
            || lower.contains("still left")
            || lower.contains("remaining")
            || lower.starts_with("next step")
            || lower.starts_with("up next")
            || lower == "next"
            || lower == "to do"
            || lower == "todo"
    }) {
        return true;
    }
    for line in prose_lines(reply) {
        let lower = clean_line(line).to_ascii_lowercase();
        if lower.starts_with("what's left")
            || lower.starts_with("whats left")
            || lower.starts_with("still left")
            || lower.starts_with("next step")
            || lower.starts_with("up next")
            || lower.starts_with("remaining work")
            || lower.starts_with("remaining steps")
        {
            return true;
        }
        if has_incomplete_step_ratio(&lower) {
            return true;
        }
    }
    false
}

/// Detects incomplete progress cues such as "step 1 of 3", "round 2 of 4", "part 1/3", or
/// "phase 2 of 5" (only when `current < total`, so final "step 3 of 3" does not block).
fn has_incomplete_step_ratio(lower: &str) -> bool {
    let words: Vec<&str> = lower.split_whitespace().collect();
    for i in 0..words.len() {
        if !matches!(words[i], "step" | "round" | "part" | "phase") {
            continue;
        }
        let Some(next) = words.get(i + 1) else {
            continue;
        };
        let cleaned_next = next.trim_matches(|c: char| !c.is_ascii_digit() && c != '/');
        if let Some((a, b)) = cleaned_next.split_once('/') {
            if let (Ok(curr), Ok(total)) = (a.parse::<u32>(), b.parse::<u32>()) {
                if curr >= 1 && curr < total {
                    return true;
                }
            }
            continue;
        }
        if let Ok(curr) = cleaned_next.parse::<u32>() {
            if words.get(i + 2).copied() == Some("of") {
                if let Some(total_raw) = words.get(i + 3) {
                    let digits: String =
                        total_raw.chars().take_while(char::is_ascii_digit).collect();
                    if let Ok(total) = digits.parse::<u32>() {
                        if curr >= 1 && curr < total {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// The one line a progress update puts on its item's In progress row: the reply's opening
/// paragraph, cut as a page's lede is, or, for a reply that opens with its `In progress` /
/// `Kicked off` heading and bullets, that section's first bullet in plain words.
pub(super) fn progress_line(reply: &str) -> Option<String> {
    lede(reply).or_else(|| {
        let parsed = parse_handover(reply);
        let (_, item) = parsed
            .items(&["in progress", "kicked off"])
            .into_iter()
            .next()?;
        let plain = plain_words(&without_code_spans(item));
        let plain = plain.trim();
        if plain.is_empty() {
            None
        } else if plain.chars().count() <= LEDE_MAX_CHARS {
            Some(plain.to_string())
        } else {
            let sentence = first_sentence(plain);
            if sentence.chars().count() <= LEDE_MAX_CHARS {
                Some(sentence.to_string())
            } else {
                Some(cut_at_word(sentence, LEDE_MAX_CHARS))
            }
        }
    })
}

/// Longest title taken as it is; a longer heading or line falls back to the session's name rather
/// than being cut mid-sentence.
const TITLE_MAX_CHARS: usize = 80;

/// Longest lede taken from the reply's opening paragraph; a longer one is cut to its first sentence,
/// and a longer sentence at a word boundary.
const LEDE_MAX_CHARS: usize = 180;

/// Longest Done bullet shown whole on the page; a longer one shows its bold label, if it has one.
const POINT_MAX_CHARS: usize = 200;

/// Most bullets a page shows.
const POINTS_MAX: usize = 4;

/// Most "What's left" items a page shows.
const LEFT_MAX: usize = 3;

/// The page's title and HTML for a long `reply`, or `None` when the reply and the task give no
/// title that says what happened (stop_guard.rs then publishes nothing and the reply stays in the
/// chat).
///
/// CDXC:SessionChat 2026-12-06 DECISION:
/// User picked "B. Headline and chips" (Q686) for status pages, replacing the fallback that wrapped the raw reply in one card under a title cut from its first sentence: the title comes from the thread's task, the chips from the handover sections (Done, the number of PR links, "Nothing needs you" when the reply asks nothing), "What's left" from the Untested and Read this sections, and no invented summary text.
/// CDXC:SessionChat 2026-12-07 DECISION:
/// User, of the Details fold holding a thread's whole raw report (file names, API fields, commit ids): "all the stuff in details here is so useless man ... i think let's cut it even and just print this stuff if user asks for it". The page has no Details fold; the full report stays in the thread's chat and a coordinator prints it only when asked. Its bullets stand alone: plain words only (no code, file names, commit ids or flags), a lead-in's trailing colon dropped, at most four bullets and three "What's left" items, and never "N more in Details". Supersedes the Details fold of the 2026-12-06 decision above.
/// SEE-ALSO: server/src/visual_pages/status_page.rs (the layout, shared with `ghostex visual build`).
pub(super) fn fallback_status_page(
    task: Option<&str>,
    session_title: &str,
    reply: &str,
) -> Option<(String, String)> {
    let parsed = parse_handover(reply);
    let title = page_title(task, session_title, reply)?;
    // No eyebrow when the title already names the session ("Login coordinator: Findings").
    let eyebrow = (!title
        .to_ascii_lowercase()
        .contains(&session_title.trim().to_ascii_lowercase()))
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
    // CDXC:SessionChat 2026-12-12 DECISION (Q1107 `drop-nothing-needs-you-pill`):
    // Final Finished pages are for the user's review and comments (with a Seen / Reply footer),
    // so emitting a contradictory "Nothing needs you" pill is removed. Supersedes the "Nothing
    // needs you" chip of the 2026-12-06 Q686 decision above.
    if parsed.has_any(&["needs you", "open questions"]) {
        chips.push("Needs you".to_string());
    }

    let page = StatusPage {
        eyebrow,
        title: title.clone(),
        lede: lede(reply),
        chips,
        bullets: page_points(&parsed, &title, reply),
        left: whats_left(&parsed),
        details: None,
        generator: None,
    };
    Some((title, render_status_page(&page)))
}

/// The thread's task heading (or its first line, when short), else the reply's first heading:
/// the first of them that passes the generic-title check and is not just the session's name.
///
/// CDXC:Coordinators 2026-12-07 WHY:
/// A coordinator's reply with no heading got its session's name as the title ("Arch PM"), which says nothing about what happened, and "<name> report" or "<name>: Findings" were no better. With no title that names the outcome there is no page: the reply stays in the chat (stop_guard.rs).
fn page_title(task: Option<&str>, session_title: &str, reply: &str) -> Option<String> {
    // A brief's "Task: …" line names what the agent was told, not what happened: a page under it
    // read as the agent's own task page in the Inbox (#1549), so the reply's heading is used instead.
    let from_task = task
        .and_then(|task| first_heading(task).or_else(|| first_line(task)))
        .filter(|line| {
            !line
                .trim_start()
                .get(..5)
                .is_some_and(|start| start.eq_ignore_ascii_case("task:"))
        });
    [from_task, first_heading(reply)]
        .into_iter()
        .flatten()
        .find(|candidate| {
            generic_title_refusal(candidate).is_none() && !names_only(candidate, session_title)
        })
}

/// Whether `title` is only the session's name (case, spaces and punctuation aside).
fn names_only(title: &str, session_title: &str) -> bool {
    let words = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    let name = words(session_title);
    !name.is_empty() && words(title) == name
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

/// A reply split at its handover section labels ("✅ **Done:**", "## 🧪 Untested") and its other
/// headings ("## Findings", "📦 **The meeting:**").
#[derive(Default)]
struct Handover {
    /// Each section's label (lower case; empty for the text before the first heading and under a
    /// heading that is not a handover label) and its top-level bullets.
    sections: Vec<(String, Vec<String>)>,
    /// The headings that are not handover labels, in order.
    headings: Vec<String>,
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
}

/// The reply's opening paragraph: whole when short, else its first sentence, cut at a word
/// boundary when that is long too. None when the reply opens with a list, a table or a quote.
///
/// CDXC:SessionChat 2026-12-06 WHY:
/// A reply without the handover sections (Done, Untested, Read this) got a page with only its title and a lone "Nothing needs you" chip, everything hidden under Details ("very bad live page"). So the lede comes from any reply's opening paragraph and, with no Done section, the bullets from the reply's own top-level bullets or headings, all still the reply's own words.
fn lede(reply: &str) -> Option<String> {
    let mut paragraph: Vec<&str> = Vec::new();
    for line in prose_lines(reply) {
        let trimmed = line.trim();
        let rule =
            !trimmed.is_empty() && trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | '='));
        if trimmed.is_empty()
            || rule
            || heading_text(trimmed).is_some()
            || section_label(trimmed).is_some()
        {
            if paragraph.is_empty() {
                continue;
            }
            break;
        }
        let indent = line.len() - line.trim_start().len();
        if list_item(trimmed).is_some()
            || trimmed.starts_with('|')
            || trimmed.starts_with('>')
            || trimmed.starts_with('<')
            || indent >= 4
        {
            break;
        }
        paragraph.push(trimmed);
    }
    if paragraph.is_empty() {
        return None;
    }
    let text = without_code_spans(&paragraph.join(" "));
    if plain_words(&text).chars().count() <= LEDE_MAX_CHARS {
        return Some(text);
    }
    let plain = plain_words(&text);
    let sentence = first_sentence(&plain);
    if sentence.chars().count() <= LEDE_MAX_CHARS {
        return Some(sentence.to_string());
    }
    Some(cut_at_word(sentence, LEDE_MAX_CHARS))
}

/// The text up to and including the first sentence end (". ", "! ", "? ").
pub(super) fn first_sentence(text: &str) -> &str {
    let bytes = text.as_bytes();
    for (at, _) in text.match_indices(['.', '!', '?']) {
        let next = bytes.get(at + 1).copied();
        let after = bytes.get(at + 2).copied();
        if next == Some(b' ') && after.is_some_and(|c| c.is_ascii_uppercase() || !c.is_ascii()) {
            return &text[..=at];
        }
    }
    text
}

/// `text` cut to at most `max` characters at a word boundary, with an ellipsis.
pub(super) fn cut_at_word(text: &str, max: usize) -> String {
    let end = text
        .char_indices()
        .nth(max.saturating_sub(1))
        .map_or(text.len(), |(at, _)| at);
    let head = &text[..end];
    let head = head.rfind(' ').map_or(head, |space| &head[..space]);
    format!("{}…", head.trim_end_matches([',', ';', ':', ' ', '-']))
}

fn parse_handover(reply: &str) -> Handover {
    let mut parsed = Handover::default();
    let mut current: (String, Vec<String>) = (String::new(), Vec::new());
    let mut after_bullet = false;
    for line in prose_lines(reply) {
        let trimmed = line.trim();
        if list_item(trimmed).is_none() {
            let label = section_label(trimmed).or_else(|| {
                let heading = heading_text(trimmed)?;
                parsed.headings.push(heading);
                Some(String::new())
            });
            if let Some(label) = label {
                parsed
                    .sections
                    .push(std::mem::replace(&mut current, (label, Vec::new())));
                after_bullet = false;
                continue;
            }
        }
        let items = &mut current.1;
        let indent = line.len() - line.trim_start().len();
        match list_item(trimmed) {
            Some(item) if indent <= 1 => {
                items.push(item.to_string());
                after_bullet = true;
            }
            Some(_) => after_bullet = false,
            None if after_bullet && !trimmed.is_empty() && indent <= 3 => {
                // A wrapped line of the bullet above it.
                if let Some(last) = items.last_mut() {
                    last.push(' ');
                    last.push_str(trimmed);
                }
            }
            None => after_bullet = false,
        }
    }
    parsed.sections.push(current);
    parsed
}

/// The page's bullets: the Done and Shipped bullets; without those, the reply's own top-level
/// bullets outside its Untested, Read this, Blocked, Suggestions and Needs you sections; without
/// any, its headings (other than the title) when it has two or more; and for plain prose, the
/// paragraphs after the lede, each by its first sentence when long.
fn page_points(parsed: &Handover, title: &str, reply: &str) -> Vec<String> {
    let done = summary_points(&parsed.items(&["done", "shipped"]));
    if !done.is_empty() {
        return done;
    }
    let outline = summary_points(&parsed.items(&[
        "",
        "in progress",
        "kicked off",
        "held for release",
        "parked",
        "comms",
    ]));
    if !outline.is_empty() {
        return outline;
    }
    let headings: Vec<String> = parsed
        .headings
        .iter()
        .filter(|heading| !heading.eq_ignore_ascii_case(title.trim()))
        .cloned()
        .collect();
    if headings.len() >= 2 {
        return headings
            .into_iter()
            .filter(|heading| plain_enough(heading))
            .take(POINTS_MAX)
            .collect();
    }
    let paragraphs = prose_paragraphs(reply);
    let later: Vec<(&str, &str)> = paragraphs
        .iter()
        .skip(usize::from(lede(reply).is_some()))
        .map(|paragraph| ("", paragraph.as_str()))
        .collect();
    summary_points(&later)
}

/// The reply's paragraphs of prose: runs of lines that are not headings, list items, tables,
/// quotes, HTML or indented blocks.
fn prose_paragraphs(reply: &str) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in prose_lines(reply) {
        let trimmed = line.trim();
        let indent = line.len() - line.trim_start().len();
        let prose = !trimmed.is_empty()
            && !trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | '='))
            && heading_text(trimmed).is_none()
            && section_label(trimmed).is_none()
            && list_item(trimmed).is_none()
            && !trimmed.starts_with(['|', '>', '<'])
            && indent < 4;
        if prose {
            current.push(trimmed);
        } else if !current.is_empty() {
            paragraphs.push(current.join(" "));
            current.clear();
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join(" "));
    }
    paragraphs
}

/// The items the reader can take in on their own, at most `POINTS_MAX`: each whole when short,
/// else its bold label, else its first sentence, else its first clause, with a lead-in's trailing
/// colon dropped; an item that still holds code, a file name, a commit id or a flag is left out
/// (the full report is in the chat), so the page never shows a cut or dangling bullet.
fn summary_points(items: &[(&str, &str)]) -> Vec<String> {
    items
        .iter()
        .filter_map(|(_, item)| plain_point(item))
        .take(POINTS_MAX)
        .collect()
}

fn plain_point(item: &str) -> Option<String> {
    let item = item.trim().trim_end_matches(':').trim_end();
    let label_only = bold_label(item).filter(|label| {
        clean_line(item).trim_end_matches(':') == clean_line(label).trim_end_matches(':')
    });
    let point = if let Some(label) = label_only {
        label
    } else if clean_line(item).chars().count() <= POINT_MAX_CHARS {
        item.to_string()
    } else if let Some(label) = bold_label(item) {
        label
    } else {
        let plain = plain_words(item);
        let sentence = first_sentence(&plain);
        if sentence.chars().count() <= POINT_MAX_CHARS {
            sentence.to_string()
        } else {
            first_clause(sentence)?
        }
    };
    let point = point.trim().trim_end_matches(':').trim_end().to_string();
    (!point.is_empty() && plain_enough(&point)).then_some(point)
}

/// The text before the first ", " when that reads as a point of its own (40 to `POINT_MAX_CHARS`
/// characters).
fn first_clause(sentence: &str) -> Option<String> {
    let clause = sentence.split(", ").next()?.trim();
    (40..=POINT_MAX_CHARS)
        .contains(&clause.chars().count())
        .then(|| clause.to_string())
}

/// Whether `text` is in plain words: no inline code and, outside its links' addresses, no file
/// name, path, commit id, command flag or code identifier.
fn plain_enough(text: &str) -> bool {
    if text.contains('`') {
        return false;
    }
    const FILE_TYPES: &[&str] = &[
        "rs", "ts", "tsx", "js", "mjs", "cjs", "json", "jsonl", "md", "toml", "yml", "yaml", "sh",
        "zig", "py", "html", "css", "swift", "kt", "go", "lock", "txt", "log", "sql", "png",
    ];
    plain_words(text).split_whitespace().all(|word| {
        let word = word.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | ',' | ';' | ':' | '"' | '\'' | '.' | '!' | '?'
            )
        });
        let file = word
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && FILE_TYPES.contains(&ext));
        let path = word.starts_with('/')
            || word.starts_with("~/")
            || word.starts_with("./")
            || word.contains("::")
            || word.matches('/').count() >= 2;
        let hex = (7..=40).contains(&word.len())
            && word.chars().all(|c| c.is_ascii_hexdigit())
            && word.chars().any(|c| c.is_ascii_digit())
            && word.chars().any(|c| c.is_ascii_alphabetic());
        let flag = word.starts_with("--");
        let snake = word.contains('_') && word.chars().any(char::is_alphabetic);
        let camel = word.len() >= 9
            && word.starts_with(|c: char| c.is_ascii_lowercase())
            && word
                .as_bytes()
                .windows(2)
                .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase());
        !(file || path || hex || flag || snake || camel)
    })
}

/// Untested, Read this and Blocked items, kept as readable sentences (never collapsed to bare
/// 1-2 word bold label stubs like "Read this: Grouping"), at most `LEFT_MAX`, in plain words.
///
/// CDXC:SessionChat 2026-12-12 DECISION (Q1107 `drop-nothing-needs-you-pill`):
/// Previously forced `bold_label(item)` unconditionally, turning bullets into confusing 2-word
/// stubs ("Read this: Other layouts", "Read this: Grouping"). Now preserves the readable sentence
/// and drops bare label-only stubs.
fn whats_left(parsed: &Handover) -> Vec<String> {
    let items = parsed.items(&["untested", "read this", "caveats", "blocked"]);
    items
        .iter()
        .filter_map(|(label, item)| {
            let text = whats_left_point(item)?;
            let kind = match *label {
                "untested" => "Not tested",
                "blocked" => "Blocked",
                _ => "Read this",
            };
            Some(format!("{kind}: {text}"))
        })
        .take(LEFT_MAX)
        .collect()
}

/// Plain readable sentence for one "What's left" item: prefers the full bullet or its first
/// sentence, and drops bare 1-2 word bold label stubs that lack any explanation.
fn whats_left_point(item: &str) -> Option<String> {
    let trimmed = item.trim().trim_end_matches(':').trim_end();
    let label = bold_label(trimmed);
    let cleaned = plain_words(&without_code_spans(trimmed));
    let cleaned = cleaned.trim().trim_end_matches(':').trim_end().to_string();
    if cleaned.is_empty() {
        return None;
    }
    let candidate = if cleaned.chars().count() <= POINT_MAX_CHARS {
        cleaned
    } else {
        let sentence = first_sentence(&cleaned);
        if sentence.chars().count() <= POINT_MAX_CHARS {
            sentence.to_string()
        } else {
            cut_at_word(sentence, POINT_MAX_CHARS)
        }
    };
    let candidate = candidate
        .trim()
        .trim_end_matches(':')
        .trim_end()
        .to_string();
    // Never emit a bare bold label with no explanation ("Grouping", "Other layouts").
    if let Some(ref lbl) = label {
        if clean_line(&candidate).eq_ignore_ascii_case(&clean_line(lbl))
            || candidate.split_whitespace().count() < 3
        {
            return None;
        }
    }
    (!candidate.is_empty() && plain_enough(&candidate)).then_some(candidate)
}

/// `Label` from an item that starts with `**Label:**` (or `**Label**:`).
pub(super) fn bold_label(item: &str) -> Option<String> {
    let rest = item.trim().strip_prefix("**")?;
    let end = rest.find("**")?;
    let label = rest[..end].trim().trim_end_matches(':').trim();
    (!label.is_empty()).then(|| label.to_string())
}

/// The text of a list item line (`- x`, `* x`, `+ x`, `1. x`).
pub(super) fn list_item(line: &str) -> Option<&str> {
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

/// The handover section a line names on its own ("✅ **Done:**", "## Needs you", "🔄 **In
/// progress (W108):**"), in lower case. A heading with a different name counts by its marker
/// ("⚠️ **Attention:**" is Read this).
pub(super) fn section_label(line: &str) -> Option<String> {
    let cleaned = clean_line(line.trim_start_matches('#')).to_ascii_lowercase();
    // A work item tag after the label: "In progress (W108)".
    let named = match cleaned.rsplit_once(" (") {
        Some((head, _)) if cleaned.ends_with(')') => head.trim(),
        _ => cleaned.as_str(),
    };
    if handover_label(named) {
        return Some(named.to_string());
    }
    heading_text(line)?;
    let marker = line
        .trim()
        .trim_start_matches('#')
        .trim_start()
        .chars()
        .next()?;
    let label = match marker {
        '✅' => "done",
        '🔄' => "in progress",
        '🛫' => "kicked off",
        '🧪' => "untested",
        '⚠' => "read this",
        '🛑' => "blocked",
        '❓' => "needs you",
        _ => return None,
    };
    Some(label.to_string())
}

fn handover_label(label: &str) -> bool {
    matches!(
        label,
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
}

/// A line's words when the line is a heading on its own: a Markdown heading ("## Findings") or a
/// line that is all bold ("📦 **The meeting:**").
pub(super) fn heading_text(line: &str) -> Option<String> {
    let line = line.trim();
    let hashes = line.chars().take_while(|c| *c == '#').count();
    let markdown_heading =
        (1..=6).contains(&hashes) && line[hashes..].starts_with(char::is_whitespace);
    let body = line
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '*' && c != '_')
        .trim_end_matches(':');
    let all_bold = ["**", "__"].iter().any(|mark| {
        body.len() > 4
            && body.starts_with(mark)
            && body.trim_end_matches(':').ends_with(mark)
            && !body[2..body.trim_end_matches(':').len() - 2].contains(mark)
    });
    if !markdown_heading && !all_bold {
        return None;
    }
    let text = clean_line(line.trim_start_matches('#'));
    (!text.is_empty() && text.chars().count() <= TITLE_MAX_CHARS).then_some(text)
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
    plain_words(raw)
        .trim_start_matches(|c: char| !c.is_alphanumeric() && !opens_a_quote(c))
        .trim_end_matches([':', '.', ';'])
        .trim()
        .to_string()
}

/// A mark that opens a quote or an aside, which a line keeps at its start.
///
/// CDXC:Coordinators 2026-12-07 WHY:
/// A thread whose brief began `# "Chrome on when idle" never finishes` got the status title `Chrome on when idle" never finishes`: the leading trim took the opening quote with the heading's `#` and left the closing one.
fn opens_a_quote(c: char) -> bool {
    matches!(c, '"' | '\'' | '\u{201c}' | '\u{2018}' | '\u{ab}' | '(')
}

/// Text without Markdown links, bold or code marks or leading emoji, its spaces collapsed.
pub(super) fn plain_words(raw: &str) -> String {
    let mut text = raw
        .trim()
        .trim_start_matches(|c: char| {
            !c.is_alphanumeric() && c != '`' && c != '[' && c != '*' && !opens_a_quote(c)
        })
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
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
