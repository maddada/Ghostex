//! Whether and how well a text holds the words of a search: every word must be there, whole words
//! before the starts of words before the inside of them.

use memchr::memmem::Finder;

use super::fold::{is_unspaced, Folded};

/// Longer queries are cut to this.
const QUERY_MAX_CHARS: usize = 200;

/// The words and quoted phrases a query looks for, lowercased, with smart quotes and apostrophes
/// as iPhone keyboards type them folded. `"quoted words"` stay together as one phrase.
pub fn terms(query: &str) -> Vec<String> {
    raw_terms(query)
        .into_iter()
        .map(|term| term.to_lowercase())
        .collect()
}

/// Keep identifier spelling intact before case and accent folding for ordinary words.
pub fn raw_terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut pending_space = false;
    let flush = |out: &mut Vec<String>, current: &mut String| {
        if !current.is_empty() {
            out.push(std::mem::take(current));
        }
    };
    for c in query.chars().take(QUERY_MAX_CHARS) {
        let c = match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            other => other,
        };
        if c == '"' {
            flush(&mut out, &mut current);
            in_quotes = !in_quotes;
            pending_space = false;
            continue;
        }
        if c.is_whitespace() {
            if in_quotes {
                if !current.is_empty() {
                    pending_space = true;
                }
            } else {
                flush(&mut out, &mut current);
            }
            continue;
        }
        if in_quotes && pending_space {
            current.push(' ');
            pending_space = false;
        }
        current.push(c);
    }
    flush(&mut out, &mut current);
    out
}

/// [`terms`] as [`Folded`] text compares them.
pub fn folded_terms(query: &str) -> Vec<String> {
    terms(query)
        .iter()
        .map(|term| Folded::new(term).text)
        .filter(|term| !term.is_empty())
        .collect()
}

/// What a word scores that only starts a longer one, and that only stands inside one.
pub const STARTS_A_WORD: f64 = 0.8;
pub const INSIDE_A_WORD: f64 = 0.3;

/// How well a folded text matches: 1 when every word is found as a whole word, 0.8 when one only
/// starts a word, 0.3 when one only appears inside a word, plus 0.25 when the words appear
/// together as typed.
pub struct Scorer<'a> {
    terms: Vec<(&'a str, Finder<'a>)>,
    phrase: Option<Finder<'static>>,
    /// The best a text can score.
    pub perfect: f64,
}

impl<'a> Scorer<'a> {
    pub fn new(terms: &'a [String]) -> Self {
        let phrase = (terms.len() > 1).then(|| Finder::new(&terms.join(" ")).into_owned());
        Self {
            terms: terms
                .iter()
                .map(|term| (term.as_str(), Finder::new(term)))
                .collect(),
            perfect: if phrase.is_some() { 1.25 } else { 1.0 },
            phrase,
        }
    }

    /// The score and where the first word was found; `None` when a word is missing.
    pub fn score(&self, folded: &str) -> Option<(f64, usize)> {
        let mut quality = 1.0f64;
        let mut first_at = 0;
        for (position, (term, finder)) in self.terms.iter().enumerate() {
            let mut best: Option<(f64, usize)> = None;
            for at in finder.find_iter(folded.as_bytes()) {
                let before = folded[..at].chars().next_back();
                let after = folded[at + term.len()..].chars().next();
                let starts = before.is_none_or(|c| !c.is_alphanumeric());
                let ends = after.is_none_or(|c| !c.is_alphanumeric());
                let score = match (starts, ends) {
                    (true, true) => 1.0,
                    (true, false) => STARTS_A_WORD,
                    _ => INSIDE_A_WORD,
                };
                if best.is_none_or(|(known, _)| score > known) {
                    best = Some((score, at));
                }
                if score >= 1.0 {
                    break;
                }
            }
            let (score, at) = best?;
            quality = quality.min(score);
            if position == 0 {
                first_at = at;
            }
        }
        if let Some(phrase) = &self.phrase {
            if phrase.find(folded.as_bytes()).is_some() {
                quality += 0.25;
            }
        }
        Some((quality, first_at))
    }
}

/// Where the search words are in `text`, ignoring case and accents (`Café` holds `cafe`), as
/// merged byte ranges of `text` for clients to mark.
pub fn highlights(text: &str, terms: &[String]) -> Vec<[usize; 2]> {
    let folded = Folded::new(text);
    let mut ranges: Vec<[usize; 2]> = terms
        .iter()
        .filter(|term| !term.is_empty())
        .flat_map(|term| {
            folded
                .text
                .match_indices(term.as_str())
                .map(|(at, found)| {
                    let start = folded.origin(at);
                    let last = folded.origin(at + found.len() - 1);
                    let end = last + text[last..].chars().next().map_or(0, char::len_utf8);
                    [start, end]
                })
                .collect::<Vec<_>>()
        })
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<[usize; 2]> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range[0] <= last[1] => last[1] = last[1].max(range[1]),
            _ => merged.push(range),
        }
    }
    merged
}

/// The [`highlights`] that begin a word, for what is found by how its words begin: "on" is not
/// marked in "icon".
pub fn word_start_highlights(text: &str, terms: &[String]) -> Vec<[usize; 2]> {
    let mut marks = highlights(text, terms);
    marks.retain(|[start, _]| {
        let before = text[..*start].chars().next_back();
        before.is_none_or(|c| !c.is_alphanumeric() || is_unspaced(c))
    });
    marks
}
