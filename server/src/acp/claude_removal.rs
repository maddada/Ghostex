//! Ghostex's own look at a shell command for a removal of a whole home, system or project folder.
//!
//! CDXC:NativeApprovals 2026-11-30 WHY:
//! The security review of PR #880 ran Claude Code 2.1.332 with `permissions.ask: ["Bash(rm:*)"]` and found that `cd /tmp && rm -rf ~` reaches its host, in every mode, as a bare `subcommandResults` request: no warning text, no `classifier_approvable`, no matched rule, the same shape as `cd /tmp && touch x`. The ask rule on the sub-command takes the place of the safety check's verdict, so nothing Claude sends says the removal is dangerous, and a chat at Full permissions ran it. A refusal that depends only on Claude's own words therefore has a hole exactly for the person who added an ask rule on `rm`. So at Full permissions Ghostex also reads the command itself and refuses an `rm` or `rmdir` whose target is the root, the home folder, the project folder, anything above those, a top-level system folder, or everything inside one of them.
//! WHY this errs towards refusing: a path it cannot work out (a variable that may be empty in front of `/` or `/*`, a `.` after a `cd` it could not follow) counts as the dangerous one. The refusal names the target and tells Claude to name the exact folder, so a harmless command is one retry away, where a wrong approval is not undoable. It follows `cd`, `sh -c`, `eval` and the usual wrappers (`sudo`, `env`, `command`), and it is a second net: Claude's own warning is still read first (acp/claude_flagged.rs).
//! SEE-ALSO: server/src/acp/claude_flagged.rs (`decide`, where the scan is used), server/src/acp/driver_claude.rs (the `can_use_tool` reader).

use std::path::{Component, Path, PathBuf};

/// How deep `sh -c "sh -c …"` is followed.
const MAX_DEPTH: usize = 3;

/// What one command says about removals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RemovalScan {
    /// The target, as typed, of an `rm` or `rmdir` that would take a whole home, system or
    /// project folder.
    pub(super) critical: Option<String>,
    /// The command runs `rm` or `rmdir` somewhere.
    pub(super) names_removal: bool,
}

/// Words that run the command after them.
const WRAPPERS: &[&str] = &[
    "sudo", "doas", "command", "builtin", "exec", "env", "nohup", "nice", "ionice", "time",
    "timeout", "stdbuf", "then", "do", "else", "{", "}", "!",
];

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "ash"];

/// Splits a script into its simple commands, each a list of words with quotes removed.
fn split_commands(script: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = script.chars().peekable();
    fn end_word(word: &mut String, in_word: &mut bool, words: &mut Vec<String>) {
        if *in_word {
            words.push(std::mem::take(word));
            *in_word = false;
        }
    }
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_word = true;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        break;
                    }
                    word.push(inner);
                }
            }
            '"' => {
                in_word = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => {
                            if let Some(next) = chars.next() {
                                word.push(next);
                            }
                        }
                        _ => word.push(inner),
                    }
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    if next != '\n' {
                        in_word = true;
                        word.push(next);
                    }
                }
            }
            // `${NAME}` stays one piece of its word.
            '$' if chars.peek() == Some(&'{') => {
                in_word = true;
                word.push('$');
                for inner in chars.by_ref() {
                    word.push(inner);
                    if inner == '}' {
                        break;
                    }
                }
            }
            ' ' | '\t' => end_word(&mut word, &mut in_word, &mut words),
            ';' | '&' | '|' | '\n' | '(' | ')' | '`' => {
                end_word(&mut word, &mut in_word, &mut words);
                if !words.is_empty() {
                    commands.push(std::mem::take(&mut words));
                }
            }
            '#' if !in_word => {
                for inner in chars.by_ref() {
                    if inner == '\n' {
                        break;
                    }
                }
            }
            _ => {
                in_word = true;
                word.push(ch);
            }
        }
    }
    end_word(&mut word, &mut in_word, &mut words);
    if !words.is_empty() {
        commands.push(words);
    }
    commands
}

pub(super) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !name.starts_with(|ch: char| ch.is_ascii_digit())
    })
}

/// A script's simple commands, each from the program it really runs (past assignments and
/// wrappers), for the delete check (acp/delete_check.rs).
pub(super) fn split_simple_commands(script: &str) -> Vec<Vec<String>> {
    split_commands(script)
        .iter()
        .map(|words| past_wrappers(words).to_vec())
        .filter(|words| !words.is_empty())
        .collect()
}

/// The command a simple command really runs: past assignments, wrappers and their flags.
fn past_wrappers(words: &[String]) -> &[String] {
    let mut at = 0;
    while at < words.len() {
        let word = words[at].as_str();
        let name = word.rsplit('/').next().unwrap_or(word);
        if is_assignment(word) {
            at += 1;
        } else if WRAPPERS.contains(&name) {
            at += 1;
            while at < words.len() && words[at].starts_with('-') {
                at += 1;
            }
            // `timeout 5 rm …`, `nice 10 rm …`.
            if matches!(name, "timeout" | "nice")
                && words
                    .get(at)
                    .is_some_and(|next| next.starts_with(|ch: char| ch.is_ascii_digit()))
            {
                at += 1;
            }
        } else {
            break;
        }
    }
    &words[at..]
}

/// `raw` with `~`, `$HOME` and `$PWD` filled in and every other variable taken as empty. `None`
/// for the folder when `$PWD` is not known.
fn expand(raw: &str, dir: Option<&Path>, home: Option<&Path>) -> Option<String> {
    let home_text = home.map(|home| home.to_string_lossy().into_owned());
    let mut text = match (raw, home_text.as_deref()) {
        ("~", Some(home)) => home.to_string(),
        (_, Some(home)) if raw.starts_with("~/") => format!("{home}{}", &raw[1..]),
        _ => raw.to_string(),
    };
    let mut out = String::new();
    let mut chars = std::mem::take(&mut text)
        .chars()
        .collect::<Vec<_>>()
        .into_iter()
        .peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        let mut name = String::new();
        if chars.peek() == Some(&'{') {
            chars.next();
            for inner in chars.by_ref() {
                if inner == '}' {
                    break;
                }
                name.push(inner);
            }
            // `${NAME:-default}` and the like: the name alone decides.
            name = name
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
        } else {
            while let Some(next) = chars.peek().copied() {
                if next.is_ascii_alphanumeric() || next == '_' {
                    name.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
        }
        match name.as_str() {
            "HOME" => out.push_str(home_text.as_deref()?),
            "PWD" => out.push_str(&dir?.to_string_lossy()),
            _ => {}
        }
    }
    Some(out)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(Component::RootDir);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// A last path part that stands for everything in its folder: `*`, `.*`, `.[!.]*`.
fn is_everything_glob(part: &str) -> bool {
    part.contains('*') && part.chars().all(|ch| "*.?[]!^".contains(ch))
}

fn is_critical_folder(folder: &Path, cwd: &Path, home: Option<&Path>) -> bool {
    let check = |folder: &Path| {
        let parts = folder
            .components()
            .filter(|part| matches!(part, Component::Normal(_)))
            .count();
        parts == 0
            || cwd.starts_with(folder)
            || home.is_some_and(|home| home.starts_with(folder))
            || (parts == 1 && folder.is_dir())
            // Another person's home folder.
            || (parts == 2 && (folder.starts_with("/home") || folder.starts_with("/Users")))
    };
    check(folder) || std::fs::canonicalize(folder).is_ok_and(|real| check(&real))
}

/// Whether removing `raw` from `dir` (`None`: a `cd` Ghostex could not follow) would take a
/// whole home, system or project folder.
fn is_critical_target(raw: &str, dir: Option<&Path>, cwd: &Path, home: Option<&Path>) -> bool {
    let Some(text) = expand(raw, dir, home) else {
        // `$PWD` or `$HOME` that is not known: the folder could be any.
        return true;
    };
    if text.is_empty() {
        return false;
    }
    let (base, everything) = match text.rsplit_once('/') {
        Some((parent, last)) if is_everything_glob(last) => (
            if parent.is_empty() { "/" } else { parent }.to_string(),
            true,
        ),
        None if is_everything_glob(&text) => (".".to_string(), true),
        _ => (text.clone(), false),
    };
    // A wildcard further up names folders Ghostex cannot list from here.
    if base.contains(['*', '?', '[']) {
        return false;
    }
    let base = Path::new(&base);
    let folder = if base.is_absolute() {
        normalize(base)
    } else {
        match dir {
            Some(dir) => normalize(&dir.join(base)),
            // "Here" or "above here" in a folder that is not known.
            None => {
                return everything
                    || base
                        .components()
                        .all(|part| matches!(part, Component::CurDir | Component::ParentDir))
            }
        }
    };
    is_critical_folder(&folder, cwd, home)
}

fn scan_script(
    script: &str,
    cwd: &Path,
    home: Option<&Path>,
    dir: &mut Option<PathBuf>,
    depth: usize,
    found: &mut RemovalScan,
) {
    for words in split_commands(script) {
        let words = past_wrappers(&words);
        let Some(first) = words.first() else {
            continue;
        };
        let name = first.rsplit('/').next().unwrap_or(first);
        match name {
            "cd" | "pushd" => {
                *dir = match words.get(1).map(String::as_str) {
                    None => home.map(Path::to_path_buf),
                    Some("-") => None,
                    Some(target) => expand(target, dir.as_deref(), home)
                        .filter(|text| !text.is_empty() && !text.contains(['*', '?', '[']))
                        .and_then(|text| {
                            let target = Path::new(&text);
                            if target.is_absolute() {
                                Some(normalize(target))
                            } else {
                                dir.as_deref().map(|dir| normalize(&dir.join(target)))
                            }
                        }),
                };
            }
            "rm" | "rmdir" => {
                found.names_removal = true;
                let mut flags_done = false;
                for target in &words[1..] {
                    if !flags_done && target == "--" {
                        flags_done = true;
                        continue;
                    }
                    if !flags_done && target.starts_with('-') {
                        continue;
                    }
                    if found.critical.is_none()
                        && is_critical_target(target, dir.as_deref(), cwd, home)
                    {
                        found.critical = Some(target.clone());
                    }
                }
            }
            _ if SHELLS.contains(&name) && depth < MAX_DEPTH => {
                let script = words[1..]
                    .iter()
                    .position(|word| {
                        word.starts_with('-') && !word.starts_with("--") && word.contains('c')
                    })
                    .and_then(|at| words.get(at + 2));
                if let Some(script) = script {
                    let mut inner_dir = dir.clone();
                    scan_script(script, cwd, home, &mut inner_dir, depth + 1, found);
                }
            }
            "eval" if depth < MAX_DEPTH => {
                let mut inner_dir = dir.clone();
                scan_script(
                    &words[1..].join(" "),
                    cwd,
                    home,
                    &mut inner_dir,
                    depth + 1,
                    found,
                );
            }
            // `… | xargs rm -rf`, `find … -exec rm {} +`: the targets come from elsewhere.
            _ => {
                if let Some(at) = words[1..]
                    .iter()
                    .position(|word| matches!(word.rsplit('/').next(), Some("rm" | "rmdir")))
                {
                    if matches!(name, "xargs" | "find" | "parallel") {
                        found.names_removal = true;
                        let mut inner_dir = dir.clone();
                        scan_script(
                            &words[at + 1..].join(" "),
                            cwd,
                            home,
                            &mut inner_dir,
                            depth + 1,
                            found,
                        );
                    }
                }
            }
        }
    }
}

/// Reads `command` as a POSIX shell would split it, from the chat's folder `cwd`.
pub(super) fn scan(command: &str, cwd: &Path, home: Option<&Path>) -> RemovalScan {
    let mut found = RemovalScan::default();
    let mut dir = Some(cwd.to_path_buf());
    scan_script(command, cwd, home, &mut dir, 0, &mut found);
    found
}
