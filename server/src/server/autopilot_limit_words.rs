//! Reads a shell command into the commands and words in it, for Autopilot's hard limits
//! (autopilot_hard_limits.rs).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The Safe steps reader (autopilot_safe_command.rs) refuses whatever runs another command or writes a file (`$(…)`, a backtick, a redirect, a bracket), which is right for an allow list and wrong here: on All but limits those commands are approved, so the hard limits have to be found inside them. This reader follows them instead: the commands inside `$(…)`, backticks, `<(…)`, brackets and `${…}` are read too, a redirect and its file are left out of the words, a heredoc's text and a quoted word holding spaces are read as commands as well (a shell handed them would run them), and `{a,b}` is expanded. Text a shell on the same line certainly runs (its `-c` word, what `eval` is given, `bash <<EOF`, `bash <<< '…'`, `echo '…' | sh`) is read with the same care as the command line itself; any other quoted text only for a limit written out in it, so a commit message or a search pattern is never the reason a command waits. It never refuses a command for what it does; it says the read is not whole only when it cannot follow the text to its end (a quote, a `$(` or a `${` left open, a backtick without its pair, nesting too deep).
//!
//! SEE-ALSO: server/src/server/autopilot_safe_command.rs (the strict reader of the allow list).

/// How deep a quoted command inside a quoted command is followed (`bash -c "bash -c '…'"`).
const MAX_DEPTH: usize = 5;
/// How deep `$(…)` and `${…}` inside one another are followed.
const MAX_NESTING: usize = 32;
/// How many words one `{a,b}` word may become.
const MAX_BRACE_WORDS: usize = 32;

/// One word of a command, its quotes removed.
#[derive(Debug, Clone, Default)]
pub(super) struct Word {
    pub text: String,
    /// The shell may change it before the command sees it: `$…`, a substitution, `*`, `?`,
    /// `[…]`, a `{a..b}` range.
    pub expands: bool,
}

/// One command: the words between two separators.
#[derive(Debug, Default)]
pub(super) struct Command {
    pub words: Vec<Word>,
    /// The files its redirects write (`> file`, `>> file`, `&> file`).
    pub writes: Vec<Word>,
    /// The text it is handed to read: a heredoc's body on its line, what follows `<<<`, the
    /// words of the command that pipes into it.
    pub input: Vec<String>,
    /// Read out of a quoted word, a heredoc or a redirect's text: it runs only when something
    /// hands that text to a shell.
    pub quoted: bool,
}

/// Everything read from one command line.
#[derive(Debug)]
pub(super) struct Reading {
    pub commands: Vec<Command>,
    /// False when the reader could not follow the text to its end.
    pub whole: bool,
}

/// Reads `text` the way a POSIX shell splits it.
pub(super) fn read(text: &str) -> Reading {
    let chars: Vec<char> = text.chars().collect();
    let mut reader = Reader::new(&chars, 0, false);
    reader.commands(None);
    reader.heredoc_bodies();
    Reading {
        commands: reader.out,
        whole: reader.whole,
    }
}

/// The word being read: its characters, each marked when a quote or a backslash made it literal.
#[derive(Default)]
struct Building {
    chars: Vec<(char, bool)>,
    expands: bool,
    started: bool,
    /// Part of it was quoted or escaped (a heredoc's delimiter then keeps its text as written).
    quoted: bool,
}

impl Building {
    fn push(&mut self, c: char, literal: bool) {
        self.chars.push((c, literal));
        self.started = true;
    }

    fn text(&self) -> String {
        self.chars.iter().map(|(c, _)| *c).collect()
    }
}

/// What becomes of the next word.
enum Next {
    Word,
    /// A redirect's file: not one of the command's words. `writes`: output goes to it.
    Target {
        writes: bool,
    },
    /// The text after `<<<`, which the command reads.
    Text,
    /// A heredoc's delimiter (`<<-` strips leading tabs).
    Heredoc {
        strip: bool,
    },
}

struct Heredoc {
    delimiter: String,
    quoted: bool,
    strip: bool,
}

struct Reader<'a> {
    chars: &'a [char],
    at: usize,
    depth: usize,
    nesting: usize,
    /// Marks every command this reader finds as [`Command::quoted`].
    quoted: bool,
    out: Vec<Command>,
    whole: bool,
    heredocs: Vec<Heredoc>,
    /// A shell stands on this line (`bash <<EOF`, `cat <<EOF | sh`, `bash <<< "…"`): the heredoc
    /// or text it is given is a script it runs.
    shell_on_line: bool,
    /// The words of the command before a `|`, in case a shell reads them (`echo '…' | sh`).
    piped: Option<Vec<String>>,
    /// The files the redirects read since the last command ended write.
    writes: Vec<Word>,
    /// Text for the command that ends next: what follows `<<<`, and a heredoc's body when the
    /// line ended on a `|`.
    inputs: Vec<String>,
    /// Where in `out` the commands of the line being read start.
    line_start: usize,
}

impl<'a> Reader<'a> {
    fn new(chars: &'a [char], depth: usize, quoted: bool) -> Self {
        Self {
            chars,
            at: 0,
            depth,
            nesting: 0,
            quoted,
            out: Vec::new(),
            whole: true,
            heredocs: Vec::new(),
            shell_on_line: false,
            piped: None,
            writes: Vec::new(),
            inputs: Vec::new(),
            line_start: 0,
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads commands to the end of the text, or to the `)` that closes a `$(`. Returns whether
    /// it ended where it should.
    fn commands(&mut self, close: Option<char>) -> bool {
        let mut words: Vec<Word> = Vec::new();
        let mut word = Building::default();
        let mut next = Next::Word;
        let mut brackets = 0usize;
        // How many `case … esac` are open here.
        let mut cases = 0i32;
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' | '\r' => {
                    self.end_word(&mut word, &mut words, &mut next);
                    self.at += 1;
                }
                '\n' => {
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, false)).max(0);
                    self.at += 1;
                    self.heredoc_bodies();
                    self.shell_on_line = false;
                    self.line_start = self.out.len();
                }
                '|' if self.peek(1) != Some('|') => {
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, true)).max(0);
                    self.at += 1;
                }
                ';' | '|' => {
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, false)).max(0);
                    self.at += 1;
                }
                '&' if self.peek(1) == Some('>') => self.redirect(&mut word, &mut words, &mut next),
                '&' => {
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, false)).max(0);
                    self.at += 1;
                }
                // A subshell, a function's `()`, an array, a `case` pattern: what is inside is
                // read as commands either way.
                '(' => {
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, false)).max(0);
                    brackets += 1;
                    self.at += 1;
                }
                ')' => {
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, false)).max(0);
                    self.at += 1;
                    // Inside a `case`, a `)` ends a pattern.
                    if brackets == 0 && cases == 0 && close == Some(')') {
                        return true;
                    }
                    brackets = brackets.saturating_sub(1);
                }
                '\\' => match self.peek(1) {
                    Some('\n') => self.at += 2,
                    Some(escaped) => {
                        word.push(escaped, true);
                        word.quoted = true;
                        self.at += 2;
                    }
                    None => {
                        word.push('\\', true);
                        self.at += 1;
                    }
                },
                '\'' => self.single(&mut word),
                '"' => {
                    self.at += 1;
                    word.started = true;
                    word.quoted = true;
                    self.double(&mut word, true);
                }
                '`' => self.backtick(&mut word),
                '$' => self.dollar(&mut word, false),
                // A comment runs to the end of its line.
                '#' if !word.started => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '<' | '>' => self.redirect(&mut word, &mut words, &mut next),
                '*' | '?' | '[' => {
                    word.push(c, false);
                    word.expands = true;
                    self.at += 1;
                }
                other => {
                    word.push(other, false);
                    self.at += 1;
                }
            }
        }
        self.end_command(&mut word, &mut words, &mut next, false);
        close.is_none()
    }

    fn end_word(&mut self, word: &mut Building, words: &mut Vec<Word>, next: &mut Next) {
        if !word.started {
            return;
        }
        let built = std::mem::take(word);
        match std::mem::replace(next, Next::Word) {
            Next::Word => {
                let (texts, unknown) = expand_braces(&built.chars);
                self.shell_on_line |= texts.iter().any(|text| is_shell(text));
                words.extend(texts.into_iter().map(|text| Word {
                    text,
                    expands: built.expands || unknown,
                }));
            }
            Next::Target { writes: false } => {}
            Next::Target { writes: true } => self.writes.push(Word {
                text: built.text(),
                expands: built.expands,
            }),
            // `bash <<< "git push"` hands the text to a shell.
            Next::Text => {
                let text = built.text();
                self.inputs.push(text.clone());
                if self.shell_on_line {
                    self.nested(&text, self.quoted, true);
                } else if text.chars().any(char::is_whitespace) {
                    self.nested(&text, true, false);
                }
            }
            Next::Heredoc { strip } => self.heredocs.push(Heredoc {
                delimiter: built.text(),
                quoted: built.quoted,
                strip,
            }),
        }
    }

    /// `pipes`: a `|` ends it, so the next command reads what it writes. Returns 1 when it opens
    /// a `case`, -1 when it is the `esac` that closes one.
    fn end_command(
        &mut self,
        word: &mut Building,
        words: &mut Vec<Word>,
        next: &mut Next,
        pipes: bool,
    ) -> i32 {
        self.end_word(word, words, next);
        *next = Next::Word;
        // `> file` alone still empties the file.
        if words.is_empty() && self.writes.is_empty() {
            return 0;
        }
        let words = std::mem::take(words);
        // The word that starts it, past the words a compound command puts first (`then case`).
        let first = words
            .iter()
            .map(|word| word.text.as_str())
            .find(|text| !KEYWORDS.contains(text))
            .unwrap_or_default();
        let cases = i32::from(first == "case") - i32::from(first == "esac");
        // A shell with no `-c` runs what it reads: the words the command before the `|` wrote.
        let piped = self.piped.take();
        let reads_script = words.iter().any(|word| is_shell(&word.text))
            && !words.iter().any(|word| is_command_flag(&word.text));
        for text in piped.iter().flatten().filter(|_| reads_script) {
            self.nested(text, self.quoted, true);
        }
        // Whatever it is, it reads what that command wrote (`echo '…' | mail`).
        self.inputs.extend(piped.into_iter().flatten());
        self.piped = pipes.then(|| words.iter().map(|word| word.text.clone()).collect());
        // A shell's `-c` text and what `eval` is given are commands themselves.
        let mut shell = false;
        let mut eval = false;
        let mut after_flag = false;
        for word in &words {
            let runs = (shell && after_flag) || eval;
            after_flag = shell && is_command_flag(&word.text);
            shell |= is_shell(&word.text);
            eval |= program(&word.text).eq_ignore_ascii_case("eval");
            if runs {
                self.nested(&word.text, self.quoted, true);
            } else if word.text.chars().any(char::is_whitespace) {
                self.nested(&word.text, true, false);
            }
        }
        self.out.push(Command {
            words,
            writes: std::mem::take(&mut self.writes),
            input: std::mem::take(&mut self.inputs),
            quoted: self.quoted,
        });
        cases
    }

    /// Reads `text` as a command line of its own. `must_read` is text a shell certainly runs, so
    /// failing to follow it makes the whole read not whole.
    fn nested(&mut self, text: &str, quoted: bool, must_read: bool) {
        if self.depth >= MAX_DEPTH {
            if must_read {
                self.whole = false;
            }
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        let mut reader = Reader::new(&chars, self.depth + 1, quoted);
        reader.commands(None);
        reader.heredoc_bodies();
        self.out.append(&mut reader.out);
        if must_read && !reader.whole {
            self.whole = false;
        }
    }

    fn single(&mut self, word: &mut Building) {
        self.at += 1;
        word.started = true;
        word.quoted = true;
        loop {
            match self.peek(0) {
                None => {
                    self.whole = false;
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
    fn double(&mut self, word: &mut Building, until_quote: bool) {
        loop {
            let Some(c) = self.peek(0) else {
                if until_quote {
                    self.whole = false;
                }
                return;
            };
            match c {
                '"' if until_quote => {
                    self.at += 1;
                    return;
                }
                '\\' => match self.peek(1) {
                    Some('\n') => self.at += 2,
                    Some(escaped) if matches!(escaped, '"' | '\\' | '$' | '`') => {
                        word.push(escaped, true);
                        self.at += 2;
                    }
                    _ => {
                        word.push('\\', true);
                        self.at += 1;
                    }
                },
                '`' => self.backtick(word),
                '$' => self.dollar(word, true),
                other => {
                    word.push(other, true);
                    self.at += 1;
                }
            }
        }
    }

    fn dollar(&mut self, word: &mut Building, in_quotes: bool) {
        match self.peek(1) {
            // `$(…)`; `$((…))` reads the same way and holds nothing to run.
            Some('(') => {
                self.at += 2;
                word.started = true;
                word.expands = true;
                if !self.substitution() {
                    self.whole = false;
                }
            }
            Some('{') => {
                self.at += 2;
                word.push('$', true);
                word.push('{', true);
                word.expands = true;
                if self.nesting >= MAX_NESTING {
                    self.at = self.chars.len();
                    self.whole = false;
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
                word.push('$', true);
                word.expands = true;
                self.at += 1;
            }
            _ => {
                word.push('$', true);
                self.at += 1;
            }
        }
    }

    /// The commands inside `$(…)` or `<(…)`, the opening already passed.
    fn substitution(&mut self) -> bool {
        if self.nesting >= MAX_NESTING {
            self.at = self.chars.len();
            return false;
        }
        self.nesting += 1;
        let closed = self.commands(Some(')'));
        self.nesting -= 1;
        closed
    }

    /// `${…}`, the opening already passed: what it holds can run commands too.
    fn parameter(&mut self, word: &mut Building, in_quotes: bool) {
        loop {
            match self.peek(0) {
                None => {
                    self.whole = false;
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
                Some('`') => self.backtick(word),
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
    fn ansi_c(&mut self, word: &mut Building) {
        word.started = true;
        word.quoted = true;
        loop {
            match self.peek(0) {
                None => {
                    self.whole = false;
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

    fn ansi_c_escape(&mut self, word: &mut Building) {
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

    /// A backtick substitution, read as a command line of its own.
    fn backtick(&mut self, word: &mut Building) {
        let mut text = String::new();
        let mut end = self.at + 1;
        loop {
            match self.chars.get(end) {
                // No pair: it is no substitution (PowerShell's escape character, a stray one).
                None => {
                    self.whole = false;
                    word.push('`', true);
                    self.at += 1;
                    return;
                }
                Some('`') => break,
                Some('\\')
                    if matches!(self.chars.get(end + 1), Some('`') | Some('\\') | Some('$')) =>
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
        word.started = true;
        word.expands = true;
        self.nested(&text, self.quoted, true);
    }

    /// A redirect at `<`, `>` or `&>`: it and its file are not words of the command.
    fn redirect(&mut self, word: &mut Building, words: &mut Vec<Word>, next: &mut Next) {
        // A file descriptor written right before it belongs to it (`2>`).
        let descriptor = word.started
            && !word.expands
            && !word.quoted
            && word.chars.iter().all(|(c, _)| c.is_ascii_digit());
        if descriptor {
            *word = Building::default();
        } else {
            self.end_word(word, words, next);
        }
        let first = self.chars[self.at];
        let mut op = String::from(first);
        self.at += 1;
        if first == '&' {
            while self.peek(0) == Some('>') && op.len() < 3 {
                op.push('>');
                self.at += 1;
            }
        } else {
            let most = if first == '<' { 3 } else { 2 };
            while self.peek(0) == Some(first) && op.len() < most {
                op.push(first);
                self.at += 1;
            }
            match (op.as_str(), self.peek(0)) {
                ("<<", Some('-')) => {
                    op.push('-');
                    self.at += 1;
                }
                ("<" | ">" | ">>", Some('&')) | (">", Some('|')) | ("<", Some('>')) => {
                    op.push('&');
                    self.at += 1;
                }
                _ => {}
            }
        }
        // `<(…)` and `>(…)` run commands and stand for a file.
        if (op == "<" || op == ">") && self.peek(0) == Some('(') {
            self.at += 1;
            word.started = true;
            word.expands = true;
            if !self.substitution() {
                self.whole = false;
            }
            return;
        }
        *next = match op.as_str() {
            "<<" => Next::Heredoc { strip: false },
            "<<-" => Next::Heredoc { strip: true },
            "<<<" => Next::Text,
            // `>&2` and `>&-` name a stream, not a file.
            _ => Next::Target {
                writes: op.contains('>')
                    && !(op.ends_with('&')
                        && self.peek(0).is_some_and(|c| c.is_ascii_digit() || c == '-')),
            },
        };
    }

    /// The bodies of the heredocs opened on the line that just ended. A body is text, and also
    /// what a shell runs when the heredoc feeds one (`bash <<EOF`), so it is read as commands;
    /// one whose delimiter is unquoted runs its `$(…)` wherever it goes.
    fn heredoc_bodies(&mut self) {
        for heredoc in std::mem::take(&mut self.heredocs) {
            let mut body = String::new();
            while self.at < self.chars.len() {
                let end = self.chars[self.at..]
                    .iter()
                    .position(|c| *c == '\n')
                    .map_or(self.chars.len(), |offset| self.at + offset);
                let line: String = self.chars[self.at..end].iter().collect();
                self.at = (end + 1).min(self.chars.len());
                let ends = if heredoc.strip {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if ends.trim_end_matches('\r') == heredoc.delimiter {
                    break;
                }
                // Inside `$(…)` bash also ends the body at `EOF)`: the `)` closes the `$(`.
                let closes = ends
                    .strip_prefix(heredoc.delimiter.as_str())
                    .filter(|rest| self.nesting > 0 && rest.starts_with(')'));
                if let Some(rest) = closes {
                    self.at = end - rest.chars().count();
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            // Every command on its line may read it (`python3 - <<EOF`, `cat <<EOF | node`).
            let line_start = self.line_start.min(self.out.len());
            for command in &mut self.out[line_start..] {
                command.input.push(body.clone());
            }
            // `cat <<EOF |` with the command that reads it on a later line.
            if let Some(piped) = &mut self.piped {
                piped.push(body.clone());
                self.inputs.push(body.clone());
            } else if self.nesting > 0 {
                // `python3 -c "$(cat <<EOF …)"`: the command around the `$(…)` gets it.
                self.inputs.push(body.clone());
            }
            if self.depth >= MAX_DEPTH {
                continue;
            }
            if !heredoc.quoted {
                let chars: Vec<char> = body.chars().collect();
                let mut reader = Reader::new(&chars, self.depth + 1, self.quoted);
                reader.double(&mut Building::default(), false);
                self.out.append(&mut reader.out);
            }
            if self.shell_on_line {
                self.nested(&body, self.quoted, true);
            } else {
                self.nested(&body, true, false);
            }
        }
    }
}

/// Words a compound command puts before a command.
const KEYWORDS: [&str; 10] = [
    "then", "do", "else", "elif", "if", "while", "until", "{", "!", "time",
];

/// Shells that run the text after their `-c`.
const SHELLS: [&str; 9] = [
    "bash",
    "sh",
    "zsh",
    "dash",
    "ksh",
    "ash",
    "fish",
    "pwsh",
    "powershell",
];

fn is_shell(word: &str) -> bool {
    SHELLS.contains(&program(word).to_ascii_lowercase().as_str())
}

/// A shell's flag that makes the next word its command: `-c`, `-lc`, `-ic`, `-Command`.
fn is_command_flag(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    lower == "-command"
        || (lower.starts_with('-')
            && !lower.starts_with("--")
            && lower.ends_with('c')
            && lower[1..].chars().all(|c| c.is_ascii_alphabetic()))
}

/// The program a word names: its last path part, lowercased, without `.exe`.
pub(super) fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    name.strip_suffix(".exe").unwrap_or(name)
}

/// The words `{a,b}` makes of one word (a quoted brace or comma is text), and whether it holds a
/// `{a..b}` range, which this does not expand.
fn expand_braces(chars: &[(char, bool)]) -> (Vec<String>, bool) {
    let mut done = Vec::new();
    let mut unknown = false;
    let mut waiting = vec![chars.to_vec()];
    while let Some(item) = waiting.pop() {
        let text = |item: &[(char, bool)]| item.iter().map(|(c, _)| *c).collect::<String>();
        if done.len() + waiting.len() >= MAX_BRACE_WORDS {
            unknown = true;
            done.push(text(&item));
            continue;
        }
        let Some((open, close, commas)) = brace_group(&item) else {
            unknown |= has_brace_range(&item);
            done.push(text(&item));
            continue;
        };
        let mut edges = vec![open];
        edges.extend(commas);
        edges.push(close);
        // Pushed last to first, so the words come out in the order written.
        for pair in edges.windows(2).rev() {
            let mut choice = item[..open].to_vec();
            choice.extend_from_slice(&item[pair[0] + 1..pair[1]]);
            choice.extend_from_slice(&item[close + 1..]);
            waiting.push(choice);
        }
    }
    (done, unknown)
}

/// The first `{…,…}` of a word: where it opens and closes, and its commas.
fn brace_group(item: &[(char, bool)]) -> Option<(usize, usize, Vec<usize>)> {
    for open in 0..item.len() {
        if item[open] != ('{', false) {
            continue;
        }
        let mut depth = 1;
        let mut commas = Vec::new();
        for (offset, entry) in item[open + 1..].iter().enumerate() {
            let at = open + 1 + offset;
            match entry {
                ('{', false) => depth += 1,
                ('}', false) => {
                    depth -= 1;
                    if depth == 0 {
                        if !commas.is_empty() {
                            return Some((open, at, commas));
                        }
                        break;
                    }
                }
                (',', false) if depth == 1 => commas.push(at),
                _ => {}
            }
        }
    }
    None
}

fn has_brace_range(item: &[(char, bool)]) -> bool {
    let Some(open) = item.iter().position(|entry| *entry == ('{', false)) else {
        return false;
    };
    let rest = &item[open..];
    rest.windows(2)
        .any(|pair| pair[0].0 == '.' && pair[1].0 == '.')
        && rest.contains(&('}', false))
}
