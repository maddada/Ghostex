use serde_json::{json, Value};
use std::{fs, path::Path, process::Stdio};

use super::*;

fn run_git(arguments: &[&str], cwd: &Path) -> Option<(i32, Vec<u8>)> {
    let output = crate::platform::git_program::git_command(cwd, arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some((output.status.code().unwrap_or(-1), output.stdout))
}

fn unavailable_git_baseline(reason: &str) -> Value {
    json!({
        "available": false,
        "baseText": Value::Null,
        "headOid": Value::Null,
        "maxBytesExceeded": Value::Null,
        "reason": reason,
        "tracked": false,
    })
}

fn renderable_git_baseline(
    base_text: Option<String>,
    head_oid: Option<&str>,
    max_bytes_exceeded: Option<bool>,
    reason: Option<&str>,
    tracked: bool,
) -> Value {
    json!({
        "available": true,
        "baseText": base_text,
        "headOid": head_oid,
        "maxBytesExceeded": max_bytes_exceeded,
        "reason": reason,
        "tracked": tracked,
    })
}

fn git_output(stdout: &[u8]) -> String {
    String::from_utf8_lossy(stdout).trim().to_string()
}

pub(super) fn git_baseline(root: &Path, file: &Path, _relative_path: &str) -> Value {
    let Some(parent) = file.parent() else {
        return unavailable_git_baseline("not-repo");
    };
    let folder = ghostex_paths::git_safety::folder_to_ask(parent);
    let Some((0, stdout)) = run_git(&["rev-parse", "--show-toplevel"], &folder) else {
        return unavailable_git_baseline("not-repo");
    };
    let Ok(repo_root) = fs::canonicalize(git_output(&stdout)) else {
        return unavailable_git_baseline("not-repo");
    };
    if !repo_root.starts_with(root) {
        return unavailable_git_baseline("not-repo");
    }
    let Ok(git_path) = file.strip_prefix(&repo_root) else {
        return unavailable_git_baseline("not-repo");
    };
    let git_path = git_path.to_string_lossy();
    // Git finds nothing at `<commit>:<path>` when the path has Windows' `\`.
    let git_path = if cfg!(windows) {
        git_path.replace('\\', "/")
    } else {
        git_path.into_owned()
    };
    match run_git(&["check-ignore", "-q", "--", &git_path], &repo_root) {
        Some((0, _)) => return unavailable_git_baseline("ignored"),
        Some((1, _)) => {}
        Some(_) => return unavailable_git_baseline("error"),
        None => return unavailable_git_baseline("git-unavailable"),
    }
    let tracked = run_git(
        &["ls-files", "--error-unmatch", "--", &git_path],
        &repo_root,
    )
    .is_some_and(|(exit, _)| exit == 0);
    let head_oid = run_git(&["rev-parse", "--verify", "HEAD"], &repo_root)
        .filter(|(exit, _)| *exit == 0)
        .map(|(_, stdout)| git_output(&stdout))
        .filter(|value| !value.is_empty());
    if !tracked || head_oid.is_none() {
        return renderable_git_baseline(None, head_oid.as_deref(), None, None, tracked);
    }
    let head_oid = head_oid.unwrap();
    if let Some(cached) = ghostex_docs::baseline::get(&repo_root, &git_path, &head_oid) {
        return cached;
    }
    let head_spec = format!("{head_oid}:{git_path}");
    let Some((0, size)) = run_git(&["cat-file", "-s", &head_spec], &repo_root) else {
        return renderable_git_baseline(None, Some(&head_oid), None, Some("error"), tracked);
    };
    if git_output(&size)
        .parse::<u64>()
        .is_ok_and(|size| size > GIT_BASELINE_MAX_BYTES as u64)
    {
        return renderable_git_baseline(
            None,
            Some(&head_oid),
            Some(true),
            Some("too-large"),
            tracked,
        );
    }
    let Some((0, baseline)) = run_git(&["cat-file", "-p", &head_spec], &repo_root) else {
        return renderable_git_baseline(None, Some(&head_oid), None, Some("error"), tracked);
    };
    if baseline.len() > GIT_BASELINE_MAX_BYTES {
        return renderable_git_baseline(
            None,
            Some(&head_oid),
            Some(true),
            Some("too-large"),
            tracked,
        );
    }
    if baseline.contains(&0) {
        return renderable_git_baseline(None, Some(&head_oid), None, Some("binary"), tracked);
    }
    let baseline = renderable_git_baseline(
        Some(String::from_utf8_lossy(&baseline).to_string()),
        Some(&head_oid),
        None,
        None,
        tracked,
    );
    ghostex_docs::baseline::insert(&repo_root, &git_path, &head_oid, &baseline);
    baseline
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Command};

    fn git(folder: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn repository(folder: PathBuf) -> PathBuf {
        fs::create_dir_all(folder.join("docs")).unwrap();
        git(&folder, &["init", "-q"]);
        fs::write(folder.join("docs/a.md"), "saved\n").unwrap();
        git(&folder, &["add", "-A"]);
        git(&folder, &["commit", "-qm", "c"]);
        folder
    }

    /// The marks of a Markdown file need its last committed text, in every kind of project, and
    /// reading it starts no program the project's files name.
    #[test]
    fn marks_work_everywhere_and_start_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let started = root.join("started");
        let program = root.join("program.sh");
        fs::write(
            &program,
            format!("#!/bin/sh\n: > '{}'\n", started.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let program = program.to_str().unwrap();

        let other = repository(root.join("other"));
        let source = repository(root.join("source"));
        let prepared = source.join("prepared");
        for folder in ["docs", "objects", "refs"] {
            fs::create_dir_all(prepared.join(folder)).unwrap();
            fs::write(prepared.join(folder).join("a.md"), "saved\n").unwrap();
        }
        fs::write(prepared.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            prepared.join("config"),
            format!(
                "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n\tfsmonitor = {program}\n"
            ),
        )
        .unwrap();
        git(
            &source,
            &[
                "submodule",
                "--quiet",
                "add",
                other.to_str().unwrap(),
                "sub",
            ],
        );
        git(&source, &["add", "-A"]);
        git(&source, &["commit", "-qm", "prepared"]);

        let project = root.join("project");
        git(
            &root,
            &["clone", "-q", "--recurse-submodules", "source", "project"],
        );
        git(&project, &["config", "core.fsmonitor", program]);
        repository(project.join("nested"));
        let worktree = root.join("worktree");
        git(
            &project,
            &["worktree", "add", "-q", worktree.to_str().unwrap()],
        );
        let _ = fs::remove_file(&started);

        for (root, file) in [
            (&project, "docs/a.md"),
            (&project, "nested/docs/a.md"),
            (&project, "sub/docs/a.md"),
            (&project, "prepared/docs/a.md"),
            (&worktree, "docs/a.md"),
            (&worktree, "prepared/docs/a.md"),
        ] {
            let path = root.join(file);
            fs::write(&path, "edited\n").unwrap();
            let marks = git_baseline(root, &path, file);
            assert_eq!(marks["baseText"], "saved\n", "{file}: {marks}");
            assert!(!started.exists(), "{file} started the project's program");
        }
    }
}
