//! Where a file change that an approval asks for lands: inside the project, outside it, or in a
//! protected place. Autopilot approves the first, the second only with its hard limit's switch
//! on, and never the third.
//!
//! CDXC:Autopilot 2026-11-30 DECISION:
//! User (Q292, "Add a switch"): a switch for "file changes outside the project" with the same shape as the six other hard limits, off until turned on, and none for protected files. User (Q293, "Keep approving"): shell commands that write outside the project stay approved on All but limits and do not count as the limit.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! Autopilot counted Write, Edit, MultiEdit and NotebookEdit as safe whatever the path, so on Safe steps and on All but limits it approved a write outside the project, to `~/.bashrc` and to the project's `.git/config` (the security review of #924, round 2, finding 4), though Safe steps promises edits inside the project and Claude itself marks those requests as outside or sensitive. A file change is now judged by what it reaches, not by its tool: every path the card names, and the same path with its links followed, must stay in the project or the temporary folder, and outside the protected places (what a shell or git runs later by itself, keys and logins, the computer's own settings, an agent's or an editor's own settings, Ghostex's own). The links are followed wherever the path lies, so one outside the project that leads to a protected file is that file, and a path is folded before its name is read, so a `..` cannot make a settings file look like an agent's records. A tool that deletes or moves the file it names is judged the same way, the delete by the delete limit. A card that names no path cannot be judged and waits for the user. A shell command is held to the protected places too, by the files its redirects write and the ones a file command is given (`>> ~/.bashrc`, `tee`, `cp hook .git/hooks/`, `sed -i`, `curl -o`, an archive unpacked there), each placed in the folder its command runs in, since Safe steps lists `cp`, `mv`, `mkdir` and `touch`; a shell write elsewhere outside the project is no safe step but stays allowed on All but limits, where builds, caches and scratch files land outside the project all the time and a script's writes cannot be seen anyway.
//! A request Claude itself flagged in a Native Claude chat is not held to any of this (user decision Q291, autopilot_hard_limits/asked.rs `asked`): what is left is the other agents' edits, a Claude chat in a terminal (whose card carries no flag), and what Claude did not flag (a folder the user added to the chat, a protected name Claude's own check does not know).
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits/asked.rs (`asked`, the two write limits), server/src/acp/claude_flagged.rs (what Claude itself flags), server/src/acp/approval/path_resolving.rs (`resolve_path_with_symlinks`).

use std::path::Path;

use serde_json::Value;

use super::autopilot_hard_limits::outside;
use super::autopilot_limit_words::{program, word_options, Command, Read, Word};

mod claude_folders;
mod links;
mod windows;
use claude_folders::{above_claude_config, in_claude_config};
pub(super) use claude_folders::{note_claude_config_folder, refresh_claude_folders};
pub(super) use links::copies_trees;
use links::link_targets;
pub(super) use windows::names_windows_variable;
use windows::{git_bash_drive, windows_plain};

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
const PROTECTED_PLACES: [&[&str]; 14] = [
    &[".config", "fish"],
    &[".config", "gh"],
    &[".config", "git"],
    &[".config", "systemd"],
    &[".config", "autostart"],
    &["library", "launchagents"],
    &["library", "launchdaemons"],
    &[".local", "state", "ghostex"],
    &[".local", "share", "ghostex"],
    &[".config", "ghostex"],
    &[".cache", "ghostex"],
    &["application support", "ghostex"],
    &["appdata", "roaming", "ghostex"],
    &["appdata", "local", "ghostex"],
];

/// The folders programs are installed in, with what the package tools keep beside them.
const PROGRAM_ROOTS: [&str; 8] = [
    "/bin",
    "/sbin",
    "/usr",
    "/opt/homebrew",
    "/opt/local",
    "/snap",
    "/run/current-system",
    "/opt/ghostex",
];

/// Whether a path lies in one of them. Protected against a write the rules see; to a program
/// they do not know it is one more file to read (`node shot.mjs --chrome /usr/bin/chromium`).
pub(super) fn holds_programs(path: &str) -> bool {
    let path = normal(path);
    !path.split('/').any(|part| part == "..") && in_program_roots(&path)
}

fn in_program_roots(path: &str) -> bool {
    PROGRAM_ROOTS.iter().any(|root| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Folders protected in the home folder only, where they hold a login, settings for every
/// project, or the scripts Ghostex runs for an agent; inside a project the same names hold build
/// settings and drawings like any other file.
///
/// CDXC:Autopilot 2026-12-01 DECISION:
/// User (Q307, "Protect .cargo, .docker and .kube inside projects too?"): "Home only". `.cargo`, `.docker` and `.kube` are protected in the home folder and nowhere else: an agent may edit a project's own `.cargo/config.toml`, `.docker/` or `.kube/` like any other project file. Do not move these names to the list that is protected wherever it lies.
const HOME_FOLDERS: [&str; 5] = [".cargo", ".docker", ".kube", ".ghostex", ".ghostexterm"];

/// Files of the same kinds, by name wherever they lie: shell startup files, git's and package
/// tools' own settings and logins, an agent's tool list.
const PROTECTED_FILES: [&str; 21] = [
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
    "autopilot.json.bak",
];

/// What an agent keeps in its own folder that is no setting: its chats' records and notes
/// (`~/.claude/projects/…/memory`), plans and to-do lists.
const AGENT_RECORDS: [&[&str]; 8] = [
    &[".claude", "projects"],
    &[".claude", "plans"],
    &[".claude", "todos"],
    &[".codex", "sessions"],
    &[".codex", "memories"],
    &[".gemini", "antigravity-cli", "brain"],
    &[".gemini", "antigravity-cli", "conversations"],
    // Where agents put the pictures they take for the user.
    &[".local", "share", "ghostex", "i"],
];

/// Whether a path, lowercased with `/` between its parts, lies in a protected place. Its `.` and
/// `..` parts are folded first, and a path that holds a `..` gets no exception for an agent's
/// records: `.claude/projects/../settings.json` is a settings file.
pub(super) fn protected(path: &str) -> bool {
    protected_with(path, true)
}

/// [`protected`], with an agent's records counted as records or (`records` false) as the
/// settings folder they lie in: a link made there, or files unpacked or copied there by names
/// the command line does not show, may lead anywhere.
fn protected_with(path: &str, records: bool) -> bool {
    let climbs = path.split('/').any(|part| part == "..");
    placed(&folded(path), records) || (climbs && placed(path, false))
}

fn placed(path: &str, records: bool) -> bool {
    // The computer's own settings: the startup files of every shell, who may do what.
    // The folder itself too: an archive unpacked into it, a file copied there.
    let etc = |root: &str| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    if etc("/etc") || etc("/private/etc") {
        return true;
    }
    // Where the system and the package tools keep their programs: a program found there is
    // believed to be the one its name says (names.rs `trusted_place`).
    if in_program_roots(path) {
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
        // What is inside the records folder; the folder itself is its settings folder's.
        let is_records = records
            && AGENT_RECORDS
                .iter()
                .any(|kept| parts.len() - at > kept.len() && parts[at..].starts_with(kept));
        !is_records
            && (PROTECTED_FOLDERS.contains(&part)
                || PROTECTED_PLACES
                    .iter()
                    .any(|place| parts[at..].starts_with(place)))
            || (next.is_none() && PROTECTED_FILES.contains(&part))
    }) || in_claude_config(path, records)
}

/// Whether a path, as written, names one of an agent's records folders itself
/// (`~/.claude/plans`), which is protected while what is inside it is not: a file copied there
/// lands inside it by its own name.
pub(super) fn names_records_folder(path: &str) -> bool {
    let path = folded(&normal(path));
    let path = path.trim_end_matches('/');
    let last = path.rsplit('/').next().unwrap_or_default();
    AGENT_RECORDS.iter().any(|kept| kept.last() == Some(&last))
        && protected(path)
        && !protected(&format!("{path}/{last}"))
}

/// [`protected`] for a path as written: any case, either slash.
pub(super) fn names_protected(path: &str) -> bool {
    protected(&normal(path))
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

/// The ways a path names the home folder, lowercased: by `~`, by a variable (however it is
/// cut or given a default, `${HOME%/}`), or written out.
fn home_relative(path: &str) -> Option<&str> {
    const NAMED: [&str; 4] = ["~", "$home", "%userprofile%", "$env:userprofile"];
    let under = |home: &str| {
        path.strip_prefix(home)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let braced = path
        .strip_prefix("${home")
        .and_then(|rest| rest.split_once('}'))
        .map(|(_, rest)| rest)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'));
    let written_out = home().map(|home| normal(&home));
    NAMED.into_iter().find_map(under).or(braced).or_else(|| {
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

/// `path` as written, with the home folder written out where it names it by `~` or `$HOME`, or
/// as Windows does by USERPROFILE (`%USERPROFILE%`, `$env:USERPROFILE`, in any case).
fn at_home(path: &str) -> String {
    let home = home();
    let starts = |named: &str| {
        path.get(..named.len())
            .filter(|head| head.eq_ignore_ascii_case(named))
            .map(|_| &path[named.len()..])
            .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']))
    };
    for named in ["~", "$HOME", "${HOME}"] {
        let rest = path
            .strip_prefix(named)
            .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
        if let (Some(rest), Some(home)) = (rest, home.as_deref()) {
            return format!("{home}{rest}");
        }
    }
    let profile = std::env::var("USERPROFILE")
        .ok()
        .map(|profile| profile.trim_end_matches(['/', '\\']).to_string())
        .filter(|profile| !profile.is_empty())
        .or(home);
    for named in ["%USERPROFILE%", "$env:USERPROFILE"] {
        if let (Some(rest), Some(profile)) = (starts(named), profile.as_deref()) {
            return format!("{profile}{rest}");
        }
    }
    path.to_string()
}

fn normal(path: &str) -> String {
    let path = path.trim().to_ascii_lowercase().replace('\\', "/");
    let path = path.strip_prefix("file://").unwrap_or(&path);
    if cfg!(windows) {
        windows_plain(path)
    } else {
        path.to_string()
    }
}

/// What a write to `path` reaches. The path is judged as written, then with its links followed
/// wherever it lies (a link inside the project may point anywhere, and one outside it at a
/// protected file); one that cannot be followed is not known to stay inside.
pub(super) fn reach(path: &str, project_path: Option<&str>) -> Reach {
    reach_with(path, project_path, true)
}

/// [`reach`] for a link made there, or files unpacked or copied there by names the command line
/// does not show: an agent's records count as the settings folder they lie in
/// ([`protected_with`]).
pub(super) fn reach_strict(path: &str, project_path: Option<&str>) -> Reach {
    reach_with(path, project_path, false)
}

fn reach_with(path: &str, project_path: Option<&str>, records: bool) -> Reach {
    let protected = |path: &str| protected_with(path, records);
    let written = normal(path);
    let project = project_path
        .map(|project| normal(project).trim_end_matches('/').to_string())
        .filter(|project| !project.is_empty());
    if protected(&written) {
        return Reach::Protected;
    }
    let project_path = project_path.filter(|_| project.is_some());
    // Followed from the project; with no project, only a path that names its own start.
    let trimmed = path.trim();
    let plain = match trimmed.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case("file://") => &trimmed[7..],
        _ => trimmed,
    };
    let named = at_home(plain);
    let real = match project_path {
        Some(folder) => {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new(folder))
        }
        None if Path::new(&named).is_absolute() => {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new("/"))
        }
        // Without a project there is no folder to place a relative path in.
        None => return Reach::Outside,
    };
    let real = real.map(|real| normal(&real.to_string_lossy()));
    if real.as_deref().is_some_and(protected) {
        return Reach::Protected;
    }
    // Git Bash's `/c/x` is `C:\x`, which Windows itself reads as `\c\x` on the current drive:
    // both are followed.
    let drive = cfg!(windows)
        .then(|| git_bash_drive(&named))
        .flatten()
        .and_then(|drive| {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&drive), Path::new("/"))
        });
    if drive.is_some_and(|drive| protected(&normal(&drive.to_string_lossy()))) {
        return Reach::Protected;
    }
    // In one of the user's Allowed folders, as written and with its links followed
    // (server/src/autopilot/allowed_folders.rs).
    if allowed_as_written(&named) {
        return match &real {
            Some(real) if in_allowed_folder_followed(real) => Reach::Inside,
            _ => Reach::Outside,
        };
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

/// Whether `path`, as written (any case, either slash, the home folder by `~`, `$HOME` or
/// USERPROFILE), lies in one of the user's Allowed folders: an absolute path with no `..`, the
/// folder itself or under it. Its links are not followed here ([`reach`] follows them).
pub(in crate::server) fn allowed_as_written(path: &str) -> bool {
    let folders = crate::autopilot::allowed_folders_now();
    if folders.is_empty() {
        return false;
    }
    let written = normal(path);
    if written.split('/').any(|part| part == "..") {
        return false;
    }
    let written = match (home_relative(&written), home()) {
        (Some(rest), Some(home)) => format!("{}{rest}", normal(&home)),
        (Some(_), None) => return false,
        (None, _) => written,
    };
    let written = folded(&written);
    let absolute = written.starts_with('/')
        || written.as_bytes().get(1) == Some(&b':') && written.as_bytes().get(2) == Some(&b'/');
    absolute
        && folders
            .iter()
            .any(|folder| lies_in(&written, &normal(folder)))
}

/// Whether a path with its links followed (lowercased, `/` between its parts) lies in one of the
/// Allowed folders, each also with its own links followed.
fn in_allowed_folder_followed(real: &str) -> bool {
    crate::autopilot::allowed_folders_now()
        .iter()
        .any(|folder| {
            let followed = std::fs::canonicalize(folder)
                .ok()
                .map(|folder| normal(&folder.to_string_lossy()));
            lies_in(real, &normal(folder)) || followed.is_some_and(|folder| lies_in(real, &folder))
        })
}

/// Whether `path` is `folder` or under it; both lowercased with `/` between their parts.
fn lies_in(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    !folder.is_empty()
        && (path == folder
            || path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/')))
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
                        "uri"
                            | "target"
                            | "destination"
                            | "dest"
                            | "source"
                            | "src"
                            | "dst"
                            | "from"
                            | "to"
                    );
                path_fields(value, named, paths);
            }
        }
        _ => {}
    }
}

/// Whether a program, by its name lowercased, is one whose written files [`written_by`] reads
/// off its words.
pub(super) fn writes_files(name: &str) -> bool {
    spec(name).is_some()
        || matches!(
            name,
            "tar" | "bsdtar" | "dd" | "sed" | "perl" | "curl" | "wget" | "patch" | "ed" | "ex"
        )
        || POWERSHELL.contains(&name)
}

/// PowerShell's file commands. Their options are not listed: every word they are given is
/// taken as a file they write.
const POWERSHELL: [&str; 8] = [
    "set-content",
    "add-content",
    "out-file",
    "new-item",
    "copy-item",
    "move-item",
    "rename-item",
    "robocopy",
];

/// A file a shell command writes, as its words say.
pub(super) struct Written<'a> {
    pub path: &'a str,
    /// The shell fills in part of it, so where it lies is not known.
    pub open: bool,
}

impl<'a> Written<'a> {
    fn of(word: &'a Word) -> Self {
        Written {
            path: word.text.as_str(),
            open: word.open(),
        }
    }
}

/// What one shell command writes.
#[derive(Default)]
pub(super) struct Writes<'a> {
    pub files: Vec<Written<'a>>,
    /// What is copied or saved under each of `files` when that is a folder (`cp a b dir`, the
    /// address `wget` saves): its base name is the file written there.
    pub copied: Vec<&'a Word>,
    /// GNU `cp --parents`: each of `copied` lands under the folder by its whole path, not its
    /// base name.
    pub parents: bool,
    /// One of its options is not one the reader knows for that program, or the program writes
    /// files its words do not name (`patch`): what it writes cannot be told.
    pub unsure: bool,
    /// What `sed -i.bak` or `perl -pi.bak` adds to the name of each file it edits, for the
    /// copy it keeps: that copy is a file written too.
    pub endings: Vec<&'a str>,
    /// A copy is given a folder's own contents (`dir/`, `dir/.`): what lands in the target has
    /// names the command line does not show.
    pub contents: bool,
    /// It unpacks an archive: the files it writes have names the command line does not show.
    pub unpacks: bool,
    /// `ln`'s relative targets, each with the folders its link may be made in: the target is
    /// named from there, not from where the command runs.
    pub link_targets: Vec<(&'a Word, Vec<String>)>,
}

/// Which of a program's plain words it writes.
#[derive(Clone, Copy, PartialEq)]
enum Operands {
    All,
    Last,
    Second,
    None,
}

/// A file program's own options: the letters that stand alone, the letters that take a value,
/// which of those values is a file or a folder it writes, the same for its long options, and
/// which of its plain words it writes.
struct Spec {
    flags: &'static str,
    valued: &'static str,
    written: &'static str,
    long_flags: &'static [&'static str],
    long_valued: &'static [&'static str],
    long_written: &'static [&'static str],
    operands: Operands,
}

fn spec(name: &str) -> Option<Spec> {
    let spec = |flags,
                valued,
                written,
                long_flags: &'static [&'static str],
                long_valued: &'static [&'static str],
                long_written: &'static [&'static str],
                operands| {
        Some(Spec {
            flags,
            valued,
            written,
            long_flags,
            long_valued,
            long_written,
            operands,
        })
    };
    match name {
        "tee" => spec(
            "ai",
            "",
            "",
            &["--append", "--ignore-interrupts"],
            &[],
            &[],
            Operands::All,
        ),
        "sponge" => spec("a", "", "", &[], &[], &[], Operands::All),
        "cp" => spec(
            "abdfHiLlnPpRrsTuvx",
            "tS",
            "t",
            &[
                "--archive",
                "--force",
                "--interactive",
                "--link",
                "--dereference",
                "--no-clobber",
                "--no-dereference",
                "--recursive",
                "--symbolic-link",
                "--update",
                "--verbose",
                "--no-target-directory",
                "--parents",
                "--one-file-system",
                "--preserve",
                "--reflink",
                "--backup",
            ],
            &[
                "--target-directory",
                "--suffix",
                "--preserve",
                "--no-preserve",
                "--reflink",
                "--backup",
                "--sparse",
                "--update",
            ],
            &["--target-directory"],
            Operands::Last,
        ),
        "mv" => spec(
            "bfinuvT",
            "tS",
            "t",
            &[
                "--force",
                "--interactive",
                "--no-clobber",
                "--update",
                "--verbose",
                "--no-target-directory",
                "--backup",
            ],
            &["--target-directory", "--suffix", "--backup", "--update"],
            &["--target-directory"],
            Operands::All,
        ),
        "install" => spec(
            "bCcDdpsv",
            "mogSt",
            "t",
            &[
                "--directory",
                "--verbose",
                "--preserve-timestamps",
                "--strip",
                "--compare",
            ],
            &[
                "--mode",
                "--owner",
                "--group",
                "--suffix",
                "--target-directory",
            ],
            &["--target-directory"],
            Operands::All,
        ),
        "ln" => spec(
            "bdFfiLnPrsTv",
            "tS",
            "t",
            &[
                "--symbolic",
                "--force",
                "--no-dereference",
                "--verbose",
                "--relative",
                "--logical",
                "--physical",
                "--interactive",
                "--no-target-directory",
                "--backup",
            ],
            &["--target-directory", "--suffix", "--backup"],
            &["--target-directory"],
            Operands::All,
        ),
        "touch" => spec(
            "acfhm",
            "dtr",
            "",
            &["--no-create", "--no-dereference"],
            &["--date", "--reference", "--time"],
            &[],
            Operands::All,
        ),
        "mkdir" => spec(
            "pv",
            "m",
            "",
            &["--parents", "--verbose"],
            &["--mode"],
            &[],
            Operands::All,
        ),
        // A mode may start with `-` (`chmod -x file`).
        "chmod" => spec(
            "RvcfhHLPrwxXstugo",
            "",
            "",
            &[
                "--recursive",
                "--verbose",
                "--changes",
                "--silent",
                "--quiet",
                "--preserve-root",
            ],
            &["--reference"],
            &[],
            Operands::All,
        ),
        "chown" | "chgrp" => spec(
            "RvcfhHLP",
            "",
            "",
            &[
                "--recursive",
                "--verbose",
                "--changes",
                "--silent",
                "--quiet",
                "--no-dereference",
                "--dereference",
                "--preserve-root",
            ],
            &["--reference", "--from"],
            &[],
            Operands::All,
        ),
        "truncate" => spec(
            "co",
            "sr",
            "",
            &["--no-create", "--io-blocks"],
            &["--size", "--reference"],
            &[],
            Operands::All,
        ),
        "sort" => spec(
            "bdfgiMhnRrVcCmsuz",
            "okStT",
            "o",
            &[
                "--ignore-leading-blanks",
                "--dictionary-order",
                "--ignore-case",
                "--general-numeric-sort",
                "--ignore-nonprinting",
                "--month-sort",
                "--human-numeric-sort",
                "--numeric-sort",
                "--random-sort",
                "--reverse",
                "--version-sort",
                "--check",
                "--merge",
                "--stable",
                "--unique",
                "--zero-terminated",
            ],
            &[
                "--output",
                "--key",
                "--field-separator",
                "--buffer-size",
                "--parallel",
                "--sort",
            ],
            &["--output"],
            Operands::None,
        ),
        "uniq" => spec(
            "cdDiuz",
            "fsw",
            "",
            &[
                "--count",
                "--repeated",
                "--unique",
                "--ignore-case",
                "--zero-terminated",
            ],
            &["--skip-fields", "--skip-chars", "--check-chars"],
            &[],
            Operands::Second,
        ),
        "rsync" => spec(
            "avzrhnPqutpoglLHcxEAXWS",
            "",
            "",
            &[
                "--archive",
                "--verbose",
                "--compress",
                "--recursive",
                "--human-readable",
                "--dry-run",
                "--progress",
                "--quiet",
                "--update",
                "--checksum",
                "--delete",
                "--delete-after",
                "--delete-excluded",
                "--stats",
                "--mkpath",
                "--links",
                "--times",
                "--perms",
            ],
            &[
                "--exclude",
                "--include",
                "--chmod",
                "--info",
                "--out-format",
            ],
            &[],
            Operands::Last,
        ),
        "scp" => spec("rpqvC346BO", "PiFlcJ", "", &[], &[], &[], Operands::Last),
        "unzip" => spec("onqjlLtuvfaCX", "dxP", "d", &[], &[], &[], Operands::None),
        _ => None,
    }
}

/// Whether a folder holds protected places without being one: the home folder and the folders
/// above it, the root, and the folders between the home folder and a protected place
/// (`~/.config`, `~/.local/state`). What is unpacked or copied into one by a name the command
/// line does not show may be any of them. The folder is judged as written, placed in the project
/// when it is relative, and with its links followed.
pub(super) fn holds_protected(path: &str, project_path: Option<&str>) -> bool {
    let named = at_home(path.trim());
    let project = project_path
        .map(str::trim)
        .filter(|folder| !folder.is_empty());
    let relative = !Path::new(&named).is_absolute()
        && !named.starts_with(['/', '\\', '~', '$', '%'])
        && named.as_bytes().get(1) != Some(&b':');
    let placed = project
        .filter(|_| relative)
        .map(|folder| format!("{}/{named}", folder.trim_end_matches(['/', '\\'])));
    let real = match project {
        Some(folder) => {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new(folder))
        }
        None if !relative => {
            crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new("/"))
        }
        None => None,
    }
    .map(|real| real.to_string_lossy().into_owned());
    holds_as_named(&named)
        || placed.as_deref().is_some_and(holds_as_named)
        || real.as_deref().is_some_and(holds_as_named)
}

fn holds_as_named(path: &str) -> bool {
    let path = folded(&normal(&at_home(path.trim())));
    let path = path.trim_end_matches('/');
    if path.is_empty() || path == "/private" || path == "~" {
        return true;
    }
    if above_claude_config(path) {
        return true;
    }
    let Some(home) = home().map(|home| normal(&home)) else {
        return false;
    };
    if path == home || home.starts_with(&format!("{path}/")) {
        return true;
    }
    let Some(rest) = path.strip_prefix(&format!("{home}/")) else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    PROTECTED_PLACES
        .iter()
        .any(|place| place.len() > parts.len() && place.starts_with(&parts))
}

/// A path as two commands of one line may name the same file: lowercased, the home folder
/// written out, its `.` and `..` parts folded.
pub(super) fn file_key(path: &str) -> String {
    let key = folded(&normal(&at_home(path.trim())));
    // (macOS keeps `/tmp`, `/var` and `/etc` under `/private`.)
    let key = key
        .strip_prefix("/private")
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(&key);
    key.trim_end_matches('/').to_string()
}

/// Whether a path as a command names it is the project's own top folder, which holds protected
/// places (`.git`, an agent's settings, `.mcp.json`): what is unpacked there by a name the
/// command line does not show may be one of them.
pub(super) fn is_project_root(path: &str, project_path: Option<&str>) -> bool {
    let Some(folder) = project_path.filter(|folder| !folder.trim().is_empty()) else {
        return false;
    };
    let project = normal(folder);
    let project = project.trim_end_matches('/');
    let named = at_home(path.trim());
    let written = folded(&normal(&named));
    let written = written.trim_end_matches('/');
    if written.is_empty() || written == project {
        return true;
    }
    let real =
        crate::acp::approval::resolve_path_with_symlinks(Path::new(&named), Path::new(folder))
            .map(|real| normal(&real.to_string_lossy()));
    let followed = std::fs::canonicalize(folder)
        .ok()
        .map(|root| normal(&root.to_string_lossy()));
    real.is_some_and(|real| {
        let real = real.trim_end_matches('/');
        real == project
            || followed
                .as_deref()
                .is_some_and(|root| real == root.trim_end_matches('/'))
    })
}

/// The name a copy or a download gets under a folder: the last part of its path or address,
/// without what follows a `?` or a `#`. Empty for a folder's own contents (`dir/.`, `dir/`).
pub(super) fn base_name(source: &str) -> &str {
    let source = source.split(['?', '#']).next().unwrap_or(source);
    match source.rsplit('/').next().unwrap_or(source) {
        "." | ".." => "",
        name => name,
    }
}

/// Whether a path names one of the streams a command may write without writing a file. The
/// name must be one of these as written: anything else under `/dev` is a path like any other
/// (`/dev/../etc/hosts` is a file in `/etc`).
fn is_stream(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "/dev/null" | "/dev/zero" | "/dev/stdout" | "/dev/stderr" | "/dev/tty"
    ) || lower
        .strip_prefix("/dev/fd/")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// The files one shell command writes, as far as its words say: what its redirects name, and
/// what its program writes when it is one whose options are listed here ([`spec`]): the last
/// word of a copy and the folder after its `-t`, every word of `tee` or `mv`, `sort -o`, `dd`'s
/// `of=`, the files `sed -i` or `perl -pi` edit, where `curl -o` saves, where an archive is
/// unpacked. Options are read alone or among other letters, with their value attached or as the
/// next word (`-ft.git/hooks`, `--target-directory=dir`); one that is not listed leaves what
/// the command writes untold. Streams such as `/dev/null` are no files. Each file is as
/// written: the command's folder ([`Command::cwd`]) says where a relative one lies.
pub(super) fn written_by(command: &Command) -> Writes<'_> {
    let words = &command.words;
    let mut writes = Writes {
        files: command.writes.iter().map(Written::of).collect(),
        copied: Vec::new(),
        parents: false,
        unsure: false,
        endings: Vec::new(),
        contents: false,
        unpacks: false,
        link_targets: Vec::new(),
    };
    let Some(word) = words.get(command.program) else {
        return writes;
    };
    let name = program(&word.text).to_ascii_lowercase();
    let after = &words[command.program + 1..];
    let plain = |word: &&Word| !(word.text.starts_with('-') && word.text.len() > 1);
    if let Some(spec) = spec(&name) {
        let mut operands: Vec<&Word> = Vec::new();
        let mut at = 0;
        let mut only_operands = false;
        let mut targeted = false;
        let mut target_folder: Option<&str> = None;
        while let Some(word) = after.get(at) {
            let text = word.text.as_str();
            at += 1;
            // A word that starts with something the shell fills in (a variable, a `*`) may be
            // an option: which file is written is then untold. After `--` it is a file.
            writes.unsure |= !only_operands && word.starts_open;
            if only_operands || !(text.starts_with('-') && text.len() > 1) {
                operands.push(word);
                continue;
            }
            if text == "--" {
                only_operands = true;
                continue;
            }
            // An option the shell fills in is not one the reader can name.
            writes.unsure |= word.starts_open || word.splits;
            // GNU's `-T` puts a folder's own contents where the target is: names the command
            // line does not show.
            let copies = matches!(name.as_str(), "cp" | "mv" | "install" | "ln");
            writes.contents |= copies
                && (text == "--no-target-directory"
                    || (!text.starts_with("--") && text.contains('T')));
            writes.parents |= name == "cp" && text == "--parents";
            let next = after.get(at);
            let options = word_options(
                text,
                next.map(|next| next.text.as_str()),
                spec.flags,
                spec.valued,
                "",
                spec.long_flags,
                spec.long_valued,
            );
            for option in options {
                match option {
                    Read::Flag => {}
                    Read::Unknown => writes.unsure = true,
                    Read::Valued(option, value, is_next) => {
                        at += usize::from(is_next);
                        let written = spec.long_written.contains(&option)
                            || (option.len() == 1 && spec.written.contains(option));
                        let open = if is_next {
                            next.is_some_and(|next| next.open())
                        } else {
                            word.open()
                        };
                        if written {
                            writes.files.push(Written { path: value, open });
                            targeted = true;
                            target_folder = Some(value);
                        }
                        // GNU's `-b -S ending`: the copy kept of what is written over.
                        if copies && matches!(option, "S" | "--suffix") {
                            ending_of(value, open, &mut writes);
                        }
                    }
                }
            }
        }
        // What a copy puts under its target when that is a folder: every word but the last,
        // or every one when the folder was given by an option (`-t dir`).
        if matches!(
            name.as_str(),
            "cp" | "mv" | "install" | "rsync" | "scp" | "ln"
        ) {
            let sources = if targeted {
                operands.len()
            } else {
                operands.len().saturating_sub(1)
            };
            writes.copied.extend(operands[..sources].iter().copied());
            // BSD `cp` and `rsync` copy what is in a folder named with a `/` after it.
            writes.contents |= operands[..sources]
                .iter()
                .any(|source| source.text.ends_with('/') || base_name(&source.text).is_empty());
        }
        match spec.operands {
            Operands::All => writes
                .files
                .extend(operands.iter().map(|word| Written::of(word))),
            Operands::Last => writes
                .files
                .extend(operands.last().map(|word| Written::of(word))),
            Operands::Second => writes
                .files
                .extend(operands.get(1).map(|word| Written::of(word))),
            Operands::None => {}
        }
        if name == "ln" {
            link_targets(&operands, target_folder, &mut writes);
        }
        // An archive is unpacked into the folder after `-d`, or the one `unzip` runs in.
        writes.unpacks |= name == "unzip";
        if name == "unzip" && !targeted {
            writes.files.push(Written {
                path: ".",
                open: false,
            });
        }
    } else {
        // A word the shell fills in may be any option of these.
        // (`curl` and `wget` have their words read with their addresses, github.rs.)
        writes.unsure |= writes_files(&name)
            && !matches!(name.as_str(), "curl" | "wget")
            && after
                .iter()
                .take_while(|word| word.text != "--")
                .any(|word| word.starts_open);
        match name.as_str() {
            "dd" => {
                // Every word of `dd` is `name=value`: one the shell fills in may be `of=`.
                writes.unsure |= after.iter().any(|word| word.open());
                writes.unsure |= after.iter().any(|word| !plain(&word));
                writes.files.extend(after.iter().filter_map(|word| {
                    word.text.strip_prefix("of=").map(|path| Written {
                        path,
                        open: word.open(),
                    })
                }));
            }
            "tar" | "bsdtar" => unpacked(after, &mut writes),
            "sed" | "perl" => edited_in_place(&name, after, &mut writes),
            "curl" | "wget" => downloaded(&name, after, &mut writes),
            // What these write is in the text they are fed, not in their words.
            "patch" | "ed" | "ex" => writes.unsure = true,
            name if POWERSHELL.contains(&name) => {
                writes.files.extend(after.iter().map(Written::of));
            }
            _ => {}
        }
    }
    writes
        .files
        .retain(|file| !file.path.is_empty() && !is_stream(file.path));
    writes
}

/// `tar`: what it writes depends on what it is told to do. Unpacking writes into the folder
/// after `-C` or the one it runs in; packing writes the archive after `-f`; listing writes
/// nothing. The first word may hold its letters without a `-` (`tar xzf a.tgz`).
fn unpacked<'a>(after: &'a [Word], writes: &mut Writes<'a>) {
    const FLAGS: &str = "cxtruzjJvpkmhaS";
    const VALUED: &str = "fCTXbH";
    let mut mode = ' ';
    let mut archive: Option<&Word> = None;
    let mut folders: Vec<Written<'a>> = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let text = word.text.as_str();
        at += 1;
        let bare = at == 1
            && !text.starts_with('-')
            && text.chars().all(|c| FLAGS.contains(c) || c == 'f');
        if !(bare || (text.starts_with('-') && text.len() > 1)) {
            continue;
        }
        writes.unsure |= word.starts_open || word.splits;
        if let Some(long) = text.strip_prefix("--") {
            let (option, attached) = match long.split_once('=') {
                Some((option, value)) => (option, Some(value)),
                None => (long, None),
            };
            // The value of an option that takes one: after its `=`, or the next word.
            let takes = matches!(
                option,
                "file" | "directory" | "exclude" | "strip-components"
            );
            let value = match attached {
                Some(value) => Some(Written {
                    path: value,
                    open: word.open(),
                }),
                None if takes => {
                    at += 1;
                    after.get(at - 1).map(Written::of)
                }
                None => None,
            };
            writes.unsure |= takes && value.is_none();
            match option {
                "extract" | "get" => mode = 'x',
                "create" => mode = 'c',
                "append" | "update" => mode = 'r',
                "list" => mode = 't',
                "gzip"
                | "bzip2"
                | "xz"
                | "zstd"
                | "verbose"
                | "keep-old-files"
                | "no-same-owner"
                | "no-same-permissions"
                | "auto-compress" => {}
                // With the archive attached, the word holds more than its path.
                "file" => {
                    archive = if attached.is_some() {
                        Some(word)
                    } else {
                        after.get(at - 1)
                    }
                }
                "directory" => {
                    // A second folder is entered from the first, which this does not follow.
                    writes.unsure |= !folders.is_empty();
                    folders.extend(value)
                }
                "exclude" | "strip-components" => {}
                _ => writes.unsure = true,
            }
            continue;
        }
        let letters = if bare { text } else { &text[1..] };
        for (index, letter) in letters.char_indices() {
            if "cxtru".contains(letter) {
                mode = if letter == 'u' { 'r' } else { letter };
            } else if VALUED.contains(letter) {
                let rest = &letters[index + letter.len_utf8()..];
                let value = if rest.is_empty() {
                    at += 1;
                    after.get(at - 1).map(Written::of)
                } else {
                    Some(Written {
                        path: rest,
                        open: word.open(),
                    })
                };
                writes.unsure |= value.is_none();
                match letter {
                    'f' => {
                        archive = if rest.is_empty() {
                            after.get(at - 1)
                        } else {
                            Some(word)
                        }
                    }
                    'C' => {
                        writes.unsure |= !folders.is_empty();
                        folders.extend(value)
                    }
                    _ => {}
                }
                break;
            } else if !FLAGS.contains(letter) {
                writes.unsure = true;
                break;
            }
        }
    }
    writes.unpacks |= mode == 'x';
    match mode {
        'x' if folders.is_empty() => writes.files.push(Written {
            path: ".",
            open: false,
        }),
        'x' => writes.files.extend(folders),
        // The archive it makes or adds to. Named with its option attached, the word holds
        // more than the path: where it lies is then not told apart.
        'c' | 'r' => match archive {
            Some(word) if !word.text.starts_with('-') => writes.files.push(Written::of(word)),
            _ => writes.unsure = true,
        },
        't' => {}
        _ => writes.unsure = true,
    }
}

/// curl's and wget's options that name a file they write.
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

/// Where `curl` and `wget` save. Their other options are read where the call itself is judged
/// (autopilot_hard_limits/github.rs), which makes the command wait at one it does not know.
fn downloaded<'a>(name: &str, after: &'a [Word], writes: &mut Writes<'a>) {
    let letters: &[char] = if name == "curl" {
        &['o', 'D', 'c']
    } else {
        &['O', 'P', 'o', 'a']
    };
    // wget saves where it runs unless told where; curl with `-O` does.
    let mut here = name == "wget";
    // The words that are the value of an option naming a file: no address.
    let mut values: Vec<usize> = Vec::new();
    for (at, word) in after.iter().enumerate() {
        let text = word.text.as_str();
        let value = after.get(at + 1);
        // A folder the files are saved under is joined to their names, which this does not
        // follow.
        writes.unsure |= text.starts_with("--output-dir");
        if let Some((option, value)) = text.split_once('=') {
            if DOWNLOAD_FILES.contains(&option) {
                writes.files.push(Written {
                    path: value,
                    open: word.open(),
                });
            }
        } else if DOWNLOAD_FILES.contains(&text) {
            writes.files.extend(value.map(Written::of));
            values.push(at + 1);
        } else if let Some(cluster) = text.strip_prefix('-').filter(|rest| !rest.starts_with('-')) {
            // `-o file`, `-sSLo file`, `-ofile`.
            match cluster.char_indices().find(|(_, c)| letters.contains(c)) {
                Some((found, c)) if found + c.len_utf8() == cluster.len() => {
                    writes.files.extend(value.map(Written::of));
                    values.push(at + 1);
                }
                Some((found, c)) => writes.files.push(Written {
                    path: &cluster[found + c.len_utf8()..],
                    open: word.open(),
                }),
                None => {}
            }
            here |= name == "curl" && (cluster.contains('O') || cluster.contains('J'));
        }
        here |= text == "--remote-name" || text == "--remote-name-all";
    }
    if here {
        writes.files.push(Written {
            path: ".",
            open: false,
        });
        // Saved under the name its address ends with; an address needs no `https://`.
        writes.copied.extend(
            after
                .iter()
                .enumerate()
                .filter(|(at, word)| {
                    !values.contains(at) && !(word.text.starts_with('-') && word.text.len() > 1)
                })
                .map(|(_, word)| word),
        );
    }
}

/// The ending `sed -i` or `perl -pi` is given for the copy it keeps. One that holds a `*` or a
/// `/` names the copy some other way (a folder, the name put where the `*` stands), which is
/// not followed.
fn ending_of<'a>(ending: &'a str, open: bool, writes: &mut Writes<'a>) {
    if ending.is_empty() {
        return;
    }
    if open || ending.contains(['*', '/']) {
        writes.unsure = true;
    } else {
        writes.endings.push(ending);
    }
}

/// Whether one of the command's words is a program that makes a link (`ln`, or a copy told to
/// link): what is written through such a path later in the same command line goes where the
/// link leads, which the reader cannot follow before it exists.
pub(super) fn makes_link(command: &Command) -> bool {
    command.words.iter().enumerate().any(|(index, word)| {
        let name = program(&word.text).to_ascii_lowercase();
        let after = &command.words[index + 1..];
        name == "ln"
            || (matches!(name.as_str(), "cp" | "rsync")
                && after.iter().any(|word| {
                    let text = word.text.as_str();
                    text.starts_with("--sym")
                        || text.starts_with("--link")
                        || (text.starts_with('-')
                            && !text.starts_with("--")
                            && text.contains(['s', 'l']))
                }))
    })
}

/// The files `sed` or `perl` edits in place: with `-i` (alone or among other letters, `-pi`,
/// `-i.bak`, `--in-place`), its plain words but for the script. An option that is not one of
/// its own, a script kept in a file, and `-i` followed by a word that may be the ending of the
/// copy it keeps or the script (BSD `sed -i p …`) leave what it edits untold. Whether the
/// script itself only edits is judged with the command's other words
/// (autopilot_hard_limits/words.rs).
fn edited_in_place<'a>(name: &str, after: &'a [Word], writes: &mut Writes<'a>) {
    let (flags, valued) = if name == "sed" {
        ("nErsuz", "e")
    } else {
        ("pnlawsc0123456789", "eEIMF")
    };
    let mut in_place = false;
    let mut script_given = false;
    let mut plain: Vec<(&Word, bool)> = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let text = word.text.as_str();
        at += 1;
        writes.unsure |= text.starts_with('-') && (word.starts_open || word.splits);
        if let Some(long) = text.strip_prefix("--") {
            let option = long.split('=').next().unwrap_or(long);
            match option {
                "in-place" => {
                    in_place = true;
                    if let Some((_, ending)) = long.split_once('=') {
                        ending_of(ending, word.open(), writes);
                    }
                }
                "expression" => {
                    script_given = true;
                    at += usize::from(!long.contains('='));
                }
                "quiet" | "silent" | "regexp-extended" | "posix" | "null-data" | "separate"
                | "unbuffered" => {}
                _ => writes.unsure = true,
            }
            continue;
        }
        let Some(letters) = text.strip_prefix('-').filter(|letters| !letters.is_empty()) else {
            // The word right after `-i` may be the ending of the copy it keeps.
            let after_in_place = at >= 2
                && after[at - 2].text.starts_with('-')
                && !after[at - 2].text.starts_with("--")
                && after[at - 2].text.ends_with(['i', 'I']);
            plain.push((word, after_in_place));
            continue;
        };
        for (index, letter) in letters.char_indices() {
            if letter == 'i' || (name == "sed" && letter == 'I') {
                // What follows `i` in the same word is the ending of the copy it keeps; BSD
                // sed takes the next word for it when nothing does.
                in_place = true;
                let rest = &letters[index + letter.len_utf8()..];
                let bare = rest.is_empty();
                if name == "sed" && bare && crate::server::autopilot_hard_limits::BSD_SED {
                    match after.get(at) {
                        Some(ending) => ending_of(&ending.text, ending.open(), writes),
                        None => writes.unsure = true,
                    }
                    at += 1;
                }
                ending_of(rest, word.open(), writes);
                break;
            } else if valued.contains(letter) {
                script_given |= matches!(letter, 'e' | 'E');
                // Its value: the rest of the word, or the next word.
                if index + letter.len_utf8() == letters.len() {
                    at += 1;
                }
                break;
            } else if !flags.contains(letter) {
                writes.unsure = true;
                break;
            }
        }
    }
    if !in_place {
        return;
    }
    // Without `-e`, the first word is the script. Right after `-i`, a word that looks like an
    // ending and not like a script may be either: BSD takes it for the ending and the next
    // word for the script.
    let ending = |word: &Word| {
        word.text.chars().count() <= 8
            && word
                .text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '~' | '_' | '-'))
    };
    let skip = match plain.first() {
        // An empty word after `-i` is an ending for sure (BSD `sed -i '' …`).
        Some((word, true)) if word.text.is_empty() => 1 + usize::from(!script_given),
        Some((word, true)) if ending(word) => {
            writes.unsure = true;
            1
        }
        _ => usize::from(!script_given),
    };
    writes
        .files
        .extend(plain.iter().skip(skip).map(|(word, _)| Written::of(word)));
}
