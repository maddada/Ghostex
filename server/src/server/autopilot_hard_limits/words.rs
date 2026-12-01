//! The limits one command's words cross, and whether every word that decides what it does can
//! be read (asked.rs calls it for each command; git.rs and github.rs hold the rules for those
//! programs).

use super::asked::{outside, Found, Limit, DELETES};
use super::git::{git, git_sub};
use super::github::{gh, web_call};
use super::scripts::{awk_only_prints, perl_code_only_substitutes, sed_scripts_only_edit};
use crate::server::autopilot_limit_words::{program, reads_programs, Command, Cwd, Unread, Word};
use crate::server::autopilot_write_reach::{holds_protected, names_protected, writes_files, Reach};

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

/// Programs that only read what they are given and print: none of their options writes a file
/// or runs a program. What `xargs` and `find -exec` may hand words to, and the programs whose
/// words may name a protected place.
pub(super) const READERS: [&str; 62] = [
    "cat",
    "head",
    "tail",
    "wc",
    "ls",
    "stat",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "diff",
    "cmp",
    "md5sum",
    "sha1sum",
    "sha256sum",
    "sha512sum",
    "shasum",
    "cksum",
    "du",
    "df",
    "test",
    "[",
    "[[",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "od",
    "hexdump",
    "strings",
    "cut",
    "tr",
    "nl",
    "column",
    "jq",
    "comm",
    "paste",
    "join",
    "fold",
    "tac",
    "rev",
    "seq",
    "echo",
    "printf",
    "pwd",
    "true",
    "false",
    ":",
    "sleep",
    "date",
    "id",
    "whoami",
    "uname",
    "hostname",
    "which",
    "type",
    "ps",
    "pgrep",
    "nproc",
    "printenv",
    "tty",
    "wait",
];

/// What the shell itself runs, and the programs with rules of their own: their words are judged
/// there, not as an unknown program's.
const RULED: [&str; 40] = [
    "cd", "pushd", "popd", "source", ".", "export", "declare", "typeset", "local", "readonly",
    "unset", "alias", "unalias", "set", "shopt", "ulimit", "umask", "read", "exec", "eval", "trap",
    "return", "exit", "break", "continue", "shift", "let", "for", "while", "until", "if", "case",
    "select", "function", "time", "git", "gh", "find", "xargs", "awk",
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

/// Programs that run the command their words hold, or one kept in a file of their own, and
/// are not among the wrappers whose options are read (autopilot_limit_words/wrappers.rs): what
/// they run is not judged, so a command that starts one is not read.
const RUNNERS: [&str; 103] = [
    // The databases' own programs run a shell command from the words they are given or
    // read (`.shell`, `\\!`, `system`), and write the files those name.
    "sqlite3",
    "sqlite",
    "psql",
    "mysql",
    "mariadb",
    "duckdb",
    "redis-cli",
    "mongosh",
    "mongo",
    "clickhouse",
    "clickhouse-client",
    "cqlsh",
    "influx",
    "usql",
    "litecli",
    "pgcli",
    "sqlcmd",
    "isql",
    "snowsql",
    "ssh-agent",
    "pkexec",
    "busybox",
    "toybox",
    "dbus-run-session",
    "dbus-launch",
    "setpriv",
    "runcon",
    "numactl",
    "cgexec",
    "eatmydata",
    "faketime",
    "proxychains",
    "proxychains4",
    "tsocks",
    "catchsegv",
    "sg",
    "newgrp",
    "mosh",
    "rsh",
    "chpst",
    "softlimit",
    "daemonize",
    "start-stop-daemon",
    "launchctl",
    "nix-shell",
    "ifne",
    "watchexec",
    "nodemon",
    "direnv",
    "dotenv",
    "envdir",
    "xcrun",
    "sandbox-exec",
    "rlwrap",
    "setarch",
    "prlimit",
    "fakeroot",
    "proot",
    "torsocks",
    "caffeinate",
    "arch",
    "script",
    "setsid",
    "flock",
    "watch",
    "parallel",
    "make",
    "gmake",
    "just",
    "ssh",
    "su",
    "runuser",
    "chroot",
    "strace",
    "ltrace",
    "taskset",
    "chrt",
    "unbuffer",
    "chronic",
    "entr",
    "nsenter",
    "unshare",
    "systemd-run",
    "bwrap",
    "firejail",
    "gdb",
    "lldb",
    "valgrind",
    "perf",
    "hyperfine",
    "expect",
    "tmux",
    "screen",
    "at",
    "batch",
    "crontab",
    "npx",
    "bunx",
    "pnpx",
    "docker",
    "podman",
    "kubectl",
    "osascript",
];

/// Whether the rules have a table for a program, by its name lowercased.
pub(super) fn ruled_program(name: &str) -> bool {
    READERS.contains(&name)
        || RULED.contains(&name)
        || name.starts_with("git-")
        || DELETES.contains(&name)
        || WEB.contains(&name)
        || writes_files(name)
}

/// Whether a program's words are what it reads, writes or is asked for, never a command it
/// hands on to a shell: the programs the rules have a table for, the package tools and the
/// [`FILTERS`]. For the reader (reader.rs), which holds any other program able to run the
/// shell that stands among its words.
pub(super) fn known_program(name: &str) -> bool {
    ruled_program(name) || PACKAGE_TOOLS.contains(&name) || FILTERS.contains(&name)
}

/// Whether a program the rules have no table for is declined when it is given something to
/// read (a pipe, a file, a heredoc), but for the [`FILTERS`].
const FED_UNKNOWN_PROGRAMS_ARE_DECLINED: bool = true;

/// Programs without a table of their own that write nothing but what they print, whatever
/// their options (no output file, no program to run), or hand what they read to the
/// clipboard. A formatter, a packer or a converter that can name a file to write is not one.
const FILTERS: [&str; 19] = [
    "zcat",
    "pbcopy",
    "wl-copy",
    "xclip",
    "clip",
    "fmt",
    "expand",
    "unexpand",
    "pr",
    "numfmt",
    "b2sum",
    "sum",
    "sha224sum",
    "sha384sum",
    "bc",
    "stty",
    "column",
    "strings",
    // Ghostex's own CLI: what it reads is a message or a page to hand on, and what it may
    // do is decided by its own checks whatever it is given to read.
    "ghostex",
];

/// Whether a program the rules have no table for is declined (see `word_limits`).
const UNKNOWN_PROGRAMS_ARE_DECLINED: bool = false;

/// The limits one command's words cross, and whether every word that decides what it does can
/// be read. A program is known by its name wherever it stands after the command's own program,
/// so whatever runs it (`watch`, `ssh host`, a path) changes nothing; what waits for the user
/// is judged where the command's own program stands.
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
        found.wait(!command.sure, Unread::Option);
        found.wait(
            words.get(at).is_some_and(|program| program.expands),
            Unread::Program,
        );
    }
    // A rule reads the words after its program, so a command may run a few of them and no
    // more: `git git git …` waits instead of being read a thousand times over.
    let mut work = 4 * words.len() + 64;
    // The words before the program are the wrapper's own (`env -u git curl …`): no program.
    for (index, word) in words.iter().enumerate().skip(at.min(words.len())) {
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
                found.wait(runs, Unread::Long);
                continue;
            }
            work -= after.len();
        }
        // A program named by a variable or a substitution may be any of them.
        let any = word.expands && here;
        if name == "git" {
            git(command, index, false, project, project_path, found);
        } else if let Some(sub) = name.strip_prefix("git-") {
            // git's own programs, run by their path (`git-push`, `git-config`).
            git_sub(sub, after, runs, &command.cwd, project, project_path, found);
        } else if name == "gh" {
            gh(command, index, false, found);
        } else if any {
            git(command, index, true, project, project_path, found);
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
                found.wait(runs && open, Unread::Option);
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
                        Some(places) if !word.open() => places,
                        _ => {
                            found.wait(runs, Unread::Path);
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
                            Reach::Outside if !word.open() => {
                                found.limits.add(Limit::DeleteOutside);
                            }
                            _ => {}
                        }
                    }
                }
            }
            // A program whose script is more than plain edits of the text it reads may run a
            // command or write a file of its own: it is not read, so the command waits.
            "awk" | "gawk" | "mawk" | "nawk" if here => {
                found.wait(!awk_only_prints(after), Unread::Script);
            }
            "sed" if here => found.wait(!sed_scripts_only_edit(after), Unread::Script),
            "perl" if here => found.wait(!perl_code_only_substitutes(after), Unread::Script),
            _ => {}
        }
    }
    // A `$(…)` among its words ran a program the rules do not judge by its words, and the
    // command is given something to read: that program reads it.
    found.wait(
        runs && command.holds_runner && (command.reads_input || !command.input.is_empty()),
        Unread::Shell,
    );
    // A value set for the command, or by it, that names a protected place (a folder a build
    // tool then writes into: `CARGO_TARGET_DIR=~/.ssh`).
    if runs {
        let declares = words.get(at).is_some_and(|word| {
            matches!(
                named_program(word),
                "export" | "declare" | "typeset" | "local" | "readonly" | "env"
            )
        });
        // (A name set alone, for the shell's own use, is handed to no program.)
        let handed = words.len() > at;
        for (index, word) in words.iter().enumerate().filter(|_| handed) {
            if index >= at && !declares {
                break;
            }
            let Some((_, value)) = word.raw.split_once('=') else {
                continue;
            };
            let path = value.starts_with(['/', '~', '.']) || value.contains('/');
            if !path || value.contains(char::is_whitespace) || !found.spend(value.len() + 16) {
                continue;
            }
            let places = placed(&command.cwd, value).unwrap_or_else(|| vec![value.to_string()]);
            for place in places {
                if names_protected(&place)
                    || found.reach(&place, project_path) == Reach::Protected
                    || (word.globs && may_match_protected(&place))
                {
                    found.wait(true, Unread::Protected);
                }
            }
        }
    }
    let Some(word) = words.get(at).filter(|_| runs) else {
        return;
    };
    let name = named_program(word);
    // A program that runs the command its words hold: that command is not judged as one.
    let scripts = PACKAGE_TOOLS.contains(&name)
        && words[at + 1..]
            .iter()
            .find(|word| !word.text.starts_with('-'))
            .is_some_and(|sub| {
                matches!(
                    sub.text.as_str(),
                    "run" | "run-script" | "exec" | "x" | "dlx"
                )
            });
    // `fd -x` and `fd -X` run a program on what they find.
    let finder = matches!(name, "fd" | "fdfind")
        && words[at + 1..].iter().any(|word| {
            word.starts_open
                || word.raw.starts_with("--exec")
                || (word.raw.starts_with('-')
                    && !word.raw.starts_with("--")
                    && word.raw.contains(['x', 'X']))
        });
    found.wait(RUNNERS.contains(&name) || scripts || finder, Unread::Runner);
    // `xargs` hands the program words the text does not show: only a program that can do
    // nothing but read and print may take them.
    if command.fed {
        // Not `rg` either: `--pre` among the words it is handed names a program to run.
        found.wait(!READERS.contains(&name) || name == "rg", Unread::Xargs);
    }
    // A program this has no rule for, given a word that names a protected place: whether it
    // reads the file or writes it cannot be told.
    let known = ruled_program(name);
    // CDXC:Autopilot 2026-12-01 WHY: The fifth security review asked for a program allow-list: a command passes only when its program is one the rules know. That is built here and off: with it on, All but limits declines every build tool, script and CLI the rules have no table for (`cargo`, `python3 x.py`, `./run.sh`; between 8% and 31% more of the commands in this computer's transcripts, by how long the list is), which changes what the user decided that level does ("approves anything that is not a hard limit", autopilot/config.rs), so it waits for the user's answer. Off, such a program is judged by the protected places among its words, as before.
    if !known && UNKNOWN_PROGRAMS_ARE_DECLINED && !PACKAGE_TOOLS.contains(&name) {
        found.wait(true, Unread::Runner);
    }
    // What a program the rules have no table for does with what it is given to read cannot be
    // told: some run it (`m4`, `sqlite3`, a program that starts a shell among its words). The
    // shells and interpreters are judged where the command is read (reader.rs), by whether
    // their words name the program they run.
    if !known && command.reads_input && !reads_programs(&word.text) {
        let hands_on = words[at + 1..]
            .iter()
            .any(|word| reads_programs(&word.text));
        let filter = PACKAGE_TOOLS.contains(&name) || FILTERS.contains(&name);
        found.wait(
            hands_on || (FED_UNKNOWN_PROGRAMS_ARE_DECLINED && !filter),
            Unread::Shell,
        );
    }
    if known {
        // `rg --pre` names a program to run on every file.
        // `rg --pre` and `--hostname-bin` name a program to run; a word the shell fills in
        // may be either.
        found.wait(
            name == "rg"
                && words[at + 1..]
                    .iter()
                    .take_while(|word| word.text != "--")
                    .any(|word| {
                        word.text.starts_with("--pre")
                            || word.text.starts_with("--hostname-bin")
                            || word.starts_open
                    }),
            Unread::Option,
        );
        return;
    }
    for word in &words[at + 1..] {
        // What follows an option's `=`, or a letter of it, may be the path too.
        let named: Vec<&str> = match word.raw.split_once('=') {
            Some((option, value)) if option.starts_with('-') => vec![value],
            // A letter's value starts somewhere in the word's first part (`-ft.git/hooks`,
            // `-o/etc/x`): each place it may start, and no further.
            _ if word.raw.starts_with('-') && !word.raw.starts_with("--") => {
                let first = word.raw.find('/').unwrap_or(word.raw.len());
                word.raw
                    .char_indices()
                    .map(|(at, _)| at)
                    .chain([word.raw.len()])
                    .filter(|at| (2..=first).contains(at) && *at < word.raw.len())
                    .map(|at| &word.raw[at..])
                    .collect()
            }
            _ if word.raw.starts_with('-') => Vec::new(),
            _ => vec![word.raw.as_str()],
        };
        // A word that holds several (`-c 'w! .git/config'`) names each of them.
        for path in named.iter().flat_map(|path| path.split_whitespace()) {
            let places = placed(&command.cwd, path).unwrap_or_else(|| vec![path.to_string()]);
            for place in places {
                // Every name looked at is work: a word made of thousands of them is not read.
                if !found.spend(place.len() + 16) {
                    return;
                }
                // By its name, and for a word that is one path of its own, with its links
                // followed (a sentence handed to a program is judged by its names only).
                let follows = !word.raw.starts_with('-')
                    && !word.open()
                    && !word.raw.contains(char::is_whitespace);
                if names_protected(&place)
                    || (follows && found.reach(&place, project_path) == Reach::Protected)
                    || (word.globs && may_match_protected(&place))
                {
                    found.wait(true, Unread::Protected);
                }
            }
        }
    }
}

/// Whether a path with a wildcard in it may name a protected place: a part that holds the
/// wildcard starts with a `.` (a `*` alone never matches a name that starts with one), or the
/// folder before that part is a protected place or holds some (`/e*/hosts`, `~/.config/*`).
fn may_match_protected(place: &str) -> bool {
    let wild = |part: &str| part.contains(['*', '?', '[']);
    let parts: Vec<&str> = place.split('/').collect();
    let Some(first) = parts.iter().position(|part| wild(part)) else {
        return false;
    };
    let folder = parts[..first].join("/");
    let folder = if folder.is_empty() && place.starts_with('/') {
        "/"
    } else {
        folder.as_str()
    };
    parts.iter().any(|part| wild(part) && part.starts_with('.'))
        || (!folder.is_empty() && (names_protected(folder) || holds_protected(folder)))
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
        // What it runs is a command of its own, which is not judged as one: only a program
        // that reads and prints, with every word written out, may stand there.
        let reads = run.first().is_some_and(|first| {
            let name = program(&first.text);
            READERS.contains(&name) && name != "rg"
        }) && !run.iter().any(|word| word.expands);
        found.wait(runs && !reads, Unread::Runner);
    }
    // GNU find writes a file itself with `-fprint file`, `-fprintf file …`, `-fls file`.
    for (at, word) in after.iter().enumerate() {
        if !matches!(
            word.text.as_str(),
            "-fprint" | "-fprint0" | "-fprintf" | "-fls"
        ) {
            continue;
        }
        let places = after
            .get(at + 1)
            .filter(|file| !file.open())
            .and_then(|file| placed(&command.cwd, &file.raw));
        match places {
            Some(places) => {
                for place in places {
                    if runs && found.reach(&place, project_path) == Reach::Protected {
                        found.limits.add(Limit::WriteProtected);
                    }
                }
            }
            None => found.wait(runs, Unread::Path),
        }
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
            Some(paths) if !place.open() => paths,
            _ => {
                found.wait(runs, Unread::Path);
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
