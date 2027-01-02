//! Getting the newest `main` without ever losing anything local.

use std::path::Path;
use std::process::Command;

use crate::bail;
use crate::util::{output, root, Res};

const BRANCH: &str = "main";
const NEWEST: &str = "refs/remotes/origin/main";
/// A library the desktop app is not built from, so work in it stops nothing.
const PHONE_APP: &str = "apps/mobile/app";

pub struct News {
    pub head: String,
    pub newest: String,
}

impl News {
    /// What is new, for the user.
    pub fn line(&self, installed: Option<&str>) -> String {
        // The installed app may be older than this folder, or newer when it was built elsewhere.
        let from = installed
            .filter(|installed| is_in(root(), installed, &self.newest))
            .unwrap_or(&self.head);
        let count =
            git(&["rev-list", "--count", &format!("{from}..{}", self.newest)]).unwrap_or_default();
        let name = name(&self.newest);
        match count.as_str() {
            "" | "0" => format!("Newest: {name}."),
            "1" => format!("1 new commit. Newest: {name}."),
            _ => format!("{count} new commits. Newest: {name}."),
        }
    }
}

/// Git in English, so its answers can be read, and never waiting for something typed.
fn git_in(folder: &Path, args: &[&str]) -> Res<String> {
    let out = output(
        Command::new("git")
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .arg("-C")
            .arg(folder)
            .args(args),
    )?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

fn git(args: &[&str]) -> Res<String> {
    git_in(root(), args)
}

pub fn head() -> Res<String> {
    git(&["rev-parse", "HEAD"])
}

fn is_in(folder: &Path, commit: &str, other: &str) -> bool {
    git_in(folder, &["merge-base", "--is-ancestor", commit, other]).is_ok()
}

/// "15.1.0 (7b04ea22ae, 1 Jan 3:02 AM)": the version a commit's package.json names, and when it landed.
pub fn name(commit: &str) -> String {
    let version = git(&["show", &format!("{commit}:package.json")])
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|package| package["version"].as_str().map(str::to_string))
        .unwrap_or_else(|| "Ghostex".into());
    let short: String = commit.chars().take(10).collect();
    let when = git(&[
        "log",
        "-1",
        "--format=%cd",
        "--date=format-local:%d %b %I:%M %p",
        commit,
    ])
    .map(|when| format!(", {}", when.trim_start_matches('0')).replace(" 0", " "))
    .unwrap_or_default();
    format!("{version} ({short}{when})")
}

/// Fetches main, after making sure this checkout can move to it. Changes nothing in the folder.
pub fn look() -> Res<News> {
    let branch = git(&["symbolic-ref", "--short", "-q", "HEAD"]).unwrap_or_default();
    if branch != BRANCH {
        let on = if branch.is_empty() {
            "no branch".to_string()
        } else {
            format!("the branch {branch}")
        };
        bail!("This folder is on {on}, and cargo up only updates main. Go to main first: git switch main");
    }
    // Files git doesn't know are no obstacle, and the libraries are looked at one by one.
    let changed = uncommitted_tracked(root())?;
    if !changed.is_empty() {
        bail!(
            "These files have changes that aren't committed:\n{}\nCommit them on a branch of their own, or undo them, then run cargo up again. Nothing was changed.",
            shortened(&changed)
        );
    }
    if let Err(why) = git(&[
        "fetch",
        "--quiet",
        "--no-recurse-submodules",
        "origin",
        "+refs/heads/main:refs/remotes/origin/main",
    ]) {
        bail!("Couldn't get the newest main from GitHub: {why}");
    }
    let news = News {
        head: head()?,
        newest: git(&["rev-parse", NEWEST])?,
    };
    if !is_in(root(), &news.head, &news.newest) {
        let own = git(&["log", "--format=%h %s", &format!("{NEWEST}..HEAD")])?;
        bail!(
            "main in this folder has commits that aren't on GitHub's main:\n{}\nTo keep them on a branch and update main:\n  git switch -c my-work\n  git branch -f main origin/main\n  git switch main\nThen run cargo up again. Nothing was changed.",
            shortened(&own)
        );
    }
    Ok(news)
}

fn shortened(lines: &str) -> String {
    const SHOWN: usize = 10;
    let mut shown: Vec<String> = lines
        .lines()
        .take(SHOWN)
        .map(|line| format!("  {line}"))
        .collect();
    let all = lines.lines().count();
    if all > SHOWN {
        shown.push(format!("  and {} more", all - SHOWN));
    }
    shown.join("\n")
}

/// (path, pinned commit) of every library `commit` names that is checked out here.
fn pins(commit: &str) -> Res<Vec<(String, String)>> {
    let listed = git(&["ls-tree", "-r", commit, "--", ".dependencies", PHONE_APP])?;
    Ok(listed
        .lines()
        .filter_map(|line| {
            let (entry, path) = line.split_once('\t')?;
            let pin = entry.strip_prefix("160000 commit ")?;
            root()
                .join(path)
                .join(".git")
                .exists()
                .then(|| (path.to_string(), pin.to_string()))
        })
        .collect())
}

/// Uncommitted tracked changes, ignoring Windows symlink-as-regular-file typechanges (` T <path>`)
/// whose contents match the symlink target under `core.symlinks=false` (CDXC:Build 2027-01-02 WHY:
/// clean submodules such as `.dependencies/gpui-component` and `.dependencies/zed` report ` T ` on
/// `LICENSE*` symlinks when checked out on Windows without symlink privilege, blocking `cargo up`).
fn uncommitted_tracked(folder: &Path) -> Res<String> {
    let status_args = [
        "status",
        "--porcelain=v1",
        "--untracked-files=no",
        "--ignore-submodules=all",
    ];
    let changed = git_in(folder, &status_args)?;
    if !cfg!(windows) || changed.is_empty() || !changed.lines().any(|line| line.starts_with(" T "))
    {
        return Ok(changed);
    }
    let without_symlinks = git_in(
        folder,
        &[
            "-c",
            "core.symlinks=false",
            "status",
            "--porcelain=v1",
            "--untracked-files=no",
            "--ignore-submodules=all",
        ],
    )?;
    Ok(filter_windows_symlink_typechanges(
        &changed,
        &without_symlinks,
    ))
}

fn filter_windows_symlink_typechanges(normal: &str, without_symlinks: &str) -> String {
    let real_paths: std::collections::HashSet<&str> = without_symlinks
        .lines()
        .filter_map(|line| line.get(3..))
        .collect();
    normal
        .lines()
        .filter(|line| {
            let Some(path) = line.strip_prefix(" T ") else {
                return true;
            };
            real_paths.contains(path)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Why a library can't be moved or built from: that would lose something, or put unfinished work in the app.
fn own_work(path: &str, pin: &str) -> Option<String> {
    let folder = root().join(path);
    let changed = uncommitted_tracked(&folder).unwrap_or_else(|why| why.to_string());
    if !changed.is_empty() {
        return Some(format!(
            "{path} has changes that aren't committed:\n{}",
            shortened(&changed)
        ));
    }
    let at = git_in(&folder, &["rev-parse", "HEAD"]).unwrap_or_default();
    if at == pin {
        return None;
    }
    // Leaving a commit that a branch or GitHub holds loses nothing. An older version main once named is held by main, also when no branch here knows it: libraries are fetched one commit deep.
    let held = git_in(&folder, &["for-each-ref", "--count=1", "--contains", &at])
        .is_ok_and(|refs| !refs.is_empty())
        || git(&[
            "log",
            "-1",
            "--format=%h",
            &format!("--find-object={at}"),
            NEWEST,
            "--",
            path,
        ])
        .is_ok_and(|named| !named.is_empty());
    (!held).then(|| {
        format!(
            "{path} is at {}, a commit no branch holds. Keep it first: git -C {path} branch my-work",
            at.chars().take(10).collect::<String>()
        )
    })
}

/// Stops before anything moves when a library has work of its own.
pub fn check_libraries(news: &News) -> Res {
    // Also one that is at the right commit: its changes would be built into the app.
    for (path, pin) in pins(&news.newest)? {
        if path == PHONE_APP {
            continue;
        }
        if let Some(why) = own_work(&path, &pin) {
            bail!("{why}\nThen run cargo up again. Nothing was changed.");
        }
    }
    Ok(())
}

pub fn fast_forward(news: &News) -> Res {
    if news.head == news.newest {
        return Ok(());
    }
    // Without --no-overwrite-ignore Git replaces a file that is ignored here when main brings one of that name.
    if let Err(why) = git(&[
        "merge",
        "--ff-only",
        "--no-overwrite-ignore",
        "--quiet",
        &news.newest,
    ]) {
        bail!("Couldn't move main forward: {why}\nMove the files it names out of the way (nothing was changed), then run cargo up again.");
    }
    Ok(())
}

/// Moves the checked-out libraries to the commits this version was made with. Ones that aren't here are fetched by the start when it needs them.
pub fn libraries() -> Res {
    for (path, pin) in pins("HEAD")? {
        let folder = root().join(&path);
        if git_in(&folder, &["rev-parse", "HEAD"]).is_ok_and(|at| at == pin) {
            continue;
        }
        if path == PHONE_APP {
            // Its pin moves often and the desktop app doesn't need it; a clean one follows, so the folder shows no change.
            if own_work(&path, &pin).is_none() {
                let _ = move_library(&path, &pin);
            }
            continue;
        }
        if let Err(why) = move_library(&path, &pin) {
            bail!("Couldn't get {path} at the version this Ghostex needs: {why}");
        }
    }
    Ok(())
}

fn move_library(path: &str, pin: &str) -> Res {
    if let Ok(branch) = git_in(
        &root().join(path),
        &["symbolic-ref", "--short", "-q", "HEAD"],
    ) {
        super::run::say(&format!(
            "{path} was on its branch {branch}, which stays as it is."
        ));
    }
    // Git skips a library that isn't registered without a word.
    git(&["submodule", "init", "--quiet", "--", path])?;
    git(&["submodule", "sync", "--quiet", "--", path])?;
    let folder = root().join(path);
    if git_in(&folder, &["cat-file", "-e", &format!("{pin}^{{commit}}")]).is_err() {
        let shallow = git_in(&folder, &["rev-parse", "--is-shallow-repository"])
            .is_ok_and(|answer| answer == "true");
        let depth: &[&str] = if shallow { &["--depth", "1"] } else { &[] };
        let one = [&["fetch", "--quiet"], depth, &["origin", pin]].concat();
        // A server that doesn't hand out single commits still has it on a branch.
        git_in(&folder, &one).or_else(|_| git_in(&folder, &["fetch", "--quiet", "origin"]))?;
    }
    // By hand, because `submodule update` replaces a file that is ignored here when the new version brings one of that name.
    if let Err(why) = git_in(
        &folder,
        &[
            "checkout",
            "--quiet",
            "--detach",
            "--no-overwrite-ignore",
            pin,
        ],
    ) {
        bail!("{why}\nMove the files it names out of the way, then run cargo up again.");
    }
    git(&["submodule", "update", "--quiet", "--recursive", "--", path])?;
    let at = git_in(&root().join(path), &["rev-parse", "HEAD"])?;
    if at != pin {
        bail!("it is still at {at}.");
    }
    Ok(())
}

/// Whether anything between two commits ends up in the desktop app. Unknown counts as yes.
pub fn changes_the_app(from: &str, to: &str) -> bool {
    git(&["diff", "--name-only", from, to])
        .map(|files| files.lines().any(crate::rebuild::is_build_input))
        .unwrap_or(true)
}

/// The newest database number a commit's server knows, read from its source.
pub fn known_database(commit: &str) -> Option<u64> {
    git(&[
        "grep",
        "-hoE",
        "PRAGMA user_version = [0-9]+",
        commit,
        "--",
        "server/src/storage",
        ":!*tests*",
    ])
    .ok()?
    .lines()
    .filter_map(|line| line.rsplit(' ').next()?.parse().ok())
    .max()
}

/// Whether a version is older than the last one people may go back to (release-go-back.json, ai/database-rules.md).
pub fn too_old_to_go_back(version: &str) -> bool {
    let parts = |version: &str| -> Vec<u64> {
        version
            .split('.')
            .map_while(|part| part.parse().ok())
            .collect()
    };
    std::fs::read(root().join("release-go-back.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|rules| rules["noGoBackBelow"].as_str().map(parts))
        .is_some_and(|limit| parts(version) < limit)
}

/// Windows can't overwrite a program that runs, and this one does while cargo builds its successor; it can be renamed.
#[cfg(windows)]
pub fn free_own_program(news: &News) {
    let built = root().join("tooling/xtask/target/debug");
    for folder in [built.clone(), built.join("deps")] {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with("up-old-") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let same = git(&[
        "diff",
        "--quiet",
        &news.head,
        &news.newest,
        "--",
        "tooling/xtask",
        "packages/settings-catalog",
        ".cargo",
    ])
    .is_ok();
    if same {
        return;
    }
    let aside = format!("up-old-{}.exe", std::process::id());
    for folder in [built.clone(), built.join("deps")] {
        let _ = std::fs::rename(folder.join("xtask.exe"), folder.join(&aside));
    }
}

#[cfg(test)]
mod tests {
    use super::filter_windows_symlink_typechanges;

    #[test]
    fn windows_symlink_only_typechanges_are_ignored() {
        let normal = " T crates/component-macros/LICENSE-APACHE\n T LICENSE-MIT";
        assert_eq!(filter_windows_symlink_typechanges(normal, ""), "");
    }

    #[test]
    fn real_changes_and_edited_symlinks_stay_flagged() {
        let normal = " T crates/component-macros/LICENSE-APACHE\n T edited-link\n M src/lib.rs\nT  staged-typechange";
        let without_symlinks = " M edited-link\n M src/lib.rs\nT  staged-typechange";
        assert_eq!(
            filter_windows_symlink_typechanges(normal, without_symlinks),
            " T edited-link\n M src/lib.rs\nT  staged-typechange"
        );
    }
}
