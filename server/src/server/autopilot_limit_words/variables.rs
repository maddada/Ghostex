//! What a reading of a command line learns about the variables it sets, and where a value it
//! gave counts (reader.rs puts those values in where they are used).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! A variable's value is put in only when the text leaves no doubt about it: the name is set once, by a command that only sets variables, to plain text, at a place that surely ran before the use ([`Place`]), and nothing else in the text can set it. Anything that may set it another way makes the name unknown for the whole text: a second assignment, `export`, `declare`, `local`, `readonly` or `unset` of it, `read`, `printf -v`, `mapfile`, `getopts` or `let` naming it, `${NAME:=…}`, arithmetic, an element of it (`NAME[0]=`), `NAME=…` handed to any program or written in quoted text. From a `source`, a `.` or an `eval` of text the reader cannot see, every variable is unknown and so is the folder commands run in. A shell started from the text (`bash -c`, a pipe into `sh`) does not get the text's variables: only exported ones would reach it, and an exported name is unknown. An unknown variable is left as a word the shell may change, and the rules make the command wait wherever such a word decides what runs or what is written (autopilot_hard_limits/asked.rs).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::folders::Cwd;
use super::names::reserved;
use super::reader::{assignment, Reader, Word};
use super::unread::{Unread, Unreads};

/// The longest value put in for a variable. A longer one is left unknown.
pub(super) const MAX_VALUE: usize = 256;

/// What every reading of one command line shares: how much work was spent on it, and the names
/// found set in ways that leave them unknown.
pub(super) struct Shared {
    spent: Cell<usize>,
    why: Cell<Unreads>,
    limit: usize,
    pub(super) poisoned: RefCell<HashSet<String>>,
    /// The programs quoted heredocs are handed to in the scripts shells on the line run.
    pub(super) fed: RefCell<Vec<String>>,
    /// Whether a program, by its name lowercased, is one the rules know: its words are what
    /// it reads or writes, never a command it hands on (words.rs `known_program`).
    pub(super) known: fn(&str) -> bool,
    /// Whether a program is one the rules judge by its words (words.rs `ruled_program`).
    pub(super) ruled: fn(&str) -> bool,
}

impl Shared {
    /// For a text of `length` characters. The work allowed grows with the text and no faster:
    /// values put in, text read again out of quotes and every word made count toward it, so
    /// nothing a short text sets off can run long.
    pub(super) fn new(length: usize, known: fn(&str) -> bool, ruled: fn(&str) -> bool) -> Self {
        Self {
            known,
            ruled,
            spent: Cell::new(0),
            why: Cell::new(Unreads::default()),
            limit: 48 * length + 4096,
            poisoned: RefCell::new(HashSet::new()),
            fed: RefCell::new(Vec::new()),
        }
    }

    pub(super) fn spend(&self, work: usize) {
        self.spent.set(self.spent.get().saturating_add(work));
    }

    pub(super) fn over(&self) -> bool {
        self.spent.get() > self.limit
    }

    /// Notes why the text is not read whole, for what the agent is told.
    pub(super) fn unread(&self, why: Unread) {
        let mut all = self.why.get();
        all.add(why);
        self.why.set(all);
    }

    /// A `source` or an `eval` made the variables after it unknown.
    pub(super) fn sourced(&self) {
        let mut all = self.why.get();
        all.sourced();
        self.why.set(all);
    }

    /// A variable was set where the command before it may have failed.
    pub(super) fn chained(&self) {
        let mut all = self.why.get();
        all.chained();
        self.why.set(all);
    }

    pub(super) fn why(&self) -> Unreads {
        self.why.get()
    }

    /// Puts back the reasons held before a reading that does not count.
    pub(super) fn keep_why(&self, why: Unreads) {
        self.why.set(why);
    }
}

/// Names the text sets where no command shows it: `${NAME=…}` and `${NAME:=…}`, and whatever
/// stands in `((…))`, where a bare name is a variable.
pub(super) fn poison_scan(chars: &[char], shared: &Shared) {
    let name_at = |from: usize| -> String {
        chars[from..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
            .collect()
    };
    let mut poisoned = shared.poisoned.borrow_mut();
    let mut at = 0;
    while at + 1 < chars.len() {
        match (chars[at], chars[at + 1]) {
            ('$', '{') => {
                let name = name_at(at + 2);
                let after = at + 2 + name.len();
                let sets = matches!(chars.get(after), Some('='))
                    || (chars.get(after) == Some(&':') && chars.get(after + 1) == Some(&'='));
                if sets && !name.is_empty() {
                    poisoned.insert(name);
                }
                at += 2;
            }
            ('(', '(') => {
                at += 2;
                while at < chars.len() && !(chars[at] == ')' && chars.get(at + 1) == Some(&')')) {
                    if chars[at].is_ascii_alphabetic() || chars[at] == '_' {
                        let name = name_at(at);
                        at += name.len();
                        poisoned.insert(name);
                    } else {
                        at += 1;
                    }
                }
            }
            _ => at += 1,
        }
    }
}

/// What a reading of the text says about its variables, for the next reading.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Facts {
    /// The variables whose value the text gives, and where each is set: it holds for what
    /// surely runs after that ([`Place`]).
    pub(super) known: HashMap<String, (String, Place)>,
    /// The variables every value of which the text gives, none holding a blank or a wildcard
    /// (a loop over plain words), and where each is first set: the shell makes one word of
    /// such a variable, whichever value it holds.
    pub(super) whole_words: HashMap<String, Place>,
    /// The text leaves `HOME` alone, so `$HOME` is the home folder.
    pub(super) home: bool,
    /// From here on the text has run something that may set any variable (`source`, an `eval`
    /// of text it does not show): nothing is known after it. The text's length and more when
    /// there is no such place.
    pub(super) unseen_from: usize,
    /// The plain words each loop variable holds in turn (`for V in a b c`).
    pub(super) loops: Vec<(String, Vec<String>)>,
    /// One of those words for each loop variable: the text is read once for every way to pick
    /// them (reader.rs `read`), so a word such as `run-$V.txt` is read as each file it names.
    pub(super) picked: HashMap<String, String>,
}

impl Default for Facts {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            whole_words: HashMap::new(),
            home: true,
            unseen_from: usize::MAX,
            loops: Vec::new(),
            picked: HashMap::new(),
        }
    }
}

/// Where in the text a variable is set, as far as it says what runs before what. A value counts
/// for a later use only where the command that set it surely ran first: the use stands in the
/// same bracket, block or `$(…)` or one inside it, and the command was the first of its
/// `&&`/`||` chain, or the use follows it in a chain of `&&` alone. `false && X=status; git $X`
/// sets nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Place {
    /// Where the command ends.
    at: usize,
    /// The brackets, blocks and substitutions open around it, outermost first.
    scope: Vec<u32>,
    /// Its `&&`/`||` chain.
    chain: u32,
    /// It is the first command of its chain, and no part of a pipeline or a background job.
    pub(super) alone: bool,
    /// It is part of a pipeline or a background job, which set nothing for the shell itself, or
    /// stands in a `case`, where only one arm runs.
    apart: bool,
}

impl Place {
    /// The start of a block, for what is surely set inside it.
    pub(super) fn inside(at: usize, scope: &[u32], chain: u32) -> Place {
        Place {
            at,
            scope: scope.to_vec(),
            chain,
            alone: true,
            apart: false,
        }
    }
}

/// What ends a command.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ends {
    /// `;`, a new line, a bracket, the end of the text.
    List,
    And,
    Or,
    Pipe,
    Background,
}

/// How a name was set in the text.
#[derive(Default)]
pub(super) struct Assigned {
    pub(super) times: u32,
    /// Its value, when it was set once, by a command that only sets variables, to plain text.
    pub(super) value: Option<String>,
    /// The first command that set it.
    pub(super) place: Option<Place>,
    /// It may hold a blank or a wildcard, or a value the text does not give.
    pub(super) wild: bool,
    /// The plain words a `for` gives it in turn, when that is all that sets it.
    pub(super) items: Option<Vec<String>>,
}

/// A value the shell keeps as one word when it stands outside quotes: no blank, no wildcard.
pub(super) fn one_word(value: &str) -> bool {
    !value.is_empty() && !value.contains([' ', '\t', '\n', '*', '?', '['])
}

impl<'a> Reader<'a> {
    /// What this reading learned: the variables the text sets once, to plain text, in a command
    /// that only sets variables, and the loop variables that only ever hold one plain word.
    /// None when it also sets `IFS`, which changes how a value is split.
    pub(super) fn learned(&self) -> Facts {
        let poisoned = self.shared.poisoned.borrow();
        let unseen_from = match self.unseen.iter().min() {
            None => usize::MAX,
            // Where the text repeats or defers commands, such a place counts everywhere.
            Some(_) if self.repeats => 0,
            Some(first) => *first,
        };
        let mut facts = Facts {
            home: !self.assigned.contains_key("HOME") && !poisoned.contains("HOME"),
            unseen_from,
            picked: self.facts.picked.clone(),
            ..Facts::default()
        };
        if self.assigned.contains_key("IFS") || poisoned.contains("IFS") {
            facts.home = false;
            return facts;
        }
        for (name, assigned) in &self.assigned {
            let Some(place) = assigned.place.clone() else {
                continue;
            };
            if poisoned.contains(name) || reserved(name) {
                continue;
            }
            match &assigned.value {
                Some(value) if assigned.times == 1 && value.chars().count() <= MAX_VALUE => {
                    facts.known.insert(name.clone(), (value.clone(), place));
                }
                _ if !assigned.wild => {
                    facts.whole_words.insert(name.clone(), place);
                    // Only the `for` itself sets it.
                    if let Some(items) = assigned.items.clone().filter(|_| assigned.times == 2) {
                        facts.loops.push((name.clone(), items));
                    }
                }
                _ => {}
            }
        }
        facts.loops.sort();
        facts
    }

    /// The facts for text read out of this one at this point. Text this shell runs itself
    /// (`eval`, a substitution) starts with what holds here; a shell started for it (`bash -c`)
    /// starts with nothing but the home folder.
    pub(super) fn facts_for(&self, same_shell: bool) -> Rc<Facts> {
        if !same_shell || (self.facts.known.is_empty() && self.facts.whole_words.is_empty()) {
            return Rc::new(Facts {
                home: self.home_holds(),
                ..Facts::default()
            });
        }
        // For the text read out of here, what holds here was set before it began.
        let before = Place {
            alone: true,
            ..Place::default()
        };
        Rc::new(Facts {
            known: self
                .facts
                .known
                .iter()
                .filter(|(_, (_, place))| self.holds(place))
                .map(|(name, (value, _))| (name.clone(), (value.clone(), before.clone())))
                .collect(),
            whole_words: self
                .facts
                .whole_words
                .iter()
                .filter(|(_, place)| self.holds(place))
                .map(|(name, _)| (name.clone(), before.clone()))
                .collect(),
            home: self.home_holds(),
            unseen_from: usize::MAX,
            loops: Vec::new(),
            picked: self.facts.picked.clone(),
        })
    }

    /// Whether what the text set at `place` holds here: the command that set it surely ran
    /// before this point ([`Place`]), and nothing that may set any variable ran since.
    pub(super) fn holds(&self, place: &Place) -> bool {
        let same_chain = place.chain == self.chain && !self.chain_or && !self.chain_pipe;
        let before = place.at <= self.at
            && !place.apart
            && self.scope.starts_with(&place.scope)
            && self.at < self.facts.unseen_from;
        // Set after an `&&` or an `||` and used past the end of that chain: it may not be set.
        if before && !(place.alone || same_chain) {
            self.shared.chained();
        }
        before && (place.alone || same_chain)
    }

    /// `$HOME` is the home folder here: the text leaves it alone.
    pub(super) fn home_holds(&self) -> bool {
        self.facts.home && self.at < self.facts.unseen_from
    }

    /// Where the command ending here stands, for a variable it sets. `ends`: what ends it.
    pub(super) fn place(&self, ends: Ends) -> Place {
        let apart =
            self.chain_pipe || self.cased > 0 || matches!(ends, Ends::Pipe | Ends::Background);
        Place {
            at: self.at,
            scope: self.scope.clone(),
            chain: self.chain,
            alone: self.chained == 0 && !apart,
            apart,
        }
    }

    pub(super) fn enter_scope(&mut self) {
        self.scopes += 1;
        self.scope.push(self.scopes);
    }

    /// The variable written at `$`, as `$NAME` or `${NAME}` and nothing fancier, and how many
    /// characters name it.
    pub(super) fn name_here(&self) -> Option<(String, usize)> {
        let rest = &self.chars[self.at + 1..];
        let braced = usize::from(rest.first() == Some(&'{'));
        let name: String = rest[braced..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
            .collect();
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        if braced == 1 && rest.get(1 + name.len()) != Some(&'}') {
            return None;
        }
        let length = 1 + name.len() + 2 * braced;
        Some((name, length))
    }

    /// The text the variable written at `$` stands for, and how many characters name it: the
    /// value the text gave it before here, or `$HOME` itself, which later rules know.
    pub(super) fn known_here(&self) -> Option<(String, usize)> {
        let (name, length) = self.name_here()?;
        if name == "HOME" {
            return self.home_holds().then(|| ("$HOME".to_string(), length));
        }
        if self.shared.poisoned.borrow().contains(&name) || reserved(&name) {
            return None;
        }
        // A loop variable, in the reading that picks this word for it.
        if let (Some(value), Some(place)) = (
            self.facts.picked.get(&name),
            self.facts.whole_words.get(&name),
        ) {
            return self.holds(place).then(|| (value.clone(), length));
        }
        let (value, place) = self.facts.known.get(&name)?;
        // Before the text sets it, it holds whatever it held.
        self.holds(place).then(|| (value.clone(), length))
    }

    /// Whether the variable written at `$` is one the shell makes a single word of.
    pub(super) fn one_word_here(&self) -> bool {
        self.name_here().is_some_and(|(name, _)| {
            self.facts
                .whole_words
                .get(&name)
                .is_some_and(|place| self.holds(place))
        })
    }

    /// Moves on in the `&&`/`||` chain, or to the next one, after a command ended.
    pub(super) fn link(&mut self, ends: Ends) {
        self.chain_open = !matches!(ends, Ends::List | Ends::Background);
        match ends {
            Ends::And => self.chained += 1,
            Ends::Or => {
                self.chained += 1;
                self.chain_or = true;
            }
            Ends::Pipe => {
                self.chained += 1;
                self.chain_pipe = true;
            }
            Ends::List | Ends::Background => {
                self.chain += 1;
                self.chained = 0;
                self.chain_or = false;
                self.chain_pipe = false;
            }
        }
    }

    /// From here on nothing is known: text the reader cannot see ran (`source`, an `eval` of a
    /// variable), which may set any variable and go to any folder.
    pub(super) fn all_unknown(&mut self) {
        self.unseen.push(self.at);
        self.shared.sourced();
        self.cwd = Cwd::unknown();
    }

    /// A name the text sets in a way that leaves its value unknown.
    fn poison(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        let assigned = self.assigned.entry(name.to_string()).or_default();
        assigned.times += 2;
        assigned.wild = true;
    }

    /// Notes the variables a command sets. `first` is where its first word that is no keyword
    /// and no `NAME=value` stands, `at` where its program stands (past `builtin`, `command`
    /// and the like), `name` the program.
    pub(super) fn note_variables(
        &mut self,
        words: &[Word],
        first: Option<usize>,
        at: usize,
        name: &str,
    ) {
        let here = self.here.clone();
        let named = |text: &str| -> String {
            text.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        };
        // `NAME=value` handed to a program or written in quoted text, and `NAME[1]=value`: the
        // name is set in a way that is not followed.
        let from = if self.quoted {
            0
        } else {
            first.unwrap_or(words.len())
        };
        for word in &words[from..] {
            let variable = named(&word.text);
            let rest = &word.text[variable.len()..];
            let sets = rest.starts_with('=') || rest.starts_with("+=") || rest.starts_with('[');
            if sets && !variable.is_empty() && !variable.starts_with(|c: char| c.is_ascii_digit()) {
                self.poison(&variable);
            }
        }
        if self.quoted {
            return;
        }
        // The words before the program. Alone they are the command (`A=1 B=2`), and a name set
        // so, once, to plain text, is known from here on. Before a program they are set for it
        // (`A=1 make`), which leaves the name unknown.
        let alone = first.is_none();
        for word in &words[..from] {
            let Some((variable, appends, value)) = assignment(&word.text) else {
                continue;
            };
            if !alone {
                self.poison(variable);
                continue;
            }
            let assigned = self.assigned.entry(variable.to_string()).or_default();
            assigned.times += 1;
            assigned.place.get_or_insert_with(|| here.clone());
            assigned.wild |= word.expands || !one_word(value);
            assigned.value =
                (!appends && !word.expands && assigned.times == 1).then(|| value.to_string());
        }
        let given = words.get(at + 1..).unwrap_or_default();
        let plain = |word: &&Word| !word.text.starts_with('-');
        // A name the shell fills in may be any name.
        let names_any = |word: &Word| word.starts_open || named(&word.text).is_empty();
        match name {
            // Text the reader cannot see: a file, or a variable's value.
            "source" | "." => self.all_unknown(),
            // A function runs its commands whenever it is called: not followed.
            "function" => {
                self.whole = false;
                self.shared.unread(Unread::Function);
            }
            "eval" if given.iter().any(|word| word.expands) => self.all_unknown(),
            "export" | "declare" | "typeset" | "local" | "readonly" | "unset" => {
                // `declare -n` makes a name stand for another.
                let stands_for = name != "unset"
                    && given.iter().any(|word| {
                        word.text.starts_with('-')
                            && !word.text.starts_with("--")
                            && word.text.contains('n')
                    });
                if stands_for
                    || given
                        .iter()
                        .filter(plain)
                        .any(|word| word.expands && names_any(word))
                {
                    self.all_unknown();
                }
                for word in given.iter().filter(plain) {
                    self.poison(&named(&word.text));
                }
            }
            "read" | "mapfile" | "readarray" | "getopts" | "let" | "wait" | "coproc" | "select" => {
                if given.iter().any(|word| word.expands) {
                    self.all_unknown();
                }
                for word in given.iter().filter(plain) {
                    self.poison(&named(&word.text));
                }
            }
            "printf" => {
                // `printf -v NAME` and `printf -vNAME`.
                for (index, word) in given.iter().enumerate() {
                    let Some(attached) = word.text.strip_prefix("-v") else {
                        continue;
                    };
                    let target = if attached.is_empty() {
                        given.get(index + 1)
                    } else {
                        Some(word)
                    };
                    let variable = match target {
                        Some(target) if attached.is_empty() => named(&target.text),
                        _ => named(attached),
                    };
                    if target.is_none_or(|target| target.expands) || variable.is_empty() {
                        self.all_unknown();
                    }
                    self.poison(&variable);
                }
            }
            "for" => {
                // `for NAME in a b c`: the name holds each of the words in turn.
                match given {
                    [variable, within, items @ ..]
                        if within.text == "in"
                            && !variable.expands
                            && !named(&variable.text).is_empty() =>
                    {
                        let assigned = self.assigned.entry(variable.text.clone()).or_default();
                        // A second loop over the same name, or anything else that sets it,
                        // leaves it unknown.
                        assigned.wild |= assigned.times > 0
                            || items
                                .iter()
                                .any(|item| item.expands || !one_word(&item.text));
                        assigned.items = (!assigned.wild)
                            .then(|| items.iter().map(|item| item.text.clone()).collect());
                        assigned.times += 2;
                        assigned.place.get_or_insert_with(|| here.clone());
                        self.looping.push(variable.text.clone());
                    }
                    [variable, ..] => {
                        if variable.expands {
                            self.all_unknown();
                        }
                        self.poison(&named(&variable.text));
                    }
                    [] => {}
                }
            }
            _ => {}
        }
        self.repeats |= matches!(name, "for" | "while" | "until" | "select" | "function");
    }
}
