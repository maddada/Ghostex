use std::{
    fs,
    path::{Path, PathBuf},
};

use ghostex_paths::git_safety::{AskedBy, folder_to_ask, git_command};

use crate::app::helpers::manage_docs::docs_paths::*;
#[cfg(target_os = "windows")]
use crate::app::helpers::os_cli::command_exec::*;
use crate::app::helpers::os_cli::process_and_constants::*;

/// Windows has no fixed place for Git, so the one on PATH is asked.
const GIT_PROGRAM: &str = if cfg!(windows) { "git" } else { "/usr/bin/git" };

/// Bound `git` helper invocations so a locked or stalled repository never leaks a
/// `background_executor` thread indefinitely.
const MANAGE_GIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const MAX_MANAGE_GIT_STDOUT_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn manage_run_git(arguments: &[&str], cwd: &Path) -> Option<(i32, Vec<u8>)> {
    let mut command = git_command(AskedBy::Ghostex, GIT_PROGRAM, cwd, arguments);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let stdout_reader = child.stdout.take().map(|pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = Vec::new();
            let mut limited = pipe.take(MAX_MANAGE_GIT_STDOUT_BYTES);
            let _ = limited.read_to_end(&mut buf);
            let _ = std::io::copy(&mut limited.into_inner(), &mut std::io::sink());
            buf
        })
    });
    let deadline = std::time::Instant::now() + MANAGE_GIT_TIMEOUT;
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(stdout_reader);
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    };
    let stdout = stdout_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Some((status.code().unwrap_or(-1), stdout))
}

/// `path` as Git names it: a `<commit>:<path>` with Windows' `\` finds nothing.
fn path_in_git(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

pub(crate) fn manage_git_trimmed_output(stdout: &[u8]) -> String {
    String::from_utf8_lossy(stdout).trim().to_string()
}

pub(crate) fn manage_unavailable_git_baseline(reason: &str) -> serde_json::Value {
    serde_json::json!({
        "available": false,
        "baseText": serde_json::Value::Null,
        "headOid": serde_json::Value::Null,
        "maxBytesExceeded": serde_json::Value::Null,
        "reason": reason,
        "tracked": false,
    })
}

pub(crate) fn manage_renderable_git_baseline(
    base_text: Option<String>,
    head_oid: Option<&str>,
    max_bytes_exceeded: Option<bool>,
    reason: Option<&str>,
    tracked: bool,
) -> serde_json::Value {
    serde_json::json!({
        "available": true,
        "baseText": base_text,
        "headOid": head_oid,
        "maxBytesExceeded": max_bytes_exceeded,
        "reason": reason,
        "tracked": tracked,
    })
}

pub(crate) fn manage_git_baseline_payload(
    root: &Path,
    file: &Path,
    relative_path: &str,
) -> serde_json::Value {
    /*
    macOS `manageGitBaselinePayload` parity for meo's CodeMirror Git gutter:
    resolve the repo from the file's parent, reject repos outside the active
    project root, cap baseline text at 1 MB, and return sanitized enum-like
    reasons instead of stderr or filesystem paths.
    */
    if relative_path.is_empty() {
        return manage_unavailable_git_baseline("not-file");
    }
    let Some(parent) = file.parent() else {
        return manage_unavailable_git_baseline("not-repo");
    };
    let folder = folder_to_ask(parent);
    let Some((exit_code, stdout)) = manage_run_git(&["rev-parse", "--show-toplevel"], &folder)
    else {
        return manage_unavailable_git_baseline("git-unavailable");
    };
    if exit_code != 0 {
        return manage_unavailable_git_baseline("not-repo");
    }
    let repo_root_path = manage_git_trimmed_output(&stdout);
    if repo_root_path.is_empty() {
        return manage_unavailable_git_baseline("not-repo");
    }
    let Ok(repo_root) = fs::canonicalize(PathBuf::from(&repo_root_path)) else {
        return manage_unavailable_git_baseline("not-repo");
    };
    if !path_is_inside_or_equal(&repo_root, root) {
        return manage_unavailable_git_baseline("not-repo");
    }
    let Ok(git_path) = file.strip_prefix(&repo_root) else {
        return manage_unavailable_git_baseline("not-repo");
    };
    let git_path = path_in_git(git_path);
    if git_path.is_empty() {
        return manage_unavailable_git_baseline("not-repo");
    }

    let Some((ignore_exit, _)) =
        manage_run_git(&["check-ignore", "-q", "--", &git_path], &repo_root)
    else {
        return manage_unavailable_git_baseline("git-unavailable");
    };
    match ignore_exit {
        0 => return manage_unavailable_git_baseline("ignored"),
        1 => {}
        _ => return manage_unavailable_git_baseline("error"),
    }

    let Some((tracked_exit, _)) = manage_run_git(
        &["ls-files", "--error-unmatch", "--", &git_path],
        &repo_root,
    ) else {
        return manage_unavailable_git_baseline("git-unavailable");
    };
    let tracked = tracked_exit == 0;

    let head_oid = manage_run_git(&["rev-parse", "--verify", "HEAD"], &repo_root)
        .filter(|(exit_code, _)| *exit_code == 0)
        .map(|(_, stdout)| manage_git_trimmed_output(&stdout))
        .filter(|head_oid| !head_oid.is_empty());

    if !tracked || head_oid.is_none() {
        return manage_renderable_git_baseline(None, head_oid.as_deref(), None, None, tracked);
    }
    let head_oid = head_oid.unwrap();
    if let Some(cached) = ghostex_docs::baseline::get(&repo_root, &git_path, &head_oid) {
        return cached;
    }
    let head_spec = format!("{head_oid}:{git_path}");

    let Some((size_exit, size_stdout)) =
        manage_run_git(&["cat-file", "-s", &head_spec], &repo_root)
    else {
        return manage_renderable_git_baseline(None, Some(&head_oid), None, Some("error"), tracked);
    };
    if size_exit != 0 {
        return manage_renderable_git_baseline(None, Some(&head_oid), None, Some("error"), tracked);
    }
    if manage_git_trimmed_output(&size_stdout)
        .parse::<u64>()
        .is_ok_and(|size| size > MANAGE_GIT_BASELINE_MAX_BYTES as u64)
    {
        return manage_renderable_git_baseline(
            None,
            Some(&head_oid),
            Some(true),
            Some("too-large"),
            tracked,
        );
    }
    let Some((baseline_exit, baseline_stdout)) =
        manage_run_git(&["cat-file", "-p", &head_spec], &repo_root)
    else {
        return manage_renderable_git_baseline(None, Some(&head_oid), None, Some("error"), tracked);
    };
    if baseline_exit != 0 {
        return manage_renderable_git_baseline(None, Some(&head_oid), None, Some("error"), tracked);
    }
    if baseline_stdout.len() > MANAGE_GIT_BASELINE_MAX_BYTES {
        return manage_renderable_git_baseline(
            None,
            Some(&head_oid),
            Some(true),
            Some("too-large"),
            tracked,
        );
    }
    if baseline_stdout.contains(&0) {
        return manage_renderable_git_baseline(
            None,
            Some(&head_oid),
            None,
            Some("binary"),
            tracked,
        );
    }
    let baseline = manage_renderable_git_baseline(
        Some(ghostex_docs::text::read_lossy(baseline_stdout)),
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
    use std::os::unix::fs::PermissionsExt;

    /// The gxserver twin (server/src/project_docs/git_baseline.rs) tests every kind of project; this
    /// one holds the two to the same answer for the folder that needs the project around it.
    #[test]
    fn marks_in_a_bare_layout_come_from_the_project_and_start_nothing() {
        let project = std::env::temp_dir().join(format!("ghostex-marks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&project);
        let started = project.join("started");
        let program = project.join("program.sh");
        let prepared = project.join("prepared");
        for folder in ["docs", "objects", "refs"] {
            fs::create_dir_all(prepared.join(folder)).unwrap();
        }
        let project = fs::canonicalize(&project).unwrap();
        fs::write(
            &program,
            format!("#!/bin/sh\n: > '{}'\n", started.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(prepared.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            prepared.join("config"),
            format!(
                "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n\tfsmonitor = {}\n",
                program.display()
            ),
        )
        .unwrap();
        let file = project.join("prepared/docs/a.md");
        fs::write(&file, "saved\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "-A"],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-qm",
                "c",
            ],
        ] {
            let status = std::process::Command::new("/usr/bin/git")
                .args(args)
                .current_dir(&project)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        let marks = manage_git_baseline_payload(&project, &file, "prepared/docs/a.md");
        let started = started.exists();
        let _ = fs::remove_dir_all(&project);
        assert_eq!(marks["baseText"], "saved\n", "{marks}");
        assert!(!started);
    }
}
