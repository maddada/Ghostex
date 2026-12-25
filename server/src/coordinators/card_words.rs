//! How a card that asks the user something must be worded: the checks shared by `ghostex needs-you
//! add`, `ghostex coordinator item ask`, the board's `add` and ```questions forms.
//!
//! CDXC:Coordinators 2026-12-25 DECISION:
//! User, of three Inbox cards ("not sure why i got this card. and it's not easy to understand",
//! "again another card that starts weird", "wtf is this card also"): "Go-ahead: say if you want the
//! build started", a question whose text said its title again, and "Waiting on your pick on question
//! Q2511 for over 24 hours." with only a Done button. A card's title stands alone and starts with
//! its subject, its text does not repeat the title, its choices are buttons, Done is only for
//! something the user does by hand, and no item or question numbers or inside words are in it. What
//! a rule can tell for sure is refused with how to write it; words that other people's projects use
//! rightly ("OTA", "mesh", "the user") are only warned about.
//! SEE-ALSO: ask_guard.rs (the older checks), playbook_chapters.md and playbook.md ("Asking the
//! user"), agents/ghostex_note.rs (`NEEDS_YOU_NOTE`).

use super::ask_guard::{internal_refs_in_title, normalized_words, slice_matches};

/// Labels that say what kind of message a card is and not what it is about.
const LABELS: &[&str] = &[
    "action",
    "action needed",
    "approval",
    "approval needed",
    "ask",
    "blocked",
    "blocker",
    "confirm",
    "decision",
    "decision needed",
    "decisions",
    "follow up",
    "for you",
    "fyi",
    "go ahead",
    "heads up",
    "input needed",
    "need from you",
    "needed from you",
    "needs you",
    "note",
    "open question",
    "open questions",
    "optional",
    "question",
    "questions",
    "reminder",
    "still open",
    "to decide",
    "to do",
    "todo",
    "waiting on you",
    "your call",
];

/// Words that ask for an answer without being a question.
const ASKS_FOR_AN_ANSWER: &[&str] = &[
    "say if",
    "say whether",
    "say so if",
    "say yes",
    "let me know",
    "let us know",
    "tell me if",
    "tell me whether",
    "your go ahead",
    "waiting on your",
    "waiting for your",
];

/// Text that only says an answer is missing, not what is asked.
const ONLY_WAITS: &[&str] = &[
    "waiting on your pick",
    "waiting for your pick",
    "waiting on your answer",
    "waiting for your answer",
];

/// Answers that say nothing about a question.
const ACKNOWLEDGEMENTS: &[&str] = &["done", "ok", "okay", "got it", "noted", "seen", "dismiss"];

const INSIDE_WORDS: &[&str] = &[
    "the user",
    "the coordinator",
    "the worker",
    "ota",
    "javascript only",
    "js only",
    "mesh",
];

/// Whether any of `answers` tells the asker something: "Done" under a question does not.
pub(crate) fn has_choices(answers: &[String]) -> bool {
    answers.iter().any(|answer| {
        let words = normalized_words(answer.trim().trim_end_matches('*')).join(" ");
        !answer.trim().is_empty() && !ACKNOWLEDGEMENTS.contains(&words.as_str())
    })
}

fn phrase_in(words: &[String], phrases: &[&'static str]) -> Option<&'static str> {
    phrases.iter().copied().find(|phrase| {
        let phrase: Vec<&str> = phrase.split(' ').collect();
        (0..words.len()).any(|at| slice_matches(words, at, &phrase))
    })
}

/// The label a title opens with: "Go-ahead: …", "Question - …".
fn opening_label(title: &str) -> Option<String> {
    let title = title.trim_start_matches(['*', '_', '#', ' ']);
    let end = [":", " - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|mark| title.find(mark))
        .min()?;
    let label = title[..end].trim_end_matches(['*', '_', ' ']);
    LABELS
        .contains(&normalized_words(label).join(" ").as_str())
        .then(|| label.to_string())
}

/// Whether `detail` opens with the title again.
pub(super) fn repeats_title(title: &str, detail: &str) -> bool {
    let title = normalized_words(title);
    // Two words ("Release notes") may well open the text.
    if title.len() < 3 {
        return false;
    }
    let title: Vec<&str> = title.iter().map(String::as_str).collect();
    slice_matches(&normalized_words(detail), 0, &title)
}

/// `text` without its fenced blocks and its links' targets, which nobody reads as words.
fn prose(text: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find("](") {
            out.push_str(&rest[..=at]);
            rest = rest[at..]
                .find(')')
                .map_or("", |close| &rest[at + close + 1..]);
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

/// The item and question numbers in `text` outside quotes, code and links. One digit is left alone:
/// "Q3" is a quarter to most people.
fn numbers_in(text: &str) -> Vec<String> {
    internal_refs_in_title(&prose(text), &[])
        .into_iter()
        .map(|found| found.token)
        .filter(|token| token.starts_with(['W', 'Q']) && token.len() > 2)
        .collect()
}

/// Why a card may not say this, or `None`. `answered` is whether it offers real choices or is
/// answered in the user's own words (`--free-text`).
pub(crate) fn card_words_refusal(title: &str, detail: &str, answered: bool) -> Option<String> {
    let mut problems = Vec::new();
    if let Some(label) = opening_label(title) {
        problems.push(format!(
            "The title starts with \"{label}\", which says nothing about the subject. Start with what it is about and ask in one plain sentence that stands alone, like \"Shared list of computers: start building it now?\"."
        ));
    }
    let title_words = normalized_words(title);
    let waits = phrase_in(&normalized_words(&prose(detail)), ONLY_WAITS);
    if let Some(phrase) = phrase_in(&title_words, ASKS_FOR_AN_ANSWER)
        .or(waits)
        .filter(|_| !answered)
    {
        problems.push(format!(
            "\"{phrase}\" asks for an answer, but the card offers none, so the user only sees Done. Ask the question itself and give each choice as --answer \"<label>\", with --recommended \"<label>\"."
        ));
    }
    if repeats_title(title, detail) {
        problems.push(
            "The text starts by saying the title again. Start it with what the user does not know yet: what this is, what each choice does, what you recommend and why.".to_string(),
        );
    }
    let mut numbers = numbers_in(title);
    for number in numbers_in(detail) {
        if !numbers.contains(&number) {
            numbers.push(number);
        }
    }
    if !numbers.is_empty() {
        problems.push(format!(
            "{} {} a number only you know. Say in plain words what it is about, or leave it out (put it in \"quotes\" if it is the user's own word).",
            numbers.join(", "),
            if numbers.len() == 1 { "is" } else { "are each" },
        ));
    }
    match problems.len() {
        0 => None,
        1 => problems.pop(),
        _ => Some(format!(
            "The user would not understand this card:\n- {}",
            problems.join("\n- ")
        )),
    }
}

/// The warning when a card says words only its writer knows, `None` otherwise.
pub fn inside_words_warning(title: &str, detail: &str) -> Option<String> {
    let words = normalized_words(&format!("{title}\n{}", prose(detail)));
    let found: Vec<String> = INSIDE_WORDS
        .iter()
        .filter(|phrase| phrase_in(&words, &[**phrase]).is_some())
        .map(|phrase| format!("\"{phrase}\""))
        .collect();
    (!found.is_empty()).then(|| {
        format!(
            "The card says {}. If those are your words and not the user's, drop it and ask again in plain ones: write \"you\" for the user, and say what a thing does instead of its inside name.",
            found.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: &str = "From \"Remote map: two-way links and connect menu\", which finished and was closed. Your answer opens it again.";

    fn refused(title: &str, detail: &str, answers: &[&str]) -> Option<String> {
        let answers: Vec<String> = answers.iter().map(|answer| answer.to_string()).collect();
        card_words_refusal(title, detail, has_choices(&answers))
            .or_else(|| super::super::decision_title_refusal(title, &answers, false))
    }

    #[test]
    fn the_three_cards_the_user_could_not_read_are_refused() {
        let go_ahead = refused(
            "Go-ahead: say if you want the build started",
            &format!("Go-ahead: say if you want the build started. It's several separate pieces of work, starting with the shared list in Ghostex's server. {FROM}"),
            &[],
        )
        .unwrap();
        for part in ["starts with \"Go-ahead\"", "\"say if\"", "the title again"] {
            assert!(go_ahead.contains(part), "{part}: {go_ahead}");
        }

        let phone_title =
            "Phone: should a phone paired with one computer reach every computer in the mesh?";
        let phone_detail = format!("{phone_title} should the phone's \"Connect to another computer\" become \"Add to mesh\"? If it's JavaScript only, it can go out over the air. {FROM}");
        assert!(refused(phone_title, &phone_detail, &[])
            .unwrap()
            .contains("the title again"));
        // Reworded, it is still a question nobody can answer with Done.
        for answers in [&[][..], &["Done"][..]] {
            assert!(
                refused(phone_title, "A phone reaches one computer today.", answers)
                    .unwrap()
                    .contains("offers no choices")
            );
        }
        let warned = inside_words_warning(phone_title, &phone_detail).unwrap();
        assert!(warned.contains("\"mesh\"") && warned.contains("\"javascript only\""));

        let compaction = refused(
            "Automatic compaction: stop saying 'when full'",
            "Waiting on your pick on question Q2511 for over 24 hours.",
            &["Done"],
        )
        .unwrap();
        assert!(compaction.contains("Q2511") && compaction.contains("waiting on your pick"));
    }

    #[test]
    fn a_card_that_says_what_it_asks_stands() {
        let build = [
            "Shared list of computers: start building it now?",
            "Today you connect every two computers by hand. With the list you add a computer once.",
        ];
        assert_eq!(refused(build[0], build[1], &["Build it", "Not now"]), None);
        assert_eq!(inside_words_warning(build[0], build[1]), None);
        // A step the user does by hand keeps its Done.
        for step in [
            "Approve the Screen Recording prompt on Mac16",
            "Sign in to the npm account",
            "Phone: scan the QR code in Settings",
        ] {
            assert_eq!(
                refused(step, "The prompt is on the screen now.", &[]),
                None,
                "{step}"
            );
        }
        assert_eq!(
            card_words_refusal(
                "Release notes",
                "Release notes for 14.3 are ready to read.",
                true
            ),
            None
        );
        // Quoted words, links, code and a quarter are not Ghostex's own numbers.
        for detail in [
            "The issue says \"W1011 broke it\".",
            "Read [the plan](https://example.com/plans/W1011).",
            "Run it:\n```\nghostex item show W1011\n```",
            "Sales for Q3 are in.",
        ] {
            assert_eq!(
                card_words_refusal("Plan: start it now?", detail, true),
                None,
                "{detail}"
            );
        }
    }
}
