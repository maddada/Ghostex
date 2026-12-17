//! Finding what to mask in Markdown: its structure first, by the chat's own parser, then the
//! detector on the text as drawn, each mask mapped back to the source bytes it was drawn from.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY:
//! The chat is masked on its Markdown source and drawn with its markup removed, so markup split values for a detector reading the source (`**Password:** abc123`, `10.20.**30**.40`, `[alice](https://a.org)@example.com`), and a value reader on the source ran over Markdown's own structure: through a code span's end, into a link's `](ghostex-run:…)` (breaking the command's link), from a flag in one code span into the next word (phone and desktop reviews). A hand-written Markdown reader then took drawn text for markup (`[bash]`, `[INFO][alice@example.com]`, `[2001:db8::1]:54321` and `_alice` lost their brackets or underscore and were not found), so the structure comes from the parser the chat view draws with (markdown-rs, GitHub-flavoured), and only the text that parser leaves is read: a reference link only where its definition exists, emphasis only where CommonMark sees it, escapes and entities resolved. The text is read three ways. With each code span or block marked at its ends (`CODE_OPEN`, `CODE_CLOSE`, so a value never leaves a code span or the plain run it starts in) and links and emphasis joined, for everything. With code joined too, for tokens only (keys, emails, IPs, links' secrets), never `name=value`, so `` 10.20.`30`.40 `` is found. With every inline structure apart, for tokens only, so `prod-db[1](…)` and `10.20.30.40[1](…)` are found before their link's label. Every drawn character keeps the source bytes it came from: an escape its two bytes, an entity its whole reference (also one that draws two characters, `&fjlig;`), a line ending its `\r\n` or `\r`, a fenced block's content starts after its opening line and an indented block (`    ```sh`) has no fence. Every source byte no drawn character comes from (a fence's info line, a link's address, a reference's identifier, a definition, an image, a footnote's label) is read on its own, so nothing the parser leaves out is lost to the detector; a definition's label also takes the masks of its references' labels, so they still match. Each mask covers only the source bytes of the characters it spans, never markup; a value cut by markup is drawn as plain masks, without a trailing piece of only sentence punctuation.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the chat's masker), transcript/real_selection.rs (maps a selection and a link back through the same masks), apps/desktop/src/app/native_chat/composer_references.rs (the chat box reads its draft the same way), .dependencies/gpui-component/crates/base/src/text/format/markdown.rs (the chat view's parse).

use std::ops::Range;

use markdown::mdast::{Node, ReferenceKind};

use super::detect::{screen_spans, token_spans, CODE_CLOSE, CODE_OPEN};
use super::span::{merge, MaskKind, MaskSpan};

/// The source of a drawn byte that has none (a break or a code span's end the reading adds).
const NO_SOURCE: Range<usize> = usize::MAX..usize::MAX;

/// What to mask in `text` read as Markdown.
pub fn markdown_spans(text: &str) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let Ok(root) = markdown::to_mdast(text, &markdown::ParseOptions::gfm()) else {
        return screen_spans(text);
    };
    let mut drawn = Drawn::new(text);
    drawn.walk(&root);
    let (values, values_at) = drawn.reading(Reading::Values);
    let mut spans = Vec::new();
    if values.as_bytes() == text.as_bytes() {
        spans = screen_spans(text);
    } else {
        for span in screen_spans(&values) {
            lay_over(&values, &values_at, span, &mut spans);
        }
        if drawn.inline_structure {
            for reading in [Reading::Joined, Reading::Apart] {
                let (tokens, tokens_at) = drawn.reading(reading);
                for span in token_spans(&tokens) {
                    lay_over(&tokens, &tokens_at, span, &mut spans);
                }
            }
        }
    }
    // Every source byte no drawn character comes from, read on its own: a fence's info line, a
    // link's address, a reference's identifier, a definition, an image, a footnote's label.
    let mut covered = vec![false; text.len()];
    for at in drawn.at.iter().filter(|at| at.start != usize::MAX) {
        covered[at.clone()].fill(true);
    }
    let mut at = 0;
    while at < text.len() {
        if covered[at] {
            at += 1;
            continue;
        }
        let end = covered[at..]
            .iter()
            .position(|covered| *covered)
            .map_or(text.len(), |len| at + len);
        let run = &text[at..end];
        if !run.trim().is_empty() {
            spans.extend(screen_spans(run).into_iter().map(|inner| MaskSpan {
                start: inner.start + at,
                end: inner.end + at,
                ..inner
            }));
        }
        at = end;
    }
    let mut spans = merge(spans);
    // A definition's label masked as its references' labels are, so they still match.
    if !drawn.references.is_empty() && !drawn.definitions.is_empty() {
        let mut copied = Vec::new();
        for reference in &drawn.references {
            let label = &text[reference.clone()];
            let first = spans.partition_point(|span| span.end <= reference.start);
            let inside: Vec<&MaskSpan> = spans[first..]
                .iter()
                .take_while(|span| span.start < reference.end)
                .filter(|span| span.start >= reference.start && span.end <= reference.end)
                .collect();
            if inside.is_empty() {
                continue;
            }
            for definition in &drawn.definitions {
                if &text[definition.clone()] == label {
                    copied.extend(inside.iter().map(|span| MaskSpan {
                        start: span.start - reference.start + definition.start,
                        end: span.end - reference.start + definition.start,
                        ..**span
                    }));
                }
            }
        }
        if !copied.is_empty() {
            spans.extend(copied);
            spans = merge(spans);
        }
    }
    spans
}

/// What to mask in a chat box draft: read as Markdown, and read as the chat box draws it, each
/// pill as its label joined to the text around it, for tokens (keys, emails, IPs). `pills` holds each pill's source range and its
/// written label's range, in order and apart.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: a pill whose address is no Markdown link (a path with spaces, `[alice](/Users/me/My Project/main.rs)@example.com`) still draws its label next to the text after it, so the Markdown reading alone left the address readable (desktop review).
pub fn draft_spans(text: &str, pills: &[(Range<usize>, Range<usize>)]) -> Vec<MaskSpan> {
    let mut spans = markdown_spans(text);
    if pills.is_empty() {
        return spans;
    }
    let mut drawn = Vec::new();
    let mut at = Vec::new();
    let mut from = 0;
    let pieces = pills
        .iter()
        .flat_map(|(pill, label)| {
            let before = from.min(pill.start)..pill.start;
            from = from.max(pill.end);
            [before, label.clone()]
        })
        .collect::<Vec<_>>()
        .into_iter()
        .chain(std::iter::once(from..text.len()));
    for piece in pieces {
        let Some(bytes) = text.as_bytes().get(piece.clone()) else {
            continue;
        };
        drawn.extend_from_slice(bytes);
        at.extend(piece.map(|at| at..at + 1));
    }
    // Tokens only: this reading leaves the rest of the draft's Markdown in place, which the
    // value reader must never read across.
    if let Ok(drawn) = String::from_utf8(drawn) {
        for span in token_spans(&drawn) {
            lay_over(&drawn, &at, span, &mut spans);
        }
    }
    merge(spans)
}

/// How the structure between two pieces of drawn text is read.
#[derive(Clone, Copy)]
enum Reading {
    /// Code marked at its ends, links and emphasis joined.
    Values,
    /// Everything joined.
    Joined,
    /// Every inline structure a space.
    Apart,
}

#[derive(Clone, Copy)]
enum Gap {
    /// Inline markup: emphasis markers, a link's brackets and address.
    Inline,
    CodeOpen,
    CodeClose,
    /// A block ends and another starts (paragraphs, list items, table cells, code blocks).
    Block,
}

enum Item {
    /// Drawn bytes, an index range into `Drawn::bytes`.
    Text(Range<usize>),
    Gap(Gap),
}

/// The text the chat draws from a Markdown source, in pieces with the structure between them.
struct Drawn<'a> {
    source: &'a str,
    bytes: Vec<u8>,
    /// The source bytes each drawn byte comes from (an escape's or entity's whole source on its
    /// first byte, an empty range after it on the others).
    at: Vec<Range<usize>>,
    items: Vec<Item>,
    /// Where the last drawn piece's source ends.
    last_end: usize,
    /// A block ended since the last drawn piece.
    block: bool,
    /// Whether code or inline markup sits between drawn pieces.
    inline_structure: bool,
    /// The labels of shortcut and collapsed references (`[abc123]`, `[abc123][]`) and of
    /// definitions (`[abc123]: …`), each inside its brackets.
    references: Vec<Range<usize>>,
    definitions: Vec<Range<usize>>,
}

impl<'a> Drawn<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            bytes: Vec::with_capacity(source.len()),
            at: Vec::with_capacity(source.len()),
            items: Vec::new(),
            last_end: 0,
            block: false,
            inline_structure: false,
            references: Vec::new(),
            definitions: Vec::new(),
        }
    }

    fn walk(&mut self, node: &Node) {
        let Some(range) = node
            .position()
            .map(|position| position.start.offset..position.end.offset)
        else {
            return;
        };
        match node {
            Node::Text(text) => self.text(&text.value, range, true),
            Node::Html(html) => self.text(&html.value, range, false),
            Node::InlineCode(code) => {
                let run = self.source.as_bytes()[range.clone()]
                    .iter()
                    .take_while(|b| **b == b'`')
                    .count();
                self.code(&code.value, range, run, run);
            }
            Node::Code(code) => {
                self.block = true;
                // A fenced block's content starts after its opening line (which ends in `\n`,
                // `\r\n` or `\r`). An indented block (`    ```sh`) has no fence: its content
                // starts with what looks like one.
                let source = &self.source[range.clone()];
                let indent = source.len() - source.trim_start_matches(' ').len();
                let body = &source[indent..];
                let line = body.find(['\n', '\r']).map_or(body, |at| &body[..at]);
                let fenced = indent <= 3
                    && (body.starts_with("```") || body.starts_with("~~~"))
                    && !code.value.starts_with(line);
                let opening = if fenced {
                    let at = indent + line.len();
                    at + if source[at..].starts_with("\r\n") {
                        2
                    } else {
                        usize::from(at < source.len())
                    }
                } else {
                    0
                };
                self.code(&code.value, range, opening, 0);
                self.block = true;
            }
            Node::Break(_) => {
                self.gap_to(range.start);
                self.push_text(b"\n", &[range.clone()]);
                self.last_end = range.end;
            }
            Node::LinkReference(reference) => {
                self.children(node);
                if reference.reference_kind != ReferenceKind::Full {
                    let end = label_end(&reference.children, range.start);
                    self.references
                        .push(range.start + 1..end.max(range.start + 1));
                }
            }
            Node::Definition(_) => {
                self.block = true;
                // The label: from the first `[` to the `]:` that ends it.
                let source = &self.source[range.clone()];
                if let (Some(open), Some(close)) = (source.find('['), source.find("]:")) {
                    if open < close {
                        self.definitions
                            .push(range.start + open + 1..range.start + close);
                    }
                }
            }
            // Not drawn as text: read on their own source (`markdown_spans`).
            Node::Image(_) | Node::ImageReference(_) | Node::FootnoteReference(_) => {}
            Node::Link(_) | Node::Emphasis(_) | Node::Strong(_) | Node::Delete(_) => {
                self.children(node)
            }
            _ => {
                self.block = true;
                self.children(node);
                self.block = true;
            }
        }
    }

    fn children(&mut self, node: &Node) {
        for child in node.children().into_iter().flatten() {
            self.walk(child);
        }
    }

    /// The structure between the last drawn piece and source byte `start`: whitespace the
    /// renderer keeps is drawn as it is, anything else is markup.
    fn gap_to(&mut self, start: usize) {
        let gap = self.source.get(self.last_end..start).unwrap_or("");
        if !gap.is_empty() && gap.bytes().all(|b| b.is_ascii_whitespace()) {
            let at: Vec<Range<usize>> = (self.last_end..start).map(|at| at..at + 1).collect();
            self.push_text(gap.as_bytes(), &at);
        } else if self.block && !self.items.is_empty() {
            self.items.push(Item::Gap(Gap::Block));
        } else if !gap.is_empty() {
            self.items.push(Item::Gap(Gap::Inline));
            self.inline_structure = true;
        }
        self.block = false;
    }

    /// A node's text, `value`, drawn from `range` of the source.
    fn text(&mut self, value: &str, range: Range<usize>, escapes: bool) {
        let (bytes, at) = align(self.source.as_bytes(), range.clone(), value, escapes);
        let first = at
            .iter()
            .find(|at| at.start != usize::MAX)
            .map_or(range.start, |at| at.start);
        self.gap_to(first);
        self.push_text(&bytes, &at);
        self.last_end = range.end;
    }

    /// A code span or block: its text between `CODE_OPEN` and `CODE_CLOSE`, read from its source
    /// without the `opening` bytes (a backtick run, a fence line) and the `closing` ones.
    fn code(&mut self, value: &str, range: Range<usize>, opening: usize, closing: usize) {
        self.gap_to(range.start);
        self.items.push(Item::Gap(Gap::CodeOpen));
        self.inline_structure = true;
        let content_start = (range.start + opening).min(range.end);
        let content = content_start..range.end.saturating_sub(closing).max(content_start);
        let (bytes, at) = align(self.source.as_bytes(), content, value, false);
        self.push_text(&bytes, &at);
        self.items.push(Item::Gap(Gap::CodeClose));
        self.last_end = range.end;
    }

    fn push_text(&mut self, bytes: &[u8], at: &[Range<usize>]) {
        let from = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        self.at.extend_from_slice(at);
        self.items.push(Item::Text(from..self.bytes.len()));
    }

    /// The drawn text read one way, with the source of each byte.
    fn reading(&self, reading: Reading) -> (String, Vec<Range<usize>>) {
        let mut text = Vec::with_capacity(self.bytes.len());
        let mut at = Vec::with_capacity(self.bytes.len());
        for item in &self.items {
            let gap = match (item, reading) {
                (Item::Text(range), _) => {
                    text.extend_from_slice(&self.bytes[range.clone()]);
                    at.extend_from_slice(&self.at[range.clone()]);
                    continue;
                }
                (Item::Gap(Gap::Block), _) => b'\n',
                (Item::Gap(Gap::CodeOpen), Reading::Values) => CODE_OPEN,
                (Item::Gap(Gap::CodeClose), Reading::Values) => CODE_CLOSE,
                (Item::Gap(_), Reading::Apart) => b' ',
                (Item::Gap(_), _) => continue,
            };
            text.push(gap);
            at.push(NO_SOURCE);
        }
        // Whole characters were copied and only ASCII bytes added.
        (String::from_utf8(text).unwrap_or_default(), at)
    }
}

/// Where a link's label ends in the source: after its last child, or right after its `[`.
fn label_end(children: &[Node], start: usize) -> usize {
    children
        .last()
        .and_then(Node::position)
        .map_or(start + 1, |position| position.end.offset)
}

/// `value`, the text the parser drew from `range` of `source`, with the source bytes of each of
/// its bytes. Bytes the drawn text leaves out (a container's `>` or indentation, a code span's
/// stripped space) are stepped over; with `escapes`, a backslash escape is drawn from its two
/// bytes (keeping the backslash before a quote, the shell's escape in a value) and an entity from
/// its whole reference. A character not found in its range has no source and is never masked.
fn align(
    source: &[u8],
    range: Range<usize>,
    value: &str,
    escapes: bool,
) -> (Vec<u8>, Vec<Range<usize>>) {
    let mut bytes = Vec::with_capacity(value.len());
    let mut at = Vec::with_capacity(value.len());
    let end = range.end.min(source.len());
    let mut cursor = range.start;
    let mut buffer = [0u8; 4];
    // Bytes of `value` already drawn by an entity that decoded to more than one character.
    let mut skip = 0;
    for (index, c) in value.char_indices() {
        if skip > 0 {
            skip -= c.len_utf8();
            continue;
        }
        let encoded = c.encode_utf8(&mut buffer).as_bytes();
        loop {
            if cursor >= end {
                bytes.extend_from_slice(encoded);
                at.extend(encoded.iter().map(|_| NO_SOURCE));
                break;
            }
            let rest = &source[cursor..end];
            // An entity draws what it decodes to, one character or two (`&fjlig;` draws `fj`);
            // `&amp;` draws `&`, which also starts the reference itself.
            let entity = if escapes && rest[0] == b'&' {
                entity_len(rest)
                    .filter(|len| !value.as_bytes()[index..].starts_with(&rest[..*len]))
                    .and_then(|len| {
                        let decoded = decode_entity(std::str::from_utf8(&rest[..len]).ok()?)?;
                        value[index..]
                            .starts_with(decoded.as_str())
                            .then_some((len, decoded.len()))
                    })
            } else {
                None
            };
            if let Some((len, drawn)) = entity {
                bytes.extend_from_slice(&value.as_bytes()[index..index + drawn]);
                at.push(cursor..cursor + len);
                at.extend((1..drawn).map(|_| cursor + len..cursor + len));
                cursor += len;
                skip = drawn - encoded.len();
                break;
            }
            // A line ending is drawn as `\n` whatever the source wrote (`\r\n`, `\r`).
            if c == '\n' && rest[0] == b'\r' {
                let len = if rest.starts_with(b"\r\n") { 2 } else { 1 };
                bytes.push(b'\n');
                at.push(cursor..cursor + len);
                cursor += len;
                break;
            }
            if rest.starts_with(encoded) {
                bytes.extend_from_slice(encoded);
                at.extend((cursor..cursor + encoded.len()).map(|at| at..at + 1));
                cursor += encoded.len();
                break;
            }
            // A code span draws a line ending as a space.
            if c == ' ' && matches!(rest[0], b'\n' | b'\r') {
                let len = if rest.starts_with(b"\r\n") { 2 } else { 1 };
                bytes.push(b' ');
                at.push(cursor..cursor + len);
                cursor += len;
                break;
            }
            // Only ASCII punctuation is escaped.
            if escapes && rest[0] == b'\\' && encoded.len() == 1 && rest.get(1) == Some(&encoded[0])
            {
                if matches!(c, '"' | '\'') {
                    bytes.extend_from_slice(&[b'\\', encoded[0]]);
                    at.extend([cursor..cursor + 1, cursor + 1..cursor + 2]);
                } else {
                    bytes.push(encoded[0]);
                    at.push(cursor..cursor + 2);
                }
                cursor += 2;
                break;
            }
            cursor += 1;
        }
    }
    (bytes, at)
}

/// What the character reference `reference` (`&amp;`, `&fjlig;`) draws, read by the same parser:
/// `None` when it is not one it decodes.
fn decode_entity(reference: &str) -> Option<String> {
    let root = markdown::to_mdast(reference, &markdown::ParseOptions::default()).ok()?;
    let Some(Node::Paragraph(paragraph)) = root.children()?.first() else {
        return None;
    };
    match paragraph.children.as_slice() {
        [Node::Text(text)] if text.value != reference => Some(text.value.clone()),
        _ => None,
    }
}

/// The length of the character reference `rest` starts with (`&amp;`, `&#38;`, `&#x26;`).
fn entity_len(rest: &[u8]) -> Option<usize> {
    let body = rest.get(1..)?;
    let (digits, skip) = match body {
        [b'#', b'x' | b'X', ..] => (&body[2..], 2),
        [b'#', ..] => (&body[1..], 1),
        _ => (body, 0),
    };
    let len = digits
        .iter()
        .take(32)
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    (len > 0 && digits.get(len) == Some(&b';')).then_some(1 + skip + len + 1)
}

/// A mask found on a reading, laid over the source bytes its drawn bytes come from.
fn lay_over(drawn: &str, source_at: &[Range<usize>], span: MaskSpan, spans: &mut Vec<MaskSpan>) {
    // Each piece: its source range and where its drawn bytes start.
    let mut pieces: Vec<(usize, usize, usize)> = Vec::new();
    for index in span.start..span.end {
        let at = &source_at[index];
        if at.start == usize::MAX {
            continue;
        }
        match pieces.last_mut() {
            Some((_, end, _)) if *end == at.start => *end = (*end).max(at.end),
            _ => pieces.push((at.start, at.end, index)),
        }
    }
    if let [(start, end, _)] = pieces[..] {
        // One run: the kept prefix (`sk-ant-`) is the same bytes in the source when nothing in it
        // was an escape or an entity.
        let keep = if end - start == span.end - span.start {
            span.keep
        } else {
            0
        };
        spans.push(MaskSpan {
            start,
            end,
            keep,
            ..span
        });
        return;
    }
    // A value cut by markup is drawn as plain masks, so no piece reads as its kind. The sentence
    // punctuation after a link or a code span is not part of it.
    if let Some(&(_, _, drawn_at)) = pieces.last() {
        let punctuation = drawn.as_bytes()[drawn_at..span.end]
            .iter()
            .zip(&source_at[drawn_at..span.end])
            .filter(|(_, at)| at.start != usize::MAX)
            .all(|(b, _)| matches!(b, b'.' | b',' | b':' | b';' | b'!' | b'?'));
        if punctuation {
            pieces.pop();
        }
    }
    for (start, end, _) in pieces {
        spans.push(MaskSpan {
            start,
            end,
            keep: 0,
            kind: MaskKind::Value,
        });
    }
}
