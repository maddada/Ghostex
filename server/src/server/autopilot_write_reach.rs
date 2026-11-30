//! Where a file change that an approval asks for lands: inside the project, outside it, or in a
//! protected place. Autopilot approves the first, the second only with its hard limit's switch
//! on, and never the third.
//!
//! CDXC:Autopilot 2026-11-30 DECISION:
//! User (Q292, "Add a switch"): a switch for "file changes outside the project" with the same shape as the six other hard limits, off until turned on, and none for protected files. User (Q293, "Keep approving"): shell commands that write outside the project stay approved on All but limits and do not count as the limit.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! Autopilot counted Write, Edit, MultiEdit and NotebookEdit as safe whatever the path, so on Safe steps and on All but limits it approved a write outside the project, to `~/.bashrc` and to the project's `.git/config` (the security review of #924, round 2, finding 4), though Safe steps promises edits inside the project and Claude itself marks those requests as outside or sensitive. A file change is now judged by what it reaches, not by its tool: every path the card names, and the same path with its links followed, must stay in the project or the temporary folder, and outside the protected places (what a shell or git runs later by itself, keys and logins, an agent's or an editor's own settings). A card that names no path cannot be judged and waits for the user. A shell command is held to the protected places too, by the files its redirects write and the ones a file command is given (`>> ~/.bashrc`, `tee`, `cp hook .git/hooks/`), since Safe steps lists `cp`, `mv`, `mkdir` and `touch`; a shell write elsewhere outside the project is no safe step but stays allowed on All but limits, where builds, caches and scratch files land outside the project all the time and a script's writes cannot be seen anyway.
//! A request Claude itself flagged in a Native Claude chat is not held to any of this (user decision Q291, autopilot_hard_limits.rs `asked`): what is left is the other agents' edits, a Claude chat in a terminal (whose card carries no flag), and what Claude did not flag (a folder the user added to the chat, a protected name Claude's own check does not know).
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits.rs (`asked`, the two write limits), server/src/acp/claude_flagged.rs (what Claude itself flags), server/src/acp/approval.rs (`resolve_path_with_symlinks`).

use std::path::Path;

use serde_json::Value;

use super::autopilot_hard_limits::outside;
use super::autopilot_limit_words::{program, Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    Inside,
    Outside,
    Protected,
}

/// Folders a change to which runs code later, hands out a login, or changes what an agent or an
/// editor may do: git's own files (hooks, config), keys, and settings.
const PROTECTED_FOLDERS: [&str; 8] = [
    ".git", ".ssh", ".gnupg", ".aws", ".claude", ".codex", ".vscode", ".idea",
];

/// Files of the same kinds, by name wherever they lie: shell startup files, git's and package
/// tools' own settings and logins, an agent's tool list.
const PROTECTED_FILES: [&str; 19] = [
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
];

/// What an agent keeps in its own folder that is no setting: its chats' records and notes
/// (`~/.claude/projects/…/memory`), plans and to-do lists.
const AGENT_RECORDS: [(&str, &str); 5] = [
    (".claude", "projects"),
    (".claude", "plans"),
    (".claude", "todos"),
    (".codex", "sessions"),
    (".codex", "memories"),
];

/// Whether a path, lowercased with `/` between its parts, lies in a protected place.
pub(super) fn protected(path: &str) -> bool {
    let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();
    while let Some(part) = parts.next() {
        let next = parts.peek().copied();
        let records = next.is_some_and(|next| AGENT_RECORDS.contains(&(part, next)));
        if (PROTECTED_FOLDERS.contains(&part) && !records)
            || (next.is_none() && PROTECTED_FILES.contains(&part))
        {
            return true;
        }
    }
    false
}

fn normal(path: &str) -> String {
    let path = path.trim().to_ascii_lowercase().replace('\\', "/");
    path.strip_prefix("file://").unwrap_or(&path).to_string()
}

/// What a write to `path` reaches. The path is judged as written, then with its links followed
/// (a link inside the project may point anywhere); one that cannot be followed is not known to
/// stay inside.
pub(super) fn reach(path: &str, project_path: Option<&str>) -> Reach {
    let written = normal(path);
    let project = project_path
        .map(|project| normal(project).trim_end_matches('/').to_string())
        .filter(|project| !project.is_empty());
    if protected(&written) {
        return Reach::Protected;
    }
    if outside(&written, project.as_deref(), false) {
        return Reach::Outside;
    }
    let Some(project_path) = project_path.filter(|_| project.is_some()) else {
        return Reach::Inside;
    };
    let folder = Path::new(project_path);
    let Some(real) =
        crate::acp::approval::resolve_path_with_symlinks(Path::new(path.trim()), folder)
    else {
        return Reach::Outside;
    };
    let real = normal(&real.to_string_lossy());
    if protected(&real) {
        return Reach::Protected;
    }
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
/// MultiEdit, NotebookEdit, Create file, `write_file`, `apply_patch`, `str_replace_editor`.
pub(super) fn changes_files(tool: &str) -> bool {
    const NAMED: [&str; 6] = ["edit", "write", "patch", "create", "replace", "update"];
    // A to-do list, a plan, a connector's call and an MCP tool's are not files.
    let other = tool.starts_with("mcp")
        || tool == "connector"
        || tool.contains("todo")
        || tool.contains("plan");
    !other && NAMED.iter().any(|name| tool.contains(name))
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
                    || name == "uri";
                path_fields(value, named, paths);
            }
        }
        _ => {}
    }
}

/// Programs that write the files they are given.
const WRITERS: [&str; 17] = [
    "tee", "cp", "mv", "install", "ln", "rsync", "scp", "touch", "mkdir", "chmod", "chown",
    "chgrp", "truncate", "dd", "sed", "perl", "patch",
];

/// The files one shell command writes, as far as its words say: what its redirects name, and
/// what a file command is given (the last word of a copy, every word of `tee` or `mv`, `dd`'s
/// `of=`, the file `sed -i` edits). Streams such as `/dev/null` are no files.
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
        let option = |text: &str| text.starts_with('-');
        let given = || {
            after
                .iter()
                .map(|word| word.text.as_str())
                .filter(|text| !option(text))
        };
        match name.as_str() {
            "dd" => files.extend(given().filter_map(|text| text.strip_prefix("of="))),
            "sed" | "perl" => {
                let in_place = after
                    .iter()
                    .any(|word| word.text.starts_with("-i") || word.text.starts_with("--in-place"));
                files.extend(given().last().filter(|_| in_place));
            }
            "cp" | "install" | "ln" | "rsync" | "scp" => {
                files.extend(given().last());
                // `cp -t folder file`: the folder comes first.
                for (at, word) in after.iter().enumerate() {
                    let text = word.text.as_str();
                    if text == "-t" || text == "--target-directory" {
                        files.extend(after.get(at + 1).map(|folder| folder.text.as_str()));
                    }
                    files.extend(text.strip_prefix("--target-directory="));
                }
            }
            _ => files.extend(given()),
        }
    }
    files.retain(|file| !file.to_ascii_lowercase().starts_with("/dev/"));
    files
}
