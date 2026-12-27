//! What a question to the model and its answer are written with.

/// The lane number `L3` or `3` says, from 0.
pub(super) fn numbered(letter: char, text: &str) -> Option<usize> {
    let text = text.trim().trim_end_matches('.');
    let digits = text
        .strip_prefix(letter)
        .or_else(|| text.strip_prefix(letter.to_ascii_lowercase()))
        .unwrap_or(text);
    digits.trim().parse::<usize>().ok()?.checked_sub(1)
}

/// `text` on one line of at most `most` characters, without the sign the answers are split at.
pub(super) fn plain(text: &str, most: usize) -> String {
    let line = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/");
    if line.chars().count() <= most {
        return line;
    }
    let cut: String = line.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// The parts of an answer's line, split at `|`, without the marks a model likes to put around
/// them.
pub(super) fn parts(line: &str) -> Vec<&str> {
    line.trim()
        .trim_start_matches(['-', '*', '•', ' '])
        .split('|')
        .map(|part| part.trim().trim_matches(['`', '*', '"', '\'', ' ']))
        .collect()
}
