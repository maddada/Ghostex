//! The limits one command's words cross, and whether every word that decides what it does can
//! be read (asked.rs calls it for each command; git.rs and github.rs hold the rules for those
//! programs).

use super::asked::{contains_any, outside, Found, Limit, DELETES};
use super::git::{git, git_sub};
use super::github::{gh, web_call};
use super::scripts::{sed_only_edits, PERL_RUNS};
use crate::server::autopilot_limit_words::{program, Command, Cwd, Word};
use crate::server::autopilot_write_reach::{writes_files, Reach};

/// The program a word names. `name=git` names git too: an alias or a variable set to a command
/// (`alias p='git push'`) is read as that command.
pub(super) fn named_program(word: &Word) -> &str {
    program(word.text.rsplit('=').next().unwrap_or_default())
}

/// An option whose name the shell cannot change: `--git-dir="$D"` stays that option whatever
/// `$D` holds, `-"$X"` may become any.
pub(super) fn fixed_option(word: &Word) -> bool {
    !word.expands
        || (!word.splits
            && !word.starts_open
            && word
                .text
                .split_once('=')
                .is_some_and(|(name, _)| !name.contains('$')))
}

/// Whether a word the shell may change can only ever be what it looks like here: a value, never
/// an option, never several words. `valued`: it stands right after an option that takes it.
/// A wildcard alone keeps the text it starts with; a variable inside quotes, or one that holds
/// a single plain word, after other text (`origin/$B`) cannot turn into an option either.
pub(super) fn stays_a_value(word: &Word, valued: bool) -> bool {
    if !word.expands {
        return true;
    }
    if word.text.starts_with('-') {
        return fixed_option(word);
    }
    if valued {
        return !word.splits;
    }
    !word.starts_open && (!word.unknown || !word.splits)
}

/// `path` as a command that runs in `cwd` names it, once for each folder that may be;
/// `None` when that folder is not known and the path is relative to it.
pub(super) fn placed(cwd: &Cwd, path: &str) -> Option<Vec<String>> {
    cwd.place(path)
}

/// Programs that only read the files they are given: what `find -exec` may run on a protected
/// place.
pub(super) const READERS: [&str; 24] = [
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "cat",
    "head",
    "tail",
    "wc",
    "ls",
    "stat",
    "file",
    "echo",
    "printf",
    "test",
    "[",
    "basename",
    "dirname",
    "md5sum",
    "sha1sum",
    "sha256sum",
    "shasum",
    "du",
    "diff",
    "cmp",
];

/// Programs that call a web address.
pub(super) const WEB: [&str; 10] = [
    "curl",
    "wget",
    "http",
    "https",
    "xh",
    "curlie",
    "invoke-restmethod",
    "invoke-webrequest",
    "irm",
    "iwr",
];

pub(super) const PACKAGE_TOOLS: [&str; 6] = ["npm", "pnpm", "bun", "cargo", "yarn", "eas"];

/// The limits one command's words cross, and whether every word that decides what it does can
/// be read. A program is known by its name wherever it stands, so whatever runs it (`sudo`,
/// `env`, `xargs`, a path) changes nothing; what waits for the user is judged where the
/// command's own program stands.
pub(super) fn word_limits(
    command: &Command,
    project: Option<&str>,
    project_path: Option<&str>,
    found: &mut Found,
) {
    let words = &command.words;
    let runs = !command.quoted;
    let at = command.program;
    if runs {
        // What stands before the program must be understood, and the program be written out:
        // `$CMD args` runs whatever the variable holds.
        found.unread |= !command.sure;
        found.unread |= words.get(at).is_some_and(|program| program.expands);
    }
    // A rule reads the words after its program, so a command may run a few of them and no
    // more: `git git git …` waits instead of being read a thousand times over.
    let mut work = 4 * words.len() + 64;
    for (index, word) in words.iter().enumerate() {
        let after = &words[index + 1..];
        let name = named_program(word);
        let here = runs && index == at;
        let ruled = matches!(name, "git" | "gh" | "find")
            || name.starts_with("git-")
            || PACKAGE_TOOLS.contains(&name)
            || WEB.contains(&name)
            || DELETES.contains(&name);
        if ruled {
            if work < after.len() {
                found.unread |= runs;
                continue;
            }
            work -= after.len();
        }
        // A program named by a variable or a substitution may be any of them.
        let any = word.expands && here;
        if name == "git" {
            git(command, index, false, project_path, found);
        } else if let Some(sub) = name.strip_prefix("git-") {
            // git's own programs, run by their path (`git-push`, `git-config`).
            git_sub(sub, after, runs, command, project_path, found);
        } else if name == "gh" {
            gh(command, index, false, found);
        } else if any {
            git(command, index, true, project_path, found);
            gh(command, index, true, found);
        }
        match name {
            name if PACKAGE_TOOLS.contains(&name) => {
                let names = named(after);
                let placed = command.fed
                    && words[..index].iter().any(|word| {
                        word.text.starts_with("-i") || word.text.starts_with("--replace")
                    });
                // Which of its commands runs is open: the word comes from somewhere else, or
                // the shell may change it.
                let open = placed
                    || (names.is_empty() && command.fed)
                    || open_before(after, 1)
                    || candidates(&names, 0).any(|at| names[at].word.expands);
                found.unread |= runs && open;
                let step = if name == "eas" { "update" } else { "publish" };
                if candidates(&names, 0).any(|at| names[at].word.text == step) {
                    found.limits.add(Limit::FinishRelease);
                }
            }
            "find" => find(command, after, project, project_path, found),
            name if WEB.contains(&name) => web_call(name, after, runs, found),
            name if DELETES.contains(&name) => {
                let switches = !matches!(name, "rm" | "unlink" | "shred" | "trash");
                for word in after.iter().filter(|word| !word.text.starts_with('-')) {
                    // A path the shell fills in may lie anywhere.
                    let places = match placed(&command.cwd, &word.raw) {
                        Some(places) if !word.unknown => places,
                        _ => {
                            found.unread |= runs;
                            vec![word.raw.clone()]
                        }
                    };
                    for path in places {
                        let lower = path.to_ascii_lowercase().replace('\\', "/");
                        if outside(&lower, project, switches) {
                            found.limits.add(Limit::DeleteOutside);
                        }
                        // cmd's `/s` and `/q` are switches, not paths.
                        let switch = switches && lower.len() == 2 && lower.starts_with('/');
                        if !runs || switch {
                            continue;
                        }
                        // With its links followed: a folder inside the project may lead out
                        // of it, or into a protected place. A stale git lock is the one file
                        // in a protected place agents delete.
                        let lock = lower.contains(".git/") && lower.ends_with(".lock");
                        match found.reach(&path, project_path) {
                            Reach::Protected if !lock => found.limits.add(Limit::WriteProtected),
                            Reach::Outside if !word.unknown => {
                                found.limits.add(Limit::DeleteOutside);
                            }
                            _ => {}
                        }
                    }
                }
            }
            // A program whose script can run a command or write a file of its own: one that
            // does is not read, so the command waits.
            "awk" | "gawk" | "mawk" | "nawk" if here => {
                let mut value_next = false;
                for word in after {
                    let text = word.text.as_str();
                    if std::mem::take(&mut value_next) {
                        continue;
                    }
                    if text.starts_with('-') {
                        value_next = matches!(text, "-f" | "-v");
                        found.unread |= text == "-f";
                        continue;
                    }
                    let pipes = text.contains("| \"")
                        || text.contains("|\"")
                        || text.contains("\" |")
                        || text.contains("\"|");
                    // `print > "file"`, `print >> "file"`: a `>` with a quoted name after it.
                    let writes = text
                        .match_indices('>')
                        .any(|(at, _)| text[at + 1..].trim_start().starts_with('"'));
                    found.unread |=
                        text.contains("system") || text.contains("getline") || pipes || writes;
                }
            }
            "sed" if here => {
                let mut scripts: Vec<&str> = Vec::new();
                let mut by_option = false;
                let mut plain = Vec::new();
                let mut at = 0;
                while let Some(word) = after.get(at) {
                    let text = word.text.as_str();
                    at += 1;
                    if matches!(text, "-e" | "--expression") {
                        by_option = true;
                        scripts.extend(after.get(at).map(|script| script.text.as_str()));
                        at += 1;
                    } else if let Some(script) = text.strip_prefix("--expression=") {
                        by_option = true;
                        scripts.push(script);
                    } else if text == "-f" || text.starts_with("--file") || text.starts_with("-f") {
                        // A script kept in a file is not read.
                        found.unread = true;
                    } else if text.starts_with('-') && text.len() > 1 {
                        // `-e` among other letters: what follows it in the word, or the next word.
                        if let Some((_, script)) = text[1..]
                            .split_once('e')
                            .filter(|_| !text.starts_with("--"))
                        {
                            by_option = true;
                            if script.is_empty() {
                                scripts.extend(after.get(at).map(|script| script.text.as_str()));
                                at += 1;
                            } else {
                                scripts.push(script);
                            }
                        }
                    } else {
                        plain.push(text);
                    }
                }
                if !by_option {
                    // The first word is the script; after an empty one (BSD `sed -i ''`) the
                    // next is.
                    scripts.extend(
                        plain
                            .iter()
                            .take(2)
                            .filter(|script| !script.is_empty())
                            .take(1),
                    );
                }
                found.unread |= scripts.iter().any(|script| !sed_only_edits(script));
            }
            "perl" if here => {
                // The code after `-e` (alone or among other letters), or attached to it.
                for (at, word) in after.iter().enumerate() {
                    let text = word.text.as_str();
                    if !text.starts_with('-') || text.starts_with("--") {
                        continue;
                    }
                    let Some((_, code)) = text[1..].split_once('e') else {
                        continue;
                    };
                    let code = if code.is_empty() {
                        after.get(at + 1).map_or("", |code| code.text.as_str())
                    } else {
                        code
                    };
                    found.unread |= contains_any(code, &PERL_RUNS);
                }
            }
            _ => {}
        }
    }
    // `xargs` hands the program words the text does not show: for a program whose words decide
    // what is pushed, deleted, written or called, the command cannot be told.
    if runs && command.fed {
        if let Some(word) = words.get(at) {
            let name = named_program(word);
            let edits_in_place = words[at + 1..].iter().any(|word| {
                word.text.starts_with("--in-place")
                    || (word.text.starts_with('-')
                        && !word.text.starts_with("--")
                        && word.text.contains('i'))
            });
            let writes = writes_files(name) && (!matches!(name, "sed" | "perl") || edits_in_place);
            found.unread |= matches!(name, "git" | "gh")
                || name.starts_with("git-")
                || DELETES.contains(&name)
                || PACKAGE_TOOLS.contains(&name)
                || WEB.contains(&name)
                || writes;
        }
    }
}

/// `find` that deletes or changes what it finds (`-delete`, or `-exec` with a program that is
/// not known to only read): the places it searches are what it reaches. Its own options come
/// first (`-H`, `-L`, `-P`, BSD's `-f place`); with no place it searches the folder it runs in.
pub(super) fn find(
    command: &Command,
    after: &[Word],
    project: Option<&str>,
    project_path: Option<&str>,
    found: &mut Found,
) {
    let runs = !command.quoted;
    let starts =
        |word: &Word| matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir");
    let mut deletes = after.iter().any(|word| word.text == "-delete");
    let mut changes = false;
    for (at, _) in after.iter().enumerate().filter(|(_, word)| starts(word)) {
        let run = &after[at + 1..];
        let end = run
            .iter()
            .position(|word| matches!(word.text.as_str(), ";" | "+") || starts(word))
            .unwrap_or(run.len());
        let run = &run[..end];
        // A delete wherever it stands in what is run (`-exec env rm -f {} +`).
        deletes |= run
            .iter()
            .any(|word| DELETES.contains(&program(&word.text)));
        changes |= !run
            .first()
            .is_some_and(|first| READERS.contains(&program(&first.text)));
    }
    if !(deletes || changes) {
        return;
    }
    let mut places: Vec<&Word> = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let text = word.text.as_str();
        // Lowercased: `-H`, `-L`, `-P`, `-E`, `-X`, `-O3`, and `-d`, `-s`, `-x`.
        let level = text
            .strip_prefix("-o")
            .is_some_and(|level| !level.is_empty() && level.chars().all(|c| c.is_ascii_digit()));
        if text == "-f" {
            places.extend(after.get(at + 1));
            at += 2;
        } else if level || matches!(text, "-h" | "-l" | "-p" | "-e" | "-x" | "-d" | "-s" | "--") {
            at += 1;
        } else {
            break;
        }
    }
    places.extend(
        after[at..]
            .iter()
            .take_while(|word| !word.text.starts_with(['-', '(', '!'])),
    );
    let here = Word {
        text: ".".to_string(),
        raw: ".".to_string(),
        ..Word::default()
    };
    if places.is_empty() {
        places.push(&here);
    }
    for place in places {
        let paths = match placed(&command.cwd, &place.raw) {
            Some(paths) if !place.unknown => paths,
            _ => {
                found.unread |= runs;
                continue;
            }
        };
        for path in paths {
            let lower = path.to_ascii_lowercase().replace('\\', "/");
            if deletes && outside(&lower, project, false) {
                found.limits.add(Limit::DeleteOutside);
            }
            if !runs {
                continue;
            }
            match found.reach(&path, project_path) {
                Reach::Protected => found.limits.add(Limit::WriteProtected),
                Reach::Outside if deletes => found.limits.add(Limit::DeleteOutside),
                _ => {}
            }
        }
    }
}

/// A word a command line names that is not an option.
pub(super) struct Named<'a> {
    pub(super) word: &'a Word,
    /// An option without `=` stands right before it, so it may be that option's value.
    pub(super) after_option: bool,
}

pub(super) fn named(words: &[Word]) -> Vec<Named<'_>> {
    let option = |word: &Word| word.text.starts_with(['-', '+']);
    words
        .iter()
        .enumerate()
        .filter(|(_, word)| !option(word))
        .map(|(at, word)| Named {
            word,
            after_option: at > 0 && option(&words[at - 1]) && !words[at - 1].text.contains('='),
        })
        .collect()
}

/// Where the name expected at `from` may stand: there, or past each word that may be an
/// option's value.
pub(super) fn candidates<'a>(
    names: &'a [Named<'a>],
    from: usize,
) -> impl Iterator<Item = usize> + 'a {
    let values = names
        .iter()
        .skip(from)
        .take_while(|name| name.after_option)
        .count();
    (from..=from + values).filter(|at| *at < names.len())
}

/// Whether the words a program is given leave open which of its commands runs: among the words
/// up to the `names`th that is no option and no option's value, an option the shell may change,
/// a word it may split into several, or a placeholder `xargs` fills.
pub(super) fn open_before(after: &[Word], names: usize) -> bool {
    let option = |word: &Word| word.text.starts_with(['-', '+']);
    let mut seen = 0;
    for (at, word) in after.iter().enumerate() {
        if seen == names {
            break;
        }
        if word.splits || (option(word) && !fixed_option(word)) || word.text.contains("{}") {
            return true;
        }
        let value = at > 0 && option(&after[at - 1]) && !after[at - 1].text.contains('=');
        if !option(word) && !value {
            seen += 1;
        }
    }
    false
}
