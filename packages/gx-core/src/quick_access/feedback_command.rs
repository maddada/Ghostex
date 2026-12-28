//! Send Bug / Feedback in the search: one command, found however someone says it.
//!
//! CDXC:QuickAccess 2026-12-28 DECISION:
//! User: "also pelase add Send Bug / Feedback with AI to the actions in cmd + k. add it in multiple ways (like report a bug with ai also)". It is one row that goes by the name closest to what is typed, never two rows for the same window. Words that clearly ask for it (`asks`: "feedback", "send bug", "something is broken") put it on top of the search, above a chat named so too. One ordinary word such as "bug" or "support" ranks as every other command does, so "a best match when it is no chat" (CDXC:QuickAccess 2026-12-25 in search_rows.rs) still holds for it.
//! SEE-ALSO: src/search/feedbackCommand.ts in the phone app (the same words), packages/gx-core/src/sidebar_menu/navigation.rs (the ☰ menu's row).

use crate::text_search::folded_terms;

pub(crate) const KEY: &str = "feedback";
const SEND: &str = "Send Bug / Feedback with AI";
const REPORT: &str = "Report a Bug with AI";
/// What finds the row beside its name.
pub(crate) const SEARCH_TEXT: &str = "Send Bug / Feedback with AI Report a Bug with AI bug report problem issue something is broken not working support contact suggest a feature request idea";

/// What someone sends or reports: with `send` or `report` it asks for the command. One of these
/// alone doesn't, because chats and projects are named so too, and Enter opens the first row.
const THINGS: &[&str] = &[
    "bug",
    "bugs",
    "issue",
    "issues",
    "problem",
    "problems",
    "suggestion",
    "suggestions",
];
/// Both of these together ask for it too, and so does `feedback` alone.
const ASKING_TOGETHER: &[[&str; 2]] = &[
    ["contact", "support"],
    ["feature", "idea"],
    ["feature", "request"],
    ["feature", "suggest"],
    ["idea", "suggest"],
    ["not", "working"],
    ["broken", "something"],
];
/// The other words that may stand there. Any word beyond these means something else is looked for
/// ("fix login bug"). The lone "s" is the end of "something's".
const BESIDE: &[&str] = &[
    "a",
    "ai",
    "an",
    "broken",
    "contact",
    "developer",
    "developers",
    "feature",
    "feedback",
    "ghostex",
    "give",
    "idea",
    "is",
    "my",
    "new",
    "not",
    "report",
    "request",
    "s",
    "send",
    "something",
    "suggest",
    "support",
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

/// Whether the typed words clearly ask for this command and for nothing else.
pub(crate) fn asks(query: &str) -> bool {
    let words = words(query);
    let Some((last, before)) = words.split_last() else {
        return false;
    };
    let known = |word: &str| THINGS.contains(&word) || BESIDE.contains(&word);
    let has = |words: &[String], wanted: &str| words.iter().any(|word| word == wanted);
    let sends = |words: &[String]| has(words, "send") || has(words, "report");
    let asked = |words: &[String]| {
        has(words, "feedback")
            || (sends(words) && THINGS.iter().any(|thing| has(words, thing)))
            || ASKING_TOGETHER
                .iter()
                .any(|[one, other]| has(words, one) && has(words, other))
    };
    if !before.iter().all(|word| known(word)) {
        return false;
    }
    if known(last) {
        return asked(&words);
    }
    // The word still being typed: any start of a known one once they asked, and from its third
    // letter the start of a thing or of "feedback" after send, report or give.
    let starts = |list: &[&str]| list.iter().any(|word| word.starts_with(last.as_str()));
    let begun = (sends(before) || has(before, "give"))
        && last.chars().count() >= 3
        && (starts(THINGS) || starts(&["feedback"]));
    begun || (asked(before) && (starts(THINGS) || starts(BESIDE)))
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
