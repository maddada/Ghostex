//! What the user's answer says about work that waits for their approval: a clear yes, which "After
//! your approval" standing rules start on, something they held back, or neither
//! (server/src/server/after_approval.rs acts on it).
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, asked whether "After your approval" work should start only when they really approve:
//! "Yes, only on a yes: No and Skip leave the work waiting". Before, any answer they sent started
//! it. An answer that can't be read as a clear yes counts as no yes. A page with several questions
//! starts it only when every answer is a clear yes, and a note beside a yes has to read as one too,
//! because it may change what was agreed.
//!
//! CDXC:Coordinators 2026-12-25 WHY:
//! Only an answer that holds something back (No, Skip, "Not yet", a yes with a condition, or a yes
//! beside other answers) is worth telling the user that work waits. A plain pick ("Dark") and Done
//! approve nothing and hold nothing back; saying so after each of them filled the Inbox.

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

/// What a no opens with.
const NO_OPENERS: &[&[&str]] = &[
    &["no"],
    &["nope"],
    &["nah"],
    &["not"],
    &["never"],
    &["don't"],
    &["dont"],
    &["do", "not"],
    &["can't"],
    &["cannot"],
    &["won't"],
    &["shouldn't"],
    &["wait"],
    &["hold"],
    &["later"],
    &["skip"],
    &["skipped"],
    &["stop"],
    &["cancel"],
    &["defer"],
    &["postpone"],
    &["pause"],
    &["reject"],
    &["rejected"],
    &["decline"],
    &["declined"],
    &["maybe"],
    &["unsure"],
    &["leave", "it"],
];
/// What goes on with a no ("Not now", "Skip it", "Don't merge"). Any other word after it names a
/// choice ("No icon"), unless the question was a yes or no one.
const AFTER_A_NO: &[&str] = &[
    "now", "yet", "today", "tonight", "tomorrow", "ready", "sure", "really", "thanks", "thank",
    "need", "way", "it", "this", "that", "them", "these", "those", "both", "all", "any", "until",
    "till", "out", "off",
];
/// Said before the answer itself ("Please wait", "I'd rather not").
const LEADS_IN: &[&str] = &[
    "please", "i", "i'd", "we", "let's", "lets", "well", "actually", "rather", "just", "hm", "hmm",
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

/// What an answer says about work that waits for the user's approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Approval {
    /// A clear yes, and nothing else.
    Yes,
    /// No, Skip, "Not yet", or a yes with a condition.
    HeldBack,
    /// Neither, such as a plain pick or Done.
    Neither,
}

fn words_of(text: &str) -> Vec<String> {
    text.replace(['\u{2019}', '\u{2018}'], "'")
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric() && character != '\'')
        .map(|word| word.trim_matches('\'').to_string())
        .filter(|word| !word.is_empty())
        .collect()
}

/// What `answer`, given to the question `asked` ("" when it is not known), says.
pub(crate) fn approval_in(asked: &str, answer: &str) -> Approval {
    if is_clear_yes(asked, answer) {
        Approval::Yes
    } else if holds_back(asked, answer) {
        Approval::HeldBack
    } else {
        Approval::Neither
    }
}

/// [`approval_in`] for an answer with the user's own words beside it, read as a page's note is. One
/// as long as what is kept of it may have lost its end, so it is never read as a yes.
pub(crate) fn approval_with_note(asked: &str, answer: &str, note: &str) -> Approval {
    let answer = approval_in(asked, answer);
    if note.trim().is_empty() {
        return answer;
    }
    let cut = note.chars().count() >= super::work::MAX_NOTE_CHARS;
    let note = if cut {
        Approval::Neither
    } else {
        approval_in("", note)
    };
    together(&[answer, note], true)
}

/// Whether the user's `note` beside a yes leaves that yes standing: none, or a yes itself. Any other
/// ("not before Friday") ties it to something, so what the yes would start waits.
pub(crate) fn note_agrees(note: &str) -> bool {
    approval_with_note("", "Yes", note) == Approval::Yes
}

/// What several answers say as one. A yes that is not all of them is one with a condition.
fn together(said: &[Approval], all_answered: bool) -> Approval {
    if said.contains(&Approval::HeldBack) {
        Approval::HeldBack
    } else if !said.contains(&Approval::Yes) {
        Approval::Neither
    } else if all_answered && said.iter().all(|one| *one == Approval::Yes) {
        Approval::Yes
    } else {
        Approval::HeldBack
    }
}

fn is_clear_yes(asked: &str, answer: &str) -> bool {
    let words = words_of(answer);
    if words.is_empty()
        || answer.contains('?')
        || words.iter().any(|word| HOLDS_BACK.contains(&word.as_str()))
    {
        return false;
    }
    let opens = opener_in(YES_OPENERS, &words).is_some();
    let acts = words.iter().any(|word| ACTIONS.contains(&word.as_str()))
        && words.iter().all(|word| {
            ACTIONS.contains(&word.as_str())
                || AROUND_ACTIONS.contains(&word.as_str())
                || word.chars().all(|character| character.is_ascii_digit())
        });
    (opens || acts) && !asks_to_hold(asked)
}

/// The one of `openers` that `words` starts with.
fn opener_in(
    openers: &[&'static [&'static str]],
    words: &[String],
) -> Option<&'static [&'static str]> {
    openers.iter().copied().find(|opener| {
        words.len() >= opener.len() && opener.iter().zip(words).all(|(said, word)| said == word)
    })
}

/// Whether `answer`, which is no clear yes, says no or ties a yes to something.
fn holds_back(asked: &str, answer: &str) -> bool {
    let words = words_of(answer);
    let start = words
        .iter()
        .take_while(|word| LEADS_IN.contains(&word.as_str()))
        .count();
    let words = &words[start..];
    let Some(first) = words.first() else {
        return false;
    };
    let yes_or_no = asks_yes_or_no(asked);
    if let Some(no) = opener_in(NO_OPENERS, words) {
        let rest = &words[no.len()..];
        let goes_on = rest.first().is_none_or(|next| {
            AFTER_A_NO.contains(&next.as_str())
                || ACTIONS.contains(&next.as_str())
                || (next == "for" && rest.get(1).is_some_and(|word| word == "now"))
        });
        if yes_or_no || goes_on || ends_there(answer, no[no.len() - 1]) {
            return true;
        }
    }
    let says_yes = opener_in(YES_OPENERS, words).is_some();
    let tied = answer.contains('?') || words.iter().any(|word| HOLDS_BACK.contains(&word.as_str()));
    (says_yes && asks_to_hold(asked))
        || (tied && (says_yes || yes_or_no || ACTIONS.contains(&first.as_str())))
}

/// Whether a comma or a full stop follows `word` where it first stands: "No, keep the tabs".
fn ends_there(answer: &str, word: &str) -> bool {
    let answer = answer.replace(['\u{2019}', '\u{2018}'], "'").to_lowercase();
    answer
        .split_once(word)
        .and_then(|(_, rest)| rest.trim_start().chars().next())
        .is_some_and(|next| !next.is_alphanumeric())
}

/// "Merge #12?", "Should the bar stay?", but not "Do you want tabs or islands?".
fn asks_yes_or_no(asked: &str) -> bool {
    let words = words_of(asked);
    asked.contains('?')
        && !words.iter().any(|word| word == "or")
        && words.first().is_some_and(|word| {
            ACTIONS.contains(&word.as_str())
                || BEFORE_THE_VERB.contains(&word.as_str())
                || ASKS_TO_HOLD.contains(&word.as_str())
                || matches!(word.as_str(), "approve" | "ready" | "will")
        })
}

fn asks_to_hold(asked: &str) -> bool {
    words_of(asked)
        .iter()
        .find(|word| !BEFORE_THE_VERB.contains(&word.as_str()))
        .is_some_and(|word| ASKS_TO_HOLD.contains(&word.as_str()))
}

/// What everything the user sent from a page says: each question, by the words of the choice they
/// picked, and each note. A yes that is not all they sent is one with a condition.
pub(crate) fn approval_on_page(answers: &Value, questions: &[PageQuestion]) -> Approval {
    let Some(answers) = answers.as_object() else {
        return answers
            .as_str()
            .map_or(Approval::Neither, |answer| approval_in("", answer));
    };
    let mut said = Vec::new();
    for (key, value) in answers {
        let blank = match value {
            Value::Null => true,
            Value::String(text) => text.trim().is_empty(),
            _ => false,
        };
        if key == "seen" || blank || is_other_with_note(answers, key, value) {
            continue;
        }
        let question = questions.iter().find(|question| question.key == *key);
        match value {
            Value::String(text) => said.push(picked(question, text)),
            Value::Array(picks) if !picks.is_empty() => said.extend(picks.iter().map(|pick| {
                pick.as_str()
                    .map_or(Approval::Neither, |text| picked(question, text))
            })),
            // A page with its own script: `{"approved": true}`.
            Value::Bool(yes) if is_clear_yes("", key) => said.push(if *yes {
                Approval::Yes
            } else {
                Approval::HeldBack
            }),
            _ => said.push(Approval::Neither),
        }
    }
    let all_answered = questions
        .iter()
        .all(|question| is_answered(answers, &question.key));
    together(&said, all_answered)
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
fn picked(question: Option<&PageQuestion>, answer: &str) -> Approval {
    let Some(question) = question else {
        return approval_in("", answer);
    };
    let shown = question
        .choices
        .iter()
        .find(|choice| choice.value == answer)
        .map_or(answer, |choice| choice.label.as_str());
    approval_in(&question.title, shown)
}
