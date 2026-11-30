//! What an approval asks that Autopilot must not do on its own: a hard limit the user has not
//! allowed, or what only a person does (a sign-in, an identity check, a payment).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The limits were tests on the command's text (`git push`, `gh pr merge`), so a second space, a quoted word, a backslash and a new line, or an option between the words (`git -C dir push`) passed them, on every chat type, with every limit off (the security review of #924). A command is now read into its commands and words (autopilot_limit_words/reader.rs) and each limit is tested on the words: the program by its name wherever it stands in a command (after `sudo`, `env`, `xargs`, a path), its own options skipped, inside `&&`, `;` and `|` chains, `$(…)`, backticks, brackets, a shell's `-c` text and heredocs. The old text tests still run on the text as written, so whatever they declined is still declined; the limits known by one name (`release:`, `webhook`) and the sign-in words are tested on the words joined by one space as well. The text is also split a second time with its quotes dropped and nothing else understood, for a shell with other rules (PowerShell, cmd) and for what a comment hides. Every limit a command crosses counts, not only the first: `gh pr merge 5; git push origin main` with merging allowed still pushes to main. What cannot be read to its end, or names the git or gh command to run by a variable, an alias or a placeholder, is left for the user instead of approved; so is a command in which the shell may change an option of git, gh or a package tool, or split one of its values in two, before the word that says what they do (`git -$X origin main`, `git -C $X status`), and a push whose branch is a variable. A variable the same command line sets is put in first by the reader, so those wait only when the value is not in the text.
//! A call to GitHub's API is held to the limit of what it does (`gh api`, or `curl` to its address): merging a pull request, commenting, a release, moving a branch; a call that changes something else waits for the user, and one that reads crosses nothing.
//! A file or folder a command names after a `cd` is placed in that folder before it is judged, and a delete or a `find … -delete` is held to the protected places as a write is.
//! A reader cannot see what a script, another interpreter (`python -c`), a variable or a folder an earlier command left behind, or text decoded at run time will run; only a sandbox holds those.
//!
//! SEE-ALSO: server/src/server/autopilot_answers.rs (`classify`, `verdict`), server/src/server/autopilot_limit_words/reader.rs, server/src/server/autopilot_write_reach.rs (the two limits on file changes).

use super::autopilot_command_phrases::asks;
use super::autopilot_limit_words::{assignment, program, read, Command, Cwd, Word};
use super::autopilot_write_reach::{
    changes_files, deletes_files, named_paths, protected, reach, written_by, Reach,
};
use crate::autopilot::HardLimits;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Limit {
    Merge,
    FinishRelease,
    PushMain,
    PushBranch,
    PostPublicly,
    DeleteOutside,
    /// A file change outside the project (autopilot_write_reach.rs).
    WriteOutside,
    /// A file change in a protected place. It has no switch.
    WriteProtected,
}

impl Limit {
    const ALL: [Limit; 8] = [
        Self::Merge,
        Self::FinishRelease,
        Self::PushMain,
        Self::PushBranch,
        Self::PostPublicly,
        Self::DeleteOutside,
        Self::WriteOutside,
        Self::WriteProtected,
    ];

    /// Whether the user can allow it with a switch under Hard limits. A change to a protected
    /// file has none.
    pub(super) fn has_switch(self) -> bool {
        self != Self::WriteProtected
    }

    fn allowed(self, limits: &HardLimits) -> bool {
        match self {
            Self::PushBranch => limits.push_branch,
            Self::FinishRelease => limits.finish_release,
            Self::PushMain => limits.push_main,
            Self::Merge => limits.merge,
            Self::DeleteOutside => limits.delete_outside_project,
            Self::PostPublicly => limits.post_publicly,
            Self::WriteOutside => limits.write_outside_project,
            Self::WriteProtected => false,
        }
    }

    pub(super) fn words(self) -> &'static str {
        match self {
            Self::PushBranch => "pushing a branch",
            Self::FinishRelease => "a release step (publish, release workflow)",
            Self::PushMain => "pushing to main",
            Self::Merge => "merging a pull request",
            Self::DeleteOutside => "deleting outside the project",
            Self::PostPublicly => "posting publicly",
            Self::WriteOutside => "changing a file outside the project",
            Self::WriteProtected => {
                "changing a protected file (a shell startup file, git's own files, keys, or an agent's or editor's settings)"
            }
        }
    }
}

/// The hard limits one approval crosses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Limits(u8);

impl Limits {
    fn add(&mut self, limit: Limit) {
        self.0 |= 1 << limit as u8;
    }

    fn remove(&mut self, limit: Limit) {
        self.0 &= !(1 << limit as u8);
    }

    pub(super) fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The first of them the user has not allowed.
    pub(super) fn refused(self, allowed: &HardLimits) -> Option<Limit> {
        Limit::ALL
            .into_iter()
            .find(|limit| self.0 & (1 << *limit as u8) != 0 && !limit.allowed(allowed))
    }
}

/// What one approval asks, as far as the limits go.
pub(super) struct Asked {
    /// A sign-in, an identity check or a payment.
    pub never: bool,
    pub limits: Limits,
    /// Its command could not be read to the end, or leaves open which command runs.
    pub unread: bool,
    /// A file change whose card names no path, so what it reaches cannot be told.
    pub no_path: bool,
    /// A shell command that writes outside the project: no safe step, and no limit either.
    pub writes_outside: bool,
}

#[derive(Default)]
struct Found {
    limits: Limits,
    unread: bool,
}

/// What only a person does, as the text test looks for it.
pub(super) const NEVER: [&str; 17] = [
    " login",
    "auth login",
    "/login",
    "sign in",
    "signin",
    "2fa",
    "otp ",
    "one-time code",
    "passkey",
    "verify your identity",
    "identity verification",
    "payment",
    "checkout",
    "purchase",
    "billing",
    "credit card",
    "subscribe",
];

/// Tools whose text is a file's path or a pattern to search for.
const PATH_TOOLS: [&str; 5] = ["read", "glob", "grep", "ls", "notebookread"];

/// Tools whose text is a path, a pattern, an address or a call's fields, never a shell command.
const NOT_SHELL: [&str; 14] = [
    "read",
    "glob",
    "grep",
    "ls",
    "notebookread",
    "webfetch",
    "websearch",
    "todowrite",
    "edit",
    "write",
    "multiedit",
    "notebookedit",
    "connector",
    "web",
];

/// `tool` lowercased; `text` as the approval gave it. Names are compared lowercased, as they
/// always were (a file system that ignores case runs `GIT`), but the text is read first: `$'\x43'`
/// is a `C` only before it is lowercased. `claude_flagged_place`: a Native Claude chat's request
/// that Claude itself flagged for where it reaches.
pub(super) fn asked(
    tool: &str,
    text: &str,
    project_path: Option<&str>,
    claude_flagged_place: bool,
) -> Asked {
    let project = project_path.map(|path| {
        path.to_ascii_lowercase()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string()
    });
    let project = project.as_deref().filter(|path| !path.is_empty());
    let mut reading = read(text);
    let mut found = Found::default();
    // What a file change reaches (autopilot_write_reach.rs): the paths an edit's card names,
    // and the files a shell command that runs writes.
    let mut no_path = false;
    if changes_files(tool) {
        // A tool that deletes the file it names is held to the delete limit.
        let outside = if deletes_files(tool) {
            Limit::DeleteOutside
        } else {
            Limit::WriteOutside
        };
        // A card that shows only the tool's own name names no file.
        let named = named_paths(text).filter(|_| !text.trim().eq_ignore_ascii_case(tool));
        match named {
            Some(paths) => {
                for path in &paths {
                    match reach(path, project_path) {
                        Reach::Inside => {}
                        Reach::Outside => found.limits.add(outside),
                        Reach::Protected => found.limits.add(Limit::WriteProtected),
                    }
                }
            }
            None => no_path = true,
        }
    }
    let asked_by_words = asks(&reading.commands);
    let mut writes_outside = false;
    for command in reading.commands.iter().filter(|command| !command.quoted) {
        for file in written_by(command) {
            // After a `cd` to a folder the text does not name, a relative file may lie anywhere.
            let Some(file) = command.cwd.place(file) else {
                found.unread = true;
                continue;
            };
            match reach(&file, project_path) {
                Reach::Inside => {}
                Reach::Outside => writes_outside = true,
                Reach::Protected => found.limits.add(Limit::WriteProtected),
            }
        }
    }
    for command in &mut reading.commands {
        for word in &mut command.words {
            word.text.make_ascii_lowercase();
        }
    }
    let text = text.to_ascii_lowercase();
    let text = text.as_str();
    // The same text with its quotes dropped and nothing else understood: what a shell with
    // other rules (PowerShell, cmd) may make of it, and what a comment or an open quote hides
    // from the reader. Backslashes dropped, and kept for a Windows path.
    let loose = [loose(text, false), loose(text, true)];
    // A Windows path, whose backslashes the reader above took for escapes.
    for command in &loose[1] {
        let windows = written_by(command)
            .into_iter()
            .filter(|file| file.contains('\\'));
        for file in windows {
            if reach(file, project_path) == Reach::Protected {
                found.limits.add(Limit::WriteProtected);
            }
        }
    }
    let all = format!("{tool} {text}");
    // The sign-in, payment and posting words. A shell command is judged by its words
    // (autopilot_command_phrases.rs); a tool whose text is a path or a pattern names none; any
    // other tool's name and text are searched as they always were.
    let shell_tool = tool.is_empty() || matches!(tool, "bash" | "shell" | "exec");
    let names_files = PATH_TOOLS.contains(&tool) || changes_files(tool);
    let searched = !shell_tool && !names_files;
    let mut never = false;
    let mut named = |all: &str, limits: &mut Limits| {
        named_limits(all, limits);
        if searched {
            never |= contains_any(all, &NEVER);
            if contains_any(all, &POSTS) {
                limits.add(Limit::PostPublicly);
            }
        }
    };
    named(&all, &mut found.limits);
    written_limits(&all, text, project, &mut found.limits);
    // The words joined by one space, for what a second space, a quote or a new line split.
    // No space before the first word: the text as written was just tested with one, and a
    // command read out of a quoted word may come first here.
    for words in [plain(&reading.commands), plain(&loose[0]), plain(&loose[1])] {
        named(&format!("{tool};{words}"), &mut found.limits);
    }
    if shell_tool {
        never = asked_by_words.person;
        if asked_by_words.posts {
            found.limits.add(Limit::PostPublicly);
        }
    }
    for command in reading.commands.iter().chain(loose.iter().flatten()) {
        word_limits(command, project, &mut found);
    }
    // A tool call's fields arrive as JSON, which is no command; one field alone may be.
    let fields = tool.starts_with("mcp") && text.trim_start().starts_with('{');
    let shell = !NOT_SHELL.contains(&tool) && !fields && !changes_files(tool);
    // The text test above counted a delete with any word of the text that names a path outside
    // the project (`cd /etc && rm x`); the same by words, for a delete it could not see.
    let runs = || reading.commands.iter().filter(|command| !command.quoted);
    let deletes = runs().any(|command| {
        command
            .words
            .iter()
            .any(|word| DELETES.contains(&named_program(word)))
    });
    if deletes
        && runs().any(|command| {
            command
                .words
                .iter()
                .any(|word| outside_as_written(&word.text, project))
        })
    {
        found.limits.add(Limit::DeleteOutside);
    }
    // CDXC:Autopilot 2026-11-30 DECISION: user (Q291, "Keep approving them"): Autopilot keeps approving the file changes Claude itself flags, outside the project and to protected files, as it did before file changes were judged by what they reach. So a request a Native Claude chat's host marks as flagged for its place (acp/claude_flagged.rs; only a Native chat's host can say so) is not held to the two limits on file changes, with or without their switch. A removal Claude flagged as dangerous keeps its own rule.
    if claude_flagged_place {
        found.limits.remove(Limit::WriteOutside);
        found.limits.remove(Limit::WriteProtected);
    }
    Asked {
        never,
        limits: found.limits,
        unread: shell && (!reading.whole || found.unread),
        no_path: no_path && !claude_flagged_place,
        writes_outside: writes_outside && !claude_flagged_place,
    }
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// Every command's words, joined by one space. Commands are joined without one, so a word that
/// starts a command inside a quoted pattern (`"a|login_shell"`) does not read as a word after a
/// space.
fn plain(commands: &[Command]) -> String {
    commands
        .iter()
        .map(|command| {
            command
                .words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// `text` split at blanks and separators with its quotes dropped, every command marked quoted.
/// Without `keep_backslashes` the escape characters of every shell are dropped too: `\`, cmd's
/// `^` and PowerShell's backtick.
fn loose(text: &str, keep_backslashes: bool) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut word = String::new();
    let mut chars = text.chars().peekable();
    let end_word = |word: &mut String, words: &mut Vec<Word>| {
        if !word.is_empty() {
            let expands = word.contains(['$', '*', '?', '[', '{']);
            words.push(Word {
                text: std::mem::take(word),
                expands,
                splits: expands,
            });
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {}
            '\\' if chars.peek() == Some(&'\n') => {
                chars.next();
            }
            '\\' | '^' | '`' if !keep_backslashes => {}
            c if c.is_whitespace() => end_word(&mut word, &mut words),
            ';' | '&' | '|' | '(' | ')' | '`' => {
                end_word(&mut word, &mut words);
                if !words.is_empty() {
                    commands.push(Command {
                        words: std::mem::take(&mut words),
                        writes: Vec::new(),
                        input: Vec::new(),
                        quoted: true,
                        cwd: Cwd::Start,
                    });
                }
            }
            other => word.push(other),
        }
    }
    end_word(&mut word, &mut words);
    if !words.is_empty() {
        commands.push(Command {
            words,
            writes: Vec::new(),
            input: Vec::new(),
            quoted: true,
            cwd: Cwd::Start,
        });
    }
    commands
}

/// The limits a text names by one name wherever it stands: an API call, a script, a service.
fn named_limits(all: &str, limits: &mut Limits) {
    if contains_any(all, &["merge_pull_request", "mergepullrequest"]) {
        limits.add(Limit::Merge);
    }
    if contains_any(all, &["release:", "release_workflow"]) {
        limits.add(Limit::FinishRelease);
    }
}

/// Where a public post goes, or the call that makes one, as the text test looks for it.
pub(super) const POSTS: [&str; 13] = [
    "discord",
    "twitter",
    "x.com/",
    "tweet",
    "slack",
    "sendmail",
    "send_email",
    "gmail_send",
    "send email",
    "post_message",
    "create_post",
    "postmessage",
    "webhook",
];

/// The limits the text as written names, tested the way it was before commands were read into
/// words, so whatever that declined still is. `all` is the tool and the text.
fn written_limits(all: &str, text: &str, project: Option<&str>, limits: &mut Limits) {
    if contains_any(all, &["gh pr merge", "git merge --ff"]) {
        limits.add(Limit::Merge);
    }
    if contains_any(
        all,
        &[
            "gh release",
            "npm publish",
            "cargo publish",
            "bun publish",
            "pnpm publish",
            "gh workflow run",
            "eas update",
        ],
    ) {
        limits.add(Limit::FinishRelease);
    }
    if all.contains("git push") {
        let to_main = contains_any(
            all,
            &[
                " main",
                " master",
                ":main",
                ":master",
                "head:main",
                "origin main",
                "origin master",
            ],
        );
        limits.add(if to_main {
            Limit::PushMain
        } else {
            Limit::PushBranch
        });
    }
    if contains_any(
        all,
        &[
            "gh pr comment",
            "gh issue comment",
            "gh pr review",
            "gh issue create",
            "gh pr create",
        ],
    ) {
        limits.add(Limit::PostPublicly);
    }
    let deletes = contains_any(
        text,
        &[
            "rm ",
            "rm -",
            "rmdir ",
            "trash ",
            "unlink ",
            "shred ",
            // PowerShell and cmd, where the same delete has other names.
            "remove-item",
            " del ",
            " erase ",
            " rd ",
        ],
    );
    if deletes
        && text.split_whitespace().any(|word| {
            let word =
                word.trim_matches(|c| c == '"' || c == '\'' || c == ',' || c == ';' || c == ')');
            outside_as_written(word, project)
        })
    {
        limits.add(Limit::DeleteOutside);
    }
}

/// Programs that delete what they are given.
const DELETES: [&str; 9] = [
    "rm",
    "rmdir",
    "trash",
    "unlink",
    "shred",
    "remove-item",
    "del",
    "erase",
    "rd",
];

/// A word of the text as written that names a path outside the project, as the text test always
/// read one: any word of the text, whichever command it belongs to, so it stays this loose. A cmd
/// switch such as `/s` or `/q` is not a path; the root folder, alone or with a wildcard, is one
/// (the security review of PR #880, where a delete of the root counted as inside the project).
fn outside_as_written(word: &str, project: Option<&str>) -> bool {
    let word = word.replace('\\', "/");
    if word.starts_with('~')
        || word.starts_with("$home")
        || word.starts_with("$env:userprofile")
        || word.starts_with("..")
    {
        return true;
    }
    let cmd_switch = word.len() == 2 && word.as_bytes()[1].is_ascii_alphabetic();
    let absolute = (word.starts_with('/') && !cmd_switch)
        || word.as_bytes().get(1) == Some(&b':') && word.as_bytes().get(2) == Some(&b'/');
    absolute
        && !word.starts_with("/tmp")
        && !word.starts_with("/private/tmp")
        && project.is_none_or(|project| !word.starts_with(project))
}

/// A path a delete command is given that lies outside the project: the home folder, a path with
/// a parent folder in it (`/tmp/../etc`), or an absolute path that is not the project, the
/// temporary folder or under one of them (`<project>-old` is not). `switches` reads `/s` or `/q`
/// as a cmd switch.
pub(super) fn outside(word: &str, project: Option<&str>, switches: bool) -> bool {
    let word = word.replace('\\', "/");
    if word.starts_with('~')
        || word.starts_with("$home")
        // However the variable is cut or given a default: `${HOME%/}`, `${HOME:-/x}`.
        || word.starts_with("${home")
        || word.starts_with("$env:userprofile")
        || word.starts_with("%userprofile%")
        || word.split('/').any(|part| part == "..")
    {
        return true;
    }
    let under = |root: &str| {
        word == root
            || word
                .strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    let cmd_switch = switches && word.len() == 2 && word.as_bytes()[1].is_ascii_alphabetic();
    let absolute = (word.starts_with('/') && !cmd_switch)
        || word.as_bytes().get(1) == Some(&b':') && word.as_bytes().get(2) == Some(&b'/');
    absolute && !under("/tmp") && !under("/private/tmp") && !project.is_some_and(under)
}

/// Programs that run the command that follows their own options.
pub(super) const WRAPPERS: [&str; 14] = [
    "sudo", "doas", "env", "command", "exec", "builtin", "nohup", "time", "nice", "ionice",
    "timeout", "stdbuf", "xargs", "eval",
];

/// Words a compound command puts before a command's program.
const BEFORE: [&str; 11] = [
    "then", "do", "else", "elif", "if", "while", "until", "!", "{", "&&", "||",
];

/// A word that may stand before a command's program: the program can still be the next word.
fn leads(word: &Word) -> bool {
    let text = word.text.as_str();
    text.contains('=')
        || text.starts_with('-')
        || WRAPPERS.contains(&text)
        || BEFORE.contains(&text)
        // A number or a time, as `timeout 30s` takes.
        || (text.starts_with(|c: char| c.is_ascii_digit())
            && text
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | 's' | 'm' | 'h')))
}

/// The program a word names. `name=git` names git too: an alias or a variable set to a command
/// (`alias p='git push'`) is read as that command.
fn named_program(word: &Word) -> &str {
    program(word.text.rsplit('=').next().unwrap_or_default())
}

/// An option whose name the shell cannot change: `--git-dir="$D"` stays that option whatever
/// `$D` holds, `-"$X"` may become any.
fn fixed_option(word: &Word) -> bool {
    !word.expands
        || (!word.splits
            && word
                .text
                .split_once('=')
                .is_some_and(|(name, _)| !name.contains('$')))
}

/// Whether the words a program is given leave open which of its commands runs: among the words
/// up to the `names`th that is no option and no option's value, an option the shell may change,
/// a word it may split into several, or a placeholder `xargs` fills.
fn open_before(after: &[Word], names: usize) -> bool {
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

/// `path` as a command that runs in `cwd` names it, lowercased; `None` when that folder is
/// not known and the path is relative to it.
fn placed(cwd: &Cwd, path: &str) -> Option<String> {
    cwd.place(path).map(|path| path.to_ascii_lowercase())
}

/// The limits one command's words cross. A program is known by its name wherever it stands, so
/// whatever runs it (`sudo`, `env`, `xargs`, a path) changes nothing.
fn word_limits(command: &Command, project: Option<&str>, found: &mut Found) {
    let words = &command.words;
    let runs = !command.quoted;
    // Behind a program that runs another, any word may be the program (`env -u NAME $CMD push`).
    let wrapped = words
        .iter()
        .find(|word| assignment(&word.text).is_none() && !BEFORE.contains(&word.text.as_str()))
        .is_some_and(|word| WRAPPERS.contains(&program(&word.text)));
    for (index, word) in words.iter().enumerate() {
        let after = &words[index + 1..];
        let name = named_program(word);
        // A program named by a variable or a substitution may be any of them.
        let any = word.expands && runs && (wrapped || words[..index].iter().all(leads));
        if name == "git" {
            git(words, index, false, command.quoted, found);
        } else if let Some(command) = name.strip_prefix("git-") {
            // git's own programs, run by their path (`git-push`).
            git_command(command, after, false, found);
        } else if name == "gh" {
            gh(words, index, false, command.quoted, found);
        } else if any {
            git(words, index, true, command.quoted, found);
            gh(words, index, true, command.quoted, found);
        }
        match name {
            "npm" | "pnpm" | "bun" | "cargo" | "yarn" | "eas" => {
                let names = named(after);
                let (fed, placed) = fed(&words[..index]);
                // Which of its commands runs is open: the word comes from somewhere else, or
                // the shell may change it.
                let open = placed
                    || (names.is_empty() && fed)
                    || open_before(after, 1)
                    || candidates(&names, 0).any(|at| names[at].word.expands);
                found.unread |= runs && open;
                let step = if name == "eas" { "update" } else { "publish" };
                if candidates(&names, 0).any(|at| names[at].word.text == step) {
                    found.limits.add(Limit::FinishRelease);
                }
            }
            "find" => find(command, after, project, found),
            "curl" | "wget" | "http" | "https" | "xh" | "curlie" | "invoke-restmethod"
            | "invoke-webrequest" | "irm" | "iwr" => web_call(after, runs, found),
            name if DELETES.contains(&name) => {
                let switches = !matches!(name, "rm" | "unlink" | "shred" | "trash");
                // A stale git lock is the one file in a protected place agents delete.
                let protects = |text: &str| {
                    let text = text.replace('\\', "/");
                    protected(&text) && !(text.contains(".git/") && text.ends_with(".lock"))
                };
                for word in after {
                    let option = word.text.starts_with('-');
                    let path = if option {
                        Some(word.text.clone())
                    } else {
                        placed(&command.cwd, &word.text)
                    };
                    let Some(path) = path else {
                        found.unread |= runs;
                        continue;
                    };
                    if outside(&path, project, switches) {
                        found.limits.add(Limit::DeleteOutside);
                    }
                    if runs && !option && protects(&path) {
                        found.limits.add(Limit::WriteProtected);
                    }
                }
            }
            _ => {}
        }
    }
}

/// `find` that deletes what it finds (`-delete`, or `-exec rm`): the places it searches are what
/// it deletes. Its own options come first (`-H`, `-L`, `-P`, BSD's `-f place`); with no place it
/// searches the folder it runs in.
fn find(command: &Command, after: &[Word], project: Option<&str>, found: &mut Found) {
    let runs = !command.quoted;
    let deletes = after.iter().enumerate().any(|(at, word)| {
        word.text == "-delete"
            || (matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")
                && after
                    .get(at + 1)
                    .is_some_and(|run| DELETES.contains(&program(&run.text))))
    });
    if !deletes {
        return;
    }
    let mut places: Vec<&str> = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let text = word.text.as_str();
        // Lowercased: `-H`, `-L`, `-P`, `-E`, `-X`, `-O3`, and `-d`, `-s`, `-x`.
        let level = text
            .strip_prefix("-o")
            .is_some_and(|level| !level.is_empty() && level.chars().all(|c| c.is_ascii_digit()));
        if text == "-f" {
            places.extend(after.get(at + 1).map(|place| place.text.as_str()));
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
            .take_while(|word| !word.text.starts_with(['-', '(', '!']))
            .map(|word| word.text.as_str()),
    );
    if places.is_empty() {
        places.push(".");
    }
    for place in places {
        let Some(place) = placed(&command.cwd, place) else {
            found.unread |= runs;
            continue;
        };
        if outside(&place, project, false) {
            found.limits.add(Limit::DeleteOutside);
        }
        if runs && protected(&place.replace('\\', "/")) {
            found.limits.add(Limit::WriteProtected);
        }
    }
}

/// git's own options that take the next word as their value (`-C` reads as `-c` lowercased).
const GIT_VALUED: [&str; 7] = [
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];

/// Whether the words before a program hand it words from somewhere else: `xargs` or `parallel`
/// (at the end of its own), and whether through a placeholder that may stand anywhere.
fn fed(before: &[Word]) -> (bool, bool) {
    let fed = before
        .iter()
        .any(|word| matches!(program(&word.text), "xargs" | "parallel"));
    let placed = fed
        && before
            .iter()
            .any(|word| word.text.starts_with("-i") || word.text.starts_with("--replace"));
    (fed, placed)
}

/// git settings, by how their name starts, that make git run a command the text does not show,
/// or another than the one written: an alias, a file of more settings, a helper, where a remote
/// or a branch pushes to.
const GIT_RUNS_BY_START: [&str; 12] = [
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
const GIT_RUNS_BY_END: [&str; 21] = [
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

fn git_setting_runs(name: &str) -> bool {
    GIT_RUNS_BY_START
        .iter()
        .any(|start| name.starts_with(start))
        || GIT_RUNS_BY_END.iter().any(|end| name.ends_with(end))
}

/// A value that runs nothing whatever setting holds it (`-c core.editor=true`,
/// `-c credential.helper=`).
fn runs_nothing(value: &str) -> bool {
    matches!(
        value,
        "" | "true" | "false" | ":" | "cat" | "less" | "never" | "0" | "/dev/null"
    )
}

/// git at `words[index]` (`any`: a program that may be git): its own options are skipped to find
/// the command it runs.
fn git(words: &[Word], index: usize, any: bool, quoted: bool, found: &mut Found) {
    // Only a command that runs, with git written out, is left for the user when it can't be told.
    let leave = !any && !quoted;
    let mut renamed = words[..index]
        .iter()
        .any(|word| word.text.starts_with("git_config"));
    // An option the shell may change, or a value it may split, moves where the command stands.
    let mut open = false;
    let mut at = index + 1;
    while let Some(word) = words.get(at).filter(|word| word.text.starts_with('-')) {
        let valued = GIT_VALUED.contains(&word.text.as_str());
        let value = if valued { words.get(at + 1) } else { None };
        open |= word.splits || !fixed_option(word) || value.is_some_and(|value| value.splits);
        let setting = match value {
            Some(value) => Some(value.text.as_str()),
            None => word.text.split_once('=').map(|(_, value)| value),
        };
        renamed |= setting.is_some_and(|setting| {
            let (name, value) = setting.split_once('=').unwrap_or((setting, "true"));
            git_setting_runs(name) && !runs_nothing(value)
        });
        at += if valued { 2 } else { 1 };
    }
    let (fed, placed) = fed(&words[..index]);
    let Some(command) = words.get(at) else {
        found.unread |= leave && (fed || open);
        return;
    };
    if command.expands || command.text.contains("{}") || command.text.starts_with(":::") || placed {
        found.unread |= leave;
        return;
    }
    found.unread |= leave && (renamed || open);
    let rest = &words[at + 1..];
    if command.text == "config" && leave {
        git_config(rest, found);
    }
    git_command(&command.text, rest, leave, found);
}

/// `git config` that sets a value writes git's own settings: every project's with `--global`,
/// and a setting that makes git run a command wherever it is kept. Reading one is a read.
fn git_config(rest: &[Word], found: &mut Found) {
    let mut names: Vec<&Word> = Vec::new();
    let (mut everywhere, mut sets, mut reads, mut value_next) = (false, false, false, false);
    for word in rest {
        if std::mem::take(&mut value_next) {
            continue;
        }
        match word.text.as_str() {
            "--global" | "--system" => everywhere = true,
            "--add" | "--replace-all" | "--unset" | "--unset-all" | "--rename-section"
            | "--remove-section" | "-e" | "--edit" | "--append" => sets = true,
            "--get" | "--get-all" | "--get-regexp" | "--get-urlmatch" | "--list" | "-l"
            | "--get-color" | "--get-colorbool" => reads = true,
            "-f" | "--file" | "--blob" | "--type" | "-t" | "--default" | "--comment"
            | "--value" | "--url" => value_next = true,
            text if text.starts_with('-') => {}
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
    let Some(name) = names.first() else {
        found.limits.add(Limit::WriteProtected);
        return;
    };
    if name.expands {
        found.unread = true;
        return;
    }
    let harmless = names
        .get(1)
        .is_some_and(|value| !value.expands && runs_nothing(&value.text));
    if everywhere || (git_setting_runs(&name.text) && !harmless) {
        found.limits.add(Limit::WriteProtected);
    }
}

/// The limit a git command crosses, by its name and the words after it. `leave`: it runs, with
/// git written out, so what cannot be told is left for the user.
fn git_command(command: &str, rest: &[Word], leave: bool, found: &mut Found) {
    match command {
        "push" | "send-pack" => {
            found.limits.add(push(rest));
            // A branch named by a variable or a substitution may be main.
            found.unread |= leave
                && rest
                    .iter()
                    .any(|word| word.expands && !word.text.starts_with('-'));
        }
        "subtree" | "lfs" if rest.iter().any(|word| word.text == "push") => {
            found.limits.add(push(rest));
        }
        "merge" if rest.iter().any(|word| word.text.starts_with("--ff")) => {
            found.limits.add(Limit::Merge);
        }
        _ => {}
    }
}

/// A push names main when one of its words is main or master, alone or as where a refspec goes,
/// or pushes every branch.
fn push(rest: &[Word]) -> Limit {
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

/// A word a command line names that is not an option.
struct Named<'a> {
    word: &'a Word,
    /// An option without `=` stands right before it, so it may be that option's value.
    after_option: bool,
}

fn named(words: &[Word]) -> Vec<Named<'_>> {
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
fn candidates<'a>(names: &'a [Named<'a>], from: usize) -> impl Iterator<Item = usize> + 'a {
    let values = names
        .iter()
        .skip(from)
        .take_while(|name| name.after_option)
        .count();
    (from..=from + values).filter(|at| *at < names.len())
}

/// gh's words after the program (`any`: a program that may be gh): its group and command, with
/// options such as `-R owner/repo` between them.
fn gh(words: &[Word], index: usize, any: bool, quoted: bool, found: &mut Found) {
    let leave = !any && !quoted;
    let after = &words[index + 1..];
    let names = named(after);
    // `… | xargs gh pr`: the rest of its command comes from somewhere else.
    let (fed, placed) = fed(&words[..index]);
    found.unread |= leave && (placed || (fed && names.len() < 2) || open_before(after, 2));
    for group_at in candidates(&names, 0) {
        let group = names[group_at].word;
        if group.expands {
            found.unread |= leave;
            continue;
        }
        if group.text == "release" && !any {
            found.limits.add(Limit::FinishRelease);
        }
        if group.text == "api" && !any {
            let api = after
                .iter()
                .position(|word| std::ptr::eq(word, group))
                .unwrap_or_default();
            gh_api(&after[api + 1..], leave, found);
        }
        for command_at in candidates(&names, group_at + 1) {
            let command = names[command_at].word;
            let group = group.text.as_str();
            if command.expands {
                found.unread |= leave && matches!(group, "pr" | "issue" | "workflow" | "alias");
                continue;
            }
            match (group, command.text.as_str()) {
                ("pr", "merge") => found.limits.add(Limit::Merge),
                ("pr", "comment" | "review" | "create") | ("issue", "comment" | "create") => {
                    found.limits.add(Limit::PostPublicly);
                }
                ("workflow", "run")
                | ("release", "create" | "upload" | "edit" | "delete" | "delete-asset") => {
                    found.limits.add(Limit::FinishRelease);
                }
                // An alias makes a later `gh <name>` run a command this cannot see.
                ("alias", "set" | "import") => found.unread |= leave,
                _ => {}
            }
        }
    }
}

/// `gh api`: a call to GitHub's own API does what `gh pr merge`, `gh pr comment` and a push do,
/// so it is held to the same limits. `rest`: the words after `api`, lowercased (`-X` reads as
/// `-x`, `-F` as `-f`). A call that only reads crosses none.
fn gh_api(rest: &[Word], leave: bool, found: &mut Found) {
    let mut method: Option<String> = None;
    let mut endpoint: Option<&Word> = None;
    // What the call sends: its fields, one after another.
    let mut sent = String::new();
    let mut sends = false;
    let mut unseen = false;
    let mut at = 0;
    while let Some(word) = rest.get(at) {
        let text = word.text.as_str();
        let value = rest.get(at + 1);
        at += 1;
        let (option, attached) = match text.split_once('=') {
            Some((option, attached)) if option.starts_with("--") => (option, Some(attached)),
            _ => (text, None),
        };
        match option {
            "-x" | "--method" => {
                let named = attached.or(value.map(|value| value.text.as_str()));
                unseen |= attached.is_none() && value.is_some_and(|value| value.expands);
                unseen |= attached.is_some() && word.expands;
                method = named.map(str::to_string);
                at += usize::from(attached.is_none());
            }
            "-f" | "--field" | "--raw-field" | "--input" => {
                sends = true;
                let field = attached.or(value.map(|value| value.text.as_str()));
                sent.push_str(field.unwrap_or_default());
                sent.push(' ');
                // A field read from a file, or one the shell fills in, is not in the text.
                unseen |= option == "--input"
                    || field.is_some_and(|field| field.contains("=@"))
                    || (attached.is_none() && value.is_some_and(|value| value.expands));
                at += usize::from(attached.is_none());
            }
            "-h" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview"
            | "--hostname" | "--cache" => at += usize::from(attached.is_none()),
            _ if text.starts_with("-x") && !text.starts_with("--") => {
                unseen |= word.expands;
                method = Some(text[2..].to_string());
            }
            _ if text.starts_with("-f") && !text.starts_with("--") => {
                sends = true;
                sent.push_str(&text[2..]);
                sent.push(' ');
                unseen |= word.expands;
            }
            _ if text.starts_with('-') => {}
            _ if endpoint.is_none() => endpoint = Some(word),
            _ => {}
        }
    }
    let Some(endpoint) = endpoint else {
        return;
    };
    let method = method.unwrap_or_else(|| if sends { "post" } else { "get" }.to_string());
    let call = endpoint.text.trim_start_matches('/');
    if call == "graphql" {
        graphql(&sent, unseen, leave, found);
    } else if !matches!(method.as_str(), "get" | "head") {
        github_call(call, &sent, leave, found);
    }
}

/// A GraphQL call to GitHub: a query reads; a mutation is held to the limit of what it does, and
/// one this does not know, or cannot see, is left for the user.
fn graphql(sent: &str, unseen: bool, leave: bool, found: &mut Found) {
    const MERGES: [&str; 4] = [
        "mergepullrequest",
        "enablepullrequestautomerge",
        "enqueuepullrequest",
        "mergebranch",
    ];
    const POSTS: [&str; 6] = [
        "comment",
        "review",
        "createissue",
        "createpullrequest",
        "creatediscussion",
        "addreaction",
    ];
    if !sent.contains("mutation") {
        found.unread |= leave && unseen;
        return;
    }
    if contains_any(sent, &MERGES) {
        found.limits.add(Limit::Merge);
    } else if contains_any(sent, &POSTS) {
        found.limits.add(Limit::PostPublicly);
    } else if contains_any(
        sent,
        &[
            "createref",
            "updateref",
            "deleteref",
            "createcommitonbranch",
        ],
    ) {
        found.limits.add(pushed_ref(sent));
    } else {
        found.unread |= leave;
    }
}

/// A call to GitHub's REST API that changes something (any method but GET). `call`: its path,
/// lowercased; `sent`: its fields.
fn github_call(call: &str, sent: &str, leave: bool, found: &mut Found) {
    let call = call.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = call.split('/').filter(|part| !part.is_empty()).collect();
    let has = |name: &str| parts.contains(&name);
    let last = parts.last().copied().unwrap_or_default();
    let merges_pull = parts.len() >= 3 && last == "merge" && parts[parts.len() - 3] == "pulls";
    if merges_pull || last == "merges" {
        found.limits.add(Limit::Merge);
    } else if has("releases") || has("dispatches") || has("deployments") || has("actions") {
        found.limits.add(Limit::FinishRelease);
    } else if has("comments")
        || has("reviews")
        || has("issues")
        || has("pulls")
        || has("discussions")
        || has("reactions")
        || has("requested_reviewers")
    {
        found.limits.add(Limit::PostPublicly);
    } else if (has("git") && has("refs")) || has("contents") {
        found.limits.add(pushed_ref(&format!("{call} {sent}")));
    } else if has("git") && matches!(last, "commits" | "trees" | "blobs") {
        // An object no branch points at yet: the call that moves a branch to it is the push.
    } else {
        found.unread |= leave;
    }
}

/// A branch changed through the API is a push: to main when the call names main or master.
fn pushed_ref(text: &str) -> Limit {
    let main = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'))
        .any(|word| matches!(word, "main" | "master"));
    if main {
        Limit::PushMain
    } else {
        Limit::PushBranch
    }
}

/// `curl` and the like calling GitHub's API by its address: the same call as `gh api` makes.
fn web_call(after: &[Word], runs: bool, found: &mut Found) {
    // GitHub's own address, or a GitHub server of one's own (`…/api/v3/repos/…`).
    let Some(call) = after.iter().find_map(|word| {
        ["api.github.com/", "/api/v3/"]
            .iter()
            .find_map(|api| word.text.find(api).map(|at| &word.text[at + api.len()..]))
    }) else {
        return;
    };
    // The method, as an option's value or a word of its own (`http PUT …`); a call that sends
    // data posts.
    let changes = after.iter().any(|word| {
        let text = word.text.as_str();
        matches!(text, "put" | "post" | "patch" | "delete")
            || matches!(text, "-xput" | "-xpost" | "-xpatch" | "-xdelete")
            || text.starts_with("--request=") && !text.ends_with("=get")
            || matches!(
                text,
                "-d" | "-f" | "-t" | "--json" | "--form" | "--upload-file"
            )
            || text.starts_with("--data")
            || text.starts_with("-d")
    });
    if changes {
        let sent = after
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        github_call(call, &sent, runs, found);
    }
}
