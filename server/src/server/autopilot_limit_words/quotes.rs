//! The reader's quotes, variables and substitutions: what a word holds between `'…'`, `"…"`,
//! `$…`, `${…}`, `$(…)`, `$'…'` and backticks. reader.rs says why it reads as it does.

use super::reader::{Building, Reader, Runs, MAX_NESTING};
use super::unread::Unread;
use super::variables::Ends;

impl<'a> Reader<'a> {
    pub(super) fn single(&mut self, word: &mut Building) {
        self.at += 1;
        word.started = true;
        word.quoted = true;
        loop {
            match self.peek(0) {
                None => {
                    self.whole = false;
                    self.shared.unread(Unread::Open);
                    return;
                }
                Some('\'') => {
                    self.at += 1;
                    return;
                }
                Some(c) => {
                    word.push(c, true);
                    self.at += 1;
                }
            }
        }
    }

    /// The inside of a double-quoted string, up to its closing quote; or a whole heredoc body
    /// (`until_quote` false), where a `"` is text.
    pub(super) fn double(&mut self, word: &mut Building, until_quote: bool) {
        loop {
            let Some(c) = self.peek(0) else {
                if until_quote {
                    self.whole = false;
                    self.shared.unread(Unread::Open);
                }
                return;
            };
            match c {
                '"' if until_quote => {
                    self.at += 1;
                    return;
                }
                '\\' => match self.peek(1) {
                    // A line carried on: what stands on both sides of it joins (`$` and `(`).
                    Some('\n') => {
                        self.at += 2;
                        self.whole = false;
                        self.shared.unread(Unread::Text);
                    }
                    Some(escaped) if matches!(escaped, '"' | '\\' | '$' | '`') => {
                        word.push(escaped, true);
                        self.at += 2;
                    }
                    _ => {
                        word.push('\\', true);
                        self.at += 1;
                    }
                },
                '`' => self.backtick(word, true),
                '$' => self.dollar(word, true),
                other => {
                    word.push(other, true);
                    self.at += 1;
                }
            }
        }
    }

    pub(super) fn dollar(&mut self, word: &mut Building, in_quotes: bool) {
        // A known variable inside quotes: its text, as one piece.
        if let Some((value, length)) = self.known_here().filter(|_| in_quotes) {
            self.at += length;
            self.shared.spend(value.len());
            word.started = true;
            for c in value.chars() {
                word.push(c, true);
            }
            return;
        }
        match self.peek(1) {
            // `$((…))`: numbers and names; what it gives is filled in by the shell.
            Some('(') if self.peek(2) == Some('(') && self.arithmetic_from(3) => {
                word.open();
                word.started = true;
            }
            Some('(') => {
                self.at += 2;
                word.open();
                word.started = true;
                if !self.substitution() {
                    self.whole = false;
                    self.shared.unread(Unread::Open);
                }
            }
            Some('{') => {
                self.at += 2;
                word.open();
                word.push('$', true);
                word.push('{', true);
                if self.nesting >= MAX_NESTING {
                    self.at = self.chars.len();
                    self.whole = false;
                    self.shared.unread(Unread::Long);
                    return;
                }
                self.nesting += 1;
                self.parameter(word, in_quotes);
                self.nesting -= 1;
            }
            Some('\'') if !in_quotes => {
                self.at += 2;
                self.ansi_c(word);
            }
            // `$"…"` is a double-quoted string.
            Some('"') if !in_quotes => self.at += 1,
            Some(c) if c.is_alphanumeric() || "_@*#?-$!".contains(c) => {
                word.open();
                word.push('$', true);
                self.at += 1;
            }
            _ => {
                word.push('$', true);
                self.at += 1;
            }
        }
    }

    /// `((…))` or `$((…))` whose inside starts `skip` characters on: reads to its `))` and
    /// returns true, or stays where it was and returns false when this is no arithmetic (two
    /// brackets of a subshell). A `$(…)` or a backtick inside it is read as commands.
    pub(super) fn arithmetic_from(&mut self, skip: usize) -> bool {
        let start = self.at;
        let found = self.out.len();
        self.at += skip;
        let mut depth = 0usize;
        let mut scratch = Building::default();
        while let Some(c) = self.peek(0) {
            match c {
                ')' if depth == 0 && self.peek(1) == Some(')') => {
                    self.at += 2;
                    self.shared.spend(self.at - start);
                    return true;
                }
                ')' if depth == 0 => break,
                ')' => {
                    depth -= 1;
                    self.at += 1;
                }
                '(' => {
                    depth += 1;
                    self.at += 1;
                }
                ';' | '\n' | '|' | '&' if depth == 0 && skip == 3 => break,
                '$' if self.peek(1) == Some('(') && self.peek(2) != Some('(') => {
                    self.dollar(&mut scratch, true);
                }
                '`' => self.backtick(&mut scratch, true),
                _ => self.at += 1,
            }
        }
        // Not arithmetic: read again as brackets, without what was read out of it. What was
        // looked at counts as work all the same.
        self.shared.spend(self.at.saturating_sub(start));
        self.at = start;
        self.out.truncate(found);
        false
    }

    /// Whether the next of `)`, `;`, a new line and `(` on from here is a `)`: the words up to
    /// it are `case` patterns.
    pub(super) fn pattern_ahead(&self) -> bool {
        let rest = &self.chars[self.at + 1..];
        let found = rest
            .iter()
            .position(|c| matches!(c, ')' | ';' | '\n' | '('));
        self.shared.spend(found.unwrap_or(rest.len()));
        found.is_some_and(|at| rest[at] == ')')
    }

    /// The commands inside `$(…)` or `<(…)`, the opening already passed. A `cd` in it ends
    /// with it.
    pub(super) fn substitution(&mut self) -> bool {
        if self.nesting >= MAX_NESTING {
            self.at = self.chars.len();
            return false;
        }
        self.nesting += 1;
        let cwd = self.cwd.clone();
        // A shell of its own: what it sets stays in it, and its chains are its own.
        let depth = self.scope.len();
        let chain = (
            self.chained,
            self.chain_or,
            self.chain_pipe,
            self.chain_open,
        );
        self.enter_scope();
        self.link(Ends::List);
        // A shell of its own in every other way too: the list or pattern it stands in, what
        // is piped or redirected into the command around it and what that command writes are
        // not its commands' to take.
        let lists = std::mem::take(&mut self.lists);
        let pattern = std::mem::take(&mut self.pattern);
        let piped = self.piped.take();
        let piped_plain = std::mem::replace(&mut self.piped_plain, true);
        let piped_full = std::mem::take(&mut self.piped_full);
        let reads_file = std::mem::take(&mut self.reads_file);
        let writes = std::mem::take(&mut self.writes);
        let inputs = std::mem::take(&mut self.inputs);
        // A heredoc opened before the `$(` starts after the line around it ends, not at a new
        // line inside it.
        let heredocs = std::mem::take(&mut self.heredocs);
        // What runs inside it is noted for the command around it, not for the commands inside.
        let ran_within = std::mem::take(&mut self.ran_within);
        let ran_any = std::mem::take(&mut self.ran_any);
        let closed = self.commands(Some(')'));
        self.ran_within = ran_within || std::mem::replace(&mut self.ran_any, ran_any);
        // One opened inside it and left without its text when it closes is not followed.
        if !self.heredocs.is_empty() {
            self.whole = false;
            self.shared.unread(Unread::Heredoc);
        }
        self.heredocs = heredocs;
        self.lists = lists;
        self.pattern = pattern;
        self.piped = piped;
        self.piped_plain = piped_plain;
        self.piped_full = piped_full;
        self.reads_file = reads_file;
        self.writes = writes;
        // Text its commands left over (a heredoc inside it) is still handed outward.
        let mut left = std::mem::replace(&mut self.inputs, inputs);
        self.inputs.append(&mut left);
        self.scope.truncate(depth);
        // Back in the command around it, which goes on in a chain numbered anew: nothing set
        // before the substitution in that chain counts for the rest of it.
        self.chain += 1;
        (
            self.chained,
            self.chain_or,
            self.chain_pipe,
            self.chain_open,
        ) = chain;
        self.cwd = cwd;
        self.nesting -= 1;
        closed
    }

    /// `${…}`, the opening already passed: what it holds can run commands too.
    pub(super) fn parameter(&mut self, word: &mut Building, in_quotes: bool) {
        loop {
            match self.peek(0) {
                None => {
                    self.whole = false;
                    self.shared.unread(Unread::Open);
                    return;
                }
                Some('}') => {
                    word.push('}', true);
                    self.at += 1;
                    return;
                }
                Some('\\') => {
                    if let Some(escaped) = self.peek(1) {
                        word.push(escaped, true);
                    }
                    self.at += 2;
                }
                Some('\'') if !in_quotes => self.single(word),
                Some('"') => {
                    self.at += 1;
                    self.double(word, true);
                }
                Some('`') => self.backtick(word, in_quotes),
                Some('$') => self.dollar(word, true),
                Some(c) => {
                    word.push(c, true);
                    self.at += 1;
                }
            }
        }
    }

    /// `$'…'`, the opening already passed: its backslash escapes are turned into the characters
    /// the shell makes of them.
    pub(super) fn ansi_c(&mut self, word: &mut Building) {
        word.started = true;
        word.quoted = true;
        loop {
            match self.peek(0) {
                None => {
                    self.whole = false;
                    self.shared.unread(Unread::Open);
                    return;
                }
                Some('\'') => {
                    self.at += 1;
                    return;
                }
                Some('\\') => {
                    self.at += 1;
                    self.ansi_c_escape(word);
                }
                Some(c) => {
                    word.push(c, true);
                    self.at += 1;
                }
            }
        }
    }

    pub(super) fn ansi_c_escape(&mut self, word: &mut Building) {
        let Some(c) = self.peek(0) else {
            return;
        };
        self.at += 1;
        let number = |reader: &mut Self, radix: u32, most: usize, first: Option<char>| {
            let mut digits: String = first.into_iter().collect();
            while digits.len() < most && reader.peek(0).is_some_and(|c| c.is_digit(radix)) {
                digits.push(reader.chars[reader.at]);
                reader.at += 1;
            }
            u32::from_str_radix(&digits, radix)
                .ok()
                .and_then(char::from_u32)
        };
        let decoded = match c {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            'a' => Some('\u{7}'),
            'b' => Some('\u{8}'),
            'e' | 'E' => Some('\u{1b}'),
            'f' => Some('\u{c}'),
            'v' => Some('\u{b}'),
            '\\' | '\'' | '"' | '?' => Some(c),
            'x' => number(self, 16, 2, None),
            'u' => number(self, 16, 4, None),
            'U' => number(self, 16, 8, None),
            '0'..='7' => number(self, 8, 3, Some(c)),
            'c' => {
                let control = self.peek(0);
                self.at += 1;
                control.and_then(|c| char::from_u32(c as u32 & 0x1f))
            }
            other => {
                word.push('\\', true);
                Some(other)
            }
        };
        if let Some(decoded) = decoded.filter(|c| *c != '\0') {
            word.push(decoded, true);
        }
    }

    /// A backtick substitution, read as a command line of its own. Inside double quotes a `\"`
    /// in it is a plain quote.
    pub(super) fn backtick(&mut self, word: &mut Building, in_quotes: bool) {
        let mut text = String::new();
        let mut end = self.at + 1;
        loop {
            match self.chars.get(end) {
                // No pair: it is no substitution (PowerShell's escape character, a stray one).
                None => {
                    self.whole = false;
                    self.shared.unread(Unread::Open);
                    word.push('`', true);
                    self.at += 1;
                    return;
                }
                Some('`') => break,
                Some('\\')
                    if matches!(self.chars.get(end + 1), Some('`') | Some('\\') | Some('$'))
                        || (in_quotes && self.chars.get(end + 1) == Some(&'"')) =>
                {
                    text.push(self.chars[end + 1]);
                    end += 2;
                }
                Some(c) => {
                    text.push(*c);
                    end += 1;
                }
            }
        }
        self.at = end + 1;
        word.open();
        word.started = true;
        self.nested(&text, Runs::Apart);
    }
}
