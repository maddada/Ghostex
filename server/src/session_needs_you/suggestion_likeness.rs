//! Which earlier suggestions a new one is closest to, by its words alone.
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! Measured on 240 suggestions of this project that a model had compared by hand: the right
//! earlier one is among the five closest for 42 of 44 repeats. Two small language models on the
//! computer found 35 and 41 of them, so nothing is downloaded and no AI is asked. The closeness
//! never decides anything itself: strict enough to join nothing wrong, it finds none of the eight
//! real pairs, and any looser it joins a different problem to one in three.

use std::collections::{BTreeSet, HashMap};

/// How many an agent is shown.
pub(super) const SHOWN: usize = 5;
/// Below this two suggestions share only common words.
pub(super) const CLOSE: f64 = 0.2;
/// The longest part of a text that is compared.
const COMPARED_CHARS: usize = 700;

const FILLER: &[&str] = &[
    "a", "an", "the", "is", "are", "was", "were", "be", "been", "being", "of", "to", "in", "on",
    "at", "for", "from", "with", "and", "or", "but", "not", "no", "it", "its", "that", "this",
    "these", "those", "when", "then", "still", "always", "has", "have", "had", "by", "as", "every",
    "all", "you", "your", "i", "my", "we", "our", "they", "their", "he", "she", "him", "her",
    "his", "so", "if", "than", "there", "here", "which", "who", "what", "where", "how", "why",
    "can", "could", "should", "would", "will", "may", "might", "must", "do", "does", "did", "done",
    "just", "also", "only", "very", "more", "most", "much", "some", "any", "into", "out", "up",
    "down", "over", "under", "after", "before", "again", "once", "about", "each", "both", "same",
    "own", "other", "such", "too", "now",
];

/// Scripts written without spaces: a run of them is compared by its pairs of letters.
fn is_unspaced(c: char) -> bool {
    matches!(u32::from(c), 0x0E00..=0x0E7F | 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF)
}

/// A word without its plural or verb ending.
fn stem(word: &str) -> String {
    let cut = ["ing", "ed", "es", "s"]
        .iter()
        .find_map(|end| {
            word.strip_suffix(end)
                .filter(|stem| stem.chars().count() >= 3)
        })
        .unwrap_or(word);
    cut.strip_suffix('e').unwrap_or(cut).to_string()
}

/// The words a text is about, in order, file and setting names whole (`notice.test.tsx`).
fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let mut found = Vec::new();
    for word in text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '.') {
        let word = word.trim_matches(['.', '_']);
        if word.chars().any(is_unspaced) {
            let letters: Vec<char> = word.chars().collect();
            found.extend(
                letters
                    .windows(2)
                    .map(|pair| pair.iter().collect::<String>()),
            );
            if letters.len() == 1 {
                found.push(word.to_string());
            }
        } else if word.chars().count() > 1 && !FILLER.contains(&word) {
            found.push(stem(word));
        }
    }
    found
}

/// Whether two titles say the same in the same words, in any order.
pub(super) fn same_words(title: &str, other: &str) -> bool {
    if title.trim().eq_ignore_ascii_case(other.trim()) {
        return true;
    }
    let set = |text: &str| words(text).into_iter().collect::<BTreeSet<_>>();
    let own = set(title);
    own.len() > 1 && own == set(other)
}

/// The words of a title as one key, to find the same line again.
pub(super) fn words_key(title: &str) -> String {
    let set: BTreeSet<String> = words(title).into_iter().collect();
    if set.is_empty() {
        return title.trim().to_lowercase();
    }
    set.into_iter().collect::<Vec<_>>().join(" ")
}

/// How close each of `texts` is to `text`, 0 to 1: the words they share, a rare word counting more
/// than one half the project's suggestions have.
pub(super) fn closeness(text: &str, texts: &[&str]) -> Vec<f64> {
    let counted = |text: &str| {
        let short: String = text.chars().take(COMPARED_CHARS).collect();
        let mut counts: HashMap<String, f64> = HashMap::new();
        for word in words(&short) {
            *counts.entry(word).or_default() += 1.0;
        }
        counts
    };
    let own = counted(text);
    let others: Vec<HashMap<String, f64>> = texts.iter().map(|text| counted(text)).collect();
    let mut holding: HashMap<&str, f64> = HashMap::new();
    for word in others.iter().chain([&own]).flat_map(HashMap::keys) {
        *holding.entry(word).or_default() += 1.0;
    }
    let all = others.len() as f64 + 1.0;
    let weight = |word: &str, count: f64| {
        let rare = ((1.0 + all) / (1.0 + holding.get(word).copied().unwrap_or(0.0))).ln() + 1.0;
        (1.0 + count.ln()) * rare
    };
    let length = |counts: &HashMap<String, f64>| {
        counts
            .iter()
            .map(|(word, count)| weight(word, *count).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let own_length = length(&own);
    others
        .iter()
        .map(|other| {
            let shared: f64 = own
                .iter()
                .filter_map(|(word, count)| {
                    Some(weight(word, *count) * weight(word, *other.get(word)?))
                })
                .sum();
            if shared == 0.0 {
                0.0
            } else {
                shared / (own_length * length(other))
            }
        })
        .collect()
}
