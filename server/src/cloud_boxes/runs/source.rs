//! A worktree's files as they are now, ready to send: collected with git in a place of its own, so
//! the project's index, objects and history are never touched.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use ghostex_gx_cloud::run_files::{holds_a_key, kept_here};

use super::published::GitHub;
use super::store::Answer;
use crate::platform::git_program::own_git_command;

/// A new file above this stays here: it is a build result or a recording git doesn't know yet.
const LARGE_NEW_FILE: u64 = 25 * 1024 * 1024;
static NEXT_INDEX: AtomicU64 = AtomicU64::new(0);

/// One repository of the worktree: the project itself, or a submodule that is checked out.
#[derive(Debug)]
pub(super) struct Repo {
    /// Its folder in the worktree, empty for the project itself.
    pub(super) folder: String,
    pub(super) dir: PathBuf,
    objects: PathBuf,
    /// The commit that holds the files. The same files always give the same one.
    pub(super) commit: String,
    /// A commit the project already pushed, and the address anyone can get it from.
    pub(super) base: Option<Base>,
}

#[derive(Clone, Debug)]
pub(super) struct Base {
    pub(super) commit: String,
    pub(super) address: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Source {
    pub(super) repos: Vec<Repo>,
    /// Files that stay on this computer, in words.
    pub(super) left_out: Vec<String>,
    with_keys: Vec<String>,
    /// Files with a key that their submodule already has, and why nothing proves they are public.
    unproven: Vec<String>,
}

struct Git<'a> {
    dir: &'a Path,
    index: PathBuf,
    objects: PathBuf,
    shared_objects: String,
}

impl Git<'_> {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = own_git_command(self.dir, args);
        command
            .env("GIT_INDEX_FILE", &self.index)
            .env("GIT_OBJECT_DIRECTORY", &self.objects)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.shared_objects)
            // Nobody's name goes to a box, and the same files give the same commit.
            .env("GIT_AUTHOR_NAME", "Ghostex")
            .env("GIT_AUTHOR_EMAIL", "box@ghostex.invalid")
            .env("GIT_COMMITTER_NAME", "Ghostex")
            .env("GIT_COMMITTER_EMAIL", "box@ghostex.invalid")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Those of the `files` (id and path) that hold what looks like a key. It reads what is sent, not
    /// the folder: a file there may have changed since it was collected.
    fn with_keys(&self, files: Vec<(String, String)>) -> Answer<Vec<(String, String)>> {
        let unread = || "git couldn't read the collected files.".to_string();
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut child = self
            .command(&["cat-file", "--batch"])
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("git didn't start: {error}"))?;
        let mut stdin = child.stdin.take().ok_or("git has no input.")?;
        let ids: String = files.iter().map(|(id, _)| format!("{id}\n")).collect();
        let writer = std::thread::spawn(move || stdin.write_all(ids.as_bytes()));
        let mut out = BufReader::new(child.stdout.take().ok_or("git has no output.")?);
        let mut found = Vec::new();
        let read = (|| {
            for (id, path) in files {
                // `<id> <type> <size>`, the file, a line end.
                let mut head = String::new();
                out.read_line(&mut head).ok()?;
                let size: u64 = head.trim_end().rsplit(' ').next()?.parse().ok()?;
                let mut bytes = Vec::new();
                out.by_ref().take(size + 1).read_to_end(&mut bytes).ok()?;
                if bytes.len() as u64 != size + 1 {
                    return None;
                }
                if holds_a_key(&bytes) {
                    found.push((id, path));
                }
            }
            Some(())
        })();
        drop(out);
        let _ = child.wait();
        let _ = writer.join();
        read.map(|()| found).ok_or_else(unread)
    }

    fn run(&self, args: &[&str], input: &[u8]) -> Answer<Vec<u8>> {
        let mut child = self
            .command(args)
            .spawn()
            .map_err(|error| format!("git didn't start: {error}"))?;
        let mut stdin = child.stdin.take().ok_or("git has no input.")?;
        let input = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = child
            .wait_with_output()
            .map_err(|error| format!("git didn't finish: {error}"))?;
        let _ = writer.join();
        if output.status.success() {
            return Ok(output.stdout);
        }
        let said = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "git {} failed in {}: {}",
            args[0],
            self.dir.display(),
            said.lines().last().unwrap_or("no reason given")
        ))
    }

    fn text(&self, args: &[&str]) -> Answer<String> {
        Ok(String::from_utf8_lossy(&self.run(args, b"")?)
            .trim()
            .to_string())
    }

    fn list(&self, args: &[&str]) -> Answer<Vec<String>> {
        Ok(zero_ended(&self.run(args, b"")?))
    }
}

impl Drop for Git<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.index);
    }
}

/// Collects the files of `worktree`. `store` is a private folder that stays between runs.
pub(super) fn collect(
    worktree: &Path,
    store: &Path,
    confirm_public: bool,
    github: &GitHub,
) -> Answer<Source> {
    let mut source = Source::default();
    collect_repo(
        worktree,
        "",
        None,
        store,
        confirm_public,
        github,
        &mut source,
    )?;
    let mut why = Vec::new();
    if !source.with_keys.is_empty() {
        why.push(new_keys(&source.with_keys));
    }
    why.append(&mut source.unproven);
    if why.is_empty() {
        return Ok(source);
    }
    Err(format!("Nothing was sent: {}", why.join("\n")))
}

fn new_keys(names: &[String]) -> String {
    format!(
        "{} what looks like a real key. Take it out, or add the file to .gitignore, then run it again. (A made-up key in a test can be pushed first: files the project already shares aren't checked.)",
        holding(names)
    )
}

fn holding(names: &[String]) -> String {
    match names {
        [one] => format!("{one} holds"),
        many => format!("{} hold", many.join(", ")),
    }
}

/// `around` is the repository a submodule belongs to, and the submodule's path in it.
fn collect_repo(
    dir: &Path,
    folder: &str,
    around: Option<(&Path, &str)>,
    store: &Path,
    confirm_public: bool,
    github: &GitHub,
    source: &mut Source,
) -> Answer<()> {
    let ask = |args: &[&str]| super::project::git(dir, args);
    // A submodule has a branch of its own.
    if !confirm_public {
        if let Some(branch) = ask(&["symbolic-ref", "-q", "--short", "HEAD"]) {
            if let Some(word) = super::project::matched_security_word(&branch, true) {
                let where_found = if folder.is_empty() {
                    format!("branch \"{branch}\"")
                } else {
                    format!("submodule \"{folder}\" branch \"{branch}\"")
                };
                return Err(super::project::format_security_refusal(&where_found, word));
            }
        }
    }
    let place = |name: &str| {
        ask(&["rev-parse", "--path-format=absolute", "--git-path", name])
            .ok_or_else(|| format!("git can't read {}.", dir.display()))
    };
    let own = store.join(if folder.is_empty() {
        "project".to_string()
    } else {
        folder.replace(['/', '\\'], "+")
    });
    let objects = own.join("objects");
    std::fs::create_dir_all(&objects)
        .map_err(|error| format!("Couldn't write to {}: {error}", own.display()))?;
    let git = Git {
        dir,
        // Of this run alone: two runs of one folder may start at the same moment.
        index: own.join(format!(
            "index-{}-{}",
            std::process::id(),
            NEXT_INDEX.fetch_add(1, Ordering::Relaxed)
        )),
        objects: objects.clone(),
        shared_objects: place("objects")?,
    };
    // Starting from the project's index, git looks only at files that changed.
    let real_index = place("index")?;
    if Path::new(&real_index).exists() {
        std::fs::copy(&real_index, &git.index)
            .map_err(|error| format!("Couldn't read the project's git index: {error}"))?;
    }
    let shown = |path: &str| {
        if folder.is_empty() {
            path.to_string()
        } else {
            format!("{folder}/{path}")
        }
    };

    let mut specs = b":/\0".to_vec();
    for path in git.list(&["ls-files", "-z", "-o", "--exclude-standard"])? {
        let why = if path.ends_with('/') {
            Some("another git project")
        } else if kept_here(&path, false).is_some() {
            Some("private")
        } else if std::fs::symlink_metadata(dir.join(&path))
            .is_ok_and(|file| file.len() > LARGE_NEW_FILE)
        {
            Some("large and new")
        } else {
            None
        };
        if let Some(why) = why {
            source.left_out.push(format!("{} ({why})", shown(&path)));
            specs.extend_from_slice(b":(top,exclude,literal)");
            specs.extend_from_slice(path.trim_end_matches('/').as_bytes());
            specs.push(0);
        }
    }
    git.run(
        &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
        &specs,
    )?;

    let base = pushed_commit(&git)?;
    let mut shared: HashMap<String, String> = HashMap::new();
    if let Some(base) = &base {
        for (_, id, path) in entries(&git, &["ls-tree", "-r", "-z", base])? {
            shared.insert(path, id);
        }
    }
    let mut stay = Vec::new();
    let mut submodules = Vec::new();
    let mut new = Vec::new();
    for (mode, id, path) in entries(&git, &["ls-files", "-s", "-z"])? {
        let at_base = shared.get(&path);
        if mode == "160000" {
            if dir.join(&path).join(".git").exists() {
                submodules.push(path);
            }
        } else if kept_here(&path, at_base.is_some()).is_some() {
            source.left_out.push(format!("{} (private)", shown(&path)));
            stay.extend_from_slice(path.as_bytes());
            stay.push(0);
        } else if at_base != Some(&id) && mode != "120000" {
            new.push((id, path));
        }
    }
    let mut with_keys = git.with_keys(new)?;
    if let Some((around, path)) = around.filter(|_| !with_keys.is_empty()) {
        let (unchanged, commit) = unchanged_files(&git, &mut with_keys)?;
        if !unchanged.is_empty() {
            let names: Vec<String> = unchanged.iter().map(|path| shown(path)).collect();
            if let Err(why) = published(github, around, path, &commit) {
                source.unproven.push(format!(
                    "{} what looks like a real key. If it is real, take it out of the submodule's commits and don't push it. Submodule \"{folder}\" already has it, but Ghostex couldn't make sure that it is public: {why}",
                    holding(&names)
                ));
            }
        }
    }
    source
        .with_keys
        .extend(with_keys.iter().map(|(_, path)| shown(path)));
    if !stay.is_empty() {
        git.run(&["update-index", "-z", "--force-remove", "--stdin"], &stay)?;
    }
    let tree = git.text(&["write-tree"])?;
    let commit = git.text(&["commit-tree", &tree, "-m", "Files sent by Ghostex"])?;
    let address = ask(&["remote", "get-url", "origin"]).and_then(|url| public_address(&url));
    source.repos.push(Repo {
        folder: folder.to_string(),
        dir: dir.to_path_buf(),
        objects,
        commit,
        base: base.map(|commit| Base { commit, address }),
    });
    for path in submodules {
        collect_repo(
            &dir.join(&path),
            &shown(&path),
            Some((dir, &path)),
            store,
            confirm_public,
            github,
            source,
        )?;
    }
    Ok(())
}

/// Takes the files that the checked out commit holds with exactly this content out of `files`: their
/// paths, and the commit.
fn unchanged_files(git: &Git, files: &mut Vec<(String, String)>) -> Answer<(Vec<String>, String)> {
    let Ok(commit) = git.text(&["rev-parse", "-q", "--verify", "HEAD^{commit}"]) else {
        return Ok((Vec::new(), String::new()));
    };
    let output = git
        .command(&["ls-tree", "-r", "-z", &commit])
        // The files must be the ones GitHub has under this number.
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git didn't start: {error}"))?;
    if !output.status.success() {
        return Err(format!("git can't read {}.", git.dir.display()));
    }
    let held: HashMap<String, String> = from_lines(&zero_ended(&output.stdout), true)
        .into_iter()
        .map(|(_, id, path)| (path, id))
        .collect();
    let mut unchanged = Vec::new();
    files.retain(|(id, path)| {
        let same = held.get(path) == Some(id);
        if same {
            unchanged.push(path.clone());
        }
        !same
    });
    Ok((unchanged, commit))
}

/// Asks GitHub about the commit of the submodule at `path` in `around`, at the address its project gives.
fn published(github: &GitHub, around: &Path, path: &str, commit: &str) -> Answer<()> {
    let settings = super::project::git(
        around,
        &[
            "config",
            "-z",
            "-f",
            ".gitmodules",
            "--get-regexp",
            r"^submodule\.",
        ],
    )
    .unwrap_or_default();
    let settings: Vec<(&str, &str)> = settings
        .split('\0')
        .filter_map(|line| line.split_once('\n'))
        .collect();
    let name = settings
        .iter()
        .find(|(key, value)| key.ends_with(".path") && *value == path)
        .and_then(|(key, _)| key.strip_suffix(".path"));
    let setting = |what: &str| {
        let key = format!("{}.{what}", name?);
        let found = settings.iter().rev().find(|(known, _)| *known == key)?;
        Some(found.1)
    };
    let address = setting("url").ok_or(
        ".gitmodules doesn't say where it comes from. Add its address there, then run it again.",
    )?;
    github.published(address, setting("branch"), commit)
}

/// `<mode> [<type>] <id>[ <stage>]\t<path>` lines of `ls-tree` and `ls-files -s`.
fn entries(git: &Git, args: &[&str]) -> Answer<Vec<(String, String, String)>> {
    Ok(from_lines(&git.list(args)?, args[0] == "ls-tree"))
}

fn from_lines(lines: &[String], from_tree: bool) -> Vec<(String, String, String)> {
    lines
        .iter()
        .filter_map(|line| {
            let (words, path) = line.split_once('\t')?;
            let mut words = words.split(' ');
            let mode = words.next()?.to_string();
            let id = words.nth(usize::from(from_tree))?.to_string();
            Some((mode, id, path.to_string()))
        })
        .collect()
}

fn zero_ended(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

/// The newest commit of this branch that `origin` has.
fn pushed_commit(git: &Git) -> Answer<Option<String>> {
    let Ok(head) = git.text(&["rev-parse", "-q", "--verify", "HEAD^{commit}"]) else {
        return Ok(None);
    };
    if git
        .text(&["for-each-ref", "--count=1", "refs/remotes/origin"])?
        .is_empty()
    {
        return Ok(None);
    }
    let own = git.text(&[
        "rev-list",
        "--boundary",
        "HEAD",
        "--not",
        "--remotes=origin",
    ])?;
    if own.is_empty() {
        return Ok(Some(head));
    }
    // A branch that took in the main one has several: the newest shares the most files.
    let mut newest = vec!["rev-list", "--no-walk=sorted", "--max-count=1"];
    let commits = own.lines().filter_map(|line| line.strip_prefix('-'));
    newest.extend(commits.take(500));
    if newest.len() == 3 {
        return Ok(None);
    }
    git.text(&newest).map(Some)
}

/// `origin` as an address that needs no sign-in, when the host is one that has them.
pub(super) fn public_address(origin: &str) -> Option<String> {
    let clean = super::super::without_credentials(origin.trim());
    if clean.starts_with("https://") {
        return Some(clean);
    }
    let rest = clean
        .strip_prefix("ssh://")
        .map(|rest| rest.replacen('/', ":", 1))
        .unwrap_or(clean);
    let (host, path) = rest.split_once(':')?;
    let host = host.rsplit('@').next()?;
    (host.contains('.') && !path.is_empty() && !path.starts_with(|c: char| c.is_ascii_digit()))
        .then(|| format!("https://{host}/{path}"))
}

impl Repo {
    /// What the box is missing of these files, as a git pack. `have` are commits it holds.
    pub(super) fn pack(&self, have: &[String]) -> Answer<Vec<u8>> {
        let shared = super::project::git(
            &self.dir,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
        )
        .ok_or("git can't find the project's files.")?;
        let git = Git {
            dir: &self.dir,
            // Packing reads no index.
            index: self.objects.with_file_name("no-index"),
            objects: self.objects.clone(),
            shared_objects: shared,
        };
        let mut wanted = format!("{}\n", self.commit);
        for commit in have {
            // One this computer no longer has can't be left out.
            if git.run(&["cat-file", "-e", commit], b"").is_ok() {
                wanted.push_str(&format!("^{commit}\n"));
            }
        }
        // These commits have no parents in common. Without `--shallow` git then packs every file
        // the box already has (105 MB instead of 92 KB for Ghostex).
        git.run(
            &[
                "pack-objects",
                "--revs",
                "--thin",
                "--shallow",
                "--stdout",
                "-q",
            ],
            wanted.as_bytes(),
        )
    }
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
