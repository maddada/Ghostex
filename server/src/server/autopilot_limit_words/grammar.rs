//! The part of the shell's grammar Autopilot reads in full. A command line that holds anything
//! outside it is never approved, whatever the reader (reader.rs) makes of it.
//!
//! CDXC:Autopilot 2026-12-01 WHY:
//! Five security reviews of the limit reader each found a construct it half-understood and let through (a `case` pattern guessed from a `)` inside quotes, a list assignment holding a `$(…)`, a group that took a pipe before the shell inside it). Following more of the shell did not converge, so the shape is turned round: this file lists what is read, and the rest is declined with its reason (autopilot_answers.rs, the user's decision of 2026-12-01 on commands that cannot be read). It is a scanner of its own on purpose, small enough to check by eye, and it never looks at what the reader found.
//! What is read: simple commands; `|`, `&&`, `||`, `;`, `&` and new lines between them; words made of plain text, `'…'`, `"…"`, a backslash before a character, `$NAME`, `${NAME}` and the shell's own `$?`, `$!`, `$$`, `$#`, `$@`, `$*`, `$1`; the redirects `>`, `>>`, `<`, `2>`, `2>>`, `&>`, `&>>`, `>&1`, `>&2`, `2>&1`, `1>&2`; `{}` and braces that hold no list (`stash@{0}`); `time` before a command. Three larger forms are kept because agents use them all the time and each is read whole: `$(…)` whose inside is itself this grammar (its commands are judged like any other); `for NAME in plain words; do …; done`, one deep, its body this grammar; and a heredoc whose delimiter is quoted, so the shell changes nothing in it, handed to a program that is no shell and no interpreter (asked.rs holds that list).
//! What is not: `if`, `while`, `until`, `select`, `case`, `[[`, functions, `( )` and `{ }` groups, lists (`NAME=(…)`), backticks, `<(…)`, `>(…)`, `$((…))`, `${NAME…}` with anything after the name, `$'…'`, `{a,b}` and `{a..b}`, here-strings, a heredoc the shell fills in, any other redirect, `!` before a command, a comment, a backslash at a line's end inside a word, a control character.
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits/asked.rs (where it gates the rules), server/src/server/autopilot_limit_words/unread.rs (what the agent is told).

/// What stands in a command line that the grammar does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Outside {
    /// A quote or a `$(` left open.
    Open,
    /// `$(…)` nested too deep, a backtick, `<(…)`, `>(…)`.
    Substitution,
    /// `if`, a loop that is not the plain `for`, `case`, `[[`.
    Block,
    /// `( … )`, `{ …; }`, a function, `!` before a command.
    Group,
    /// A here-string, a heredoc the shell fills in, one before its program.
    Heredoc,
    /// `${NAME…}`, `$((…))`, `$'…'`, a list, `{a,b}`.
    Expansion,
    /// A redirect that is not one of the plain ones.
    Redirect,
    /// A comment, a control character, a line carried on inside a word.
    Text,
}

/// What the grammar makes of a command line.
#[derive(Debug, Default)]
pub(in crate::server) struct Grammar {
    /// The first thing outside the grammar, if any.
    pub outside: Option<Outside>,
    /// The program of every command a quoted heredoc is handed to, lowercased, as written.
    pub fed: Vec<String>,
}

/// How deep `$(…)` may nest.
const MAX_SUBSTITUTIONS: usize = 3;

/// How many `{` one word may hold.
const MAX_BRACES: usize = 8;

/// Reads `text` against the grammar.
pub(in crate::server) fn grammar(text: &str) -> Grammar {
    let chars: Vec<char> = text.chars().collect();
    let mut scan = Scan {
        chars: &chars,
        at: 0,
        fed: Vec::new(),
        pending: Vec::new(),
        depth: 0,
    };
    let outside = match scan.commands(false) {
        Ok(()) if !scan.pending.is_empty() => Some(Outside::Open),
        Ok(()) => None,
        Err(outside) => Some(outside),
    };
    Grammar {
        outside,
        fed: scan.fed,
    }
}

/// Where a plain `for` loop stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loop {
    None,
    /// After `for`: its variable comes next.
    Name,
    /// After the variable: `in` comes next.
    In,
    /// After `in`: plain words to the end of the command.
    Items,
    /// After the items: `do` comes next.
    Do,
    /// In its body, to `done`.
    Body,
}

struct Scan<'a> {
    chars: &'a [char],
    at: usize,
    fed: Vec<String>,
    /// The heredocs whose text starts at the next new line: the delimiter, and whether tabs
    /// before it are dropped (`<<-`).
    pending: Vec<(String, bool)>,
    depth: usize,
}

/// One simple command as it is read.
struct Simple {
    /// Its program, once its first word that is no assignment ended.
    program: Option<String>,
    /// The word being read: its text, whether any of it was quoted or filled in, and whether
    /// it has started.
    word: String,
    plain: bool,
    started: bool,
    /// Where the plain `for` being read stands.
    looping: Loop,
    /// How many `{` the word being read holds.
    braces: usize,
}

impl Scan<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads commands to the end of the text, or to the `)` that closes a `$(`.
    fn commands(&mut self, inside: bool) -> Result<(), Outside> {
        let mut simple = Simple {
            program: None,
            word: String::new(),
            plain: true,
            started: false,
            looping: Loop::None,
            braces: 0,
        };
        // Whether a plain `for` is open here, and whether its body has begun.
        let mut in_loop = false;
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' => {
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.at += 1;
                }
                '\n' => {
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple)?;
                    self.at += 1;
                    self.heredoc_bodies()?;
                }
                ';' => {
                    if matches!(self.peek(1), Some(';' | '&')) {
                        return Err(Outside::Block);
                    }
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple)?;
                    self.at += 1;
                }
                '|' => {
                    if self.peek(1) == Some('&') {
                        return Err(Outside::Redirect);
                    }
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple)?;
                    self.at += if self.peek(1) == Some('|') { 2 } else { 1 };
                }
                '&' => {
                    // `&>file` and `&>>file` are redirects; `&&` and `&` end a command.
                    if self.peek(1) == Some('>') {
                        self.end_word(&mut simple, &mut in_loop)?;
                        self.at += if self.peek(2) == Some('>') { 3 } else { 2 };
                        if matches!(self.peek(0), Some('(' | '&' | '|')) {
                            return Err(Outside::Redirect);
                        }
                    } else {
                        self.end_word(&mut simple, &mut in_loop)?;
                        self.end_command(&mut simple)?;
                        self.at += if self.peek(1) == Some('&') { 2 } else { 1 };
                    }
                }
                '>' | '<' => self.redirect(&mut simple, &mut in_loop)?,
                ')' if inside => {
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple)?;
                    if in_loop || simple.looping != Loop::None {
                        return Err(Outside::Block);
                    }
                    self.at += 1;
                    return Ok(());
                }
                '(' | ')' => {
                    // A list (`NAME=(`), a function's `()`, a subshell, arithmetic.
                    return Err(if simple.started && simple.word.ends_with('=') {
                        Outside::Expansion
                    } else {
                        Outside::Group
                    });
                }
                '#' if !simple.started => return Err(Outside::Text),
                '\'' => {
                    simple.started = true;
                    simple.plain = false;
                    self.at += 1;
                    loop {
                        match self.peek(0) {
                            None => return Err(Outside::Open),
                            Some('\'') => break,
                            Some(c) => {
                                control(c)?;
                                simple.word.push(c);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                '"' => {
                    simple.started = true;
                    simple.plain = false;
                    self.at += 1;
                    loop {
                        match self.peek(0) {
                            None => return Err(Outside::Open),
                            Some('"') => break,
                            Some('\\') => {
                                match self.peek(1) {
                                    None => return Err(Outside::Open),
                                    Some(c) => {
                                        control(c)?;
                                        simple.word.push(c);
                                    }
                                }
                                self.at += 2;
                            }
                            Some('`') => return Err(Outside::Substitution),
                            Some('$') => self.dollar(&mut simple, true)?,
                            Some(c) => {
                                control(c)?;
                                simple.word.push(c);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                '\\' => match self.peek(1) {
                    // Between words it only joins two lines; inside a word it glues text
                    // from two lines into one word.
                    Some('\n') if !simple.started => self.at += 2,
                    Some('\n') | None => return Err(Outside::Text),
                    Some(c) => {
                        control(c)?;
                        simple.started = true;
                        simple.plain = false;
                        simple.word.push(c);
                        self.at += 2;
                    }
                },
                '`' => return Err(Outside::Substitution),
                '$' => {
                    simple.started = true;
                    self.dollar(&mut simple, false)?;
                }
                '{' | '}' => {
                    // `{}` (what `find` and `xargs` fill in) and braces that hold no list
                    // are text; a brace alone is a group's.
                    let alone = !simple.started
                        && matches!(self.peek(1), None | Some(' ' | '\t' | '\n' | ';'));
                    if alone {
                        return Err(Outside::Group);
                    }
                    if c == '{' {
                        // Each one looks ahead through its word: a word of many is not read.
                        simple.braces += 1;
                        if simple.braces > MAX_BRACES {
                            return Err(Outside::Expansion);
                        }
                        let rest: String = self.chars[self.at + 1..]
                            .iter()
                            .take_while(|c| !matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&'))
                            .collect();
                        if let Some(close) = rest.find('}') {
                            let held = &rest[..close];
                            if held.contains(',') || held.contains("..") || held.contains('{') {
                                return Err(Outside::Expansion);
                            }
                        }
                    }
                    simple.started = true;
                    simple.word.push(c);
                    self.at += 1;
                }
                c => {
                    control(c)?;
                    simple.started = true;
                    simple.word.push(c);
                    self.at += 1;
                }
            }
        }
        self.end_word(&mut simple, &mut in_loop)?;
        self.end_command(&mut simple)?;
        if inside {
            // The `$(` was never closed.
            return Err(Outside::Open);
        }
        if in_loop || simple.looping != Loop::None {
            return Err(Outside::Block);
        }
        Ok(())
    }

    /// `$…` at `$`, outside quotes or inside double ones (`quoted`).
    fn dollar(&mut self, simple: &mut Simple, quoted: bool) -> Result<(), Outside> {
        simple.plain = false;
        match self.peek(1) {
            Some('(') if self.peek(2) == Some('(') => Err(Outside::Expansion),
            Some('(') => {
                if self.depth >= MAX_SUBSTITUTIONS {
                    return Err(Outside::Substitution);
                }
                self.at += 2;
                self.depth += 1;
                // The heredocs of the line around it are its own to end.
                let pending = std::mem::take(&mut self.pending);
                self.commands(true)?;
                if !self.pending.is_empty() {
                    return Err(Outside::Open);
                }
                self.pending = pending;
                self.depth -= 1;
                simple.word.push('$');
                Ok(())
            }
            Some('{') => {
                let name: String = self.chars[self.at + 2..]
                    .iter()
                    .take_while(|c| **c != '}')
                    .collect();
                let closed = self.chars.get(self.at + 2 + name.chars().count()) == Some(&'}');
                let plain =
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !closed || !plain {
                    return Err(Outside::Expansion);
                }
                self.at += name.chars().count() + 3;
                simple.word.push('$');
                Ok(())
            }
            // `$'…'` and `$"…"` outside quotes, `$[…]` anywhere. Inside double quotes a `$`
            // before a quote is a `$`.
            Some('\'' | '"') if !quoted => Err(Outside::Expansion),
            Some('[') => Err(Outside::Expansion),
            _ => {
                simple.word.push('$');
                self.at += 1;
                Ok(())
            }
        }
    }

    /// A redirect at `<` or `>`.
    fn redirect(&mut self, simple: &mut Simple, in_loop: &mut bool) -> Result<(), Outside> {
        // A number right before it is the file descriptor it redirects: 1 and 2 only.
        let numbered = simple.started
            && simple.plain
            && !simple.word.is_empty()
            && simple.word.chars().all(|c| c.is_ascii_digit());
        if numbered {
            if !matches!(simple.word.as_str(), "1" | "2") {
                return Err(Outside::Redirect);
            }
            simple.word.clear();
            simple.started = false;
        } else {
            self.end_word(simple, in_loop)?;
        }
        let rest: String = self.chars[self.at..].iter().take(4).collect();
        if rest.starts_with("<<<") {
            return Err(Outside::Heredoc);
        }
        if rest.starts_with("<<") {
            // Not for a descriptor of its own, and only after its program.
            if numbered {
                return Err(Outside::Redirect);
            }
            return self.heredoc(simple);
        }
        if rest.starts_with(">&") {
            // Only onto the screen's two: `>&1`, `>&2`.
            let onto = self.peek(2);
            let ends = matches!(
                self.peek(3),
                None | Some(' ' | '\t' | '\n' | ';' | '|' | '&' | ')')
            );
            if !(matches!(onto, Some('1' | '2')) && ends) {
                return Err(Outside::Redirect);
            }
            self.at += 3;
            return Ok(());
        }
        let length = if rest.starts_with(">>") { 2 } else { 1 };
        // `<` reads into the command's own input only: not `2<`.
        if rest.starts_with('<') && numbered {
            return Err(Outside::Redirect);
        }
        self.at += length;
        match self.peek(0) {
            // `>(…)`, `<(…)`, `>|`, `<>`, `<&`, `>>>`.
            Some('(' | '|' | '>' | '<' | '&') => Err(Outside::Redirect),
            _ => Ok(()),
        }
    }

    /// `<<` or `<<-` at its first `<`: the delimiter must be quoted, and the command's program
    /// must already stand before it.
    fn heredoc(&mut self, simple: &mut Simple) -> Result<(), Outside> {
        self.at += 2;
        let strip = self.peek(0) == Some('-');
        if strip {
            self.at += 1;
        }
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let mut delimiter = String::new();
        let mut quoted = false;
        loop {
            match self.peek(0) {
                None | Some(' ' | '\t' | '\n' | ';' | '|' | '&' | ')' | '<' | '>') => break,
                Some(quote @ ('\'' | '"')) => {
                    quoted = true;
                    self.at += 1;
                    loop {
                        match self.peek(0) {
                            None | Some('\n') => return Err(Outside::Open),
                            Some(c) if c == quote => break,
                            Some(c) => {
                                delimiter.push(c);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                Some('\\') => {
                    quoted = true;
                    match self.peek(1) {
                        None | Some('\n') => return Err(Outside::Open),
                        Some(c) => delimiter.push(c),
                    }
                    self.at += 2;
                }
                Some('$' | '`' | '(') => return Err(Outside::Heredoc),
                Some(c) => {
                    delimiter.push(c);
                    self.at += 1;
                }
            }
        }
        let Some(program) = simple.program.clone() else {
            return Err(Outside::Heredoc);
        };
        if !quoted || delimiter.is_empty() {
            return Err(Outside::Heredoc);
        }
        self.fed.push(program);
        self.pending.push((delimiter, strip));
        Ok(())
    }

    /// The texts of the heredocs opened on the line that just ended: each runs to a line that
    /// is its delimiter and nothing else.
    fn heredoc_bodies(&mut self) -> Result<(), Outside> {
        for (delimiter, strip) in std::mem::take(&mut self.pending) {
            loop {
                if self.at >= self.chars.len() {
                    return Err(Outside::Open);
                }
                let end = self.chars[self.at..]
                    .iter()
                    .position(|c| *c == '\n')
                    .map_or(self.chars.len(), |offset| self.at + offset);
                let line: String = self.chars[self.at..end].iter().collect();
                self.at = (end + 1).min(self.chars.len());
                let line = if strip {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if line == delimiter {
                    break;
                }
                if end >= self.chars.len() {
                    return Err(Outside::Open);
                }
            }
        }
        Ok(())
    }

    /// The word being read ends: the first one that is no assignment is the command's
    /// program, and the words that open a block are not read.
    fn end_word(&mut self, simple: &mut Simple, in_loop: &mut bool) -> Result<(), Outside> {
        if !simple.started {
            return Ok(());
        }
        let word = std::mem::take(&mut simple.word);
        let plain = std::mem::replace(&mut simple.plain, true);
        simple.started = false;
        simple.braces = 0;
        match simple.looping {
            Loop::Name => {
                let name = plain
                    && !word.is_empty()
                    && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !word.starts_with(|c: char| c.is_ascii_digit());
                if !name {
                    return Err(Outside::Block);
                }
                simple.looping = Loop::In;
                return Ok(());
            }
            Loop::In => {
                if !(plain && word == "in") {
                    return Err(Outside::Block);
                }
                simple.looping = Loop::Items;
                return Ok(());
            }
            Loop::Items => {
                // Plain words only: nothing the shell fills in or matches against files.
                let item = !word.is_empty()
                    && word
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_./:@%+=,-".contains(c));
                if !(plain && item) {
                    return Err(Outside::Block);
                }
                return Ok(());
            }
            Loop::Do => {
                if !(plain && word == "do") {
                    return Err(Outside::Block);
                }
                simple.looping = Loop::Body;
                *in_loop = true;
                return Ok(());
            }
            Loop::None | Loop::Body => {}
        }
        if simple.program.is_some() {
            return Ok(());
        }
        if plain {
            // `NAME=value` before a command, or alone.
            let name: String = word
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let after = &word[name.len()..];
            let assigns = !name.is_empty()
                && !name.starts_with(|c: char| c.is_ascii_digit())
                && (after.starts_with('=') || after.starts_with("+="));
            if assigns {
                return Ok(());
            }
            match word.as_str() {
                // Runs the command and says how long it took.
                "time" => return Ok(()),
                "for" => {
                    // One deep, and not inside a `$(…)` of a loop's own line.
                    if *in_loop {
                        return Err(Outside::Block);
                    }
                    simple.looping = Loop::Name;
                    return Ok(());
                }
                "done" if *in_loop => {
                    *in_loop = false;
                    simple.looping = Loop::None;
                    simple.program = Some(word);
                    return Ok(());
                }
                "if" | "then" | "else" | "elif" | "fi" | "while" | "until" | "do" | "done"
                | "select" | "case" | "esac" | "in" | "[[" | "]]" | "coproc" => {
                    return Err(Outside::Block)
                }
                "function" | "!" | "{" | "}" => return Err(Outside::Group),
                _ => {}
            }
        }
        simple.program = Some(word.to_ascii_lowercase());
        Ok(())
    }

    /// The command being read ends.
    fn end_command(&mut self, simple: &mut Simple) -> Result<(), Outside> {
        match simple.looping {
            // `for x in a b c` ended: `do` comes next.
            Loop::Items => simple.looping = Loop::Do,
            Loop::Name | Loop::In => return Err(Outside::Block),
            // A new line or a `;` may stand before `do`.
            Loop::Do | Loop::None | Loop::Body => {}
        }
        simple.program = None;
        Ok(())
    }
}

/// A control character other than a tab or a new line is not read.
fn control(c: char) -> Result<(), Outside> {
    if c.is_control() && !matches!(c, '\t' | '\n') {
        Err(Outside::Text)
    } else {
        Ok(())
    }
}
