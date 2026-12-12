//! Smart Later-item matching, release supersession, and import hygiene for Coordinators v2.
//!
//! CDXC:Coordinators 2026-12-12 DECISION:
//! User, after finding 20 active items stuck in Ghostex PM v2's Later list (9 already shipped,
//! partly done, or superseded — including Grok Build W72, Muse W105, Blank status pages W81,
//! Language-file publish W70, and Release 12.16.0 W184 — plus a mis-wired R99 on W85):
//! On "Why finished work stayed stuck in Later" (Q1102-Q1104) they picked:
//! - Q1102 `smart-match-auto-close`: match open Later items on `start-thread` and `item done` so
//!   new work reuses or closes old Later twins automatically, and auto-close verified shipped
//!   items quietly into Inbox > Recent instead of asking the user to click Drop manually.
//! - Q1104 `reuse-later-on-start`, `close-snooze-loophole`, `import-hygiene-and-r-remap`,
//!   `retire-older-releases`, `separate-reminders`:
//!   1. Reuse matching open Later items on `start-thread` and surface them on `item add`.
//!   2. Stop no-op `item edit --status later` from resetting the 3-day stale timer.
//!   3. Filter already-shipped / superseded Later items on `coordinator import` and prevent R#
//!      request collisions on transfer.
//!   4. Auto-close superseded `Release <version>` Later items when a newer release ships.
//!   5. Separate intentional user reminders (`reason = "reminder"`) from bug backlog so they do
//!      not trigger the 3-day stale-Later nag.

use std::collections::HashSet;

use super::work::WorkItem;
use super::work_requests::{normalized_links, ArchivedWorkItem};

/// Common words ignored when matching a new task or finished item against open `Later` items so
/// broad phrases ("fix bug", "add support", "ghostex later") never cause false matches.
const MATCH_STOPWORDS: &[&str] = &[
    "about",
    "add",
    "after",
    "again",
    "agent",
    "agents",
    "also",
    "been",
    "before",
    "build",
    "cant",
    "change",
    "changes",
    "check",
    "close",
    "could",
    "decide",
    "does",
    "done",
    "dont",
    "feature",
    "file",
    "files",
    "fix",
    "fixed",
    "for",
    "from",
    "ghostex",
    "have",
    "here",
    "implement",
    "into",
    "investigate",
    "issue",
    "issues",
    "item",
    "items",
    "just",
    "keep",
    "later",
    "like",
    "line",
    "make",
    "more",
    "need",
    "needs",
    "next",
    "only",
    "onto",
    "open",
    "please",
    "review",
    "same",
    "should",
    "show",
    "some",
    "still",
    "support",
    "task",
    "than",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "they",
    "this",
    "thread",
    "threads",
    "update",
    "using",
    "want",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "why",
    "will",
    "with",
    "work",
    "working",
    "would",
    "your",
];

/// Parsed `major.minor.patch` release version for comparing `Release <ver>` items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Extracts a `major.minor[.patch]` version from a token like `12.16.0`, `v13.0.0`, or `13.2`.
pub fn parse_semver_token(raw: &str) -> Option<SemVer> {
    let trimmed = raw
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .trim_start_matches(['v', 'V']);
    let parts: Vec<&str> = trimmed.split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    if parts
        .iter()
        .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let major: u64 = parts[0].parse().ok()?;
    let minor: u64 = parts[1].parse().ok()?;
    let patch: u64 = if parts.len() == 3 {
        parts[2].parse().ok()?
    } else {
        0
    };
    // Avoid matching years like `2026.12` or tiny single-digit section numbers like `1.0`.
    if major >= 2000 {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
    })
}

/// Returns `Some(SemVer)` when `title` strictly names a release-tracking item such as
/// `"Release 12.16.0 (...)"`, `"Ship 13.0.0"`, or `"v13.1.0 release"`. Regular feature items
/// merely held for a release (e.g. `"Fix tooltips for 13.1"`) return `None` so only release
/// tracker items are ever auto-retired when a newer release ships.
pub fn release_tracker_version(title: &str) -> Option<SemVer> {
    let trimmed = title.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("release ") {
        r
    } else if let Some(r) = lower.strip_prefix("ship ") {
        r
    } else if let Some(r) = lower.strip_prefix("cut release ") {
        r
    } else if let Some(r) = lower.strip_prefix("publish release ") {
        r
    } else if lower.starts_with('v')
        && lower.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        && lower.contains("release")
    {
        lower.as_str()
    } else {
        return None;
    };
    let first_tok = rest.split_whitespace().next()?;
    parse_semver_token(first_tok)
}

/// Extracts the shipped release version from a finished work item (`title`, `release`, or `now`
/// when `landed == "release"` or the title itself is a release tracker).
pub fn finished_release_version(item: &WorkItem) -> Option<SemVer> {
    if let Some(v) = release_tracker_version(&item.title) {
        return Some(v);
    }
    if item.landed.eq_ignore_ascii_case("release") {
        if !item.release.trim().is_empty() {
            for tok in item.release.split_whitespace() {
                if let Some(v) = parse_semver_token(tok) {
                    return Some(v);
                }
            }
        }
        for tok in item
            .title
            .split_whitespace()
            .chain(item.now.split_whitespace())
        {
            if let Some(v) = parse_semver_token(tok) {
                if v.major >= 2 {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Extracts canonical GitHub issue/PR URLs and `#<digits>` issue numbers (`>= 2` digits) from
/// text and links.
pub fn extract_issue_refs(text: &str, links: &[String]) -> HashSet<String> {
    let mut refs = HashSet::new();
    let mut scan = |s: &str| {
        for tok in s.split_whitespace() {
            let cleaned = tok.trim_matches(|c: char| {
                matches!(
                    c,
                    '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | ';' | '.' | ':' | '`'
                )
            });
            if let Some(rest) = cleaned
                .strip_prefix("https://github.com/")
                .or_else(|| cleaned.strip_prefix("http://github.com/"))
            {
                let parts: Vec<&str> = rest.split('/').collect();
                if parts.len() >= 4 && matches!(parts[2], "issues" | "pull") {
                    let digits: String =
                        parts[3].chars().take_while(char::is_ascii_digit).collect();
                    if digits.len() >= 2 {
                        refs.insert(format!(
                            "gh:{}/{}/{}",
                            parts[0].to_ascii_lowercase(),
                            parts[1].to_ascii_lowercase(),
                            digits
                        ));
                        refs.insert(format!("#{digits}"));
                    }
                }
            } else if let Some(rest) = cleaned.strip_prefix('#') {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if digits.len() >= 2 && digits.len() == rest.len() {
                    refs.insert(format!("#{digits}"));
                }
            }
        }
    };
    scan(text);
    for link in links {
        scan(link);
    }
    refs
}

/// Meaningful lowercase content tokens for title/topic similarity.
pub fn content_tokens(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|tok| tok.to_ascii_lowercase())
        .filter(|tok| {
            tok.len() >= 3
                && !tok.chars().all(|c| c.is_ascii_digit())
                && !MATCH_STOPWORDS.contains(&tok.as_str())
        })
        .collect()
}

/// Compact normalized title string (alphanumeric words only, stopwords stripped).
fn normalized_phrase(text: &str) -> String {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|tok| tok.to_ascii_lowercase())
        .filter(|tok| !tok.is_empty() && !MATCH_STOPWORDS.contains(&tok.as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// High-confidence score (`Some(score)`) when a candidate `(title, detail, links)` matches a
/// `Later` item. Reminders (`reason == "reminder"`) only match on exact normalized phrase or
/// explicit shared GitHub issue/PR reference so deliberate user reminders are never false-closed.
pub fn later_match_score(
    later: &WorkItem,
    cand_title: &str,
    cand_extra: &str,
    cand_links: &[String],
) -> Option<usize> {
    let later_links = normalized_links(later);
    let later_refs = extract_issue_refs(&format!("{} {}", later.title, later.now), &later_links);
    let cand_refs = extract_issue_refs(&format!("{cand_title} {cand_extra}"), cand_links);
    if !later_refs.is_empty() && !cand_refs.is_empty() {
        let shared_refs = later_refs.intersection(&cand_refs).count();
        if shared_refs > 0 {
            return Some(100 + shared_refs * 10);
        }
    }

    let later_phrase = normalized_phrase(&later.title);
    let cand_phrase = normalized_phrase(cand_title);
    if !later_phrase.is_empty() && !cand_phrase.is_empty() {
        if later_phrase == cand_phrase {
            return Some(90);
        }
        let later_words = later_phrase.split_whitespace().count();
        let cand_words = cand_phrase.split_whitespace().count();
        if later_words >= 2
            && cand_words >= 2
            && (later_phrase.contains(&cand_phrase) || cand_phrase.contains(&later_phrase))
        {
            if later.reason != "reminder" {
                return Some(80);
            }
        }
    }

    // Reminders never fuzzy-match on loose keyword overlap.
    if later.reason == "reminder" {
        return None;
    }

    let later_tokens = content_tokens(&later.title);
    let cand_tokens = content_tokens(cand_title);
    if later_tokens.is_empty() || cand_tokens.is_empty() {
        return None;
    }
    let overlap = later_tokens.intersection(&cand_tokens).count();
    let min_len = later_tokens.len().min(cand_tokens.len());
    // High precision:
    // - At least 2 meaningful shared tokens on short titles (<=3 tokens on the shorter side), OR
    // - At least 3 meaningful shared tokens covering >=50% of the shorter title.
    let strong = (overlap >= 3 && overlap * 2 >= min_len)
        || (overlap == 2 && min_len <= 3 && overlap * 2 >= min_len);
    if strong {
        return Some(50 + overlap * 5);
    }
    None
}

/// Whether `item` is an open, threadless `Later` item eligible for reuse or auto-close.
pub fn is_open_threadless_later(item: &WorkItem) -> bool {
    item.dropped_at.is_none()
        && item.finished_at.is_none()
        && !item.for_thread
        && item.status == "later"
        && item.threads.is_empty()
}

/// Finds the best matching open threadless `Later` item for a newly started thread (`start-thread`)
/// so Ghostex reuses it instead of minting a duplicate `W#`.
pub fn find_reusable_later_for_thread<'a>(
    items: &'a [WorkItem],
    title: &str,
    task: &str,
    links: &[String],
) -> Option<&'a WorkItem> {
    items
        .iter()
        .filter(|item| is_open_threadless_later(item))
        .filter_map(|item| {
            let score = later_match_score(item, title, task, links)?;
            Some((score, item.number, item))
        })
        .max_by_key(|(score, num, _)| (*score, -(*num)))
        .map(|(_, _, item)| item)
}

/// Finds open `Later` items matching a newly added title so `item add` can warn before duplicates
/// accumulate.
pub fn find_matching_open_later<'a>(
    items: &'a [WorkItem],
    title: &str,
    links: &[String],
) -> Vec<&'a WorkItem> {
    let mut hits: Vec<(usize, i64, &'a WorkItem)> = items
        .iter()
        .filter(|item| {
            item.dropped_at.is_none()
                && item.finished_at.is_none()
                && !item.for_thread
                && item.status == "later"
        })
        .filter_map(|item| {
            let score = later_match_score(item, title, "", links)?;
            Some((score, item.number, item))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    hits.into_iter().take(3).map(|(_, _, item)| item).collect()
}

/// Reason an open `Later` item was auto-closed when `done_item` finished.
#[derive(Clone, Debug)]
pub struct AutoCloseCandidate {
    pub number: i64,
    pub reason: String,
    pub landed: String,
}

/// Finds open threadless `Later` (and superseded older `Release <ver>` `Later`/`waiting`) items
/// that should be auto-closed when `done_item` finishes.
pub fn find_auto_close_candidates_on_done(
    all_items: &[WorkItem],
    done_item: &WorkItem,
) -> Vec<AutoCloseCandidate> {
    let done_links = normalized_links(done_item);
    let done_release = finished_release_version(done_item);
    let mut out = Vec::new();
    for other in all_items {
        if other.number == done_item.number
            || other.dropped_at.is_some()
            || other.finished_at.is_some()
            || other.status == "finished"
            || other.for_thread
            || !other.threads.is_empty()
        {
            continue;
        }
        // 1. Superseded older `Release <ver>` items (`retire-older-releases`, Q1104).
        if let Some(shipped_ver) = done_release {
            if matches!(other.status.as_str(), "later" | "waiting") {
                if let Some(older_ver) = release_tracker_version(&other.title) {
                    if older_ver < shipped_ver {
                        out.push(AutoCloseCandidate {
                            number: other.number,
                            reason: format!(
                                "Superseded by {} ({}, v{shipped_ver})",
                                done_item.reference(),
                                done_item.title
                            ),
                            landed: "release".to_string(),
                        });
                        continue;
                    }
                }
            }
        }
        // 2. High-confidence matching open `Later` twin (`smart-match-auto-close`, Q1102).
        if other.status == "later"
            && later_match_score(other, &done_item.title, &done_item.now, &done_links).is_some()
        {
            let landed = if done_item.landed.is_empty() {
                "none".to_string()
            } else {
                done_item.landed.clone()
            };
            out.push(AutoCloseCandidate {
                number: other.number,
                reason: format!(
                    "Auto-closed: covered by {} ({})",
                    done_item.reference(),
                    done_item.title
                ),
                landed,
            });
        }
    }
    out
}

/// Checks whether a candidate source `Later` item during `coordinator import` is already covered
/// by a finished live/archived item on destination or superseded by a newer shipped release.
pub fn already_shipped_reason_for_import(
    candidate: &WorkItem,
    dest_items: &[WorkItem],
    dest_archived: &[ArchivedWorkItem],
    source_items: &[WorkItem],
) -> Option<String> {
    if candidate.status != "later"
        || !candidate.threads.is_empty()
        || candidate.asks.iter().any(|a| a.is_open())
    {
        return None;
    }
    // Check superseded older `Release <ver>` against finished releases on dest or source.
    if let Some(cand_ver) = release_tracker_version(&candidate.title) {
        let newest_dest = dest_items
            .iter()
            .filter(|it| {
                it.dropped_at.is_none() && (it.finished_at.is_some() || it.status == "finished")
            })
            .filter_map(|it| {
                finished_release_version(it).map(|v| (v, it.reference(), it.title.clone()))
            });
        let newest_src = source_items
            .iter()
            .filter(|it| {
                it.dropped_at.is_none() && (it.finished_at.is_some() || it.status == "finished")
            })
            .filter_map(|it| {
                finished_release_version(it).map(|v| (v, it.reference(), it.title.clone()))
            });
        let newest_arch = dest_archived.iter().filter_map(|it| {
            release_tracker_version(&it.title)
                .map(|v| (v, format!("W{}", it.number), it.title.clone()))
        });
        if let Some((newer_ver, wref, title)) = newest_dest
            .chain(newest_src)
            .chain(newest_arch)
            .filter(|(v, _, _)| *v > cand_ver)
            .max_by_key(|(v, _, _)| *v)
        {
            return Some(format!("Superseded by {wref} ({title}, v{newer_ver})"));
        }
    }
    // Check against finished live items on destination.
    for done in dest_items {
        if done.dropped_at.is_some()
            || (done.finished_at.is_none() && done.status != "finished")
            || done.for_thread
        {
            continue;
        }
        let links = normalized_links(done);
        if later_match_score(candidate, &done.title, &done.now, &links).is_some() {
            return Some(format!(
                "Already shipped on destination as {} ({})",
                done.reference(),
                done.title
            ));
        }
    }
    // Check against archived finished items on destination.
    for arch in dest_archived {
        if later_match_score(candidate, &arch.title, &arch.summary, &[]).is_some() {
            return Some(format!(
                "Already shipped on destination as W{} ({})",
                arch.number, arch.title
            ));
        }
    }
    None
}
