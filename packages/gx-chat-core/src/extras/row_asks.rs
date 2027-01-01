//! The mark an Inbox row shows beside its time while nothing points at it, for the few that need one.
//!
//! CDXC:Inbox 2026-12-27 DECISION:
//! User, of the full Inbox: "here we're showing too many things while not hovered over the item pls fix", then picked "just hide" for the rows and "All of them hide" for the section headers. Pointed at, or reached with the keyboard, a row's buttons and ⋯ take the place at its right, and nothing grows. A header's buttons show the same way. Supersedes the 2026-11-24 rule that answer buttons are always visible on a row, the 2026-12-26 one that a suggestion's Queue it and Dismiss show without hovering, the line under an In progress row (now in its tooltip), and the always visible clock of earlier the same day.
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User: "please for the Review and for the pings we should show the time on the right side instead of showing to check over and over / also same for pings please / i dont like "to check" "to review"", and just before, of Review: "pls tell me which ask me to merge and which dont need my ok". So a row at rest is its icon, its title and its time, and only one that waits for a yes has a mark before the time: Merge?, Allow? or Secret. Supersedes the quiet word on every row of 2026-12-27 (To answer, To do, To check, "3 choices").
//! User, on the pictures of it: "Make merge without the pill tho that's the only thing". So a mark is plain words in the title's colour, with nothing drawn around it.
//! Merge? is never guessed: it stands on a status whose pull request is open and ready
//! with nothing against it (server/src/session_needs_you/review.rs `settle_why`), which asks under
//! Pings since 2026-12-30 (merge_asks.rs there) and goes by itself once the work is in, and on a
//! question with a choice that merges ([`merges`]), where it stays until the question is answered or
//! its agent takes it back.
//! SEE-ALSO: apps/desktop/src/app/native_chat/row_rest.rs, apps/mobile/app/src/screens/InboxScreen.tsx.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    Allow,
    Secret,
    Merge,
}

/// The yes `row` waits for: a row above the chat box or an item of the Inbox of every project.
/// `None` for every other one, which shows its time alone.
pub fn asks(row: &Value) -> Option<Asks> {
    let kind = row["kind"].as_str().unwrap_or_default();
    if row["asksMerge"] == true {
        return Some(Asks::Merge);
    }
    let quiet = row["finished"] == true
        || row["settled"] == true
        || row["note"] == true
        || row["review"].is_object()
        || row["unsnooze"].is_object()
        || matches!(kind, "suggestion" | "savedAnswer" | "finished");
    if quiet {
        return None;
    }
    if kind == "approval" || row["waitKind"] == "approval" {
        return Some(Asks::Allow);
    }
    if kind == "secret" || row["waitKind"] == "secret" {
        return Some(Asks::Secret);
    }
    let answers = (row["answers"].as_array()).or_else(|| row["buttons"].as_array());
    (answers.into_iter().flatten())
        .any(|answer| answer["label"].as_str().is_some_and(merges))
        .then_some(Asks::Merge)
}

/// Whether picking the choice `label` merges finished work: "Merge", "Yes, merge it", "Merge PR
/// #12", "Merge after 15.0.0". A choice that joins things ("Merge both lists", "Merge them into
/// one") does not.
pub fn merges(label: &str) -> bool {
    let label = label.to_lowercase();
    let words: Vec<&str> = label
        .split(|c: char| !c.is_alphanumeric() && c != '#')
        .filter(|word| !word.is_empty())
        .skip_while(|word| {
            matches!(
                *word,
                "yes" | "ok" | "okay" | "please" | "a" | "b" | "c" | "d"
            )
        })
        .collect();
    let Some((&"merge", rest)) = words.split_first() else {
        return false;
    };
    // "it", or the pull request by name or number.
    let of = usize::from(matches!(
        rest.first(),
        Some(&("the" | "this" | "these" | "both" | "all"))
    ));
    let named = rest[of..]
        .iter()
        .take_while(|word| {
            matches!(**word, "pr" | "prs" | "pull" | "request" | "requests")
                || word
                    .trim_start_matches('#')
                    .chars()
                    .all(|c| c.is_ascii_digit())
        })
        .count();
    let after = match rest.first() {
        Some(&("it" | "them")) => &rest[1..],
        Some(&("this" | "these")) if named == 0 => &rest[1..],
        _ if named > 0 => &rest[of + named..],
        _ => rest,
    };
    match after {
        [] | ["to" | "into", "main", ..] => true,
        [next, ..] => matches!(
            *next,
            "now" | "today" | "tonight" | "and" | "then" | "once" | "when" | "after"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::merges;

    #[test]
    fn only_a_choice_that_merges_the_work_counts() {
        for label in [
            "Merge",
            "A. Merge it",
            "Yes, merge it",
            "Yes, please merge it",
            "Merge now",
            "Merge, then ship",
            "Merge after 15.0.0",
            "Merge into main",
            "Merge it into main",
            "Merge #2973",
            "Merge PR #3136",
            "Merge pull request",
            "Merge this pull request today",
            "Merge both PRs",
            "Merge this",
        ] {
            assert!(merges(label), "{label}");
        }
        for label in [
            "Don't merge",
            "Not yet",
            "Merge both",
            "Merge both lists",
            "Merge into one setting",
            "Merge these two settings into one",
            "Merge them into one list",
            "Merge this row with the one above",
            "Merge it into the Review section",
            "Yes",
            "",
        ] {
            assert!(!merges(label), "{label}");
        }
    }
}
