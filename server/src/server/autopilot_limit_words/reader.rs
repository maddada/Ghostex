//! Reads a shell command into the commands and words in it, for Autopilot's hard limits
//! (autopilot_hard_limits.rs).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The Safe steps reader (autopilot_safe_command.rs) refuses whatever runs another command or writes a file (`$(…)`, a backtick, a redirect, a bracket), which is right for an allow list and wrong here: on All but limits those commands are approved, so the hard limits have to be found inside them. This reader follows them instead: the commands inside `$(…)`, backticks, `<(…)`, brackets and `${…}` are read too, a redirect and its file are left out of the words, a heredoc's text and a quoted word holding spaces are read as commands as well (a shell handed them would run them), and `{a,b}` is expanded. Text a shell on the same line certainly runs (the words after its `-c`, what `eval`, `trap`, `watch` or `env -S` is given, `bash <<EOF`, `bash <<< '…'`, `echo '…' | cat | sh`) is read with the same care as the command line itself; any other quoted text only for a limit written out in it, so a commit message or a search pattern is never the reason a command waits. It never refuses a command for what it does; it says the read is not whole only when it cannot follow the text to its end (a quote, a `$(` or a `${` left open, a backtick without its pair, nesting too deep, a command a shell is handed encoded).
//! A word is what the shell makes of it, so three things a shell does before a command sees its words are followed too. A variable the command line itself sets once to plain text (`W=sub; git -C $W push`) is put in where it is used, split at its spaces when it stands outside quotes; any other variable leaves its word marked as one the shell may change, and as one it may split or drop when it stands outside quotes, for the rules to judge. A value is put in only where the command that set it surely ran before the use (variables.rs, `Place`): not after `false &&`, not out of a bracket or a block, so a word left open still waits for the user. The text is then read a second time with every value it gives, wherever it is set, and the limits either reading crosses count: the first says what surely happens, the second what may. A `cd` moves where the commands after it run, and every command carries that folder, so a path written after it can be placed. And what one command of a pipeline writes is what the next ones read.
//!
//! SEE-ALSO: server/src/server/autopilot_safe_command.rs (the strict reader of the allow list).

use std::collections::HashMap;
use std::rc::Rc;

use super::braces::expand_braces;
use super::folders::{is_folder, Cwd};
use super::variables::{Assigned, Ends, Facts, Place};

/// How deep a quoted command inside a quoted command is followed (`bash -c "bash -c '…'"`).
const MAX_DEPTH: usize = 5;

/// How deep `$(…)` and `${…}` inside one another are followed.
const MAX_NESTING: usize = 32;

/// One word of a command, its quotes removed.
#[derive(Debug, Clone, Default)]
pub(in crate::server) struct Word {
    pub text: String,
    /// The shell may change it before the command sees it: `$…`, a substitution, `*`, `?`,
    /// `[…]`, a `{a..b}` range.
    pub expands: bool,
    /// What it changes stands outside quotes, so the shell may make several words of it, or none.
    pub splits: bool,
}

/// One command: the words between two separators.
#[derive(Debug, Default)]
pub(in crate::server) struct Command {
    pub words: Vec<Word>,
    /// The files its redirects write (`> file`, `>> file`, `&> file`, `<> file`).
    pub writes: Vec<Word>,
    /// The text it is handed to read: a heredoc's body on its line, what follows `<<<`, the
    /// words of the commands that pipe into it.
    pub input: Vec<String>,
    /// Read out of a quoted word, a heredoc or a redirect's text: it runs only when something
    /// hands that text to a shell.
    pub quoted: bool,
    /// The folder it runs in.
    pub cwd: Cwd,
}

/// Everything read from one command line.
#[derive(Debug)]
pub(in crate::server) struct Reading {
    pub commands: Vec<Command>,
    /// False when the reader could not follow the text to its end.
    pub whole: bool,
}

/// How often a text is read again with what the reading before learned about its variables
/// (`A=x; B=$A/y; C=$B/z` takes one reading a link).
const MAX_PASSES: usize = 4;

/// Reads `text` the way a POSIX shell splits it. It is read once to learn which variables the
/// text itself sets, then again with those put in where they are used, until a reading learns
/// nothing new.
pub(in crate::server) fn read(text: &str) -> Reading {
    let chars: Vec<char> = text.chars().collect();
    let reader = settled(&chars, Facts::default());
    let mut reading = Reading {
        whole: reader.whole,
        commands: reader.out,
    };
    // A value counts above only where the command that set it surely ran and nothing may have
    // changed it since, so that a word left open waits for the user. What the text sets still
    // shows what the command may do (`case x in x) S=push; git $S;; esac`), so it is read once
    // more with every value it gives, wherever it is set, and the limits either reading
    // crosses count.
    if !reader.assigned.is_empty() {
        let trusting = Facts {
            trusting: true,
            ..Facts::default()
        };
        let mut reader = settled(&chars, trusting);
        reading.whole &= reader.whole;
        reading.commands.append(&mut reader.out);
    }
    reading
}

/// Reads the text again and again with what the reading before learned, until one learns
/// nothing new.
fn settled(chars: &[char], facts: Facts) -> Reader<'_> {
    let mut reader = pass(chars, Rc::new(facts));
    for _ in 1..MAX_PASSES {
        let learned = reader.learned();
        if learned == *reader.facts {
            break;
        }
        reader = pass(chars, Rc::new(learned));
    }
    reader
}

fn pass(chars: &[char], facts: Rc<Facts>) -> Reader<'_> {
    let mut reader = Reader::new(chars, 0, false, Cwd::Start, facts);
    reader.commands(None);
    reader.heredoc_bodies();
    reader
}

/// The word being read: its characters, each marked when a quote or a backslash made it literal.
#[derive(Default)]
pub(super) struct Building {
    chars: Vec<(char, bool)>,
    expands: bool,
    splits: bool,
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
pub(super) enum Next {
    Word,
    /// A redirect's file: not one of the command's words. `writes`: output goes to it;
    /// `stream`: after `>&` or `<&`, where a number or `-` names a stream and not a file.
    Target {
        writes: bool,
        stream: bool,
    },
    /// The text after `<<<`, which the command reads.
    Text,
    /// A heredoc's delimiter (`<<-` strips leading tabs).
    Heredoc {
        strip: bool,
    },
}

pub(super) struct Heredoc {
    delimiter: String,
    quoted: bool,
    strip: bool,
}

pub(super) struct Reader<'a> {
    pub(super) chars: &'a [char],
    pub(super) at: usize,
    pub(super) depth: usize,
    pub(super) nesting: usize,
    /// Marks every command this reader finds as [`Command::quoted`].
    pub(super) quoted: bool,
    pub(super) out: Vec<Command>,
    pub(super) whole: bool,
    pub(super) heredocs: Vec<Heredoc>,
    /// A shell stands on this line (`bash <<EOF`, `cat <<EOF | sh`, `bash <<< "…"`): the heredoc
    /// or text it is given is a script it runs.
    pub(super) shell_on_line: bool,
    /// The words of the commands of this pipeline so far, for the ones after the `|`.
    pub(super) piped: Option<Vec<String>>,
    /// The files the redirects read since the last command ended write.
    pub(super) writes: Vec<Word>,
    /// Text for the command that ends next: what follows `<<<`, and a heredoc's body when the
    /// line ended on a `|` or it stands inside a `$(…)`.
    pub(super) inputs: Vec<String>,
    /// Where in `out` the commands of the line being read start.
    pub(super) line_start: usize,
    /// The folder the command being read runs in.
    pub(super) cwd: Cwd,
    /// What the reading before this one learned about the text's variables.
    pub(super) facts: Rc<Facts>,
    /// The folders `pushd` left, and the one before the last `cd`.
    pub(super) left: Vec<Cwd>,
    pub(super) before: Cwd,
    /// Every name the text sets, and how.
    pub(super) assigned: HashMap<String, Assigned>,
    /// The brackets, blocks and substitutions open here, each by a number of its own.
    pub(super) scope: Vec<u32>,
    pub(super) scopes: u32,
    /// The `&&`/`||` chain being read: its number, how many commands of it ended, whether an
    /// `||` or a `|` stands in it so far, and how many `case` are open.
    pub(super) chain: u32,
    pub(super) chained: u32,
    pub(super) chain_or: bool,
    pub(super) chain_pipe: bool,
    /// An `&&`, `||` or `|` was the last thing read: the chain goes on over a new line.
    pub(super) chain_open: bool,
    pub(super) cased: i32,
    /// The command that is ending.
    pub(super) here: Place,
    /// Where the text runs something that may set any variable (`source`, `eval`).
    pub(super) unseen: Vec<usize>,
    /// The text holds a loop or a function.
    pub(super) repeats: bool,
}

impl<'a> Reader<'a> {
    pub(super) fn new(
        chars: &'a [char],
        depth: usize,
        quoted: bool,
        cwd: Cwd,
        facts: Rc<Facts>,
    ) -> Self {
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
            before: Cwd::Unknown,
            left: Vec::new(),
            cwd,
            facts,
            assigned: HashMap::new(),
            scope: Vec::new(),
            scopes: 0,
            chain: 0,
            chained: 0,
            chain_or: false,
            chain_pipe: false,
            chain_open: false,
            cased: 0,
            here: Place::default(),
            unseen: Vec::new(),
            repeats: false,
        }
    }

    pub(super) fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads commands to the end of the text, or to the `)` that closes a `$(`. Returns whether
    /// it ended where it should.
    pub(super) fn commands(&mut self, close: Option<char>) -> bool {
        let mut words: Vec<Word> = Vec::new();
        let mut word = Building::default();
        let mut next = Next::Word;
        // The folder outside each `(` that is open here: a `cd` inside it ends at its `)`.
        let mut outside: Vec<Cwd> = Vec::new();
        // How many `case … esac` are open here.
        let mut cases = 0i32;
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' | '\r' => {
                    self.end_word(&mut word, &mut words, &mut next);
                    self.at += 1;
                }
                '\n' => {
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::List))
                    .max(0);
                    self.at += 1;
                    self.heredoc_bodies();
                    self.shell_on_line = false;
                    self.line_start = self.out.len();
                }
                '|' if self.peek(1) != Some('|') => {
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::Pipe))
                    .max(0);
                    // `|&` pipes the errors too.
                    self.at += if self.peek(1) == Some('&') { 2 } else { 1 };
                }
                '|' => {
                    cases = (cases + self.end_command(&mut word, &mut words, &mut next, Ends::Or))
                        .max(0);
                    self.at += 2;
                }
                ';' => {
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::List))
                    .max(0);
                    self.at += 1;
                }
                '&' if self.peek(1) == Some('>') => self.redirect(&mut word, &mut words, &mut next),
                '&' if self.peek(1) == Some('&') => {
                    cases = (cases + self.end_command(&mut word, &mut words, &mut next, Ends::And))
                        .max(0);
                    self.at += 2;
                }
                '&' => {
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::Background))
                    .max(0);
                    self.at += 1;
                }
                // A subshell, a function's `()`, an array, a `case` pattern: what is inside is
                // read as commands either way.
                '(' => {
                    // `NAME=(…)` sets a list, which is no plain text.
                    let text = word.text();
                    let list = assignment(&text)
                        .filter(|(_, _, value)| value.is_empty())
                        .map(|(name, _, _)| name.to_string());
                    // `name() { … }` runs its commands later, wherever it is called.
                    self.repeats |= word.started && list.is_none() && self.peek(1) == Some(')');
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::List))
                    .max(0);
                    if let Some(name) = list {
                        let assigned = self.assigned.entry(name).or_default();
                        assigned.times += 2;
                        assigned.wild = true;
                    }
                    outside.push(self.cwd.clone());
                    self.enter_scope();
                    self.at += 1;
                }
                ')' => {
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::List))
                    .max(0);
                    self.at += 1;
                    match outside.pop() {
                        Some(cwd) => {
                            self.cwd = cwd;
                            self.scope.pop();
                        }
                        // Inside a `case`, a `)` ends a pattern.
                        None if cases == 0 && close == Some(')') => return true,
                        None => {}
                    }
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
                '`' => {
                    let was = std::mem::take(&mut word.expands);
                    self.backtick(&mut word, false);
                    word.splits |= word.expands;
                    word.expands |= was;
                }
                '$' => match self.known_here() {
                    // A known variable outside quotes: its text, split at its spaces.
                    Some((value, length)) => {
                        self.at += length;
                        for c in value.chars() {
                            match c {
                                ' ' | '\t' | '\n' => {
                                    self.end_word(&mut word, &mut words, &mut next);
                                }
                                '*' | '?' | '[' => {
                                    word.push(c, false);
                                    word.expands = true;
                                    word.splits = true;
                                }
                                other => word.push(other, true),
                            }
                        }
                    }
                    None => {
                        let one_word = self.one_word_here();
                        let was = std::mem::take(&mut word.expands);
                        self.dollar(&mut word, false);
                        word.splits |= word.expands && !one_word;
                        word.expands |= was;
                    }
                },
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
                    word.splits = true;
                    self.at += 1;
                }
                other => {
                    word.push(other, false);
                    self.at += 1;
                }
            }
        }
        self.end_command(&mut word, &mut words, &mut next, Ends::List);
        close.is_none()
    }

    pub(super) fn end_word(&mut self, word: &mut Building, words: &mut Vec<Word>, next: &mut Next) {
        if !word.started {
            return;
        }
        let built = std::mem::take(word);
        match std::mem::replace(next, Next::Word) {
            Next::Word => {
                let (texts, unknown) = expand_braces(&built.chars);
                self.shell_on_line |= texts.iter().any(|text| is_shell(text));
                // `source` and `.` run what they read too, where they are the program.
                self.shell_on_line |= words.is_empty()
                    && texts
                        .first()
                        .is_some_and(|text| matches!(text.as_str(), "source" | "."));
                words.extend(texts.into_iter().map(|text| Word {
                    text,
                    expands: built.expands || unknown,
                    splits: built.splits || unknown,
                }));
            }
            Next::Target { writes, stream } => {
                let text = built.text();
                let names_stream =
                    stream && (text == "-" || text.chars().all(|c| c.is_ascii_digit()));
                if writes && !names_stream {
                    self.writes.push(Word {
                        text,
                        expands: built.expands,
                        splits: built.splits,
                    });
                }
            }
            // `bash <<< "git push"` hands the text to a shell.
            Next::Text => {
                let text = built.text();
                self.inputs.push(text.clone());
                if self.shell_on_line {
                    self.nested(&text, self.quoted, true, false);
                } else if text.chars().any(char::is_whitespace) {
                    self.nested(&text, true, false, false);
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
    pub(super) fn end_command(
        &mut self,
        word: &mut Building,
        words: &mut Vec<Word>,
        next: &mut Next,
        ends: Ends,
    ) -> i32 {
        self.end_word(word, words, next);
        *next = Next::Word;
        // `> file` alone still empties the file.
        if words.is_empty() && self.writes.is_empty() {
            // A new line or a bracket right after `&&` carries the chain on.
            if !(ends == Ends::List && self.chain_open) {
                self.link(ends);
            }
            return 0;
        }
        let pipes = ends == Ends::Pipe;
        let words = std::mem::take(words);
        // A block's commands run only when the block does: each is a scope of its own.
        if matches!(words[..], [ref first, ..] if matches!(first.text.as_str(), "fi" | "done" | "}"))
        {
            self.scope.pop();
        }
        for word in &words {
            match word.text.as_str() {
                "then" | "do" | "{" => self.enter_scope(),
                "else" => {
                    self.scope.pop();
                    self.enter_scope();
                }
                "elif" => {
                    self.scope.pop();
                }
                text if KEYWORDS.contains(&text) => {}
                _ => break,
            }
        }
        self.here = self.place(ends);
        // The word that starts it, past the words a compound command puts first (`then case`)
        // and the variables set for it alone.
        let lead = words.iter().position(|word| {
            !KEYWORDS.contains(&word.text.as_str()) && assignment(&word.text).is_none()
        });
        let first = lead.map_or("", |at| words[at].text.as_str());
        let name = program(first).to_ascii_lowercase();
        let cases = i32::from(first == "case") - i32::from(first == "esac");
        self.cased = (self.cased + cases).max(0);
        self.note_variables(&words, lead, &name);
        // A shell with no `-c`, `source` and `.` run what they read: the words the commands
        // before the `|` wrote.
        let sourced = matches!(name.as_str(), "source" | ".");
        let piped = self.piped.take().unwrap_or_default();
        let reads_script = (sourced || words.iter().any(|word| is_shell(&word.text)))
            && !words.iter().any(|word| is_command_flag(&word.text));
        for text in piped.iter().filter(|_| reads_script) {
            self.nested(text, self.quoted, true, false);
        }
        // Whatever it is, it reads what those commands wrote (`echo '…' | tr … | xargs curl`).
        self.inputs.extend(piped.iter().cloned());
        self.piped = pipes.then(|| {
            let mut texts = piped;
            texts.extend(words.iter().map(|word| word.text.clone()));
            texts
        });
        // `env -C folder` and `sudo -D folder` run this one command in another folder.
        let wrapped_in = words.iter().enumerate().find_map(|(at, word)| {
            let wrapper = words[..at]
                .iter()
                .map(|before| program(&before.text))
                .any(|before| matches!(before, "env" | "sudo" | "doas"));
            match word.text.as_str() {
                "-C" | "-D" | "--chdir" if wrapper => words.get(at + 1),
                text if wrapper && text.starts_with("--chdir=") => Some(word),
                _ => None,
            }
        });
        let stays_in = self.cwd.clone();
        match wrapped_in {
            None => {}
            Some(folder) if folder.expands => self.cwd = Cwd::Unknown,
            Some(folder) => {
                self.cwd = self
                    .cwd
                    .enter(folder.text.strip_prefix("--chdir=").unwrap_or(&folder.text));
            }
        }
        // The words after a shell's `-c`, and what `env -S` is given, are commands themselves.
        let mut shell = false;
        let mut power_shell = false;
        let mut after_flag = false;
        let mut split_next = false;
        let mut joined_from = None;
        for (at, word) in words.iter().enumerate() {
            let lower = word.text.to_ascii_lowercase();
            let option = lower.starts_with('-');
            let runs = (shell && after_flag && !option) || std::mem::take(&mut split_next);
            if shell && is_command_flag(&lower) {
                after_flag = true;
            }
            // PowerShell takes a command that cannot be read: base64 after `-EncodedCommand`,
            // however it is shortened (`-e`, `-enc`, `-ec`).
            if power_shell
                && ((lower.len() >= 2 && "-encodedcommand".starts_with(&lower)) || lower == "-ec")
            {
                self.whole = false;
            }
            let attached = lower
                .strip_prefix("--command=")
                .or_else(|| lower.strip_prefix("--split-string="))
                .map(|rest| word.text[word.text.len() - rest.len()..].to_string());
            if let Some(text) = attached {
                self.nested(&text, self.quoted, true, false);
            }
            split_next = matches!(lower.as_str(), "-s" | "--split-string")
                && words[..at]
                    .iter()
                    .any(|before| program(&before.text).eq_ignore_ascii_case("env"));
            shell |= runs_its_flag(&word.text);
            power_shell |= matches!(program(&lower), "pwsh" | "powershell");
            // `eval`, `trap` and `watch` join their words into one command line.
            if joined_from.is_none() && matches!(program(&lower), "eval" | "trap" | "watch") {
                joined_from = Some(at + 1);
            }
            if runs {
                self.nested(&word.text, self.quoted, true, false);
            } else if word.text.chars().any(char::is_whitespace) {
                // Of `NAME='some text'`, the text: the name is set by this command, not in it.
                let text = assignment(&word.text).map_or(word.text.as_str(), |(_, _, value)| value);
                self.nested(text, true, false, false);
            }
        }
        if let Some(from) = joined_from {
            let line = words[from..]
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            // What `eval` runs, runs here: a `cd` in it stays.
            self.nested(&line, self.quoted, true, name == "eval");
        }
        let cwd = match wrapped_in {
            Some(_) => std::mem::replace(&mut self.cwd, stays_in),
            None => self.cwd.clone(),
        };
        // A `cd` moves the commands after it.
        let moved = lead.map(|at| {
            let at = at
                + words[at..]
                    .iter()
                    .take_while(|word| matches!(word.text.as_str(), "builtin" | "command"))
                    .count();
            (at, words.get(at).map_or("", |word| word.text.as_str()))
        });
        // The text opens with a `cd` to a folder that is there: it does not fail, so what
        // follows its `&&` runs as surely as what follows a `;` (`cd /project && W=sub; …`).
        let mut surely_moves = false;
        if let Some((at, mover)) = moved {
            let mover = mover.to_ascii_lowercase();
            match mover.as_str() {
                "cd" | "pushd" | "chdir" | "set-location" => {
                    let folder = words[at + 1..]
                        .iter()
                        .find(|word| word.text == "-" || !word.text.starts_with('-'));
                    surely_moves = mover == "cd"
                        && self.depth == 0
                        && self.out.is_empty()
                        && self.scope.is_empty()
                        && folder.is_some_and(|folder| !folder.expands && is_folder(&folder.text));
                    let to = match folder {
                        // With `CDPATH` set, a folder's name does not say where it lies.
                        Some(_) if self.assigned.contains_key("CDPATH") => Cwd::Unknown,
                        None if mover == "pushd" => Cwd::Unknown,
                        None => Cwd::At("~".to_string()),
                        Some(folder) if folder.text == "-" => self.before.clone(),
                        Some(folder) if folder.expands => Cwd::Unknown,
                        Some(folder) => self.cwd.enter(&folder.text),
                    };
                    self.before = std::mem::replace(&mut self.cwd, to);
                    if mover == "pushd" {
                        self.left.push(self.before.clone());
                    }
                }
                "popd" => {
                    let to = self.left.pop().unwrap_or(Cwd::Unknown);
                    self.before = std::mem::replace(&mut self.cwd, to);
                }
                _ => {}
            }
        }
        self.out.push(Command {
            words,
            writes: std::mem::take(&mut self.writes),
            input: std::mem::take(&mut self.inputs),
            quoted: self.quoted,
            cwd,
        });
        self.link(if surely_moves && ends == Ends::And {
            Ends::List
        } else {
            ends
        });
        cases
    }

    /// Reads `text` as a command line of its own. `must_read` is text a shell certainly runs, so
    /// failing to follow it makes the whole read not whole. `stays`: it runs in this shell, so
    /// the folder it changes to is where the next command runs.
    pub(super) fn nested(&mut self, text: &str, quoted: bool, must_read: bool, stays: bool) {
        if self.depth >= MAX_DEPTH {
            if must_read {
                self.whole = false;
            }
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        let outer = self.facts_so_far();
        let read = |facts: Rc<Facts>| {
            let mut reader = Reader::new(&chars, self.depth + 1, quoted, self.cwd.clone(), facts);
            reader.commands(None);
            reader.heredoc_bodies();
            reader
        };
        let mut reader = read(outer.clone());
        // Text a shell runs sets variables of its own: it is read once more with those.
        if must_read && !reader.assigned.is_empty() {
            let mut facts = reader.learned();
            for (name, value) in &outer.known {
                if !reader.assigned.contains_key(name) {
                    facts.known.insert(name.clone(), value.clone());
                }
            }
            for (name, at) in &outer.whole_words {
                if !reader.assigned.contains_key(name) {
                    facts.whole_words.insert(name.clone(), at.clone());
                }
            }
            facts.home &= outer.home;
            reader = read(Rc::new(facts));
        }
        self.out.append(&mut reader.out);
        for (variable, inner) in reader.assigned {
            let assigned = self.assigned.entry(variable).or_default();
            if stays {
                // `eval` runs its text here: what it sets is set here.
                let first = assigned.times == 0;
                assigned.times += inner.times;
                assigned.place.get_or_insert_with(|| self.here.clone());
                assigned.wild |= inner.wild;
                assigned.value = inner.value.filter(|_| first && inner.times == 1);
            } else {
                // What a shell inside this one sets is not known out here.
                assigned.times += 2;
                assigned.wild = true;
            }
        }
        if !reader.unseen.is_empty() {
            self.unseen.push(self.at);
        }
        self.repeats |= reader.repeats;
        if stays {
            self.cwd = reader.cwd;
        }
        if must_read && !reader.whole {
            self.whole = false;
        }
    }

    pub(super) fn single(&mut self, word: &mut Building) {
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
    pub(super) fn double(&mut self, word: &mut Building, until_quote: bool) {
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
            word.started = true;
            for c in value.chars() {
                word.push(c, true);
            }
            return;
        }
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
        let closed = self.commands(Some(')'));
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
        word.started = true;
        word.expands = true;
        self.nested(&text, self.quoted, true, false);
    }

    /// A redirect at `<`, `>` or `&>`: it and its file are not words of the command.
    pub(super) fn redirect(&mut self, word: &mut Building, words: &mut Vec<Word>, next: &mut Next) {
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
            // `<<-`, `>&`, `<&`, `>|` (write over a file), `<>` (open to read and write).
            let more = match (op.as_str(), self.peek(0)) {
                ("<<", Some('-')) => Some('-'),
                ("<" | ">" | ">>", Some('&')) => Some('&'),
                (">", Some('|')) => Some('|'),
                ("<", Some('>')) => Some('>'),
                _ => None,
            };
            if let Some(more) = more {
                op.push(more);
                self.at += 1;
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
            _ => Next::Target {
                writes: op.contains('>'),
                stream: op.ends_with('&'),
            },
        };
    }

    /// The bodies of the heredocs opened on the line that just ended. A body is text, and also
    /// what a shell runs when the heredoc feeds one (`bash <<EOF`), so it is read as commands;
    /// one whose delimiter is unquoted runs its `$(…)` wherever it goes.
    pub(super) fn heredoc_bodies(&mut self) {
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
                let mut reader = Reader::new(
                    &chars,
                    self.depth + 1,
                    self.quoted,
                    self.cwd.clone(),
                    self.facts_so_far(),
                );
                reader.double(&mut Building::default(), false);
                self.out.append(&mut reader.out);
            }
            if self.shell_on_line {
                self.nested(&body, self.quoted, true, false);
            } else {
                self.nested(&body, true, false, false);
            }
        }
    }
}

/// `NAME=value` or `NAME+=value`: the name, whether it adds to the variable, and the value.
pub(in crate::server) fn assignment(text: &str) -> Option<(&str, bool, &str)> {
    let equals = text.find('=')?;
    let (name, appends) = match text[..equals].strip_suffix('+') {
        Some(name) => (name, true),
        None => (&text[..equals], false),
    };
    let mut chars = name.chars();
    let first = chars.next()?;
    ((first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some((name, appends, &text[equals + 1..]))
}

/// Words a compound command puts before a command.
pub(super) const KEYWORDS: [&str; 10] = [
    "then", "do", "else", "elif", "if", "while", "until", "{", "!", "time",
];

/// The shells: they run the text after their `-c`, and what they are given to read.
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

/// Programs that hand the text after their `-c` to a shell.
const RUNNERS: [&str; 4] = ["su", "runuser", "script", "flock"];

fn is_shell(word: &str) -> bool {
    SHELLS.contains(&program(word).to_ascii_lowercase().as_str())
}

fn runs_its_flag(word: &str) -> bool {
    let name = program(word).to_ascii_lowercase();
    SHELLS.contains(&name.as_str()) || RUNNERS.contains(&name.as_str())
}

/// A shell's flag after which its words are its command: `-c`, alone or among other letters
/// (`-lc`, `-ce`, `-xec`), `--command`, and PowerShell's `-Command` however it is shortened.
/// Takes the word lowercased.
fn is_command_flag(lower: &str) -> bool {
    let lower = lower.to_ascii_lowercase();
    lower == "--command"
        || (lower.len() >= 3 && "-command".starts_with(&lower))
        || (lower.starts_with('-')
            && !lower.starts_with("--")
            && lower.len() >= 2
            && lower[1..].chars().all(|c| c.is_ascii_alphabetic())
            && lower.contains('c'))
}

/// The program a word names: its last path part, without `.exe` however it is cased.
pub(in crate::server) fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.len().checked_sub(4) {
        Some(cut) if name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".exe") => {
            &name[..cut]
        }
        _ => name,
    }
}
