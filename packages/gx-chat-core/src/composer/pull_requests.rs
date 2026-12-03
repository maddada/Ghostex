//! The composer's `#` pull request list: the project's open pull requests and its most recently
//! closed ones, as gxserver reads them (`server/src/session_chat_pull_requests.rs`), what each
//! row says, and the link a pick writes.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (Q5366 note): "Show only open ones and ones closed recently (75 most recent closed for
//! example). Write this note bottom of the list of prs". On the options page the user picked
//! Q5822 "two lines" (number and title, then the branch, checks and reviews under it, the state at
//! the end) and Q5823 "link": the pill reads `#1081` in the chat box and the agent receives the
//! PR's link, `[#1081](https://github.com/owner/repo/pull/1081)`. `#M` keeps picking messages.

use serde::{Deserialize, Serialize};

/// How many closed pull requests gxserver lists, newest first; the note below the list says so.
pub const CLOSED_PULL_REQUEST_LIMIT: usize = 75;

/// The heading above the composer's `#` list.
pub const PULL_REQUEST_SUGGESTION_HEADING: &str = "Pull requests";

/// The note at the bottom of the `#` list (the user's own words, Q5366).
pub const PULL_REQUEST_LIST_NOTE: &str = "Open pull requests and the 75 most recently closed";

/// The most rows the `#` list shows for one query.
const PULL_REQUEST_MATCH_LIMIT: usize = 60;

/// One pull request the `#` list can offer, as gxserver answers it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestChoice {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// `open`, `draft`, `merged` or `closed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// `passing`, `failing` or `pending`, for an open pull request that has checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    /// How many people reviewed it (their latest review each).
    #[serde(default)]
    pub reviews: u32,
}

/// The pull requests a `#` query names: by number when it is digits (`#108` finds 1080 and 1081),
/// else every word somewhere in the title or the branch. Open ones first, each group in the order
/// gxserver gave (newest first).
pub fn filter_pull_requests(choices: &[PullRequestChoice], query: &str) -> Vec<PullRequestChoice> {
    let query = query.trim().to_lowercase();
    let digits = !query.is_empty() && query.chars().all(|c| c.is_ascii_digit());
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut matches: Vec<PullRequestChoice> = choices
        .iter()
        .filter(|choice| {
            if digits {
                return choice.number.to_string().starts_with(&query);
            }
            let haystack = format!(
                "{} {} {}",
                choice.number,
                choice.title.to_lowercase(),
                choice.branch.as_deref().unwrap_or_default().to_lowercase()
            );
            words.iter().all(|word| haystack.contains(word))
        })
        .cloned()
        .collect();
    matches.sort_by_key(|choice| !is_open(choice));
    matches.truncate(PULL_REQUEST_MATCH_LIMIT);
    matches
}

fn is_open(choice: &PullRequestChoice) -> bool {
    matches!(choice.state.as_str(), "open" | "draft")
}

/// The row's first line after its number.
pub fn pull_request_label(choice: &PullRequestChoice) -> String {
    choice.title.clone()
}

/// The row's second line: the branch, then the checks and the reviews when there are any
/// (`fix/git-menu-sync · Checks failing · 1 review`).
pub fn pull_request_detail(choice: &PullRequestChoice) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(branch) = choice.branch.as_deref().filter(|branch| !branch.is_empty()) {
        parts.push(branch.to_string());
    }
    if is_open(choice) {
        match choice.checks.as_deref() {
            Some("passing") => parts.push("Checks passing".to_string()),
            Some("failing") => parts.push("Checks failing".to_string()),
            Some("pending") => parts.push("Checks running".to_string()),
            _ => {}
        }
    }
    match choice.reviews {
        0 => {}
        1 => parts.push("1 review".to_string()),
        count => parts.push(format!("{count} reviews")),
    }
    parts.join(" \u{b7} ")
}

/// The state word at the row's end.
pub fn pull_request_state_label(choice: &PullRequestChoice) -> &'static str {
    match choice.state.as_str() {
        "draft" => "Draft",
        "merged" => "Merged",
        "closed" => "Closed",
        _ => "Open",
    }
}

/// What a pick writes: the PR's number as the pill's label and its link as the destination, which
/// is what the agent receives.
pub fn pull_request_link(choice: &PullRequestChoice) -> String {
    crate::composer::trigger::file_reference(&choice.url, &format!("#{}", choice.number))
}

/// The number of a pull request link (`https://<host>/<owner>/<repo>/pull/<n>`), so the chat box
/// draws `[#1081](…/pull/1081)` as a pull request pill.
pub fn pull_request_number_of_url(url: &str) -> Option<u64> {
    let lowered = url.trim().to_ascii_lowercase();
    let rest = lowered
        .strip_prefix("https://")
        .or_else(|| lowered.strip_prefix("http://"))?;
    let segments: Vec<&str> = rest.split(['?', '#']).next()?.split('/').collect();
    match segments.as_slice() {
        [_host, owner, repo, "pull", number, ..] if !owner.is_empty() && !repo.is_empty() => {
            number.parse().ok()
        }
        _ => None,
    }
}
