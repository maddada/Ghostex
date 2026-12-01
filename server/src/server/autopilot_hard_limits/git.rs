//! git's commands, options and settings, as far as the hard limits need them (words.rs).

use super::asked::{outside, Found, Limit};
use super::words::{fixed_option, placed, stays_a_value};
use crate::server::autopilot_limit_words::{Command, Cwd, Unread, Word};
use crate::server::autopilot_write_reach::Reach;

/// git's own commands. Any other word after `git` is an alias from its settings or a program
/// of its own (`git-foo`), neither of which the text shows.
pub(super) const GIT_COMMANDS: [&str; 96] = [
    "add",
    "am",
    "annotate",
    "apply",
    "archive",
    "bisect",
    "blame",
    "branch",
    "bundle",
    "cat-file",
    "check-attr",
    "check-ignore",
    "check-ref-format",
    "checkout",
    "checkout-index",
    "cherry",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "commit-graph",
    "commit-tree",
    "config",
    "count-objects",
    "describe",
    "diff",
    "diff-files",
    "diff-index",
    "diff-tree",
    "fetch",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "grep",
    "hash-object",
    "help",
    "init",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "maintenance",
    "merge",
    "merge-base",
    "merge-file",
    "merge-tree",
    "mv",
    "name-rev",
    "notes",
    "pack-refs",
    "prune",
    "pull",
    "push",
    "range-diff",
    "read-tree",
    "rebase",
    "reflog",
    "remote",
    "repack",
    "replace",
    "rerere",
    "reset",
    "restore",
    "rev-list",
    "rev-parse",
    "revert",
    "rm",
    "send-pack",
    "shortlog",
    "show",
    "show-branch",
    "show-ref",
    "sparse-checkout",
    "stash",
    "status",
    "submodule",
    "subtree",
    "switch",
    "symbolic-ref",
    "tag",
    "unpack-objects",
    "update-index",
    "update-ref",
    "var",
    "verify-commit",
    "verify-pack",
    "verify-tag",
    "version",
    "whatchanged",
    "worktree",
    "write-tree",
    "lfs",
    "stripspace",
    "interpret-trailers",
    "fast-export",
];

/// git commands none of whose options writes a file or runs a program: whatever a variable
/// puts among their words, they print.
pub(super) const GIT_PRINTS: [&str; 18] = [
    "rev-parse",
    "merge-base",
    "cat-file",
    "ls-tree",
    "ls-files",
    "rev-list",
    "describe",
    "name-rev",
    "show-ref",
    "for-each-ref",
    "status",
    "blame",
    "shortlog",
    "count-objects",
    "check-ignore",
    "check-attr",
    "var",
    "version",
];

/// The options of a git command that take the next word as their value, lowercased (`-C` reads
/// as `-c`): a variable there is that value, whatever it holds.
pub(super) fn git_valued(command: &str) -> &'static [&'static str] {
    match command {
        "commit" => &[
            "-m",
            "--message",
            "-f",
            "--file",
            "-c",
            "--author",
            "--date",
            "--fixup",
            "--squash",
            "--trailer",
            "--cleanup",
            "-t",
            "--template",
        ],
        "merge" | "pull" => &[
            "-m",
            "-s",
            "-x",
            "--strategy",
            "--strategy-option",
            "--into-name",
        ],
        "tag" => &[
            "-m",
            "-f",
            "-u",
            "--local-user",
            "--cleanup",
            "--sort",
            "--format",
        ],
        "stash" => &["-m", "--message"],
        "notes" => &["-m", "-f", "-c", "--ref"],
        "revert" | "cherry-pick" => &["-m", "--mainline", "-s", "-x", "--strategy"],
        "checkout" | "switch" => &["-b", "-c", "--orphan", "--conflict"],
        "worktree" => &["-b"],
        "branch" => &[
            "-u",
            "--set-upstream-to",
            "--contains",
            "--merged",
            "--no-merged",
            "--sort",
            "--format",
        ],
        "log" | "show" | "diff" | "whatchanged" | "reflog" | "range-diff" | "diff-tree" => &[
            "-n",
            "--max-count",
            "--since",
            "--until",
            "--after",
            "--before",
            "--author",
            "--committer",
            "--grep",
            "-s",
            "-g",
            "--format",
            "--pretty",
            "--skip",
            "--diff-filter",
            "-l",
            "-u",
        ],
        "grep" => &["-e", "-a", "-b", "-c", "-m", "--max-count"],
        "rebase" => &["--onto", "-s", "--strategy"],
        _ => &[],
    }
}

/// git settings, by how their name starts, that make git run a command the text does not show,
/// or another than the one written: an alias, a file of more settings, a helper, where a remote
/// or a branch pushes to.
pub(super) const GIT_RUNS_BY_START: [&str; 12] = [
    "alias.",
    "help.autocorrect",
    "include.",
    "includeif.",
    "credential.",
    "remote.",
    "branch.",
    "url.",
    "pager.",
    "filter.",
    "sequence.",
    "sendemail.",
];

/// The same, by how the name ends (`diff.external`, `merge.x.driver`, `core.sshCommand`).
pub(super) const GIT_RUNS_BY_END: [&str; 21] = [
    ".sshcommand",
    ".hookspath",
    ".pager",
    ".editor",
    ".fsmonitor",
    ".gitproxy",
    ".askpass",
    ".alternaterefscommand",
    ".external",
    ".driver",
    ".command",
    ".cmd",
    ".textconv",
    ".program",
    ".helper",
    ".clean",
    ".smudge",
    ".process",
    ".packobjectshook",
    ".difffilter",
    ".update",
];

/// git settings that run nothing and name no file, which `-c` may set: every other one is not
/// followed (`init.templateDir` copies hooks in, `core.fsmonitor` runs a program).
pub(super) fn git_setting_plain(name: &str) -> bool {
    const NAMES: [&str; 31] = [
        "core.quotepath",
        "core.commitgraph",
        "core.untrackedcache",
        "core.preloadindex",
        "core.autocrlf",
        "core.safecrlf",
        "core.abbrev",
        "core.filemode",
        "core.longpaths",
        "core.precomposeunicode",
        "core.ignorecase",
        "core.symlinks",
        "commit.gpgsign",
        "tag.gpgsign",
        "gc.auto",
        "fetch.prune",
        "pull.rebase",
        "pull.ff",
        "merge.ff",
        "merge.conflictstyle",
        "init.defaultbranch",
        "protocol.file.allow",
        "rebase.autostash",
        "rebase.autosquash",
        "diff.renames",
        "diff.noprefix",
        "diff.mnemonicprefix",
        "status.short",
        "push.default",
        "push.autosetupremote",
        "log.showsignature",
    ];
    NAMES.contains(&name)
        || ["color.", "advice.", "user.", "column.", "i18n."]
            .iter()
            .any(|start| name.starts_with(start))
}

pub(super) fn git_setting_runs(name: &str) -> bool {
    GIT_RUNS_BY_START
        .iter()
        .any(|start| name.starts_with(start))
        || GIT_RUNS_BY_END.iter().any(|end| name.ends_with(end))
}

/// A value that runs nothing whatever setting holds it (`-c core.editor=true`,
/// `-c credential.helper=`).
pub(super) fn runs_nothing(value: &str) -> bool {
    matches!(
        value,
        "" | "true" | "false" | ":" | "cat" | "less" | "never" | "0" | "/dev/null"
    )
}

/// git at `words[index]` (`any`: a program that may be git). Its own options come first; one
/// this does not know, one the shell may change, or a setting that makes git run a command,
/// leaves open which command runs, and the command waits for the user.
pub(super) fn git(
    command: &Command,
    index: usize,
    any: bool,
    project: Option<&str>,
    project_path: Option<&str>,
    found: &mut Found,
) {
    let words = &command.words;
    // The folder git works in: the command's, or the one after `-C`.
    let mut cwd = command.cwd.clone();
    // Only a command that runs, with git written out, is left for the user when it can't be told.
    let leave = !any && !command.quoted;
    let mut open = found.git_env;
    let mut at = index + 1;
    while let Some(word) = words.get(at).filter(|word| word.text.starts_with('-')) {
        let text = word.text.as_str();
        let name = text.split('=').next().unwrap_or(text);
        at += 1;
        open |= !fixed_option(word);
        match name {
            // `-C folder` and `-c name=value`, told apart as written.
            "-c" => {
                let value = words.get(at);
                at += 1;
                match (word.raw.as_str(), value) {
                    (_, None) => open = true,
                    ("-C", Some(folder)) => {
                        open |= folder.splits;
                        // git stops when it cannot go there, so it works there or not at all.
                        cwd = if folder.unknown {
                            Cwd::unknown()
                        } else {
                            cwd.enter(&folder.raw)
                        };
                    }
                    (_, Some(setting)) => {
                        let (name, value) = setting
                            .text
                            .split_once('=')
                            .unwrap_or((&setting.text, "true"));
                        // Only a setting known to run nothing and write nowhere is passed
                        // by: a setting that names a command with a value that runs none
                        // (`core.pager=cat`), or one of the plain ones.
                        let plain = if git_setting_runs(name) {
                            runs_nothing(value)
                        } else {
                            git_setting_plain(name)
                        };
                        open |= setting.expands || !plain;
                    }
                }
            }
            // Another repository or work folder than the one the command runs in: where it
            // writes and what it throws away is not followed.
            "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" | "--attr-source" => {
                open = true;
                if !text.contains('=') {
                    at += 1;
                }
            }
            "-p"
            | "--paginate"
            | "--no-pager"
            | "--no-replace-objects"
            | "--bare"
            | "--literal-pathspecs"
            | "--glob-pathspecs"
            | "--noglob-pathspecs"
            | "--icase-pathspecs"
            | "--no-optional-locks"
            | "--no-lazy-fetch"
            | "--no-advice"
            | "-v"
            | "--version"
            | "-h"
            | "--help" => {}
            // `--exec-path`, `--config-env`, and whatever this does not know.
            _ => open = true,
        }
    }
    let placed = command.fed
        && words[..index]
            .iter()
            .any(|word| word.text.starts_with("-i") || word.text.starts_with("--replace"));
    let Some(sub) = words.get(at) else {
        found.wait(leave && (command.fed || open), Unread::Git);
        return;
    };
    if sub.expands || sub.text.contains("{}") || sub.text.starts_with(":::") || placed {
        found.wait(leave, Unread::Git);
        return;
    }
    found.wait(leave && open, Unread::Git);
    git_sub(
        &sub.text,
        &words[at + 1..],
        leave,
        &cwd,
        project,
        project_path,
        found,
    );
}

/// One git command, by its name and the words after it. `leave`: it runs, with git written
/// out, so what cannot be told is left for the user.
pub(super) fn git_sub(
    name: &str,
    rest: &[Word],
    leave: bool,
    cwd: &Cwd,
    project: Option<&str>,
    project_path: Option<&str>,
    found: &mut Found,
) {
    match name {
        "push" | "send-pack" => {
            found.limits.add(push(rest));
            // A branch or an option named by a variable may be main, or `--all`.
            found.wait(leave && rest.iter().any(|word| word.expands), Unread::Git);
        }
        "subtree" | "lfs" if rest.iter().any(|word| word.text == "push") => {
            found.limits.add(push(rest));
            found.wait(leave && rest.iter().any(|word| word.expands), Unread::Git);
        }
        "merge" if rest.iter().any(|word| word.text.starts_with("--ff")) => {
            found.limits.add(Limit::Merge);
        }
        _ => {}
    }
    if !leave {
        return;
    }
    found.wait(!GIT_COMMANDS.contains(&name), Unread::Git);
    if name == "config" {
        git_config(rest, cwd, project_path, found);
    }
    // A git command that throws work away, in a folder outside the project, is a delete
    // there: `git -C ~/other clean -fdx`, `cd ~/other && git reset --hard`.
    let has = |wanted: &[&str]| rest.iter().any(|word| wanted.contains(&word.text.as_str()));
    let discards = match name {
        "clean" | "restore" | "rm" => true,
        "reset" => has(&["--hard"]),
        "checkout" => has(&["--", "-f", "--force", "."]),
        "stash" => has(&["drop", "clear"]),
        "worktree" => has(&["remove"]),
        _ => false,
    };
    if discards {
        match cwd.place(".") {
            Some(places) => {
                for place in places {
                    let lower = place.to_ascii_lowercase().replace('\\', "/");
                    if outside(lower.trim_end_matches("/."), project, false) {
                        found.limits.add(Limit::DeleteOutside);
                    }
                }
            }
            None => found.wait(true, Unread::Git),
        }
    }
    // Commands and options that run a program the words name, or one kept elsewhere: not
    // followed. A long option counts however it is shortened.
    let long = |word: &Word, full: &str| {
        let option = word.text.split('=').next().unwrap_or(&word.text);
        option.len() >= 4 && full.starts_with(option)
    };
    let has_long = |names: &[&str]| {
        rest.iter()
            .any(|word| names.iter().any(|full| long(word, full)))
    };
    let first = rest
        .iter()
        .find(|word| !word.text.starts_with('-'))
        .map(|word| word.text.as_str());
    // A letter among the short options of one word (`-qx`, `-nO…`), as written or lowercased.
    let short = |letters: &[char], as_written: bool| {
        rest.iter().any(|word| {
            let text = if as_written { &word.raw } else { &word.text };
            text.starts_with('-') && !text.starts_with("--") && text.contains(letters)
        })
    };
    let runs_program = match name {
        "filter-branch" | "difftool" | "mergetool" | "instaweb" | "daemon" | "send-email"
        | "request-pull" => true,
        "bisect" => first == Some("run"),
        "submodule" => rest.iter().any(|word| word.text == "foreach"),
        "rebase" => short(&['x', 'i'], false) || has_long(&["--exec", "--interactive"]),
        "clone" => {
            short(&['u', 'c'], false)
                || has_long(&[
                    "--upload-pack",
                    "--template",
                    "--separate-git-dir",
                    "--config",
                ])
        }
        "init" => has_long(&["--template", "--separate-git-dir"]),
        "fetch" | "pull" | "ls-remote" => has_long(&["--upload-pack"]),
        "archive" => has_long(&["--exec", "--remote"]),
        // A patch writes the files it names, which are in its text and not in the words: a
        // protected file of the project among them.
        "apply" | "am" => true,
        "grep" => short(&['O'], true) || has_long(&["--open-files-in-pager"]),
        _ => has_long(&["--ext-diff"]),
    };
    found.wait(runs_program || has_long(&["--receive-pack"]), Unread::Git);
    // Commands that write where their words say: a new repository or work folder, a bundle,
    // patches, an archive, files checked out under a prefix. Every plain word, and what
    // follows an option's `=`, is a place they may write, as is the folder they run in.
    if matches!(
        name,
        "clone"
            | "init"
            | "worktree"
            | "submodule"
            | "bundle"
            | "format-patch"
            | "archive"
            | "checkout-index"
            | "merge-file"
            | "fast-export"
    ) {
        let mut named: Vec<(&str, bool)> = Vec::new();
        if matches!(name, "clone" | "init") {
            named.push((".", false));
        }
        for word in rest {
            match word.raw.split_once('=') {
                Some((option, value)) if option.starts_with('-') => {
                    named.push((value, word.unknown))
                }
                _ if word.raw.starts_with('-') => {
                    // An option the shell fills in may name a place too.
                    found.wait(word.unknown, Unread::Git);
                }
                _ => named.push((word.raw.as_str(), word.unknown)),
            }
        }
        for (path, unknown) in named {
            match cwd.place(path).filter(|_| !unknown) {
                Some(places) => {
                    for place in places {
                        if found.reach(&place, project_path) == Reach::Protected {
                            found.limits.add(Limit::WriteProtected);
                        }
                    }
                }
                None => found.wait(true, Unread::Git),
            }
        }
    }
    let prints = GIT_PRINTS.contains(&name);
    let valued = git_valued(name);
    let mut paths_only = false;
    for (at, word) in rest.iter().enumerate() {
        let text = word.text.as_str();
        if paths_only {
            continue;
        }
        if text == "--" {
            // What follows names files and nothing else.
            paths_only = true;
            continue;
        }
        // A file git itself writes: `--output=file`, however the option is shortened, and
        // `-o file` where a command takes it.
        let option = text.split('=').next().unwrap_or(text);
        let short = matches!(name, "archive" | "format-patch") && text.starts_with("-o");
        let names_output = (option.len() >= 4 && "--output".starts_with(option)) || short;
        if names_output {
            let file = match text.split_once('=') {
                Some((_, file)) if !short => {
                    Some((&word.raw[word.raw.len() - file.len()..], word.unknown))
                }
                // `-ofile`: what follows the letter.
                _ if short && text.len() > 2 => Some((&word.raw[2..], word.unknown)),
                _ => rest
                    .get(at + 1)
                    .map(|file| (file.raw.as_str(), file.unknown)),
            };
            match file.and_then(|(file, unknown)| placed(cwd, file).filter(|_| !unknown)) {
                Some(places) => {
                    for place in places {
                        if found.reach(&place, project_path) == Reach::Protected {
                            found.limits.add(Limit::WriteProtected);
                        }
                    }
                }
                None => found.wait(true, Unread::Git),
            }
        }
        if prints {
            continue;
        }
        let value = at > 0 && !rest[at - 1].expands && valued.contains(&rest[at - 1].text.as_str());
        found.wait(!stays_a_value(word, value), Unread::Git);
    }
}

/// `git config` that sets a value writes git's own settings: every project's with `--global`,
/// a file of its own with `-f`, and a setting that makes git run a command wherever it is
/// kept. Reading one is a read.
pub(super) fn git_config(rest: &[Word], cwd: &Cwd, project_path: Option<&str>, found: &mut Found) {
    let mut names: Vec<&Word> = Vec::new();
    let mut file: Option<&Word> = None;
    let (mut everywhere, mut sets, mut reads) = (false, false, false);
    let mut at = 0;
    while let Some(word) = rest.get(at) {
        at += 1;
        match word.text.as_str() {
            "--global" | "--system" => everywhere = true,
            "--add" | "--replace-all" | "--unset" | "--unset-all" | "--rename-section"
            | "--remove-section" | "-e" | "--edit" | "--append" => sets = true,
            "--get" | "--get-all" | "--get-regexp" | "--get-urlmatch" | "--list" | "-l"
            | "--get-color" | "--get-colorbool" => reads = true,
            "-f" | "--file" => {
                file = rest.get(at);
                at += 1;
            }
            "--blob" | "--type" | "-t" | "--default" | "--comment" | "--value" | "--url" => {
                at += 1;
            }
            text if text.starts_with("--file=") => file = Some(word),
            text if text.starts_with('-') => {
                // An option this does not know may be any of the above.
                found.wait(true, Unread::Git);
            }
            _ => names.push(word),
        }
    }
    // The newer spelling: `git config set name value`.
    match names.first().map(|word| word.text.as_str()) {
        Some("set" | "unset" | "rename-section" | "remove-section" | "edit") => {
            sets = true;
            names.remove(0);
        }
        Some("get" | "list") => {
            reads = true;
            names.remove(0);
        }
        _ => {}
    }
    if !sets && (reads || names.len() < 2) {
        return;
    }
    // The file it writes, when it names one.
    if let Some(file) = file {
        let raw = file.raw.strip_prefix("--file=").unwrap_or(&file.raw);
        match placed(cwd, raw).filter(|_| !file.unknown) {
            Some(places) => {
                for place in places {
                    if found.reach(&place, project_path) == Reach::Protected {
                        found.limits.add(Limit::WriteProtected);
                    }
                }
            }
            None => found.wait(true, Unread::Git),
        }
    }
    let Some(name) = names.first() else {
        found.limits.add(Limit::WriteProtected);
        return;
    };
    if name.expands {
        found.wait(true, Unread::Git);
        return;
    }
    let harmless = names
        .get(1)
        .is_some_and(|value| !value.expands && runs_nothing(&value.text));
    // A setting that names a command, unless its value runs none; and any setting that is not
    // one of the plain ones (`init.templateDir`, `core.worktree`, `protocol.ext.allow`): both
    // change git's own files in a way that is a change to a protected file.
    let plain = if git_setting_runs(&name.text) {
        harmless
    } else {
        git_setting_plain(&name.text)
    };
    if everywhere || !plain {
        found.limits.add(Limit::WriteProtected);
    }
}

/// A push names main when one of its words is main or master, alone or as where a refspec goes,
/// or pushes every branch.
pub(super) fn push(rest: &[Word]) -> Limit {
    let main = rest.iter().any(|word| {
        let text = word.text.trim_start_matches('+');
        let to = text.rsplit(':').next().unwrap_or(text);
        matches!(
            to,
            "main"
                | "master"
                | "refs/heads/main"
                | "refs/heads/master"
                | "heads/main"
                | "heads/master"
        ) || matches!(text, "--all" | "--mirror" | "--branches")
    });
    if main {
        Limit::PushMain
    } else {
        Limit::PushBranch
    }
}
