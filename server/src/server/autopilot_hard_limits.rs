//! What an approval asks that Autopilot must not do on its own: a hard limit the user has not
//! allowed, or what only a person does (a sign-in, an identity check, a payment).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The limits were tests on the command's text (`git push`, `gh pr merge`), so a second space, a quoted word, a backslash and a new line, or an option between the words (`git -C dir push`) passed them, on every chat type, with every limit off (the security review of #924). A command is now read into its commands and words (autopilot_limit_words.rs) and each limit is tested on the words: the program by its name wherever it stands in a command (after `sudo`, `env`, `xargs`, a path), its own options skipped, inside `&&`, `;` and `|` chains, `$(…)`, backticks, brackets, a shell's `-c` text and heredocs. The old text tests still run on the text as written, so whatever they declined is still declined; the limits known by one name (`release:`, `webhook`) and the sign-in words are tested on the words joined by one space as well. The text is also split a second time with its quotes dropped and nothing else understood, for a shell with other rules (PowerShell, cmd) and for what a comment hides. Every limit a command crosses counts, not only the first: `gh pr merge 5; git push origin main` with merging allowed still pushes to main. What cannot be read to its end, or names the git or gh command to run by a variable, an alias or a placeholder, is left for the user instead of approved.
//! A reader cannot see what a script, another interpreter (`python -c`), a variable set earlier or text decoded at run time will run; only a sandbox holds those.
//!
//! SEE-ALSO: server/src/server/autopilot_answers.rs (`classify`, `verdict`), server/src/server/autopilot_limit_words.rs, server/src/server/autopilot_write_reach.rs (the two limits on file changes).

use super::autopilot_command_phrases::asks;
use super::autopilot_limit_words::{program, read, Command, Word};
use super::autopilot_write_reach::{
    changes_files, named_paths, protected, reach, written_by, Reach,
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
        match named_paths(text) {
            Some(paths) => {
                for path in &paths {
                    match reach(path, project_path) {
                        Reach::Inside => {}
                        Reach::Outside => found.limits.add(Limit::WriteOutside),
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
            match reach(file, project_path) {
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
        || word.starts_with("${home}")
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

/// Words that may stand before a command's program: the program can still be the next word.
pub(super) const LEADS: [&str; 25] = [
    "sudo", "doas", "env", "command", "exec", "builtin", "nohup", "time", "nice", "ionice",
    "timeout", "stdbuf", "xargs", "eval", "then", "do", "else", "elif", "if", "while", "until",
    "!", "{", "&&", "||",
];

pub(super) fn leads(word: &Word) -> bool {
    let text = word.text.as_str();
    text.contains('=')
        || text.starts_with('-')
        || LEADS.contains(&text)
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

/// The limits one command's words cross. A program is known by its name wherever it stands, so
/// whatever runs it (`sudo`, `env`, `xargs`, a path) changes nothing.
fn word_limits(command: &Command, project: Option<&str>, found: &mut Found) {
    let words = &command.words;
    for (index, word) in words.iter().enumerate() {
        let after = &words[index + 1..];
        let name = named_program(word);
        // A program named by a variable or a substitution may be any of them.
        let any = word.expands && !command.quoted && words[..index].iter().all(leads);
        if name == "git" {
            git(words, index, false, command.quoted, found);
        } else if let Some(command) = name.strip_prefix("git-") {
            // git's own programs, run by their path (`git-push`).
            git_command(command, after, found);
        } else if name == "gh" {
            gh(words, index, false, command.quoted, found);
        } else if any {
            git(words, index, true, command.quoted, found);
            gh(words, index, true, command.quoted, found);
        }
        match name {
            "npm" | "pnpm" | "bun" | "cargo" | "yarn" => {
                let names = named(after);
                found.unread |= !command.quoted && names.is_empty() && fed(&words[..index]).0;
                if candidates(&names, 0).any(|at| names[at].word.text == "publish") {
                    found.limits.add(Limit::FinishRelease);
                }
            }
            "eas" => {
                let names = named(after);
                if candidates(&names, 0).any(|at| names[at].word.text == "update") {
                    found.limits.add(Limit::FinishRelease);
                }
            }
            "find" => {
                let deletes = after.iter().enumerate().any(|(at, word)| {
                    word.text == "-delete"
                        || (matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")
                            && after
                                .get(at + 1)
                                .is_some_and(|run| DELETES.contains(&program(&run.text))))
                });
                let mut places = after
                    .iter()
                    .take_while(|word| !word.text.starts_with(['-', '(', '!']));
                if deletes && places.any(|word| outside(&word.text, project, false)) {
                    found.limits.add(Limit::DeleteOutside);
                }
            }
            name if DELETES.contains(&name) => {
                let switches = !matches!(name, "rm" | "unlink" | "shred" | "trash");
                if after
                    .iter()
                    .any(|word| outside(&word.text, project, switches))
                {
                    found.limits.add(Limit::DeleteOutside);
                }
                // A stale git lock is the one file in a protected place agents delete.
                let protects = |text: &str| {
                    let text = text.replace('\\', "/");
                    protected(&text) && !(text.contains(".git/") && text.ends_with(".lock"))
                };
                if !command.quoted && after.iter().any(|word| protects(&word.text)) {
                    found.limits.add(Limit::WriteProtected);
                }
            }
            _ => {}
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

/// A setting that makes git run another command than the one written.
fn renames_git_command(setting: &str) -> bool {
    setting.starts_with("alias.") || setting.starts_with("help.autocorrect")
}

/// git at `words[index]` (`any`: a program that may be git): its own options are skipped to find
/// the command it runs.
fn git(words: &[Word], index: usize, any: bool, quoted: bool, found: &mut Found) {
    // Only a command that runs, with git written out, is left for the user when it can't be told.
    let leave = !any && !quoted;
    let mut renamed = words[..index]
        .iter()
        .any(|word| word.text.starts_with("git_config"));
    let mut at = index + 1;
    while let Some(word) = words.get(at).filter(|word| word.text.starts_with('-')) {
        let valued = GIT_VALUED.contains(&word.text.as_str());
        let value = if valued {
            words.get(at + 1).map(|value| value.text.as_str())
        } else {
            word.text.split_once('=').map(|(_, value)| value)
        };
        renamed |= value.is_some_and(renames_git_command);
        at += if valued { 2 } else { 1 };
    }
    let (fed, placed) = fed(&words[..index]);
    let Some(command) = words.get(at) else {
        found.unread |= leave && fed;
        return;
    };
    if command.expands || command.text.contains("{}") || command.text.starts_with(":::") || placed {
        found.unread |= leave;
        return;
    }
    found.unread |= leave && renamed;
    let rest = &words[at + 1..];
    if command.text == "config" {
        found.unread |= leave && rest.iter().any(|word| renames_git_command(&word.text));
    }
    git_command(&command.text, rest, found);
}

/// The limit a git command crosses, by its name and the words after it.
fn git_command(command: &str, rest: &[Word], found: &mut Found) {
    match command {
        "push" | "send-pack" => found.limits.add(push(rest)),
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
    let names = named(&words[index + 1..]);
    // `… | xargs gh pr`: the rest of its command comes from somewhere else.
    let (fed, placed) = fed(&words[..index]);
    found.unread |= leave && (placed || (fed && names.len() < 2));
    for group_at in candidates(&names, 0) {
        let group = names[group_at].word;
        if group.expands {
            found.unread |= leave;
            continue;
        }
        if group.text == "release" && !any {
            found.limits.add(Limit::FinishRelease);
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
