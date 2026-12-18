//! Runnable text read as bash reads it: shell words made of parts (unquoted, quoted, escaped,
//! command substitutions, parameters), the commands they belong to, and the substitutions, quotes
//! and shell bodies (`sh -c '…'`, `eval '…'`, `ssh host '…'`) inside them.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY: twelve review rounds kept finding a place where one reader found the end of a substitution, a quote or a shell word differently from bash (a `)` inside quotes within `$(…)` closing it, backticks in double quotes spanning a line, a remote command after `ssh host`, a literal after a substitution), and each fix to one reader opened the next case in another (thirteenth review). So every reader of runnable text (the value reader, rule 0's clip and cut, the link reader) takes its words, quotes and substitutions from this one tokenizer, which follows bash: `$(…)` ends at its matching `)` with quotes, escapes and comments inside read, a backtick ends at the next unescaped backtick whatever lies between (also across lines), a word is the whole run of quoted, unquoted and substitution parts up to an unquoted blank or operator. Nothing here recurses on input length: substitutions are an explicit stack, and only shell bodies, a bounded few levels deep, are read again. Checked against bash itself (`bash -x`) on every runnable sweep input.
//! SEE-ALSO: markup.rs (`Words::shell`, rule 0), detect.rs (`shell_values`, `shell_link_values`).

use std::ops::Range;

/// What a part of a shell word is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// Unquoted literal text.
    Plain,
    /// The inside of a single quote (also `$'…'`).
    Single,
    /// Literal text inside a double quote.
    Double,
    /// A backslash and the byte it escapes (one character of literal text).
    Escape,
    /// A quote mark (`'`, `"`, the `$'` or `$"` opening one).
    Mark,
    /// A command substitution, marks included (`$(…)`, `` `…` ``): index into `Shell::subs`.
    Sub(usize),
    /// A parameter (`$NAME`, `${…}`, `$1`, `$?`).
    Param,
    /// A backslash before a line end: the shell joins the lines.
    Continuation,
}

#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) range: Range<usize>,
    pub(crate) kind: Kind,
}

#[derive(Clone, Debug)]
pub(crate) struct Word {
    pub(crate) range: Range<usize>,
    /// Its parts, as indexes into `Shell::parts`.
    pub(crate) parts: Range<usize>,
    pub(crate) level: usize,
    /// The simple command it belongs to (counted across the whole reading).
    pub(crate) command: usize,
    /// A redirection's target (`> file`) or file descriptor (`2>`): no argument of its command.
    pub(crate) redirect: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Sub {
    /// `$(` or the opening backtick.
    pub(crate) open: Range<usize>,
    /// `)` or the closing backtick; `None` when it never closes.
    pub(crate) close: Option<Range<usize>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Level {
    /// Read again from a quoted word that may hold a command (a double quote with escaped
    /// substitutions, a single-quoted word holding a space): its substitutions run, its own words
    /// are data.
    pub(crate) data: bool,
    /// A shell body (`sh -c '…'`, `eval '…'`, `ssh host '…'`): the inner shell's own reading.
    /// This and the next two fields give the reading's shape, which is what is compared with
    /// bash's own trace of the same text when the tokenizer is checked.
    #[allow(dead_code)]
    pub(crate) body: bool,
    /// A body `eval` runs in this shell.
    #[allow(dead_code)]
    pub(crate) eval: bool,
    /// The level of the word (or command) it was read from.
    #[allow(dead_code)]
    pub(crate) parent: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Quote {
    pub(crate) open: usize,
    pub(crate) inside: usize,
    pub(crate) closing: usize,
    pub(crate) level: usize,
}

/// A reading of runnable text. Every range is in the text that was read, also for what was read
/// again from a shell body with its escapes removed.
#[derive(Default, Debug)]
pub(crate) struct Shell {
    /// Every word at every level, in order of start.
    pub(crate) words: Vec<Word>,
    pub(crate) parts: Vec<Part>,
    /// Every command substitution, in order of its opening mark.
    pub(crate) subs: Vec<Sub>,
    /// Every closed quote, in order of its opening mark.
    pub(crate) quotes: Vec<Quote>,
    /// Every quote mark that never closes.
    pub(crate) unclosed: Vec<usize>,
    pub(crate) levels: Vec<Level>,
    /// Each word's closest enclosing word (`words` index).
    parents: Vec<Option<usize>>,
    /// Each shell body's quote marks (`sh -c '…'`): what the inner shell reads is between them.
    pub(crate) bodies: Vec<Range<usize>>,
    /// What each shell body was read from: its words, first to last.
    pub(crate) body_regions: Vec<Range<usize>>,
    /// Each word handed to a shell body (read again inside it), as (range, level).
    pub(crate) handed: Vec<(Range<usize>, usize)>,
    /// Each `#` comment to its line's end, with its level.
    pub(crate) comments: Vec<(Range<usize>, usize)>,
    commands: usize,
    /// How many readings again the one in progress is inside.
    depth: usize,
}

/// How many times a shell body is read again inside another.
const BODY_DEPTH: usize = 4;
/// How many substitutions and quotes may be open inside each other; deeper marks are text.
const STACK_DEPTH: usize = 256;

enum Frame {
    Cmd {
        level: usize,
        sub: Option<usize>,
        /// A backtick substitution's closing backtick, found first as bash finds it.
        tick: Option<usize>,
        parens: u32,
        word: Option<Building>,
        redirect_next: bool,
        /// The simple command its words belong to now.
        command: usize,
        /// Where its `$(` is in the bytes read, for a substitution.
        opened: usize,
    },
    Double {
        open: usize,
    },
    Brace {
        start: usize,
        depth: u32,
    },
}

struct Building {
    parts: Vec<Part>,
    redirect: bool,
    command: usize,
}

/// Bytes read with where each came from in the text (`map[i]` for byte `i`, one past the end for
/// the end).
struct Source<'a> {
    bytes: &'a [u8],
    map: &'a [usize],
    /// The text every range refers to.
    text: &'a [u8],
}

impl Source<'_> {
    fn range(&self, range: Range<usize>) -> Range<usize> {
        if range.start >= range.end {
            let at = self.map[range.start.min(self.map.len() - 1)];
            return at..at;
        }
        self.map[range.start]..self.map[range.end - 1] + 1
    }
}

impl Shell {
    /// `range` of `bytes` read as bash reads a script.
    pub(crate) fn new(bytes: &[u8], range: Range<usize>) -> Self {
        let mut shell = Shell::default();
        let map: Vec<usize> = (range.start..=range.end).collect();
        let source = Source {
            bytes: &bytes[range.clone()],
            map: &map,
            text: bytes,
        };
        shell.read(
            &source,
            Level {
                data: false,
                body: false,
                eval: false,
                parent: None,
            },
            0,
        );
        shell.words.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then(b.range.end.cmp(&a.range.end))
        });
        let mut open: Vec<usize> = Vec::new();
        shell.parents = Vec::with_capacity(shell.words.len());
        for index in 0..shell.words.len() {
            let start = shell.words[index].range.start;
            while open
                .last()
                .is_some_and(|last| shell.words[*last].range.end <= start)
            {
                open.pop();
            }
            shell.parents.push(open.last().copied());
            open.push(index);
        }
        shell.subs.sort_by_key(|sub| sub.open.start);
        shell.quotes.sort_by_key(|quote| quote.open);
        shell.unclosed.sort_unstable();
        shell.bodies.sort_by_key(|body| body.start);
        shell.body_regions.sort_by_key(|body| body.start);
        shell.handed.sort_by_key(|(range, _)| range.start);
        shell
    }

    /// The deepest word (not a data reading's own) holding byte `at`.
    pub(crate) fn word_at(&self, at: usize) -> Option<&Word> {
        let mut index = self
            .words
            .partition_point(|word| word.range.start <= at)
            .checked_sub(1);
        while let Some(current) = index {
            let word = &self.words[current];
            if at < word.range.end && !self.levels[word.level].data {
                return Some(word);
            }
            index = self.parents[current];
        }
        None
    }

    /// Whether `word` was handed to a shell body, which reads it again as words of its own.
    pub(crate) fn handed(&self, word: &Word) -> bool {
        let first = self
            .handed
            .partition_point(|(range, _)| range.start < word.range.start);
        self.handed[first..]
            .iter()
            .take_while(|(range, _)| range.start == word.range.start)
            .any(|(range, level)| *range == word.range && *level == word.level)
    }

    /// The parts of `word`.
    pub(crate) fn parts_of(&self, word: &Word) -> &[Part] {
        &self.parts[word.parts.clone()]
    }

    /// The words of `word`'s command after it, in order (redirections' targets left out).
    pub(crate) fn next_word(&self, word: &Word) -> Option<&Word> {
        let at = self
            .words
            .partition_point(|other| other.range.start < word.range.end);
        self.words[at..]
            .iter()
            .filter(|other| other.level == word.level)
            .take(64)
            .find(|other| !other.redirect)
            .filter(|other| other.command == word.command)
    }

    fn read(&mut self, source: &Source, level: Level, depth: usize) {
        let outer_depth = std::mem::replace(&mut self.depth, depth);
        let first_level = self.levels.len();
        let first_word = self.words.len();
        self.levels.push(level);
        // A double quote or `$(` that never closes is text, as an unclosed single quote is (bash
        // rejects all of them): found at the end, it is read again as text, a few times at most.
        let lengths = self.lengths();
        let mut text: Vec<usize> = Vec::new();
        for attempt in 0..=8 {
            let open = self.scan(source, first_level, &text);
            if open.is_empty() || attempt == 8 {
                break;
            }
            self.truncate(lengths);
            // The innermost first (`"$(…` keeps its double quote when only `$(` is unclosed);
            // after a few rounds, all of them.
            if attempt < 5 {
                text.extend(open.first().copied());
            } else {
                text.extend(open);
            }
            text.sort_unstable();
            text.dedup();
        }
        let last_level = self.levels.len();
        if depth < BODY_DEPTH {
            self.bodies_of(source, first_word, first_level..last_level, depth);
        }
        self.depth = outer_depth;
    }

    fn lengths(&self) -> [usize; 10] {
        [
            self.words.len(),
            self.parts.len(),
            self.subs.len(),
            self.quotes.len(),
            self.unclosed.len(),
            self.levels.len(),
            self.comments.len(),
            self.bodies.len(),
            self.body_regions.len(),
            self.handed.len(),
        ]
    }

    fn truncate(&mut self, lengths: [usize; 10]) {
        self.words.truncate(lengths[0]);
        self.parts.truncate(lengths[1]);
        self.subs.truncate(lengths[2]);
        self.quotes.truncate(lengths[3]);
        self.unclosed.truncate(lengths[4]);
        self.levels.truncate(lengths[5]);
        self.comments.truncate(lengths[6]);
        self.bodies.truncate(lengths[7]);
        self.body_regions.truncate(lengths[8]);
        self.handed.truncate(lengths[9]);
    }

    /// One pass over the bytes of a reading, with the bytes in `text` (sorted) read as text.
    /// Returns where a double quote or `$(` opened that never closed.
    fn scan(&mut self, source: &Source, first_level: usize, text: &[usize]) -> Vec<usize> {
        let bytes = source.bytes;
        let n = bytes.len();
        let command = self.fresh_command();
        let mut stack: Vec<Frame> = vec![Frame::Cmd {
            level: first_level,
            sub: None,
            tick: None,
            parens: 0,
            word: None,
            redirect_next: false,
            command,
            opened: usize::MAX,
        }];
        // The closing backtick of every open backtick substitution, innermost last.
        let mut ticks: Vec<usize> = Vec::new();
        let mut at = 0;
        while at < n {
            if ticks.last() == Some(&at) {
                // The backtick closing the innermost one: everything opened inside it ends here.
                ticks.pop();
                loop {
                    match stack.pop() {
                        Some(Frame::Cmd {
                            level,
                            sub: Some(sub),
                            tick: Some(_),
                            word,
                            ..
                        }) => {
                            self.end_word(source, word, level);
                            self.subs[sub].close = Some(source.range(at..at + 1));
                            break;
                        }
                        Some(frame) => self.abandon(source, frame),
                        None => break,
                    }
                }
                at += 1;
                continue;
            }
            let limit = ticks.last().copied().unwrap_or(n);
            let byte = bytes[at];
            let next = bytes.get(at + 1).copied().filter(|_| at + 1 < limit);
            // A mark that never closed, read as text.
            if text.binary_search(&at).is_ok() {
                let len = if byte == b'$' { 2 } else { 1 }.min(limit - at);
                let kind = if matches!(stack.last(), Some(Frame::Double { .. })) {
                    Kind::Double
                } else {
                    Kind::Plain
                };
                self.unclosed.push(source.map[at]);
                self.push_part(source, &mut stack, at..at + len, kind);
                at += len;
                continue;
            }
            // Inside backticks bash removes the backslash before `$` first, then reads the
            // command (`` `abc\$(./deploy)` `` runs `./deploy`).
            if byte == b'\\' && next == Some(b'$') && !ticks.is_empty() {
                at += 1;
                continue;
            }
            match stack.last_mut() {
                Some(Frame::Double { open }) => {
                    let open = *open;
                    match byte {
                        b'"' => {
                            stack.pop();
                            self.quotes.push(Quote {
                                open: source.map[open],
                                inside: source.map[open + 1],
                                closing: source.map[at],
                                level: innermost_level(&stack),
                            });
                            self.push_part(source, &mut stack, at..at + 1, Kind::Mark);
                            at += 1;
                        }
                        b'\\' => match next {
                            Some(b'$' | b'`' | b'"' | b'\\') => {
                                self.push_part(source, &mut stack, at..at + 2, Kind::Escape);
                                at += 2;
                            }
                            Some(b'\n') => {
                                self.push_part(source, &mut stack, at..at + 2, Kind::Continuation);
                                at += 2;
                            }
                            _ => {
                                self.push_part(source, &mut stack, at..at + 1, Kind::Double);
                                at += 1;
                            }
                        },
                        b'$' | b'`' => {
                            at = self.dollar(source, &mut stack, &mut ticks, at, limit, true);
                        }
                        _ => {
                            let end = literal_end(bytes, at, limit, b"\"\\$`");
                            self.push_part(source, &mut stack, at..end, Kind::Double);
                            at = end;
                        }
                    }
                    continue;
                }
                Some(Frame::Brace { depth, start }) => {
                    let start = *start;
                    match byte {
                        b'}' if *depth == 0 => {
                            stack.pop();
                            // Attached to the command around it, unless another `${` holds it.
                            self.push_part(source, &mut stack, start..at + 1, Kind::Param);
                            at += 1;
                        }
                        b'}' => {
                            *depth -= 1;
                            at += 1;
                        }
                        b'{' => {
                            *depth += 1;
                            at += 1;
                        }
                        b'\\' => at = (at + 2).min(limit),
                        b'\'' => {
                            at = bytes[at + 1..limit]
                                .iter()
                                .position(|b| *b == b'\'')
                                .map_or(limit, |offset| at + offset + 2);
                        }
                        b'"' if stack.len() < STACK_DEPTH => {
                            stack.push(Frame::Double { open: at });
                            at += 1;
                        }
                        b'$' | b'`' => {
                            at = self.dollar(source, &mut stack, &mut ticks, at, limit, false);
                        }
                        _ => at += 1,
                    }
                    continue;
                }
                _ => {}
            }
            // A command.
            let Some(Frame::Cmd {
                level,
                sub,
                tick,
                parens,
                word,
                redirect_next,
                ..
            }) = stack.last_mut()
            else {
                break;
            };
            let level = *level;
            match byte {
                b' ' | b'\t' => {
                    let word = word.take();
                    self.end_word(source, word, level);
                    at += 1;
                }
                b'\n' | b'\r' | b';' | b'&' | b'|' => {
                    let word = word.take();
                    *redirect_next = false;
                    self.end_word(source, word, level);
                    self.next_command(&mut stack);
                    at += 1;
                }
                b'<' | b'>' => {
                    // A file descriptor glued to it (`2>`) is the redirection's.
                    let mut word = word.take();
                    if let Some(building) = &mut word {
                        let fd = building.parts.len() == 1
                            && building.parts[0].kind == Kind::Plain
                            && source.text[building.parts[0].range.clone()]
                                .iter()
                                .all(u8::is_ascii_digit);
                        if fd {
                            building.redirect = true;
                        }
                    }
                    self.end_word(source, word, level);
                    if next == Some(b'(') && stack.len() < STACK_DEPTH {
                        // Process substitution (`<(…)`): a command of its own.
                        at = self.open_sub(source, &mut stack, at, at + 2, None);
                        continue;
                    }
                    if let Some(Frame::Cmd { redirect_next, .. }) = stack.last_mut() {
                        *redirect_next = true;
                    }
                    at += 1;
                    while at < limit && matches!(bytes[at], b'<' | b'>' | b'&') {
                        at += 1;
                    }
                }
                b'(' => {
                    let word = word.take();
                    self.end_word(source, word, level);
                    if let Some(Frame::Cmd { parens, .. }) = stack.last_mut() {
                        *parens += 1;
                    }
                    self.next_command(&mut stack);
                    at += 1;
                }
                b')' => {
                    let taken = word.take();
                    if *parens > 0 {
                        *parens -= 1;
                        self.end_word(source, taken, level);
                        self.next_command(&mut stack);
                        at += 1;
                    } else if sub.is_some() && tick.is_none() {
                        let sub = sub.unwrap();
                        stack.pop();
                        self.end_word(source, taken, level);
                        self.subs[sub].close = Some(source.range(at..at + 1));
                        at += 1;
                    } else {
                        self.end_word(source, taken, level);
                        self.next_command(&mut stack);
                        at += 1;
                    }
                }
                b'#' if word.is_none() => {
                    let end = bytes[at..limit]
                        .iter()
                        .position(|b| matches!(*b, b'\n' | b'\r'))
                        .map_or(limit, |offset| at + offset);
                    self.comments.push((source.range(at..end), level));
                    at = end;
                }
                b'\\' => match next {
                    Some(b'\n') => {
                        if word.is_some() {
                            self.push_part(source, &mut stack, at..at + 2, Kind::Continuation);
                        }
                        at += 2;
                    }
                    Some(b'\r') if bytes.get(at + 2) == Some(&b'\n') && at + 2 < limit => {
                        if word.is_some() {
                            self.push_part(source, &mut stack, at..at + 3, Kind::Continuation);
                        }
                        at += 3;
                    }
                    Some(_) => {
                        let mut end = at + 2;
                        while end < limit && (bytes[end] & 0xC0) == 0x80 {
                            end += 1;
                        }
                        self.push_part(source, &mut stack, at..end, Kind::Escape);
                        at = end;
                    }
                    None => {
                        self.push_part(source, &mut stack, at..at + 1, Kind::Plain);
                        at += 1;
                    }
                },
                b'\'' => {
                    self.push_part(source, &mut stack, at..at + 1, Kind::Mark);
                    match bytes[at + 1..limit].iter().position(|b| *b == b'\'') {
                        Some(offset) => {
                            let closing = at + 1 + offset;
                            self.push_part(source, &mut stack, at + 1..closing, Kind::Single);
                            self.push_part(source, &mut stack, closing..closing + 1, Kind::Mark);
                            self.quotes.push(Quote {
                                open: source.map[at],
                                inside: source.map[at + 1],
                                closing: source.map[closing],
                                level,
                            });
                            at = closing + 1;
                        }
                        // A quote that never closes is text (bash rejects it): reading goes on.
                        None => {
                            self.unclosed.push(source.map[at]);
                            at += 1;
                        }
                    }
                }
                b'"' => {
                    self.push_part(source, &mut stack, at..at + 1, Kind::Mark);
                    if stack.len() < STACK_DEPTH {
                        stack.push(Frame::Double { open: at });
                    }
                    at += 1;
                }
                b'$' | b'`' => {
                    at = self.dollar(source, &mut stack, &mut ticks, at, limit, false);
                }
                // A name and `[` (a possible array assignment, `name[key]=…`) where a command's
                // assignments go: blanks up to the matching `]` stay in the word.
                b'[' if word
                    .as_ref()
                    .is_some_and(|building| self.assignment_position(source, building.command))
                    && word.as_ref().is_some_and(|building| {
                        let mut name = building
                            .parts
                            .iter()
                            .filter(|part| part.kind != Kind::Continuation);
                        name.clone().all(|part| part.kind == Kind::Plain)
                            && name.next().is_some_and(|first| {
                                let text = &source.text[first.range.clone()];
                                text.first()
                                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                            })
                            && building.parts.iter().all(|part| {
                                part.kind == Kind::Continuation
                                    || source.text[part.range.clone()]
                                        .iter()
                                        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
                            })
                    }) =>
                {
                    let mut depth = 0usize;
                    let mut end = at;
                    while end < limit {
                        match bytes[end] {
                            b'[' => depth += 1,
                            b']' => {
                                depth -= 1;
                                if depth == 0 {
                                    end += 1;
                                    break;
                                }
                            }
                            b'\n' | b'\r' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')'
                            | b'\'' | b'"' | b'`' | b'$' | b'\\' => {
                                end = at + 1;
                                break;
                            }
                            _ => {}
                        }
                        end += 1;
                    }
                    if depth != 0 {
                        end = at + 1;
                    }
                    self.push_part(source, &mut stack, at..end.min(limit), Kind::Plain);
                    at = end.min(limit);
                }
                _ => {
                    let end = literal_end(bytes, at, limit, b" \t\n\r;&|<>()#\\'\"$`[");
                    let end = end.max(at + 1);
                    self.push_part(source, &mut stack, at..end, Kind::Plain);
                    at = end;
                }
            }
        }
        let mut open = Vec::new();
        while let Some(frame) = stack.pop() {
            match &frame {
                // A `$"…"` quote is read from its `$`.
                Frame::Double { open: at } => open.push(if *at > 0 && bytes[*at - 1] == b'$' {
                    *at - 1
                } else {
                    *at
                }),
                Frame::Cmd {
                    sub: Some(_),
                    tick: None,
                    opened,
                    ..
                } => open.push(*opened),
                _ => {}
            }
            self.abandon(source, frame);
        }
        open
    }

    /// A frame left open at the end of its text, or inside a backtick substitution that ended.
    fn abandon(&mut self, source: &Source, frame: Frame) {
        match frame {
            Frame::Cmd { level, word, .. } => self.end_word(source, word, level),
            Frame::Double { open } => self.unclosed.push(source.map[open]),
            Frame::Brace { .. } => {}
        }
    }

    /// `$` or a backtick at `at`: a substitution, a parameter, a `$'…'` quote, or a plain `$`.
    fn dollar(
        &mut self,
        source: &Source,
        stack: &mut Vec<Frame>,
        ticks: &mut Vec<usize>,
        at: usize,
        limit: usize,
        quoted: bool,
    ) -> usize {
        let bytes = source.bytes;
        let literal = if quoted { Kind::Double } else { Kind::Plain };
        if bytes[at] == b'`' {
            // Its end is the next unescaped backtick, whatever lies between (bash).
            let mut cursor = at + 1;
            let mut close = None;
            while cursor < limit {
                match bytes[cursor] {
                    b'\\' => cursor += 2,
                    b'`' => {
                        close = Some(cursor);
                        break;
                    }
                    _ => cursor += 1,
                }
            }
            if stack.len() >= STACK_DEPTH {
                self.push_part(source, stack, at..at + 1, literal);
                return at + 1;
            }
            // An escaped backtick inside is a backtick substitution nested in it: bash removes
            // the backslashes first, then reads the command, so it is read again that way.
            if let Some(close) = close {
                let nested = bytes[at + 1..close].windows(2).any(|pair| pair == b"\\`");
                if nested && self.depth < BODY_DEPTH {
                    let index = self.subs.len();
                    let parent = stack.iter().rev().find_map(|frame| match frame {
                        Frame::Cmd { level, .. } => Some(*level),
                        _ => None,
                    });
                    self.subs.push(Sub {
                        open: source.range(at..at + 1),
                        close: Some(source.range(close..close + 1)),
                    });
                    self.push_part(source, stack, at..at + 1, Kind::Sub(index));
                    let mut inner = Vec::new();
                    let mut map = Vec::new();
                    let mut cursor = at + 1;
                    while cursor < close {
                        if bytes[cursor] == b'\\'
                            && matches!(bytes.get(cursor + 1), Some(b'$' | b'`' | b'\\'))
                        {
                            cursor += 1;
                        }
                        inner.push(bytes[cursor]);
                        map.push(source.map[cursor]);
                        cursor += 1;
                    }
                    map.push(source.map[close]);
                    let inner_source = Source {
                        bytes: &inner,
                        map: &map,
                        text: source.text,
                    };
                    let level = Level {
                        data: false,
                        body: false,
                        eval: false,
                        parent,
                    };
                    let depth = self.depth;
                    self.read(&inner_source, level, depth + 1);
                    return close + 1;
                }
            }
            let Some(close) = close else {
                // Never closed: text, as bash rejects it.
                self.unclosed.push(source.map[at]);
                self.push_part(source, stack, at..at + 1, Kind::Mark);
                return at + 1;
            };
            let next = self.open_sub(source, stack, at, at + 1, Some(close));
            ticks.push(close);
            return next;
        }
        let next = bytes.get(at + 1).copied().filter(|_| at + 1 < limit);
        match next {
            Some(b'(') if stack.len() < STACK_DEPTH => {
                self.open_sub(source, stack, at, at + 2, None)
            }
            Some(b'{') if stack.len() < STACK_DEPTH => {
                stack.push(Frame::Brace {
                    start: at,
                    depth: 0,
                });
                at + 2
            }
            Some(b'\'') if !quoted => {
                // `$'…'`: backslash escapes inside.
                let mut cursor = at + 2;
                while cursor < limit && bytes[cursor] != b'\'' {
                    cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
                }
                self.push_part(source, stack, at..at + 2, Kind::Mark);
                if cursor < limit {
                    self.push_part(source, stack, at + 2..cursor, Kind::Single);
                    self.push_part(source, stack, cursor..cursor + 1, Kind::Mark);
                    self.quotes.push(Quote {
                        open: source.map[at + 1],
                        inside: source.map[at + 2],
                        closing: source.map[cursor],
                        level: innermost_level(stack),
                    });
                    cursor + 1
                } else {
                    self.unclosed.push(source.map[at + 1]);
                    at + 2
                }
            }
            Some(b'"') if !quoted && stack.len() < STACK_DEPTH => {
                self.push_part(source, stack, at..at + 2, Kind::Mark);
                stack.push(Frame::Double { open: at + 1 });
                at + 2
            }
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
                // A line continuation inside the name joins it (`$abc\↵def` is `$abcdef`).
                let mut end = at + 1;
                while end < limit {
                    if bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' {
                        end += 1;
                    } else if bytes[end] == b'\\'
                        && bytes.get(end + 1) == Some(&b'\n')
                        && end + 2 < limit
                        && (bytes[end + 2].is_ascii_alphanumeric() || bytes[end + 2] == b'_')
                    {
                        end += 2;
                    } else {
                        break;
                    }
                }
                self.push_part(source, stack, at..end, Kind::Param);
                end
            }
            // `$[…]`, the old arithmetic expansion.
            Some(b'[') => {
                let end = bytes[at + 2..limit]
                    .iter()
                    .position(|b| *b == b']')
                    .map_or(limit, |offset| at + 2 + offset + 1);
                self.push_part(source, stack, at..end, Kind::Param);
                end
            }
            Some(b'0'..=b'9' | b'@' | b'*' | b'#' | b'?' | b'$' | b'!' | b'-') => {
                self.push_part(source, stack, at..at + 2, Kind::Param);
                at + 2
            }
            _ => {
                self.push_part(source, stack, at..at + 1, literal);
                at + 1
            }
        }
    }

    /// A command substitution whose opening mark is `at..inside`: a part of the word around it,
    /// and a new command frame.
    fn open_sub(
        &mut self,
        source: &Source,
        stack: &mut Vec<Frame>,
        at: usize,
        inside: usize,
        tick: Option<usize>,
    ) -> usize {
        let index = self.subs.len();
        let level = self.levels.len();
        let parent = stack.iter().rev().find_map(|frame| match frame {
            Frame::Cmd { level, .. } => Some(*level),
            _ => None,
        });
        self.levels.push(Level {
            data: false,
            body: false,
            eval: false,
            parent,
        });
        self.subs.push(Sub {
            open: source.range(at..inside),
            close: None,
        });
        self.push_part(source, stack, at..inside, Kind::Sub(index));
        let command = self.fresh_command();
        stack.push(Frame::Cmd {
            level,
            sub: Some(index),
            tick,
            parens: 0,
            word: None,
            redirect_next: false,
            command,
            opened: at,
        });
        inside
    }

    /// Whether every word of `command` read so far is an assignment (`NAME=…`).
    fn assignment_position(&self, source: &Source, command: usize) -> bool {
        self.words
            .iter()
            .rev()
            .take_while(|word| word.command == command)
            .take(64)
            .all(|word| {
                self.parts_of(word).first().is_some_and(|part| {
                    part.kind == Kind::Plain && {
                        let text = &source.text[part.range.clone()];
                        text.iter().position(|b| *b == b'=').is_some_and(|eq| {
                            eq > 0
                                && !text[0].is_ascii_digit()
                                && text[..eq]
                                    .iter()
                                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
                        })
                    }
                })
            })
    }

    fn fresh_command(&mut self) -> usize {
        self.commands += 1;
        self.commands
    }

    /// The innermost command ends: what follows belongs to a new one.
    fn next_command(&mut self, stack: &mut [Frame]) {
        let fresh = self.fresh_command();
        if let Some(Frame::Cmd { command, .. }) = stack.last_mut() {
            *command = fresh;
        }
    }

    /// Adds a part to the word the innermost command is building.
    fn push_part(&mut self, source: &Source, stack: &mut [Frame], range: Range<usize>, kind: Kind) {
        if range.start >= range.end {
            return;
        }
        // Inside `${…}` the parameter part covers everything.
        let Some(Frame::Cmd {
            word,
            redirect_next,
            command,
            ..
        }) = stack
            .iter_mut()
            .rev()
            .find(|frame| matches!(frame, Frame::Cmd { .. } | Frame::Brace { .. }))
        else {
            return;
        };
        let building = word.get_or_insert_with(|| Building {
            parts: Vec::new(),
            redirect: std::mem::take(redirect_next),
            command: *command,
        });
        // Literal text read from a body may come from places apart in the text (its quote marks
        // were removed): one part per run that is together there.
        let mut runs = Vec::new();
        if matches!(kind, Kind::Plain | Kind::Double | Kind::Single) {
            let mut start = range.start;
            for at in range.start + 1..range.end {
                if source.map[at] != source.map[at - 1] + 1 {
                    runs.push(start..at);
                    start = at;
                }
            }
            runs.push(start..range.end);
        } else {
            runs.push(range);
        }
        for run in runs {
            let range = source.range(run);
            if let Some(last) = building.parts.last_mut() {
                if last.kind == kind
                    && matches!(kind, Kind::Plain | Kind::Double | Kind::Single)
                    && last.range.end == range.start
                {
                    last.range.end = range.end;
                    continue;
                }
            }
            building.parts.push(Part { range, kind });
        }
    }

    fn end_word(&mut self, _source: &Source, word: Option<Building>, level: usize) {
        let Some(building) = word else { return };
        let (Some(first), Some(last)) = (building.parts.first(), building.parts.last()) else {
            return;
        };
        let range = first.range.start..last.range.end;
        // A substitution part's range is only its opening mark while it is open: the word runs to
        // its close.
        let range = building
            .parts
            .iter()
            .fold(range, |range, part| match part.kind {
                Kind::Sub(index) => {
                    let end = self.subs[index]
                        .close
                        .as_ref()
                        .map_or(part.range.end, |close| close.end);
                    range.start..range.end.max(end)
                }
                _ => range,
            });
        let start = self.parts.len();
        self.parts.extend(building.parts);
        self.words.push(Word {
            range,
            parts: start..self.parts.len(),
            level,
            command: building.command,
            redirect: building.redirect,
        });
    }

    /// Reads again what each command of `levels` hands another shell, and the quoted words that
    /// may hold a command.
    fn bodies_of(
        &mut self,
        source: &Source,
        first_word: usize,
        levels: Range<usize>,
        depth: usize,
    ) {
        // The words this reading added (readings again come after it).
        let mut words: Vec<usize> = (first_word..self.words.len())
            .filter(|index| levels.contains(&self.words[*index].level))
            .collect();
        words.sort_by_key(|index| self.words[*index].range.start);
        let mut by_command: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        for index in words {
            let word = &self.words[index];
            if word.redirect {
                continue;
            }
            match by_command
                .iter_mut()
                .rev()
                .take(4)
                .find(|(level, command, _)| *level == word.level && *command == word.command)
            {
                Some((_, _, list)) => list.push(index),
                None => by_command.push((word.level, word.command, vec![index])),
            }
        }
        let mut bodies: Vec<(Vec<usize>, bool)> = Vec::new();
        let mut data: Vec<usize> = Vec::new();
        for (level, _, command) in &by_command {
            // Quoted data hands nothing to a shell, but an escaped substitution in it may be one.
            if self.levels[*level].data {
                data.extend(command.iter().copied());
                continue;
            }
            let (offsets, eval) = self.command_bodies(source, command);
            for (offset, &index) in command.iter().enumerate() {
                if !offsets.contains(&offset) {
                    data.push(index);
                }
            }
            let words: Vec<usize> = offsets
                .iter()
                .filter_map(|offset| command.get(*offset).copied())
                .collect();
            if !words.is_empty() {
                bodies.push((words, eval));
            }
        }
        for (words, eval) in bodies {
            self.read_body(source, &words, eval, depth);
        }
        for index in data {
            self.read_data(source, index, depth);
        }
    }

    /// Which words of a command (offsets into `command`) are shell bodies.
    fn command_bodies(&self, source: &Source, command: &[usize]) -> (Vec<usize>, bool) {
        let texts: Vec<Option<Vec<u8>>> = command
            .iter()
            .map(|index| self.literal(source, &self.words[*index]))
            .collect();
        let mut at = 0;
        // Assignments and wrappers before the program (`API_KEY=… sudo -E sh -c '…'`).
        loop {
            let Some(Some(text)) = texts.get(at) else {
                return (Vec::new(), false);
            };
            let name = text.rsplit(|b| *b == b'/').next().unwrap_or(text);
            let assignment = text.iter().position(|b| *b == b'=').is_some_and(|eq| {
                eq > 0
                    && text[..eq]
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
            });
            if assignment {
                at += 1;
                continue;
            }
            match name {
                // Keywords and wrappers that run the command after them.
                b"!" | b"if" | b"then" | b"else" | b"elif" | b"do" | b"while" | b"until" | b"{" => {
                    at += 1;
                }
                b"sudo" | b"env" | b"nohup" | b"time" | b"exec" | b"command" | b"doas" => {
                    at += 1;
                    while texts
                        .get(at)
                        .and_then(|text| text.as_ref())
                        .is_some_and(|text| text.first() == Some(&b'-') || text.contains(&b'='))
                    {
                        at += 1;
                    }
                }
                b"eval" => return ((at + 1..command.len()).collect(), true),
                b"ssh" => {
                    at += 1;
                    while let Some(Some(text)) = texts.get(at) {
                        if text.first() != Some(&b'-') {
                            break;
                        }
                        let takes = text.len() == 2 && b"bcDEeFIiJLlmOoPpQRSWw".contains(&text[1]);
                        at += if takes { 2 } else { 1 };
                    }
                    // The host, then the remote command.
                    return ((at + 1..command.len()).collect(), false);
                }
                b"sh" | b"bash" | b"zsh" | b"dash" | b"ksh" | b"ash" | b"mksh" | b"fish" => {
                    let option = texts[at + 1..].iter().position(|text| {
                        text.as_ref().is_some_and(|text| {
                            text.len() >= 2
                                && text.len() <= 6
                                && text[0] == b'-'
                                && text[1..].iter().all(u8::is_ascii_lowercase)
                                && text.ends_with(b"c")
                        })
                    });
                    return (
                        option.map_or_else(Vec::new, |option| vec![at + 1 + option + 1]),
                        false,
                    );
                }
                _ => return (Vec::new(), false),
            }
        }
    }

    /// The literal text of a word with no substitution or parameter in it.
    fn literal(&self, source: &Source, word: &Word) -> Option<Vec<u8>> {
        let mut text = Vec::new();
        for part in self.parts_of(word) {
            match part.kind {
                Kind::Plain | Kind::Single | Kind::Double => {
                    text.extend_from_slice(&source.text[part.range.clone()])
                }
                Kind::Escape => {
                    text.extend_from_slice(&source.text[escaped(source.text, &part.range)])
                }
                Kind::Mark | Kind::Continuation => {}
                Kind::Sub(_) | Kind::Param => return None,
            }
        }
        Some(text)
    }

    /// What `words` hand another shell (`sh -c '…'`, `eval …`, `ssh host …`), read as that shell
    /// reads it: their literal text joined by spaces (eval and ssh join their arguments), each
    /// quote and escape removed as this shell removes it, a substitution or parameter kept as
    /// written.
    fn read_body(&mut self, source: &Source, words: &[usize], eval: bool, depth: usize) {
        let text = source.text;
        let mut bytes = Vec::new();
        let mut map = Vec::new();
        let parent = words.first().map(|index| self.words[*index].level);
        for (n, index) in words.iter().enumerate() {
            let word = self.words[*index].clone();
            self.handed.push((word.range.clone(), word.level));
            if n > 0 {
                bytes.push(b' ');
                map.push(word.range.start);
            }
            for part in self.parts[word.parts.clone()].to_vec() {
                let range = match part.kind {
                    Kind::Mark => {
                        self.bodies.push(part.range.clone());
                        continue;
                    }
                    Kind::Continuation => continue,
                    Kind::Escape => escaped(text, &part.range),
                    Kind::Sub(sub) => {
                        let sub = &self.subs[sub];
                        sub.open.start..sub.close.as_ref().map_or(word.range.end, |close| close.end)
                    }
                    _ => part.range.clone(),
                };
                for at in range {
                    bytes.push(text[at]);
                    map.push(at);
                }
            }
        }
        let end = words.last().map_or(0, |index| self.words[*index].range.end);
        map.push(end);
        if let Some(first) = words.first() {
            self.body_regions.push(self.words[*first].range.start..end);
        }
        let level = Level {
            data: false,
            body: true,
            eval,
            parent,
        };
        let source = Source {
            bytes: &bytes,
            map: &map,
            text,
        };
        self.read(&source, level, depth + 1);
    }

    /// Word `index` read again for the substitutions it may hand another shell: a single-quoted
    /// word holding a space (`ssh host '…'` style), or a double quote or unquoted run with an
    /// escaped substitution (`"… \$(…)"`, which an inner shell reads as `$(…)`). Its own words
    /// are data.
    fn read_data(&mut self, source: &Source, index: usize, depth: usize) {
        let word = self.words[index].clone();
        let parts: Vec<Part> = self.parts_of(&word).to_vec();
        let text = source.text;
        let quoted = parts.len() >= 2
            && parts[0].kind == Kind::Mark
            && parts[parts.len() - 1].kind == Kind::Mark
            && parts[0].range.len() == 1;
        let single = quoted
            && text[parts[0].range.start] == b'\''
            && parts.len() <= 3
            && parts[1..parts.len() - 1]
                .iter()
                .all(|part| part.kind == Kind::Single);
        let double = quoted && text[parts[0].range.start] == b'"';
        let inside = parts.first().map_or(0, |part| part.range.end)
            ..parts.last().map_or(0, |part| part.range.start);
        let level = Level {
            data: true,
            body: false,
            eval: false,
            parent: Some(word.level),
        };
        // Its own words are data, so it is read with escapes removed too: an escaped substitution
        // (`\$(…)`) is one an inner shell reads.
        if single && text[inside.clone()].iter().any(u8::is_ascii_whitespace) {
            // A secret flag's argument (`--password '…'`) is the secret, no command
            // (`detect::after_secret_flag`).
            if !super::detect::after_secret_flag(text, parts[0].range.start) {
                self.read_text(text, inside, true, level, depth + 1);
            }
            return;
        }
        // A single-quoted part holding a space inside a longer word, not a value after `=`.
        for (at, part) in parts.iter().enumerate() {
            if part.kind == Kind::Single
                && at > 0
                && parts[at - 1].kind == Kind::Mark
                && text[part.range.clone()].iter().any(u8::is_ascii_whitespace)
                && !(parts[at - 1].range.start > 0 && text[parts[at - 1].range.start - 1] == b'=')
            {
                let level = Level {
                    data: true,
                    body: false,
                    eval: false,
                    parent: Some(word.level),
                };
                self.read_text(text, part.range.clone(), true, level, depth + 1);
            }
        }
        if parts.iter().any(|part| {
            part.kind == Kind::Escape
                && matches!(
                    text.get(escaped(text, &part.range).start),
                    Some(b'$' | b'`')
                )
        }) {
            let region = if double { inside } else { word.range.clone() };
            self.read_text(text, region, true, level, depth + 1);
        }
    }

    /// `range` of the text read as a script of its own, with its escapes removed first when
    /// `unescape` (what a double quote hands its shell).
    fn read_text(
        &mut self,
        text: &[u8],
        range: Range<usize>,
        unescape: bool,
        level: Level,
        depth: usize,
    ) {
        let mut bytes = Vec::with_capacity(range.len());
        let mut map = Vec::with_capacity(range.len() + 1);
        let mut at = range.start;
        while at < range.end {
            if unescape && text[at] == b'\\' && at + 1 < range.end {
                match text[at + 1] {
                    b'$' | b'`' | b'"' | b'\\' => {
                        bytes.push(text[at + 1]);
                        map.push(at + 1);
                        at += 2;
                        continue;
                    }
                    b'\n' => {
                        at += 2;
                        continue;
                    }
                    _ => {}
                }
            }
            bytes.push(text[at]);
            map.push(at);
            at += 1;
        }
        map.push(range.end);
        let source = Source {
            bytes: &bytes,
            map: &map,
            text,
        };
        self.read(&source, level, depth);
    }
}

/// The character an escape part escapes: its last character (read again from a body, the part
/// also spans the backslashes the outer reading removed).
pub(crate) fn escaped(text: &[u8], range: &Range<usize>) -> Range<usize> {
    let mut start = range
        .end
        .saturating_sub(1)
        .max(range.start + 1)
        .min(range.end);
    while start > range.start + 1 && (text[start] & 0xC0) == 0x80 {
        start -= 1;
    }
    start..range.end
}

/// The level of the innermost command on `stack`.
fn innermost_level(stack: &[Frame]) -> usize {
    stack
        .iter()
        .rev()
        .find_map(|frame| match frame {
            Frame::Cmd { level, .. } => Some(*level),
            _ => None,
        })
        .unwrap_or(0)
}

/// The first byte of `bytes[at..limit]` in `stops`, or `limit`.
fn literal_end(bytes: &[u8], at: usize, limit: usize, stops: &[u8]) -> usize {
    bytes[at..limit]
        .iter()
        .position(|b| stops.contains(b))
        .map_or(limit, |offset| at + offset)
}
