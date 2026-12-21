//! Ranks the docs' sections for a few typed words (BM25, the page title and heading counted
//! four times so a section named for the words comes first).

use std::collections::HashMap;

use super::parse::DocsSite;

const STOP: &[&str] = &[
    "a", "an", "the", "to", "of", "in", "on", "and", "or", "is", "it", "my", "i", "me", "how",
    "do", "does", "can", "what", "when", "with", "for", "from", "your", "you", "be", "this",
    "that", "are", "not", "where", "why", "which", "should", "will", "there",
];

pub(crate) struct SearchIndex {
    terms: Vec<HashMap<String, f64>>,
    lengths: Vec<f64>,
    document_frequency: HashMap<String, f64>,
    average_length: f64,
}

pub(crate) fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !STOP.contains(word))
        .map(stem)
        .collect()
}

/// Folds plurals and verb endings together: "sessions" and "session", "pinned" and "pin".
fn stem(word: &str) -> String {
    for ending in ["ing", "es", "ed", "s"] {
        if word.len() > ending.len() + 2 {
            if let Some(stem) = word.strip_suffix(ending) {
                return stem.to_string();
            }
        }
    }
    word.to_string()
}

impl SearchIndex {
    pub fn new(site: &DocsSite) -> Self {
        let mut terms = Vec::with_capacity(site.sections.len());
        let mut lengths = Vec::with_capacity(site.sections.len());
        let mut document_frequency: HashMap<String, f64> = HashMap::new();
        for section in &site.sections {
            let page = &site.pages[section.page];
            let mut counts: HashMap<String, f64> = HashMap::new();
            let heading = format!("{} {}", page.title, section.heading);
            for word in tokens(&heading) {
                *counts.entry(word).or_default() += 4.0;
            }
            for word in tokens(&section.text) {
                *counts.entry(word).or_default() += 1.0;
            }
            for word in counts.keys() {
                *document_frequency.entry(word.clone()).or_default() += 1.0;
            }
            lengths.push(counts.values().sum());
            terms.push(counts);
        }
        let average_length = lengths.iter().sum::<f64>() / (lengths.len().max(1) as f64);
        Self {
            terms,
            lengths,
            document_frequency,
            average_length: average_length.max(1.0),
        }
    }

    /// Section indexes, best first, with their scores; only sections that hold a word.
    pub fn rank(&self, query: &str) -> Vec<(usize, f64)> {
        let words = tokens(query);
        let total = self.terms.len() as f64;
        let mut ranked: Vec<(usize, f64)> = self
            .terms
            .iter()
            .enumerate()
            .filter_map(|(index, counts)| {
                let length = self.lengths[index];
                let score: f64 = words
                    .iter()
                    .filter_map(|word| {
                        let count = *counts.get(word)?;
                        let frequency = self.document_frequency[word];
                        let idf = (1.0 + (total - frequency + 0.5) / (frequency + 0.5)).ln();
                        Some(
                            idf * count * 2.2
                                / (count + 1.2 * (0.25 + 0.75 * length / self.average_length)),
                        )
                    })
                    .sum();
                (score > 0.0).then_some((index, score))
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        ranked
    }
}

/// About `width` characters of `text` around the first query word it holds, on one line.
/// `text` as one line of words, without the Markdown marks a snippet would show as is: table
/// pipes and rules, code ticks, bold and italic stars, and a link's address (its words stay).
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```")
            || (!trimmed.is_empty() && trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
        {
            continue;
        }
        let mut rest = trimmed.trim_start_matches(['#', '>', ' ']);
        while !rest.is_empty() {
            // `[words](address)` keeps only its words.
            let link = rest.strip_prefix('[').and_then(|after| {
                let close = after.find("](")?;
                let end = after[close + 2..].find(')')?;
                Some((&after[..close], &after[close + 2 + end + 1..]))
            });
            if let Some((words, after)) = link {
                out.push_str(words);
                rest = after;
                continue;
            }
            let mut chars = rest.chars();
            let c = chars.next().unwrap_or(' ');
            match c {
                '|' => out.push(' '),
                '`' | '*' => {}
                _ => out.push(c),
            }
            rest = chars.as_str();
        }
        out.push(' ');
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn snippet(text: &str, query: &str, width: usize) -> String {
    let flat = plain(text);
    let lower = flat.to_lowercase();
    let start = tokens(query)
        .iter()
        .filter_map(|word| lower.find(word.as_str()))
        .min()
        .unwrap_or(0);
    let chars: Vec<char> = flat.chars().collect();
    let at = lower[..start].chars().count().min(chars.len());
    let from = at.saturating_sub(width / 4);
    let from = if from == 0 {
        0
    } else {
        // Start on a word.
        (from..at)
            .find(|&index| chars[index - 1] == ' ')
            .unwrap_or(at)
    };
    let to = (from + width).min(chars.len());
    let mut out: String = chars[from..to].iter().collect();
    if from > 0 {
        out.insert(0, '…');
    }
    if to < chars.len() {
        out.push('…');
    }
    out
}
