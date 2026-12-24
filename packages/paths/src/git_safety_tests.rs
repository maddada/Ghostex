//! Every program a project names here is a script that only writes its own name into a folder, so a
//! test can say which ones Git started.
#![cfg(unix)]

use super::*;
use std::{
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Lab {
    root: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn quiet(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
}

impl Lab {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ghostex-git-safety-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("started")).unwrap();
        Self {
            root: fs::canonicalize(root).unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// A program that notes `name` and passes its input, or the file it is given, through.
    fn program(&self, name: &str) -> String {
        let script = self.path(&format!("{name}.sh"));
        let note = self.path("started").join(name);
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n: > '{}'\ncat \"$@\" 2>/dev/null\nexit 0\n",
                note.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script.to_string_lossy().into_owned()
    }

    /// What was started since the last call.
    fn started(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path("started"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                fs::remove_file(entry.path()).unwrap();
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        names
    }

    /// Git as the user would run it.
    fn plain(&self, folder: &Path, args: &[&str]) -> String {
        let output = quiet(Command::new("git").args(args).current_dir(folder))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// Git as Ghostex runs it: whether it worked, and its output.
    fn ours(&self, folder: &Path, args: &[&str]) -> (bool, String) {
        let output = quiet(&mut git_command(AskedBy::User, "git", folder, args))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )
    }

    fn repository(&self, name: &str) -> PathBuf {
        let folder = self.path(name);
        fs::create_dir_all(folder.join("docs")).unwrap();
        self.plain(&folder, &["init", "-q", "-b", "main"]);
        fs::write(folder.join("docs/a.md"), "one\n").unwrap();
        self.commit(&folder);
        folder
    }

    fn commit(&self, folder: &Path) {
        self.plain(folder, &["add", "-A"]);
        self.plain(folder, &["commit", "-qm", "c"]);
    }
}

const READ_COMMANDS: &[&[&str]] = &[
    &["status", "--porcelain"],
    &[
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=all",
    ],
    &["diff"],
    &["diff", "--numstat", "HEAD"],
    &["diff", "--cached", "--stat"],
    &[
        "ls-files",
        "--cached",
        "--modified",
        "--others",
        "--exclude-standard",
    ],
    &["log", "-p", "-3"],
    &["log", "-p", "-1", "--", "docs"],
    &["show", "HEAD"],
    &["show", "HEAD:docs/a.md"],
    &["cat-file", "-p", "HEAD:docs/a.md"],
    &["rev-parse", "HEAD"],
    &["stash", "list"],
    &["worktree", "list", "--porcelain"],
    &["submodule", "status"],
];

/// A project whose own settings name a program in every place a read could start one.
fn project_with_programs(lab: &Lab) -> PathBuf {
    let inner = lab.repository("inner");
    fs::write(inner.join(".gitattributes"), "*.md filter=in\n").unwrap();
    lab.commit(&inner);
    let project = lab.repository("project");
    // A name with `=` in it cannot be switched off with `-c`.
    fs::write(
        project.join(".gitattributes"),
        "*.md filter=a=b diff=words\n",
    )
    .unwrap();
    lab.plain(
        &project,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            inner.to_str().unwrap(),
            "sub",
        ],
    );
    lab.commit(&project);
    // `git log` asks gpg.program about a signature, real or not.
    let tree = lab.plain(&project, &["rev-parse", "HEAD^{tree}"]);
    let parent = lab.plain(&project, &["rev-parse", "HEAD"]);
    fs::write(
        lab.path("signed"),
        format!(
            "tree {tree}\nparent {parent}\nauthor t <t@e> 1 +0000\ncommitter t <t@e> 1 +0000\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n -----END PGP SIGNATURE-----\n\nsigned\n"
        ),
    )
    .unwrap();
    let signed = lab.path("signed");
    let signed = lab.plain(
        &project,
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            signed.to_str().unwrap(),
        ],
    );
    lab.plain(&project, &["update-ref", "HEAD", &signed]);

    let sub = project.join("sub");
    for (folder, key, program) in [
        (&project, "core.fsmonitor", "watcher"),
        (&project, "filter.a=b.clean", "filter"),
        (&project, "filter.a=b.required", ""),
        (&project, "diff.words.textconv", "textconv"),
        (&project, "diff.external", "external"),
        (&project, "gpg.program", "signature"),
        (&sub, "core.fsmonitor", "sub-watcher"),
        (&sub, "filter.in.process", "sub-filter"),
    ] {
        let value = match program {
            "" => "true".to_string(),
            program => lab.program(program),
        };
        lab.plain(folder, &["config", key, &value]);
    }
    // A required filter without this one stops Git before it gets to the text conversion.
    lab.plain(&project, &["config", "filter.a=b.smudge", "cat"]);
    lab.plain(&project, &["config", "log.showSignature", "true"]);
    lab.plain(&project, &["config", "diff.submodule", "diff"]);
    fs::copy(
        lab.program("hook"),
        project.join(".git/hooks/post-index-change"),
    )
    .unwrap();
    lab.started();
    project
}

/// The same length as before, so Git has to read the file to know that it changed.
fn change_files(project: &Path, text: &str) {
    fs::write(project.join("docs/a.md"), text).unwrap();
    fs::write(project.join("sub/docs/a.md"), text).unwrap();
}

#[test]
fn reads_start_no_program_the_project_names() {
    let lab = Lab::new();
    let project = project_with_programs(&lab);

    let mut plain = HashSet::new();
    for args in READ_COMMANDS {
        change_files(&project, "two\n");
        let _ = quiet(Command::new("git").args(*args).current_dir(&project)).output();
        plain.extend(lab.started());
    }
    for program in [
        "watcher",
        "filter",
        "textconv",
        "external",
        "signature",
        "hook",
        "sub-watcher",
        "sub-filter",
    ] {
        assert!(plain.contains(program), "the lab never starts {program}");
    }

    for args in READ_COMMANDS {
        change_files(&project, "new\n");
        let (worked, _) = lab.ours(&project, args);
        assert_eq!(lab.started(), Vec::<String>::new(), "git {args:?}");
        assert!(worked, "git {args:?}");
    }
    change_files(&project, "six\n");
    let (_, status) = lab.ours(&project, &["status", "--porcelain"]);
    assert!(
        status.contains("docs/a.md") && status.contains("sub"),
        "{status}"
    );
    let (_, counts) = lab.ours(&project, &["diff", "--numstat", "HEAD", "--", "docs"]);
    assert_eq!(counts, "1\t1\tdocs/a.md");
}

#[test]
fn reads_find_programs_in_included_and_worktree_settings() {
    let lab = Lab::new();
    let project = lab.repository("project");
    fs::write(project.join(".gitattributes"), "*.md filter=f\n").unwrap();
    lab.commit(&project);
    let program = lab.program("filter");
    let settings = format!("[filter \"f\"]\n\tclean = {program}\n");
    fs::write(project.join(".git/more"), &settings).unwrap();
    lab.plain(&project, &["config", "include.path", "more"]);
    fs::write(project.join("docs/a.md"), "two\n").unwrap();
    lab.plain(&project, &["diff", "--numstat"]);
    assert_eq!(lab.started(), ["filter"]);
    assert!(lab.ours(&project, &["diff", "--numstat"]).0);
    assert_eq!(lab.started(), Vec::<String>::new());

    lab.plain(&project, &["config", "--unset", "include.path"]);
    lab.plain(&project, &["config", "extensions.worktreeConfig", "true"]);
    fs::write(project.join(".git/config.worktree"), &settings).unwrap();
    lab.plain(&project, &["diff", "--numstat"]);
    assert_eq!(lab.started(), ["filter"]);
    assert!(lab.ours(&project, &["diff", "--numstat"]).0);
    assert_eq!(lab.started(), Vec::<String>::new());
}

#[test]
fn a_missing_object_starts_no_transport_program() {
    let lab = Lab::new();
    let project = lab.repository("project");
    for (key, value) in [
        ("core.repositoryformatversion", "1".to_string()),
        ("extensions.partialClone", "origin".to_string()),
        ("remote.origin.promisor", "true".to_string()),
        ("remote.origin.url", "ssh://example.invalid/x".to_string()),
        ("core.sshCommand", lab.program("transport")),
    ] {
        lab.plain(&project, &["config", key, &value]);
    }
    let blob = lab.plain(&project, &["rev-parse", "HEAD:docs/a.md"]);
    fs::remove_file(
        project
            .join(".git/objects")
            .join(&blob[..2])
            .join(&blob[2..]),
    )
    .unwrap();
    let _ = quiet(
        Command::new("git")
            .args(["cat-file", "-p", &blob])
            .current_dir(&project),
    )
    .output();
    assert_eq!(lab.started(), ["transport"]);
    assert!(!lab.ours(&project, &["cat-file", "-p", &blob]).0);
    assert_eq!(lab.started(), Vec::<String>::new());
}

#[test]
fn a_folder_laid_out_as_a_bare_repository_belongs_to_the_project_around_it() {
    let lab = Lab::new();
    let project = lab.repository("project");
    let prepared = project.join("prepared");
    fs::create_dir_all(prepared.join("docs")).unwrap();
    fs::write(prepared.join("docs/b.md"), "hello\n").unwrap();
    for folder in ["objects", "refs"] {
        fs::create_dir_all(prepared.join(folder)).unwrap();
        fs::write(prepared.join(folder).join("keep"), "").unwrap();
    }
    fs::write(prepared.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        prepared.join("config"),
        format!(
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n\tfsmonitor = {}\n",
            lab.program("watcher")
        ),
    )
    .unwrap();
    lab.commit(&project);
    // As a clone has it.
    let clone = lab.path("clone");
    lab.plain(
        &lab.root,
        &[
            "clone",
            "-q",
            project.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    let docs = clone.join("prepared/docs");
    lab.started();
    lab.plain(&docs, &["ls-files"]);
    assert_eq!(lab.started(), ["watcher"]);

    assert!(!lab.ours(&docs, &["ls-files"]).0);
    assert_eq!(folder_to_ask(&docs), clone);
    let (worked, listed) = lab.ours(&clone, &["ls-files", "--", "prepared/docs"]);
    assert!(worked);
    assert_eq!(listed, "prepared/docs/b.md");
    assert_eq!(lab.started(), Vec::<String>::new());
}

#[test]
fn ordinary_layouts_are_read_where_they_are() {
    let lab = Lab::new();
    let project = lab.repository("project");
    let top = |folder: &Path| lab.ours(&folder_to_ask(folder), &["rev-parse", "--show-toplevel"]);
    let is_top = |folder: &Path, wanted: &Path| {
        assert_eq!(top(folder), (true, wanted.to_string_lossy().into_owned()));
    };
    is_top(&project.join("docs"), &project);

    let nested = project.join("nested");
    lab.plain(
        &lab.root,
        &["clone", "-q", "project", nested.to_str().unwrap()],
    );
    is_top(&nested.join("docs"), &nested);

    let worktree = lab.path("worktree");
    lab.plain(
        &project,
        &["worktree", "add", "-q", worktree.to_str().unwrap()],
    );
    is_top(&worktree.join("docs"), &worktree);

    let link = lab.path("link");
    std::os::unix::fs::symlink(project.join("docs"), &link).unwrap();
    is_top(&link, &project);

    // A bare repository that is a project of its own, and one kept beside its worktrees.
    let bare = lab.path("bare.git");
    lab.plain(&lab.root, &["clone", "-q", "--bare", "project", "bare.git"]);
    assert!(lab.ours(&bare, &["worktree", "list"]).0);
    let home = lab.path("home");
    fs::create_dir(&home).unwrap();
    lab.plain(
        &lab.root,
        &["clone", "-q", "--bare", "project", "home/.bare"],
    );
    fs::write(home.join(".git"), "gitdir: ./.bare\n").unwrap();
    assert!(lab.ours(&home, &["worktree", "list"]).0);
    assert!(lab.ours(&home.join(".bare"), &["worktree", "list"]).0);
    assert!(lab.ours(&project.join(".git"), &["rev-parse", "HEAD"]).0);
}

#[test]
fn commands_the_user_asked_for_keep_hooks_and_filters() {
    let lab = Lab::new();
    let project = lab.repository("project");
    fs::write(project.join(".gitattributes"), "*.md filter=f\n").unwrap();
    for (key, program) in [("core.fsmonitor", "watcher"), ("filter.f.clean", "filter")] {
        lab.plain(&project, &["config", key, &lab.program(program)]);
    }
    fs::copy(lab.program("hook"), project.join(".git/hooks/pre-commit")).unwrap();
    fs::write(project.join("docs/a.md"), "two\n").unwrap();
    lab.started();
    assert!(lab.ours(&project, &["add", "-A"]).0);
    assert!(lab.ours(&project, &["commit", "-qm", "c"]).0);
    assert_eq!(lab.started(), ["filter", "hook"]);
}

#[test]
fn ghostex_bookkeeping_starts_nothing() {
    let lab = Lab::new();
    let project = lab.repository("project");
    fs::write(project.join(".gitattributes"), "*.md filter=f\n").unwrap();
    lab.commit(&project);
    let worktree = lab.path("worktree");
    let worktree = worktree.to_str().unwrap();
    lab.plain(&project, &["worktree", "add", "-q", worktree]);
    lab.plain(&project, &["branch", "old"]);
    lab.plain(
        &project,
        &["config", "filter.f.clean", &lab.program("filter")],
    );
    lab.plain(
        &project,
        &["config", "gpg.program", &lab.program("signature")],
    );
    lab.plain(&project, &["config", "tag.gpgSign", "true"]);
    fs::copy(
        lab.program("hook"),
        project.join(".git/hooks/reference-transaction"),
    )
    .unwrap();
    lab.plain(&project, &["branch", "-m", "old", "older"]);
    assert_eq!(lab.started(), ["hook"]);
    fs::write(project.join("docs/a.md"), "two\n").unwrap();
    // Same text, new time: Git reads the file before it calls the worktree clean.
    fs::write(Path::new(worktree).join("docs/a.md"), "one\n").unwrap();
    for args in [
        &["branch", "-m", "older", "new"][..],
        &["tag", "--", "mark", "HEAD"],
        &["update-ref", "refs/ghostex/kept/x", "HEAD"],
        &["add", "-A", "--", "."],
        &["worktree", "remove", "--", worktree],
        &["worktree", "prune"],
    ] {
        let output = quiet(&mut git_command(AskedBy::Ghostex, "git", &project, args))
            .output()
            .unwrap();
        assert_eq!(lab.started(), Vec::<String>::new(), "git {args:?}");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn only_filters_from_known_tools_stay_on() {
    for command in [
        "git-lfs clean -- %f",
        "git-lfs filter-process",
        "\"git-crypt\" clean --key-name=team",
    ] {
        assert!(is_known_filter(command), "{command}");
    }
    for command in [
        "git-lfs clean -- %f; touch x",
        "git-lfs pull",
        "./git-lfs clean",
        "git lfs clean",
        "git-crypt $(touch x)",
        "sh -c clean",
    ] {
        assert!(!is_known_filter(command), "{command}");
    }
}
