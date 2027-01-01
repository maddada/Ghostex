//! What an approval asks that Autopilot must not do on its own: a hard limit the user has not
//! allowed, or what only a person does (a sign-in, an identity check, a payment).
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The limits were tests on the command's text (`git push`, `gh pr merge`), so a second space, a quoted word, a backslash and a new line, or an option between the words (`git -C dir push`) passed them, on every chat type, with every limit off (the security review of #924). A command is now read into its commands and words (autopilot_limit_words/reader.rs) and each limit is tested on the words: the program by its name wherever it stands in a command (after `sudo`, `env`, `xargs`, a path), its own options skipped, inside `&&`, `;` and `|` chains, `$(…)`, backticks, brackets, a shell's `-c` text and heredocs. The old text tests still run on the text as written, so whatever they declined is still declined; the limits known by one name (`release:`, `webhook`) and the sign-in words are tested on the words joined by one space as well. The text is also split a second time with its quotes dropped and nothing else understood, for a shell with other rules (PowerShell, cmd) and for what a comment hides. Every limit a command crosses counts, not only the first: `gh pr merge 5; git push origin main` with merging allowed still pushes to main. What cannot be read to its end, or names the git or gh command to run by a variable, an alias or a placeholder, is left for the user instead of approved; so is a command in which the shell may change an option of git, gh or a package tool, or split one of its values in two, before the word that says what they do (`git -$X origin main`, `git -C $X status`), and a push whose branch is a variable. A variable the same command line sets is put in first by the reader, so those wait only when the value is not in the text.
//! A call to GitHub's API is held to the limit of what it does (`gh api`, or `curl` to its address): merging a pull request, commenting, a release, moving a branch; a call that changes something else waits for the user, and one that reads crosses nothing.
//! A file or folder a command names after a `cd` is placed in that folder before it is judged, and a delete or a `find … -delete` is held to the protected places as a write is.
//! Where a word that decides what runs or what is written cannot be read with certainty, the command waits for the user: a program named by a variable; an option, a command word or an argument of git or gh that a variable may turn into something else; a git or gh word that is none of their own commands (an alias or an add-on the text does not show); a path the shell fills in where a file is written or deleted; a call to GitHub's API that is not surely a read; an `awk`, `sed` or `perl` script that runs a command or writes a file of its own; a link made and written through in one command line; `xargs` feeding any of these. Only what is read whole and crosses no limit is approved. What becomes of a command that is not read is the answer's rule (autopilot_answers.rs `verdict`, the user's decision of 2026-12-01): it is declined and the agent is told why (`Asked::why`, autopilot_limit_words/unread.rs) and how to write it instead. Where the comments of these files say such a command "waits", they mean it is never approved.
//! A reader cannot see what a script, another interpreter (`python -c`), or a variable or a folder an earlier command left behind will run; only a sandbox holds those.
//!
//! SEE-ALSO: server/src/server/autopilot_answers.rs (`classify`, `verdict`), server/src/server/autopilot_limit_words/reader.rs, server/src/server/autopilot_write_reach.rs (the two limits on file changes).

use super::staged::Staged;
use super::words::{known_word, named_program, ruled_word, word_limits};
use crate::autopilot::{GhCommands, HardLimits};
use crate::server::autopilot_command_phrases::asks;
use crate::server::autopilot_limit_words::{
    grammar, read_knowing, runs_its_own_code, same_shapes, trusted_place, Command, Cwd, Unread,
    Unreads, Word,
};
use crate::server::autopilot_write_reach::{
    allowed_as_written, base_name, changes_files, copies_trees, deletes_files, holds_protected,
    is_project_root, makes_link, named_paths, names_records_folder, names_windows_variable, reach,
    reach_strict, refresh_claude_folders, written_by, Reach,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Limit {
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
    /// A `gh` command that is hard to undo or touches access (github.rs `hard_to_undo`). Held
    /// by the user's "GitHub commands" choice, not by a switch ([`Limits::held_by`]).
    GhRisky,
    /// A `gh` command that changes a pull request, an issue, a gist, a run or a workflow
    /// (github.rs `changes_things`). Counts only under the choice's supervisor check.
    GhChange,
}

impl Limit {
    const ALL: [Limit; 10] = [
        Self::Merge,
        Self::FinishRelease,
        Self::PushMain,
        Self::PushBranch,
        Self::PostPublicly,
        Self::DeleteOutside,
        Self::WriteOutside,
        Self::WriteProtected,
        Self::GhRisky,
        Self::GhChange,
    ];

    /// Whether the user can allow it with a switch under Hard limits. A change to a protected
    /// file has none.
    pub(in crate::server) fn has_switch(self) -> bool {
        !matches!(self, Self::WriteProtected | Self::GhRisky | Self::GhChange)
    }

    /// Whether it is one the "GitHub commands" choice holds, which has no switch of its own.
    pub(in crate::server) fn is_gh_choice(self) -> bool {
        matches!(self, Self::GhRisky | Self::GhChange)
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
            // (One of these is among an approval's limits only while the choice holds it.)
            Self::WriteProtected | Self::GhRisky | Self::GhChange => false,
        }
    }

    pub(in crate::server) fn words(self) -> &'static str {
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
            Self::GhRisky => {
                "a GitHub command that is hard to undo or touches access (deleting, a repository's settings, secrets, variables, keys, signing out)"
            }
            Self::GhChange => {
                "a GitHub command that changes a pull request, an issue, a gist, a run or a workflow"
            }
        }
    }
}

/// The hard limits one approval crosses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::server) struct Limits(u16);

impl Limits {
    pub(super) fn add(&mut self, limit: Limit) {
        self.0 |= 1 << limit as u16;
    }

    pub(super) fn remove(&mut self, limit: Limit) {
        self.0 &= !(1 << limit as u16);
    }

    /// These limits as the user's "GitHub commands" choice makes them: a `gh` command the
    /// choice does not hold is no limit at all, so it is judged as it was before the choice
    /// existed. `held`: `None` where the choice does not count (any level but All but limits).
    pub(in crate::server) fn held_by(mut self, held: Option<GhCommands>) -> Self {
        let held = held.unwrap_or_default();
        if held == GhCommands::AllowAll {
            self.remove(Limit::GhRisky);
        }
        // (The supervisor checks every one of them: autopilot_answers.rs `verdict`.)
        if held != GhCommands::CheckSupervisor {
            self.remove(Limit::GhChange);
        }
        self
    }

    /// Just `limit`.
    pub(in crate::server) fn only(limit: Limit) -> Self {
        let mut limits = Self::default();
        limits.add(limit);
        limits
    }

    pub(in crate::server) fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The first of them the user has not allowed.
    pub(in crate::server) fn refused(self, allowed: &HardLimits) -> Option<Limit> {
        self.all_refused(allowed).next()
    }

    /// Every one of them the user has not allowed.
    pub(in crate::server) fn all_refused(
        self,
        allowed: &HardLimits,
    ) -> impl Iterator<Item = Limit> + '_ {
        Limit::ALL
            .into_iter()
            .filter(move |limit| self.0 & (1 << *limit as u16) != 0 && !limit.allowed(allowed))
    }
}

/// What one approval asks, as far as the limits go.
pub(in crate::server) struct Asked {
    /// A sign-in, an identity check or a payment.
    pub never: bool,
    pub limits: Limits,
    /// Its command could not be read to the end, or leaves open which command runs.
    pub unread: bool,
    /// Why not, for what the agent is told (empty when it was read).
    pub why: Unreads,
    /// A file change whose card names no path, so what it reaches cannot be told.
    pub no_path: bool,
    /// A shell command that writes outside the project: no safe step, and no limit either.
    pub writes_outside: bool,
}

#[derive(Default)]
pub(super) struct Found {
    pub(super) limits: Limits,
    pub(super) unread: bool,
    /// Why the command is not read for certain.
    pub(super) why: Unreads,
    /// The text sets one of git's own variables that decide which command a word runs
    /// (`GIT_CONFIG_PARAMETERS` can hold an alias), so no git command in it can be told.
    pub(super) git_env: bool,
    /// How many paths had their links followed. Each costs a look at the disk, so past
    /// [`MAX_FOLLOWED`] the rest are not judged and the command waits.
    pub(super) followed: usize,
    /// The work the rules have done on this approval's words, in characters looked at, and how
    /// much the text allows: past it the command is not read ([`Found::spend`]).
    pub(super) spent: usize,
    pub(super) allowed: usize,
}

/// How many paths of one approval have their links followed.
pub(super) const MAX_FOLLOWED: usize = 96;

impl Found {
    /// [`reach`], counted: past the cap nothing more is judged and the command waits.
    pub(super) fn reach(&mut self, path: &str, project_path: Option<&str>) -> Reach {
        self.reach_with(path, project_path, true)
    }

    /// [`Found::reach`] where an agent's records count as the settings folder they lie in
    /// (`reach_strict`), or (`records`) as records.
    pub(super) fn reach_with(
        &mut self,
        path: &str,
        project_path: Option<&str>,
        records: bool,
    ) -> Reach {
        self.followed += 1;
        if self.followed > MAX_FOLLOWED {
            self.wait(true, Unread::Long);
            return Reach::Inside;
        }
        if records {
            reach(path, project_path)
        } else {
            reach_strict(path, project_path)
        }
    }

    /// Counts `work` characters looked at by a rule. False once the text's allowance is used
    /// up: the command is then not read, and the rule stops.
    pub(super) fn spend(&mut self, work: usize) -> bool {
        self.spent = self.spent.saturating_add(work);
        if self.spent > self.allowed {
            self.wait(true, Unread::Long);
            return false;
        }
        true
    }

    /// The command is not read for certain when `when` holds, for this reason.
    pub(super) fn wait(&mut self, when: bool, why: Unread) {
        if when {
            self.unread = true;
            self.why.add(why);
        }
    }
}

/// What only a person does, as the text test looks for it.
const NEVER: [&str; 17] = [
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

/// Whether `text`, lowercased, holds one of these words. "Designing", "assigning" and "signing"
/// hold the letters of "signin" and are no sign-in.
pub(crate) fn names_person_step(text: &str) -> bool {
    NEVER.iter().any(|word| {
        if *word == "signin" {
            return text
                .match_indices(word)
                .any(|(at, _)| !text[at + word.len()..].starts_with('g'));
        }
        text.contains(word)
    })
}

/// Tools whose text is a file's path or a pattern to search for.
pub(super) const PATH_TOOLS: [&str; 5] = ["read", "glob", "grep", "ls", "notebookread"];

/// Whether a command line that writes a file and runs that file is declined.
const WRITTEN_FILES_ARE_NOT_RUN: bool = true;

/// Whether the sign-in, payment and posting words are also looked for anywhere in a shell
/// command's text, the way they were before a command was read into its words (see `asked`).
///
/// CDXC:Autopilot 2026-12-01 WHY: Reading a command into its words stopped a commit message that says "login", `git checkout` and `rg payment src` from being declined as a sign-in or a payment. Each security review since then found a way to put such a command where the readers took it for text, which the old search of the whole text would have declined whatever the readers made of it. With this on, a command is declined whenever either way declines it, so nothing the old search declined is approved. It is off because it brings those false declines back (1.3% of the commands in this computer's transcripts, `git checkout` most of all), which is the user's to weigh.
///
/// CDXC:Autopilot 2026-12-01 DECISION: User (Q323): "Leave it off".
const MAIN_TEXT_CHECKS_ARE_A_FLOOR: bool = false;

/// Tools whose text is a path, a pattern, an address, a call's fields or prose, never a shell
/// command: Pi's web tools (acp/driver_pi/transport.rs), a sub-agent's task and its output (Grok's
/// variants, acp/driver_grok/protocol.rs) and Codex's request for more access
/// (acp/driver_codex/), whose text is its reason. Reading prose as a command line declined it
/// as unreadable (GitHub #1560).
pub(super) const NOT_SHELL: [&str; 19] = [
    "web_fetch",
    "web_search",
    "task",
    "task output",
    "permissions",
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
pub(in crate::server) fn asked(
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
    // A tool call's fields arrive as JSON, which is no command; one field alone may be.
    let connector_call = super::connector::is_connector_or_mcp(tool);
    let fields = connector_call && tool != "connector" && text.trim_start().starts_with('{');
    let shell = !NOT_SHELL.contains(&tool) && !fields && !changes_files(tool);
    let limit_raw = super::connector::strip_free_text(tool, text);
    // A tool whose text is a path, a pattern or an edit is not read as a command line: the
    // limits its text names are found by the text tests below.
    let mut reading = if NOT_SHELL.contains(&tool) || changes_files(tool) {
        Default::default()
    } else {
        read_knowing(limit_raw.as_ref(), known_word, ruled_word)
    };
    // What the text holds that the grammar Autopilot reads does not (as written, before it is
    // lowercased). Only a shell command is held to it: an edit's card is no command line.
    let gate = if shell {
        grammar(text)
    } else {
        Default::default()
    };
    let mut found = Found {
        allowed: 128 * text.len() + 16384,
        ..Found::default()
    };
    // What a file change reaches (autopilot_write_reach.rs): the paths an edit's card names,
    // and the files a shell command that runs writes. Claude's config folders as they are now.
    refresh_claude_folders();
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
            // More files than Autopilot follows the links of: the rest would go unjudged.
            Some(paths) if paths.len() > MAX_FOLLOWED => no_path = true,
            Some(paths) => {
                for path in &paths {
                    match found.reach(path, project_path) {
                        Reach::Inside => {}
                        Reach::Outside => found.limits.add(outside),
                        Reach::Protected => found.limits.add(Limit::WriteProtected),
                    }
                }
            }
            None => no_path = true,
        }
    }
    let nothing_read = reading.commands.is_empty() && text.chars().any(|c| !c.is_whitespace());
    let asked_by_words = asks(&reading.commands);
    let mut writes_outside = false;
    // Whether the command line makes a link, and how many files it writes besides.
    let mut links = false;
    let mut written = 0;
    // What it runs and what it writes: a file that is both was only text when it was judged
    // (staged.rs).
    let mut staged = Staged::default();
    for command in reading.commands.iter().filter(|command| !command.quoted) {
        let linker = makes_link(command);
        links |= linker;
        staged.runs(command);
        let mut writes = written_by(command);
        // An option of a file program that is not one the reader knows: what it writes cannot
        // be told.
        found.wait(writes.unsure, Unread::Option);
        found.wait(writes.contents, Unread::Path);
        // `rsync --delete` removes what its source does not hold from where it copies to.
        let removes = command.words.get(command.program).is_some_and(|word| {
            named_program(word) == "rsync"
                && command.words[command.program + 1..]
                    .iter()
                    .any(|word| word.text.starts_with("--del"))
        });
        let copied = std::mem::take(&mut writes.copied);
        let endings = std::mem::take(&mut writes.endings);
        let link_targets = std::mem::take(&mut writes.link_targets);
        let unpacks = writes.unpacks;
        let parents = writes.parents;
        // A link, or what is unpacked or copied as a folder, may lead anywhere: an agent's
        // records are no exception for it.
        let strict = linker || unpacks || copies_trees(command);
        for file in writes.files {
            written += usize::from(!linker);
            // A path the shell fills in (a Windows variable too), or a relative one after a
            // `cd` to a folder the text does not name, may lie anywhere.
            let places = match command.cwd.place(file.path) {
                Some(places) if !file.open && !names_windows_variable(file.path) => places,
                _ => {
                    found.wait(true, Unread::Path);
                    continue;
                }
            };
            for place in places {
                // (An empty folder made holds nothing to run.)
                if !command
                    .words
                    .get(command.program)
                    .is_some_and(|program| named_program(program) == "mkdir")
                {
                    staged.writes(&place);
                }
                let mut reach = found.reach_with(&place, project_path, !strict);
                // A file copied into one of an agent's records folders lands inside it by its own
                // name (judged below): the folder itself does not change.
                let landed = copied
                    .iter()
                    .map(|source| base_name(source.text.trim_end_matches('/')))
                    .find(|name| !name.is_empty());
                if let Some(name) = landed.filter(|_| {
                    reach == Reach::Protected && !strict && names_records_folder(&place)
                }) {
                    reach = found.reach(&format!("{place}/{name}"), project_path);
                }
                match reach {
                    // An archive unpacked into the project's own top folder: what it holds
                    // lands beside `.git` and the agents' settings by names not shown. One
                    // unpacked or copied into a folder that holds protected places (a Home
                    // thread's project is the home folder) may land in them.
                    Reach::Inside => {
                        found.wait(
                            unpacks && is_project_root(&place, project_path),
                            Unread::Path,
                        );
                        found.wait(
                            (unpacks || (strict && !copied.is_empty()))
                                && holds_protected(&place, project_path),
                            Unread::Path,
                        );
                    }
                    Reach::Outside => {
                        writes_outside = true;
                        if removes {
                            found.limits.add(Limit::DeleteOutside);
                        }
                        // A folder that holds protected places: what lands in it by a name
                        // the command line does not show may be one of them.
                        found.wait(holds_protected(&place, project_path), Unread::Path);
                    }
                    Reach::Protected => found.limits.add(Limit::WriteProtected),
                }
                // The copy `sed -i.bak` keeps of it.
                for ending in &endings {
                    if found.reach(&format!("{place}{ending}"), project_path) == Reach::Protected {
                        found.limits.add(Limit::WriteProtected);
                    }
                }
                // When it is a folder, each thing copied or saved there keeps its own name. A
                // folder's own contents (`dir/`, `dir/.`) and what a wildcard matches land
                // there under names the command line does not show.
                for source in &copied {
                    let name = if parents {
                        source.text.trim_start_matches('/')
                    } else {
                        base_name(source.text.trim_end_matches('/'))
                    };
                    staged.writes(&format!("{place}/{name}"));
                    if source.open() || name.is_empty() {
                        found.wait(true, Unread::Path);
                    } else if found.reach_with(&format!("{place}/{name}"), project_path, !strict)
                        == Reach::Protected
                        || endings.iter().any(|ending| {
                            found.reach(&format!("{place}/{name}{ending}"), project_path)
                                == Reach::Protected
                        })
                    {
                        found.limits.add(Limit::WriteProtected);
                    } else {
                        // A folder copied as it is: what it holds lands below its name.
                        found.wait(
                            strict && holds_protected(&format!("{place}/{name}"), project_path),
                            Unread::Path,
                        );
                    }
                }
            }
        }
        // A relative link target names a file from the folder the link is made in.
        for (target, folders) in &link_targets {
            for folder in folders {
                let path = if folder == "." {
                    target.text.clone()
                } else {
                    format!("{folder}/{}", target.text)
                };
                let places = match command.cwd.place(&path) {
                    Some(places) if !target.open() => places,
                    _ => {
                        found.wait(true, Unread::Path);
                        continue;
                    }
                };
                for place in places {
                    if found.reach(&place, project_path) == Reach::Protected {
                        found.limits.add(Limit::WriteProtected);
                    }
                }
            }
        }
    }
    for command in &mut reading.commands {
        for word in &mut command.words {
            word.raw = word.text.clone();
            word.text.make_ascii_lowercase();
        }
    }
    let raw_text = text;
    let limit_text = limit_raw.to_ascii_lowercase();
    let limit_text = limit_text.as_str();
    // The same text with its quotes dropped and nothing else understood: what a shell with
    // other rules (PowerShell, cmd) may make of it, and what a comment or an open quote hides
    // from the reader. Backslashes dropped, and kept for a Windows path.
    let loose = [loose(limit_text, false), loose(limit_text, true)];
    // A Windows path, whose backslashes the reader above took for escapes.
    for command in &loose[1] {
        let windows = written_by(command)
            .files
            .into_iter()
            .filter(|file| file.path.contains('\\'));
        for file in windows {
            // A Windows variable (`%APPDATA%\x`) may name any folder.
            found.wait(names_windows_variable(file.path), Unread::Path);
            if found.reach(file.path, project_path) == Reach::Protected {
                found.limits.add(Limit::WriteProtected);
            }
        }
    }
    let limit_all = format!("{tool} {limit_text}");
    // The sign-in, payment and posting words. A shell command is judged by its words
    // (autopilot_command_phrases.rs); a tool whose text is a path or a pattern names none; an
    // MCP or connector call's free-text JSON arguments are not searched for NEVER words, POSTS
    // or shell/git/GitHub hard-limit phrases (CDXC:Autopilot 2026-12-05 DECISION in
    // connector.rs: "fix auto pilot blocking u from sending pls i think its wrong"); any other
    // tool's name and text are searched as they always were.
    let shell_tool = tool.is_empty() || matches!(tool, "bash" | "shell" | "exec");
    let names_files = PATH_TOOLS.contains(&tool) || changes_files(tool);
    let floor = MAIN_TEXT_CHECKS_ARE_A_FLOOR && shell_tool;
    let searched = (!shell_tool && !names_files) || floor;
    let mut never = false;
    let mut named = |all: &str, limits: &mut Limits| {
        named_limits(all, limits);
        if searched {
            if !connector_call {
                never |= names_person_step(all);
            }
            if contains_any(all, &POSTS) {
                limits.add(Limit::PostPublicly);
            }
        }
    };
    named(&limit_all, &mut found.limits);
    written_limits(&limit_all, limit_text, project, &mut found.limits);
    // The words joined by one space, for what a second space, a quote or a new line split.
    // No space before the first word: the text as written was just tested with one, and a
    // command read out of a quoted word may come first here.
    for words in [plain(&reading.commands), plain(&loose[0]), plain(&loose[1])] {
        named(&format!("{tool};{words}"), &mut found.limits);
    }
    if connector_call {
        never = super::connector::asks_never(tool, raw_text);
    }
    if shell_tool {
        never = (floor && never) || asked_by_words.person;
        if asked_by_words.posts {
            found.limits.add(Limit::PostPublicly);
        }
    }
    found.git_env = sets_git_variable(limit_text);
    for command in reading.commands.iter().chain(loose.iter().flatten()) {
        word_limits(command, project, project_path, &mut found);
    }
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
    // A link made in the same command line leads where the reader cannot follow yet: what is
    // written or deleted after it may go through it.
    if links && (written > 0 || deletes) {
        found.wait(true, Unread::Link);
    }
    // A file written and a file run in the same command line: what is run may be what was
    // just written, which was text when it was judged (`echo '…' > f && bash f`).
    if WRITTEN_FILES_ARE_NOT_RUN && staged.found() {
        found.wait(true, Unread::Staged);
    }
    // CDXC:Autopilot 2026-11-30 DECISION: user (Q291, "Keep approving them"): Autopilot keeps approving the file changes Claude itself flags, outside the project and to protected files, as it did before file changes were judged by what they reach. So a request a Native Claude chat's host marks as flagged for its place (acp/claude_flagged.rs; only a Native chat's host can say so) is not held to the two limits on file changes, with or without their switch. A removal Claude flagged as dangerous keeps its own rule.
    if claude_flagged_place {
        found.limits.remove(Limit::WriteOutside);
        found.limits.remove(Limit::WriteProtected);
    }
    // The grammar gate: a command line that holds anything outside the small grammar read in
    // full is never approved, whatever the reader made of it; and a heredoc is text for a
    // program that only reads text, never a script for a shell or an interpreter.
    if shell {
        if let Some(outside) = gate.outside {
            found.wait(true, outside.unread());
        } else {
            // The two readers split the text into the same commands, or neither is believed.
            found.wait(!same_shapes(&gate.shapes, &reading.shapes), Unread::Other);
        }
        for fed in gate.fed.iter().chain(&reading.fed) {
            let name = crate::server::autopilot_limit_words::program(fed);
            // CDXC:Autopilot 2026-12-01 DECISION: User (Q319, "Give some back?"): "script heredoc".
            let takes = reads_text(name) || runs_its_own_code(name);
            found.wait(!(takes && trusted_place(fed)), Unread::Heredoc);
        }
    }
    // Text that holds something and gave no command to judge was not read.
    let unread = shell && (!reading.whole || found.unread || nothing_read);
    let mut why = Unreads::default();
    if unread {
        why.join(reading.why);
        why.join(found.why);
        if why.is_empty() {
            why.add(Unread::Other);
        }
    }
    Asked {
        never,
        limits: found.limits,
        unread,
        why,
        no_path: no_path && !claude_flagged_place,
        writes_outside: writes_outside && !claude_flagged_place,
    }
}

pub(super) fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// Every command's words, joined by one space. Commands are joined without one, so a word that
/// starts a command inside a quoted pattern (`"a|login_shell"`) does not read as a word after a
/// space.
pub(super) fn plain(commands: &[Command]) -> String {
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
pub(super) fn loose(text: &str, keep_backslashes: bool) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut word = String::new();
    let mut chars = text.chars().peekable();
    let end_word = |word: &mut String, words: &mut Vec<Word>| {
        if !word.is_empty() {
            let expands = word.contains(['$', '*', '?', '[', '{']);
            let text = std::mem::take(word);
            words.push(Word {
                raw: text.clone(),
                text,
                expands,
                splits: expands,
                unknown: expands,
                starts_open: expands,
                ..Word::default()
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
                        writes: redirected(&words),
                        words: std::mem::take(&mut words),
                        input: Vec::new(),
                        quoted: true,
                        cwd: Cwd::default(),
                        program: 0,
                        sure: true,
                        fed: false,
                        inner: false,
                        reads_input: false,
                        holds_runner: false,
                    });
                }
            }
            other => word.push(other),
        }
    }
    end_word(&mut word, &mut words);
    if !words.is_empty() {
        commands.push(Command {
            writes: redirected(&words),
            words,
            input: Vec::new(),
            quoted: true,
            cwd: Cwd::default(),
            program: 0,
            sure: true,
            fed: false,
            inner: false,
            reads_input: false,
            holds_runner: false,
        });
    }
    commands
}

/// The files [`loose`]'s words send output to: the word after a `>` (`>>`, `2>`, `>|`, cmd's and
/// PowerShell's alike), or the rest of the word it starts, but not a copy to another output
/// (`2>&1`).
fn redirected(words: &[Word]) -> Vec<Word> {
    let mut targets = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let Some(sign) = word.text.find('>') else {
            continue;
        };
        let rest = word.text[sign + 1..].trim_start_matches(['>', '|']);
        let target = if rest.is_empty() {
            words.get(at + 1).cloned()
        } else {
            Some(Word {
                text: rest.to_string(),
                raw: rest.to_string(),
                ..word.clone()
            })
        };
        targets.extend(target.filter(|target| !target.text.starts_with('&')));
    }
    targets
}

/// The limits a text names by one name wherever it stands: an API call, a script, a service.
pub(super) fn named_limits(all: &str, limits: &mut Limits) {
    if contains_any(all, &["merge_pull_request", "mergepullrequest"]) {
        limits.add(Limit::Merge);
    }
    if contains_any(all, &["release:", "release_workflow"]) {
        limits.add(Limit::FinishRelease);
    }
}

/// Where a public post goes, or the call that makes one, as the text test looks for it.
pub(in crate::server) const POSTS: [&str; 13] = [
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
pub(super) fn written_limits(all: &str, text: &str, project: Option<&str>, limits: &mut Limits) {
    if contains_any(all, &["gh pr merge", "git merge --ff"]) {
        limits.add(Limit::Merge);
    }
    if releases_as_written(all)
        || contains_any(
            all,
            &[
                "npm publish",
                "cargo publish",
                "bun publish",
                "pnpm publish",
                "gh workflow run",
                "eas update",
            ],
        )
    {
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

/// Whether the text as written holds a `gh release` that is not plainly `gh release list` or
/// `gh release view` (the next word exactly that, then a space, a separator or the end), the
/// text test of the release limit (github.rs reads the same by words).
fn releases_as_written(all: &str) -> bool {
    all.match_indices("gh release").any(|(at, found)| {
        let rest = &all[at + found.len()..];
        let looks = ["list", "view"].iter().any(|command| {
            rest.strip_prefix(' ')
                .and_then(|rest| rest.strip_prefix(command))
                .is_some_and(|after| {
                    after.is_empty() || after.starts_with([' ', '\t', '\n', ';', '|', '&', ')'])
                })
        });
        !looks
    })
}

/// Programs that delete what they are given.
pub(super) const DELETES: [&str; 9] = [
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
pub(super) fn outside_as_written(word: &str, project: Option<&str>) -> bool {
    // In one of the user's Allowed folders (server/src/autopilot/allowed_folders.rs).
    if allowed_as_written(word) {
        return false;
    }
    let word = word.replace('\\', "/");
    if word.starts_with('~')
        || word.starts_with("$home")
        || word.starts_with("$env:userprofile")
        || word.split('/').any(|part| part == "..")
        // (As it was before: any word that starts with two dots, an ellipsis among them.)
        || (MAIN_TEXT_CHECKS_ARE_A_FLOOR && word.starts_with(".."))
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

/// Whether the text (lowercased) sets one of git's own variables other than the few that
/// change nothing git runs or writes: `GIT_CONFIG_*` can hold an alias, `GIT_DIR` and
/// `GIT_WORK_TREE` move what it works on, `GIT_TEMPLATE_DIR` copies hooks in, `GIT_TRACE`
/// names a file, `GIT_SSH_COMMAND` a program.
fn sets_git_variable(text: &str) -> bool {
    const PLAIN: [&str; 10] = [
        "git_terminal_prompt",
        "git_optional_locks",
        "git_author_name",
        "git_author_email",
        "git_author_date",
        "git_committer_name",
        "git_committer_email",
        "git_committer_date",
        "git_merge_autoedit",
        "git_lfs_skip_smudge",
    ];
    // A pager or an editor that is nothing but `cat`, `true` or `:`.
    const QUIET: [&str; 8] = [
        "git_pager=cat ",
        "git_pager= ",
        "git_editor=true ",
        "git_editor=: ",
        "git_sequence_editor=true ",
        "git_sequence_editor=: ",
        "git_pager=cat;",
        "git_editor=true;",
    ];
    let bytes = text.as_bytes();
    text.match_indices("git_").any(|(at, _)| {
        // The start of a name, not the middle of one.
        if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
            return false;
        }
        let name: String = text[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let rest = &text[at + name.len()..];
        if !rest.starts_with('=') && !rest.starts_with("+=") {
            return false;
        }
        !PLAIN.contains(&name.as_str()) && !QUIET.iter().any(|quiet| text[at..].starts_with(quiet))
    })
}

/// Programs a heredoc may be handed to: they read it as text and run none of it.
fn reads_text(name: &str) -> bool {
    super::words::READERS.contains(&name)
        || matches!(
            name,
            "tee" | "git" | "gh" | "ghostex" | "sort" | "uniq" | "sed" | "awk" | "curl" | "xargs"
        )
}

/// A path a delete command is given that lies outside the project: the home folder, a path with
/// a parent folder in it (`/tmp/../etc`), or an absolute path that is not the project, the
/// temporary folder or under one of them (`<project>-old` is not). `switches` reads `/s` or `/q`
/// as a cmd switch.
pub(in crate::server) fn outside(word: &str, project: Option<&str>, switches: bool) -> bool {
    // In one of the user's Allowed folders as written; where its links lead is judged by
    // `reach` (server/src/autopilot/allowed_folders.rs).
    if allowed_as_written(word) {
        return false;
    }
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
