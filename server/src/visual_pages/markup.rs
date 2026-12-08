//! A small HTML tag scanner for reading a page's markup the way the browser parses it: tag names
//! compared without case, quoted attribute values stepped over (a `>` or a tag written inside one
//! stays text), the raw text of `<script>`, `<style>`, `<textarea>`, `<title>`, `<noscript>` and
//! the like read as text up to its own closing tag, and elements of the same name counted when they
//! nest. The page's question reader (questions.rs), the chat block's question tags (forward.rs) and
//! the "asks nothing" checks read pages through it.
//!
//! CDXC:SessionChat 2026-12-05 WHY:
//! gxserver stores a page with the kit's script in front of the author's markup, and a comment in that script spelled a question tag, so the reader took it for the page's first question and swallowed the real one up to its closing tag. Every send from a shared page was then refused for a field the page "did not ask", and answered counts were off. Plain substring searches kept finding tags the browser never makes (inside scripts, comments, templates and attribute values, `</script-helper>` closing a script, an inner `</gx-questions>` ending the outer form), so every reader goes through this one scanner instead.

use std::borrow::Cow;
use std::ops::Range;

/// Elements whose content the browser reads as text until their own closing tag (`noscript` as a
/// browser with scripts on reads it), so no tag inside them exists.
const RAW_TEXT: &[&str] = &[
    "script", "style", "textarea", "title", "noscript", "xmp", "iframe", "noembed", "noframes",
];

/// Elements `querySelectorAll` never reaches into: raw text, and `<template>`, whose content is
/// parsed but kept out of the document.
const HIDDEN: &[&str] = &[
    "script", "style", "textarea", "title", "noscript", "xmp", "iframe", "noembed", "noframes",
    "template",
];

/// A start or end tag.
#[derive(Debug)]
pub(crate) struct Tag<'a> {
    /// Byte offset of its `<`.
    pub(crate) start: usize,
    /// Just past its `>` (the end of the markup when it has none).
    pub(crate) end: usize,
    /// Its name, lowercased.
    pub(crate) name: String,
    /// The original text between the name and the `>`: its attributes, with the space before them.
    pub(crate) head: &'a str,
}

#[derive(Debug)]
pub(crate) enum Token<'a> {
    /// An HTML comment, or a `<!…>` / `<?…>` declaration.
    Comment(Range<usize>),
    Start(Tag<'a>),
    End(Tag<'a>),
    /// The content of a raw-text element, between its start tag and its closing tag: text only.
    RawText,
}

/// The tokens of `html`, in order. Text between tags is not yielded.
pub(crate) fn tokens(html: &str) -> Tokens<'_> {
    Tokens {
        html,
        at: 0,
        raw: None,
    }
}

/// CDXC:SessionChat 2026-12-08 WHY:
/// The scanner used to search a lowercased copy of the whole page, made again by every reader (three times per question read), so a page with large inline images cost several full copies each time the 10-second sweep looked at it. Every search it does is either case-free (`<`, `>`, quotes) or for a closing tag, which [`find_ignoring_case`] compares without case in place, so no copy is made.
pub(crate) struct Tokens<'a> {
    html: &'a str,
    at: usize,
    /// The raw-text element whose content comes next.
    raw: Option<String>,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        let html: &'a str = self.html;
        if let Some(name) = self.raw.take() {
            let close = closing_tag(html, self.at, &name).unwrap_or(html.len());
            self.at = close;
            return Some(Token::RawText);
        }
        let bytes = html.as_bytes();
        loop {
            let lt = self.at + html[self.at..].find('<')?;
            let rest = &html[lt..];
            if rest.starts_with("<!--") {
                // `<!-->` and `<!--->` close at once, as the HTML tokenizer reads them.
                let end = if rest[4..].starts_with('>') {
                    lt + 5
                } else if rest[4..].starts_with("->") {
                    lt + 6
                } else {
                    rest[4..]
                        .find("-->")
                        .map_or(html.len(), |end| lt + 4 + end + 3)
                };
                self.at = end;
                return Some(Token::Comment(lt..end));
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                let end = rest.find('>').map_or(html.len(), |end| lt + end + 1);
                self.at = end;
                return Some(Token::Comment(lt..end));
            }
            let closing = rest.starts_with("</");
            let name_at = lt + if closing { 2 } else { 1 };
            if !bytes.get(name_at).is_some_and(u8::is_ascii_alphabetic) {
                self.at = lt + 1;
                continue;
            }
            let name_end = name_at
                + html[name_at..]
                    .find(|character: char| {
                        character.is_ascii_whitespace() || character == '/' || character == '>'
                    })
                    .unwrap_or(html.len() - name_at);
            let end = tag_end(html, name_end);
            let head_end = if end > name_end && bytes[end - 1] == b'>' {
                end - 1
            } else {
                end
            };
            let tag = Tag {
                start: lt,
                end,
                name: html[name_at..name_end].to_ascii_lowercase(),
                head: &html[name_end..head_end],
            };
            self.at = end;
            if closing {
                return Some(Token::End(tag));
            }
            if RAW_TEXT.contains(&tag.name.as_str()) {
                self.raw = Some(tag.name.clone());
            }
            return Some(Token::Start(tag));
        }
    }
}

/// Just past the `>` that ends the tag whose name ends at `from`, skipping a `>` inside a quoted
/// value; a quote opens a value only right after `=`, as in the HTML tokenizer.
fn tag_end(html: &str, from: usize) -> usize {
    let mut quote: Option<u8> = None;
    let mut after_equals = false;
    for (offset, byte) in html.as_bytes()[from..].iter().enumerate() {
        match quote {
            Some(open) if *byte == open => quote = None,
            Some(_) => continue,
            None if after_equals && (*byte == b'"' || *byte == b'\'') => quote = Some(*byte),
            None if *byte == b'>' => return from + offset + 1,
            None => {}
        }
        if quote.is_none() && !byte.is_ascii_whitespace() {
            after_equals = *byte == b'=';
        }
    }
    html.len()
}

/// Where `needle` (lowercase ASCII) first starts at or after `from` in `html`, compared without
/// case, without copying `html`.
pub(crate) fn find_ignoring_case(html: &str, from: usize, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    let first = *needle.first()?;
    let bytes = html.as_bytes();
    let mut search = from;
    while search + needle.len() <= bytes.len() {
        let at = search
            + bytes[search..=bytes.len() - needle.len()]
                .iter()
                .position(|byte| byte.to_ascii_lowercase() == first)?;
        if bytes[at..at + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(at);
        }
        search = at + 1;
    }
    None
}

/// Where the closing tag of raw-text element `name` starts at or after `from`: `</name` followed by
/// whitespace, `/`, `>` or the end, so `</script-helper>` does not close a `<script>`.
fn closing_tag(html: &str, from: usize, name: &str) -> Option<usize> {
    let needle = format!("</{name}");
    let mut search = from;
    while let Some(at) = find_ignoring_case(html, search, &needle) {
        let next = html.as_bytes().get(at + needle.len());
        if next.is_none_or(|byte| byte.is_ascii_whitespace() || *byte == b'/' || *byte == b'>') {
            return Some(at);
        }
        search = at + needle.len();
    }
    None
}

/// One element of a given name: its start tag's attributes and what is inside it.
#[derive(Debug)]
pub(crate) struct Element<'a> {
    pub(crate) head: &'a str,
    /// From just past its start tag to its own closing tag (counting nested elements of the same
    /// name), or to the end of the markup when it is never closed.
    pub(crate) inner: &'a str,
}

/// Every element named `name` (lowercase) in `markup`, in document order like `querySelectorAll`,
/// nested ones included.
pub(crate) fn elements<'a>(markup: &'a str, name: &str) -> Vec<Element<'a>> {
    let mut found: Vec<(&'a str, usize, Option<usize>)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for token in tokens(markup) {
        match token {
            Token::Start(tag) if tag.name == name => {
                open.push(found.len());
                found.push((tag.head, tag.end, None));
            }
            Token::End(tag) if tag.name == name => {
                if let Some(index) = open.pop() {
                    found[index].2 = Some(tag.start);
                }
            }
            _ => {}
        }
    }
    found
        .into_iter()
        .map(|(head, inner_start, inner_end)| Element {
            head,
            inner: &markup[inner_start..inner_end.unwrap_or(markup.len())],
        })
        .collect()
}

/// Whether the page's markup, as the browser builds it, holds an element named `name` (lowercase).
pub(crate) fn has_element(html: &str, name: &str) -> bool {
    tokens(&rendered_markup(html))
        .any(|token| matches!(token, Token::Start(tag) if tag.name == name))
}

/// The page's markup with what the browser never turns into elements taken out: comments and the
/// raw-text and `<template>` elements whole. The kit reads questions with `querySelectorAll`, which
/// sees none of these, so the server must not either.
pub(crate) fn rendered_markup(html: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    // The hidden element being skipped: where it starts, its name and how deep it nests.
    let mut hidden: Option<(usize, String, usize)> = None;
    for token in tokens(html) {
        if let Some((from, name, depth)) = hidden.as_mut() {
            match token {
                Token::Start(tag) if tag.name == *name => *depth += 1,
                Token::End(tag) if tag.name == *name => {
                    *depth -= 1;
                    if *depth == 0 {
                        out.push_str(&html[copied..*from]);
                        copied = tag.end;
                        hidden = None;
                    }
                }
                _ => {}
            }
            continue;
        }
        match token {
            Token::Comment(range) => {
                out.push_str(&html[copied..range.start]);
                copied = range.end;
            }
            Token::Start(tag) if HIDDEN.contains(&tag.name.as_str()) => {
                hidden = Some((tag.start, tag.name, 1));
            }
            _ => {}
        }
    }
    if let Some((from, ..)) = hidden {
        out.push_str(&html[copied..from]);
        copied = html.len();
    }
    if copied == 0 {
        return Cow::Borrowed(html);
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}
