//! How much a suggestion counts, P0 to P3: the one list gxserver checks an agent's `--priority`
//! against, the command help and the refusals print, and every list of suggestions is sorted by.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User, with 78 suggestions in the Inbox: "pls for suggestions we have to have the agnets rate
//! them and we have to sort by p0 p1 p2 p3". The agent rates its suggestion as it makes it, the
//! user can change that in the row's menu and their choice stays, and everywhere suggestions show
//! they stand P0, P1, P2, P3, the newest first inside each.
//!
//! CDXC:Coordinators 2026-12-28 WHY:
//! Agents overrate what they found themselves, so each level says what has to be true for it, and
//! the words send whatever is in doubt to P2 or P3. One without a rating (from an older Ghostex, or
//! before the ratings) stands between P2 and P3: it may matter, but never above a rated P2.
//! SEE-ALSO: the phone's src/inbox/rating.ts sorts and names them the same way.

/// One rating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuggestionRating {
    /// What is stored and sent (`priority`).
    pub id: &'static str,
    /// What a row and the menu say.
    pub word: &'static str,
    /// When an agent gives it.
    pub when: &'static str,
    /// How high it is, in the user's words: its row in the menu, and what its mark says on hover.
    pub label: &'static str,
}

pub const SUGGESTION_RATINGS: [SuggestionRating; 4] = [
    SuggestionRating {
        id: "p0",
        word: "P0",
        when: "something is lost, broken or unsafe right now. Rare, and the detail says what",
        label: "P0, highest: broken or unsafe right now",
    },
    SuggestionRating {
        id: "p1",
        word: "P1",
        when: "it hurts many people or comes up every day, and you saw that yourself",
        label: "P1, high: hurts many people or comes up every day",
    },
    SuggestionRating {
        id: "p2",
        word: "P2",
        when: "a good change that can wait. Most real problems are this",
        label: "P2, medium: good, can wait",
    },
    SuggestionRating {
        id: "p3",
        word: "P3",
        when: "nice to have: polish, a rare case, a small saving",
        label: "P3, low: nice to have",
    },
];

/// The heading of the user's menu.
pub const MENU: &str = "Rating";
/// What that menu says on hover.
pub const MENU_HINT: &str =
    "How much this counts. The list is sorted by it, and no agent changes what you pick.";

/// The rating somebody named, however they wrote it ("P1", "p1", "1").
pub fn parse(words: &str) -> Option<&'static SuggestionRating> {
    let words = words.trim().to_ascii_lowercase();
    SUGGESTION_RATINGS
        .iter()
        .find(|rating| rating.id == words || rating.id[1..] == words)
}

/// Its place in a list, lowest first; one without a rating stands before P3.
pub fn rank(id: &str) -> u8 {
    match parse(id).map(|rating| rating.id) {
        Some("p0") => 0,
        Some("p1") => 1,
        Some("p2") => 2,
        Some(_) => 4,
        None => 3,
    }
}

/// The one of two that counts more. A rating beats none.
pub fn higher<'a>(one: &'a str, other: &'a str) -> &'a str {
    match (parse(one), parse(other)) {
        (_, None) => one,
        (None, _) => other,
        _ if rank(other) < rank(one) => other,
        _ => one,
    }
}

/// One line for each level, for the help and an agent that left it out.
pub fn guide(indent: &str) -> String {
    SUGGESTION_RATINGS
        .iter()
        .map(|rating| format!("{indent}{}  {}", rating.word, rating.when))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Takes the rating off the front of a suggestion written in a reply (`P2 Bug: The list is cut
/// off`, `**P2:** …`, `(P2) …`): the rating's id, or nothing, and the words without it.
pub fn split_front(words: &str) -> (&'static str, &str) {
    let words = words.trim();
    let bare = words.trim_start_matches(['(', '[', '*']);
    let Some(rating) = bare
        .get(..2)
        .filter(|head| head.starts_with(['P', 'p']))
        .and_then(parse)
    else {
        return ("", words);
    };
    let rest = &bare[2..];
    let after = rest.trim_start_matches([
        ')', ']', '*', ':', ',', '.', '-', '\u{b7}', '\u{2013}', '\u{2014}', ' ',
    ]);
    // "P2P sync fails" starts with no rating.
    if after.len() == rest.len() || after.is_empty() {
        return ("", words);
    }
    (rating.id, after)
}
