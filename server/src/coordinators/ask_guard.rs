//! Pure-text guards on questions a coordinator asks the user (`item ask` and `ghostex visual check`
//! for ```questions forms).
//!
//! CDXC:Coordinators 2026-11-24 DECISION:
//! User (coord-asks-page, Q4823 "playbook and guard" + Q4824 five rules + detail note): coordinators
//! were sending questions nobody could understand on their own: pointer asks pointing at a Live page
//! or form already asking the user, internal numbers in titles (`W12`, `Q4816`, thread refs, commit
//! hashes), and missing or one-line descriptions too thin to decide from. `item ask` and
//! `ghostex visual check` on ```questions forms now refuse those with a message saying how to fix
//! them. Keeps the 2026-11-22 bare `W<n>` guard and widens it to every internal reference class.
//! SEE-ALSO: server/src/coordinators/work.rs (`handle_work_request` "ask" arm),
//! server/src/ghostex_cli/visual.rs (`report_question_form`),
//! server/src/coordinators/playbook.md ("Asking the user").

use std::path::Path;

use super::user_handoff::unquoted;
use super::work::{parse_answers, WorkAsk, WorkItem};

/// Minimum length (in trimmed, whitespace-collapsed characters) for a question's description so the
/// user has enough detail to decide without opening the chat or hunting for context.
pub const MIN_DETAIL_CHARS: usize = 120;

/// Maximum visible prose length (outside fenced code blocks) for an Inbox ping card before it
/// belongs on a Live page instead (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1583).
pub const MAX_ASK_PROSE_CHARS: usize = 700;

/// Maximum visible characters in a single unbroken non-fenced paragraph without line breaks before
/// the agent must split into short paragraphs/bullets or publish a Live page.
pub const MAX_UNBROKEN_PARAGRAPH_CHARS: usize = 360;

/// Exact normalized-word phrases (outside quotes/backticks) that point the user at a Live page or
/// Ghostex form instead of asking directly.
const DIRECT_POINTER_PHRASES: &[&str] = &[
    "on the live page",
    "in the live page",
    "see the live page",
    "open the live page",
    "check the live page",
    "answer the live page",
    "review the live page",
    "use the live page",
    "on the page",
    "in the page",
    "see the page",
    "answer the page",
    "on the ghostex form",
    "in the ghostex form",
    "see the ghostex form",
    "open the ghostex form",
    "answer the ghostex form",
    "fill out the ghostex form",
    "fill in the ghostex form",
    "on the form",
    "in the form",
    "see the form",
    "open the form",
    "answer the form",
    "check the form",
    "fill out the form",
    "fill in the form",
    "on the question form",
    "in the question form",
    "on the questions form",
    "in the questions form",
    "see the question form",
    "see the questions form",
    "the live page above",
    "the page above",
    "the form above",
    "the live page in chat",
    "the page in chat",
    "the form in chat",
];

/// Verbs that direct the user to answer somewhere else, followed within a few words by "page" or
/// "form" (e.g. "pick on the welcome screen Live page", "answer on the triage page").
const POINTER_VERB_LEADS: &[&[&str]] = &[
    &["pick", "on", "the"],
    &["pick", "in", "the"],
    &["pick", "from", "the"],
    &["answer", "on", "the"],
    &["answer", "in", "the"],
    &["answer", "the"],
    &["choose", "on", "the"],
    &["choose", "in", "the"],
    &["vote", "on", "the"],
    &["respond", "on", "the"],
    &["respond", "in", "the"],
    &["select", "on", "the"],
];

/// Preposition/verb leads that point at an explicit Live page or Ghostex/questions form with a few
/// words in between (e.g. "on the New session Live page", "see the settings Live page").
const EXPLICIT_SURFACE_LEADS: &[&[&str]] = &[
    &["on", "the"],
    &["in", "the"],
    &["see", "the"],
    &["open", "the"],
    &["check", "the"],
    &["review", "the"],
    &["use", "the"],
];

const ANY_SURFACE_TARGETS: &[&[&str]] = &[
    &["live", "page"],
    &["ghostex", "form"],
    &["questions", "form"],
    &["question", "form"],
    &["page"],
    &["form"],
];

const EXPLICIT_SURFACE_TARGETS: &[&[&str]] = &[
    &["live", "page"],
    &["ghostex", "form"],
    &["questions", "form"],
    &["question", "form"],
];

/// Maximum words between a pointer lead and its surface target ("pick on the [welcome screen] live
/// page").
const MAX_POINTER_GAP_WORDS: usize = 6;

/// Lowercase words from `text` outside quotes and backticks, punctuation treated as spaces.
pub(super) fn normalized_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in unquoted(text).chars() {
        let ch = if ch == '\u{2019}' { '\'' } else { ch };
        if ch.is_alphanumeric() || ch == '\'' {
            for lower in ch.to_lowercase() {
                current.push(lower);
            }
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub(super) fn slice_matches(words: &[String], at: usize, pattern: &[&str]) -> bool {
    words.len() >= at + pattern.len()
        && pattern
            .iter()
            .enumerate()
            .all(|(offset, expected)| words[at + offset] == *expected)
}

fn find_lead_target(words: &[String], leads: &[&[&str]], targets: &[&[&str]]) -> Option<String> {
    for start in 0..words.len() {
        for lead in leads {
            if !slice_matches(words, start, lead) {
                continue;
            }
            let after_lead = start + lead.len();
            for gap in 0..=MAX_POINTER_GAP_WORDS {
                let target_start = after_lead + gap;
                if target_start >= words.len() {
                    break;
                }
                for target in targets {
                    if slice_matches(words, target_start, target) {
                        let end = target_start + target.len();
                        return Some(words[start..end].join(" "));
                    }
                }
            }
        }
    }
    None
}

/// The phrase in `text` that points the user at a Live page or form, if any.
fn pointer_phrase(text: &str) -> Option<String> {
    let words = normalized_words(text);
    if words.is_empty() {
        return None;
    }
    let joined = format!(" {} ", words.join(" "));
    if let Some(phrase) = DIRECT_POINTER_PHRASES
        .iter()
        .find(|phrase| joined.contains(&format!(" {phrase} ")))
    {
        return Some((*phrase).to_string());
    }
    if let Some(matched) = find_lead_target(&words, POINTER_VERB_LEADS, ANY_SURFACE_TARGETS) {
        return Some(matched);
    }
    find_lead_target(&words, EXPLICIT_SURFACE_LEADS, EXPLICIT_SURFACE_TARGETS)
}

/// Explicit Ghostex Live page or Ghostex form pointer phrases (`"on the live page"`,
/// `"the live page above"`, `"in the ghostex form"`, `"pick on the ... live page"`), excluding
/// generic `"on the page"` / `"fill out the form"` so standalone `needs-you add` to-dos pointing at
/// external websites are never falsely refused.
const EXPLICIT_DIRECT_POINTER_PHRASES: &[&str] = &[
    "on the live page",
    "in the live page",
    "see the live page",
    "open the live page",
    "check the live page",
    "answer the live page",
    "review the live page",
    "use the live page",
    "on the ghostex form",
    "in the ghostex form",
    "see the ghostex form",
    "open the ghostex form",
    "answer the ghostex form",
    "fill out the ghostex form",
    "fill in the ghostex form",
    "on the question form",
    "in the question form",
    "on the questions form",
    "in the questions form",
    "see the question form",
    "see the questions form",
    "the live page above",
    "the live page in chat",
];

fn explicit_live_page_pointer_phrase(text: &str) -> Option<String> {
    let words = normalized_words(text);
    if words.is_empty() {
        return None;
    }
    let joined = format!(" {} ", words.join(" "));
    if let Some(phrase) = EXPLICIT_DIRECT_POINTER_PHRASES
        .iter()
        .find(|phrase| joined.contains(&format!(" {phrase} ")))
    {
        return Some((*phrase).to_string());
    }
    if let Some(matched) = find_lead_target(&words, POINTER_VERB_LEADS, EXPLICIT_SURFACE_TARGETS) {
        return Some(matched);
    }
    find_lead_target(&words, EXPLICIT_SURFACE_LEADS, EXPLICIT_SURFACE_TARGETS)
}

/// A Live page link in any field, even in a block offered for copying.
fn links_live_page(text: &str) -> bool {
    live_page_ids(text).next().is_some()
}

/// The ids of the Live pages `text` links.
fn live_page_ids(text: &str) -> impl Iterator<Item = String> {
    let text = text.to_ascii_lowercase();
    let ids: Vec<String> = text
        .split("/visual/")
        .skip(1)
        .filter_map(|tail| {
            let id_len = tail.bytes().take_while(u8::is_ascii_hexdigit).count();
            let suffix = &tail.as_bytes()[id_len..];
            // Ignore file extensions, but allow sentence punctuation after a page link.
            ((16..=64).contains(&id_len)
                && !matches!(suffix, [b'.', next, ..] if next.is_ascii_alphanumeric())
                && suffix
                    .first()
                    .is_none_or(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'_' | b'-')))
            .then(|| tail[..id_len].to_string())
        })
        .collect();
    ids.into_iter()
}

/// Refuses a `needs-you add` ping (including worker threads) that points at a Ghostex Live page
/// or embeds a `/visual/<id>` Live page URL instead of collecting the user's answer inside the
/// Live page itself.
///
/// CDXC:Coordinators 2026-12-15 DECISION:
/// User, on G6vgz.Q1609 (worker G0tz2 published Live page 06defb12... with a question and also ran
/// `needs-you add --holds` linking the raw `/visual/` URL and asking what to do outside the page):
/// "it's linking me the live page as a link then asaking me what to do about it outside the live
/// page.. and not even using the live page link button that it can have in the flaoting card...".
/// Put questions and choices inside the Live page's `<gx-questions>` block; never add a separate
/// Inbox ping pointing at or linking a Live page.
///
/// CDXC:Coordinators 2027-01-02 DECISION:
/// User (Q4323): "JUST SEND ME A LIFE PAGE". Keep pictures, explanations, the question and its choices on one Live page. A separate question must not point there from any field.
/// A card that asks nothing may link one: [`shows_live_page`].
pub(crate) fn live_page_pointer_refusal<'a>(
    fields: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    fields
        .into_iter()
        .find_map(|text| pointer_refusal(text, explicit_live_page_pointer_phrase))
}

/// Whether a card only shows the user a Live page: it asks nothing and links the page in its
/// detail, where the apps make the Open Live page button of it.
///
/// CDXC:Coordinators 2027-01-02 DECISION:
/// User, after asking for an old page in Pings and getting its link in the chat, because every card with a Live page link was refused: "just want coordinator to be able to mention live page in the inbox", then, of a question card that linked its own page: "yes allow a card to link to a live page but 100% not how you just did this!!". So a card with choices, or one answered in words, still never links a page ([`live_page_pointer_refusal`]), and neither does any card while the page itself waits in the Inbox ([`waiting_page_refusal`]).
pub(crate) fn shows_live_page(detail: &str, asks: bool) -> bool {
    !asks && links_live_page(detail)
}

/// Refuses a card that links a Live page the user still has in the Inbox, to answer or to look at.
pub(crate) fn waiting_page_refusal(gxserver_state_dir: &Path, detail: &str) -> Option<String> {
    live_page_ids(detail)
        .any(|id| crate::visual_pages::page_waits(gxserver_state_dir, &id))
        .then(|| "That Live page already waits in the user's Inbox, so a card about it would be a second one. Add nothing: say in one short line that it is there. Something new to ask or say goes on the page itself with `ghostex show --replaces <page-id> <page.json>`.".to_string())
}

/// "Look at a Live page" directs the reader elsewhere only as an instruction.
/// A question like "Should users look at a Live page offline?" can stand alone.
fn directs_to_live_page(text: &str) -> bool {
    const LEADS: &[&[&str]] = &[
        &["look", "at"],
        &["see", "pictures"],
        &["see", "screenshots"],
        &["pictures", "are"],
        &["screenshots", "are"],
    ];
    text.split(['.', '!', '?', ':', ';', '\n']).any(|sentence| {
        let words = normalized_words(sentence);
        let start = words
            .iter()
            .take_while(|word| matches!(word.as_str(), "please" | "first"))
            .count();
        slice_matches(&words, start, &["see", "live", "page"])
            || LEADS.iter().any(|lead| {
                slice_matches(&words, start, lead)
                    && (0..=MAX_POINTER_GAP_WORDS).any(|gap| {
                        slice_matches(&words, start + lead.len() + gap, &["live", "page"])
                    })
            })
    })
}

fn pointer_refusal(text: &str, phrase: fn(&str) -> Option<String>) -> Option<String> {
    if links_live_page(text) || phrase(text).is_some() || directs_to_live_page(text) {
        return Some("Do not send a separate question pointing to a Live page or form. Put the question, choices, pictures and explanations together on one Live page with `ghostex show`. If the page already exists, update it with `--replaces`. Only to show the user a page they already had: `ghostex needs-you add` without choices, with the page's link in --detail.".to_string());
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InternalRef {
    pub(super) token: String,
    /// Matching work item's title when `token` is a known `W<n>`.
    item_title: Option<String>,
}

fn left_boundary(chars: &[char], i: usize) -> bool {
    i == 0 || {
        let prev = chars[i - 1];
        !prev.is_alphanumeric() && !matches!(prev, '-' | '_' | '/' | '.' | '@' | '#')
    }
}

fn right_boundary(chars: &[char], end: usize) -> bool {
    if end >= chars.len() {
        return true;
    }
    let next = chars[end];
    let domain_dot = next == '.'
        && chars
            .get(end + 1)
            .is_some_and(|after| after.is_alphanumeric());
    !next.is_alphanumeric() && !matches!(next, '-' | '_' | '/') && !domain_dot
}

fn known_thread_id(items: &[WorkItem], token: &str) -> bool {
    items
        .iter()
        .any(|item| item.threads.iter().any(|thread| thread.session_id == token))
}

/// Internal references in `title` (outside quotes and backticks): `W<n>`, `Q<n>`, `S<n>:`,
/// `G[0-9a-z]{4}` thread refs, and commit-like hex IDs of 7+ chars.
pub(super) fn internal_refs_in_title(title: &str, items: &[WorkItem]) -> Vec<InternalRef> {
    let cleaned = unquoted(title);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut found: Vec<InternalRef> = Vec::new();
    let mut push_unique = |token: String, item_title: Option<String>| {
        if !found
            .iter()
            .any(|seen| seen.token.eq_ignore_ascii_case(&token))
        {
            found.push(InternalRef { token, item_title });
        }
    };
    let mut i = 0;
    while i < chars.len() {
        if !left_boundary(&chars, i) {
            i += 1;
            continue;
        }
        let ch = chars[i];
        // 1. Global/server refs starting with `S<digits>:` (e.g. `S90:` or `S90:P3lv0:G9jt7`).
        if ch == 'S' {
            let mut end = i + 1;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            if end > i + 1 && chars.get(end) == Some(&':') {
                let mut ref_end = end + 1;
                while ref_end < chars.len()
                    && (chars[ref_end].is_ascii_alphanumeric() || chars[ref_end] == ':')
                {
                    ref_end += 1;
                }
                let token: String = chars[i..ref_end].iter().collect();
                push_unique(token, None);
                i = ref_end;
                continue;
            }
        }
        // 2. Work-item IDs (`W12`, `w34`).
        if matches!(ch, 'W' | 'w') {
            let mut end = i + 1;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            if end > i + 1 && chars[i + 1] != '0' && right_boundary(&chars, end) {
                let digits: String = chars[i + 1..end].iter().collect();
                let item_title = digits.parse::<i64>().ok().and_then(|number| {
                    items
                        .iter()
                        .find(|item| item.number == number)
                        .map(|item| item.title.trim().to_string())
                        .filter(|title| !title.is_empty())
                });
                let token = format!("W{digits}");
                push_unique(token, item_title);
                i = end;
                continue;
            }
        }
        // 3. Question tags (`Q1`, `Q4816`, `q12`).
        if matches!(ch, 'Q' | 'q') {
            let mut end = i + 1;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            if end > i + 1 && chars[i + 1] != '0' && right_boundary(&chars, end) {
                let digits: String = chars[i + 1..end].iter().collect();
                push_unique(format!("Q{digits}"), None);
                i = end;
                continue;
            }
        }
        // 4. Thread/session refs (`G[0-9a-z]{4}`): uppercase `G` plus 4 base36 chars, requiring at
        //    least one digit (or matching a known attached thread ID) so capitalized 5-letter English
        //    words like "Group", "Guide", "Ghost" or "Great" never false-positive.
        if ch == 'G' && i + 5 <= chars.len() {
            let tail = &chars[i + 1..i + 5];
            let all_base36 = tail
                .iter()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase());
            if all_base36 && right_boundary(&chars, i + 5) {
                let token: String = chars[i..i + 5].iter().collect();
                let has_digit = tail.iter().any(|c| c.is_ascii_digit());
                if has_digit || known_thread_id(items, &token) {
                    push_unique(token, None);
                    i += 5;
                    continue;
                }
            }
        }
        // 5. Commit-like hex IDs of 7+ chars: all lowercase (or all uppercase) hex with at least one
        //    digit and at least one hex letter a-f so plain numbers and words like "defaced" do not
        //    false-positive.
        if ch.is_ascii_hexdigit() {
            let mut end = i;
            while end < chars.len() && chars[end].is_ascii_hexdigit() {
                end += 1;
            }
            let len = end - i;
            if len >= 7 && right_boundary(&chars, end) {
                let slice = &chars[i..end];
                let has_digit = slice.iter().any(|c| c.is_ascii_digit());
                let has_lower_hex = slice.iter().any(|c| matches!(c, 'a'..='f'));
                let has_upper_hex = slice.iter().any(|c| matches!(c, 'A'..='F'));
                let consistent_case = !(has_lower_hex && has_upper_hex);
                if has_digit && (has_lower_hex || has_upper_hex) && consistent_case {
                    let token: String = slice.iter().collect();
                    push_unique(token, None);
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

fn collapsed_char_count(text: &str) -> usize {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .count()
}

/// Visible prose length of one non-fenced line: replaces `[label](url)` Markdown links with
/// `label` and caps bare URLs (`http://`, `https://`, `file://`) at 24 characters so long URLs
/// never trigger false length refusals.
fn visible_prose_chars(line: &str) -> usize {
    let mut plain = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            if let Some(close_bracket) = line[i + 1..].find(']') {
                let label_end = i + 1 + close_bracket;
                if bytes.get(label_end + 1) == Some(&b'(') {
                    if let Some(close_paren) = line[label_end + 2..].find(')') {
                        plain.push_str(&line[i + 1..label_end]);
                        i = label_end + 2 + close_paren + 1;
                        continue;
                    }
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }
    let mut total = 0usize;
    let mut first = true;
    for token in plain.split_whitespace() {
        if !first {
            total += 1;
        }
        first = false;
        let trimmed = token.trim_matches(|c: char| "<>\"'()[].,;:!?".contains(c));
        if trimmed.starts_with("https://")
            || trimmed.starts_with("http://")
            || trimmed.starts_with("file://")
        {
            total += token.chars().count().min(24);
        } else {
            total += token.chars().count();
        }
    }
    total
}

fn is_structured_line(trimmed: &str) -> bool {
    if trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with('|')
        || trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed == "---"
        || trimmed == "***"
    {
        return true;
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    digits > 0
        && trimmed
            .as_bytes()
            .get(digits)
            .is_some_and(|b| matches!(b, b'.' | b')'))
        && trimmed.as_bytes().get(digits + 1) == Some(&b' ')
}

/// Refuses dense walls of text with no line breaks or long prose explanations on an Inbox ping
/// card, directing the agent to format short bullets/paragraphs or publish a Live page instead.
/// Fenced code blocks (` ``` ` / `~~~`) are excluded so paste-ready snippets still pass.
///
/// CDXC:Coordinators 2026-12-15 DECISION:
/// User, on G6vgz.Q1583 (a 1,476-character single-line explanation stuffed into a ping card):
/// "1 issue i noticed is i'm getting very long text with no new lines!! this isn't nice man just
/// make it give me live page instead of this when it's this long of an explanatino".
/// Enforced uniformly for `item ask`, `needs-you add` (including worker threads), and ```questions
/// forms.
pub fn detail_readability_refusal(detail: &str, detail_field: &str) -> Option<String> {
    let mut fenced = false;
    let mut total_prose = 0usize;
    let mut max_block = 0usize;
    let mut current_para = 0usize;

    for raw_line in detail.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            current_para = 0;
            continue;
        }
        if fenced {
            continue;
        }
        if trimmed.is_empty() {
            current_para = 0;
            continue;
        }
        let line_len = visible_prose_chars(trimmed);
        if total_prose > 0 && line_len > 0 {
            total_prose += 1;
        }
        total_prose += line_len;
        if line_len > max_block {
            max_block = line_len;
        }
        if is_structured_line(trimmed) {
            current_para = 0;
        } else {
            if current_para > 0 {
                current_para += 1;
            }
            current_para += line_len;
            if current_para > max_block {
                max_block = current_para;
            }
        }
    }

    if total_prose > MAX_ASK_PROSE_CHARS {
        return Some(format!(
            "Description is too long for an Inbox ping card ({total_prose} characters of prose; max is {MAX_ASK_PROSE_CHARS}). Long explanations, plans, or multi-part trade-offs belong on a Live page (`ghostex visual guide` + `ghostex show`) with structured sections and clickable choices instead of a dense ping card, or trim {detail_field} to a brief scannable summary."
        ));
    }
    if max_block > MAX_UNBROKEN_PARAGRAPH_CHARS {
        return Some(format!(
            "Description has a {max_block}-character unbroken block with no line breaks (max {MAX_UNBROKEN_PARAGRAPH_CHARS} per paragraph). Break {detail_field} into short paragraphs separated by blank lines or bullet points (`- ...`), or publish a Live page (`ghostex visual guide` + `ghostex show`) when the explanation is long."
        ));
    }
    None
}

fn check_question(
    title: &str,
    detail: &str,
    items: &[WorkItem],
    detail_field: &str,
) -> Option<String> {
    let mut problems = Vec::new();
    if let Some(refusal) = [title, detail]
        .into_iter()
        .find_map(|text| pointer_refusal(text, pointer_phrase))
    {
        problems.push(refusal);
    }
    let refs = internal_refs_in_title(title, items);
    if !refs.is_empty() {
        let tokens: Vec<&str> = refs.iter().map(|r| r.token.as_str()).collect();
        let named: Vec<String> = refs
            .iter()
            .filter_map(|r| {
                r.item_title
                    .as_deref()
                    .map(|item_title| format!("{} (\"{}\")", r.token, item_title))
            })
            .collect();
        let mut message = format!(
            "The title contains internal references ({}) that mean nothing to someone who has been away for a day. Remove work-item IDs (W12), question tags (Q4816), thread or session refs (G9jt7, S90:) and commit hashes from the title, and name the subject in plain words instead.",
            tokens.join(", ")
        );
        if !named.is_empty() {
            message.push_str(&format!(" Matching work items: {}.", named.join(", ")));
        }
        problems.push(message);
    }
    let detail_len = collapsed_char_count(detail);
    if detail_len == 0 {
        problems.push(format!(
            "Missing description: pass {detail_field} with at least {MIN_DETAIL_CHARS} characters so the user can decide without opening the chat or reading anything else. Include what it is in plain words, what each answer does, what you recommend and why, any risks, and links."
        ));
    } else if detail_len < MIN_DETAIL_CHARS {
        problems.push(format!(
            "Description is too short ({detail_len} characters; minimum is {MIN_DETAIL_CHARS}) for the user to decide without extra context. Expand {detail_field} to cover what it is in plain words, what each answer does, what you recommend and why, any risks, and links."
        ));
    } else if let Some(refusal) = detail_readability_refusal(detail, detail_field) {
        problems.push(refusal);
    }
    match problems.len() {
        0 => None,
        1 => problems.into_iter().next(),
        _ => Some(format!(
            "This question cannot be asked yet:\n- {}",
            problems.join("\n- ")
        )),
    }
}

/// Why `item ask` refuses `title` and `detail`, or `None` when the question may stand.
pub fn ask_refusal(title: &str, detail: &str, items: &[WorkItem]) -> Option<String> {
    check_question(title, detail, items, "--detail")
}

/// Most answers an `item ask` may offer: its dropdown above the chat box holds a short pick, not a
/// list to compare.
pub const MAX_ASK_ANSWERS: usize = 4;

/// Longest answer label (in trimmed, whitespace-collapsed characters) an `item ask` may offer; a
/// longer one is cut off with "..." in the dropdown.
pub const MAX_ASK_ANSWER_CHARS: usize = 40;

// CDXC:Coordinators 2026-11-26 DECISION:
// User (lag-fixes ask): an `item ask --multiple` with six answers, each a long sentence ("Chat
// engine: stop building each chat twice per update and ..."), showed every one cut off with "..." in
// the Work panel dropdown; it should have been a Live page. `item ask` now refuses more than 4 answers
// or any answer over 40 characters, pointing at `--detail` for short labels and a Live page for
// choices that need a sentence each.
/// Why `item ask` refuses its answer list, or `None` when the answers fit its dropdown.
pub fn answers_refusal(answers: &[String]) -> Option<String> {
    // A trailing `*` marks a recommended answer as stored (`mark_answer_list`); it is not shown.
    let answers: Vec<&str> = answers
        .iter()
        .map(|a| a.trim().trim_end_matches('*').trim())
        .filter(|a| !a.is_empty())
        .collect();
    let mut problems = Vec::new();
    if answers.len() > MAX_ASK_ANSWERS {
        problems.push(format!(
            "Too many answers ({}; most is {MAX_ASK_ANSWERS}). `item ask` is for a short pick. When there are more choices, or the user needs to compare them, put them on a Live page instead: a short card per choice with its explanation, and the question (pick any) under the cards.",
            answers.len()
        ));
    }
    let long: Vec<String> = answers
        .iter()
        .filter(|a| collapsed_char_count(a) > MAX_ASK_ANSWER_CHARS)
        .map(|a| format!("\"{a}\" ({} characters)", collapsed_char_count(a)))
        .collect();
    if !long.is_empty() {
        problems.push(format!(
            "Answers are too long for the dropdown, which cuts them off with \"...\" (most is {MAX_ASK_ANSWER_CHARS} characters): {}. Make each answer a few-word label like \"Fix as suggested\" and explain each one in --detail. When each choice needs a sentence to explain, put them on a Live page instead: a short card per choice with its explanation, and the question under the cards.",
            long.join(", ")
        ));
    }
    match problems.len() {
        0 => None,
        1 => problems.into_iter().next(),
        _ => Some(format!(
            "This question cannot be asked yet:\n- {}",
            problems.join("\n- ")
        )),
    }
}

// CDXC:Coordinators 2026-11-28 DECISION:
// User, to a coordinator: "You didn't give me choices on this question! You listed 2 options in
// the description but didn't offer them in the ping itself." An `item ask` whose --detail lists
// "Option A (recommended): ... Option B: ..." with no --answer showed the user no choices to tap.
// `item ask` now refuses a description that reads like a list of choices when no answers were
// given, unless `--free-text` says the question is answered in the user's own words. Detection is
// conservative (a missed list is better than refusing a real free-text question): two or more
// "Option A" / "Choice 2" labels, two or more lines opening with a letter label ("A:", "**B)**"),
// two short quoted choices joined by "or", or two or more bold-labelled bullets one of which is
// marked "(recommended)". Fenced code is ignored. 2026-12-03: also two or more short inline `code`
// spans the user is told to "reply with" (the why is at `decision_title_refusal`).
// CDXC:Coordinators 2026-12-10 DECISION:
// User, on W182 ("Narrow window: what gives way so the browser panel fits?", detail holding
// "Options: (A, recommended) ...; (B) ...; (C) ...; (D) ..." with no `--answer`):
// "i got this inbox question but issue is it didn't give me the choices as a dropdown there ... so
// it can fix this later pls". Extended `listed_choices` to catch inline parenthesized/bracketed
// option sequences (`(A, recommended) ...; (B) ...`, `(1) ...; (2) ...`, `[A] ... [B] ...`),
// explicit `Options:` / `Choices:` headers followed by 2+ semicolon-separated or bulleted items,
// and `Variant A` / `Alternative A` labels; added `what should` / `how should` to
// `DECISION_LEADS`; and enforced `decision_title_refusal` + all ask guards on direct worker
// `coordinator item ask` calls (work.rs).
/// The phrases in `detail` that read as a list of choices, empty when none do.
fn listed_choices(detail: &str) -> Vec<String> {
    let mut prose = Vec::new();
    let mut fenced = false;
    for line in detail.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            prose.push(line);
        }
    }
    let mut found: Vec<String> = Vec::new();

    // 1. "Option A", "option 2", "Choice B", "Variant A", "Alternative B": a label word followed
    //    by one letter A-F or digit 1-6.
    let words: Vec<String> = prose
        .join("\n")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let mut labels: Vec<String> = Vec::new();
    for pair in words.windows(2) {
        let lead = pair[0].to_ascii_lowercase();
        let mark = &pair[1];
        let is_mark = mark.len() == 1
            && mark
                .chars()
                .all(|c| matches!(c, 'A'..='F' | 'a'..='f' | '1'..='6'));
        if matches!(
            lead.as_str(),
            "option" | "choice" | "variant" | "alternative"
        ) && is_mark
        {
            let label = format!("{} {}", pair[0], mark.to_ascii_uppercase());
            if !labels.iter().any(|seen| seen.eq_ignore_ascii_case(&label)) {
                labels.push(label);
            }
        }
    }
    if labels.len() >= 2 {
        found.extend(labels);
    }

    // 2. Lines opening with a letter label: "A: ...", "- **B)** ...", "(C) ...", "D. ...".
    let mut letters: Vec<char> = Vec::new();
    for line in &prose {
        let line = line
            .trim_start()
            .trim_start_matches(['-', '*', '+', ' '])
            .trim_start_matches(['*', '_', '(']);
        let mut chars = line.chars();
        let (Some(letter), Some(after)) = (chars.next(), chars.next()) else {
            continue;
        };
        let rest: String = chars.collect();
        let rest = rest.trim_start_matches(['*', '_', ')']);
        let labelled = letter.is_ascii_uppercase()
            && letter <= 'F'
            && (matches!(after, ':' | ')')
                || (after == '.' && rest.starts_with(' '))
                || (matches!(after, '*' | '_') && rest.starts_with([':', ')', ' '])));
        if labelled && !letters.contains(&letter) {
            letters.push(letter);
        }
    }
    if letters.len() >= 2 {
        found.extend(letters.iter().map(|letter| format!("{letter}:")));
    }

    // 3. Two short quoted choices joined by "or": "Ship now" or "Wait a day".
    let text = prose.join("\n");
    let quotes: Vec<(usize, usize)> = {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut spans = Vec::new();
        let mut open: Option<usize> = None;
        for (at, c) in chars {
            match (c, open) {
                ('"' | '\u{201c}', None) => open = Some(at),
                ('"' | '\u{201d}', Some(start)) => {
                    spans.push((start, at + c.len_utf8()));
                    open = None;
                }
                _ => {}
            }
        }
        spans
    };
    for pair in quotes.windows(2) {
        let (first, second) = (pair[0], pair[1]);
        let between = text[first.1..second.0]
            .trim()
            .trim_start_matches(',')
            .trim();
        let short = |span: (usize, usize)| text[span.0..span.1].chars().count() <= 44;
        if between.eq_ignore_ascii_case("or") && short(first) && short(second) {
            found.push(format!(
                "{} or {}",
                &text[first.0..first.1],
                &text[second.0..second.1]
            ));
            break;
        }
    }

    // 4. Two or more bullets that open with a bold label, one of them marked recommended.
    let bold_bullets: Vec<&str> = prose
        .iter()
        .map(|line| line.trim_start())
        .filter(|line| {
            line.strip_prefix(['-', '*', '+'])
                .map(str::trim_start)
                .is_some_and(|rest| rest.starts_with("**"))
        })
        .collect();
    if bold_bullets.len() >= 2
        && bold_bullets.iter().any(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("(recommended") || lower.contains("recommended)")
        })
    {
        found.push("bold-labelled choices with one marked recommended".to_string());
    }

    // 5. Two or more short `code` spans the user is told to reply with: "Reply with one of:
    //    ```keep jump``` or ```no jump```" (the why is at `decision_title_refusal`).
    let lower = text.to_lowercase();
    if REPLY_WITH_LEADS.iter().any(|lead| lower.contains(lead)) {
        let spans = inline_code_spans(&text);
        if spans.len() >= 2 {
            found.push(
                spans
                    .iter()
                    .map(|span| format!("`{span}`"))
                    .collect::<Vec<_>>()
                    .join(" or "),
            );
        }
    }

    // 6. Inline parenthesized or bracketed choice markers starting a sequence: "(A, recommended)
    //    ...; (B) ...; (C) ...", "(1) ... (2) ...", "[A] ... [B] ...".
    if found.is_empty() {
        let inline_markers = inline_option_markers(&text);
        if !inline_markers.is_empty() {
            found.extend(inline_markers);
        }
    }

    // 7. An explicit "Options:" or "Choices:" header followed by two or more semicolon-separated
    //    items on the same line or two or more bullet/numbered lines immediately below.
    if found.is_empty() && has_explicit_options_list(&prose) {
        found.push("Options:/Choices: list".to_string());
    }
    found
}

/// Inline parenthesized or bracketed choice sequences (`(A, recommended) ...; (B) ...`,
/// `(1) ... (2) ...`, `[A] ... [B] ...`) found outside quotes and backticks. Requires a real
/// sequence opening (`A` + `B`, or `1` + `2`) so single parenthetical notes never false-positive.
fn inline_option_markers(text: &str) -> Vec<String> {
    let cleaned = unquoted(text);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut letters: Vec<char> = Vec::new();
    let mut digits: Vec<char> = Vec::new();
    let mut i = 0;
    while i + 2 < chars.len() {
        let open = chars[i];
        let close = match open {
            '(' => ')',
            '[' => ']',
            _ => {
                i += 1;
                continue;
            }
        };
        if i > 0 && chars[i - 1].is_alphanumeric() {
            i += 1;
            continue;
        }
        let mark = chars[i + 1];
        let after = chars[i + 2];
        let is_upper = matches!(mark, 'A'..='F');
        let is_lower = matches!(mark, 'a'..='f');
        let is_digit = matches!(mark, '1'..='6');
        if !(is_upper || is_lower || is_digit) {
            i += 1;
            continue;
        }
        let end = if after == close {
            Some(i + 2)
        } else if matches!(after, ',' | ':' | '-') || (after == ' ' && (is_upper || is_digit)) {
            let max_end = (i + 28).min(chars.len());
            let mut j = i + 3;
            let mut found_close = None;
            while j < max_end {
                if chars[j] == close {
                    found_close = Some(j);
                    break;
                }
                if chars[j] == open || chars[j] == '\n' {
                    break;
                }
                j += 1;
            }
            found_close.filter(|&close_idx| {
                let tail: String = chars[i + 2..close_idx].iter().collect();
                let tail_lower = tail.to_ascii_lowercase();
                if after == ' ' {
                    tail_lower.contains("recommended") || tail_lower.contains("default")
                } else {
                    !tail.trim().is_empty()
                }
            })
        } else {
            None
        };
        if let Some(close_idx) = end {
            if is_digit {
                if !digits.contains(&mark) {
                    digits.push(mark);
                }
            } else {
                let upper = mark.to_ascii_uppercase();
                if !letters.contains(&upper) {
                    letters.push(upper);
                }
            }
            i = close_idx + 1;
            continue;
        }
        i += 1;
    }
    if letters.len() >= 2 && letters.contains(&'A') && letters.contains(&'B') {
        return letters.into_iter().map(|c| format!("({c})")).collect();
    }
    if digits.len() >= 2 && digits.contains(&'1') && digits.contains(&'2') {
        return digits.into_iter().map(|c| format!("({c})")).collect();
    }
    Vec::new()
}

/// Whether `prose` contains an `Options:` or `Choices:` header introducing two or more choices
/// (semicolon-separated on the same line, inline `A)` / `B)` / `1)` / `2)` items, or 2+ following
/// bullet/numbered lines).
fn has_explicit_options_list(prose: &[&str]) -> bool {
    for (idx, line) in prose.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        let header_end = ["options:", "choices:"].iter().find_map(|needle| {
            let mut search = 0;
            while let Some(pos) = lower[search..].find(needle) {
                let at = search + pos;
                let left_ok = at == 0
                    || !lower[..at]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_alphanumeric);
                if left_ok {
                    return Some(at + needle.len());
                }
                search = at + needle.len();
            }
            None
        });
        let Some(after_colon) = header_end else {
            continue;
        };
        let tail = line[after_colon..].trim();
        if !tail.is_empty() {
            let semi_parts = tail
                .split(';')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .count();
            if semi_parts >= 2 {
                return true;
            }
            let tail_lower = tail.to_ascii_lowercase();
            let has_inline_pair = (tail_lower.contains("a)") && tail_lower.contains("b)"))
                || (tail_lower.contains("1)") && tail_lower.contains("2)"))
                || (tail_lower.contains("1.") && tail_lower.contains("2."));
            if has_inline_pair {
                return true;
            }
        }
        let mut bullet_count = 0usize;
        for next in prose.iter().skip(idx + 1) {
            let trimmed = next.trim_start();
            if trimmed.is_empty() {
                if bullet_count > 0 {
                    break;
                }
                continue;
            }
            let is_bullet = trimmed.starts_with("- ")
                || trimmed.starts_with("* ")
                || trimmed.starts_with("+ ")
                || (trimmed.len() >= 3
                    && trimmed.as_bytes()[0].is_ascii_digit()
                    && matches!(trimmed.as_bytes()[1], b'.' | b')')
                    && trimmed.as_bytes()[2] == b' ');
            if is_bullet {
                bullet_count += 1;
                if bullet_count >= 2 {
                    return true;
                }
            } else {
                break;
            }
        }
    }
    false
}

/// Words that tell the user to answer by typing one of the listed `code` spans.
const REPLY_WITH_LEADS: &[&str] = &[
    "reply with",
    "answer with",
    "respond with",
    "reply one of",
    "pick one of",
    "choose one of",
    "type one of",
];

/// The short inline code spans (single or triple backticks) in `text`, each at most 44
/// characters and on one line, without repeats.
fn inline_code_spans(text: &str) -> Vec<String> {
    let mut spans: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let after_open = &rest[open..];
        let ticks = after_open.chars().take_while(|c| *c == '`').count();
        let fence = &after_open[..ticks];
        let body_start = &after_open[ticks..];
        let Some(close) = body_start.find(fence) else {
            break;
        };
        let body = body_start[..close].trim();
        if !body.is_empty() && !body.contains('\n') && body.chars().count() <= 44 {
            let body = body.to_string();
            if !spans.contains(&body) {
                spans.push(body);
            }
        }
        rest = &body_start[close + ticks..];
    }
    spans
}

/// First words of a to-do or ask title that ask the user to decide something.
const DECISION_LEADS: &[&str] = &[
    "decide",
    "choose",
    "pick",
    "should",
    "which",
    "what should",
    "how should",
    "do you want",
    "want",
    "would you like",
];

// CDXC:Coordinators 2026-12-03 DECISION:
// User, about a coordinator's to-do "Linux Settings on Hyprland: let the pointer jump to it?" whose
// --detail said "Reply with one of: ```keep jump``` (recommended ...) or ```no jump```": "WTF IS THIS
// PING!! WHY NOT GIVE ME CHOICES???" and "we have to fix the playbook or fix coordinators so this
// never happens again!". The playbook already said choices go in --answer, but only `item ask`
// enforced it, and its detection missed choices written as code to copy. `needs-you add` now
// refuses a to-do whose title reads as a question or a decision (ends with "?", or starts with
// Decide, Choose, Pick, Should, Which, Do you want, Want, Would you like) when it offers no
// answers, unless `--free-text` says the user answers in their own words ("Tell me the tester
// count"). A plain step ("Run the signing setup", with a ``` block or --command) still passes.
/// Why a to-do whose title asks the user to decide is refused when it offers no answers, or
/// `None` when it may stand.
pub fn decision_title_refusal(title: &str, answers: &[String], free_text: bool) -> Option<String> {
    // "Done" alone answers no question (card_words.rs).
    if free_text || super::card_words::has_choices(answers) {
        return None;
    }
    let trimmed = title
        .trim()
        .trim_end_matches(['"', '\'', ')', '*', '_', '`', ' ']);
    let asks = trimmed.ends_with('?') || trimmed.ends_with('\u{ff1f}');
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .take(3)
        .map(str::to_lowercase)
        .collect();
    let leads = DECISION_LEADS.iter().any(|lead| {
        let lead_words: Vec<&str> = lead.split(' ').collect();
        words.len() >= lead_words.len()
            && lead_words
                .iter()
                .zip(words.iter())
                .all(|(expected, word)| *expected == word.as_str())
    });
    if !asks && !leads {
        return None;
    }
    Some(format!(
        "\"{}\" asks the user to decide, but it offers no choices, so the user only gets Done and Reply. Put each choice in --answer \"<label>\" (a few words each), mark the one you recommend with --recommended \"<label>\", and keep --detail for the why: what each choice does, what you recommend and why. Never type the choices into --detail (``` blocks there are only for text the user pastes or posts somewhere else). If the user really answers in their own words (\"Tell me the tester count\"), add --free-text.",
        title.trim()
    ))
}

/// Why `item ask` refuses a description that lists choices when the ask offers no answers, or
/// `None` when it may stand (`free_text` for a question answered in the user's own words).
pub fn choices_refusal(detail: &str, answers: &[String], free_text: bool) -> Option<String> {
    if free_text || super::card_words::has_choices(answers) {
        return None;
    }
    let found = listed_choices(detail);
    if found.is_empty() {
        return None;
    }
    Some(format!(
        "The description lists choices ({}) but the ask offers no answers, so the user sees nothing to pick on its card. Pass each choice as an answer: --answer \"<short label>\" for each (at most {MAX_ASK_ANSWERS}, about {MAX_ASK_ANSWER_CHARS} characters each) and --recommended \"<label>\", and keep what each one does in --detail. If the user really answers in their own words, add --free-text.",
        found.join(", ")
    ))
}

/// Why `ghostex visual check` refuses a ```questions block question, or `None` when it may stand.
pub fn form_question_refusal(title: &str, detail: &str) -> Option<String> {
    check_question(title, detail, &[], "\"detail\"")
        // Its choices are checked with the form.
        .or_else(|| super::card_words::card_words_refusal(title, detail, true))
}

/// An open ask on the same item that a new `item ask` repeats.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenAskRepeat<'a> {
    /// Same title and the same answers: the new ask is that one again (its tag).
    Same(&'a str),
    /// Same title, other answers (its tag).
    OtherAnswers(&'a str),
}

// CDXC:Coordinators 2026-12-01 WHY:
// Issue #971 (@aliyy-create): a coordinator re-ran `item ask` after the first call's output was cut
// off, and the user saw the same question twice on one item. An ask whose title matches an open ask
// on that item (case, spacing and punctuation aside) is not asked again: with the same answers
// `item ask` hands back the open one's tag (exit 0, "already open"); with other answers it refuses
// and says to withdraw the open one first, so one card never asks the same thing twice.
/// The open ask among `asks` that a new ask titled `title` with stored `answers` ("A,B*") repeats.
pub fn open_ask_repeat<'a>(
    asks: &'a [WorkAsk],
    title: &str,
    answers: &str,
) -> Option<OpenAskRepeat<'a>> {
    let words = |text: &str| -> Vec<String> {
        text.split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    // Labels only: which one is recommended does not make it another question.
    let labels = |answers: &str| -> Vec<String> {
        parse_answers(answers)
            .iter()
            .map(|answer| words(answer["label"].as_str().unwrap_or_default()).join(" "))
            .collect()
    };
    let title = words(title);
    if title.is_empty() {
        return None;
    }
    let ask = asks
        .iter()
        .find(|ask| ask.is_open() && words(&ask.text) == title)?;
    Some(if labels(&ask.answers) == labels(answers) {
        OpenAskRepeat::Same(&ask.tag)
    } else {
        OpenAskRepeat::OtherAnswers(&ask.tag)
    })
}

/// What `ghostex needs-you add` and `needs-you status` print when their text names a picture by
/// its path.
pub const IMAGE_PATH_WARNING: &str = "Show pictures on a Live page (ghostex show), not as a path.";

const IMAGE_EXTENSIONS: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp"];

/// The warning when `text` names a picture by its file path as plain text, `None` otherwise.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User: "live page with the pngs please never paste pngs as text here", then "Do it" to a warning on needs-you details that hold an image path: `needs-you add` and `needs-you status` warn (never refuse) when their title or detail holds a png, jpg, gif or webp path, because the user can't see a picture from a path. A Markdown image link (`![shot](path)`) and a web address are left alone: both show the picture.
/// SEE-ALSO: the "Pictures" thread rule in brief.rs and "Pictures go on a Live page" in playbook.md.
pub fn image_path_warning(text: &str) -> Option<&'static str> {
    let names_a_path = text.split_whitespace().any(|token| {
        if token.contains("![") || token.contains("://") {
            return false;
        }
        let path = token.trim_matches(|c: char| "`\"'()[]<>,;:.!?".contains(c));
        let lower = path.to_ascii_lowercase();
        (path.contains('/') || path.contains('\\'))
            && IMAGE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
    });
    names_a_path.then_some(IMAGE_PATH_WARNING)
}
