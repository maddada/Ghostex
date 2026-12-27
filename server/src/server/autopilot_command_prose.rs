//! Which free text a command is given only says something, so the sign-in, payment and posting
//! words in it do nothing: a comment, a title or a note, and Python that only works on files.
//!
//! CDXC:Autopilot 2026-12-26 DECISION:
//! User, to the Live page about Autopilot refusing a drawing over the words "Card payments" ("what u said above is good"): what a step does counts, not the words in it. Drawings, posts and notes that mention payments or logins go through. The words still count where they can be the thing done: a program's name, its plain words and options (`npm login`, `--otp`), an address, text handed to a shell or to a program not known here, and code that can start a program or reach the network.
//!
//! SEE-ALSO: server/src/server/autopilot_command_phrases.rs (`judge`), server/src/server/autopilot_hard_limits/connector.rs (the same for a connector's program).

use super::autopilot_limit_words::reads_programs;

/// Options whose value is something said, for any program that runs no command it is given.
const SAID: [&str; 15] = [
    "--comment",
    "--body",
    "--title",
    "--message",
    "--notes",
    "--note",
    "--reason",
    "--why",
    "--description",
    "--subject",
    "--summary",
    "--caption",
    "--headline",
    "--changelog",
    "--release-notes",
];

/// GitHub's own short ones (body, title, notes, comment, message).
const GH_SAID: [&str; 5] = ["-b", "-t", "-n", "-c", "-m"];

/// The parts of the `ghostex` command that take a report, a note or a message to an agent, and
/// type nothing into a terminal.
const GHOSTEX_SAID: [&str; 4] = ["coordinator", "needs-you", "board", "agents"];

/// What the words of one command are to its program.
pub(super) struct Said {
    gh: bool,
    ghostex: bool,
    python: bool,
    any: bool,
}

impl Said {
    /// `name`: the program, when it is known for sure; `first`: the word after it.
    pub(super) fn of(name: Option<&str>, first: Option<&str>) -> Said {
        let any = name.is_some_and(|name| !reads_programs(name));
        Said {
            gh: name == Some("gh"),
            ghostex: name == Some("ghostex")
                && first.is_some_and(|first| GHOSTEX_SAID.contains(&first)),
            python: matches!(name, Some("python" | "python3")),
            any,
        }
    }

    /// Whether `text`, standing after the word `before`, only says something.
    pub(super) fn says(&self, before: &str, text: &str) -> bool {
        // `/login …` sent to an agent is a command to it.
        if text.trim_start().starts_with('/') {
            return false;
        }
        let option =
            |name: &str| (self.any && SAID.contains(&name)) || (self.gh && GH_SAID.contains(&name));
        if option(before) {
            return true;
        }
        if let Some((name, value)) = text.split_once('=') {
            let field = matches!(name, "body" | "title" | "notes" | "description" | "message");
            if option(name) || (self.gh && field) {
                return !value.trim_start().starts_with('/');
            }
        }
        // A plain word may be a verb of the command; text with a space in it is a report.
        self.ghostex && !text.starts_with('-') && text.trim().contains(char::is_whitespace)
    }

    /// Whether `code`, given to the program to run, only works on files.
    pub(super) fn only_files(&self, code: &str) -> bool {
        self.python && python_only_files(code)
    }
}

/// Python's modules that start no program and reach no network.
const FILE_MODULES: [&str; 31] = [
    "os",
    "sys",
    "json",
    "re",
    "pathlib",
    "io",
    "textwrap",
    "collections",
    "datetime",
    "time",
    "csv",
    "html",
    "glob",
    "difflib",
    "itertools",
    "functools",
    "string",
    "math",
    "hashlib",
    "base64",
    "random",
    "statistics",
    "typing",
    "dataclasses",
    "struct",
    "uuid",
    "copy",
    "unicodedata",
    "argparse",
    "fnmatch",
    "tempfile",
];

/// What of `os` only looks at files or changes them.
const FILE_OS: [&str; 16] = [
    "path", "environ", "getenv", "getcwd", "listdir", "scandir", "walk", "makedirs", "mkdir",
    "rename", "replace", "remove", "unlink", "stat", "sep", "linesep",
];

/// Names that reach what the code's own imports don't show.
const HIDDEN: [&str; 10] = [
    "eval",
    "exec",
    "globals",
    "locals",
    "vars",
    "getattr",
    "breakpoint",
    "modules",
    "builtins",
    "importlib",
];

/// Whether Python can neither start a program nor reach a network, as far as its imports and
/// names tell. Anything not known here says no, also where the word stands in a text of it.
fn python_only_files(code: &str) -> bool {
    if code.contains("__") {
        return false;
    }
    let tokens = tokens(code);
    let at = |index: usize| tokens.get(index).copied().unwrap_or("");
    for (index, token) in tokens.iter().enumerate() {
        let compiles = *token == "compile" && (index < 2 || tokens[index - 2] != "re");
        if HIDDEN.contains(token) || compiles {
            return false;
        }
        if *token == "os" {
            let imported =
                matches!(before(&tokens, index), "import" | ",") && at(index + 1) != "as";
            let used = at(index + 1) == "." && FILE_OS.contains(&at(index + 2));
            if !imported && !used {
                return false;
            }
        }
        if *token != "import" {
            continue;
        }
        // `from x import y`
        if index >= 2 && tokens[index - 2] == "from" {
            if tokens[index - 1] == "os" || !FILE_MODULES.contains(&tokens[index - 1]) {
                return false;
            }
            continue;
        }
        // `from os.path import x`
        if index >= 4 && tokens[index - 4] == "from" {
            if tokens[index - 3..index] != ["os", ".", "path"] {
                return false;
            }
            continue;
        }
        // `import x, y as z`
        let mut next = index + 1;
        loop {
            if !FILE_MODULES.contains(&at(next)) || at(next + 1) == "." && at(next + 2) != "path" {
                return false;
            }
            next += 1;
            if at(next) == "as" {
                next += 2;
            }
            if at(next) != "," {
                break;
            }
            next += 1;
        }
    }
    true
}

fn before<'a>(tokens: &[&'a str], index: usize) -> &'a str {
    index
        .checked_sub(1)
        .and_then(|index| tokens.get(index).copied())
        .unwrap_or("")
}

/// The names in the code, and each other character that is no space.
fn tokens(code: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, c) in code.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            start.get_or_insert(at);
            continue;
        }
        if let Some(from) = start.take() {
            found.push(&code[from..at]);
        }
        if !c.is_whitespace() {
            found.push(&code[at..at + c.len_utf8()]);
        }
    }
    if let Some(from) = start {
        found.push(&code[from..]);
    }
    found
}
