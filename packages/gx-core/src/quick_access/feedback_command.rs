//! Send Bug / Feedback in the search: one command, found however someone says it.
//!
//! CDXC:QuickAccess 2026-12-28 DECISION:
//! User: "also pelase add Send Bug / Feedback with AI to the actions in cmd + k. add it in multiple ways (like report a bug with ai also)". It is one row that goes by the name closest to what is typed, never two rows for the same window. Words that ask for it (`asks`) put it on top of the search, above chats, Live pages and files, which replaces "a best match when it is no chat" (CDXC:QuickAccess 2026-12-25 in search_rows.rs) for this command.
//! SEE-ALSO: src/search/feedbackCommand.ts in the phone app (the same words), packages/gx-core/src/sidebar_menu/navigation.rs (the ☰ menu's row).

use crate::text_search::folded_terms;

pub(crate) const KEY: &str = "feedback";
const SEND: &str = "Send Bug / Feedback with AI";
const REPORT: &str = "Report a Bug with AI";
/// What finds the row beside its name.
pub(crate) const SEARCH_TEXT: &str = "Send Bug / Feedback with AI Report a Bug with AI bug report problem issue something is broken not working support contact suggest a feature request idea";

/// One of these alone asks for the command.
const ASKING: &[&str] = &[
    "broken",
    "bug",
    "bugs",
    "contact",
    "feedback",
    "issue",
    "issues",
    "problem",
    "problems",
    "report",
    "suggest",
    "suggestion",
    "suggestions",
    "support",
];
/// Both of these together do too.
const ASKING_TOGETHER: &[[&str; 2]] = &[
    ["feature", "idea"],
    ["feature", "request"],
    ["not", "working"],
];
/// May stand beside them. Any other word means something else is looked for ("fix login bug").
const BESIDE: &[&str] = &[
    "a",
    "ai",
    "an",
    "developer",
    "developers",
    "feature",
    "ghostex",
    "give",
    "idea",
    "is",
    "my",
    "new",
    "not",
    "request",
    "send",
    "something",
    "team",
    "the",
    "to",
    "with",
    "working",
];
/// What the two names are picked by.
const SEND_WORDS: &[&str] = &["send", "bug", "feedback", "with", "ai"];
const REPORT_WORDS: &[&str] = &[
    "report", "a", "bug", "with", "ai", "broken", "issue", "issues", "problem", "problems", "not",
    "working",
];

fn words(query: &str) -> Vec<String> {
    folded_terms(query)
        .iter()
        .flat_map(|term| term.split(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether the typed words ask for this command and for nothing else.
pub(crate) fn asks(query: &str) -> bool {
    let words = words(query);
    let Some((last, before)) = words.split_last() else {
        return false;
    };
    let known = |word: &str| ASKING.contains(&word) || BESIDE.contains(&word);
    let asked = |words: &[String]| {
        let has = |wanted: &str| words.iter().any(|word| word == wanted);
        ASKING.iter().any(|word| has(word))
            || ASKING_TOGETHER
                .iter()
                .any(|[one, other]| has(one) && has(other))
    };
    if !before.iter().all(|word| known(word)) {
        return false;
    }
    if known(last) {
        return asked(&words);
    }
    // The word still being typed: any start of a known one once they asked, and from its third
    // letter the start of one that asks, with another word before it.
    let starts = |list: &[&str]| list.iter().any(|word| word.starts_with(last.as_str()));
    let begun = !before.is_empty() && last.chars().count() >= 3 && starts(ASKING);
    begun || (asked(before) && (starts(ASKING) || starts(BESIDE)))
}

/// The name that holds more of the typed words.
pub(crate) fn title(query: &str) -> &'static str {
    let words = words(query);
    let held = |name: &[&str]| {
        words
            .iter()
            .filter(|typed| name.iter().any(|word| word.starts_with(typed.as_str())))
            .count()
    };
    if held(REPORT_WORDS) > held(SEND_WORDS) {
        REPORT
    } else {
        SEND
    }
}
