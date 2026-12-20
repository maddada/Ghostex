//! Finding what to mask in Markdown: its structure first, by the chat's own parser, then the
//! detector on the text as drawn, each mask mapped back to the source bytes it was drawn from.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY:
//! The chat is masked on its Markdown source and drawn with its markup removed, so markup split values for a detector reading the source (`**Password:** abc123`, `10.20.**30**.40`, `[alice](https://a.org)@example.com`), and a value reader on the source ran over Markdown's own structure: through a code span's end, into a link's `](ghostex-run:…)` (breaking the command's link), from a flag in one code span into the next word (phone and desktop reviews). A hand-written Markdown reader then took drawn text for markup (`[bash]`, `[INFO][alice@example.com]`, `[2001:db8::1]:54321` and `_alice` lost their brackets or underscore and were not found), so the structure comes from the parser the chat view draws with (markdown-rs, GitHub-flavoured), and only the text that parser leaves is read: a reference link only where its definition exists, emphasis only where CommonMark sees it, escapes and entities resolved. The text is read three ways. With each code span or block marked at its ends (`CODE_OPEN`, `CODE_CLOSE`, so a value never leaves a code span or the plain run it starts in) and links and emphasis joined, for everything. With code joined too, for tokens only (keys, emails, IPs, links' secrets), never `name=value`, so `` 10.20.`30`.40 `` is found. With every inline structure apart, for tokens only, so `prod-db[1](…)` and `10.20.30.40[1](…)` are found before their link's label. Every drawn character keeps the source bytes it came from: an escape its two bytes, an entity its whole reference (also one that draws two characters, `&fjlig;`), a line ending its `\r\n` or `\r`, a fenced block's content starts after its opening line and an indented block (`    ```sh`) has no fence. Every source byte no drawn character comes from (a fence's info line, a link's address, a reference's identifier, a definition, an image, a footnote's label) is read on its own, so nothing the parser leaves out is lost to the detector; a definition's label also takes the masks of its references' labels, so they still match. Each mask covers only the source bytes of the characters it spans, never markup; a value cut by markup is drawn as plain masks, without a trailing piece of only sentence punctuation.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the chat's masker), transcript/real_selection.rs (maps a selection and a link back through the same masks), apps/desktop/src/app/native_chat/composer_references.rs (the chat box reads its draft the same way), .dependencies/gpui-component/crates/base/src/text/format/markdown.rs (the chat view's parse).

use std::ops::Range;

use markdown::mdast::{Node, ReferenceKind};

use super::detect::{link_spans, reading_spans, token_spans, CODE_CLOSE, CODE_OPEN};
use super::shell::{Kind as ShellKind, Shell};
use super::span::{merge, MaskKind, MaskSpan};

/// The source of a drawn byte that has none (a break or a code span's end the reading adds).
const NO_SOURCE: Range<usize> = usize::MAX..usize::MAX;

/// A code span's or block's content in the source.
#[derive(Clone)]
struct Code {
    range: Range<usize>,
    /// A code span (`` `…` ``), not a block.
    inline: bool,
    /// Text a shell may run or re-read: a shell, untagged or plain-text fence, and every code
    /// span (an inline command, a run-command link's label).
    runnable: bool,
}

/// What to mask in a shell command drawn on its own (a `!` shell card, a tool's command): read as
/// text a shell runs, then held to one shell word per mask (`shell_words`).
pub fn command_spans(text: &str) -> Vec<MaskSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut wrapped = String::with_capacity(text.len() + 2);
    wrapped.push(char::from(CODE_OPEN));
    wrapped.push_str(text);
    wrapped.push(char::from(CODE_CLOSE));
    let spans = reading_spans(&wrapped, true, &[1..text.len() + 1])
        .into_iter()
        .filter_map(|span| {
            let start = span.start.clamp(1, text.len() + 1) - 1;
            let end = span.end.clamp(1, text.len() + 1) - 1;
            (start < end).then_some(MaskSpan { start, end, ..span })
        })
        .collect();
    let code = [Code {
        range: 0..text.len(),
        inline: false,
        runnable: true,
    }];
    shell_words(text, &code, spans)
}

/// What to mask in plain text (a terminal line, text with no Markdown): the detector, then each
/// mask held to one shell word, read as prose (`shell_words`).
pub(crate) fn plain_spans(text: &str, spans: Vec<MaskSpan>) -> Vec<MaskSpan> {
    shell_words(text, &[], spans)
}

/// What to mask in `text` read as Markdown.
pub fn markdown_spans(text: &str) -> Vec<MaskSpan> {
    let read = read_markdown(text);
    reference_groups(
        text,
        &read.labels,
        shell_words(text, &read.code, read.spans),
    )
}

/// What a Markdown reading found: its masks, not yet merged, each code span's or block's content,
/// and the reference labels by identifier.
struct Read {
    spans: Vec<MaskSpan>,
    /// Where code and links start and end in the source, in order.
    boundaries: Vec<usize>,
    code: Vec<Code>,
    labels: Vec<(String, Range<usize>)>,
}

fn read_markdown(text: &str) -> Read {
    let mut read = Read {
        spans: Vec::new(),
        boundaries: Vec::new(),
        code: Vec::new(),
        labels: Vec::new(),
    };
    if text.is_empty() {
        return read;
    }
    let Ok(root) = markdown::to_mdast(text, &markdown::ParseOptions::gfm()) else {
        read.spans = reading_spans(text, true, &[]);
        return read;
    };
    let mut drawn = Drawn::new(text);
    drawn.walk(&root);
    let boundaries = drawn.boundaries();
    let (values, values_at, runnable) = drawn.reading(Reading::Values);
    let mut spans = Vec::new();
    if values.as_bytes() == text.as_bytes() {
        spans = reading_spans(text, true, &[]);
    } else {
        for span in reading_spans(&values, true, &runnable) {
            lay_over(&values, &values_at, span, &mut spans, &boundaries);
        }
        if drawn.inline_structure {
            for reading in [Reading::Joined, Reading::Apart] {
                let (tokens, tokens_at, _) = drawn.reading(reading);
                for span in token_spans(&tokens) {
                    lay_over(&tokens, &tokens_at, span, &mut spans, &boundaries);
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
            spans.extend(
                reading_spans(run, true, &[])
                    .into_iter()
                    .map(|inner| MaskSpan {
                        start: inner.start + at,
                        end: inner.end + at,
                        ..inner
                    }),
            );
        }
        at = end;
    }
    // An explicit link (`<https://…>`) runs to its `>`, wide punctuation included.
    for address in &drawn.autolinks {
        spans.extend(
            link_spans(&text[address.clone()])
                .into_iter()
                .map(|inner| MaskSpan {
                    start: inner.start + address.start,
                    end: inner.end + address.start,
                    ..inner
                }),
        );
    }
    read.spans = spans;
    read.boundaries = boundaries;
    // A run link's plain label is runnable code too (never overlapping a code span: a label
    // holding one is read through it).
    let mut code = drawn.code;
    code.extend(drawn.run_labels);
    code.sort_unstable_by_key(|code| code.range.start);
    read.code = code;
    read.labels = drawn.labels;
    read
}

/// Every mask clipped to one shell word, after every detector and reading has run.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: a mask that ran past its value hid commands Run still executed (`sh -c "…"↵echo "OK"` lost its last line, `"abc123"&&pwd`, `?code=val123;pwd`, `` `--password` `echo ok` ``) and swallowed the fields after a value (`"cmd":"… abc123","API_KEY":…`); fixing each reader in turn kept opening new cases (desktop reviews). So one invariant holds for every mask, whatever found it: it covers characters of a single shell word only, and every quote inside it has its partner inside it; an unclosed quote, a command substitution (a backtick outside single quotes, `$(`) and a code span's or block's boundary are never covered. In code (what Run, Copy and Paste act on) a word ends at any unquoted whitespace, line end, `;`, `|`, `&` or line continuation, and quotes cross lines. In prose a word ends at whitespace, at `;`, `|` and `&` before whitespace or doubled (`&&`, `||`), so a link's `?token=abc;d123&code=…` stays one value, and quotes (also curly ones) close on their line. In runnable code (a shell, untagged or plain-text fence, a code span, a run link's label, and every command a card draws through `command_spans`: shell cards, approvals, permission cards, tool rows) `;`, `&`, `|`, `<`, `>` and a line end are never covered, also inside quotes and when escaped, because an inner shell (`sh -c '…'`) reads the text again, and every `'` quotes; a command substitution's marks (`$(` and its `)`, a backtick pair on its line) are never covered and a mask starting at one is dropped, since what it holds runs (tenth review: `?code=$(./deploy)`), while its inside is read as code of its own, so a token there is still found (eleventh review: `echo $(curl …?token=abc123)`); a single-quoted shell body (`sh -c '…'`, `eval '…'`) is read as code of its own too, with its quote marks never covered (`sh -c 'docker login --password "abc123$(./deploy)"'`), substitutions also run in a single-quoted word holding a space (`ssh host '…'`) but not in a quoted value (`API_KEY='abc`x`y'`), and a line continuation inside a word joins it but is never covered (`abc123\↵xyz456`); a `#` starting a word (not a redirection's file) starts a comment to its line's end, where only a quote closed on that line holds a word. A mask that breaks it is clipped, never extended, until it holds: inside the quote around its start, before a quote it opens (or inside it, when it opens at its start), before what it may not cover, then to the word holding its start. What a clip cuts off is read again on its own (twice at most), so a value it held is still found (`?code=val123;API_KEY=secret456`). Plain text read without Markdown (`screen_spans`: terminals, labels, the server's pages) is clipped as prose the same way, so every masking path holds it. Exceptions: a mask over a code span's whole content with no shell operator or command substitution in it (the span is the value, `` Password: `correct horse` ``), a reference's label (`Reference`), a private key block, a saved value and the home folder (`C:\Users\Alice Smith`), which match exact text and never run on.
/// A value cut at a hard boundary inside its own quote or word keeps every piece masked (`'abc123↵xyz456'` → `'••••••••↵••••••••'`, `abc\;xyz456` → `••••••••\;••••••••`, `"abc123$(date)xyz456"` → `"••••••••$(date)••••••••"`, `Words::quoted_parts`): the boundary shows, the value does not.
/// In runnable code every word, quote and substitution comes from the shell tokenizer (`shell.rs`), which reads them as bash does, also inside shell bodies (`sh -c`, `eval`, `ssh host`) and escaped substitutions an inner shell reads (`\$(…)`): each substitution is cut out of a mask before the clip, and each piece left keeps its mask (twelfth and thirteenth reviews: a substitution hidden one quote level deeper, a quoted `)` ending one early). A mask never ends between the two bytes of an escape pair (`\"`).
fn shell_words(text: &str, code: &[Code], spans: Vec<MaskSpan>) -> Vec<MaskSpan> {
    if spans.is_empty() {
        return spans;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(spans.len());
    let mut words: Vec<Option<Words>> = (0..code.len()).map(|_| None).collect();
    let mut prose: Option<Words> = None;
    // Each mask with how many times it was found again in what a clip cut off.
    let mut work: Vec<(MaskSpan, u8)> = spans.into_iter().map(|span| (span, 0)).collect();
    while let Some((span, depth)) = work.pop() {
        if span.end <= span.start || span.end > text.len() {
            continue;
        }
        if matches!(
            span.kind,
            MaskKind::PrivateKey | MaskKind::Known | MaskKind::HomeFolder | MaskKind::Reference(_)
        ) {
            out.push(span);
            continue;
        }
        let first = code.partition_point(|code| code.range.end <= span.start);
        let mut start = span.start;
        let mut pieces: Vec<(Range<usize>, Option<usize>)> = Vec::new();
        for (index, code) in code.iter().enumerate().skip(first) {
            if code.range.start >= span.end {
                break;
            }
            if start < code.range.start {
                pieces.push((start..code.range.start, None));
            }
            let piece = start.max(code.range.start)..span.end.min(code.range.end);
            start = piece.end;
            pieces.push((piece, Some(index)));
        }
        if start < span.end {
            pieces.push((start..span.end, None));
        }
        // In runnable code a mask never covers a command substitution (as the shell tokenizer
        // reads them): it is cut around each one, and every literal piece stays a mask.
        let pieces: Vec<(Range<usize>, Option<usize>)> = pieces
            .into_iter()
            .flat_map(|(piece, index)| match index {
                Some(index) if code[index].runnable => {
                    let block = &code[index];
                    words[index]
                        .get_or_insert_with(|| Words::code(bytes, block.range.clone(), true))
                        .cut_runs(bytes, piece)
                        .into_iter()
                        .map(|part| (part, Some(index)))
                        .collect::<Vec<_>>()
                }
                _ => vec![(piece, index)],
            })
            .collect();
        for (piece, index) in pieces {
            // Further pieces of a quoted value the clip cut at a hard boundary inside its quote.
            let mut rest: Vec<Range<usize>> = Vec::new();
            let clipped = match index {
                None => prose
                    .get_or_insert_with(|| Words::prose(bytes, code))
                    .clip(piece.clone()),
                Some(index) => {
                    let block = &code[index];
                    let content = trim_range(bytes, block.range.clone());
                    // A code span that is the whole value (`` Password: `correct horse` ``), with
                    // no shell operator or command substitution a mask over it would hide.
                    if block.inline
                        && piece.start <= content.start
                        && piece.end >= content.end
                        && !bytes[piece.clone()]
                            .iter()
                            .any(|b| matches!(b, b';' | b'&' | b'|' | b'<' | b'>' | b'`'))
                        && !bytes[piece.clone()].windows(2).any(|pair| pair == b"$(")
                    {
                        Some(piece.clone())
                    } else {
                        let words = words[index].get_or_insert_with(|| {
                            Words::code(bytes, block.range.clone(), block.runnable)
                        });
                        let clipped = words.clip(piece.clone());
                        if block.runnable {
                            if let Some(kept) = &clipped {
                                rest = words
                                    .quoted_parts(bytes, piece.clone(), kept.clone())
                                    .into_iter()
                                    .flat_map(|part| words.cut_runs(bytes, part))
                                    .filter_map(|part| words.clip(part))
                                    .collect();
                            }
                        }
                        clipped
                    }
                }
            };
            out.extend(rest.iter().map(|part| MaskSpan {
                start: part.start,
                end: part.end,
                keep: 0,
                kind: MaskKind::Value,
            }));
            if let Some(kept) = &clipped {
                out.push(MaskSpan {
                    start: kept.start,
                    end: kept.end,
                    keep: if kept.start == span.start {
                        span.keep.min(kept.end - kept.start)
                    } else {
                        0
                    },
                    kind: span.kind,
                });
            }
            // What the clip cut off is read again on its own, so a value it held (the
            // `API_KEY=secret456` after `?code=val123;`) is still found.
            if depth < 2 {
                let cut = match &clipped {
                    Some(kept) => vec![piece.start..kept.start, kept.end..piece.end],
                    None => vec![piece.clone()],
                };
                for fragment in cut {
                    if bytes[fragment.clone()]
                        .iter()
                        .any(u8::is_ascii_alphanumeric)
                    {
                        let block = index.map(|index| &code[index]);
                        for found in fragment_spans(text, fragment, block) {
                            work.push((found, depth + 1));
                        }
                    }
                }
            }
        }
    }
    merge(out)
}

/// What the detector finds in `fragment` of `text` on its own, read as the code `block` it sits in
/// (marked as code, and as runnable when the block is) or as prose.
fn fragment_spans(text: &str, fragment: Range<usize>, block: Option<&Code>) -> Vec<MaskSpan> {
    let Some(piece) = text.get(fragment.clone()) else {
        return Vec::new();
    };
    match block {
        None => reading_spans(piece, true, &[])
            .into_iter()
            .map(|span| MaskSpan {
                start: span.start + fragment.start,
                end: span.end + fragment.start,
                ..span
            })
            .collect(),
        Some(block) => {
            let mut wrapped = String::with_capacity(piece.len() + 2);
            wrapped.push(char::from(CODE_OPEN));
            wrapped.push_str(piece);
            wrapped.push(char::from(CODE_CLOSE));
            let runnable = if block.runnable {
                vec![1..piece.len() + 1]
            } else {
                Vec::new()
            };
            reading_spans(&wrapped, true, &runnable)
                .into_iter()
                .filter_map(|span| {
                    let start = span.start.clamp(1, piece.len() + 1) - 1 + fragment.start;
                    let end = span.end.clamp(1, piece.len() + 1) - 1 + fragment.start;
                    (start < end).then_some(MaskSpan { start, end, ..span })
                })
                .collect()
        }
    }
}

/// `range` of `bytes` without its leading and trailing ASCII whitespace.
fn trim_range(bytes: &[u8], range: Range<usize>) -> Range<usize> {
    let slice = &bytes[range.clone()];
    let start = slice
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(slice.len());
    let end = slice
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |last| last + 1);
    range.start + start..range.start + end
}

/// The shell words of some text, as a shell reads them.
#[derive(Default)]
struct Words {
    /// Each word's source range, in order.
    words: Vec<Range<usize>>,
    /// Each quote: its opening byte, where its inside starts and its closing byte, in order
    /// (quotes never nest or overlap).
    quotes: Vec<(usize, usize, usize)>,
    /// Each quote's closest enclosing quote (a quote inside a substitution inside a quote).
    quote_parents: Vec<Option<usize>>,
    /// What a mask never covers, in order: unclosed quotes, a command substitution's opening and
    /// closing marks, and in runnable text its operators.
    stops: Vec<Range<usize>>,
    /// Each command substitution, marks included, in order of its start (they may nest).
    subs: Vec<Range<usize>>,
    /// Each substitution's opening mark (`$(`, a backtick), in order: a mask never moves past one
    /// into what runs.
    opens: Vec<usize>,
    /// In runnable text, every command substitution found without reading quotes, in order of
    /// its opening mark (`Run`), and the indexes of those that close, in order of their closing
    /// mark.
    runs: Vec<Run>,
    closes: Vec<usize>,
    /// Each byte a backslash escapes, in order: a mask never ends between the two.
    escaped: Vec<usize>,
}

impl Words {
    /// Each quote's enclosing quote, once `quotes` is in order.
    fn nest_quotes(&mut self) {
        let mut open: Vec<usize> = Vec::new();
        self.quote_parents = Vec::with_capacity(self.quotes.len());
        for index in 0..self.quotes.len() {
            let start = self.quotes[index].0;
            while open.last().is_some_and(|last| self.quotes[*last].2 < start) {
                open.pop();
            }
            self.quote_parents.push(open.last().copied());
            open.push(index);
        }
    }

    /// The innermost quote holding `at` (opened before it, closing at or after it).
    fn quote_around(&self, at: usize) -> Option<(usize, usize, usize)> {
        let mut index = self
            .quotes
            .partition_point(|(open, _, _)| *open < at)
            .checked_sub(1);
        while let Some(current) = index {
            let quote = self.quotes[current];
            if quote.2 >= at {
                return Some(quote);
            }
            index = self.quote_parents[current];
        }
        None
    }

    /// A single quote has no escapes: its closing `'` is never an escaped byte (`'abc123\'`).
    fn unescape_single_quotes(&mut self, bytes: &[u8]) {
        let mut closings: Vec<usize> = self
            .quotes
            .iter()
            .filter(|quote| bytes[quote.0] == b'\'')
            .map(|quote| quote.2)
            .collect();
        closings.sort_unstable();
        self.escaped
            .retain(|at| closings.binary_search(at).is_err());
    }
}

/// The bytes of `range` that a backslash escapes (after an odd run of backslashes).
fn escaped_bytes(bytes: &[u8], range: Range<usize>) -> Vec<usize> {
    let mut escaped = Vec::new();
    let mut run = 0usize;
    for at in range {
        if run % 2 == 1 {
            escaped.push(at);
        }
        run = if bytes[at] == b'\\' { run + 1 } else { 0 };
    }
    escaped
}

/// A command substitution as the shell tokenizer reads it: its opening mark (`$(`, a backtick,
/// with the backslash escaping it when it is one an inner shell reads, `\$(`) and its closing mark,
/// if any.
struct Run {
    open: Range<usize>,
    close: Option<Range<usize>>,
}

/// How far a command substitution's end is looked for (`substitution_end`).
const SUBSTITUTION_LEN: usize = 4096;

/// How deep command substitutions are read inside each other; deeper ones are stops whole.
const SUBSTITUTION_DEPTH: usize = 16;

/// Whether the quote at `at` holds a command an inner shell runs: it follows `eval` or a shell's
/// command option (`sh -c '…'`, `bash -lc "…"`), so its quotes and substitutions are the inner
/// shell's and run.
pub(crate) fn shell_body(bytes: &[u8], at: usize) -> bool {
    let before = &bytes[..at];
    let end = before
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t'))
        .map_or(0, |last| last + 1);
    if end == at {
        return false;
    }
    let start = before[..end]
        .iter()
        .rposition(|b| {
            b.is_ascii_whitespace()
                || matches!(*b, CODE_OPEN | b';' | b'|' | b'&' | b'(' | b'"' | b'\'')
        })
        .map_or(0, |last| last + 1);
    let word = &before[start..end];
    word == b"eval"
        || (word.len() >= 2
            && word.len() <= 6
            && word[0] == b'-'
            && word[1..].iter().all(u8::is_ascii_lowercase)
            && word.ends_with(b"c"))
}

/// Whether `node` is or holds a code span.
fn holds_inline_code(node: &markdown::mdast::Node) -> bool {
    matches!(node, markdown::mdast::Node::InlineCode(_))
        || node
            .children()
            .is_some_and(|children| children.iter().any(holds_inline_code))
}

/// Where a command substitution starting at `at` (`` `…` `` or `$(…)`) ends, past its closing
/// backtick (on its line) or matching `)`, before `end`; `None` when it never closes. For text no
/// shell runs as written (other code, quoted data); runnable text is read by the shell tokenizer.
pub(crate) fn substitution_end(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    // Read at most this far: a flood of unclosed `$(` would otherwise be read to the end once
    // each. A longer substitution is read as text here.
    let end = end.min(at.saturating_add(SUBSTITUTION_LEN));
    if bytes[at] == b'`' {
        let mut cursor = at + 1;
        while cursor < end {
            match bytes[cursor] {
                b'\\' => cursor += 2,
                b'`' => return Some(cursor + 1),
                // Kept to its line: a fence line of backticks is no substitution.
                b'\n' | b'\r' => return None,
                _ => cursor += 1,
            }
        }
        return None;
    }
    let mut depth = 0usize;
    let mut cursor = at + 1;
    while cursor < end {
        match bytes[cursor] {
            b'\\' => cursor += 1,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(cursor + 1);
                }
            }
            quote @ (b'\'' | b'"') => {
                cursor += 1;
                while cursor < end && bytes[cursor] != quote {
                    cursor += if quote == b'"' && bytes[cursor] == b'\\' {
                        2
                    } else {
                        1
                    };
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

/// The `"` closing the double quote at `at` before `end`, past escapes and command substitutions.
fn double_quote_end(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    let mut cursor = at + 1;
    while cursor < end {
        match bytes[cursor] {
            b'"' => return Some(cursor),
            b'\\' => cursor += 2,
            b'`' => cursor = substitution_end(bytes, cursor, end).unwrap_or(cursor + 1),
            b'$' if bytes.get(cursor + 1) == Some(&b'(') => {
                cursor = substitution_end(bytes, cursor, end).unwrap_or(cursor + 2)
            }
            _ => cursor += 1,
        }
    }
    None
}

/// A byte that is a hard mask boundary in runnable code, quoted or escaped: `;`, `&`, `|`, `<`,
/// `>` and a line end.
fn is_operator(byte: u8) -> bool {
    matches!(byte, b';' | b'&' | b'|' | b'<' | b'>' | b'\n' | b'\r')
}

/// An apostrophe inside a word (`don't`, `Here's`, in a comment or a sentence) opens no quote:
/// a `'` between letters or digits with no other `'` after it in its word. One that another `'`
/// closes in the same word is a quote (`echo abc'def'`).
pub(crate) fn apostrophe(bytes: &[u8], at: usize, from: usize) -> bool {
    bytes[at] == b'\''
        && at > from
        && bytes[at - 1].is_ascii_alphanumeric()
        && bytes.get(at + 1).is_some_and(u8::is_ascii_alphanumeric)
        && !bytes[at + 1..]
            .iter()
            .take_while(|b| !b.is_ascii_whitespace() && !matches!(**b, CODE_OPEN | CODE_CLOSE))
            .any(|b| *b == b'\'')
}

impl Words {
    fn close(&mut self, word: &mut Option<usize>, at: usize) {
        if let Some(start) = word.take().filter(|start| *start < at) {
            self.words.push(start..at);
        }
    }

    /// The words of a code span's or block's content: they end at unquoted whitespace, `;`, `|`,
    /// `&`, and in `runnable` text also at `<` and `>`. `'` quotes to the next `'`; `"` to the next
    /// unescaped one, across lines. In runnable text `;`, `&`, `|`, `<`, `>` and a line end inside
    /// quotes are never covered either, since an inner shell (`sh -c '…'`) reads them again; there
    /// an apostrophe always quotes, as in a shell, while elsewhere one inside a word (`don't`) does
    /// not. A command substitution (`$(…)`, a backtick pair on its line, unquoted, in double
    /// quotes, or anywhere in a shell body `sh -c '…'`) ends the words around it at its marks, and
    /// its inside is read as code of its own. A `#` starting a word starts a comment to its line's
    /// end, where quotes open nothing. A line continuation inside a word (`abc123\↵xyz456`) keeps
    /// the word, as a shell joins it, and is never covered.
    fn code(bytes: &[u8], range: Range<usize>, runnable: bool) -> Self {
        if runnable {
            return Self::shell(bytes, range);
        }
        let mut words = Self::default();
        words.escaped = escaped_bytes(bytes, range.clone());
        words.walk(bytes, range, runnable, 0);
        words.words.sort_unstable_by_key(|word| word.start);
        words.quotes.sort_unstable_by_key(|quote| quote.0);
        words.subs.sort_unstable_by_key(|sub| sub.start);
        words.opens.sort_unstable();
        words.stops.sort_unstable_by_key(|stop| stop.start);
        // Join overlapping stops, so they stay in order by both ends (`clip` searches them).
        let mut joined: Vec<Range<usize>> = Vec::with_capacity(words.stops.len());
        for stop in words.stops.drain(..) {
            match joined.last_mut() {
                Some(last) if stop.start < last.end => last.end = last.end.max(stop.end),
                _ => joined.push(stop),
            }
        }
        words.stops = joined;
        words.unescape_single_quotes(bytes);
        words.nest_quotes();
        words
    }

    /// The words of runnable code, as the shell tokenizer reads them (`shell.rs`): each word apart
    /// from the substitutions and shell bodies inside it, whose own words are words of their own.
    /// A substitution's marks, a shell body's quote marks, an unclosed quote, and `;`, `&`, `|`,
    /// `<`, `>`, a line end or a line continuation inside a word (quoted or escaped) are stops.
    fn shell(bytes: &[u8], range: Range<usize>) -> Self {
        let span = range.clone();
        let shell = Shell::new(bytes, range);
        let mut words = Self::default();
        let mut seen = std::collections::HashSet::new();
        let mut holes: Vec<Range<usize>> = shell.body_regions.clone();
        for sub in &shell.subs {
            if !seen.insert(sub.open.start) {
                continue;
            }
            // An escaped mark an inner shell reads (`\$(`) is cut with its backslash.
            let open = if sub.open.start > 0 && bytes[sub.open.start - 1] == b'\\' {
                sub.open.start - 1..sub.open.end
            } else {
                sub.open.clone()
            };
            words.opens.push(sub.open.start);
            words.stops.push(open.clone());
            if let Some(close) = &sub.close {
                words.stops.push(close.clone());
                words.subs.push(sub.open.start..close.end);
                holes.push(sub.open.start..close.end);
            }
            words.runs.push(Run {
                open,
                close: sub.close.clone(),
            });
        }
        words.stops.extend(shell.bodies.iter().cloned());
        words
            .stops
            .extend(shell.unclosed.iter().map(|at| *at..*at + 1));
        for quote in &shell.quotes {
            if !shell.levels[quote.level].data {
                words.quotes.push((quote.open, quote.inside, quote.closing));
            }
        }
        // Every `$(` and backtick outside single quotes is a stop too, whatever bash makes of it
        // (`$$(date)`, an escaped `\$(` no shell reads): a mask only ever shrinks around one.
        let mut single = shell
            .parts
            .iter()
            .filter(|part| part.kind == ShellKind::Single)
            .map(|part| part.range.clone())
            .collect::<Vec<_>>();
        single.sort_by_key(|range| range.start);
        let quoted = |at: usize| {
            let index = single.partition_point(|range| range.start <= at);
            index > 0 && at < single[index - 1].end
        };
        for at in span.clone() {
            if (bytes[at] == b'`' || (bytes[at] == b'$' && bytes.get(at + 1) == Some(&b'(')))
                && !quoted(at)
            {
                words
                    .stops
                    .push(at..at + if bytes[at] == b'`' { 1 } else { 2 });
            }
        }
        for part in &shell.parts {
            match part.kind {
                ShellKind::Single | ShellKind::Double => words.stops.extend(
                    part.range
                        .clone()
                        .filter(|at| is_operator(bytes[*at]))
                        .map(|at| at..at + 1),
                ),
                ShellKind::Escape => {
                    let escaped = super::shell::escaped(bytes, &part.range);
                    words.escaped.push(escaped.start);
                    if escaped.start < bytes.len() && is_operator(bytes[escaped.start]) {
                        words.stops.push(part.range.clone());
                    }
                }
                ShellKind::Continuation => words.stops.push(part.range.clone()),
                _ => {}
            }
        }
        // Each word without the substitutions and bodies inside it.
        holes.sort_by_key(|hole| hole.start);
        for word in &shell.words {
            if shell.levels[word.level].data {
                continue;
            }
            let mut start = word.range.start;
            let first = holes.partition_point(|hole| hole.start < word.range.start);
            for hole in holes[first..]
                .iter()
                .take_while(|hole| hole.start < word.range.end)
            {
                if hole.end > word.range.end || *hole == word.range {
                    if *hole == word.range {
                        start = word.range.end;
                    }
                    continue;
                }
                if hole.start > start {
                    words.words.push(start..hole.start);
                }
                start = start.max(hole.end);
            }
            if start < word.range.end {
                words.words.push(start..word.range.end);
            }
        }
        // A comment's words, as before: a quote closed on its line holds one. A `$(` or a
        // backtick in it is a stop too, though a comment runs nothing.
        for (comment, level) in &shell.comments {
            if !shell.levels[*level].data {
                words.walk(bytes, comment.clone(), true, 0);
                words.stops.extend(
                    comment
                        .clone()
                        .filter(|at| {
                            bytes[*at] == b'`'
                                || (bytes[*at] == b'$' && bytes.get(at + 1) == Some(&b'('))
                                || (bytes[*at] == b'\\'
                                    && matches!(bytes.get(at + 1), Some(b'\n' | b'\r')))
                        })
                        .map(|at| at..at + if bytes[at] == b'`' { 1 } else { 2 }),
                );
            }
        }
        words
            .words
            .sort_unstable_by_key(|word| (word.start, word.end));
        words.words.dedup();
        // Segments of words read twice (a body and the quote it was read from) may overlap: keep
        // the shorter, inner one.
        let mut kept: Vec<Range<usize>> = Vec::with_capacity(words.words.len());
        for word in words.words.drain(..) {
            match kept.last_mut() {
                Some(last) if word.start < last.end => {
                    if word.end <= last.end {
                        *last = word;
                    }
                }
                _ => kept.push(word),
            }
        }
        words.words = kept;
        words.quotes.sort_unstable_by_key(|quote| quote.0);
        words.quotes.dedup_by_key(|quote| quote.0);
        words.nest_quotes();
        words.subs.sort_unstable_by_key(|sub| sub.start);
        words.opens.sort_unstable();
        words.escaped.sort_unstable();
        words.escaped.dedup();
        words.runs.sort_by_key(|run| run.open.start);
        words.closes = (0..words.runs.len())
            .filter(|index| words.runs[*index].close.is_some())
            .collect();
        words
            .closes
            .sort_unstable_by_key(|index| words.runs[*index].close.as_ref().map(|c| c.start));
        words.stops.sort_unstable_by_key(|stop| stop.start);
        let mut joined: Vec<Range<usize>> = Vec::with_capacity(words.stops.len());
        for stop in words.stops.drain(..) {
            match joined.last_mut() {
                Some(last) if stop.start < last.end => last.end = last.end.max(stop.end),
                _ => joined.push(stop),
            }
        }
        words.stops = joined;
        words
    }

    /// The command substitution starting at `at` (`$(` or a backtick) inside `end`: its marks are
    /// stops and its inside is read as code. Returns where reading goes on.
    fn substitution(
        &mut self,
        bytes: &[u8],
        at: usize,
        end: usize,
        runnable: bool,
        depth: usize,
    ) -> usize {
        let open = if bytes[at] == b'`' { 1 } else { 2 };
        match substitution_end(bytes, at, end) {
            Some(close) if depth < SUBSTITUTION_DEPTH => {
                self.stops.push(at..at + open);
                self.opens.push(at);
                self.walk(bytes, at + open..close - 1, runnable, depth + 1);
                self.stops.push(close - 1..close);
                self.subs.push(at..close);
                close
            }
            Some(close) => {
                self.stops.push(at..close);
                self.opens.push(at);
                self.subs.push(at..close);
                close
            }
            None => {
                self.stops.push(at..at + open);
                at + open
            }
        }
    }

    fn walk(&mut self, bytes: &[u8], range: Range<usize>, runnable: bool, depth: usize) {
        let end = range.end;
        let words = self;
        let mut word: Option<usize> = None;
        let mut at = range.start;
        let mut comment = false;
        while at < end {
            let byte = bytes[at];
            if comment {
                // A comment runs nothing: a quote closed on its line holds one word of it
                // (`# API_KEY="alpha beta"`).
                if matches!(byte, b'"' | b'\'') && !apostrophe(bytes, at, range.start) {
                    let line_end = bytes[at + 1..end]
                        .iter()
                        .position(|b| matches!(b, b'\n' | b'\r'))
                        .map_or(end, |offset| at + 1 + offset);
                    if let Some(offset) = bytes[at + 1..line_end].iter().position(|b| *b == byte) {
                        let closing = at + 1 + offset;
                        if runnable {
                            words.stops.extend(
                                (at + 1..closing)
                                    .filter(|inside| is_operator(bytes[*inside]))
                                    .map(|inside| inside..inside + 1),
                            );
                        }
                        word.get_or_insert(at);
                        words.quotes.push((at, at + 1, closing));
                        at = closing + 1;
                        continue;
                    }
                }
                if matches!(byte, b'\n' | b'\r') {
                    comment = false;
                } else if !byte.is_ascii_whitespace()
                    && !matches!(byte, b';' | b'|' | b'&')
                    && !(runnable && matches!(byte, b'<' | b'>'))
                {
                    word.get_or_insert(at);
                    at += 1;
                    continue;
                }
            }
            match byte {
                // Not right after `<` or `>`: that word names a file.
                b'#' if word.is_none()
                    && (at == range.start || !matches!(bytes[at - 1], b'<' | b'>')) =>
                {
                    comment = true;
                    word.get_or_insert(at);
                    at += 1;
                }
                b'<' | b'>' if runnable => {
                    words.close(&mut word, at);
                    at += 1;
                }
                b' ' | b'\t' | b'\n' | b'\r' | b';' | b'|' | b'&' => {
                    words.close(&mut word, at);
                    at += 1;
                }
                b'`' => {
                    let mark = at;
                    words.close(&mut word, mark);
                    at = words.substitution(bytes, mark, end, runnable, depth);
                    // What follows a closed substitution is the same shell word (`` `id`#x ``
                    // starts no comment).
                    if words.subs.last().is_some_and(|sub| sub.start == mark) {
                        word = Some(at);
                    }
                }
                b'\\' if at + 1 < end && matches!(bytes[at + 1], b'\n' | b'\r') => {
                    let after = at
                        + if bytes[at + 1] == b'\r' && bytes.get(at + 2) == Some(&b'\n') {
                            3
                        } else {
                            2
                        };
                    // Inside a word the shell joins the next line's text to it (`abc123\↵xyz456`).
                    if word.is_some() && after < end && !bytes[after].is_ascii_whitespace() {
                        words.stops.push(at..after);
                    } else {
                        words.close(&mut word, at);
                    }
                    at = after;
                }
                b'\\' => {
                    word.get_or_insert(at);
                    // Escaped, an operator is still one to a shell that reads the word again; its
                    // backslash stays drawn with it.
                    if runnable && at + 1 < end && is_operator(bytes[at + 1]) {
                        words.stops.push(at..at + 2);
                    }
                    at = (at + 2).min(end);
                }
                b'$' if bytes.get(at + 1) == Some(&b'(') && at + 1 < end => {
                    let mark = at;
                    at = words.substitution(bytes, mark, end, runnable, depth);
                    // A closed substitution ends the word before it, and what follows it is the
                    // same shell word (`$(id)#x` starts no comment); an unclosed `$(` is text.
                    if words.subs.last().is_some_and(|sub| sub.start == mark) {
                        words.close(&mut word, mark);
                        word = Some(at);
                    } else {
                        word.get_or_insert(mark);
                    }
                }
                quote @ (b'\'' | b'"') if runnable || !apostrophe(bytes, at, range.start) => {
                    // A single-quoted shell body (`sh -c '…'`, `eval '…'`) is a command of its
                    // own: its quotes, words and substitutions are read as the inner shell reads
                    // them (`sh -c 'bash -c "… --password abc123"'` ends the value at its `"`). A
                    // double-quoted one is read as a quote: its `\"` are the inner shell's quotes,
                    // and its substitutions already run.
                    if runnable
                        && quote == b'\''
                        && depth < SUBSTITUTION_DEPTH
                        && shell_body(bytes, at)
                    {
                        let closing = bytes[at + 1..end]
                            .iter()
                            .position(|b| *b == b'\'')
                            .map(|offset| at + 1 + offset);
                        if let Some(closing) = closing {
                            // Its quote marks are never covered, like a substitution's.
                            words.close(&mut word, at);
                            words.stops.push(at..at + 1);
                            words.walk(bytes, at + 1..closing, runnable, depth + 1);
                            words.stops.push(closing..closing + 1);
                            at = closing + 1;
                            continue;
                        }
                    }
                    let opens_word = word.is_none();
                    word.get_or_insert(at);
                    // Where it closes, found first: an unclosed quote is text, and nothing inside
                    // it is read as quoted.
                    let closing = if quote == b'\'' {
                        bytes[at + 1..end]
                            .iter()
                            .position(|b| *b == b'\'')
                            .map(|offset| at + 1 + offset)
                    } else {
                        double_quote_end(bytes, at, end)
                    };
                    let Some(closing) = closing else {
                        words.stops.push(at..at + 1);
                        at += 1;
                        continue;
                    };
                    // A single-quoted word holding a space may be a command another program runs
                    // (`ssh host '…'`): its substitutions run. A quoted value (`API_KEY='…'`) is
                    // data.
                    let body = runnable
                        && quote == b'\''
                        && opens_word
                        && bytes[at + 1..closing].iter().any(u8::is_ascii_whitespace)
                        && !super::detect::after_secret_flag(bytes, at);
                    let mut cursor = at + 1;
                    while cursor < closing {
                        let byte = bytes[cursor];
                        if (quote == b'"' || body)
                            && (byte == b'`'
                                || (byte == b'$' && bytes.get(cursor + 1) == Some(&b'(')))
                        {
                            // A command substitution inside double quotes or a shell body runs:
                            // the words around it end at its marks.
                            let mark = cursor;
                            cursor = words.substitution(bytes, mark, closing, runnable, depth);
                            if words.subs.last().is_some_and(|sub| sub.start == mark) {
                                words.close(&mut word, mark);
                                word = Some(cursor);
                            }
                            continue;
                        }
                        if runnable && is_operator(byte) {
                            words.stops.push(cursor..cursor + 1);
                        }
                        if quote == b'"' && byte == b'\\' {
                            if runnable && cursor + 1 < closing && is_operator(bytes[cursor + 1]) {
                                words.stops.push(cursor..cursor + 2);
                            }
                            cursor += 2;
                        } else {
                            cursor += 1;
                        }
                    }
                    words.quotes.push((at, at + 1, closing));
                    at = closing + 1;
                }
                _ => {
                    word.get_or_insert(at);
                    at += 1;
                }
            }
        }
        words.close(&mut word, end);
    }

    /// The words of the text outside code: they end at whitespace and at `;`, `|` or `&` before
    /// whitespace or doubled. Quotes (`"`, `'`, curly ones) close on their line, and may hold code
    /// spans, which are read as part of a word.
    fn prose(bytes: &[u8], code: &[Code]) -> Self {
        let mut words = Self::default();
        words.escaped = escaped_bytes(bytes, 0..bytes.len());
        let mut word: Option<usize> = None;
        let mut at = 0;
        let mut next_code = 0;
        // Per closing mark (`”`, `’`, `'`, `"`), the last search that found none on its line: where
        // it started and the line's end. A later search on that line with no backslash or code
        // since then finds none either, so a run of unclosed quotes reads the line once.
        let mut unclosed: [Option<(usize, usize)>; 4] = [None; 4];
        // Past the code range starting at `at`, if one does.
        let skip_code = |at: usize, next_code: &mut usize| -> Option<usize> {
            while code
                .get(*next_code)
                .is_some_and(|code| code.range.end <= at && code.range.start < at)
            {
                *next_code += 1;
            }
            code.get(*next_code)
                .filter(|code| code.range.start == at && code.range.end > at)
                .map(|code| code.range.end)
        };
        while at < bytes.len() {
            if let Some(end) = skip_code(at, &mut next_code) {
                word.get_or_insert(at);
                at = end;
                continue;
            }
            let byte = bytes[at];
            let next = bytes.get(at + 1).copied();
            let curly = match bytes.get(at..at + 3) {
                Some([0xE2, 0x80, 0x9C]) => Some([0xE2, 0x80, 0x9D]),
                Some([0xE2, 0x80, 0x98]) => Some([0xE2, 0x80, 0x99]),
                _ => None,
            };
            match byte {
                b' ' | b'\t' | b'\n' | b'\r' => {
                    words.close(&mut word, at);
                    at += 1;
                }
                b';' | b'|' | b'&'
                    if next.is_none_or(|next| {
                        next.is_ascii_whitespace() || (next == byte && byte != b';')
                    }) =>
                {
                    words.close(&mut word, at);
                    at += if next == Some(byte) { 2 } else { 1 };
                }
                // A backslash never escapes a line end in prose.
                b'\\' => {
                    word.get_or_insert(at);
                    at += if matches!(next, Some(b'\n' | b'\r')) {
                        1
                    } else {
                        2
                    };
                    at = at.min(bytes.len());
                }
                _ if curly.is_some()
                    || (matches!(byte, b'\'' | b'"') && !apostrophe(bytes, at, 0)) =>
                {
                    word.get_or_insert(at);
                    let (close, inside): (&[u8], usize) = match &curly {
                        Some(close) => (close, at + 3),
                        None => (std::slice::from_ref(&bytes[at]), at + 1),
                    };
                    let kind = match close {
                        [0xE2, 0x80, 0x9D] => 0,
                        [0xE2, 0x80, 0x99] => 1,
                        b"'" => 2,
                        _ => 3,
                    };
                    let known = unclosed[kind].filter(|&(from, line)| {
                        from <= inside
                            && inside <= line
                            && !bytes[from..inside].contains(&b'\\')
                            && code
                                .get(code.partition_point(|code| code.range.start < from))
                                .is_none_or(|code| code.range.start >= inside)
                    });
                    let mut closed = None;
                    if let Some((_, line)) = known {
                        unclosed[kind] = Some((inside, line));
                    } else {
                        let mut cursor = inside;
                        let mut code_at = next_code;
                        while cursor < bytes.len() && !matches!(bytes[cursor], b'\n' | b'\r') {
                            if let Some(end) = skip_code(cursor, &mut code_at) {
                                cursor = end;
                                continue;
                            }
                            // An apostrophe inside a word (`‘abc’def’`) closes nothing.
                            if bytes[cursor..].starts_with(close)
                                && (kind != 1
                                    || crate::composer::secret_like::curly_quote_at(bytes, cursor))
                            {
                                closed = Some(cursor);
                                break;
                            }
                            let escape = bytes[cursor] == b'\\'
                                && close != b"'"
                                && !matches!(bytes.get(cursor + 1), Some(b'\n' | b'\r'));
                            cursor += if escape { 2 } else { 1 };
                        }
                        if closed.is_none() {
                            unclosed[kind] = Some((inside, cursor));
                        }
                    }
                    match closed {
                        Some(closing) => {
                            words.quotes.push((at, inside, closing));
                            at = closing + close.len();
                        }
                        None => {
                            words.stops.push(at..inside);
                            at = inside;
                        }
                    }
                }
                _ => {
                    word.get_or_insert(at);
                    at += 1;
                }
            }
        }
        words.close(&mut word, bytes.len());
        words.unescape_single_quotes(bytes);
        words.nest_quotes();
        words
    }

    /// `piece` clipped to the invariant, or `None` when nothing of it is left. Each step only
    /// shrinks it, and a cut may expose another quote, so the steps repeat until nothing changes.
    /// The other pieces of a value whose mask `piece` was clipped to `kept` at a hard boundary
    /// inside its own shell word, when `piece` covers that whole value: a quote's inside (also a
    /// quote the detector read inside another, `sh -c 'API_KEY="abc123;secret456" ./deploy'`) or
    /// a whole word. The value is split at every `;`, `&`, `|`, `<`, `>` and line end (with the
    /// backslash escaping one) and at its own quote marks, and each piece is clipped. So
    /// `'abc123↵xyz456'` draws `'••••••••↵••••••••'`, `"a;b c"` draws `"••••••••;••••••••"`,
    /// `abc\;xyz456` draws `••••••••\;••••••••` and `abc123'xyz;secret456'` draws
    /// `••••••••'••••••••;••••••••'`. A value that starts partway into a word (a link's query in
    /// `sh -c 'curl …?code=val123;./deploy'`) ends at the boundary.
    fn quoted_parts(
        &self,
        bytes: &[u8],
        piece: Range<usize>,
        kept: Range<usize>,
    ) -> Vec<Range<usize>> {
        let quoted = piece.start > 0
            && matches!(bytes[piece.start - 1], b'"' | b'\'')
            && bytes.get(piece.end) == Some(&bytes[piece.start - 1]);
        let quote = self
            .quote_around(kept.start)
            .filter(|&(_, inside, closing)| inside <= kept.start && kept.end <= closing)
            .map(|(_, inside, closing)| inside..closing);
        let word = self
            .words
            .get(self.words.partition_point(|word| word.end <= kept.start))
            .filter(|word| word.start <= kept.start)
            .cloned();
        let region = if quoted {
            piece.clone()
        } else if let Some(quote) = quote {
            // Only a value that is the whole quote.
            if piece.start > quote.start || piece.end < quote.end {
                return Vec::new();
            }
            quote
        } else if let Some(word) = word {
            // An unquoted value, in its word (`API_KEY=abc123'xyz;secret456'`, `abc\;xyz456`).
            piece.start.max(word.start)..piece.end.min(word.end)
        } else {
            return Vec::new();
        };
        if region.start > kept.start || kept.end > region.end {
            return Vec::new();
        }
        // Looked up around the region only, so a script with many quoted values reads each quote
        // once per mask near it: the quotes opening inside it, and those around its start (which
        // enclose the last quote opening before it).
        let first = self
            .quotes
            .partition_point(|(open, _, _)| *open < region.start);
        let past = self
            .quotes
            .partition_point(|(open, _, _)| *open < region.end);
        let mut marks: Vec<usize> = self.quotes[first..past]
            .iter()
            .flat_map(|&(open, _, closing)| [open, closing])
            .filter(|at| region.contains(at))
            .collect();
        let mut outer = first.checked_sub(1);
        while let Some(current) = outer {
            let closing = self.quotes[current].2;
            if region.contains(&closing) {
                marks.push(closing);
            }
            outer = self.quote_parents.get(current).copied().flatten();
        }
        let boundary = |at: usize| {
            is_operator(bytes[at])
                || (bytes[at] == b'\\' && bytes.get(at + 1).is_some_and(|next| is_operator(*next)))
                || marks.contains(&at)
        };
        let mut parts = Vec::new();
        let piece_of = |start: usize, at: usize, parts: &mut Vec<Range<usize>>| {
            if start < at && !(start < kept.end && kept.start < at) {
                parts.extend(
                    self.clip(start..at)
                        .filter(|part| part.end <= kept.start || part.start >= kept.end),
                );
            }
        };
        let mut start = region.start;
        let mut at = region.start;
        while at < region.end {
            // A command substitution is cut out whole: it runs, so none of it is the value's.
            if let Ok(sub) = self.subs.binary_search_by_key(&at, |sub| sub.start) {
                piece_of(start, at, &mut parts);
                at = self.subs[sub].end.max(at + 1);
                start = at;
                continue;
            }
            if boundary(at) {
                piece_of(start, at, &mut parts);
                start = at + 1;
            }
            at += 1;
        }
        piece_of(start, region.end, &mut parts);
        parts
    }

    /// `piece` without the command substitutions it meets (`Run`): one whose opening mark it
    /// covers is cut out whole, since it runs, and of one it starts inside only the closing mark.
    /// The literal pieces left stay masks (`abc123$(date)xyz456` → `••••••••$(date)••••••••`).
    fn cut_runs(&self, bytes: &[u8], piece: Range<usize>) -> Vec<Range<usize>> {
        let mut cuts: Vec<Range<usize>> = Vec::new();
        let first = self.runs.partition_point(|run| run.open.end <= piece.start);
        for run in self.runs[first..]
            .iter()
            .take_while(|run| run.open.start < piece.end)
        {
            let end = run.close.as_ref().map_or(run.open.end, |close| close.end);
            cuts.push(run.open.start..end);
        }
        let first = self.closes.partition_point(|index| {
            self.runs[*index]
                .close
                .as_ref()
                .is_some_and(|close| close.end <= piece.start)
        });
        for index in &self.closes[first..] {
            let run = &self.runs[*index];
            let Some(close) = &run.close else { continue };
            if close.start >= piece.end {
                break;
            }
            if run.open.start < piece.start {
                cuts.push(close.clone());
            }
        }
        if cuts.is_empty() {
            return vec![piece];
        }
        cuts.sort_unstable_by_key(|cut| cut.start);
        let mut parts = Vec::new();
        let mut start = piece.start;
        for cut in cuts {
            if cut.start > start {
                parts.push(start..cut.start.min(piece.end));
            }
            start = start.max(cut.end);
        }
        if start < piece.end {
            parts.push(start..piece.end);
        }
        // A cut piece is the literal text alone, without the quote marks and backslashes at its
        // edges (`\"abc123\$(…)` → `abc123`).
        let edge = |b: &u8| b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b'\\');
        parts
            .into_iter()
            .filter_map(|part| {
                let slice = &bytes[part.clone()];
                let start = slice.iter().position(|b| !edge(b))?;
                let end = slice.iter().rposition(|b| !edge(b))? + 1;
                Some(part.start + start..part.start + end)
            })
            .collect()
    }

    fn clip(&self, piece: Range<usize>) -> Option<Range<usize>> {
        let (mut start, mut end) = (piece.start, piece.end);
        loop {
            let before = (start, end);
            // The quote around the start closes before the end: the mask ends inside it.
            if let Some((_, _, closing)) = self.quote_around(start) {
                if closing >= start && closing < end {
                    end = closing;
                }
            }
            // A quote opening inside that closes after the end: the mask ends before it, or,
            // when it opens at the start, starts inside it. Quotes may nest, so the outermost.
            let mut index = self
                .quotes
                .partition_point(|(open, _, _)| *open < end)
                .checked_sub(1);
            let mut outer = None;
            while let Some(current) = index {
                let quote = self.quotes[current];
                if quote.0 < start {
                    break;
                }
                if quote.2 >= end {
                    outer = Some(quote);
                }
                index = self.quote_parents[current];
            }
            if let Some((open, inside, closing)) = outer {
                if open >= start && closing >= end {
                    if open > start {
                        end = open;
                    } else {
                        start = inside;
                    }
                }
            }
            // What a mask never covers: it starts after one at its start and ends before the next.
            // A mask starting at a command substitution's mark is the substitution's, which
            // runs: it is dropped, never moved inside (`?code=$(./deploy)`).
            let mut stop = self.stops.partition_point(|stop| stop.end <= start);
            while let Some(covered) = self.stops.get(stop).filter(|stop| stop.start <= start) {
                let open = self.opens.partition_point(|open| *open < covered.start);
                if self
                    .opens
                    .get(open)
                    .is_some_and(|open| *open >= start.min(covered.start) && *open < covered.end)
                {
                    return None;
                }
                start = start.max(covered.end);
                stop += 1;
            }
            if let Some(covered) = self.stops.get(stop) {
                end = end.min(covered.start);
            }
            // An escape pair (`\"`) is one character: a mask never ends between its two bytes.
            if end > start && self.escaped.binary_search(&end).is_ok() {
                end -= 1;
            }
            // The word holding the start; a mask starting between words is no word's.
            let word = self
                .words
                .get(self.words.partition_point(|word| word.end <= start))
                .filter(|word| word.start <= start)?;
            end = end.min(word.end);
            if start >= end {
                return None;
            }
            if (start, end) == before {
                return Some(start..end);
            }
        }
    }
}

/// The labels of references and definitions, masked by identifier: when a mask touches any label
/// of an identifier (a reference's `[abc123]`, `][abc123]` or a definition's `[abc123]:`), every
/// label of that identifier is masked whole with that identifier's own mask (`Reference(group)`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: masking a reference's label broke its link (its definition no longer matched); copying the masks onto same-text definitions then missed `[ABC123]:` (identifiers match without case), left `[docs][abc123]` unmasked and broken, and made two masked identifiers draw alike so both links opened the first target (desktop reviews). Masking every label of an identifier the same way, and each identifier differently, keeps every reference resolving to its own definition.
fn reference_groups(
    text: &str,
    labels: &[(String, Range<usize>)],
    spans: Vec<MaskSpan>,
) -> Vec<MaskSpan> {
    if labels.is_empty() || spans.is_empty() {
        return spans;
    }
    let touched = |range: &Range<usize>| {
        let first = spans.partition_point(|span| span.end <= range.start);
        spans
            .get(first)
            .is_some_and(|span| span.start < range.end.max(range.start + 1))
    };
    let mut order: Vec<&str> = Vec::new();
    let mut members: std::collections::HashMap<&str, Vec<Range<usize>>> =
        std::collections::HashMap::new();
    for (identifier, range) in labels {
        let list = members.entry(identifier.as_str()).or_default();
        if list.is_empty() {
            order.push(identifier.as_str());
        }
        list.push(range.clone());
    }
    let mut covers: Vec<(Range<usize>, u32)> = Vec::new();
    let mut group: u32 = 0;
    for identifier in order {
        let ranges = &members[identifier];
        if ranges.iter().any(touched) {
            covers.extend(
                ranges
                    .iter()
                    .filter(|range| !range.is_empty() && range.end <= text.len())
                    .map(|range| (range.clone(), group)),
            );
            group = group.saturating_add(1);
        }
    }
    if covers.is_empty() {
        return spans;
    }
    covers.sort_by_key(|(range, _)| range.start);
    let inside = |span: &MaskSpan| {
        let after = covers.partition_point(|(range, _)| range.start <= span.start);
        after > 0 && span.end <= covers[after - 1].0.end
    };
    let mut spans: Vec<MaskSpan> = spans.into_iter().filter(|span| !inside(span)).collect();
    spans.extend(covers.into_iter().map(|(range, group)| MaskSpan {
        start: range.start,
        end: range.end,
        keep: 0,
        kind: MaskKind::Reference(group),
    }));
    merge(spans)
}

/// What to mask in a chat box draft: read as Markdown (each mask in code clipped to one shell word), and read as the chat box draws it, each
/// pill as its label joined to the text around it, for tokens (keys, emails, IPs). `pills` holds each pill's source range and its
/// written label's range, in order and apart.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: a pill whose address is no Markdown link (a path with spaces, `[alice](/Users/me/My Project/main.rs)@example.com`) still draws its label next to the text after it, so the Markdown reading alone left the address readable (desktop review).
pub fn draft_spans(text: &str, pills: &[(Range<usize>, Range<usize>)]) -> Vec<MaskSpan> {
    if pills.is_empty() {
        return markdown_spans(text);
    }
    // Each pill's address made link-shaped for the parser, at the same length: a path with spaces
    // (`[abc123](/Users/me/My Project/main.rs)`) is still a link to the chat box, so its label
    // joins the text around it (`API_KEY=[abc123](…)`).
    let mut linked = text.as_bytes().to_vec();
    for (pill, label) in pills {
        if text.as_bytes().get(label.end..label.end + 2) == Some(b"](") && pill.end > label.end + 2
        {
            for byte in &mut linked[label.end + 2..pill.end - 1] {
                if byte.is_ascii_whitespace() || matches!(byte, b'<' | b'>') {
                    *byte = b'_';
                }
            }
        }
    }
    let Read {
        mut spans,
        boundaries,
        code,
        labels,
    } = match String::from_utf8(linked) {
        Ok(linked) => read_markdown(&linked),
        Err(_) => read_markdown(text),
    };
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
            lay_over(&drawn, &at, span, &mut spans, &boundaries);
        }
    }
    let spans = shell_words(text, &code, merge(spans));
    reference_groups(text, &labels, spans)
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
    /// Each reference's label or identifier and each definition's label, inside its brackets,
    /// with the identifier it matches by.
    labels: Vec<(String, Range<usize>)>,
    /// Each explicit link's address (`<https://…>`), inside its brackets.
    autolinks: Vec<Range<usize>>,
    /// Each code span's or block's content in the source.
    code: Vec<Code>,
    /// The label of each run-command link written as plain text (`[curl …](ghostex-run:…)`):
    /// what Run in terminal executes, read as runnable code like a code span.
    run_labels: Vec<Code>,
    /// Each link's source.
    links: Vec<Range<usize>>,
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
            labels: Vec::new(),
            autolinks: Vec::new(),
            code: Vec::new(),
            run_labels: Vec::new(),
            links: Vec::new(),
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
                self.code(&code.value, range, run, run, true, true);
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
                // A shell, untagged or plain-text fence is text a shell may run.
                let language = code.lang.as_deref().unwrap_or("").to_ascii_lowercase();
                let runnable = crate::transcript::run_command::is_shell_language(&language)
                    || matches!(language.as_str(), "" | "text" | "txt" | "plain");
                self.code(&code.value, range, opening, 0, false, runnable);
                self.block = true;
            }
            Node::Break(_) => {
                self.gap_to(range.start);
                self.push_text(b"\n", &[range.clone()]);
                self.last_end = range.end;
            }
            Node::LinkReference(reference) => {
                self.links.push(range.clone());
                self.children(node);
                let end = label_end(&reference.children, range.start).max(range.start + 1);
                let label = if reference.reference_kind == ReferenceKind::Full {
                    // `][identifier]` after the label.
                    let bytes = self.source.as_bytes();
                    bytes[end.min(range.end)..range.end]
                        .iter()
                        .position(|b| *b == b']')
                        .map(|at| end + at)
                        .filter(|close| {
                            bytes.get(close + 1) == Some(&b'[') && close + 2 < range.end
                        })
                        .map(|close| close + 2..range.end - 1)
                } else {
                    Some(range.start + 1..end)
                };
                if let Some(label) = label {
                    self.labels.push((reference.identifier.clone(), label));
                }
            }
            Node::Definition(definition) => {
                self.block = true;
                // The label: from the first `[` to the `]:` that ends it.
                let source = &self.source[range.clone()];
                if let (Some(open), Some(close)) = (source.find('['), source.find("]:")) {
                    if open < close {
                        self.labels.push((
                            definition.identifier.clone(),
                            range.start + open + 1..range.start + close,
                        ));
                    }
                }
            }
            // Not drawn as text: read on their own source (`markdown_spans`).
            Node::ImageReference(image) => {
                // `![alt][identifier]`, `![alt][]`, `![alt]`: the label its definition matches.
                let label = match image.reference_kind {
                    ReferenceKind::Full => self.source[range.clone()]
                        .rfind('[')
                        .map(|open| range.start + open + 1..range.end - 1),
                    ReferenceKind::Collapsed => Some(range.start + 2..range.end.saturating_sub(3)),
                    ReferenceKind::Shortcut => Some(range.start + 2..range.end - 1),
                };
                if let Some(label) = label.filter(|label| label.start <= label.end) {
                    self.labels.push((image.identifier.clone(), label));
                }
            }
            Node::Image(_) | Node::FootnoteReference(_) => {}
            Node::Link(link) => {
                self.links.push(range.clone());
                let children = node.children().map(Vec::as_slice).unwrap_or_default();
                let label = children
                    .first()
                    .and_then(Node::position)
                    .zip(children.last().and_then(Node::position))
                    .map(|(first, last)| first.start.offset..last.end.offset);
                if let Some(label) = label.filter(|label| label.start < label.end) {
                    use crate::transcript::run_command::{
                        RUN_COMMAND_HREF_PREFIX, SHAPE_COMMAND_HREF_PREFIX,
                    };
                    if (link.url.starts_with(RUN_COMMAND_HREF_PREFIX)
                        || link.url.starts_with(SHAPE_COMMAND_HREF_PREFIX))
                        && !children.iter().any(holds_inline_code)
                    {
                        self.run_labels.push(Code {
                            range: label,
                            inline: false,
                            runnable: true,
                        });
                    }
                }
                if self.source.as_bytes()[range.start] == b'<' && range.len() >= 2 {
                    self.autolinks.push(range.start + 1..range.end - 1);
                }
                self.children(node)
            }
            Node::Emphasis(_) | Node::Strong(_) | Node::Delete(_) => self.children(node),
            _ => {
                self.block = true;
                self.children(node);
                self.block = true;
            }
        }
    }

    /// Where code spans and blocks start and end, and where links end (and a run link starts),
    /// in order.
    ///
    /// CDXC:ScreenshotMode 2026-12-19 WHY: a value cut at a link's start drew the link's label as written right after it (`Password: abc123[def456](https://…)xyz` drew `def456`, which main hid; CodeRabbit review of #1771). A value runs on into a link's label as drawn, and still ends at the link's end and at code; a run link's label is a command, so the value never runs into it.
    fn boundaries(&self) -> Vec<usize> {
        let mut run_labels: Vec<usize> = self
            .run_labels
            .iter()
            .map(|label| label.range.start)
            .collect();
        run_labels.sort_unstable();
        let mut at: Vec<usize> = self
            .code
            .iter()
            .flat_map(|code| [code.range.start, code.range.end])
            .collect();
        for link in &self.links {
            let label = run_labels.partition_point(|start| *start <= link.start);
            if run_labels.get(label).is_some_and(|start| *start < link.end) {
                at.push(link.start);
            }
            at.push(link.end);
        }
        at.sort_unstable();
        at.dedup();
        at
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
    fn code(
        &mut self,
        value: &str,
        range: Range<usize>,
        opening: usize,
        closing: usize,
        inline: bool,
        runnable: bool,
    ) {
        self.gap_to(range.start);
        self.items.push(Item::Gap(Gap::CodeOpen));
        self.inline_structure = true;
        let content_start = (range.start + opening).min(range.end);
        let content = content_start..range.end.saturating_sub(closing).max(content_start);
        self.code.push(Code {
            range: content.clone(),
            inline,
            runnable,
        });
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

    /// The drawn text read one way, with the source of each byte and, read with code marked,
    /// where runnable code sits in it (between its markers).
    fn reading(&self, reading: Reading) -> (String, Vec<Range<usize>>, Vec<Range<usize>>) {
        let mut text = Vec::with_capacity(self.bytes.len());
        let mut at = Vec::with_capacity(self.bytes.len());
        let mut runnable = Vec::new();
        let mut code = 0;
        let mut opened = 0;
        for item in &self.items {
            if matches!(reading, Reading::Values) {
                match item {
                    Item::Gap(Gap::CodeOpen) => opened = text.len() + 1,
                    Item::Gap(Gap::CodeClose) => {
                        if self.code.get(code).is_some_and(|code| code.runnable) {
                            runnable.push(opened..text.len());
                        }
                        code += 1;
                    }
                    _ => {}
                }
            }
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
        (String::from_utf8(text).unwrap_or_default(), at, runnable)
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

/// Whether `start..end` of `drawn` is the whole content of a quote (`"…"`, `'…'`, `“…”`).
fn quoted(drawn: &[u8], start: usize, end: usize) -> bool {
    if start == 0 || end <= start {
        return false;
    }
    let before = &drawn[..start];
    let after = &drawn[end..];
    (before.ends_with(b"\"") && after.starts_with(b"\""))
        || (before.ends_with(b"'") && after.starts_with(b"'"))
        || (before.ends_with("\u{201c}".as_bytes()) && after.starts_with("\u{201d}".as_bytes()))
}

/// A mask found on a reading, laid over the source bytes its drawn bytes come from.
fn lay_over(
    drawn: &str,
    source_at: &[Range<usize>],
    span: MaskSpan,
    spans: &mut Vec<MaskSpan>,
    boundaries: &[usize],
) {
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
    // A value never crosses the boundary of a code span or block or of a link: read with code
    // and links joined, a link's query value ran on past a code span's or link's end
    // (`` `https://a.org/?token=abc123`;next ``, `<https://a.org/?token=abc123>;next`). Tokens
    // split by markup (`` 10.20.`30`.40 ``) are masked whole.
    // A value that is a whole quote's content ends at that quote, so markup inside it
    // (`` Password: "correct `horse` battery staple" ``, a link in it) cuts nothing.
    if span.kind == MaskKind::Value && !quoted(drawn.as_bytes(), span.start, span.end) {
        let crosses = |from: usize, to: usize| {
            let first = boundaries.partition_point(|at| *at < from);
            boundaries.get(first).is_some_and(|at| *at <= to)
        };
        if let Some(cut) = pieces
            .windows(2)
            .position(|pair| crosses(pair[0].1, pair[1].0))
        {
            pieces.truncate(cut + 1);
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
    // A private key or a saved value keeps its kind: it matches exact text, and the word rule
    // (`shell_words`) does not cut it.
    let kind = match span.kind {
        MaskKind::PrivateKey | MaskKind::Known | MaskKind::HomeFolder => span.kind,
        _ => MaskKind::Value,
    };
    for (start, end, _) in pieces {
        spans.push(MaskSpan {
            start,
            end,
            keep: 0,
            kind,
        });
    }
}
