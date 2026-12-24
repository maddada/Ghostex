//! What a finished worker's last message still needs from the user: the bullets of its Needs you
//! section, without the ones that are settled, already asked, or meant for its coordinator.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User (Q2600): what a finished worker still needs from them moves to the Inbox before it closes,
//! "and only if it is really still open (a PR that merged since is not)". So a point is left out when
//! it is about merging or answering on pull requests and issues that are all merged or closed, when it
//! names a question or a page (those are in the Inbox, or answered), and when its coordinator asked
//! the same since the worker's report.
//! SEE-ALSO: server/src/server/finished_worker_runtime.rs (who files them),
//! server/src/session_needs_you/thread.rs (`add_left_over_ask`).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::report_page::{
    bold_label, cut_at_word, first_sentence, heading_text, list_item, plain_words, section_label,
};
use super::work::WorkItem;
use crate::session_links::{parse_github_url, SessionLinkKind, SessionLinkRef};

const TITLE_MAX_CHARS: usize = 110;
const DETAIL_MAX_CHARS: usize = 4_000;
/// More than this from one worker go on one card.
const MAX_CARDS: usize = 4;

/// One thing a finished worker still needs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OpenPoint {
    pub title: String,
    /// The point as the worker wrote it.
    pub detail: String,
    /// Meant for its coordinator ("PM: run …"), not for the user.
    pub for_coordinator: bool,
    /// The pull requests and issues it names (`pr:owner/repo#12`).
    pub refs: Vec<String>,
}

/// The open points in `reply`, before anything is checked. `repo` is the worker's own
/// `owner/repo`, which a bare `#12` belongs to.
pub(crate) fn open_points(reply: &str, repo: Option<&str>) -> Vec<OpenPoint> {
    let mut points: Vec<OpenPoint> = needs_you_blocks(reply)
        .into_iter()
        .filter_map(|block| point_of(&block, repo))
        .collect();
    if points.iter().filter(|point| !point.for_coordinator).count() > MAX_CARDS {
        let (coordinator, user): (Vec<_>, Vec<_>) =
            points.into_iter().partition(|point| point.for_coordinator);
        let mut user = user.into_iter();
        points = user.by_ref().take(MAX_CARDS - 1).collect();
        let rest: Vec<OpenPoint> = user.collect();
        points.push(OpenPoint {
            title: format!("{} more points: {}", rest.len(), rest[0].title),
            detail: clipped(
                &rest
                    .iter()
                    .map(|point| format!("- {}", point.detail.replace('\n', "\n  ")))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            ..OpenPoint::default()
        });
        points.extend(coordinator);
    }
    points
}

/// The top-level bullets of the Needs you and Open questions sections, each with the lines under it;
/// a section with no bullets is one block.
fn needs_you_blocks(reply: &str) -> Vec<String> {
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let (mut inside, mut fenced) = (false, false);
    for line in reply.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && list_item(trimmed).is_none() && !trimmed.starts_with('>') {
            if let Some(label) = section_label(trimmed) {
                inside = matches!(label.as_str(), "needs you" | "open questions");
                if inside {
                    blocks.push(Vec::new());
                }
                continue;
            }
            // Another heading ends the section; a bold line inside a bullet does not.
            if inside && heading_text(trimmed).is_some() && !line.starts_with([' ', '\t']) {
                inside = false;
                continue;
            }
        }
        if !inside {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        match list_item(trimmed) {
            Some(item) if !fenced && indent <= 1 => blocks.push(vec![item]),
            _ => {
                if let Some(block) = blocks.last_mut() {
                    block.push(line);
                }
            }
        }
    }
    blocks
        .into_iter()
        .map(|lines| dedent(&lines))
        .filter(|block| !block.is_empty())
        .collect()
}

/// The first line as it is, the others without the indent they share.
fn dedent(lines: &[&str]) -> String {
    let shared = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| match at {
            0 => line.trim(),
            _ => line.get(shared..).unwrap_or_default().trim_end(),
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn point_of(block: &str, repo: Option<&str>) -> Option<OpenPoint> {
    if says_nothing(block) || names_a_question(block) {
        return None;
    }
    Some(OpenPoint {
        title: title_of(block)?,
        detail: clipped(block),
        for_coordinator: is_for_coordinator(block),
        refs: github_refs(block, repo),
    })
}

/// "Nothing", "None right now", "No action needed".
fn says_nothing(block: &str) -> bool {
    let words = words_of(block);
    let first = words.first().map(String::as_str).unwrap_or_default();
    words.is_empty()
        || (matches!(first, "nothing" | "none") && words.len() <= 8)
        || (first == "no"
            && words.len() <= 6
            && words
                .iter()
                .any(|word| matches!(word.as_str(), "action" | "needed" | "questions")))
}

/// Names a question by its tag (`Q2257`) or links a Live page: both reach the user by themselves.
fn names_a_question(block: &str) -> bool {
    block.contains("/visual/")
        || block
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| {
                word.strip_prefix('Q').is_some_and(|digits| {
                    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
                })
            })
}

/// The point starts by naming the coordinator: "**PM:** run …", "Coordinator: wake this thread …".
fn is_for_coordinator(block: &str) -> bool {
    let plain = plain_words(block.lines().next().unwrap_or_default());
    plain.split_once(':').is_some_and(|(who, _)| {
        let who = who.trim().to_ascii_lowercase();
        who == "pm" || who == "coordinator" || who == "orchestrator" || who == "for the coordinator"
    })
}

fn title_of(block: &str) -> Option<String> {
    let first = block.lines().next().unwrap_or_default();
    let label = bold_label(first);
    let mut plain = plain_words(first);
    // "Phone: should …" keeps its label, "Approve …: \"the whole reply\"" stops before the quote.
    let after_label = label
        .as_ref()
        .and_then(|label| plain.strip_prefix(label.as_str()))
        .map(|rest| rest.trim_start_matches([':', '.', ' ']).to_string());
    if let (Some(label), Some(rest)) = (label, after_label) {
        plain = if rest.is_empty() {
            label
        } else {
            format!("{}: {rest}", label.trim_end_matches('.'))
        };
    }
    for open in [": \"", ": \u{201c}", " \"", " \u{201c}"] {
        if let Some(at) = plain.find(open) {
            // A quoted reply, not a quoted word.
            if at >= 20 && plain[at..].chars().count() > 60 {
                plain.truncate(at);
            }
        }
    }
    let sentence = first_sentence(&plain).trim().trim_end_matches([':', '.']);
    let title = if sentence.chars().count() <= TITLE_MAX_CHARS {
        sentence.to_string()
    } else {
        cut_at_word(sentence, TITLE_MAX_CHARS)
    };
    (title.chars().count() >= 3).then_some(title)
}

fn clipped(text: &str) -> String {
    if text.chars().count() <= DETAIL_MAX_CHARS {
        text.to_string()
    } else {
        cut_at_word(text, DETAIL_MAX_CHARS)
    }
}

/// The GitHub pull requests and issues `text` names, by link or as `#12` (of `repo`).
fn github_refs(text: &str, repo: Option<&str>) -> Vec<String> {
    let mut refs: Vec<String> = Vec::new();
    let mut add = |link: SessionLinkRef| {
        let key = link.key();
        if !refs.contains(&key) {
            refs.push(key);
        }
    };
    let mut bare = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("https://github.com/") {
        bare.push_str(&rest[..at]);
        let url = &rest[at..];
        let end = url
            .find(|c: char| {
                c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '`' | ',')
            })
            .unwrap_or(url.len());
        if let Some(link) = parse_github_url(&url[..end]) {
            add(link);
        }
        rest = &url[end..];
    }
    bare.push_str(rest);
    let linked: Vec<u64> = refs_numbers(&refs);
    if let Some(repo) = repo.filter(|repo| repo.matches('/').count() == 1) {
        for (at, _) in bare.match_indices('#') {
            let named_repo = bare[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'));
            let digits: String = bare[at + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let Ok(number) = digits.parse::<u64>() else {
                continue;
            };
            // The text of a link already counted, or another repo's `name#12`.
            if number == 0 || named_repo || linked.contains(&number) {
                continue;
            }
            refs.push(
                SessionLinkRef::Github {
                    kind: SessionLinkKind::Issue,
                    repo: repo.to_ascii_lowercase(),
                    number,
                }
                .key(),
            );
        }
    }
    refs.dedup();
    refs
}

fn refs_numbers(refs: &[String]) -> Vec<u64> {
    refs.iter()
        .filter_map(|key| key.rsplit_once('#')?.1.parse().ok())
        .collect()
}

/// Whether what the point asks is over: it is about merging, reviewing or answering on what it
/// names, and `is_finished` says all of that merged or closed. A point that only mentions a merged
/// pull request ("after the rebuild, try …, #12") stays.
pub(crate) fn is_settled(point: &OpenPoint, is_finished: impl Fn(&str) -> bool) -> bool {
    const ABOUT_THE_REF: &[&str] = &[
        "merge", "land", "review", "approve", "reply", "post", "comment", "answer", "close",
    ];
    // Only the asking part: the reply it proposes can hold any word.
    let asks = words_of(&point.title);
    !point.refs.is_empty()
        && asks
            .iter()
            .any(|word| ABOUT_THE_REF.contains(&word.as_str()))
        && point.refs.iter().all(|key| is_finished(key))
}

/// Whether the coordinator asked the user the same since the worker's report: a question that names
/// the same pull request or issue, or one on the worker's own line of work in mostly the same words.
pub(crate) fn is_asked_already(
    point: &OpenPoint,
    items: &[WorkItem],
    is_workers_item: impl Fn(&WorkItem) -> bool,
    reported_at: &str,
) -> bool {
    let numbers = refs_numbers(&point.refs);
    let words = telling_words(&point.title);
    items.iter().any(|item| {
        let own = is_workers_item(item);
        item.asks
            .iter()
            .filter(|ask| ask.asked_at.as_str() >= reported_at)
            .any(|ask| {
                let text = format!("{} {}", ask.text, ask.detail);
                let same_ref = numbers.iter().any(|number| {
                    text.split(|c: char| !c.is_ascii_digit())
                        .any(|digits| digits.parse() == Ok(*number))
                });
                let asked = telling_words(&ask.text);
                let shared = words.intersection(&asked).count();
                let smaller = words.len().min(asked.len()).max(1);
                same_ref
                    || (words == asked && !words.is_empty())
                    || (own && shared >= 2 && shared * 2 >= smaller)
            })
    })
}

fn words_of(text: &str) -> Vec<String> {
    plain_words(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Words that say what a question is about: no short or common ones.
fn telling_words(text: &str) -> HashSet<String> {
    const COMMON: &[&str] = &[
        "this", "that", "with", "from", "should", "want", "would", "your", "them", "when", "once",
        "after", "before", "have", "what", "which", "here", "they",
    ];
    words_of(text)
        .into_iter()
        .filter(|word| word.chars().count() >= 4 && !COMMON.contains(&word.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::WorkAsk;

    const REPO: Option<&str> = Some("acme/app");

    fn titles(reply: &str) -> Vec<String> {
        open_points(reply, REPO)
            .into_iter()
            .map(|point| point.title)
            .collect()
    }

    #[test]
    fn the_needs_you_bullets_become_points_with_everything_under_them() {
        let points = open_points(
            "✅ **Done:**\n- Fixed it (#9)\n\n❓ **Needs you:**\n- OK to post this reply on #1816?\n  > Thanks, fixed.\n  > It ships next week.\n- **Phone:** should it get a Docs entry? It has no rail.\n",
            REPO,
        );
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].title, "OK to post this reply on #1816?");
        assert_eq!(
            points[0].detail,
            "OK to post this reply on #1816?\n> Thanks, fixed.\n> It ships next week."
        );
        assert_eq!(points[0].refs, ["issue:acme/app#1816"]);
        assert_eq!(points[1].title, "Phone: should it get a Docs entry?");
    }

    #[test]
    fn other_sections_and_empty_ones_give_nothing() {
        assert!(
            titles("✅ **Done:**\n- Merge it later\n\n💡 **Suggestions:**\n- Ask them").is_empty()
        );
        assert!(titles("❓ **Needs you:**\n- Nothing right now.").is_empty());
        assert!(titles("## Needs you\nNone").is_empty());
        assert!(titles("## Needs you\n- No action needed").is_empty());
        assert_eq!(
            titles("## Needs you\nPick a name for it."),
            ["Pick a name for it"]
        );
    }

    #[test]
    fn a_long_quoted_reply_stays_out_of_the_title() {
        let quoted = "Approve or edit this reply to the reporter; I haven't posted anything: \"We've merged a fix for this. Pages in the built-in browser now see your real screen size.\"";
        assert_eq!(
            titles(&format!("❓ **Needs you:**\n- {quoted}")),
            ["Approve or edit this reply to the reporter; I haven't posted anything"]
        );
    }

    #[test]
    fn questions_and_pages_are_left_to_the_inbox() {
        assert!(titles("❓ **Needs you:**\n- Answer Q2257 in your Inbox.\n- Answer [the page](http://127.0.0.1:58744/visual/ab12)").is_empty());
    }

    #[test]
    fn what_the_coordinator_must_do_is_marked_as_theirs() {
        let points = open_points(
            "❓ **Needs you:**\n- **PM:** run the release step.\n- Coordinator: wake this thread.\n- Approve the rule when your coordinator proposes it.",
            REPO,
        );
        assert_eq!(
            points
                .iter()
                .map(|point| point.for_coordinator)
                .collect::<Vec<_>>(),
            [true, true, false]
        );
    }

    #[test]
    fn a_long_list_ends_in_one_card_for_the_rest() {
        let reply = (1..=7).fold("❓ **Needs you:**\n".to_string(), |text, number| {
            format!("{text}- Check thing number {number}\n")
        });
        let points = open_points(&reply, REPO);
        assert_eq!(points.len(), MAX_CARDS);
        assert_eq!(points[3].title, "4 more points: Check thing number 4");
        assert!(points[3].detail.contains("Check thing number 7"));
    }

    #[test]
    fn a_merge_is_settled_once_everything_it_names_is_finished() {
        let point =
            |text: &str| open_points(&format!("❓ **Needs you:**\n- {text}"), REPO).remove(0);
        let merge = point("Merge [PR #396](https://github.com/acme/phone/pull/396) and #12.");
        assert_eq!(merge.refs, ["pr:acme/phone#396", "issue:acme/app#12"]);
        assert!(is_settled(&merge, |_| true));
        assert!(!is_settled(&merge, |key| key.ends_with("396")));
        // Merged, but the check itself is still to do.
        assert!(!is_settled(
            &point("After the rebuild, try the menu (#12)."),
            |_| true
        ));
        assert!(!is_settled(
            &point("Post the reply to the reporter."),
            |_| true
        ));
        assert_eq!(point("See phone#44 and #0.").refs, Vec::<String>::new());
    }

    #[test]
    fn a_question_the_coordinator_asked_since_is_not_asked_again() {
        let point = open_points(
            "❓ **Needs you:**\n- Should the phone get a Docs entry (#77)?",
            REPO,
        )
        .remove(0);
        let item = |text: &str, asked_at: &str| WorkItem {
            asks: vec![WorkAsk {
                text: text.into(),
                asked_at: asked_at.into(),
                ..WorkAsk::default()
            }],
            ..WorkItem::default()
        };
        let asked = |text: &str, at: &str, own: bool| {
            is_asked_already(
                &point,
                &[item(text, at)],
                |_| own,
                "2026-12-24T10:00:00.000Z",
            )
        };
        assert!(asked(
            "Docs entry on the phone?",
            "2026-12-24T10:05:00.000Z",
            true
        ));
        assert!(!asked(
            "Docs entry on the phone?",
            "2026-12-24T09:05:00.000Z",
            true
        ));
        assert!(!asked(
            "Docs entry on the phone?",
            "2026-12-24T10:05:00.000Z",
            false
        ));
        assert!(asked("Fix #77 now?", "2026-12-24T10:05:00.000Z", false));
        assert!(!asked(
            "Merge the phone update?",
            "2026-12-24T10:05:00.000Z",
            true
        ));
    }
}
