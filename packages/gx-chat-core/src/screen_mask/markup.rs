//! Finding what to mask in Markdown: its structure first, then the detector on the text as drawn.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY:
//! The chat is masked on its Markdown source and drawn with its markup removed, so markup split values for a detector reading the source (`**Password:** abc123`, `10.20.**30**.40`, `[alice](https://a.org)@example.com`), and a value reader on the source ran over Markdown's own structure: through a code span's closing backtick (`` `abc123\` ``), into a link's `](ghostex-run:…)` (breaking the command's link), into brackets inside code (`'abc][x]y'`), and from a flag in one code span into the next word (`` `--token` instead ``) (phone and desktop reviews). So the structure is resolved first and never fed to the value reader: fenced blocks and code spans (backtick runs matched as CommonMark matches them, within a paragraph) are literal, and outside them emphasis markers (`*`, `~`, and `_` that is not inside a word), an escape's backslash and a link's `[` are taken out and a link's `](…)` or `][…]` is left out. The detector reads that drawn text with each code span as one quoted value whose ends cannot be escaped, so a value never leaves the code span or the plain run it starts in. It reads it again with the code spans joined to the text around them, for tokens only (keys, emails, IPs, links' secrets), never `name=value`, so `` 10.20.`30`.40 `` is still found. A link's address is read on its own. Each mask covers only the drawn characters it spans in the source, never markup, and a trailing piece of only sentence punctuation is left; a value cut by markup is drawn as plain masks.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the chat's masker), transcript/real_selection.rs (maps a selection back through the same masks), apps/desktop/src/app/native_chat/composer_references.rs (the chat box reads its draft the same way).

use std::ops::Range;

use super::detect::{screen_spans, token_spans};
use super::span::{merge, MaskKind, MaskSpan};

/// Stands in the drawn text for a backtick that is text, not a code span's end, so the value
/// reader never takes it for a quote.
const LITERAL_BACKTICK: u8 = 0x01;

/// What to mask in `text` read as Markdown.
pub fn markdown_spans(text: &str) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let structure = Structure::parse(text);
    let mut spans = Vec::new();
    let (drawn, source_at) = drawn_text(text, &structure, true);
    if drawn.as_bytes() == text.as_bytes() {
        spans = screen_spans(text);
    } else {
        for span in screen_spans(&drawn) {
            lay_over(&drawn, &source_at, span, &mut spans);
        }
    }
    if !structure.code.is_empty() {
        let (joined, source_at) = drawn_text(text, &structure, false);
        for span in token_spans(&joined) {
            lay_over(&joined, &source_at, span, &mut spans);
        }
    }
    for tail in &structure.links {
        if text.as_bytes()[tail.start + 1] != b'(' {
            continue;
        }
        let address = tail.start + 2..tail.end - 1;
        spans.extend(
            screen_spans(&text[address.clone()])
                .into_iter()
                .map(|inner| MaskSpan {
                    start: inner.start + address.start,
                    end: inner.end + address.start,
                    ..inner
                }),
        );
    }
    merge(spans)
}

/// A mask found on the drawn text, laid over the source runs its drawn bytes come from.
fn lay_over(drawn: &str, source_at: &[usize], span: MaskSpan, spans: &mut Vec<MaskSpan>) {
    let mut pieces: Vec<(usize, usize, usize)> = Vec::new();
    for (index, at) in source_at[span.start..span.end].iter().copied().enumerate() {
        match pieces.last_mut() {
            Some((_, end, _)) if *end == at => *end = at + 1,
            _ => pieces.push((at, at + 1, span.start + index)),
        }
    }
    if let [(start, end, _)] = pieces[..] {
        // One run: the kept prefix (`sk-ant-`) is the same bytes in the source.
        spans.push(MaskSpan { start, end, ..span });
        return;
    }
    // A value cut by markup is drawn as plain masks, so no piece reads as its kind. The sentence
    // punctuation after a link or a code span is not part of it.
    if let Some(&(start, end, drawn_at)) = pieces.last() {
        let tail = &drawn.as_bytes()[drawn_at..drawn_at + (end - start)];
        if tail
            .iter()
            .all(|b| matches!(b, b'.' | b',' | b':' | b';' | b'!' | b'?'))
        {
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

/// A code span: its opening and closing backtick runs.
struct CodeSpan {
    open: Range<usize>,
    close: Range<usize>,
}

/// The Markdown structure the detector must not read across, each list in order.
struct Structure {
    /// Fenced code blocks, fence lines included.
    fences: Vec<Range<usize>>,
    code: Vec<CodeSpan>,
    /// Each link's `](address)` or `][reference]`, from its `]` to its closing bracket.
    links: Vec<Range<usize>>,
}

impl Structure {
    fn parse(text: &str) -> Self {
        let bytes = text.as_bytes();
        let (fences, breaks) = fences_and_breaks(text);
        let code = code_spans(bytes, &fences, &breaks);
        let mut literal: Vec<Range<usize>> = fences
            .iter()
            .cloned()
            .chain(code.iter().map(|span| span.open.start..span.close.end))
            .collect();
        literal.sort_by_key(|range| range.start);
        let links = link_tails(bytes, &literal);
        Self {
            fences,
            code,
            links,
        }
    }
}

/// Fenced code blocks (a line of three or more backticks or tildes, to a line of at least as many
/// of the same, or the end), and where paragraphs break (blank lines and fences), in order.
fn fences_and_breaks(text: &str) -> (Vec<Range<usize>>, Vec<usize>) {
    let mut fences = Vec::new();
    let mut breaks = Vec::new();
    let mut open: Option<(usize, u8, usize)> = None;
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        let body = line.trim_start_matches(' ');
        let indent = line.len() - body.len();
        let fence_char = body.as_bytes().first().copied();
        let run = match fence_char {
            Some(c @ (b'`' | b'~')) if indent <= 3 => body.bytes().take_while(|b| *b == c).count(),
            _ => 0,
        };
        match open {
            Some((from, c, len)) => {
                if fence_char == Some(c) && run >= len && body[run..].trim().is_empty() {
                    fences.push(from..line_start);
                    open = None;
                }
            }
            None => {
                let info = &body[run.min(body.len())..];
                if run >= 3 && !(fence_char == Some(b'`') && info.contains('`')) {
                    open = Some((start, fence_char.unwrap_or(b'`'), run));
                    breaks.push(start);
                } else if body.trim().is_empty() {
                    breaks.push(start);
                }
            }
        }
    }
    if let Some((from, _, _)) = open {
        fences.push(from..text.len());
    }
    (fences, breaks)
}

/// Code spans outside the fences: a run of backticks to the next run of as many, within one
/// paragraph. A backtick run after a backslash does not open one, but closes one (a backslash is
/// text inside a code span: `` `abc\` ``).
fn code_spans(bytes: &[u8], fences: &[Range<usize>], breaks: &[usize]) -> Vec<CodeSpan> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    let mut escaped_runs: Vec<bool> = Vec::new();
    let mut fence = fences.iter().peekable();
    let mut at = 0;
    while at < bytes.len() {
        if let Some(next) = fence.peek() {
            if next.start <= at {
                at = at.max(next.end);
                fence.next();
                continue;
            }
        }
        if bytes[at] != b'`' {
            at += 1;
            continue;
        }
        let end = bytes[at..]
            .iter()
            .position(|b| *b != b'`')
            .map_or(bytes.len(), |len| at + len);
        let escaped = bytes[..at]
            .iter()
            .rev()
            .take_while(|b| **b == b'\\')
            .count()
            % 2
            == 1;
        runs.push(at..end);
        escaped_runs.push(escaped);
        at = end;
    }
    // The runs of each length, in order, for finding an opening run's closing run.
    let mut by_length: std::collections::HashMap<usize, std::collections::VecDeque<usize>> =
        std::collections::HashMap::new();
    for (index, run) in runs.iter().enumerate() {
        by_length.entry(run.len()).or_default().push_back(index);
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index < runs.len() {
        if escaped_runs[index] {
            index += 1;
            continue;
        }
        let open = &runs[index];
        let queue = by_length.entry(open.len()).or_default();
        while queue.front().is_some_and(|next| *next <= index) {
            queue.pop_front();
        }
        // The paragraph break (a blank line or a fence) after the opening run, if any.
        let next_break = breaks
            .get(breaks.partition_point(|at| *at <= open.start))
            .copied()
            .unwrap_or(usize::MAX);
        match queue.front().copied() {
            Some(close) if runs[close].start < next_break => {
                spans.push(CodeSpan {
                    open: open.clone(),
                    close: runs[close].clone(),
                });
                queue.pop_front();
                index = close + 1;
            }
            _ => index += 1,
        }
    }
    spans
}

/// Each link's `](…)` or `][…]` outside `literal` (fences and code spans), on one line with
/// nesting counted. Linear: an opening bracket left before a search gave up is not searched again.
fn link_tails(bytes: &[u8], literal: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut tails = Vec::new();
    let mut unclosed = [0usize; 2];
    let mut inside = literal.iter().peekable();
    let mut at = 0;
    while let Some(offset) = bytes[at..].iter().position(|b| *b == b']') {
        let close_at = at + offset;
        at = close_at + 1;
        while inside.peek().is_some_and(|range| range.end <= close_at) {
            inside.next();
        }
        let escaped = bytes[..close_at]
            .iter()
            .rev()
            .take_while(|b| **b == b'\\')
            .count()
            % 2
            == 1;
        if escaped || inside.peek().is_some_and(|range| range.start <= close_at) {
            continue;
        }
        let open = close_at + 1;
        let (close, slot) = match bytes.get(open) {
            Some(b'(') => (b')', 0),
            Some(b'[') => (b']', 1),
            _ => continue,
        };
        if open < unclosed[slot] {
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (index, byte) in bytes[open..].iter().enumerate() {
            match *byte {
                b'\n' => break,
                byte if byte == bytes[open] => depth += 1,
                byte if byte == close => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(end) => {
                tails.push(close_at..end);
                at = end;
            }
            None => {
                unclosed[slot] = bytes[open..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(bytes.len(), |len| open + len);
            }
        }
    }
    tails
}

/// `text` as drawn, and the source byte of each drawn byte. With `code_ends`, each code span keeps
/// one backtick at each end (a quoted value to the reader); without, its text joins the text
/// around it.
fn drawn_text(text: &str, structure: &Structure, code_ends: bool) -> (String, Vec<usize>) {
    let bytes = text.as_bytes();
    let word = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    let mut drawn = Vec::with_capacity(bytes.len());
    let mut source_at = Vec::with_capacity(bytes.len());
    let literal = |drawn: &mut Vec<u8>, source_at: &mut Vec<usize>, range: Range<usize>| {
        for at in range {
            drawn.push(if bytes[at] == b'`' {
                LITERAL_BACKTICK
            } else {
                bytes[at]
            });
            source_at.push(at);
        }
    };
    let mut fences = structure.fences.iter().peekable();
    let mut code = structure.code.iter().peekable();
    let mut links = structure.links.iter().peekable();
    let mut at = 0;
    while at < bytes.len() {
        // An escape can step over where a structure would start; such a structure is not one.
        while fences.next_if(|fence| fence.start < at).is_some() {}
        while code.next_if(|span| span.open.start < at).is_some() {}
        while links.next_if(|link| link.start < at).is_some() {}
        if let Some(fence) = fences.next_if(|fence| fence.start == at) {
            literal(&mut drawn, &mut source_at, fence.clone());
            at = fence.end;
            continue;
        }
        if let Some(span) = code.next_if(|span| span.open.start == at) {
            if code_ends {
                drawn.push(b'`');
                source_at.push(span.open.start);
            }
            literal(&mut drawn, &mut source_at, span.open.end..span.close.start);
            if code_ends {
                drawn.push(b'`');
                source_at.push(span.close.start);
            }
            at = span.close.end;
            continue;
        }
        if let Some(link) = links.next_if(|link| link.start == at) {
            at = link.end;
            continue;
        }
        let byte = bytes[at];
        match byte {
            b'*' | b'~' | b'_' => {
                let run_end = bytes[at..]
                    .iter()
                    .position(|b| *b != byte)
                    .map_or(bytes.len(), |len| at + len);
                // `snake_case` keeps its underscores: inside a word `_` is not emphasis.
                if byte == b'_' && word(at.checked_sub(1)) && word(Some(run_end)) {
                    drawn.extend_from_slice(&bytes[at..run_end]);
                    source_at.extend(at..run_end);
                }
                at = run_end;
            }
            // A backslash before a quote stays: Markdown draws `\"` as `"`, but in a value it is
            // the shell's escape (`--password "abc\"123"`), which the value reader reads.
            b'\\'
                if bytes
                    .get(at + 1)
                    .is_some_and(|next| matches!(next, b'"' | b'\'')) =>
            {
                literal(&mut drawn, &mut source_at, at..at + 2);
                at += 2;
            }
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => {
                literal(&mut drawn, &mut source_at, at + 1..at + 2);
                at += 2;
            }
            b'[' | b']' => at += 1,
            // A backtick no code span claimed is text.
            _ => {
                literal(&mut drawn, &mut source_at, at..at + 1);
                at += 1;
            }
        }
    }
    // Only ASCII bytes were taken out or changed, so every character is whole.
    (String::from_utf8(drawn).unwrap_or_default(), source_at)
}
