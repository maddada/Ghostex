//! The part of the shell's grammar Autopilot reads in full. A command line that holds anything
//! outside it is never approved, whatever the reader (reader.rs) makes of it.
//!
//! CDXC:Autopilot 2026-12-01 WHY:
//! Six security reviews of the limit reader each found a construct it half-understood and let through (a `case` pattern guessed from a `)` inside quotes, a list assignment holding a `$(…)`, a group that took a pipe before the shell inside it, a heredoc whose end the two readers placed on different lines). Following more of the shell did not converge, so the shape is turned round: this file lists what is read, and the rest is declined with its reason (autopilot_answers.rs, the user's decision of 2026-12-01 on commands that cannot be read). It is a scanner of its own on purpose, small enough to check by eye, and it never looks at what the reader found.
//! Two readers of one text can disagree, and every disagreement was a way through. So this one refuses what the two could read differently (a backslash at a line's end outside single quotes, a heredoc delimiter that is anything but a quoted run of letters, digits and `_`, any brace but `{}`, `@{…}` and `^{…}` with plain text in them), and it lists the commands it saw, each by its first word, how many words it has and how many files its redirects write ([`Shape`]). The rules compare that list with the reader's (asked.rs, and reader.rs for a script a shell is handed with `-c`): a difference declines the command.
//! What is read: simple commands; `|`, `&&`, `||`, `;`, `&` and new lines between them; words made of plain text, `'…'`, `"…"`, a backslash before a character, `$NAME`, `${NAME}` and the shell's own `$?`, `$!`, `$$`, `$#`, `$@`, `$*`, `$1`; the redirects `>`, `>>`, `<`, `2>`, `2>>`, `&>`, `&>>`, `>&1`, `>&2`, `2>&1`, `1>&2`; `{}`, `@{…}` and `^{…}` (`stash@{0}`, `v1^{commit}`); `time` before a command. Three larger forms are kept because agents use them all the time and each is read whole: `$(…)` whose inside is itself this grammar (its commands are judged like any other); `for NAME in plain words; do …; done`, one deep anywhere in the text, with no pipe into or out of it and no redirect on its `done`, its body this grammar; and a heredoc whose delimiter is quoted, so the shell changes nothing in it, handed to a program that is no shell and no interpreter (asked.rs holds that list).
//! What is not: `if`, `while`, `until`, `select`, `case`, `[[`, functions, `( )` and `{ }` groups, lists (`NAME=(…)`), backticks, `<(…)`, `>(…)`, `$((…))`, `${NAME…}` with anything after the name, `$'…'`, `{a,b}` and `{a..b}`, here-strings, a heredoc the shell fills in, any other redirect, `!` before a command, a comment, a control character. And by its names: a name given to `export`, `declare`, `typeset`, `local`, `readonly`, `env`, `sudo` or a `for` that is not written out as a plain name, or is one the shell, git or a known program reads for itself (names.rs `protected_name`); any option of the declaring builtins but `-x`, `-r` and `-g`; `printf` whose first word is an option or is filled in; a value that holds a list's index with a `$(…)` in it as text.
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits/asked.rs (where it gates the rules), server/src/server/autopilot_limit_words/reader.rs (`shapes`, and `nested` for a shell's `-c` text), server/src/server/autopilot_limit_words/unread.rs (what the agent is told).

use super::names::{protected_name, protected_setting};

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
    /// A comment, a control character, a line carried on with a backslash.
    Text,
    /// A protected name set, or looped over.
    Setting,
    /// A name that is not written out, or an option of a declaring builtin that is not read.
    Builtin,
}

impl Outside {
    /// What the agent is told of it (unread.rs).
    pub(in crate::server) fn unread(self) -> super::unread::Unread {
        use super::unread::Unread;
        match self {
            Self::Open => Unread::Open,
            Self::Substitution => Unread::Substitution,
            Self::Block => Unread::Block,
            Self::Group => Unread::Group,
            Self::Heredoc => Unread::Heredoc,
            Self::Expansion => Unread::Expansion,
            Self::Redirect => Unread::Redirect,
            Self::Text => Unread::Text,
            Self::Setting => Unread::Setting,
            Self::Builtin => Unread::Eval,
        }
    }
}

/// One simple command as the grammar saw it, for comparing with the reader's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::server) struct Shape {
    /// Its first word that is no assignment and none of `time` and `do`; empty when that word
    /// holds something the shell fills in, or there is none.
    pub first: String,
    /// That word holds something the shell fills in.
    pub expands: bool,
    /// How many words it has, the files of its redirects aside.
    pub words: usize,
    /// How many files its redirects write.
    pub writes: usize,
}

/// What the grammar makes of a command line.
#[derive(Debug, Default)]
pub(in crate::server) struct Grammar {
    /// The first thing outside the grammar, if any.
    pub outside: Option<Outside>,
    /// The program of every command a quoted heredoc is handed to, lowercased, as written.
    pub fed: Vec<String>,
    /// Every simple command, in the order each ends.
    pub shapes: Vec<Shape>,
}

/// Whether the shell that runs a command here may be bash 3.2, which macOS still ships as
/// `/bin/bash` (what `bash -lc` runs there). It finds the `)` that ends a `$(…)` by counting
/// quotes and brackets through the text of a heredoc inside it, and skips what follows a `#`
/// there, so with an apostrophe, a bracket or a `#` in that text it ends the `$(…)` somewhere
/// else than this scanner and newer shells do. Elsewhere the shells in use read the heredoc first, and the usual
/// `git commit -m "$(cat <<'EOF' … EOF)"` stays read whatever its message holds.
const OLD_BASH: bool = cfg!(any(target_os = "macos", target_os = "ios"));

/// How deep `$(…)` may nest.
const MAX_SUBSTITUTIONS: usize = 3;

/// Reads `text` against the grammar.
pub(in crate::server) fn grammar(text: &str) -> Grammar {
    let chars: Vec<char> = text.chars().collect();
    let mut scan = Scan {
        chars: &chars,
        at: 0,
        fed: Vec::new(),
        pending: Vec::new(),
        depth: 0,
        loops: 0,
        shapes: Vec::new(),
    };
    let outside = match scan.commands(false) {
        Ok(()) if !scan.pending.is_empty() => Some(Outside::Open),
        Ok(()) => None,
        Err(outside) => Some(outside),
    };
    Grammar {
        outside,
        fed: scan.fed,
        shapes: scan.shapes,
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

/// What a command's first word makes of the words after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    /// `export`, `declare`, `typeset`, `local`, `readonly`: every word is a name it sets.
    Declares,
    /// `env`: names it sets, up to the program it runs.
    Env {
        inner: bool,
        value_next: bool,
    },
    /// `sudo`, `doas`: a `NAME=value` among their words is set for the program.
    Sets,
    /// `printf`: its first word may be `-v`.
    Printf {
        first: bool,
    },
}

struct Scan<'a> {
    chars: &'a [char],
    at: usize,
    fed: Vec<String>,
    /// The heredocs whose text starts at the next new line: the delimiter, and whether tabs
    /// before it are dropped (`<<-`).
    pending: Vec<(String, bool)>,
    depth: usize,
    /// How many plain `for` loops are open, in this text and every `$(…)` around this point.
    loops: usize,
    shapes: Vec<Shape>,
}

/// One simple command as it is read.
struct Simple {
    /// Its program, once its first word that is no assignment ended.
    program: Option<String>,
    kind: Kind,
    /// The word being read: its text, whether it has started, how many of its first characters
    /// are plain (unquoted, no backslash, nothing filled in), and where the first thing the
    /// shell fills in stands.
    word: String,
    started: bool,
    lead: usize,
    leading: bool,
    filled: Option<usize>,
    /// The next word is the file of a redirect: no word of the command.
    target_next: bool,
    /// Where the plain `for` being read stands.
    looping: Loop,
    /// The command is the `done` of a loop.
    done: bool,
    /// It reads what the command before the `|` wrote.
    piped: bool,
    shape: Shape,
    /// Its first word for the shape is set.
    named: bool,
    /// `time` stands right before the word being read.
    timed: bool,
}

impl Simple {
    fn new(looping: Loop, piped: bool) -> Self {
        Self {
            program: None,
            kind: Kind::Plain,
            word: String::new(),
            started: false,
            lead: 0,
            leading: true,
            filled: None,
            target_next: false,
            looping,
            done: false,
            piped,
            shape: Shape::default(),
            named: false,
            timed: false,
        }
    }

    /// A plain character of the word.
    fn plain(&mut self, c: char) {
        self.started = true;
        self.word.push(c);
        if self.leading {
            self.lead += 1;
        }
    }

    /// A character from quotes or after a backslash.
    fn quoted(&mut self, c: char) {
        self.started = true;
        self.leading = false;
        self.word.push(c);
    }

    /// Something the shell fills in stands here.
    fn fills(&mut self) {
        self.started = true;
        self.leading = false;
        self.filled.get_or_insert(self.word.chars().count());
        self.word.push('$');
    }
}

/// What ended a command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Pipe,
    Other,
}

impl Scan<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads commands to the end of the text, or to the `)` that closes a `$(`.
    fn commands(&mut self, inside: bool) -> Result<(), Outside> {
        let mut simple = Simple::new(Loop::None, false);
        // Whether a plain `for` of this text is in its body.
        let mut in_loop = false;
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' => {
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.at += 1;
                }
                '\n' => {
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple, End::Other)?;
                    self.at += 1;
                    self.heredoc_bodies()?;
                }
                ';' => {
                    if matches!(self.peek(1), Some(';' | '&')) {
                        return Err(Outside::Block);
                    }
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple, End::Other)?;
                    self.at += 1;
                }
                '|' => {
                    if self.peek(1) == Some('&') {
                        return Err(Outside::Redirect);
                    }
                    self.end_word(&mut simple, &mut in_loop)?;
                    let or = self.peek(1) == Some('|');
                    self.end_command(&mut simple, if or { End::Other } else { End::Pipe })?;
                    self.at += if or { 2 } else { 1 };
                }
                '&' => {
                    // `&>file` and `&>>file` are redirects; `&&` and `&` end a command.
                    if self.peek(1) == Some('>') {
                        self.end_word(&mut simple, &mut in_loop)?;
                        if simple.done {
                            return Err(Outside::Block);
                        }
                        self.at += if self.peek(2) == Some('>') { 3 } else { 2 };
                        if matches!(self.peek(0), Some('(' | '&' | '|' | '>' | '<')) {
                            return Err(Outside::Redirect);
                        }
                        simple.target_next = true;
                        simple.shape.writes += 1;
                    } else {
                        self.end_word(&mut simple, &mut in_loop)?;
                        self.end_command(&mut simple, End::Other)?;
                        self.at += if self.peek(1) == Some('&') { 2 } else { 1 };
                    }
                }
                '>' | '<' => self.redirect(&mut simple, &mut in_loop)?,
                ')' if inside => {
                    self.end_word(&mut simple, &mut in_loop)?;
                    self.end_command(&mut simple, End::Other)?;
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
                    simple.leading = false;
                    self.at += 1;
                    loop {
                        match self.peek(0) {
                            None => return Err(Outside::Open),
                            Some('\'') => break,
                            Some(c) => {
                                control(c)?;
                                simple.quoted(c);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                '"' => {
                    simple.started = true;
                    simple.leading = false;
                    self.at += 1;
                    loop {
                        match self.peek(0) {
                            None => return Err(Outside::Open),
                            Some('"') => break,
                            Some('\\') => {
                                match self.peek(1) {
                                    None => return Err(Outside::Open),
                                    // The shell drops both and reads on as one line: what
                                    // follows may then mean something else (`$\` + `(…)`).
                                    Some('\n') => return Err(Outside::Text),
                                    // Only these four are taken from the backslash.
                                    Some(c @ ('"' | '\\' | '$' | '`')) => simple.quoted(c),
                                    Some(c) => {
                                        control(c)?;
                                        simple.quoted('\\');
                                        simple.quoted(c);
                                    }
                                }
                                self.at += 2;
                            }
                            Some('`') => return Err(Outside::Substitution),
                            Some('$') => self.dollar(&mut simple, true)?,
                            Some(c) => {
                                control(c)?;
                                simple.quoted(c);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                '\\' => match self.peek(1) {
                    // A line carried on: where the next one starts reading is what two
                    // readers get wrong, between words as inside one (`>\` + `|`).
                    Some('\n') | None => return Err(Outside::Text),
                    Some(c) => {
                        control(c)?;
                        simple.quoted(c);
                        self.at += 2;
                    }
                },
                '`' => return Err(Outside::Substitution),
                '$' => {
                    simple.started = true;
                    self.dollar(&mut simple, false)?;
                }
                '{' => {
                    // A brace alone is a group's. In a word only `{}` (what `find` and `xargs`
                    // fill in) and git's `@{…}` and `^{…}` (`stash@{0}`, `v1^{commit}`) are text.
                    if self.peek(1) == Some('}') {
                        simple.plain('{');
                        simple.plain('}');
                        self.at += 2;
                    } else if simple.started && simple.word.ends_with(['@', '^']) {
                        let held: String = self.chars[self.at + 1..]
                            .iter()
                            .take_while(|c| c.is_ascii_alphanumeric() || "^~_.+-".contains(**c))
                            .collect();
                        let length = held.chars().count();
                        // `@{1..3}` is a range the shell makes three words of.
                        if self.chars.get(self.at + 1 + length) != Some(&'}') || held.contains("..")
                        {
                            return Err(Outside::Expansion);
                        }
                        simple.plain('{');
                        for c in held.chars() {
                            simple.plain(c);
                        }
                        simple.plain('}');
                        self.at += length + 2;
                    } else if simple.started {
                        return Err(Outside::Expansion);
                    } else {
                        return Err(Outside::Group);
                    }
                }
                '}' => {
                    return Err(if simple.started {
                        Outside::Expansion
                    } else {
                        Outside::Group
                    })
                }
                c => {
                    control(c)?;
                    simple.plain(c);
                    self.at += 1;
                }
            }
        }
        self.end_word(&mut simple, &mut in_loop)?;
        self.end_command(&mut simple, End::Other)?;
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
                let start = self.at;
                self.commands(true)?;
                if !self.pending.is_empty() {
                    return Err(Outside::Open);
                }
                // With one still to come, a new line inside the `$(…)` may be where a shell
                // starts reading its text.
                if !pending.is_empty() && self.chars[start..self.at].contains(&'\n') {
                    return Err(Outside::Heredoc);
                }
                self.pending = pending;
                self.depth -= 1;
                simple.fills();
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
                simple.fills();
                Ok(())
            }
            // `$'…'` and `$"…"` outside quotes, `$[…]` anywhere. Inside double quotes a `$`
            // before a quote is a `$`.
            Some('\'' | '"') if !quoted => Err(Outside::Expansion),
            Some('[') => Err(Outside::Expansion),
            // A name, or one of the shell's own (`$?`, `$1`, `$@`).
            Some(c) if c.is_ascii_alphanumeric() || "_?!$#@*-".contains(c) => {
                simple.fills();
                self.at += 1;
                Ok(())
            }
            // A `$` that stands for itself.
            _ => {
                if quoted {
                    simple.quoted('$');
                } else {
                    simple.plain('$');
                }
                self.at += 1;
                Ok(())
            }
        }
    }

    /// A redirect at `<` or `>`.
    fn redirect(&mut self, simple: &mut Simple, in_loop: &mut bool) -> Result<(), Outside> {
        // A number right before it is the file descriptor it redirects: 1 and 2 only.
        let numbered = simple.started
            && simple.lead == simple.word.chars().count()
            && !simple.word.is_empty()
            && simple.word.chars().all(|c| c.is_ascii_digit());
        if numbered {
            if !matches!(simple.word.as_str(), "1" | "2") {
                return Err(Outside::Redirect);
            }
            simple.word.clear();
            simple.started = false;
            simple.lead = 0;
            simple.leading = true;
        } else {
            self.end_word(simple, in_loop)?;
        }
        // The `done` of a loop takes none: what it reads or writes is the body's.
        if simple.done || simple.target_next {
            return Err(if simple.done {
                Outside::Block
            } else {
                Outside::Redirect
            });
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
        let writes = rest.starts_with('>');
        let length = if rest.starts_with(">>") { 2 } else { 1 };
        // `<` reads into the command's own input only: not `2<`.
        if !writes && numbered {
            return Err(Outside::Redirect);
        }
        self.at += length;
        match self.peek(0) {
            // `>(…)`, `<(…)`, `>|`, `<>`, `<&`, `>>>`.
            Some('(' | '|' | '>' | '<' | '&') => Err(Outside::Redirect),
            _ => {
                simple.target_next = true;
                simple.shape.writes += usize::from(writes);
                Ok(())
            }
        }
    }

    /// `<<` or `<<-` at its first `<`: the delimiter is a run of letters, digits and `_` in
    /// one pair of quotes and nothing else, and the command's program already stands before it.
    fn heredoc(&mut self, simple: &mut Simple) -> Result<(), Outside> {
        self.at += 2;
        let strip = self.peek(0) == Some('-');
        if strip {
            self.at += 1;
        }
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let Some(quote @ ('\'' | '"')) = self.peek(0) else {
            return Err(Outside::Heredoc);
        };
        self.at += 1;
        let delimiter: String = self.chars[self.at..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
            .collect();
        self.at += delimiter.chars().count();
        let ends = matches!(
            self.peek(1),
            None | Some(' ' | '\t' | '\n' | ';' | '|' | '&' | ')' | '<' | '>')
        );
        if delimiter.is_empty() || self.peek(0) != Some(quote) || !ends {
            return Err(Outside::Heredoc);
        }
        self.at += 1;
        let Some(program) = simple.program.clone() else {
            return Err(Outside::Heredoc);
        };
        self.fed.push(program);
        self.pending.push((delimiter, strip));
        Ok(())
    }

    /// The texts of the heredocs opened on the line that just ended: each runs to a line that
    /// is its delimiter and nothing else. Where an old bash may run the command ([`OLD_BASH`]),
    /// the text of one inside a `$(…)` holds no quote, backtick, backslash, `$`, `#` or bracket.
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
                if self.depth > 0 {
                    // Some shells end the text at its delimiter with the `)` right after it.
                    if line
                        .strip_prefix(delimiter.as_str())
                        .is_some_and(|rest| rest.starts_with(')'))
                    {
                        return Err(Outside::Heredoc);
                    }
                    // No bracket at all, paired or not: a `#` before one makes that shell
                    // skip it, so counting them the way it does is not attempted.
                    if OLD_BASH && line.contains(['\'', '"', '`', '\\', '$', '#', '(', ')']) {
                        return Err(Outside::Heredoc);
                    }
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
        let length = word.chars().count();
        let plain = simple.lead == length;
        let lead = std::mem::take(&mut simple.lead);
        let filled = simple.filled.take();
        simple.started = false;
        simple.leading = true;
        // zsh puts the path of the program `name` where a word is `=name`, wherever the word
        // stands: a program, a word handed to one, the file of a redirect.
        if lead >= 1
            && word.starts_with('=')
            && word[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        {
            return Err(Outside::Expansion);
        }
        if std::mem::take(&mut simple.target_next) {
            // The file of a redirect.
            return Ok(());
        }
        simple.shape.words += 1;
        // `NAME`, and whether a plain `=` or `+=` follows it.
        let name: String = word
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let named = !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit());
        let after = &word[name.len()..];
        let sets = after.starts_with('=') || after.starts_with("+=");
        // The name and its `=` are written out: nothing quoted or filled in before them.
        let literal =
            named && lead >= name.len() + usize::from(sets) + usize::from(after.starts_with("+="));
        // A value that holds a list's index with a `$(…)` or a backtick in it as text: set to a
        // name bash works out as arithmetic (`OPTIND`, `HISTCMD`, one declared so earlier),
        // the index is worked out and what it holds runs, out of single quotes too.
        if named && sets && indexed(&word) {
            return Err(Outside::Expansion);
        }
        match simple.looping {
            Loop::Name => {
                if !(plain && named && name.len() == length) {
                    return Err(Outside::Block);
                }
                if protected_name(&name) {
                    return Err(Outside::Setting);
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
            return self.argument(simple, &word, &name, named, sets, filled);
        }
        // `time -p`: which word it then runs is the shell's to say, and `!` may follow.
        if std::mem::take(&mut simple.timed) && (word.starts_with('-') || filled == Some(0)) {
            return Err(Outside::Builtin);
        }
        // `NAME[…]=value` sets a list's item, and a plain name's value where it holds none.
        if named && lead > name.len() && after.starts_with('[') && after.contains("]=")
            || named && lead > name.len() && after.starts_with('[') && after.contains("]+=")
        {
            return Err(Outside::Expansion);
        }
        // `NAME=value` before a command, or alone: the name is written out, the value may
        // be quoted or filled in.
        if literal && sets {
            if protected_setting(&name, value_of(&word)) {
                return Err(Outside::Setting);
            }
            return Ok(());
        }
        if plain {
            match word.as_str() {
                // Runs the command and says how long it took.
                "time" => {
                    simple.timed = true;
                    return Ok(());
                }
                "for" => {
                    // One deep in the whole text, and no command's output piped into it.
                    if self.loops > 0 || simple.piped {
                        return Err(Outside::Block);
                    }
                    self.loops += 1;
                    simple.looping = Loop::Name;
                    simple.shape.first = word;
                    simple.named = true;
                    return Ok(());
                }
                "done" if *in_loop => {
                    *in_loop = false;
                    self.loops -= 1;
                    simple.looping = Loop::None;
                    simple.done = true;
                    simple.shape.first = word.clone();
                    simple.named = true;
                    simple.program = Some(word);
                    return Ok(());
                }
                "if" | "then" | "else" | "elif" | "fi" | "while" | "until" | "do" | "done"
                | "select" | "case" | "esac" | "in" | "[[" | "]]" | "coproc" => {
                    return Err(Outside::Block)
                }
                "function" | "!" | "{" | "}" => return Err(Outside::Group),
                // zsh's words before a command (`- name`, `noglob name`): the program is
                // the word after them.
                "-" | "noglob" | "nocorrect" => return Err(Outside::Builtin),
                _ => {}
            }
        }
        // zsh puts the path of the program `name` where a word is `=name`.
        if word.starts_with('=') {
            return Err(Outside::Expansion);
        }
        if !simple.named {
            simple.named = true;
            simple.shape.expands = filled.is_some();
            if filled.is_none() {
                simple.shape.first = word.clone();
            }
        }
        let lower = word.to_ascii_lowercase();
        simple.kind = match lower.rsplit('/').next().unwrap_or(&lower) {
            "export" | "declare" | "typeset" | "local" | "readonly" => Kind::Declares,
            "env" => Kind::Env {
                inner: false,
                value_next: false,
            },
            "sudo" | "doas" => Kind::Sets,
            "printf" => Kind::Printf { first: true },
            _ => Kind::Plain,
        };
        simple.program = Some(lower);
        Ok(())
    }

    /// A word after the command's program: the names a declaring builtin, `env` or `sudo` is
    /// given must be written out and none the shell or a program reads for itself.
    fn argument(
        &mut self,
        simple: &mut Simple,
        word: &str,
        name: &str,
        named: bool,
        sets: bool,
        filled: Option<usize>,
    ) -> Result<(), Outside> {
        // Something the shell fills in before any `=`: the name itself is not in the text.
        let equals = word.chars().position(|c| c == '=');
        let name_filled = match (filled, equals) {
            (Some(at), Some(equals)) => at < equals,
            (Some(_), None) => true,
            (None, _) => false,
        };
        // The same for a value handed to a builtin that sets names, or to `env`.
        if !matches!(simple.kind, Kind::Plain | Kind::Printf { .. }) && indexed(word) {
            return Err(Outside::Expansion);
        }
        match &mut simple.kind {
            Kind::Plain => Ok(()),
            Kind::Declares => {
                if word.starts_with('-') {
                    // Not `-i` (the value is worked out as arithmetic, which runs what it
                    // holds), `-n` (a name for another), `-f`, `-a`, `-A`.
                    return if filled.is_none()
                        && matches!(word, "-x" | "-r" | "-g" | "-xr" | "-rx" | "--")
                    {
                        Ok(())
                    } else {
                        Err(Outside::Builtin)
                    };
                }
                // The builtin is handed the word with its quotes gone: `"NAME=value"` sets
                // `NAME` too. What must be in the text is the name.
                if name_filled || !named || !(sets || name.len() == word.len()) {
                    return Err(Outside::Builtin);
                }
                if protected_setting(name, value_of(word)) {
                    return Err(Outside::Setting);
                }
                Ok(())
            }
            Kind::Env { inner, value_next } => {
                if *inner {
                    return Ok(());
                }
                if std::mem::take(value_next) {
                    return Ok(());
                }
                if word.starts_with('-') && filled != Some(0) {
                    *value_next = matches!(
                        word,
                        "-u" | "-C"
                            | "-S"
                            | "-a"
                            | "--unset"
                            | "--chdir"
                            | "--split-string"
                            | "--argv0"
                    );
                    return Ok(());
                }
                // A word that is all filled in is the program, as far as the text says: the
                // reader judges it by the value it knows, or declines it as a program that is
                // not written out.
                if let Some(equals) = equals {
                    // `env` is handed the word with its quotes gone: the name is what stands
                    // before its first `=`, whatever that is.
                    let set: String = word.chars().take(equals).collect();
                    if name_filled {
                        return Err(Outside::Builtin);
                    }
                    if protected_setting(&set, value_of(word)) {
                        return Err(Outside::Setting);
                    }
                    return Ok(());
                }
                // The program it runs: the words after it are that program's.
                *inner = true;
                Ok(())
            }
            Kind::Sets => {
                if equals.is_some() && name_filled {
                    return Err(Outside::Builtin);
                }
                let set: String = word.chars().take(equals.unwrap_or_default()).collect();
                if protected_setting(&set, value_of(word)) {
                    return Err(Outside::Setting);
                }
                Ok(())
            }
            Kind::Printf { first } => {
                // `-v NAME` sets a variable; a first word that is filled in may be `-v`.
                // `--` ends its options: the word after it is what it prints.
                let first = std::mem::take(first);
                if first && filled.is_none() && word == "--" {
                    return Ok(());
                }
                if first && (word.starts_with('-') || filled == Some(0)) {
                    return Err(Outside::Builtin);
                }
                Ok(())
            }
        }
    }

    /// The command being read ends.
    fn end_command(&mut self, simple: &mut Simple, end: End) -> Result<(), Outside> {
        if simple.target_next {
            // A redirect with no file.
            return Err(Outside::Redirect);
        }
        // A loop takes no pipe: its `done` hands nothing on, and nothing is piped into it
        // (see `for` in `end_word`).
        if simple.done && end == End::Pipe {
            return Err(Outside::Block);
        }
        let looping = match simple.looping {
            // `for x in a b c` ended: `do` comes next.
            Loop::Items => Loop::Do,
            Loop::Name | Loop::In => return Err(Outside::Block),
            // A new line or a `;` may stand before `do`.
            other => other,
        };
        let shape = std::mem::take(&mut simple.shape);
        let empty = shape.words == 0 && shape.writes == 0;
        if !empty {
            self.shapes.push(shape);
        }
        // A new line right after a `|` carries the pipe on.
        let piped = end == End::Pipe || (empty && simple.piped);
        *simple = Simple::new(looping, piped);
        Ok(())
    }
}

/// Whether a word sets a value that holds a `[` together with a `$(` or a backtick as text.
fn indexed(word: &str) -> bool {
    let value = value_of(word);
    value.contains('[') && (value.contains("$(") || value.contains('`'))
}

/// What follows a word's first `=`: the value it sets, with a `$` where the shell fills
/// something in.
fn value_of(word: &str) -> &str {
    word.split_once('=').map_or("", |(_, value)| value)
}

/// A control character other than a tab or a new line is not read.
fn control(c: char) -> Result<(), Outside> {
    if c.is_control() && !matches!(c, '\t' | '\n') {
        Err(Outside::Text)
    } else {
        Ok(())
    }
}
