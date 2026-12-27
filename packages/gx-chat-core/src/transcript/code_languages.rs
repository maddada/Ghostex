//! The languages of the fenced code in a chat's rows, for a client that gets their colours ready
//! before it draws them.

use std::collections::HashSet;

use crate::document::TranscriptItem;
use crate::transcript::sent_message::messages_of;

/// No language's name is longer; what is belongs to a fence that says something else.
const LONGEST_NAME: usize = 24;

/// Adds the languages the messages of `rows` have fenced code in to `found`, as they were written.
pub fn collect(rows: &[TranscriptItem], found: &mut HashSet<String>) {
    for message in rows.iter().flat_map(messages_of) {
        if let Some(text) = message["text"].as_str() {
            collect_from(text, found);
        }
    }
}

fn collect_from(text: &str, found: &mut HashSet<String>) {
    for fence in ["```", "~~~"] {
        for (at, _) in text.match_indices(fence) {
            // A closing fence has no word behind it, inline code no line of its own.
            let line = text[..at].rfind('\n').map_or(0, |end| end + 1);
            if !(text[line..at].chars()).all(|c| c.is_whitespace() || matches!(c, '>' | '-' | '*'))
            {
                continue;
            }
            let rest = &text[at + fence.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '-' | '_')))
                .unwrap_or(rest.len());
            let name = &rest[..end];
            if !name.is_empty() && name.len() <= LONGEST_NAME && !found.contains(name) {
                found.insert(name.to_owned());
            }
        }
    }
}
