//! A worktree's files as they are now, ready to send: collected with git in a place of its own, so
//! the project's index, objects and history are never touched.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use ghostex_gx_cloud::run_files::{holds_a_key, kept_here};

use super::store::Answer;
use crate::platform::git_program::own_git_command;

/// A new file above this stays here: it is a build result or a recording git doesn't know yet.
const LARGE_NEW_FILE: u64 = 25 * 1024 * 1024;
/// No key file is larger.
const SCANNED_BYTES: u64 = 4 * 1024 * 1024;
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
}

struct Git<'a> {
    dir: &'a Path,
    index: PathBuf,
    objects: PathBuf,
    shared_objects: String,
}

impl Git<'_> {
    fn run(&self, args: &[&str], input: &[u8]) -> Answer<Vec<u8>> {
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
        let mut child = command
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
        Ok(self
            .run(args, b"")?
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect())
    }
}

impl Drop for Git<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.index);
    }
}

/// Collects the files of `worktree`. `store` is a private folder that stays between runs.
pub(super) fn collect(worktree: &Path, store: &Path) -> Answer<Source> {
    let mut source = Source::default();
    collect_repo(worktree, "", store, &mut source)?;
    if source.with_keys.is_empty() {
        return Ok(source);
    }
    Err(format!(
        "Nothing was sent: {} what looks like a real key. Take it out, or add the file to .gitignore, then run it again. (A made-up key in a test can be pushed first: files the project already shares aren't checked.)",
        match source.with_keys.as_slice() {
            [one] => format!("{one} holds"),
            many => format!("{} hold", many.join(", ")),
        }
    ))
}

fn collect_repo(dir: &Path, folder: &str, store: &Path, source: &mut Source) -> Answer<()> {
    let ask = |args: &[&str]| super::project::git(dir, args);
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
        } else if at_base != Some(&id) && mode != "120000" && looks_like_a_key(&dir.join(&path)) {
            source.with_keys.push(shown(&path));
        }
    }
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
        collect_repo(&dir.join(&path), &shown(&path), store, source)?;
    }
    Ok(())
}

fn looks_like_a_key(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() <= SCANNED_BYTES)
        && std::fs::read(path).is_ok_and(|bytes| holds_a_key(&bytes))
}

/// `<mode> [<type>] <id>[ <stage>]\t<path>` lines of `ls-tree` and `ls-files -s`.
fn entries(git: &Git, args: &[&str]) -> Answer<Vec<(String, String, String)>> {
    let from_tree = args[0] == "ls-tree";
    Ok(git
        .list(args)?
        .iter()
        .filter_map(|line| {
            let (words, path) = line.split_once('\t')?;
            let mut words = words.split(' ');
            let mode = words.next()?.to_string();
            let id = words.nth(usize::from(from_tree))?.to_string();
            Some((mode, id, path.to_string()))
        })
        .collect())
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
fn public_address(origin: &str) -> Option<String> {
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
