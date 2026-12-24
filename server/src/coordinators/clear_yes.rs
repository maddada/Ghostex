//! Whether the user's answer is a clear yes, which "After your approval" standing rules start on
//! (server/src/server/after_approval.rs).
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, asked whether "After your approval" work should start only when they really approve:
//! "Yes, only on a yes: No and Skip leave the work waiting". Before, any answer they sent started
//! it. An answer that can't be read as a clear yes counts as no yes: the work waits on a card the
//! user can start it from. A page with several questions starts it only when every answer is a
//! clear yes, and a note beside a yes has to read as one too, because it may change what was
//! agreed.

use ghostex_gx_visual::questions::{is_other_choice, NOTE_SUFFIX};
use serde_json::{Map, Value};

use crate::visual_pages::PageQuestion;

/// Words that hold a yes back or tie it to something ("Yes, but later", "Merge after the tests").
const HOLDS_BACK: &[&str] = &[
    "no",
    "not",
    "never",
    "nope",
    "don't",
    "dont",
    "can't",
    "cannot",
    "won't",
    "shouldn't",
    "isn't",
    "yet",
    "wait",
    "waits",
    "waiting",
    "hold",
    "later",
    "next",
    "tomorrow",
    "until",
    "till",
    "unless",
    "but",
    "except",
    "only",
    "if",
    "when",
    "after",
    "before",
    "once",
    "first",
    "skip",
    "skipped",
    "stop",
    "cancel",
    "defer",
    "postpone",
    "pause",
    "reject",
    "decline",
    "instead",
    "maybe",
    "perhaps",
    "unsure",
];

/// What a yes opens with.
const YES_OPENERS: &[&[&str]] = &[
    &["yes"],
    &["yep"],
    &["yeah"],
    &["yup"],
    &["sure"],
    &["ok"],
    &["okay"],
    &["approve"],
    &["approved"],
    &["accept"],
    &["accepted"],
    &["agree"],
    &["agreed"],
    &["confirm"],
    &["confirmed"],
    &["proceed"],
    &["absolutely"],
    &["definitely"],
    &["lgtm"],
    &["i", "approve"],
    &["i", "accept"],
    &["i", "agree"],
    &["i", "confirm"],
    &["go", "ahead"],
    &["go", "for", "it"],
    &["do", "it"],
    &["please", "do"],
    &["looks", "good"],
    &["looks", "great"],
    &["looks", "right"],
    &["sounds", "good"],
    &["all", "good"],
];

/// "Merge both", "Ship it", "Release now": the thing to do is itself the yes, when the answer says
/// nothing else than these words and [`AROUND_ACTIONS`].
const ACTIONS: &[&str] = &[
    "merge", "ship", "land", "release", "publish", "deploy", "push", "start", "send",
];
const AROUND_ACTIONS: &[&str] = &[
    "it",
    "this",
    "that",
    "them",
    "these",
    "those",
    "both",
    "all",
    "everything",
    "now",
    "please",
    "and",
    "the",
    "to",
    "main",
    "pr",
    "prs",
    "pull",
    "request",
    "requests",
    "recommended",
];

/// A question that asks to hold something back ("Should we wait?", "Hold the release?"), or
/// whether something is off ("Anything wrong?"): a yes to it approves nothing.
const ASKS_TO_HOLD: &[&str] = &[
    "wait",
    "hold",
    "stop",
    "cancel",
    "pause",
    "postpone",
    "delay",
    "defer",
    "skip",
    "reject",
    "decline",
    "anything",
    "something",
];
const BEFORE_THE_VERB: &[&str] = &[
    "should", "shall", "can", "may", "could", "do", "does", "did", "is", "are", "you", "want",
    "would", "like", "me", "to", "i", "we", "it", "the", "ok", "okay", "please", "there", "still",
];

fn words_of(text: &str) -> Vec<String> {
    text.replace(['\u{2019}', '\u{2018}'], "'")
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric() && character != '\'')
        .map(|word| word.trim_matches('\'').to_string())
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether `answer`, given to the question `asked` ("" when it is not known), is a clear yes.
pub(crate) fn is_clear_yes(asked: &str, answer: &str) -> bool {
    let words = words_of(answer);
    if words.is_empty()
        || answer.contains('?')
        || words.iter().any(|word| HOLDS_BACK.contains(&word.as_str()))
    {
        return false;
    }
    let opens = YES_OPENERS.iter().any(|opener| {
        words.len() >= opener.len() && opener.iter().zip(&words).all(|(yes, word)| yes == word)
    });
    let acts = words.iter().any(|word| ACTIONS.contains(&word.as_str()))
        && words.iter().all(|word| {
            ACTIONS.contains(&word.as_str())
                || AROUND_ACTIONS.contains(&word.as_str())
                || word.chars().all(|character| character.is_ascii_digit())
        });
    (opens || acts) && !asks_to_hold(asked)
}

fn asks_to_hold(asked: &str) -> bool {
    words_of(asked)
        .iter()
        .find(|word| !BEFORE_THE_VERB.contains(&word.as_str()))
        .is_some_and(|word| ASKS_TO_HOLD.contains(&word.as_str()))
}

/// Whether everything the user sent from a page is a clear yes: each question, by the words of the
/// choice they picked, and each note.
pub(crate) fn page_is_clear_yes(answers: &Value, questions: &[PageQuestion]) -> bool {
    let Some(answers) = answers.as_object() else {
        return answers
            .as_str()
            .is_some_and(|answer| is_clear_yes("", answer));
    };
    let mut said_yes = false;
    let each = answers.iter().all(|(key, value)| {
        let blank = match value {
            Value::Null => true,
            Value::String(text) => text.trim().is_empty(),
            _ => false,
        };
        if key == "seen" || blank || is_other_with_note(answers, key, value) {
            return true;
        }
        let question = questions.iter().find(|question| question.key == *key);
        let yes = match value {
            Value::String(text) => picked_yes(question, text),
            Value::Array(picks) => {
                !picks.is_empty()
                    && picks
                        .iter()
                        .all(|pick| pick.as_str().is_some_and(|text| picked_yes(question, text)))
            }
            // A page with its own script: `{"approved": true}`.
            Value::Bool(true) => is_clear_yes("", key),
            _ => false,
        };
        said_yes |= yes;
        yes
    });
    each && said_yes
        && questions
            .iter()
            .all(|question| is_answered(answers, &question.key))
}

/// "Other" only points at the words typed under it, which are read as an answer of their own.
fn is_other_with_note(answers: &Map<String, Value>, key: &str, value: &Value) -> bool {
    value.as_str().is_some_and(is_other_choice)
        && answers
            .get(&format!("{key}{NOTE_SUFFIX}"))
            .and_then(Value::as_str)
            .is_some_and(|note| !note.trim().is_empty())
}

fn is_answered(answers: &Map<String, Value>, key: &str) -> bool {
    answers.get(key).is_some_and(|value| match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    })
}

/// The user reads a choice's label, while the answer may carry a value only the agent knows.
fn picked_yes(question: Option<&PageQuestion>, answer: &str) -> bool {
    let Some(question) = question else {
        return is_clear_yes("", answer);
    };
    let shown = question
        .choices
        .iter()
        .find(|choice| choice.value == answer)
        .map_or(answer, |choice| choice.label.as_str());
    is_clear_yes(&question.title, shown)
}
