//! Pure-text guard and plain-English Done status card builder for Coordinator v2 `item done`.
//!
//! CDXC:Coordinators 2026-12-10 DECISION:
//! User, of a `Done:` status card reading "Done: Review PR #1532 with screenshots in a test
//! Ghostex / PR #1532 merged; arrows per Q1147-Q1149 (95575dda2) / Landed: main":
//! "u sent me this 'Status' But i literally didn't understand anything from it." On the "Done
//! cards the user understands" Live page (Q1086-Q1090) they picked:
//! - Q1086 `guarded-done`: agent writes a plain outcome headline + 1-2 user sentences; server
//!   refuses internal jargon and keeps optional `--note` bookkeeping off the card.
//! - Q1087 `one-per-item`: keep one card per finished item (no batching yet).
//! - Q1088 `plain-pill`: replace "Landed: main" with a plain availability label ("Ready after
//!   next rebuild", "Live in your app now", "Shipped in <release>", "Live on your phone").
//! - Q1089 `action-plus-details`: one footer action link when relevant (such as "Open PR #1532"),
//!   everything else (commit hashes, PR links, W# IDs, Q tags, internal `--note`) in the card's ⋯
//!   menu under For agents (since 2026-12-26, CDXC:Inbox in gx-chat-core
//!   `extras/inbox_statuses.rs`; it was a collapsed Details before).
//! - Q1090 `outcome-title`, `where-to-see`, `jargon-guard`: plain 2-6 word outcome headline
//!   (never "Done: Review PR #..."), say where to see UI changes, refuse bare Q#/W#/R# tags,
//!   thread refs, and 7+ hex commit hashes in user-facing text (no model fallback).
//! SEE-ALSO: server/src/coordinators/work.rs (`handle_work_request` "done" arm),
//! server/src/server/coordinator_runtime/ (auto Done status builder),
//! server/src/session_needs_you/store.rs (`StatusNote` additive `availability`/`details`/`action`),
//! packages/gx-chat-core/src/extras/inbox_statuses.rs,
//! apps/desktop/src/app/native_chat/dock_ask_modal.rs,
//! apps/mobile/app/src/chat/native/cards/WorkCards.tsx.

use crate::session_needs_you::StatusAction;

use super::link_purpose::LinkPurpose;
use super::user_handoff::unquoted;
use super::work::WorkItem;

/// Minimum length (collapsed chars) for a user-facing Done card summary so terse one-word
/// bookkeeping ("done", "merged", "fixed") never reaches Inbox Statuses.
const MIN_SUMMARY_CHARS: usize = 12;

/// Task-instruction prefixes that name what an agent was asked to do rather than what changed for
/// the user (Q1090 `outcome-title`).
const TASK_TITLE_PREFIXES: &[&str] = &[
    "done:",
    "task:",
    "todo:",
    "review pr",
    "review #",
    "review pull request",
    "investigate ",
    "check why ",
    "check if ",
    "check whether ",
    "debug ",
    "triage ",
    "research ",
    "look into ",
    "audit ",
    "test pr",
    "verify pr",
    "follow up on ",
    "work on ",
    "please ",
];

/// Bare shorthand words that tell the user nothing on their own.
const TERSE_DONE_WORDS: &[&str] = &[
    "done",
    "fixed",
    "merged",
    "shipped",
    "complete",
    "completed",
    "resolved",
    "ok",
    "lgtm",
    "finished",
    "landed",
];

/// A built user-facing Done status card, ready for `StatusNote`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DoneCard {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) availability: String,
    pub(crate) details: String,
    pub(crate) action: Option<StatusAction>,
}

fn left_boundary_strict(chars: &[char], i: usize) -> bool {
    i == 0 || {
        let prev = chars[i - 1];
        !prev.is_alphanumeric() && !matches!(prev, '-' | '_' | '/' | '.' | '@' | '#')
    }
}

/// Like `left_boundary_strict`, but also allows a hyphen/dash immediately after a digit so the
/// second half of a range (`Q1147-Q1149`, `W12-W14`) is caught without matching hyphenated slugs.
fn left_boundary_tag(chars: &[char], i: usize) -> bool {
    if left_boundary_strict(chars, i) {
        return true;
    }
    i >= 2 && matches!(chars[i - 1], '-' | '\u{2013}' | '\u{2014}') && chars[i - 2].is_ascii_digit()
}

fn right_boundary_strict(chars: &[char], end: usize) -> bool {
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

/// Like `right_boundary_strict`, but also treats a hyphen range (`Q1147-Q1149`, `Q1147-1149`,
/// `W12-W14`, `R3-R5`) as a valid boundary so tag ranges are caught too.
fn right_boundary_tag(chars: &[char], end: usize) -> bool {
    if right_boundary_strict(chars, end) {
        return true;
    }
    if matches!(chars.get(end), Some('-' | '\u{2013}' | '\u{2014}')) {
        let after = chars.get(end + 1).copied();
        let after2 = chars.get(end + 2).copied();
        let followed_by_range_tag = after
            .is_some_and(|c| matches!(c, 'Q' | 'q' | 'W' | 'w' | 'R' | 'r'))
            && after2.is_some_and(|c| c.is_ascii_digit());
        let followed_by_digits = after.is_some_and(|c| c.is_ascii_digit());
        return followed_by_range_tag || followed_by_digits;
    }
    false
}

fn known_thread_id(items: &[WorkItem], token: &str) -> bool {
    items
        .iter()
        .any(|item| item.threads.iter().any(|thread| thread.session_id == token))
}

/// Strips `http://...` and `https://...` URLs from `text` before scanning for commit-like hex IDs
/// so a visual page URL (`.../visual/4c5954f22757...`) or PR URL inside text does not false-hit.
fn strip_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("http://").or_else(|| rest.find("https://")) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\''))
            .unwrap_or(after.len());
        out.push(' ');
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Finds internal references in user-facing Done card text (outside quotes/backticks/URLs):
/// `Q<n>` (including `Q1147-Q1149`), `W<n>`, `R<n>`, `S<n>:...`, `G[0-9a-z]{4}` thread refs, and
/// bare 7+ char commit hex hashes (`95575dda2`).
pub fn internal_refs_in_done_text(text: &str, items: &[WorkItem]) -> Vec<String> {
    let stripped = strip_urls(&unquoted(text));
    let chars: Vec<char> = stripped.chars().collect();
    let mut found: Vec<String> = Vec::new();
    let mut push_unique = |token: String| {
        if !found.iter().any(|seen| seen.eq_ignore_ascii_case(&token)) {
            found.push(token);
        }
    };
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // 1. Global/server refs starting with `S<digits>:` (e.g. `S1u:P2alb:G6vgz`, `S90:...`).
        if ch == 'S' && left_boundary_strict(&chars, i) {
            let mut end = i + 1;
            while end < chars.len() && chars[end].is_ascii_alphanumeric() {
                end += 1;
            }
            if end > i + 1 && chars[i + 1].is_ascii_digit() && chars.get(end) == Some(&':') {
                let mut ref_end = end + 1;
                while ref_end < chars.len()
                    && (chars[ref_end].is_ascii_alphanumeric() || chars[ref_end] == ':')
                {
                    ref_end += 1;
                }
                push_unique(chars[i..ref_end].iter().collect());
                i = ref_end;
                continue;
            }
        }
        // 2. Work-item (`W12`), question (`Q1147`), and user-request (`R31`) refs.
        if matches!(ch, 'W' | 'w' | 'Q' | 'q' | 'R' | 'r') && left_boundary_tag(&chars, i) {
            let mut end = i + 1;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            if end > i + 1 && chars[i + 1] != '0' && right_boundary_tag(&chars, end) {
                let prefix = ch.to_ascii_uppercase();
                let digits: String = chars[i + 1..end].iter().collect();
                push_unique(format!("{prefix}{digits}"));
                i = end;
                continue;
            }
        }
        // 3. Thread/session refs (`G[0-9a-z]{4}`), requiring a digit or a known attached thread ID.
        if ch == 'G' && left_boundary_strict(&chars, i) && i + 5 <= chars.len() {
            let tail = &chars[i + 1..i + 5];
            let all_base36 = tail
                .iter()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase());
            if all_base36 && right_boundary_strict(&chars, i + 5) {
                let token: String = chars[i..i + 5].iter().collect();
                let has_digit = tail.iter().any(|c| c.is_ascii_digit());
                if has_digit || known_thread_id(items, &token) {
                    push_unique(token);
                    i += 5;
                    continue;
                }
            }
        }
        // 4. Bare commit-like hex hashes of 7+ chars (with at least one digit and one hex letter,
        //    consistent case, matching `ask_guard.rs`).
        if ch.is_ascii_hexdigit() && left_boundary_strict(&chars, i) {
            let mut end = i;
            while end < chars.len() && chars[end].is_ascii_hexdigit() {
                end += 1;
            }
            let len = end - i;
            if len >= 7 && right_boundary_strict(&chars, end) {
                let slice = &chars[i..end];
                let has_digit = slice.iter().any(|c| c.is_ascii_digit());
                let has_lower_hex = slice.iter().any(|c| matches!(c, 'a'..='f'));
                let has_upper_hex = slice.iter().any(|c| matches!(c, 'A'..='F'));
                let consistent_case = !(has_lower_hex && has_upper_hex);
                if has_digit && (has_lower_hex || has_upper_hex) && consistent_case {
                    push_unique(slice.iter().collect());
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

fn task_instruction_prefix(headline: &str) -> Option<&'static str> {
    let trimmed = headline.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in TASK_TITLE_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if prefix.ends_with(' ')
                || prefix.ends_with(':')
                || prefix.ends_with('#')
                || rest.is_empty()
                || !rest.chars().next().is_some_and(|c| c.is_alphanumeric())
            {
                return Some(prefix.trim());
            }
        }
    }
    None
}

fn looks_too_terse(summary: &str) -> bool {
    let collapsed = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() < MIN_SUMMARY_CHARS {
        return true;
    }
    let normalized = collapsed
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase();
    TERSE_DONE_WORDS.contains(&normalized.as_str())
}

/// Validates the user-facing Done status card headline and summary for a Coordinator v2 `item done`.
/// Returns an actionable refusal message when the text would produce an unreadable Done card.
pub fn check_done_card(headline: &str, summary: &str, items: &[WorkItem]) -> Option<String> {
    let mut problems: Vec<String> = Vec::new();
    let clean_headline = headline.trim();
    if let Some(prefix) = task_instruction_prefix(clean_headline) {
        problems.push(format!(
            "The Done card title \"{clean_headline}\" reads like a task instruction (starts with \"{prefix}\"), not an outcome. Pass `--headline \"<2 to 6 plain words describing what changed>\"` (for example, `--headline \"Follow-on arrows added in Settings\"`)."
        ));
    }
    if clean_headline.contains("http://") || clean_headline.contains("https://") {
        problems.push(
            "Do not put a raw URL in the Done card title. Pass a plain outcome with `--headline \"<2 to 6 words>\"` and attach URLs with `--link <url>`."
                .to_string(),
        );
    }
    let headline_refs = internal_refs_in_done_text(clean_headline, items);
    if !headline_refs.is_empty() {
        problems.push(format!(
            "The Done card title contains internal refs ({}). Pass a plain outcome with `--headline \"<2 to 6 words>\"` without Q#, W#, R#, thread IDs, or commit hashes.",
            headline_refs.join(", ")
        ));
    }
    if looks_too_terse(summary) {
        problems.push(
            "The Done summary is too brief for the user to understand what changed. Write 1 to 2 plain sentences saying what changed (and where to see or try it for UI changes)."
                .to_string(),
        );
    }
    let summary_refs = internal_refs_in_done_text(summary, items);
    if !summary_refs.is_empty() {
        problems.push(format!(
            "Do not put internal refs ({}) in the user-facing Done summary. Rewrite the summary in plain words (what changed and where to see it), and move internal bookkeeping into `--note \"<bookkeeping>\"` (for agents only: the user finds it in the card's three dots).",
            summary_refs.join(", ")
        ));
    }
    if problems.is_empty() {
        None
    } else {
        Some(problems.join("\n"))
    }
}

/// Words that say a result was not fully tried.
const UNTRIED_WORDS: &[&str] = &[
    "untested",
    "not tested",
    "not been tested",
    "not yet tested",
    "never tested",
    "only tested",
    "tested only",
    "only checked on",
    "checked only on",
    "only tried on",
    "tried only on",
    "only verified on",
    "verified only on",
    "not verified",
    "unverified",
    "not tried",
    "not checked on",
    "could not test",
    "couldn't test",
    "can't test",
    "cannot test",
    "didn't test",
    "did not test",
    "haven't tested",
    "wasn't tested",
    "weren't tested",
    "isn't tested",
];

/// Refuses a Done card whose `--note` says something was not tested while its summary, the only part
/// the user reads, says nothing about it.
pub fn check_untried_is_told(summary: &str, note: &str) -> Option<String> {
    let plain = |words: &str| words.to_lowercase().replace('\u{2019}', "'");
    let tells = |words: &str| {
        let words = plain(words);
        UNTRIED_WORDS.iter().any(|untried| words.contains(untried))
    };
    if tells(summary) {
        return None;
    }
    let line = note
        .split(['\n', ';'])
        .flat_map(|line| line.split(". "))
        .map(str::trim)
        .find(|line| tells(line))?;
    Some(format!(
        "Your --note says \"{line}\", but the user does not read the note: it is in the card's three dots, for agents. Say in the summary too, in plain words, what was not tested (for example, \"Only tested on Linux so far.\")."
    ))
}

/// Plain-English availability badge replacing `"Landed: main"` (Q1088 `plain-pill`).
pub fn availability_label(landed: &str, release: &str) -> String {
    match landed.trim().to_ascii_lowercase().as_str() {
        "main" => "Ready after next rebuild".to_string(),
        "app" => "Live in your app now".to_string(),
        "release" => {
            let rel = release.trim();
            if rel.is_empty() {
                "Shipped in the latest release".to_string()
            } else {
                format!("Shipped in {rel}")
            }
        }
        "phone" => "Live on your phone".to_string(),
        "posted" => "Posted".to_string(),
        _ => String::new(),
    }
}

/// Strips a redundant `"Done: "` prefix when normalizing a headline for the card title.
pub fn clean_done_headline(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("done:") {
        let rest = trimmed[5..].trim();
        if !rest.is_empty() {
            return rest.to_string();
        }
    }
    trimmed.to_string()
}

/// Classifies a link into `(priority, action_label, short_markdown_label)`.
/// Lower priority number wins for the card's single footer action button. A Live page keeps its
/// priority whatever its purpose; `purpose` (declared by the agent, link_purpose.rs) only changes
/// its words, and a page without one says "Open Live page".
fn classify_link(url: &str, purpose: Option<LinkPurpose>) -> Option<(u8, String, String)> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return None;
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let segments: Vec<&str> = without_query.split('/').filter(|s| !s.is_empty()).collect();
    // GitHub PR: https://github.com/<owner>/<repo>/pull/<n>
    if let Some(pos) = segments.iter().position(|s| *s == "pull") {
        if let Some(num) = segments
            .get(pos + 1)
            .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
        {
            return Some((0, format!("Open PR #{num}"), format!("PR #{num}")));
        }
    }
    // Live page: http://127.0.0.1:<port>/visual/<id> or .../visual/<id>
    if segments.iter().any(|s| *s == "visual") {
        return Some(match purpose {
            Some(purpose) => (
                1,
                purpose.action_label().to_string(),
                purpose.short_label().to_string(),
            ),
            None => (1, "Open Live page".to_string(), "Live page".to_string()),
        });
    }
    // GitHub issue: https://github.com/<owner>/<repo>/issues/<n>
    if let Some(pos) = segments.iter().position(|s| *s == "issues") {
        if let Some(num) = segments
            .get(pos + 1)
            .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
        {
            return Some((2, format!("Open issue #{num}"), format!("Issue #{num}")));
        }
    }
    // GitHub commit: https://github.com/<owner>/<repo>/commit/<sha>
    if let Some(pos) = segments.iter().position(|s| *s == "commit") {
        if let Some(sha) = segments.get(pos + 1).filter(|s| s.len() >= 7) {
            let short: String = sha.chars().take(7).collect();
            return Some((3, "View commit".to_string(), format!("Commit {short}")));
        }
    }
    let host = segments.get(1).copied().unwrap_or("link");
    Some((4, "Open link".to_string(), host.to_string()))
}

/// Builds the complete user-facing Done status card (Q1086-Q1090). `link_purposes` names what
/// declared Live pages among `links` are for (`(url, purpose)`); other links keep generic words.
/// `demoted_page_ids` (lowercase `/visual/<id>` ids of Live pages that are already answered,
/// seen/opened, retired, or currently open in Inbox Pings) stay in the text for agents and are
/// never promoted to the primary footer action button.
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1114 `demote-old-page-cta`):
/// User: keep already-answered or already-open Live pages out of a Done card's primary footer
/// button (`Open Live page`), reserving the button for fresh previews, PRs, issues, or commits
/// while keeping prior decision pages in the text for agents.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_done_card(
    headline: &str,
    summary: &str,
    note: &str,
    landed: &str,
    release: &str,
    item_ref: &str,
    links: &[String],
    link_purposes: &[(String, LinkPurpose)],
    demoted_page_ids: &std::collections::HashSet<String>,
) -> DoneCard {
    let purpose_of = |url: &str| {
        link_purposes
            .iter()
            .find(|(declared, _)| declared.trim() == url)
            .map(|(_, purpose)| *purpose)
    };
    let is_demoted_page = |url: &str| {
        !demoted_page_ids.is_empty()
            && crate::visual_pages::page_id_of(url)
                .is_some_and(|id| demoted_page_ids.contains(&id.to_ascii_lowercase()))
    };
    let title = clean_done_headline(headline);
    let title = if title.is_empty() {
        "Completed update".to_string()
    } else {
        title
    };
    let body = summary.trim().to_string();
    let availability = availability_label(landed, release);

    let mut unique_links: Vec<String> = Vec::new();
    for link in links {
        let trimmed = link.trim();
        if !trimmed.is_empty() && !unique_links.iter().any(|l| l == trimmed) {
            unique_links.push(trimmed.to_string());
        }
    }

    let posted = landed.trim().eq_ignore_ascii_case("posted");
    // For an outward result (`--landed posted`) the posted message, email, ticket comment or
    // shared file is the result itself: the first link that is neither a Live page, a PR nor a
    // commit wins the button over all of them. Other finishes keep the priority order.
    let posted_action = posted
        .then(|| {
            unique_links.iter().find_map(|url| {
                let (priority, _, _) = classify_link(url, purpose_of(url))?;
                matches!(priority, 2 | 4).then(|| StatusAction {
                    label: "Open what was posted".to_string(),
                    url: url.clone(),
                })
            })
        })
        .flatten();
    // Single highest-priority footer action link (Q1089 `action-plus-details`), excluding any
    // demoted (already answered, seen, retired, or open-ping) Live page (Q1114).
    let action = posted_action.or_else(|| {
        unique_links
            .iter()
            .filter(|url| !is_demoted_page(url))
            .filter_map(|url| {
                let (priority, label, _) = classify_link(url, purpose_of(url))?;
                Some((
                    priority,
                    StatusAction {
                        label,
                        url: url.clone(),
                    },
                ))
            })
            .min_by_key(|(priority, _)| *priority)
            .map(|(_, action)| action)
    });

    // The text for agents, as Markdown: links, work item ref, landed target, and optional internal note.
    let mut meta_parts: Vec<String> = Vec::new();
    for url in &unique_links {
        if let Some((_, _, short_label)) = classify_link(url, purpose_of(url)) {
            meta_parts.push(format!("[{short_label}]({url})"));
        } else {
            meta_parts.push(format!("[{url}]({url})"));
        }
    }
    let item_ref = item_ref.trim();
    if !item_ref.is_empty() {
        meta_parts.push(item_ref.to_string());
    }
    let landed_trimmed = landed.trim();
    if !landed_trimmed.is_empty() && !landed_trimmed.eq_ignore_ascii_case("none") && !posted {
        let release_trimmed = release.trim();
        if landed_trimmed.eq_ignore_ascii_case("release") && !release_trimmed.is_empty() {
            meta_parts.push(format!("Landed: release ({release_trimmed})"));
        } else {
            meta_parts.push(format!("Landed: {landed_trimmed}"));
        }
    }

    let mut detail_blocks: Vec<String> = Vec::new();
    if !meta_parts.is_empty() {
        detail_blocks.push(meta_parts.join(" \u{00b7} "));
    }
    let note_trimmed = note.trim();
    if !note_trimmed.is_empty() {
        detail_blocks.push(format!("Note: {note_trimmed}"));
    }

    DoneCard {
        title,
        body,
        availability,
        details: detail_blocks.join("\n\n"),
        action,
    }
}
