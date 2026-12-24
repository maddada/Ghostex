//! A message's words with every reference in them read as its label, for lines and tooltips that
//! draw plain text: `[Image #1](/path)` is "Image #1", `[Page title](page:<id>)` is "Page title".
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, of Catch up's "You asked for this" line: "you're showing [Image #1](url) thingy here at the top pls fix". Wherever the user's own words show as plain text, a reference shows its label and never its brackets or address. Only what is displayed changes: the stored words keep the address, which agents need.
//!
//! CDXC:Coordinators 2026-12-24 SEE-ALSO:
//! Read by Catch up (`extras/inbox_catch_up/why.rs`), the work item cards (`extras/work_panel.rs`), Being built (`extras/being_built.rs`), the queue rows and not-delivered cards (`composer/queue.rs`, `transcript/delivery_notice.rs`), and in gxserver the finished-items page (`ghostex_cli/coordinator/request_rows.rs`), notifications (`notification_feed/producer.rs`, `worker_ask.rs`; never an approval's command, which must show exactly as it runs) and GBots' last message (`gbots/look.rs`). Clean the words before cutting them to a length, or the cut can fall inside a link.

use std::borrow::Cow;

use serde_json::{json, Value};

use crate::composer::reference_pills::{composer_references, markdown_destination, ReferenceKind};

/// A stretch of the words: plain, or a picture's label with the picture it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub path: Option<String>,
}

/// `text` with each reference the chat draws as a pill or picture replaced by its label. A picture
/// or link an older length limit cut off before its `)` reads as its label too.
pub fn reference_words(text: &str) -> Cow<'_, str> {
    if !text.contains("](") {
        return Cow::Borrowed(text);
    }
    Cow::Owned(words_of(&reference_pieces(text)))
}

/// [`reference_words`] on one line, cut to `max_chars` with an ellipsis; `None` when empty.
pub fn reference_line(text: &str, max_chars: usize) -> Option<String> {
    let line = words_of(&one_line(&reference_pieces(text), max_chars));
    (!line.is_empty()).then_some(line)
}

/// The words of [`reference_words`], with each picture's label apart and carrying its path.
///
/// CDXC:Coordinators 2026-12-24 DECISION:
/// User, on the page of the cleaned words, picked "Merge it, then add the chips" and wrote: "wish if hovering over the word Image #1 would show me preview of the image like we do in the live page input box" and "we need to color Image #1 and give it icon like we do in the chat box of chat". So a picture in the user's quoted words draws as the chat box's coloured pill, on one line too; hovering it shows the picture, and a click (a tap on the phone) opens it.
///
/// CDXC:Coordinators 2026-12-24 SEE-ALSO:
/// Drawn by apps/desktop/src/app/native_chat/request_words.rs and apps/mobile/app/src/chat/native/cards/RequestWords.tsx.
pub fn reference_pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let units: Vec<u16> = text.encode_utf16().collect();
    let slice = |from: usize, to: usize| String::from_utf16_lossy(&units[from..to]);
    let mut copied = 0;
    for reference in composer_references(text) {
        // The Side chat pill stands for a typed `/btw `, not for a link.
        if reference.start < copied || units.get(reference.start) != Some(&u16::from(b'[')) {
            continue;
        }
        push(
            &mut pieces,
            other_links(&slice(copied, reference.start)),
            None,
        );
        let picture = reference.kind == ReferenceKind::Image && !reference.path.is_empty();
        push(
            &mut pieces,
            reference.label,
            picture.then_some(reference.path),
        );
        copied = reference.end;
    }
    push(
        &mut pieces,
        cut_link(&other_links(&slice(copied, units.len()))),
        None,
    );
    pieces
}

/// `pieces` on one line, cut to `max_chars` with an ellipsis.
pub fn one_line(pieces: &[Piece], max_chars: usize) -> Vec<Piece> {
    let mut line: Vec<Piece> = Vec::new();
    let mut last = ' ';
    for piece in pieces {
        let mut text = String::new();
        for character in piece.text.chars() {
            let character = if character.is_whitespace() {
                ' '
            } else {
                character
            };
            if character != ' ' || last != ' ' {
                text.push(character);
                last = character;
            }
        }
        push(&mut line, text, piece.path.clone());
    }
    trim_end(&mut line);
    if line
        .iter()
        .map(|piece| piece.text.chars().count())
        .sum::<usize>()
        <= max_chars
    {
        return line;
    }
    let mut room = max_chars.saturating_sub(1);
    let mut cut = Vec::new();
    for piece in line {
        let text: String = piece.text.chars().take(room).collect();
        room -= text.chars().count();
        push(&mut cut, text, piece.path);
    }
    trim_end(&mut cut);
    push(&mut cut, "\u{2026}".to_string(), None);
    cut
}

pub fn words_of(pieces: &[Piece]) -> String {
    pieces.iter().map(|piece| piece.text.as_str()).collect()
}

/// `[{text, path?}]` for the renderers, or `null` when there is no picture among the words.
pub fn pieces_value(pieces: &[Piece]) -> Value {
    if pieces.iter().all(|piece| piece.path.is_none()) {
        return Value::Null;
    }
    pieces
        .iter()
        .map(|piece| match &piece.path {
            Some(path) => json!({ "text": piece.text, "path": path }),
            None => json!({ "text": piece.text }),
        })
        .collect()
}

/// Adds words to `pieces`, joined to plain ones before them.
fn push(pieces: &mut Vec<Piece>, text: String, path: Option<String>) {
    if text.is_empty() {
        return;
    }
    match pieces.last_mut() {
        Some(last) if last.path.is_none() && path.is_none() => last.text.push_str(&text),
        _ => pieces.push(Piece { text, path }),
    }
}

fn trim_end(pieces: &mut Vec<Piece>) {
    while let Some(last) = pieces.last_mut() {
        last.text.truncate(last.text.trim_end().len());
        if !last.text.is_empty() {
            break;
        }
        pieces.pop();
    }
}

/// Markdown images (`![alt](target)`), which `composer_references` leaves alone.
fn other_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("![") {
        let after = &rest[open + 2..];
        let image = after.find("](").and_then(|close| {
            let label = &after[..close];
            let (_, length) = markdown_destination(&after[close + 2..])?;
            (!label.contains(['[', ']', '\n'])).then_some((label, close + 2 + length))
        });
        match image {
            Some((label, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(if label.trim().is_empty() {
                    "Image"
                } else {
                    label
                });
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..open + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A last link whose target has no `)`: only its label, with the ellipsis of the cut.
fn cut_link(text: &str) -> String {
    let whole = || text.to_string();
    let Some(close) = text.rfind("](") else {
        return whole();
    };
    let target = &text[close + 2..];
    let Some(open) = text[..close].rfind('[') else {
        return whole();
    };
    let label = &text[open + 1..close];
    let address = ["/", "</", "<", "~/", "page:", "http", "file:"]
        .iter()
        .any(|start| target.starts_with(start))
        || label.starts_with("Image #");
    if label.is_empty() || !address || target.contains([')', '\n']) {
        return whole();
    }
    let before = text[..open].strip_suffix('!').unwrap_or(&text[..open]);
    format!("{before}{label}\u{2026}")
}

#[cfg(test)]
mod tests {
    use super::{
        one_line, pieces_value, reference_line, reference_pieces, reference_words, words_of,
    };

    const PICTURE: &str = "[Image #1](/home/m/.local/share/ghostex/i/1798029562940.png)";

    #[test]
    fn a_picture_reads_as_its_label_wherever_it_stands() {
        assert_eq!(
            reference_words(&format!("{PICTURE} I went ahead")),
            "Image #1 I went ahead"
        );
        assert_eq!(
            reference_words(&format!("look at {PICTURE}, please")),
            "look at Image #1, please"
        );
        assert_eq!(reference_words(PICTURE), "Image #1");
        assert_eq!(
            reference_words(&format!(
                "{PICTURE} [Image #2](/b.png) both ![shot](/c.png)"
            )),
            "Image #1 Image #2 both shot"
        );
    }

    #[test]
    fn every_other_reference_reads_as_its_label() {
        let page = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            reference_words(&format!(
                "see [Six small things](page:{page}) and [Dependencies](S1u:P2alb:G6vgz)"
            )),
            "see Six small things and Dependencies"
        );
        assert_eq!(
            reference_words(
                "open [File](</home/m/My Files/a (1).txt>) and [site](https://a.dev/x)"
            ),
            "open File and site"
        );
        assert_eq!(
            reference_words("[Image #1](/Users/m/Application Support/a.png) ünï 🎉 [b](/c.md)!"),
            "Image #1 ünï 🎉 b!"
        );
    }

    #[test]
    fn words_that_are_no_reference_stay_as_written() {
        for text in ["a [b] c (d)", "/btw what is [x]", "* `code` <tag>", "a]( b"] {
            assert_eq!(reference_words(text), text);
        }
    }

    #[test]
    fn a_link_is_never_cut_in_half() {
        let line = reference_line(&format!("{PICTURE} {}", "word ".repeat(50)), 20).unwrap();
        assert_eq!(line, "Image #1 word word\u{2026}");
        // Stored before the words were cleaned: the old limit fell inside the link.
        assert_eq!(
            reference_words("fix this [Image #2](/home/m/.loc\u{2026}"),
            "fix this Image #2\u{2026}"
        );
        assert_eq!(reference_line(" \n ", 20), None);
    }

    #[test]
    fn a_picture_keeps_its_path_beside_its_label() {
        let of = |text: &str, max| pieces_value(&one_line(&reference_pieces(text), max));
        assert_eq!(
            of(
                &format!("see  [Six](page:0123456789abcdef0123456789abcdef)\n{PICTURE} now"),
                99
            ),
            serde_json::json!([
                { "text": "see Six " },
                { "text": "Image #1", "path": "/home/m/.local/share/ghostex/i/1798029562940.png" },
                { "text": " now" },
            ])
        );
        assert!(of("no picture here", 99).is_null());
        let cut = one_line(&reference_pieces(&format!("{PICTURE} went ahead")), 12);
        assert_eq!(words_of(&cut), "Image #1 we\u{2026}");
        assert!(cut[0].path.is_some());
    }
}
