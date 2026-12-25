//! The words the short-word index stores. The folding both indexes and every client's search share
//! is gx-core's `text_search`.

use ghostex_gx_core::text_search::is_unspaced;

/// What the short-word index stores for folded `text`: its words, and for runs of Chinese,
/// Japanese and Korean every pair of letters next to each other, so a two-letter word is found
/// anywhere in a run.
pub(super) fn short_words(text: &str, out: &mut String) {
    out.clear();
    out.push_str(text);
    if text.is_ascii() {
        return;
    }
    let mut last = None;
    for c in text.chars() {
        match (last, is_unspaced(c)) {
            (before, true) => {
                match before {
                    Some(before) => {
                        out.push(before);
                        out.push(c);
                        out.push(' ');
                    }
                    None => out.push(' '),
                }
                last = Some(c);
            }
            (Some(before), false) => {
                // The last letter of a run starts no pair.
                out.push(before);
                out.push(' ');
                last = None;
            }
            (None, false) => {}
        }
    }
    if let Some(before) = last {
        out.push(before);
    }
}
