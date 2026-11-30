//! Reads a shell command into the commands and words in it, for Autopilot's hard limits
//! (autopilot_hard_limits/asked.rs).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The Safe steps reader (autopilot_safe_command.rs) refuses whatever runs another command or writes a file (`$(…)`, a backtick, a redirect, a bracket), which is right for an allow list and wrong here: on All but limits those commands are approved, so the hard limits have to be found inside them. This reader follows them instead: the commands inside `$(…)`, backticks, `<(…)`, brackets and `${…}` are read too, a redirect and its file are left out of the words, a heredoc's text and a quoted word holding spaces are read as commands as well (a shell handed them would run them), and `{a,b}` is expanded. Text a shell on the same line certainly runs (the words after its `-c`, what `eval`, `trap`, `watch` or `env -S` is given, `bash <<EOF`, `bash <<< '…'`, `echo '…' | cat | sh`) is read with the same care as the command line itself; any other quoted text only for a limit written out in it, so a commit message or a search pattern is never the reason a command waits. It never refuses a command for what it does; it says the read is not whole only when it cannot follow the text to its end (a quote, a `$(` or a `${` left open, a backtick without its pair, nesting too deep, a command a shell is handed encoded).
//! A word is what the shell makes of it, so what a shell does before a command sees its words is followed where the text leaves no doubt, and marked where it does. A variable the command line itself sets once to plain text, at a place that surely ran before the use (variables.rs), is put in where it is used, split at its spaces when it stands outside quotes; a loop over plain words is read once for each word. Any other variable or substitution leaves its word marked as one the shell fills in (`unknown`), as one it may split or drop when it stands outside quotes, and as one that may turn out to start with a `-` when it starts the word. A `cd` adds the folder it names to the folders the commands after it may run in (folders.rs): it may not run, or may fail. The words before a program are read as the options of the programs that run another (wrappers.rs). And what one command of a pipeline writes is what the next ones read.
//! The reader never guesses. Text a shell runs that is not in the command line as plain words (a pipe into `sh` from anything but `echo`, a here-string holding a variable), a `source`, an `eval` of a variable, an option of a wrapper it does not know, and work past what the text's length allows (variables.rs, `Shared`) all leave the read marked not whole, or the word marked unknown, so the rules make the command wait for the user instead of approving it (autopilot_hard_limits/asked.rs).
//!
//! SEE-ALSO: server/src/server/autopilot_safe_command.rs (the strict reader of the allow list).

use std::collections::HashMap;
use std::rc::Rc;

use super::braces::expand_braces;
use super::folders::{is_folder, Cwd};
pub(super) use super::names::KEYWORDS;
pub(in crate::server) use super::names::{assignment, program};
use super::names::{is_command_flag, is_shell, runs_its_flag};
use super::variables::{poison_scan, Assigned, Ends, Facts, Place, Shared};
use super::wrappers::head;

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
    /// It holds a variable or a substitution whose value the text does not give (a wildcard
    /// alone is not that: what it becomes starts as written).
    pub unknown: bool,
    /// It starts with something the shell fills in, so it may turn out to start with a `-`.
    pub starts_open: bool,
    /// The word as written, where [`Word::text`] was lowercased (autopilot_hard_limits/asked.rs).
    pub raw: String,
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

/// How many words of a pipeline are kept for the commands after its `|`.
const MAX_PIPED: usize = 64;

/// Reads `text` the way a POSIX shell splits it. It is read once to learn which variables the
/// text itself sets, then again with those put in where they are used, until a reading learns
/// nothing new. A text that takes more work than its length allows, or whose readings do not
/// settle, is not read whole.
pub(in crate::server) fn read(text: &str) -> Reading {
    let chars: Vec<char> = text.chars().collect();
    let shared = Rc::new(Shared::new(chars.len()));
    poison_scan(&chars, &shared);
    let (reader, settled) = settle(&chars, Facts::default(), &shared);
    let mut reading = Reading {
        whole: reader.whole && settled,
        commands: reader.out,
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
    let ways: usize = loops.iter().map(|(_, items)| items.len()).product();
    if !loops.is_empty() && ways <= MAX_PICKS {
        reading.commands.clear();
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
            let (mut reader, settled) = settle(&chars, facts, &shared);
            reading.whole &= reader.whole && settled;
            reading.commands.append(&mut reader.out);
        }
    }
    reading.whole &= !shared.over();
    reading
}

/// How many ways to pick the words of a text's loop variables are each read.
const MAX_PICKS: usize = 16;

/// Reads the text again and again with what the reading before learned, until one learns
/// nothing new; whether it got there.
fn settle<'a>(chars: &'a [char], facts: Facts, shared: &Rc<Shared>) -> (Reader<'a>, bool) {
    let mut reader = pass(chars, Rc::new(facts), shared);
    for _ in 1..MAX_PASSES {
        let learned = reader.learned();
        if learned == *reader.facts || shared.over() {
            break;
        }
        reader = pass(chars, Rc::new(learned), shared);
    }
    let settled = reader.learned() == *reader.facts;
    (reader, settled)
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
    chars: Vec<(char, bool)>,
    expands: bool,
    splits: bool,
    started: bool,
    /// Part of it was quoted or escaped (a heredoc's delimiter then keeps its text as written).
    quoted: bool,
    unknown: bool,
    starts_open: bool,
}

impl Building {
    fn push(&mut self, c: char, literal: bool) {
        self.chars.push((c, literal));
        self.started = true;
    }

    fn text(&self) -> String {
        self.chars.iter().map(|(c, _)| *c).collect()
    }

    /// The shell fills in a value the text does not give, here.
    fn open(&mut self) {
        self.starts_open |= self.chars.is_empty();
        self.unknown = true;
        self.expands = true;
    }

    fn word(&self, text: String, more: bool) -> Word {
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
    /// The variables of the `for` whose `do` comes next.
    pub(super) looping: Vec<String>,
    /// The command that is ending.
    pub(super) here: Place,
    /// Where the text runs something that may set any variable (`source`, `eval`).
    pub(super) unseen: Vec<usize>,
    /// The text holds a loop or a function.
    pub(super) repeats: bool,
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
            looping: Vec::new(),
            here: Place::default(),
            unseen: Vec::new(),
            repeats: false,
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
                    // `name() { … }` runs its commands later, wherever it is called.
                    self.repeats |= word.started && list.is_none() && self.peek(1) == Some(')');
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
            Next::Target { writes, stream } => {
                let text = built.text();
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
                    self.whole &= !built.unknown;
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
            "fi" | "done" | "}" if first => {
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
        let name = words
            .get(head.at)
            .map(|word| program(&word.text).to_ascii_lowercase())
            .unwrap_or_default();
        self.note_variables(&words, first, head.at, &name);
        // A shell with no `-c`, `source` and `.` run what they read: the words the commands
        // before the `|` wrote.
        let sourced = matches!(name.as_str(), "source" | ".");
        self.shell_on_line |= sourced;
        let piped = self.piped.take().unwrap_or_default();
        let reads_script = (sourced || words.iter().any(|word| is_shell(&word.text)))
            && !words.iter().any(|word| is_command_flag(&word.text));
        if reads_script && !piped.is_empty() {
            // Only text the reader has in full can be read as what the shell will run.
            self.whole &= self.piped_plain;
            for text in &piped {
                self.nested(text, Runs::NewShell);
            }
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
                texts.extend(words.iter().map(|word| word.text.clone()));
            }
            if texts.len() > MAX_PIPED {
                // Too long a pipeline to carry along: it is not read whole, and no more of
                // it is kept.
                texts.clear();
                self.piped_full = true;
                self.whole = false;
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
        // The words after a shell's `-c` are commands themselves.
        let mut shell = false;
        let mut power_shell = false;
        let mut after_flag = false;
        for word in &words {
            let lower = word.text.to_ascii_lowercase();
            let option = lower.starts_with('-');
            let runs = shell && after_flag && !option;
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
            if let Some(rest) = lower.strip_prefix("--command=") {
                let text = word.text[word.text.len() - rest.len()..].to_string();
                self.nested(&text, Runs::NewShell);
            }
            shell |= runs_its_flag(&word.text);
            power_shell |= matches!(program(&lower), "pwsh" | "powershell");
            if runs {
                self.nested(&word.text, Runs::NewShell);
                // The shell fills the word in before the new one reads it.
                self.whole &= !word.unknown;
            } else if word.text.chars().any(char::is_whitespace) {
                // Of `NAME='some text'`, the text: the name is set by this command, not in it.
                let text = assignment(&word.text).map_or(word.text.as_str(), |(_, _, value)| value);
                self.nested(text, Runs::Maybe);
            }
        }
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
            // What the shell fills in is part of the text they run, and is not in the words.
            self.whole &= !given.iter().any(|word| word.unknown);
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
        let mut surely_moves = false;
        match mover.as_str() {
            "cd" | "pushd" | "chdir" | "set-location" => {
                let folder = words[own.unwrap_or_default() + 1..]
                    .iter()
                    .find(|word| word.text == "-" || !word.text.starts_with('-'));
                let entered = match folder {
                    // With `CDPATH` set, a folder's name does not say where it lies.
                    Some(_) if self.assigned.contains_key("CDPATH") => Cwd::unknown(),
                    None if mover == "pushd" => Cwd::unknown(),
                    None => self.cwd.enter("~"),
                    Some(folder) if folder.text == "-" || folder.expands => Cwd::unknown(),
                    Some(folder) => self.cwd.enter(&folder.text),
                };
                surely_moves = mover == "cd"
                    && self.depth == 0
                    && self.out.is_empty()
                    && self.scope.is_empty()
                    && self.here.alone
                    && folder.is_some_and(|folder| !folder.expands && is_folder(&folder.text));
                self.cwd = if surely_moves {
                    entered
                } else if self.repeats && !self.scope.is_empty() {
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
        });
        self.link(if surely_moves && ends == Ends::And {
            Ends::List
        } else {
            ends
        });
        cases
    }

    /// Reads `text` as a command line of its own, run as `runs` says. Text that certainly runs
    /// and cannot be followed makes the whole read not whole.
    pub(super) fn nested(&mut self, text: &str, runs: Runs) {
        let strict = runs != Runs::Maybe;
        if self.depth >= MAX_DEPTH || self.shared.over() {
            self.whole &= !strict;
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        poison_scan(&chars, &self.shared);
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
            reader.commands(None);
            reader.heredoc_bodies();
            reader
        };
        let mut reader = read(outer.clone());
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
            self.whole &= settled == *facts;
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
        // Not arithmetic: read again as brackets, without what was read out of it.
        self.at = start;
        self.out.truncate(found);
        false
    }

    /// Whether the next of `)`, `;`, a new line and `(` on from here is a `)`: the words up to
    /// it are `case` patterns.
    fn pattern_ahead(&self) -> bool {
        self.chars[self.at + 1..]
            .iter()
            .find(|c| matches!(c, ')' | ';' | '\n' | '('))
            == Some(&')')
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
        word.open();
        word.started = true;
        self.nested(&text, Runs::Apart);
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
                self.out.append(&mut reader.out);
                if self.shell_on_line {
                    self.whole &= !filled.unknown;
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
