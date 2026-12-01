//! Reads a shell command into the commands and words in it, for Autopilot's hard limits
//! (autopilot_hard_limits/asked.rs).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The Safe steps reader (autopilot_safe_command.rs) refuses whatever runs another command or writes a file (`$(…)`, a backtick, a redirect, a bracket), which is right for an allow list and wrong here: on All but limits those commands are approved, so the hard limits have to be found inside them. This reader follows them instead: the commands inside `$(…)`, backticks, `<(…)`, brackets and `${…}` are read too, a redirect and its file are left out of the words, a heredoc's text and a quoted word holding spaces are read as commands as well (a shell handed them would run them), and `{a,b}` is expanded. Text a shell on the same line certainly runs (the words after its `-c`, what `eval`, `trap`, `watch` or `env -S` is given, `bash <<EOF`, `bash <<< '…'`, `echo '…' | cat | sh`) is read with the same care as the command line itself; any other quoted text only for a limit written out in it, so a commit message or a search pattern is never the reason a command waits. It never refuses a command for what it does; it says the read is not whole only when it cannot follow the text to its end (a quote, a `$(` or a `${` left open, a backtick without its pair, nesting too deep, a command a shell is handed encoded).
//! A word is what the shell makes of it, so what a shell does before a command sees its words is followed where the text leaves no doubt, and marked where it does. A variable the command line itself sets once to plain text, at a place that surely ran before the use (variables.rs), is put in where it is used, split at its spaces when it stands outside quotes; a loop over plain words is read once for each word. Any other variable or substitution leaves its word marked as one the shell fills in (`unknown`), as one it may split or drop when it stands outside quotes, and as one that may turn out to start with a `-` when it starts the word. A `cd` adds the folder it names to the folders the commands after it may run in (folders.rs): it may not run, or may fail. The words before a program are read as the options of the programs that run another (wrappers.rs). And what one command of a pipeline writes is what the next ones read.
//! The reader never guesses. Text a shell runs that is not in the command line as plain words (a pipe into `sh` from anything but `echo`, a here-string holding a variable), a `source`, an `eval` of a variable, an option of a wrapper it does not know, and work past what the text's length allows (variables.rs, `Shared`) all leave the read marked not whole, or the word marked unknown, so the rules never approve the command (autopilot_hard_limits/asked.rs); each place that marks it notes why (unread.rs), for what the agent is told when it is declined.
//!
//! SEE-ALSO: server/src/server/autopilot_safe_command.rs (the strict reader of the allow list).

use std::collections::HashMap;
use std::rc::Rc;

use super::braces::expand_braces;
use super::folders::Cwd;
use super::grammar::{grammar, Shape};
pub(super) use super::names::KEYWORDS;
pub(in crate::server) use super::names::{assignment, program};
use super::names::{
    is_command_flag, is_shell, left_out, runs_what_it_reads, surely_reads_its_program,
};
use super::unread::{Unread, Unreads};
use super::variables::{poison_scan, Assigned, Ends, Facts, Place, Shared};
use super::wrappers::head;

/// How deep a quoted command inside a quoted command is followed (`bash -c "bash -c '…'"`).
const MAX_DEPTH: usize = 2;

/// How deep `$(…)` and `${…}` inside one another are followed.
pub(super) const MAX_NESTING: usize = 32;

/// One word of a command, its quotes removed.
#[derive(Debug, Clone, Default)]
pub(in crate::server) struct Word {
    pub text: String,
    /// The shell may change it before the command sees it: `$…`, a substitution, `*`, `?`,
    /// `[…]`, a `{a..b}` range.
    pub expands: bool,
    /// What it changes stands outside quotes, so the shell may make several words of it, or none.
    pub splits: bool,
    /// It holds a variable or a substitution whose value the text does not give (a wildcard
    /// alone is not that: what it becomes starts as written).
    pub unknown: bool,
    /// It starts with something the shell fills in, so it may turn out to start with a `-`.
    pub starts_open: bool,
    /// The word as written, where [`Word::text`] was lowercased (autopilot_hard_limits/asked.rs).
    pub raw: String,
    /// It holds a `*`, a `?` or a `[` outside quotes, or more `{a,b}` than are followed: which
    /// files it names is the shell's to say.
    pub globs: bool,
    /// Something the shell fills in stands before its first `=`: the name it sets, if it sets
    /// one, is not in the text.
    pub name_open: bool,
}

impl Word {
    /// Where the file it names lies cannot be told from the text.
    pub(in crate::server) fn open(&self) -> bool {
        self.unknown || self.globs
    }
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
    /// The folders it may run in.
    pub cwd: Cwd,
    /// Where its program stands, past the variables set for it and the programs that run
    /// another (wrappers.rs); the number of words when it has none.
    pub program: usize,
    /// Every word before the program was understood.
    pub sure: bool,
    /// `xargs` hands the program more words than the text shows.
    pub fed: bool,
    /// Read out of text a shell on the line runs (`bash -c '…'`): no command of the line itself.
    pub inner: bool,
    /// It is given something to read: a pipe or a file. (Which command a heredoc is for, the
    /// grammar says: grammar.rs `fed`.)
    pub reads_input: bool,
    /// A `$(…)` among its words, or a loop it closes, ran a program the rules do not judge by
    /// its words: that program reads what this command is given.
    pub holds_runner: bool,
}

/// Everything read from one command line.
#[derive(Debug, Default)]
pub(in crate::server) struct Reading {
    pub commands: Vec<Command>,
    /// False when the reader could not follow the text to its end.
    pub whole: bool,
    /// Why not, and whether a `source` or an `eval` left the variables after it unknown.
    pub why: Unreads,
    /// The line's own commands as first read, for comparing with the grammar's (grammar.rs).
    pub shapes: Vec<Shape>,
    /// The programs quoted heredocs are handed to in the scripts shells on the line run.
    pub fed: Vec<String>,
}

/// The commands a reading found on the line itself, each by its first word that is no
/// assignment and none of `time` and `do`, how many words it has and how many files its
/// redirects write.
pub(super) fn shapes(commands: &[Command]) -> Vec<Shape> {
    commands
        .iter()
        .filter(|command| !command.quoted && !command.inner)
        .map(|command| {
            let first = command.words.iter().find(|word| {
                !matches!(word.text.as_str(), "time" | "do") && assignment(&word.text).is_none()
            });
            Shape {
                first: first
                    .filter(|word| !word.unknown)
                    .map(|word| word.text.clone())
                    .unwrap_or_default(),
                expands: first.is_some_and(|word| word.unknown),
                words: command.words.len(),
                writes: command.writes.len(),
            }
        })
        .collect()
}

/// Whether the grammar's commands and the reader's are the same ones. Where the grammar saw
/// something the shell fills in as a command's first word, the reader may know its value.
pub(in crate::server) fn same_shapes(grammar: &[Shape], reader: &[Shape]) -> bool {
    grammar.len() == reader.len()
        && grammar.iter().zip(reader).all(|(grammar, reader)| {
            grammar.words == reader.words
                && grammar.writes == reader.writes
                && (grammar.expands || (!reader.expands && grammar.first == reader.first))
        })
}

/// How often a text is read again with what the reading before learned about its variables
/// (`A=x; B=$A/y; C=$B/z` takes one reading a link).
const MAX_PASSES: usize = 4;

/// How many words of a pipeline are kept for the commands after its `|`.
const MAX_PIPED: usize = 64;

/// Reads `text` the way a POSIX shell splits it. It is read once to learn which variables the
/// text itself sets, then again with those put in where they are used, until a reading learns
/// nothing new. A text that takes more work than its length allows, or whose readings do not
/// settle, is not read whole.
/// It is told which programs the rules know (`known`, by the name lowercased): any other program
/// may hand what it is given to read to a shell that stands among its words.
pub(in crate::server) fn read_knowing(
    text: &str,
    known: fn(&str) -> bool,
    ruled: fn(&str) -> bool,
) -> Reading {
    let chars: Vec<char> = text.chars().collect();
    let shared = Rc::new(Shared::new(chars.len(), known, ruled));
    poison_scan(&chars, &shared);
    let (reader, settled, shapes) = settle(&chars, Facts::default(), &shared);
    let mut reading = Reading {
        whole: reader.whole && settled,
        commands: reader.out,
        why: Unreads::default(),
        shapes,
        fed: Vec::new(),
    };
    // A loop over plain words (`for V in a b c`) is read once for every word its variable
    // holds, each word put in where the variable stands: what `run-$V.txt` or `git -C $V` name
    // is then written out. With more ways to pick than a few, the variable stays unknown.
    let loops: Vec<&(String, Vec<String>)> = reader
        .facts
        .loops
        .iter()
        .filter(|(_, items)| !items.is_empty())
        .collect();
    // How many ways there are to pick; too many to count is too many to read.
    let ways = loops
        .iter()
        .try_fold(1usize, |ways, (_, items)| ways.checked_mul(items.len()));
    match ways {
        Some(ways) if !loops.is_empty() && ways <= MAX_PICKS => {
            let mut commands = Vec::new();
            for way in 0..ways {
                let mut picked = HashMap::new();
                let mut rest = way;
                for (name, items) in &loops {
                    picked.insert(name.clone(), items[rest % items.len()].clone());
                    rest /= items.len();
                }
                let facts = Facts {
                    picked,
                    ..Facts::default()
                };
                let (mut reader, settled, _) = settle(&chars, facts, &shared);
                reading.whole &= reader.whole && settled;
                commands.append(&mut reader.out);
            }
            // The first reading stays when nothing came of the others.
            if !commands.is_empty() {
                reading.commands = commands;
            }
        }
        None => {
            reading.whole = false;
            shared.unread(Unread::Long);
        }
        Some(_) => {}
    }
    if shared.over() {
        reading.whole = false;
        shared.unread(Unread::Long);
    }
    reading.why = shared.why();
    reading.fed = shared.fed.take();
    reading
}

/// How many ways to pick the words of a text's loop variables are each read.
const MAX_PICKS: usize = 8;

/// Reads the text again and again with what the reading before learned, until one learns
/// nothing new; whether it got there, and the commands of the first reading, which knows
/// nothing yet and so splits the text as written.
fn settle<'a>(
    chars: &'a [char],
    facts: Facts,
    shared: &Rc<Shared>,
) -> (Reader<'a>, bool, Vec<Shape>) {
    // (Why a reading was not whole is told from the last one: an earlier one, which did not
    // know the text's variables yet, has reasons of its own that no longer hold.)
    let before = shared.why();
    let mut reader = pass(chars, Rc::new(facts), shared);
    let first = shapes(&reader.out);
    for _ in 1..MAX_PASSES {
        let learned = reader.learned();
        if learned == *reader.facts || shared.over() {
            break;
        }
        shared.keep_why(before);
        reader = pass(chars, Rc::new(learned), shared);
    }
    let settled = reader.learned() == *reader.facts;
    (reader, settled, first)
}

fn pass<'a>(chars: &'a [char], facts: Rc<Facts>, shared: &Rc<Shared>) -> Reader<'a> {
    let mut reader = Reader::new(chars, 0, false, Cwd::default(), facts, shared.clone());
    reader.commands(None);
    reader.heredoc_bodies();
    reader
}

/// How text read out of a command line runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Runs {
    /// Quoted text: it runs only if something hands it to a shell, so it is read for a limit
    /// written out in it and no more.
    Maybe,
    /// A shell started for it runs it (`bash -c`, a pipe into `sh`): with none of this text's
    /// variables.
    NewShell,
    /// This shell runs it apart from itself (a backtick, a `trap`): with this text's variables,
    /// and what it sets or where it goes does not stay.
    Apart,
    /// This shell runs it here (`eval`): what it sets and where it goes stay.
    Here,
}

/// The word being read: its characters, each marked when a quote or a backslash made it literal.
#[derive(Default)]
pub(super) struct Building {
    pub(super) chars: Vec<(char, bool)>,
    pub(super) expands: bool,
    pub(super) splits: bool,
    pub(super) started: bool,
    /// Part of it was quoted or escaped (a heredoc's delimiter then keeps its text as written).
    pub(super) quoted: bool,
    pub(super) unknown: bool,
    pub(super) starts_open: bool,
    pub(super) globs: bool,
    /// A `=` stands in it so far.
    pub(super) equals: bool,
    pub(super) name_open: bool,
}

impl Building {
    pub(super) fn push(&mut self, c: char, literal: bool) {
        self.chars.push((c, literal));
        self.started = true;
        self.equals |= c == '=';
    }

    pub(super) fn text(&self) -> String {
        self.chars.iter().map(|(c, _)| *c).collect()
    }

    /// The shell fills in a value the text does not give, here.
    pub(super) fn open(&mut self) {
        self.starts_open |= self.chars.is_empty();
        self.name_open |= !self.equals;
        self.unknown = true;
        self.expands = true;
    }

    pub(super) fn word(&self, text: String, more: bool) -> Word {
        // `[` and `[[` alone are the test commands, not the start of a wildcard.
        if matches!(text.as_str(), "[" | "[[" | "]" | "]]") {
            return Word {
                text,
                ..Word::default()
            };
        }
        Word {
            text,
            expands: self.expands || more,
            splits: self.splits || more,
            unknown: self.unknown,
            starts_open: self.starts_open,
            raw: String::new(),
            globs: self.globs || more,
            name_open: self.name_open,
        }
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
        /// It is the command's input: `<` or `<>`.
        reads: bool,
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
    /// Every command of that pipeline so far only printed text the reader has in full (`echo`,
    /// `printf`, `cat` of a heredoc): what the next one reads is known.
    pub(super) piped_plain: bool,
    /// That pipeline grew past [`MAX_PIPED`] words.
    pub(super) piped_full: bool,
    /// How many `NAME=(…)` lists are open: their words are values, not commands.
    pub(super) lists: u32,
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
    /// The words being ended are a `case` pattern, not a command.
    pub(super) pattern: bool,
    /// An `elif` opened the block being read, for what it tests.
    pub(super) tests: bool,
    /// How many scopes were open where each compound command still open began.
    pub(super) blocks: Vec<usize>,
    /// A redirect since the last command ended takes its input from a file.
    pub(super) reads_file: bool,
    /// An `exec` gave the shell another input: the commands after it read that.
    pub(super) input_moved: bool,
    /// The variables of the `for` whose `do` comes next.
    pub(super) looping: Vec<String>,
    /// The command that is ending.
    pub(super) here: Place,
    /// Where the text runs something that may set any variable (`source`, `eval`).
    pub(super) unseen: Vec<usize>,
    /// The text holds a loop or a function.
    pub(super) repeats: bool,
    /// A shell or an interpreter that may read its program ran inside a `$(…)`, a loop or a
    /// block since the last command of the line itself ended: it reads what that command is
    /// given.
    pub(super) reads_within: bool,
    /// A program the rules do not judge by its words ran inside a `$(…)` among the words of
    /// the command being read.
    pub(super) ran_within: bool,
    /// Such a program ran among the commands of the `$(…)` being read (quotes.rs).
    pub(super) ran_any: bool,
    /// The command whose words are being followed is given something to read: so is the
    /// script a shell among them runs.
    pub(super) feeding: bool,
    /// What every reading of this command line shares.
    pub(super) shared: Rc<Shared>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(
        chars: &'a [char],
        depth: usize,
        quoted: bool,
        cwd: Cwd,
        facts: Rc<Facts>,
        shared: Rc<Shared>,
    ) -> Self {
        shared.spend(chars.len());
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
            piped_plain: true,
            piped_full: false,
            lists: 0,
            writes: Vec::new(),
            inputs: Vec::new(),
            line_start: 0,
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
            pattern: false,
            tests: false,
            blocks: Vec::new(),
            reads_file: false,
            input_moved: false,
            looping: Vec::new(),
            here: Place::default(),
            unseen: Vec::new(),
            repeats: false,
            reads_within: false,
            ran_within: false,
            ran_any: false,
            feeding: false,
            shared,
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
        // Which of those brackets hold a list (`NAME=(a b c)`).
        let mut lists: Vec<bool> = Vec::new();
        // How many `case … esac` are open here.
        let mut cases = 0i32;
        while let Some(c) = self.peek(0) {
            if self.shared.over() {
                self.whole = false;
                self.shared.unread(Unread::Long);
                self.at = self.chars.len();
                break;
            }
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
                    // In a `case`, a `|` before the `)` stands between two patterns.
                    let heads = words.first().is_some_and(|first| first.text == "case");
                    let pattern = (cases > 0 || heads) && self.pattern_ahead();
                    self.pattern = pattern && cases > 0;
                    let ends = if pattern { Ends::List } else { Ends::Pipe };
                    cases =
                        (cases + self.end_command(&mut word, &mut words, &mut next, ends)).max(0);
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
                // `((…))`: numbers and names, no commands.
                '(' if self.peek(1) == Some('(')
                    && !word.started
                    && words.iter().all(|word| word.text == "for")
                    && self.arithmetic_from(2) => {}
                // A subshell, a function's `()`, an array, a `case` pattern: what is inside is
                // read as commands either way.
                '(' => {
                    // `NAME=(…)` sets a list, which is no plain text.
                    let text = word.text();
                    let list = assignment(&text)
                        .filter(|(_, _, value)| value.is_empty())
                        .map(|(name, _, _)| name.to_string());
                    // `name() { … }` runs its commands later, wherever it is called. Brackets
                    // with nothing in them are a function's, wherever they stand: after the
                    // name, after a space (`f () { … }`), with a space inside (`f ( )`).
                    let mut inside = 1;
                    while matches!(self.peek(inside), Some(' ' | '\t')) {
                        inside += 1;
                    }
                    if list.is_none() && self.peek(inside) == Some(')') {
                        self.repeats = true;
                        // A function is not followed: the command waits.
                        self.whole = false;
                        self.shared.unread(Unread::Function);
                    }
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::List))
                    .max(0);
                    if let Some(name) = &list {
                        let assigned = self.assigned.entry(name.clone()).or_default();
                        assigned.times += 2;
                        assigned.wild = true;
                    }
                    outside.push(self.cwd.clone());
                    lists.push(list.is_some());
                    self.lists += u32::from(list.is_some());
                    self.enter_scope();
                    self.at += 1;
                }
                ')' => {
                    // Inside a `case`, a `)` with no `(` open ends a pattern, which is no
                    // command.
                    self.pattern = cases > 0 && outside.is_empty();
                    cases = (cases
                        + self.end_command(&mut word, &mut words, &mut next, Ends::List))
                    .max(0);
                    self.at += 1;
                    match outside.pop() {
                        Some(cwd) => {
                            self.cwd = cwd;
                            self.scope.pop();
                            if lists.pop() == Some(true) {
                                self.lists = self.lists.saturating_sub(1);
                            }
                        }
                        // Inside a `case`, a `)` ends a pattern.
                        None if cases == 0 && close == Some(')') => return true,
                        None => {}
                    }
                }
                '\\' => match self.peek(1) {
                    // A line carried on: what the two lines make together is not followed.
                    Some('\n') => {
                        self.at += 2;
                        self.whole = false;
                        self.shared.unread(Unread::Text);
                    }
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
                        self.shared.spend(value.len());
                        for c in value.chars() {
                            match c {
                                ' ' | '\t' | '\n' => {
                                    self.end_word(&mut word, &mut words, &mut next);
                                }
                                '*' | '?' | '[' => {
                                    word.starts_open |= word.chars.is_empty();
                                    word.push(c, false);
                                    word.expands = true;
                                    word.splits = true;
                                    word.globs = true;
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
                    word.starts_open |= word.chars.is_empty();
                    word.push(c, false);
                    word.expands = true;
                    word.splits = true;
                    word.globs = true;
                    self.at += 1;
                }
                // With `HOME` set in the text, `~` is no folder the rules know.
                '~' if !self.home_holds()
                    && (!word.started || matches!(word.chars.last(), Some(('=' | ':', false)))) =>
                {
                    word.open();
                    word.push('~', false);
                    self.at += 1;
                }
                // `~name`, `~+`, `~-`: another user's home folder, or one the shell remembers.
                // Only `~` alone is the home folder the rules know.
                // The shell reads it at the start of a word and right after a `=` or a `:`
                // (`X=~name/x`, `PATH=a:~+`).
                '~' if (!word.started || matches!(word.chars.last(), Some(('=' | ':', false))))
                    && self.peek(1).is_some_and(|next| {
                        !matches!(
                            next,
                            '/' | ' ' | '\t' | '\n' | ';' | '&' | '|' | ')' | '<' | '>' | ':'
                        )
                    }) =>
                {
                    word.open();
                    word.push('~', false);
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
                // A block's commands run only when the block does: each is a scope of its own,
                // open from the word that starts it.
                let leads = !built.quoted
                    && !built.expands
                    && words
                        .iter()
                        .all(|word| KEYWORDS.contains(&word.text.as_str()));
                if leads {
                    self.block(&built.text(), words.is_empty());
                }
                // Looking for its braces is work only where it holds one.
                if built.chars.contains(&('{', false)) {
                    self.shared.spend(built.chars.len());
                }
                let (texts, more) = expand_braces(&built.chars);
                self.shell_on_line |= texts.iter().any(|text| is_shell(text));
                // A word `{a,b}` multiplies costs what it becomes.
                let grown = if texts.len() > 1 {
                    built.chars.len()
                } else {
                    0
                };
                self.shared.spend(4 * texts.len() * (1 + grown));
                words.extend(texts.into_iter().map(|text| built.word(text, more)));
            }
            Next::Target {
                writes,
                stream,
                reads,
            } => {
                let text = built.text();
                // `< /dev/null` hands the command nothing to read.
                self.reads_file |= reads && (built.expands || text != "/dev/null");
                let names_stream =
                    stream && (text == "-" || text.chars().all(|c| c.is_ascii_digit()));
                if writes && !names_stream {
                    self.writes.push(built.word(text, false));
                }
            }
            // `bash <<< "git push"` hands the text to a shell; so does `source /dev/stdin <<<`.
            Next::Text => {
                let text = built.text();
                self.inputs.push(text.clone());
                let sourced = words
                    .get(head(words).at)
                    .is_some_and(|word| matches!(word.text.as_str(), "source" | "."));
                if self.shell_on_line || sourced {
                    self.nested(&text, Runs::NewShell);
                    // The shell fills the text in before it is handed on.
                    if built.unknown {
                        self.whole = false;
                        self.shared.unread(Unread::Shell);
                    }
                } else if text.chars().any(char::is_whitespace) {
                    self.nested(&text, Runs::Maybe);
                }
            }
            Next::Heredoc { strip } => self.heredocs.push(Heredoc {
                delimiter: built.text(),
                quoted: built.quoted,
                strip,
            }),
        }
    }

    /// Opens or closes a block at one of the words that do (`then`, `do`, `fi`, `}`). `first`:
    /// it is the first word of its command, where the closing ones stand.
    fn block(&mut self, word: &str, first: bool) {
        match word {
            // A compound command runs only when the list it stands in gets to it, and what it
            // tests or loops over only when it does: a scope of its own to its closing word.
            "if" | "while" | "until" | "for" | "select" | "case" => {
                self.blocks.push(self.scope.len());
                self.enter_scope();
            }
            "fi" | "done" | "esac" if first => {
                let depth = self
                    .blocks
                    .pop()
                    .unwrap_or(self.scope.len().saturating_sub(1));
                self.scope.truncate(depth);
                self.tests = false;
            }
            "}" if first => {
                self.scope.pop();
            }
            "then" => {
                // After `elif`, the block of what it tested ends here.
                if std::mem::take(&mut self.tests) {
                    self.scope.pop();
                }
                self.enter_scope();
            }
            "do" => {
                self.enter_scope();
                // Inside its loop, a loop's variable is surely set, however the loop came
                // to run.
                let here = Place::inside(self.at, &self.scope, self.chain);
                for name in std::mem::take(&mut self.looping) {
                    if let Some(assigned) = self.assigned.get_mut(&name) {
                        assigned.place = Some(here.clone());
                    }
                }
            }
            "{" => self.enter_scope(),
            "else" => {
                self.scope.pop();
                self.enter_scope();
            }
            // What `elif` tests runs only when the tests before it failed.
            "elif" => {
                self.scope.pop();
                self.enter_scope();
                self.tests = true;
            }
            _ => {}
        }
    }

    /// `ends`: what ends it; after a `|` the next command reads what it writes. Returns 1 when
    /// it opens a `case`, -1 when it is the `esac` that closes one.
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
        if std::mem::take(&mut self.pattern) || self.lists > 0 {
            // A pattern, or the words of a list, run nothing: they are kept for the rules that
            // read text as written.
            self.out.push(Command {
                program: words.len(),
                sure: true,
                words,
                quoted: self.quoted,
                cwd: self.cwd.clone(),
                ..Command::default()
            });
            self.writes.clear();
            self.link(Ends::List);
            return 0;
        }
        self.here = self.place(ends);
        // The word that starts it, past the words a compound command puts first (`then case`)
        // and the variables set for it alone; and its program, past the programs that run
        // another (`builtin`, `command`, `env`, `sudo`).
        let first = words.iter().position(|word| {
            !KEYWORDS.contains(&word.text.as_str()) && assignment(&word.text).is_none()
        });
        let head = head(&words);
        let opens = first.map_or("", |at| words[at].text.as_str());
        let cases = i32::from(opens == "case") - i32::from(opens == "esac");
        self.cased = (self.cased + cases).max(0);
        // Which of a `case`'s words are patterns is not followed.
        if cases != 0 && !self.quoted {
            self.whole = false;
            self.shared.unread(Unread::Block);
        }
        let name = words
            .get(head.at)
            .map(|word| program(&word.text).to_ascii_lowercase())
            .unwrap_or_default();
        self.note_variables(&words, first, head.at, &name);
        // Builtins and names the grammar leaves out (names.rs).
        if !self.quoted {
            if let Some(why) = left_out(&words, first, head.at, &name) {
                self.whole = false;
                self.shared.unread(why);
            }
        }
        // A shell with no `-c`, `source` and `.` run what they read: the words the commands
        // before the `|` wrote.
        let sourced = matches!(name.as_str(), "source" | ".");
        self.shell_on_line |= sourced;
        let piped = self.piped.take().unwrap_or_default();
        let reads_script = (sourced || words.iter().any(|word| is_shell(&word.text)))
            && !words.iter().any(|word| is_command_flag(&word.text));
        if reads_script && !piped.is_empty() {
            for text in &piped {
                self.nested(text, Runs::NewShell);
            }
        }
        // A shell or an interpreter that runs what it reads, fed by a pipe or from a file: the
        // program it runs is not in the command line, so the command waits.
        let from_file = std::mem::take(&mut self.reads_file);
        let fed_a_program = !piped.is_empty() || from_file || self.input_moved;
        let run = &words[head.at.min(words.len())..];
        // Inside a loop, a block or a `$(…)` it reads what the command around it is given,
        // which may come later in the text (`done < file`).
        // `command -v name` only says where a program is.
        let looks_up = words[..head.at.min(words.len())]
            .windows(2)
            .any(|pair| pair[0].text == "command" && matches!(pair[1].text.as_str(), "-v" | "-V"));
        let inherits = !self.scope.is_empty() && !looks_up && surely_reads_its_program(run);
        // A program the rules do not know may run the shell or the interpreter that stands
        // among its words (`ssh-agent sh`), which then reads what the program was given.
        // The program as the word that names it: a path says whether its name can be believed.
        let named = run.first().map_or("", |word| word.text.as_str());
        let hands_on =
            !(self.shared.known)(named) && (1..run.len()).any(|at| runs_what_it_reads(&run[at..]));
        let reads = sourced || runs_what_it_reads(run) || hands_on;
        // One that only may read it (a word of it is filled in) reads it when the command
        // around it turns out to be given something: a pipe, or a redirect that comes later.
        // (The command that is given it may itself stand inside a `$(…)`.)
        self.reads_within |= reads && !looks_up && !self.scope.is_empty();
        let within = self.reads_within;
        if self.scope.is_empty() {
            self.reads_within = false;
        }
        if (fed_a_program && (reads || within)) || inherits {
            self.whole = false;
            self.shared.unread(Unread::Shell);
        }
        // A program inside a `$(…)` reads what the command around the `$(…)` is given: one
        // the rules do not judge by its words is noted for that command (words.rs).
        let holds_runner = std::mem::take(&mut self.ran_within);
        self.ran_any |= holds_runner || !(name.is_empty() || (self.shared.ruled)(named));
        // The script a shell among its words runs reads the same input; inside a `$(…)` or a
        // loop, what that is may come later in the text.
        self.feeding = fed_a_program || !self.scope.is_empty();
        // `exec < file` hands the file to every command after it.
        let execs = words[..(head.at + 1).min(words.len())]
            .iter()
            .any(|word| word.text == "exec");
        if execs && from_file {
            self.input_moved = true;
            self.whole = false;
            self.shared.unread(Unread::Shell);
        }
        // Whatever it is, it reads what those commands wrote (`echo '…' | tr … | xargs curl`).
        self.shared.spend(8 * piped.len());
        self.inputs.extend(piped.iter().cloned());
        if pipes {
            // What this command prints is known when it is `echo`, `printf` or `cat` with
            // plain words: no variable, nothing `printf` or `echo -e` would rewrite.
            let prints = matches!(name.as_str(), "echo" | "printf" | "cat")
                && head.sure
                && words[head.at..].iter().all(|word| {
                    !word.expands && (name == "echo" || !word.text.contains(['%', '\\']))
                })
                && (name != "echo" || !words.iter().any(|word| word.text.contains('\\')))
                && (name != "cat" || words.len() == head.at + 1);
            let mut texts = piped;
            self.piped_plain = (texts.is_empty() || self.piped_plain) && prints;
            if !self.piped_full {
                if matches!(name.as_str(), "echo" | "printf") {
                    // What it prints is its words in one line: a phrase in them stays whole.
                    texts.push(
                        words[(head.at + 1).min(words.len())..]
                            .iter()
                            .map(|word| word.text.as_str())
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                } else {
                    texts.extend(words.iter().map(|word| word.text.clone()));
                }
            }
            if texts.len() > MAX_PIPED {
                // Too long a pipeline to carry along: it is not read whole, and no more of
                // it is kept.
                texts.clear();
                self.piped_full = true;
                self.whole = false;
                self.shared.unread(Unread::Long);
            }
            self.piped = Some(texts);
        } else {
            self.piped_plain = true;
            self.piped_full = false;
        }
        // `env -C folder` and `sudo -D folder` run this one command in another folder.
        let stays_in = self.cwd.clone();
        match &head.chdir {
            None => {}
            Some((_, true)) => self.cwd = Cwd::unknown(),
            Some((folder, false)) => self.cwd = self.cwd.enter(folder),
        }
        // What `env -S` is given is split into the command to run.
        for text in &head.split {
            self.nested(text, Runs::NewShell);
        }
        // The words after a shell's `-c` are commands themselves (shells.rs).
        self.shell_scripts(&words, head.at, (self.shared.known)(named));
        // `eval`, `trap` and `watch` join their words into one command line.
        let joined = match name.as_str() {
            // What `eval` runs, runs here: what it sets and where it goes stay.
            "eval" => Some(Runs::Here),
            "trap" => Some(Runs::Apart),
            "watch" => Some(Runs::NewShell),
            _ => None,
        };
        if let Some(runs) = joined {
            let given = &words[head.at + 1..];
            // Text run from words is not followed: the command waits. It is still read, for a
            // limit written out in it.
            self.whole = false;
            self.shared.unread(Unread::Eval);
            let line = given
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            self.nested(&line, runs);
        }
        let cwd = match head.chdir {
            Some(_) => std::mem::replace(&mut self.cwd, stays_in),
            None => self.cwd.clone(),
        };
        // A `cd` moves the commands after it, when the shell itself runs it.
        let own = first.map(|at| {
            at + words[at..]
                .iter()
                .take_while(|word| matches!(word.text.as_str(), "builtin" | "command"))
                .count()
        });
        let mover = own
            .and_then(|at| words.get(at))
            .map(|word| word.text.to_ascii_lowercase())
            .unwrap_or_default();
        // The text opens with a `cd` to a folder that is there: it does not fail, so what
        // follows its `&&` runs as surely as what follows a `;` (`cd /project && W=sub; …`).
        match mover.as_str() {
            "cd" | "pushd" | "chdir" | "set-location" => {
                let given = &words[own.unwrap_or_default() + 1..];
                let folder = given
                    .iter()
                    .find(|word| word.text == "-" || !word.text.starts_with('-'));
                // An option that is not one of its own makes it fail, or mean something else.
                let odd = given.iter().any(|word| {
                    word.text.starts_with('-')
                        && !matches!(word.text.as_str(), "-" | "--" | "-L" | "-P" | "-e" | "-@")
                });
                let entered = match folder {
                    _ if odd => Cwd::unknown(),
                    // With `CDPATH` set, a folder's name does not say where it lies.
                    Some(_) if self.assigned.contains_key("CDPATH") => Cwd::unknown(),
                    None if mover == "pushd" => Cwd::unknown(),
                    None if !self.home_holds() => Cwd::unknown(),
                    None => self.cwd.enter("~"),
                    Some(folder) if folder.text == "-" || folder.expands => Cwd::unknown(),
                    Some(folder) => self.cwd.enter(&folder.text),
                };
                // A `cd` is never taken as sure to run: it may fail (a folder that cannot be
                // entered, an option it does not know), so what follows its `&&` may not run.
                self.cwd = if self.repeats && !self.scope.is_empty() {
                    // In a loop or a function it may run any number of times, from anywhere.
                    Cwd::unknown()
                } else {
                    // It may not run (`false && cd x`), or may fail: the commands after it
                    // run there, or where the ones before it did.
                    self.cwd.or(&entered)
                };
            }
            "popd" => self.cwd = Cwd::unknown(),
            _ => {}
        }
        self.out.push(Command {
            program: head.at,
            sure: head.sure,
            fed: head.fed,
            words,
            writes: std::mem::take(&mut self.writes),
            input: std::mem::take(&mut self.inputs),
            quoted: self.quoted,
            cwd,
            inner: false,
            reads_input: fed_a_program,
            holds_runner,
        });
        self.feeding = false;
        self.link(ends);
        cases
    }

    /// Reads `text` as a command line of its own, run as `runs` says. Text that certainly runs
    /// and cannot be followed makes the whole read not whole.
    pub(super) fn nested(&mut self, text: &str, runs: Runs) {
        let strict = runs != Runs::Maybe;
        if self.depth >= MAX_DEPTH || self.shared.over() {
            if strict {
                self.whole = false;
                self.shared.unread(Unread::Long);
            }
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        poison_scan(&chars, &self.shared);
        // Text that may be no command at all gives no reason why the command is not read.
        let why = self.shared.why();
        let same_shell = runs != Runs::NewShell;
        let outer = self.facts_for(same_shell);
        let quoted = if strict { self.quoted } else { true };
        let read = |facts: Rc<Facts>| {
            let mut reader = Reader::new(
                &chars,
                self.depth + 1,
                quoted,
                self.cwd.clone(),
                facts,
                self.shared.clone(),
            );
            // A script this shell certainly runs reads what the command that runs it is given.
            reader.input_moved = strict && (self.feeding || self.input_moved);
            reader.commands(None);
            reader.heredoc_bodies();
            reader
        };
        let mut reader = read(outer.clone());
        // Text a shell on the line certainly runs is held to the same grammar as the line
        // (grammar.rs), and to the same comparison of the commands the two readers saw.
        if strict && !self.quoted {
            self.shared.spend(chars.len());
            let gate = grammar(text);
            let outside = match gate.outside {
                Some(outside) => Some(outside.unread()),
                None if !same_shapes(&gate.shapes, &shapes(&reader.out)) => Some(Unread::Other),
                None => None,
            };
            if let Some(why) = outside {
                self.whole = false;
                self.shared.unread(why);
            }
            self.shared.fed.borrow_mut().extend(gate.fed);
        }
        // Text a shell runs sets variables of its own: it is read once more with those.
        if strict && !reader.assigned.is_empty() {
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
            let facts = Rc::new(facts);
            reader = read(facts.clone());
            // A third reading would be needed to follow what the second one learned.
            let mut settled = reader.learned();
            for (name, value) in &facts.known {
                if !reader.assigned.contains_key(name) {
                    settled.known.insert(name.clone(), value.clone());
                }
            }
            for (name, at) in &facts.whole_words {
                if !reader.assigned.contains_key(name) {
                    settled.whole_words.insert(name.clone(), at.clone());
                }
            }
            settled.home &= outer.home;
            if settled != *facts {
                self.whole = false;
                self.shared.unread(Unread::Long);
            }
        }
        if !strict {
            self.shared.keep_why(why);
        }
        for command in &mut reader.out {
            command.inner = true;
        }
        self.out.append(&mut reader.out);
        for (variable, inner) in reader.assigned {
            let assigned = self.assigned.entry(variable).or_default();
            if runs == Runs::Here {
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
        self.repeats |= reader.repeats;
        if runs == Runs::Here {
            self.cwd = reader.cwd;
            if !reader.unseen.is_empty() {
                self.all_unknown();
            }
        }
        if strict && !reader.whole {
            self.whole = false;
        }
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
                self.shared.unread(Unread::Open);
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
                reads: op == "<" || op == "<>",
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
                if self.shared.over() {
                    self.whole = false;
                    self.shared.unread(Unread::Long);
                    break;
                }
                self.shared.spend(body.len());
                command.input.push(body.clone());
            }
            // `cat <<EOF |` with the command that reads it on a later line.
            if let Some(piped) = &mut self.piped {
                // An unquoted heredoc is filled in by the shell before anything reads it.
                self.piped_plain &= heredoc.quoted || !body.contains(['$', '`']);
                piped.push(body.clone());
                self.inputs.push(body.clone());
            } else if self.nesting > 0 {
                // `python3 -c "$(cat <<EOF …)"`: the command around the `$(…)` gets it.
                self.inputs.push(body.clone());
            }
            if self.depth >= MAX_DEPTH {
                // Too deep to read: it matters where a shell runs it, or fills it in.
                if self.shell_on_line || !heredoc.quoted {
                    self.whole = false;
                    self.shared.unread(Unread::Long);
                }
                continue;
            }
            // An unquoted heredoc is filled in by this shell before anything reads it: the
            // commands in its `$(…)` run here, and what a shell is handed is the text with this
            // shell's variables put in, which is only known when all of them are.
            let mut handed = body.clone();
            if !heredoc.quoted {
                let chars: Vec<char> = body.chars().collect();
                let mut reader = Reader::new(
                    &chars,
                    self.depth + 1,
                    self.quoted,
                    self.cwd.clone(),
                    self.facts_for(true),
                    self.shared.clone(),
                );
                let mut filled = Building::default();
                reader.double(&mut filled, false);
                self.whole &= reader.whole;
                for command in &mut reader.out {
                    command.inner = true;
                }
                self.out.append(&mut reader.out);
                if self.shell_on_line {
                    if filled.unknown {
                        self.whole = false;
                        self.shared.unread(Unread::Shell);
                    }
                    handed = filled.text();
                }
            }
            if self.shell_on_line {
                self.nested(&handed, Runs::NewShell);
            } else {
                self.nested(&body, Runs::Maybe);
            }
        }
    }
}
