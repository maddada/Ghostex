//! The git hooks that keep a worktree's libraries (`.dependencies`, `apps/mobile/app`) on the versions its branch pins; what they do and why is in `library_hook.sh`.
//!
//! CDXC:Build 2026-12-26 WHY: every `cargo xtask` command installs them, so a worktree made before they existed gets them too. They are copied into the worktree's own git folder and switched on in its own config (`config.worktree`): the main checkout never gets them, and merging a stranger's branch never runs that branch's hooks.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::Command;

use crate::bail;
use crate::setup_worktree::{git, git_stdout};
use crate::util::{check, root, stdout_if_ok, Res};

const HOOK: &str = include_str!("library_hook.sh");
const NAMES: [&str; 3] = ["post-merge", "post-rewrite", "pre-commit"];

/// Installs or renews the hooks in a linked worktree, and brings its libraries to their pins the first time. Nothing here stops a command: a failure is only printed.
pub fn ensure() {
    // A linked worktree's `.git` is a file.
    if !root().join(".git").is_file() {
        return;
    }
    match install() {
        Ok(true) => follow_pins(),
        Ok(false) => {}
        Err(error) => eprintln!("libraries: the git hooks were not installed: {error}"),
    }
}

/// Moves every clean library to its pin, as after a merge; one with work of its own is only named.
pub fn follow_pins() {
    let hook = folder().map(|folder| folder.join(NAMES[0]));
    if let Some(hook) = hook.ok().filter(|hook| hook.is_file()) {
        let _ = Command::new(hook).current_dir(root()).status();
    }
}

fn folder() -> Res<PathBuf> {
    let git_dir = git_stdout(root(), &["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(git_dir).join("library-hooks"))
}

/// True when they were not on before.
fn install() -> Res<bool> {
    let folder = folder()?;
    let path = folder.to_string_lossy().into_owned();
    let config = |args: &[&str]| {
        stdout_if_ok(git().arg("-C").arg(root()).arg("config").args(args))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let current = config(&["core.hooksPath"]);
    if let Some(other) = current.as_ref().filter(|current| **current != path) {
        bail!("this worktree already runs the hooks in {other}");
    }
    fs::create_dir_all(&folder)?;
    for name in NAMES {
        let file = folder.join(name);
        if fs::read_to_string(&file).is_ok_and(|text| text == HOOK) {
            continue;
        }
        // Renamed into place, so a git command running now never reads half a script.
        let fresh = folder.join(format!("{name}.{}", std::process::id()));
        fs::write(&fresh, HOOK)?;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(0o755))?;
        fs::rename(&fresh, &file)?;
    }
    if current.is_some() {
        return Ok(false);
    }
    if config(&["extensions.worktreeConfig"]).as_deref() != Some("true") {
        // Lets a worktree have settings of its own; it changes nothing for the main checkout.
        check(git().args(["config", "extensions.worktreeConfig", "true"]))?;
    }
    check(git().args(["config", "--worktree", "core.hooksPath", &path]))?;
    Ok(true)
}
