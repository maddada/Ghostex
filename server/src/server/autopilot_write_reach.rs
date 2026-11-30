//! Where a file change that an approval asks for lands: inside the project, outside it, or in a
//! protected place. Autopilot approves the first, the second only with its hard limit's switch
//! on, and never the third.
//!
//! CDXC:Autopilot 2026-11-30 DECISION:
//! User (Q292, "Add a switch"): a switch for "file changes outside the project" with the same shape as the six other hard limits, off until turned on, and none for protected files. User (Q293, "Keep approving"): shell commands that write outside the project stay approved on All but limits and do not count as the limit.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! Autopilot counted Write, Edit, MultiEdit and NotebookEdit as safe whatever the path, so on Safe steps and on All but limits it approved a write outside the project, to `~/.bashrc` and to the project's `.git/config` (the security review of #924, round 2, finding 4), though Safe steps promises edits inside the project and Claude itself marks those requests as outside or sensitive. A file change is now judged by what it reaches, not by its tool: every path the card names, and the same path with its links followed, must stay in the project or the temporary folder, and outside the protected places (what a shell or git runs later by itself, keys and logins, the computer's own settings, an agent's or an editor's own settings, Ghostex's own). The links are followed wherever the path lies, so one outside the project that leads to a protected file is that file, and a path is folded before its name is read, so a `..` cannot make a settings file look like an agent's records. A tool that deletes or moves the file it names is judged the same way, the delete by the delete limit. A card that names no path cannot be judged and waits for the user. A shell command is held to the protected places too, by the files its redirects write and the ones a file command is given (`>> ~/.bashrc`, `tee`, `cp hook .git/hooks/`, `sed -i`, `curl -o`, an archive unpacked there), each placed in the folder its command runs in, since Safe steps lists `cp`, `mv`, `mkdir` and `touch`; a shell write elsewhere outside the project is no safe step but stays allowed on All but limits, where builds, caches and scratch files land outside the project all the time and a script's writes cannot be seen anyway.
//! A request Claude itself flagged in a Native Claude chat is not held to any of this (user decision Q291, autopilot_hard_limits.rs `asked`): what is left is the other agents' edits, a Claude chat in a terminal (whose card carries no flag), and what Claude did not flag (a folder the user added to the chat, a protected name Claude's own check does not know).
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits.rs (`asked`, the two write limits), server/src/acp/claude_flagged.rs (what Claude itself flags), server/src/acp/approval.rs (`resolve_path_with_symlinks`).

use std::path::Path;

use serde_json::Value;

use super::autopilot_hard_limits::outside;
use super::autopilot_limit_words::{program, Command, Word};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    Inside,
    Outside,
    Protected,
}

/// Folders a change to which runs code later, hands out a login, or changes what an agent or an
/// editor may do: git's own files (hooks, config), keys, and settings.
const PROTECTED_FOLDERS: [&str; 11] = [
    ".git",
    ".ssh",
    ".gnupg",
    ".aws",
    ".claude",
    ".codex",
    ".gemini",
    ".cursor",
    ".opencode",
    ".vscode",
    ".idea",
];

/// Folders of the same kinds known by more than one name in a row: a shell's, git's and gh's
/// settings under `.config`, what the desktop starts at sign-in, and Ghostex's own settings
/// (Autopilot's switches among them).
const PROTECTED_PLACES: [&[&str]; 10] = [
    &[".config", "fish"],
    &[".config", "gh"],
    &[".config", "git"],
    &[".config", "systemd"],
    &[".config", "autostart"],
    &["library", "launchagents"],
    &["library", "launchdaemons"],
    &[".local", "state", "ghostex"],
    &["application support", "ghostex"],
    &["appdata", "roaming", "ghostex"],
];

/// Folders protected in the home folder only, where they hold a login, settings for every
/// project, or the scripts Ghostex runs for an agent; inside a project the same names hold build
/// settings and drawings like any other file.
const HOME_FOLDERS: [&str; 5] = [".cargo", ".docker", ".kube", ".ghostex", ".ghostexterm"];

/// Files of the same kinds, by name wherever they lie: shell startup files, git's and package
/// tools' own settings and logins, an agent's tool list.
const PROTECTED_FILES: [&str; 20] = [
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    ".zlogin",
    ".zlogout",
    ".profile",
    "config.fish",
    ".gitconfig",
    ".gitmodules",
    ".netrc",
    ".npmrc",
    ".pypirc",
    "authorized_keys",
    ".mcp.json",
    ".claude.json",
    "autopilot.json",
];

/// What an agent keeps in its own folder that is no setting: its chats' records and notes
/// (`~/.claude/projects/…/memory`), plans and to-do lists.
const AGENT_RECORDS: [&[&str]; 7] = [
    &[".claude", "projects"],
    &[".claude", "plans"],
    &[".claude", "todos"],
    &[".codex", "sessions"],
    &[".codex", "memories"],
    &[".gemini", "antigravity-cli", "brain"],
    &[".gemini", "antigravity-cli", "conversations"],
];

/// Whether a path, lowercased with `/` between its parts, lies in a protected place. Its `.` and
/// `..` parts are folded first, and a path that holds a `..` gets no exception for an agent's
/// records: `.claude/projects/../settings.json` is a settings file.
pub(super) fn protected(path: &str) -> bool {
    let climbs = path.split('/').any(|part| part == "..");
    placed(&folded(path), true) || (climbs && placed(path, false))
}

fn placed(path: &str, records: bool) -> bool {
    // The computer's own settings: the startup files of every shell, who may do what.
    if path.starts_with("/etc/") || path.starts_with("/private/etc/") {
        return true;
    }
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let home = home_relative(path).is_some_and(|rest| {
        let first = rest
            .split('/')
            .find(|part| !part.is_empty() && *part != ".");
        first.is_some_and(|first| HOME_FOLDERS.contains(&first))
    });
    home || (0..parts.len()).any(|at| {
        let part = parts[at];
        let next = parts.get(at + 1).copied();
        let is_records = records
            && AGENT_RECORDS
                .iter()
                .any(|kept| parts[at..].starts_with(kept));
        (PROTECTED_FOLDERS.contains(&part) && !is_records)
            || (next.is_none() && PROTECTED_FILES.contains(&part))
            || PROTECTED_PLACES
                .iter()
                .any(|place| parts[at..].starts_with(place))
    })
}

/// `path` without its `.` parts, each `..` taking the folder before it with it. A `..` with
/// nothing named before it stays.
fn folded(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|last| {
                !matches!(*last, "" | ".." | "~") && !last.starts_with(['$', '%'])
            }) =>
            {
                parts.pop();
            }
            // The slash that starts an absolute path is kept; a doubled one is not.
            "" if !parts.is_empty() => {}
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The ways a path names the home folder, lowercased: by `~`, by a variable, or written out.
fn home_relative(path: &str) -> Option<&str> {
    const NAMED: [&str; 5] = ["~", "$home", "${home}", "%userprofile%", "$env:userprofile"];
    let under = |home: &str| {
        path.strip_prefix(home)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let written_out = home().map(|home| normal(&home));
    NAMED.into_iter().find_map(under).or_else(|| {
        written_out
            .as_deref()
            .filter(|home| !home.is_empty())
            .and_then(under)
    })
}

fn home() -> Option<String> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|home| home.trim_end_matches(['/', '\\']).to_string())
        .filter(|home| !home.is_empty())
}

/// `path` as written, with the home folder written out where it names it by `~` or `$HOME`.
fn at_home(path: &str) -> String {
    let home = home();
    for named in ["~", "$HOME", "${HOME}"] {
        let rest = path
            .strip_prefix(named)
            .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
        if let (Some(rest), Some(home)) = (rest, home.as_deref()) {
            return format!("{home}{rest}");
        }
    }
    path.to_string()
}

fn normal(path: &str) -> String {
    let path = path.trim().to_ascii_lowercase().replace('\\', "/");
    path.strip_prefix("file://").unwrap_or(&path).to_string()
}

/// What a write to `path` reaches. The path is judged as written, then with its links followed
/// wherever it lies (a link inside the project may point anywhere, and one outside it at a
/// protected file); one that cannot be followed is not known to stay inside.
pub(super) fn reach(path: &str, project_path: Option<&str>) -> Reach {
    let written = normal(path);
    let project = project_path
        .map(|project| normal(project).trim_end_matches('/').to_string())
        .filter(|project| !project.is_empty());
    if protected(&written) {
        return Reach::Protected;
    }
    let project_path = project_path.filter(|_| project.is_some());
    // Followed from the project; with no project, only a path that names its own start.
    let named = at_home(path.trim());
    let real = match project_path {
        Some(folder) => {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new(folder))
        }
        None if Path::new(&named).is_absolute() => {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new("/"))
        }
        None => None,
    };
    let real = real.map(|real| normal(&real.to_string_lossy()));
    if real.as_deref().is_some_and(protected) {
        return Reach::Protected;
    }
    if outside(&written, project.as_deref(), false) {
        return Reach::Outside;
    }
    let Some(project_path) = project_path else {
        return Reach::Inside;
    };
    let Some(real) = real else {
        return Reach::Outside;
    };
    let followed = |root: &str| {
        std::fs::canonicalize(root)
            .ok()
            .map(|root| normal(&root.to_string_lossy()))
    };
    let roots = [
        project,
        followed(project_path),
        Some("/tmp".to_string()),
        followed("/tmp"),
    ];
    let inside = roots.iter().flatten().any(|root| {
        real == *root
            || real
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    });
    if inside {
        Reach::Inside
    } else {
        Reach::Outside
    }
}

/// Whether a tool, by the name agents give it (lowercased), changes a file: Edit, Write,
/// MultiEdit, NotebookEdit, Create file, `write_file`, `apply_patch`, `str_replace_editor`, and
/// the ones that move or delete one (`move_file`, `rename`, Delete).
pub(super) fn changes_files(tool: &str) -> bool {
    const NAMED: [&str; 6] = ["edit", "write", "patch", "create", "replace", "update"];
    files_tool(tool)
        && (NAMED.iter().any(|name| tool.contains(name))
            || file_verb(tool, &["move", "rename", "mv"])
            || deletes_files(tool))
}

/// Whether a tool deletes the file its card names (Cursor's Delete, `delete_file`, `remove`).
pub(super) fn deletes_files(tool: &str) -> bool {
    files_tool(tool) && file_verb(tool, &["delete", "remove", "rm", "unlink"])
}

/// A tool named by one of `verbs` alone, or by it and what it acts on (`delete_file`,
/// `RemoveFolder`); `CronDelete` deletes no file.
fn file_verb(tool: &str, verbs: &[&str]) -> bool {
    const THINGS: [&str; 4] = ["file", "path", "dir", "folder"];
    verbs.iter().any(|verb| {
        tool == *verb || (tool.contains(verb) && THINGS.iter().any(|thing| tool.contains(thing)))
    })
}

/// A to-do list, a plan, a connector's call and an MCP tool's are not files.
fn files_tool(tool: &str) -> bool {
    !(tool.starts_with("mcp")
        || tool == "connector"
        || tool.contains("todo")
        || tool.contains("plan"))
}

/// The paths a file change's card names: one a line, or the path fields of its JSON. `None` when
/// it names none, or holds a line that is no path.
pub(super) fn named_paths(text: &str) -> Option<Vec<String>> {
    let text = text.trim();
    if text.starts_with('{') || text.starts_with('[') {
        let mut paths = Vec::new();
        path_fields(&serde_json::from_str(text).ok()?, false, &mut paths);
        return (!paths.is_empty()).then_some(paths);
    }
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let path = |line: &&str| {
        line.starts_with(['/', '~', '.', '$', '%'])
            || line.as_bytes().get(1) == Some(&b':')
            || !line.contains(char::is_whitespace)
    };
    (!lines.is_empty() && lines.iter().all(path))
        .then(|| lines.into_iter().map(str::to_string).collect())
}

fn path_fields(value: &Value, named: bool, paths: &mut Vec<String>) {
    match value {
        Value::String(path) if named && !path.trim().is_empty() => paths.push(path.clone()),
        Value::Array(items) => items
            .iter()
            .for_each(|item| path_fields(item, named, paths)),
        Value::Object(fields) => {
            for (name, value) in fields {
                let name = name.to_ascii_lowercase();
                let named = name.ends_with("path")
                    || name.ends_with("file")
                    || name.ends_with("filename")
                    || matches!(
                        name.as_str(),
                        "uri" | "target" | "destination" | "dest" | "source"
                    );
                path_fields(value, named, paths);
            }
        }
        _ => {}
    }
}

/// Programs that write the files they are given.
const WRITERS: [&str; 34] = [
    "tee",
    "cp",
    "mv",
    "install",
    "ln",
    "rsync",
    "scp",
    "touch",
    "mkdir",
    "chmod",
    "chown",
    "chgrp",
    "truncate",
    "dd",
    "sed",
    "perl",
    "patch",
    "curl",
    "wget",
    "sponge",
    "ed",
    "ex",
    "tar",
    "bsdtar",
    "unzip",
    // PowerShell's.
    "set-content",
    "add-content",
    "out-file",
    "new-item",
    "copy-item",
    "move-item",
    "rename-item",
    "xcopy",
    "robocopy",
];

/// curl's and wget's options that name a file they write, and the letter each goes by.
const DOWNLOAD_FILES: [&str; 12] = [
    "--output",
    "--output-dir",
    "--dump-header",
    "--cookie-jar",
    "--trace",
    "--trace-ascii",
    "--stderr",
    "--output-document",
    "--directory-prefix",
    "--output-file",
    "--append-output",
    "--libcurl",
];

/// The files one shell command writes, as far as its words say: what its redirects name, and
/// what a file command is given (the last word of a copy and the folder after its `-t`, every
/// word of `tee` or `mv`, `dd`'s `of=`, every file `sed -i` or `perl -pi` edits, where `curl -o`
/// saves). Streams such as `/dev/null` are no files. Each is as written: the command's folder
/// ([`Command::cwd`]) says where a relative one lies.
pub(super) fn written_by(command: &Command) -> Vec<&str> {
    let words = &command.words;
    let mut files: Vec<&str> = command
        .writes
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    for (index, word) in words.iter().enumerate() {
        let name = program(&word.text).to_ascii_lowercase();
        if !WRITERS.contains(&name.as_str()) {
            continue;
        }
        let after = &words[index + 1..];
        let option = |text: &str| text.starts_with('-') && text.len() > 1;
        let given = || {
            after
                .iter()
                .map(|word| word.text.as_str())
                .filter(|text| !option(text))
        };
        // A short option with its value attached (`-t.git/hooks`, `-ofile`).
        match name.as_str() {
            "dd" => files.extend(given().filter_map(|text| text.strip_prefix("of="))),
            "sed" | "perl" => files.extend(edited_in_place(&name, after)),
            "curl" | "wget" => {
                let letters: &[char] = if name == "curl" {
                    &['o', 'D', 'c']
                } else {
                    &['O', 'P', 'o', 'a']
                };
                // wget saves where it runs unless told where; curl with `-O` does.
                let mut here = name == "wget";
                for (at, word) in after.iter().enumerate() {
                    let text = word.text.as_str();
                    let value = after.get(at + 1).map(|value| value.text.as_str());
                    if let Some((option, value)) = text.split_once('=') {
                        files.extend(Some(value).filter(|_| DOWNLOAD_FILES.contains(&option)));
                    } else if DOWNLOAD_FILES.contains(&text) {
                        files.extend(value);
                    } else if let Some(cluster) =
                        text.strip_prefix('-').filter(|rest| !rest.starts_with('-'))
                    {
                        // `-o file`, `-sSLo file`, `-ofile`.
                        match cluster.char_indices().find(|(_, c)| letters.contains(c)) {
                            Some((found, c)) if found + c.len_utf8() == cluster.len() => {
                                files.extend(value);
                            }
                            Some((found, c)) => files.push(&cluster[found + c.len_utf8()..]),
                            None => {}
                        }
                        here |= name == "curl" && (cluster.contains('O') || cluster.contains('J'));
                    }
                    here |= text == "--remote-name" || text == "--remote-name-all";
                }
                if here {
                    files.push(".");
                }
            }
            "tar" | "bsdtar" | "unzip" => {
                // What an archive holds is written where it is unpacked: the folder after
                // `-C` or `-d`, or the one it runs in.
                let unpacks = name == "unzip"
                    || after.first().is_some_and(|first| {
                        !first.text.starts_with("--") && first.text.contains('x')
                    })
                    || after.iter().any(|word| {
                        matches!(word.text.as_str(), "--extract" | "--get")
                            || (word.text.starts_with('-')
                                && !word.text.starts_with("--")
                                && word.text.contains('x'))
                    });
                let mut folders = 0;
                for (at, word) in after.iter().enumerate() {
                    let text = word.text.as_str();
                    let value = after.get(at + 1).map(|value| value.text.as_str());
                    let folder = match text {
                        "-C" | "--directory" | "-d" => value,
                        _ => text.strip_prefix("--directory="),
                    };
                    folders += usize::from(folder.is_some());
                    files.extend(folder.filter(|_| unpacks));
                }
                if unpacks && folders == 0 {
                    files.push(".");
                }
            }
            "cp" | "install" | "ln" | "rsync" | "scp" | "mv" => {
                if name == "mv" {
                    files.extend(given());
                } else {
                    files.extend(given().last());
                }
                // `cp -t folder file`: the folder comes first.
                for (at, word) in after.iter().enumerate() {
                    let text = word.text.as_str();
                    if text == "-t" || text == "--target-directory" {
                        files.extend(after.get(at + 1).map(|folder| folder.text.as_str()));
                    }
                    files.extend(text.strip_prefix("--target-directory="));
                    files.extend(attached(text, 't'));
                }
            }
            _ => files.extend(given()),
        }
    }
    files.retain(|file| !file.is_empty() && !file.to_ascii_lowercase().starts_with("/dev/"));
    files
}

/// A short option with its value attached (`-t.git/hooks`).
fn attached(text: &str, letter: char) -> Option<&str> {
    text.strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
        .and_then(|rest| rest.strip_prefix(letter))
        .filter(|value| !value.is_empty())
}

/// The files `sed` or `perl` edits in place: with `-i` (alone or among other letters, `-pi`,
/// `-i.bak`), every word that is no option, no script (`-e`'s, or the first word without one)
/// and not empty (`sed -i ''`).
fn edited_in_place<'a>(name: &str, after: &'a [Word]) -> Vec<&'a str> {
    let short = |text: &'a str| text.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
    let in_place = after.iter().any(|word| {
        let text = word.text.as_str();
        text.starts_with("--in-place")
            || short(text).is_some_and(|letters| {
                // Up to what an option with a value takes: `-e's/i/x/'` holds no `-i`.
                let letters = letters.split(['e', 'f', 'E']).next().unwrap_or_default();
                letters.contains('i') || (name == "sed" && letters.contains('I'))
            })
    });
    if !in_place {
        return Vec::new();
    }
    let mut files = Vec::new();
    let mut script_given = false;
    let mut value_next = false;
    for word in after {
        let text = word.text.as_str();
        if std::mem::take(&mut value_next) {
            continue;
        }
        if text.starts_with('-') && text.len() > 1 {
            let takes_script = matches!(text, "-e" | "-f" | "--expression" | "--file")
                || short(text).is_some_and(|letters| letters.ends_with(['e', 'f']));
            script_given |= takes_script || short(text).is_some_and(|l| l.contains('e'));
            script_given |= text.starts_with("--expression=") || text.starts_with("--file=");
            value_next = takes_script;
        } else if !text.is_empty() {
            files.push(text);
        }
    }
    // Without `-e`, the first word is the script.
    if !script_given && !files.is_empty() {
        files.remove(0);
    }
    files
}
