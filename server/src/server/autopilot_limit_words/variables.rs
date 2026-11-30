//! What a reading of a command line learns about the variables it sets, and where a value it
//! gave counts (reader.rs puts those values in where they are used).

use std::collections::HashMap;
use std::rc::Rc;

use super::reader::{assignment, Reader, Word, KEYWORDS};

/// What a reading of the text says about its variables, for the next reading.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Facts {
    /// The variables whose value the text gives, and where each is set: it holds for what
    /// surely runs after that ([`Place`]).
    pub(super) known: HashMap<String, (String, Place)>,
    /// The variables every value of which the text gives, none holding a blank or a wildcard
    /// (a loop over plain words, a name set twice), and where each is first set: the shell
    /// makes one word of such a variable, whichever value it holds.
    pub(super) whole_words: HashMap<String, Place>,
    /// The text leaves `HOME` alone, so `$HOME` is the home folder.
    pub(super) home: bool,
    /// Where the text runs what may set any variable (`source`, `eval`): what was set before
    /// such a place is not known after it.
    pub(super) unseen: Vec<usize>,
    /// The text repeats or defers commands (a loop, a function), so such a place counts
    /// everywhere.
    pub(super) repeats: bool,
    /// Read with every value the text gives a variable, wherever it sets it and whatever may
    /// have changed it since: what the command may do, not what it surely does.
    pub(super) trusting: bool,
}

impl Default for Facts {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            whole_words: HashMap::new(),
            home: true,
            unseen: Vec::new(),
            repeats: false,
            trusting: false,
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
    alone: bool,
    /// It is part of a pipeline or a background job, which set nothing for the shell itself, or
    /// stands in a `case`, where only one arm runs.
    apart: bool,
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
}

/// A value the shell keeps as one word when it stands outside quotes: no blank, no wildcard.
pub(super) fn one_word(value: &str) -> bool {
    !value.is_empty() && !value.contains([' ', '\t', '\n', '*', '?', '['])
}

impl<'a> Reader<'a> {
    /// What this reading learned: the variables the text sets once, to plain text, in a command
    /// that only sets variables, and the ones it only ever sets to one plain word. None when it
    /// also sets `IFS` (which changes how a value is split) or runs what may set any of them.
    pub(super) fn learned(&self) -> Facts {
        let mut facts = Facts {
            home: !self.assigned.contains_key("HOME"),
            unseen: self.unseen.clone(),
            repeats: self.repeats,
            trusting: self.facts.trusting,
            ..Facts::default()
        };
        if self.assigned.contains_key("IFS") {
            return facts;
        }
        for (name, assigned) in &self.assigned {
            let Some(place) = assigned.place.clone() else {
                continue;
            };
            match &assigned.value {
                Some(value) if assigned.times == 1 => {
                    facts.known.insert(name.clone(), (value.clone(), place));
                }
                _ if !assigned.wild => {
                    facts.whole_words.insert(name.clone(), place);
                }
                _ => {}
            }
        }
        facts
    }

    /// The same facts for text read out of this one at this point: what was set before it.
    pub(super) fn facts_so_far(&self) -> Rc<Facts> {
        if self.facts.known.is_empty() && self.facts.whole_words.is_empty() {
            return Rc::new(Facts {
                home: self.home_holds(),
                trusting: self.facts.trusting,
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
            unseen: Vec::new(),
            repeats: false,
            trusting: self.facts.trusting,
        })
    }

    /// Whether what the text set at `place` holds here: the command that set it surely ran
    /// before this point ([`Place`]), and nothing that may set any variable ran in between (or
    /// anywhere, where the text repeats).
    pub(super) fn holds(&self, place: &Place) -> bool {
        let same_chain = place.chain == self.chain && !self.chain_or && !self.chain_pipe;
        self.facts.trusting
            || (place.at <= self.at
                && !place.apart
                && self.scope.starts_with(&place.scope)
                && (place.alone || same_chain)
                && self.nothing_unseen_since(place.at))
    }

    /// `$HOME` is the home folder here: the text leaves it alone.
    pub(super) fn home_holds(&self) -> bool {
        self.facts.home && self.nothing_unseen_since(0)
    }

    pub(super) fn nothing_unseen_since(&self, set_at: usize) -> bool {
        let facts = &self.facts;
        facts.trusting
            || !facts
                .unseen
                .iter()
                .any(|unseen| facts.repeats || (set_at < *unseen && *unseen <= self.at))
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

    /// Notes the variables a command sets: `NAME=value` words, and the names `read`, `for` and
    /// the like are given. `lead` is where its program stands, `name` the program.
    pub(super) fn note_variables(&mut self, words: &[Word], lead: Option<usize>, name: &str) {
        // A command that only sets variables: nothing but `NAME=value`, after `export` or
        // `local` and its options at most.
        let declares = matches!(
            name,
            "export" | "declare" | "typeset" | "local" | "readonly"
        );
        let sets_only = words.iter().enumerate().all(|(at, word)| {
            assignment(&word.text).is_some()
                || KEYWORDS.contains(&word.text.as_str())
                || (declares && (Some(at) == lead || word.text.starts_with('-')))
        });
        let here = self.here.clone();
        // The words that set a variable: the ones before the program, and after `export` and
        // the like. `make X=1` and `eval X=1` hand the word to a program.
        let setting = match lead {
            Some(at) if !declares => &words[..at],
            _ => words,
        };
        for word in setting {
            if let Some((variable, appends, value)) = assignment(&word.text) {
                let assigned = self.assigned.entry(variable.to_string()).or_default();
                // In quoted text it may be handed to a shell, or be no assignment at all: the
                // name is not known either way.
                if self.quoted {
                    assigned.times += 2;
                    assigned.wild = true;
                    continue;
                }
                assigned.times += 1;
                assigned.place.get_or_insert_with(|| here.clone());
                assigned.wild |= word.expands || !one_word(value);
                assigned.value = (sets_only && !appends && !word.expands && assigned.times == 1)
                    .then(|| value.to_string());
            }
        }
        if self.quoted {
            return;
        }
        // Text this cannot see may set anything once it runs (`eval "$X"`, `source <(…)`), and
        // so may a name that stands for another (`declare -n`). A file that is sourced is a
        // script like any other: what a script does is not for a reader to tell.
        let unseen_text = matches!(name, "source" | "." | "eval")
            && lead.is_some_and(|at| words[at + 1..].iter().any(|word| word.expands));
        if unseen_text
            || (declares
                && words.iter().any(|word| {
                    word.text.starts_with('-')
                        && !word.text.starts_with("--")
                        && word.text.contains('n')
                }))
        {
            self.unseen.push(self.at);
        }
        self.repeats |= matches!(name, "for" | "while" | "until" | "select" | "function");
        let given = lead.map_or(&[][..], |at| &words[at + 1..]);
        // `for NAME in a b c`: the name holds each of the words in turn.
        if let ("for", [variable, within, items @ ..]) = (name, given) {
            if within.text == "in" && assignment(&format!("{}=", variable.text)).is_some() {
                let assigned = self.assigned.entry(variable.text.clone()).or_default();
                assigned.times += 2;
                assigned.place.get_or_insert_with(|| here.clone());
                assigned.wild |= items
                    .iter()
                    .any(|item| item.expands || !one_word(&item.text));
                return;
            }
        }
        // Programs that set the variables they are given by name.
        if matches!(
            name,
            "read"
                | "for"
                | "select"
                | "getopts"
                | "mapfile"
                | "readarray"
                | "let"
                | "unset"
                | "printf"
        ) {
            for word in given {
                let variable: String = word
                    .text
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !variable.is_empty() {
                    let assigned = self.assigned.entry(variable).or_default();
                    assigned.times += 2;
                    assigned.wild = true;
                }
            }
        }
    }
}
