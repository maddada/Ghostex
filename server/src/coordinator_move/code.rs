//! The code of a worker that moves: each folder that holds work of its own, as one state of git,
//! and that state in a folder on the other computer.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, on the page that asked to merge Move Coordinator: "add a checkpoint checkbox here that says
//! \"Move all workers to the other machine,\" and it just moves them". A worker without the changes
//! it was working on isn't moved, so its commits and what it hasn't committed go along.
//!
//! CDXC:Coordinators 2026-12-30 WHY:
//! What isn't committed becomes one commit on top of the branch (`kept`), made through an index of
//! its own: the user's index, stash and branches are never touched, and the folder it leaves stays
//! as it is, a full copy. The two computers compare git's trees, never bytes: line ends differ on
//! Windows. Files that git ignores and private ones (`kept_here`) don't travel; the worker is told
//! their names.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use ghostex_gx_cloud::run_files::kept_here;
use serde::{Deserialize, Serialize};

use crate::platform::git_program::{git_command, own_git_command};

/// The most code one worker may bring.
pub(super) const MAX_BYTES: usize = 64 * 1024 * 1024;
/// How many commits the other computer is asked about when nothing here was ever pushed.
const ASKED_ABOUT: &str = "--max-count=500";
/// How deep a separate repository inside a folder is looked for.
const NESTED_DEPTH: usize = 4;
/// The most names of files the worker is told.
pub(super) const NAMED_AT_MOST: usize = 12;

/// One folder with work of a worker, as it was at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Place {
    /// The folder on the computer it is on.
    pub(super) path: String,
    pub(super) branch: String,
    /// The branch it is pushed to, such as `origin/fix/door`.
    pub(super) upstream: Option<String>,
    pub(super) head: String,
    /// `head`, or one commit more that holds what isn't committed.
    pub(super) kept: String,
    pub(super) tree: String,
    /// Commits the other computer may have, newest first.
    pub(super) known: Vec<String>,
    /// Files that stay, in words.
    pub(super) left_out: Vec<String>,
    /// Where it was before, on other computers.
    pub(super) was: Vec<Was>,
}

/// A folder on another computer that this one comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Was {
    pub(super) server_id: String,
    pub(super) path: String,
}

/// A [`Place`] on the computer it came to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Here {
    /// Its folder on the computer it came from.
    pub(super) there: String,
    pub(super) path: String,
    pub(super) branch: String,
    pub(super) head: String,
    pub(super) kept: String,
    /// What git makes of the folder here. Not always `kept`'s tree: Windows has no executable bit.
    pub(super) tree: String,
    /// This move made the folder, so it holds nothing but the copy.
    pub(super) made: bool,
    /// And its branch.
    pub(super) new_branch: bool,
    /// Why the folder it left here once doesn't go on, when this is a new one instead.
    pub(super) instead: String,
}

impl Here {
    /// What the computer that hands `place` over keeps of it: when it comes back, its folder there
    /// goes on if it is still exactly that.
    pub(super) fn left_behind(place: &Place) -> Self {
        Self {
            path: place.path.clone(),
            branch: place.branch.clone(),
            head: place.head.clone(),
            kept: place.kept.clone(),
            tree: place.tree.clone(),
            ..Self::default()
        }
    }
}

/// `git args` in `folder`, for what Ghostex looks up and keeps; its answer.
fn git(folder: &Path, args: &[&str]) -> std::result::Result<String, String> {
    run(own_git_command(folder, args), args, b"")
}

/// The same for a command that writes the user's files: with the project's own filters.
fn git_writes(folder: &Path, args: &[&str]) -> std::result::Result<String, String> {
    git_writes_named(folder, args, &[])
}

/// And one that reads which files it is about.
fn git_writes_named(
    folder: &Path,
    args: &[&str],
    names: &[&str],
) -> std::result::Result<String, String> {
    let mut all = Vec::new();
    if cfg!(windows) {
        all.extend(["-c", "core.longpaths=true"]);
    }
    all.extend_from_slice(args);
    run(git_command(folder, &all), args, names.join("\0").as_bytes())
}

fn run(
    mut command: std::process::Command,
    args: &[&str],
    input: &[u8],
) -> std::result::Result<String, String> {
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("git didn't start: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("git has no input")?;
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child
        .wait_with_output()
        .map_err(|error| format!("git didn't finish: {error}"))?;
    let _ = writer.join();
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "git {} failed: {}",
        args.first().unwrap_or(&""),
        said.trim().lines().last().unwrap_or("no reason given")
    ))
}

/// The parts of a `-z` answer.
fn parts(answer: &str) -> impl Iterator<Item = &str> {
    answer.split('\0').filter(|part| !part.is_empty())
}

/// The letters and names of a `--name-status -z` answer.
fn pairs(answer: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut parts = parts(answer);
    std::iter::from_fn(move || Some((parts.next()?, parts.next()?)))
}

/// A temporary index beside the real one, gone with this.
struct Index(PathBuf);

impl Index {
    fn copy_of(folder: &Path) -> std::result::Result<Self, String> {
        let index = Self(std::env::temp_dir().join(format!(
            "ghostex-move-index-{}-{}",
            std::process::id(),
            crate::components::unique()
        )));
        let real = git_path(folder, "index")?;
        // From the real one, git looks only at files that changed.
        if real.exists() {
            std::fs::copy(&real, &index.0).map_err(|error| error.to_string())?;
        }
        Ok(index)
    }

    fn git(
        &self,
        folder: &Path,
        args: &[&str],
        input: &[u8],
    ) -> std::result::Result<String, String> {
        let mut command = own_git_command(folder, args);
        command.env("GIT_INDEX_FILE", &self.0);
        run(command, args, input)
    }

    fn git_writes(
        &self,
        folder: &Path,
        args: &[&str],
        names: &[&str],
    ) -> std::result::Result<String, String> {
        let mut all = Vec::new();
        if cfg!(windows) {
            all.extend(["-c", "core.longpaths=true"]);
        }
        all.extend_from_slice(args);
        let mut command = git_command(folder, &all);
        command.env("GIT_INDEX_FILE", &self.0);
        run(command, args, names.join("\0").as_bytes())
    }

    /// Takes the files `names` out: each as `commit` has it, or not at all.
    fn without(
        &self,
        folder: &Path,
        names: &[&str],
        commit: &str,
    ) -> std::result::Result<(), String> {
        if names.is_empty() {
            return Ok(());
        }
        let args = [
            "--literal-pathspecs",
            "reset",
            "-q",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
            commit,
        ];
        self.git(folder, &args, names.join("\0").as_bytes())
            .map(|_| ())
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn git_path(folder: &Path, name: &str) -> std::result::Result<PathBuf, String> {
    git(
        folder,
        &["rev-parse", "--path-format=absolute", "--git-path", name],
    )
    .map(PathBuf::from)
}

/// The files in `folder` that changed since its last commit, and whether git knows each.
fn changed(folder: &Path) -> std::result::Result<Vec<(String, bool)>, String> {
    // Version 2 starts no line with a space, which `run` trims from the first one.
    let args = [
        "status",
        "--porcelain=v2",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ];
    let status = git(folder, &args)?;
    let entry = |entry: &str| {
        let fields = match entry.chars().next()? {
            '1' => 9,
            'u' => 11,
            '?' => 2,
            _ => return None,
        };
        let name = entry.splitn(fields, ' ').nth(fields - 1)?;
        // `1 A.` and `1 .A` (`git add -N`): new, and only told to git.
        let is_new = entry.get(2..4).is_some_and(|how| how.contains('A'));
        let known = fields != 2 && !is_new;
        Some((name.to_string(), known))
    };
    Ok(parts(&status).filter_map(entry).collect())
}

/// The work in `folder`; `None` when all of it is on the remote's default branch, or it only looks
/// at a commit that was pushed. `works_in`: its worker does, so it goes along either way. An error is
/// why it can't go now.
pub(super) fn look(folder: &Path, works_in: bool) -> std::result::Result<Option<Place>, String> {
    let name = name_of(folder);
    let head = git(folder, &["rev-parse", "--verify", "HEAD^{commit}"])
        .map_err(|_| format!("{name} has no commit yet"))?;
    for (file, what) in [
        ("MERGE_HEAD", "a merge is open"),
        ("rebase-merge", "a rebase is open"),
        ("rebase-apply", "a rebase is open"),
        ("CHERRY_PICK_HEAD", "a cherry-pick is open"),
        ("REVERT_HEAD", "a revert is open"),
        ("BISECT_LOG", "a bisect is open"),
        ("index.lock", "git is at work, or left its lock,"),
    ] {
        if git_path(folder, file)?.exists() {
            return Err(format!("{what} in {name}"));
        }
    }
    if !git(folder, &["ls-files", "-u"])?.is_empty() {
        return Err(format!("{name} has conflicts"));
    }
    let changed = changed(folder)?;
    let branch = git(folder, &["symbolic-ref", "-q", "--short", "HEAD"]);
    if changed.is_empty() && !works_in {
        let merged = [
            "merge-base",
            "--is-ancestor",
            "HEAD",
            "refs/remotes/origin/HEAD",
        ];
        if git(folder, &merged).is_ok() || (branch.is_err() && is_pushed(folder)) {
            return Ok(None);
        }
    }
    let Ok(branch) = branch else {
        return Err(format!("{name} is on no branch"));
    };
    let known = known_elsewhere(folder)?;
    needs_no_filter(folder, &known, &changed)?;
    let inner = nested(folder)?;
    let upstream = [
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{upstream}",
    ];
    Ok(Some(Place {
        path: folder.to_string_lossy().into_owned(),
        branch,
        upstream: git(folder, &upstream).ok().filter(|name| !name.is_empty()),
        head,
        known,
        left_out: left_out(folder, &changed, &inner),
        ..Place::default()
    }))
}

/// Whether a remote has the commit `folder` is on.
fn is_pushed(folder: &Path) -> bool {
    let on = [
        "for-each-ref",
        "--count=1",
        "--contains=HEAD",
        "refs/remotes",
    ];
    git(folder, &on).is_ok_and(|on| !on.is_empty())
}

pub(super) fn name_of(folder: &Path) -> String {
    folder
        .file_name()
        .map_or_else(|| folder.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned()
}

/// Commits under the ones that only this computer has. Without a remote, the newest ones: the other
/// computer may have the project from somewhere else.
fn known_elsewhere(folder: &Path) -> std::result::Result<Vec<String>, String> {
    let lines = |answer: String| answer.lines().map(str::to_string).collect::<Vec<_>>();
    let remote = git(folder, &["for-each-ref", "--count=1", "refs/remotes"])?;
    if remote.is_empty() {
        return git(folder, &["rev-list", ASKED_ABOUT, "HEAD"]).map(lines);
    }
    let own = git(
        folder,
        &["rev-list", "--boundary", "HEAD", "--not", "--remotes"],
    )?;
    if own.is_empty() {
        return git(folder, &["rev-parse", "HEAD"]).map(lines);
    }
    let below = own.lines().filter_map(|line| line.strip_prefix('-'));
    Ok(below.take(500).map(str::to_string).collect())
}

/// Files that git changes on their way in, such as Git LFS's: what is in git is only a note of where
/// the file is, and that place may be this computer alone.
fn needs_no_filter(
    folder: &Path,
    known: &[String],
    changed: &[(String, bool)],
) -> std::result::Result<(), String> {
    let mut names: Vec<String> = changed.iter().map(|(name, _)| name.clone()).collect();
    if let Some(base) = known.first() {
        let committed = git(folder, &["diff", "--name-only", "-z", base, "HEAD"])?;
        names.extend(parts(&committed).map(str::to_string));
    }
    if names.is_empty() {
        return Ok(());
    }
    let input = names.join("\0");
    let args = ["check-attr", "-z", "--stdin", "filter"];
    let answer = run(own_git_command(folder, &args), &args, input.as_bytes())?;
    let fields: Vec<&str> = answer.split('\0').collect();
    let filtered = fields
        .chunks(3)
        .find(|file| matches!(file, [_, _, value] if !matches!(*value, "unspecified" | "unset")));
    match filtered {
        Some([file, _, "lfs"]) => Err(format!(
            "{file} is a Git LFS file, and nobody can tell whether it is uploaded"
        )),
        Some([file, ..]) => Err(format!("git changes {file} with a filter")),
        _ => Ok(()),
    }
}

/// Folders that are made again, where no repository of anyone's work is.
const SKIPPED: &[&str] = &["node_modules", "target", ".git", ".venv", "dist", "build"];

/// The repositories inside `folder`, submodules and separate ones git ignores, by where they are and
/// their commit. Each must hold nothing that is only here.
fn nested(folder: &Path) -> std::result::Result<Vec<String>, String> {
    fn find(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let real = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if !real || SKIPPED.iter().any(|skipped| name == *skipped) {
                continue;
            }
            if entry.path().join(".git").exists() {
                found.push(entry.path());
            }
            if depth > 1 {
                find(&entry.path(), depth - 1, found);
            }
        }
    }
    let mut found = Vec::new();
    find(folder, NESTED_DEPTH, &mut found);
    let mut named = Vec::new();
    for inner in found {
        let shown = inner.strip_prefix(folder).unwrap_or(&inner).display();
        if !changed(&inner)?.is_empty() {
            return Err(format!("{shown} is a repository of its own with changes"));
        }
        // One without a remote was made here.
        if !is_pushed(&inner) {
            return Err(format!(
                "{shown} is a repository of its own with commits that aren't pushed"
            ));
        }
        let commit = git(&inner, &["rev-parse", "--short=10", "HEAD"])?;
        named.push(format!("{shown} (a repository of its own, at {commit})"));
    }
    Ok(named)
}

/// Private files that changed, by name.
fn private(changed: &[(String, bool)]) -> Vec<&str> {
    let private = changed
        .iter()
        .filter(|(name, known)| kept_here(name, *known).is_some());
    private.map(|(name, _)| name.as_str()).collect()
}

/// What of `folder` stays, in words: private files, and those git ignores or hides.
fn left_out(folder: &Path, changed: &[(String, bool)], inner: &[String]) -> Vec<String> {
    let mut stay: Vec<String> = private(changed)
        .into_iter()
        .map(|name| format!("{name} (private)"))
        .collect();
    if stay.len() > NAMED_AT_MOST {
        let more = stay.len() - NAMED_AT_MOST;
        stay.truncate(NAMED_AT_MOST);
        stay.push(format!("{more} more private files"));
    }
    let hidden = crate::worktree_sessions::worktree_hidden_work(&folder.to_string_lossy());
    stay.extend(hidden.flatten().map(|hidden| hidden.describe()));
    stay.extend(inner.iter().take(NAMED_AT_MOST).cloned());
    stay
}

/// The name of the hidden ref that keeps the state of `folder` from git's clean-up.
fn kept_ref(folder: &str) -> String {
    use sha2::Digest as _;
    let hash = hex::encode(sha2::Sha256::digest(folder.as_bytes()));
    format!("refs/ghostex/moved/{}", &hash[..16])
}

/// The tree of `folder` as it is now, without its private changes.
fn tree_now(folder: &Path) -> std::result::Result<String, String> {
    let changed = changed(folder)?;
    let index = Index::copy_of(folder)?;
    index.git(folder, &["add", "-A", "--", ":/"], b"")?;
    index.without(folder, &private(&changed), "HEAD")?;
    index.git(folder, &["write-tree"], b"")
}

/// The same for a folder whose files are at `commit` already, compared with that.
fn tree_since(folder: &Path, commit: &str) -> std::result::Result<String, String> {
    let index = Index::copy_of(folder)?;
    index.git(folder, &["read-tree", commit], b"")?;
    index.git(folder, &["add", "-A", "--", ":/"], b"")?;
    let args = [
        "diff-index",
        "--cached",
        "--no-renames",
        "--name-status",
        "-z",
        commit,
    ];
    let changed = index.git(folder, &args, b"")?;
    let changed = pairs(&changed).map(|(how, name)| (name.to_string(), how != "A"));
    let changed: Vec<(String, bool)> = changed.collect();
    index.without(folder, &private(&changed), commit)?;
    index.git(folder, &["write-tree"], b"")
}

/// Takes the state of `place` now: its commits, and what isn't committed as one commit more.
pub(super) fn take(place: &mut Place) -> std::result::Result<(), String> {
    let folder = PathBuf::from(&place.path);
    let was = std::mem::take(&mut place.was);
    // It is asked for because it goes along.
    *place = look(&folder, true)?.ok_or("its folder has nothing to bring")?;
    place.was = was;
    place.tree = tree_now(&folder)?;
    let committed = git(&folder, &["rev-parse", &format!("{}^{{tree}}", place.head)])?;
    place.kept = if committed == place.tree {
        place.head.clone()
    } else {
        let args = [
            "commit-tree",
            &place.tree,
            "-p",
            &place.head,
            "-m",
            "Not committed when Ghostex moved this worker",
        ];
        let mut command = own_git_command(&folder, &args);
        // The same files give the same commit, however often they are taken.
        command
            .env("GIT_AUTHOR_NAME", "Ghostex")
            .env("GIT_AUTHOR_EMAIL", "ghostex@localhost")
            .env("GIT_COMMITTER_NAME", "Ghostex")
            .env("GIT_COMMITTER_EMAIL", "ghostex@localhost")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
        run(command, &args, b"")?
    };
    git(
        &folder,
        &["update-ref", &kept_ref(&place.path), &place.kept],
    )?;
    Ok(())
}

/// Whether the folder is still exactly what was taken.
pub(super) fn is_unchanged(place: &Place) -> bool {
    let folder = Path::new(&place.path);
    let head = git(folder, &["rev-parse", "--verify", "HEAD^{commit}"]);
    let branch = git(folder, &["symbolic-ref", "-q", "--short", "HEAD"]);
    head.as_deref() == Ok(place.head.as_str())
        && branch.as_deref() == Ok(place.branch.as_str())
        && tree_now(folder).as_deref() == Ok(place.tree.as_str())
}

/// Those of `commits` this repository has.
pub(super) fn has(repository: &Path, commits: &[String]) -> Vec<String> {
    let input: String = commits.iter().map(|commit| format!("{commit}\n")).collect();
    let args = ["cat-file", "--batch-check=%(objectname) %(objecttype)"];
    let answer = run(own_git_command(repository, &args), &args, input.as_bytes());
    answer
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_suffix(" commit"))
        .map(str::to_string)
        .collect()
}

/// The commits of `place` that the other computer, which has `have`, is missing. None when it has
/// all of them.
pub(super) fn bundle(place: &Place, have: &[String]) -> std::result::Result<Vec<u8>, String> {
    let folder = Path::new(&place.path);
    let have = has(folder, have);
    if have.is_empty() {
        return Err(format!(
            "it doesn't have the commit {} builds on",
            name_of(folder)
        ));
    }
    let without: Vec<String> = have.iter().map(|commit| format!("^{commit}")).collect();
    let mut count = vec!["rev-list", "--count", place.kept.as_str()];
    count.extend(without.iter().map(String::as_str));
    if git(folder, &count)? == "0" {
        return Ok(Vec::new());
    }
    let file = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    let path = file.path().to_string_lossy().into_owned();
    let reference = kept_ref(&place.path);
    let mut args = vec!["bundle", "create", "-q", &path, &reference];
    args.extend(without.iter().map(String::as_str));
    git(folder, &args)?;
    std::fs::read(&path).map_err(|error| error.to_string())
}

/// Puts the commits of `place` into the repository here, where no clean-up takes them.
pub(super) fn unpack(
    repository: &Path,
    place: &Place,
    bundle: &[u8],
) -> std::result::Result<(), String> {
    if !bundle.is_empty() {
        let mut file = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
        file.write_all(bundle).map_err(|error| error.to_string())?;
        file.flush().map_err(|error| error.to_string())?;
        let path = file.path().to_string_lossy().into_owned();
        git(repository, &["bundle", "unbundle", &path])?;
    }
    git(
        repository,
        &["update-ref", &kept_ref(&place.path), &place.kept],
    )?;
    let tree = git(
        repository,
        &["rev-parse", &format!("{}^{{tree}}", place.kept)],
    )?;
    match tree == place.tree {
        true => Ok(()),
        false => Err("its commits didn't come whole".to_string()),
    }
}

/// A name for its branch that nothing here has: its own with the computer it comes from.
fn free_branch(repository: &Path, wanted: &str, from: &str) -> String {
    let taken = |name: &str| {
        let path = repository.to_string_lossy();
        crate::worktree_sessions::worktree_branch_exists(&path, name)
            || crate::worktree_sessions::worktree_branch_namespace_blocker(&path, name).is_some()
    };
    let from = crate::worktree_sessions::worktree_rename_folder_slug(from).to_lowercase();
    let mut names = std::iter::once(format!("{wanted}-from-{from}"))
        .chain((2..100).map(|number| format!("{wanted}-from-{from}-{number}")));
    names.find(|name| !taken(name)).unwrap_or_else(|| {
        let suffix = crate::worktree_sessions::create_temp_branch_suffix();
        format!("{wanted}-{suffix}")
    })
}

/// Makes a worktree for `place` beside the project at `project`, on its branch. `beside`: the folder
/// it left here once was changed since, so it gets a branch with a name of its own next to that.
pub(super) fn make(
    project: &Path,
    place: &Place,
    from: &str,
    beside: bool,
) -> std::result::Result<Here, String> {
    use crate::worktree_sessions as worktrees;
    let at = project.to_string_lossy();
    let mut branch = place.branch.clone();
    let mut exists = worktrees::worktree_branch_exists(&at, &branch);
    if exists && beside {
        branch = free_branch(project, &place.branch, from);
        exists = false;
    }
    if let Some(blocker) = worktrees::worktree_branch_namespace_blocker(&at, &branch) {
        return Err(format!("a branch called {blocker} is there already"));
    }
    let local = format!("refs/heads/{branch}");
    if exists {
        // One that is only behind goes on; git itself refuses one that is checked out.
        let behind = ["merge-base", "--is-ancestor", &local, &place.head];
        git(project, &behind)
            .map_err(|_| format!("the branch {branch} has other commits there"))?;
    }
    let slug = worktrees::worktree_rename_folder_slug(branch.rsplit('/').next().unwrap_or(&branch));
    let slug = match slug.is_empty() {
        true => worktrees::create_temp_branch_suffix(),
        false => slug,
    };
    let parent = worktrees::worktree_parent_directory(project);
    let folder = std::iter::once(slug.clone())
        .chain((2..100).map(|number| format!("{slug}-{number}")))
        .map(|name| parent.join(worktrees::worktree_directory_name(&name_of(project), &name)))
        .find(|folder| !folder.exists())
        .ok_or("there is no free folder for it")?;
    let path = folder.to_string_lossy().into_owned();
    let added = match exists {
        true => git_writes(project, &["worktree", "add", &path, &branch]),
        false => git_writes(
            project,
            &[
                "worktree",
                "add",
                "--no-track",
                "-b",
                &branch,
                &path,
                &place.head,
            ],
        ),
    };
    added.map_err(|error| match exists && error.contains("already") {
        true => format!("the branch {branch} is open in another folder there"),
        false => error,
    })?;
    crate::session_git_status::invalidate_git_caches_for_path(&at, true);
    if let Some(upstream) = &place.upstream {
        // Only where that remote has it already.
        let _ = git(&folder, &["branch", "-q", "--set-upstream-to", upstream]);
    }
    let made = Here {
        path,
        branch,
        head: match exists {
            true => git(project, &["rev-parse", &local])?,
            false => place.head.clone(),
        },
        made: true,
        new_branch: !exists,
        ..Here::default()
    };
    let filled = tree_now(&folder).and_then(|tree| {
        let kept = made.head.clone();
        bring_to(
            &Here {
                kept,
                tree,
                ..made.clone()
            },
            place,
        )
    });
    // Or the next try finds its branch open in another folder.
    filled.inspect_err(|_| take_away(project, &made))
}

/// What changes in a folder from one commit to another.
struct Change {
    before: String,
    after: String,
    /// Files only `after` has.
    added: Vec<String>,
    /// Files both have, and not the same.
    other: Vec<String>,
    /// Files only `before` has.
    gone: Vec<String>,
}

impl Change {
    fn between(folder: &Path, before: &str, after: &str) -> std::result::Result<Self, String> {
        let mut change = Self {
            before: before.to_string(),
            after: after.to_string(),
            added: Vec::new(),
            other: Vec::new(),
            gone: Vec::new(),
        };
        let args = [
            "diff-tree",
            "-r",
            "--no-renames",
            "--name-status",
            "-z",
            before,
            after,
        ];
        for (how, name) in pairs(&git(folder, &args)?) {
            let names = match how {
                "A" => &mut change.added,
                "D" => &mut change.gone,
                _ => &mut change.other,
            };
            names.push(name.to_string());
        }
        Ok(change)
    }

    /// A file of the user's that this would overwrite.
    ///
    /// CDXC:Coordinators 2026-12-30 WHY:
    /// git refuses to overwrite a file it doesn't know, but not one it ignores: that one was
    /// replaced without a word (tried with git 2.56.1). A private file isn't compared before.
    fn in_its_way(&self, folder: &Path) -> std::result::Result<Option<String>, String> {
        for name in &self.added {
            // The name itself, and a file where one of its folders goes.
            for part in Path::new(name).ancestors() {
                let part = part.to_string_lossy();
                let there = std::fs::symlink_metadata(folder.join(&*part));
                let is_its_folder = there.as_ref().is_ok_and(|it| it.is_dir()) && part != *name;
                let goes = self.gone.iter().any(|gone| **gone == *part);
                if there.is_ok() && !is_its_folder && !goes {
                    return Ok(Some(part.into_owned()));
                }
            }
        }
        let changed = changed(folder)?;
        let is_replaced = |name: &&str| self.other.iter().chain(&self.gone).any(|it| it == name);
        let private = private(&changed).into_iter().find(is_replaced);
        Ok(private.map(str::to_string))
    }

    /// Makes the files of `folder`, which are those of `before`, the ones of `after`.
    fn write(&self, folder: &Path) -> std::result::Result<(), String> {
        // An index of its own keeps the real one untouched if this has to be taken back.
        let index = Index::copy_of(folder)?;
        index.git(folder, &["read-tree", &self.before], b"")?;
        let _ = index.git(folder, &["update-index", "-q", "--refresh"], b"");
        let args = ["read-tree", "-m", "-u", &self.before, &self.after];
        index.git_writes(folder, &args, &[]).map(|_| ())
    }

    /// Takes back what `write` did, however far it came. A file that holds anything else than what it
    /// wrote was changed by someone meanwhile, or is half written: it stays, and the error names it.
    fn take_back(&self, folder: &Path) -> std::result::Result<(), String> {
        let index = Index::copy_of(folder)?;
        index.git(folder, &["read-tree", &self.after], b"")?;
        let _ = index.git(folder, &["update-index", "-q", "--refresh"], b"");
        let differ = index.git(folder, &["diff-files", "--name-only", "-z"], b"")?;
        let differ: std::collections::HashSet<&str> = parts(&differ).collect();
        for name in self
            .added
            .iter()
            .filter(|name| !differ.contains(name.as_str()))
        {
            let file = folder.join(name);
            let gone = std::fs::remove_file(&file);
            // The folders it was alone in. One with anything else in it stays.
            let mut above = file.parent().filter(|_| gone.is_ok());
            while let Some(at) = above.filter(|at| *at != folder && at.starts_with(folder)) {
                above = std::fs::remove_dir(at).ok().and_then(|()| at.parent());
            }
        }
        let other = self.other.iter().map(String::as_str);
        let gone = self.gone.iter().map(String::as_str);
        let written: Vec<&str> = other
            .filter(|name| !differ.contains(name))
            .chain(gone.filter(|name| std::fs::symlink_metadata(folder.join(name)).is_err()))
            .collect();
        index.git(folder, &["read-tree", &self.before], b"")?;
        let args = ["checkout-index", "-f", "-q", "-z", "--stdin"];
        index.git_writes(folder, &args, &written)?;

        let _ = index.git(folder, &["update-index", "-q", "--refresh"], b"");
        let differ = index.git(folder, &["diff-files", "--name-only", "-z"], b"")?;
        let was = |name: &&str| self.other.iter().chain(&self.gone).any(|it| it == name);
        let other: Vec<&str> = parts(&differ).filter(was).collect();
        let new = self.added.iter().map(String::as_str);
        let new = new.filter(|name| std::fs::symlink_metadata(folder.join(name)).is_ok());
        let new: Vec<&str> = new.collect();
        let mut left = Vec::new();
        if !other.is_empty() {
            let (names, before) = (other.join(", "), &self.before);
            left.push(format!(
                "{names} hold something else now, and what they held is in the commit {before}"
            ));
        }
        if !new.is_empty() {
            left.push(format!("{} weren't there before", new.join(", ")));
        }
        match left.is_empty() {
            true => Ok(()),
            false => Err(left.join("; ")),
        }
    }
}

/// The index of `folder` as its last commit is: what wasn't committed isn't committed.
fn at_its_commit(folder: &Path) -> std::result::Result<(), String> {
    git(folder, &["read-tree", "HEAD"])?;
    let _ = git(folder, &["update-index", "-q", "--refresh"]);
    Ok(())
}

/// Brings the folder `here` to the state of `place`, when it is still as `here` says, and answers
/// what it is then. A file of its own that would be overwritten, or anything that goes wrong, is an
/// error, and the folder is as it was.
pub(super) fn bring_to(here: &Here, place: &Place) -> std::result::Result<Here, String> {
    let folder = PathBuf::from(&here.path);
    let name = name_of(&folder);
    let head = git(&folder, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    if git(&folder, &["symbolic-ref", "-q", "--short", "HEAD"])? != here.branch {
        return Err(format!("{name} is on another branch here"));
    }
    let tree = tree_now(&folder)?;
    let mut now = Here {
        there: place.path.clone(),
        head: place.head.clone(),
        kept: place.kept.clone(),
        ..here.clone()
    };
    if head == place.head && place.kept == here.kept && tree == here.tree {
        if tree_since(&folder, &place.kept)? != place.tree {
            return Err("its files don't fit this computer's disk".to_string());
        }
        return Ok(now);
    }
    if head != here.head || tree != here.tree {
        return Err(format!("{name} was changed here since"));
    }
    let change = Change::between(&folder, &here.kept, &place.kept)?;
    if let Some(file) = change.in_its_way(&folder)? {
        return Err(format!("{name} has a {file} of its own here"));
    }
    let mut index_changed = false;
    let saved_index = Index::copy_of(&folder)?;
    let brought = change.write(&folder).and_then(|()| {
        // Two names that differ only in capitals are one file on a Mac and on Windows.
        if tree_since(&folder, &place.kept)? != place.tree {
            return Err("its files don't fit this computer's disk".to_string());
        }
        let args = [
            "update-ref",
            "-m",
            "Moved by Ghostex",
            "HEAD",
            &place.head,
            &head,
        ];
        git(&folder, &args)?;
        index_changed = true;
        at_its_commit(&folder)?;
        tree_now(&folder)
    });
    match brought {
        Ok(tree) => {
            now.tree = tree;
            Ok(now)
        }
        Err(error) => {
            // The branch goes back also when a file didn't.
            let files = change.take_back(&folder);
            let branch = git(&folder, &["update-ref", "HEAD", &head]);
            let index = if index_changed && saved_index.0.exists() {
                git_path(&folder, "index").and_then(|real| {
                    std::fs::copy(&saved_index.0, real)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                })
            } else {
                Ok(())
            };
            let back = files.and(branch.map(|_| ())).and(index);
            Err(match back {
                Ok(()) => error,
                Err(why) => format!("{error}, and not all of {name} could be put back: {why}"),
            })
        }
    }
}

/// Programs that only stand in a folder and do nothing to it.
const STAND_STILL: &[&str] = &[
    "bash", "zsh", "fish", "sh", "dash", "nu", "pwsh", "tmux", "zmx", "login",
];

/// A command that still works in one of `folders`: it cut itself loose from its chat, or is
/// someone else's. Windows can't be asked.
#[cfg(target_os = "linux")]
pub(super) fn still_works_in(folders: &[&Path]) -> Option<String> {
    let folders: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .collect();
    let own = std::process::id().to_string();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let pid = entry.file_name().to_string_lossy().into_owned();
        if pid == own || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(at) = std::fs::read_link(entry.path().join("cwd")) else {
            continue;
        };
        if !folders.iter().any(|folder| at.starts_with(folder)) {
            continue;
        }
        let name = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        let name = name.trim();
        if !name.is_empty() && !STAND_STILL.contains(&name) {
            return Some(name.to_string());
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub(super) fn still_works_in(folders: &[&Path]) -> Option<String> {
    let folders: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .collect();
    let own = i64::from(std::process::id());
    let list = std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,comm="])
        .output()
        .ok()?;
    for line in String::from_utf8_lossy(&list.stdout).lines() {
        let Some((pid, command)) = line.trim().split_once(' ') else {
            continue;
        };
        let Some(pid) = pid.parse::<i64>().ok().filter(|pid| *pid != own) else {
            continue;
        };
        let name = name_of(Path::new(command.trim()));
        let name = name.trim_start_matches('-');
        if STAND_STILL.contains(&name) {
            continue;
        }
        let at = crate::zmx::process_context(pid).map(|(at, _)| at);
        if at.is_some_and(|at| folders.iter().any(|folder| at.starts_with(folder))) {
            return Some(name.to_string());
        }
    }
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn still_works_in(_folders: &[&Path]) -> Option<String> {
    None
}

/// Removes a folder this move made and nobody used: its worker stayed where it was.
pub(super) fn remove(repository: &Path, here: &Here) {
    let folder = Path::new(&here.path);
    let untouched = here.made
        && git(folder, &["rev-parse", "HEAD"]).as_deref() == Ok(here.head.as_str())
        && tree_now(folder).as_deref() == Ok(here.tree.as_str());
    if untouched {
        take_away(repository, here);
    }
}

/// Removes the worktree `here` and the branch made for it.
fn take_away(repository: &Path, here: &Here) {
    let removed = git_writes(
        repository,
        &["worktree", "remove", "--force", "--", &here.path],
    );
    if removed.is_ok() && here.new_branch {
        // Exactly the commit it was made for, or it stays.
        let branch = format!("refs/heads/{}", here.branch);
        let _ = git(repository, &["update-ref", "-d", &branch, &here.head]);
    }
}

/// The bundles of `places`, in their order, small enough to travel.
pub(super) fn bundles(
    places: &[Place],
    have: &[String],
) -> std::result::Result<Vec<Vec<u8>>, String> {
    let mut all = Vec::new();
    for place in places {
        all.push(bundle(place, have)?);
    }
    match all.iter().map(Vec::len).sum::<usize>() > MAX_BYTES {
        true => Err("its code is over 64 MB".to_string()),
        false => Ok(all),
    }
}

/// The local branches of `made` that nothing else has: not one of `places`, and not pushed.
pub(super) fn other_branches<'a>(
    repository: &Path,
    made: impl Iterator<Item = &'a String>,
    places: &[Place],
) -> Vec<String> {
    let only_here = |branch: &&String| {
        let local = format!("refs/heads/{branch}");
        let own = ["rev-list", "--count", &local, "--not", "--remotes"];
        !places.iter().any(|place| place.branch == **branch)
            && git(repository, &own).is_ok_and(|count| count != "0")
    };
    made.filter(only_here)
        .take(NAMED_AT_MOST)
        .cloned()
        .collect()
}

/// The checkout `folder` is in, by its real path.
pub(super) fn root(folder: &Path) -> Option<PathBuf> {
    let root = git(folder, &["rev-parse", "--show-toplevel"]).ok()?;
    std::fs::canonicalize(root).ok()
}

pub(super) fn branch_of(folder: &Path) -> Option<String> {
    git(folder, &["symbolic-ref", "-q", "--short", "HEAD"]).ok()
}

/// How many commits were made on what is checked out in `folder` since `began` that no remote has
/// and none of `places` brings along.
pub(super) fn only_here(
    folder: &Path,
    began: std::time::SystemTime,
    places: &[Place],
) -> std::result::Result<usize, String> {
    let began = began.duration_since(std::time::UNIX_EPOCH);
    let since = format!("--max-age={}", began.map_or(0, |at| at.as_secs()));
    let along: Vec<String> = places.iter().map(|place| place.head.clone()).collect();
    let along = has(folder, &along);
    let mut args = vec!["rev-list", "--count", &since, "HEAD", "--not", "--remotes"];
    args.extend(along.iter().map(String::as_str));
    let count = git(folder, &args)?;
    count.parse().map_err(|_| format!("git answered {count}"))
}

/// Whether `folder` is a checkout of the same repository as the project at `project`.
pub(super) fn is_of(folder: &Path, project: &Path) -> bool {
    let common = |at: &Path| {
        let path = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let path = git(at, &path).ok()?;
        std::fs::canonicalize(path).ok()
    };
    common(folder).is_some_and(|its| Some(its) == common(project))
}

/// Why a separate repository can't be left behind: it holds work that is nowhere else.
pub(super) fn holds_more(folder: &Path) -> std::result::Result<(), String> {
    if changed(folder)?.is_empty() && is_pushed(folder) {
        return Ok(());
    }
    Err(format!(
        "{} is a repository of its own with work that isn't pushed",
        name_of(folder)
    ))
}

/// How many stashes were made on the branch of `place`.
pub(super) fn stashes(place: &Place) -> usize {
    let list = git(Path::new(&place.path), &["stash", "list", "--format=%gs"]);
    let on = format!("n {}:", place.branch);
    let list = list.unwrap_or_default();
    list.lines().filter(|line| line.contains(&on)).count()
}

#[cfg(test)]
#[path = "code_tests.rs"]
mod tests;
