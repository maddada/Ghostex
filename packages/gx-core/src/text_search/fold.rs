//! How a search compares text: lowercase, without accents, wide and joined letters as
//! their plain ones, so `cafe` finds "Café" and `ﬁle` is "file".
//!
//! CDXC:Sessions 2026-12-25 WHY:
//! The index stores text folded here instead of leaving it to SQLite's tokenizer. SQLite's trigram
//! tokenizer drops accents of Latin letters only, so Korean typed one way and stored another, and
//! Arabic written with vowel marks, were never found. Folding once, with the same code, on both
//! sides makes the index, the check after it (server/src/chat_search/) and the names a client matches itself agree for every language.

use unicode_normalization::char::{canonical_combining_class, decompose_compatible};

/// `text` folded into `out`, replacing what it held.
pub fn fold_into(text: &str, out: &mut String) {
    out.clear();
    if text.is_ascii() {
        out.push_str(text);
        out.make_ascii_lowercase();
        return;
    }
    out.reserve(text.len());
    for c in text.chars() {
        fold_char(c, |folded| push(out, folded));
    }
}

/// Text folded, with where each byte of it came from.
pub struct Folded {
    pub text: String,
    /// For each byte of `text`, the byte of the original it came from; `None` when they are the
    /// same (ASCII text).
    origins: Option<Vec<usize>>,
}

impl Folded {
    pub fn new(text: &str) -> Self {
        if text.is_ascii() {
            return Self {
                text: text.to_ascii_lowercase(),
                origins: None,
            };
        }
        let mut out = String::with_capacity(text.len());
        let mut origins = Vec::with_capacity(text.len());
        for (at, c) in text.char_indices() {
            fold_char(c, |folded| {
                push(&mut out, folded);
                // A Hangul letter joins the syllable before it, which keeps its own place.
                origins.resize(out.len(), at);
            });
        }
        Self {
            text: out,
            origins: Some(origins),
        }
    }

    pub fn origin(&self, at: usize) -> usize {
        self.origins
            .as_ref()
            .map_or(at, |origins| origins.get(at).copied().unwrap_or(0))
    }
}

fn fold_char(c: char, mut each: impl FnMut(char)) {
    if c.is_ascii() {
        each(c.to_ascii_lowercase());
        return;
    }
    // Punctuation, arrows, box drawing, kana, ideographs and Hangul syllables are already plain,
    // and are most of what a chat holds besides letters.
    if matches!(c, '\u{2000}'..='\u{2bff}' | '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
    {
        each(c);
        return;
    }
    decompose_compatible(c, |part| {
        if !is_accent(part) {
            part.to_lowercase().for_each(&mut each);
        }
    });
}

/// Accents, vowel points and tone marks. Marks of the lowest classes are left in: they are part of
/// the letter in Indic scripts and kana.
fn is_accent(c: char) -> bool {
    canonical_combining_class(c) >= 10
}

/// Appends `c`; a Hangul letter that completes the syllable before it joins it.
fn push(out: &mut String, c: char) {
    if ('\u{1161}'..='\u{11c2}').contains(&c) {
        if let Some(joined) = out
            .chars()
            .next_back()
            .and_then(|last| unicode_normalization::char::compose(last, c))
        {
            out.pop();
            out.push(joined);
            return;
        }
    }
    out.push(c);
}

/// Letters of scripts written without spaces between words.
pub fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}
