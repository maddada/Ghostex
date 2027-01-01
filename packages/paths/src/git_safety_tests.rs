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

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (slot, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *slot = word.to_be_bytes();
    }
    out
}

fn resign_index(index: &mut [u8]) {
    let body_len = index.len() - 20;
    let sum = sha1(&index[..body_len]);
    index[body_len..].copy_from_slice(&sum);
}

fn entry_offset_in_v2_v3(index: &[u8], wanted: &[u8]) -> usize {
    let count = u32::from_be_bytes([index[8], index[9], index[10], index[11]]) as usize;
    let mut pos = 12usize;
    for _ in 0..count {
        let flags = u16::from_be_bytes([index[pos + 60], index[pos + 61]]);
        let header_len = if flags & 0x4000 != 0 { 64 } else { 62 };
        let name_len = index[pos + header_len..]
            .iter()
            .position(|byte| *byte == 0)
            .unwrap();
        if &index[pos + header_len..pos + header_len + name_len] == wanted {
            return pos;
        }
        pos += (header_len + name_len + 8) & !7;
    }
    panic!("index entry not found");
}

#[test]
fn normal_project_and_normal_submodule_index_checks() {
    let lab = Lab::new();
    let project = lab.repository("project");
    let exe = project.join("docs/run.sh");
    fs::write(&exe, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("a.md", project.join("docs/a-link.md")).unwrap();
    fs::write(project.join("docs/link.md"), "plain\n").unwrap();
    lab.commit(&project);

    let git_dir = project.join(".git");
    let config = config_text(std::slice::from_ref(&git_dir)).unwrap();
    let raw = fs::read(git_dir.join("index")).unwrap();
    assert_eq!(sha1(&raw[..raw.len() - 20]), raw[raw.len() - 20..]);
    assert!(!may_have_submodules(&git_dir, &config));

    // Version 3 (extended flags) and version 4 (prefix-compressed paths).
    fs::write(project.join("docs/intent.md"), "draft\n").unwrap();
    lab.plain(&project, &["add", "-N", "docs/intent.md"]);
    assert!(!may_have_submodules(&git_dir, &config));
    lab.plain(&project, &["update-index", "--index-version", "4"]);
    assert!(!may_have_submodules(&git_dir, &config));

    // Split index references a second file through the `link` extension.
    lab.plain(&project, &["update-index", "--split-index"]);
    assert!(may_have_submodules(&git_dir, &config));

    // Index with EOIE/IEOT extensions falls back to listing entries.
    let mut with_eoie = raw[..raw.len() - 20].to_vec();
    with_eoie.extend_from_slice(b"EOIE");
    with_eoie.extend_from_slice(&24u32.to_be_bytes());
    with_eoie.extend_from_slice(&[0u8; 24]);
    with_eoie.extend_from_slice(&[0u8; 20]);
    resign_index(&mut with_eoie);
    assert!(index_may_have_submodules(&with_eoie));

    // Normal submodule (0o160000).
    let inner = lab.repository("inner");
    let with_sub = lab.repository("with-sub");
    lab.plain(
        &with_sub,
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
    let sub_git_dir = with_sub.join(".git");
    let sub_config = config_text(std::slice::from_ref(&sub_git_dir)).unwrap();
    assert!(may_have_submodules(&sub_git_dir, &sub_config));
}

#[test]
fn other_gitlink_mode_spellings_are_checked() {
    for mode in [0o160000, 0o160644, 0o160755, 0o160001, 0o167777, 0o20160000] {
        assert!(is_submodule_mode(mode), "{mode:#o}");
    }
    for mode in [0o100644, 0o100755, 0o120000, 0o040000, 0o140000, 0o170000] {
        assert!(!is_submodule_mode(mode), "{mode:#o}");
    }

    let lab = Lab::new();
    let inner = lab.repository("inner");
    fs::write(inner.join(".gitattributes"), "*.md filter=in\n").unwrap();
    lab.commit(&inner);

    let project = lab.repository("project");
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
    lab.plain(
        &project.join("sub"),
        &["config", "filter.in.clean", &lab.program("sub-filter")],
    );
    lab.started();

    let git_dir = project.join(".git");
    let config = config_text(std::slice::from_ref(&git_dir)).unwrap();
    let index_path = git_dir.join("index");
    let base_index = fs::read(&index_path).unwrap();
    let sub_pos = entry_offset_in_v2_v3(&base_index, b"sub");

    for (step, mode) in [0o160644u32, 0o160755, 0o20160000].into_iter().enumerate() {
        let mut patched = base_index.clone();
        patched[sub_pos + 24..sub_pos + 28].copy_from_slice(&mode.to_be_bytes());
        resign_index(&mut patched);
        fs::write(&index_path, &patched).unwrap();

        assert!(may_have_submodules(&git_dir, &config), "{mode:#o}");

        fs::write(project.join("sub/docs/a.md"), format!("p{step}!\n")).unwrap();
        let _ = quiet(
            Command::new("git")
                .args(["status", "--porcelain"])
                .current_dir(&project),
        )
        .output()
        .unwrap();
        assert_eq!(lab.started(), ["sub-filter"], "plain git {mode:#o}");

        fs::write(project.join("sub/docs/a.md"), format!("o{step}!\n")).unwrap();
        let (worked, _) = lab.ours(&project, &["status", "--porcelain"]);
        assert!(worked, "ours {mode:#o}");
        assert_eq!(lab.started(), Vec::<String>::new(), "ours {mode:#o}");
    }
}

#[test]
fn index_check_answers_maybe_for_mismatched_name_length() {
    let lab = Lab::new();
    let project = lab.repository("project");
    fs::write(project.join("docs/b.md"), "two\n").unwrap();
    lab.commit(&project);

    let index_path = project.join(".git/index");
    let base_index = fs::read(&index_path).unwrap();
    assert!(!index_may_have_submodules(&base_index));

    let entry_pos = entry_offset_in_v2_v3(&base_index, b"docs/a.md");
    let orig_flags = u16::from_be_bytes([base_index[entry_pos + 60], base_index[entry_pos + 61]]);
    for fake_len in [2u16, 12, 0x0fff] {
        let mut patched = base_index.clone();
        let flags = (orig_flags & !0x0fff) | fake_len;
        patched[entry_pos + 60..entry_pos + 62].copy_from_slice(&flags.to_be_bytes());
        resign_index(&mut patched);
        assert!(index_may_have_submodules(&patched), "v2 len={fake_len:#x}");
    }

    lab.plain(&project, &["update-index", "--index-version", "4"]);
    let v4_index = fs::read(&index_path).unwrap();
    assert!(!index_may_have_submodules(&v4_index));
    let mut patched_v4 = v4_index.clone();
    let v4_flags = u16::from_be_bytes([patched_v4[12 + 60], patched_v4[12 + 61]]);
    let bad_flags = (v4_flags & !0x0fff) | 2;
    patched_v4[12 + 60..12 + 62].copy_from_slice(&bad_flags.to_be_bytes());
    resign_index(&mut patched_v4);
    assert!(index_may_have_submodules(&patched_v4), "v4 mismatched len");
}

#[test]
fn sha256_repository_submodules_are_checked() {
    let lab = Lab::new();
    let init_sha256 = |name: &str| {
        let folder = lab.path(name);
        fs::create_dir_all(folder.join("docs")).unwrap();
        lab.plain(
            &folder,
            &["init", "-q", "-b", "main", "--object-format=sha256"],
        );
        fs::write(folder.join("docs/a.md"), "one\n").unwrap();
        lab.commit(&folder);
        folder
    };

    let inner = init_sha256("inner-sha256");
    fs::write(inner.join(".gitattributes"), "*.md filter=in\n").unwrap();
    lab.commit(&inner);

    let project = init_sha256("project-sha256");
    let git_dir = project.join(".git");
    let config = config_text(std::slice::from_ref(&git_dir)).unwrap();
    let raw_index = fs::read(git_dir.join("index")).unwrap();
    assert!(may_have_submodules(&git_dir, &config));
    assert!(index_may_have_submodules(&raw_index));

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
    lab.plain(
        &project.join("sub"),
        &["config", "filter.in.clean", &lab.program("sub-filter")],
    );
    lab.started();

    fs::write(project.join("sub/docs/a.md"), "two\n").unwrap();
    let _ = quiet(
        Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&project),
    )
    .output()
    .unwrap();
    assert_eq!(lab.started(), ["sub-filter"]);

    fs::write(project.join("sub/docs/a.md"), "new\n").unwrap();
    let (worked, _) = lab.ours(&project, &["status", "--porcelain"]);
    assert!(worked);
    assert_eq!(lab.started(), Vec::<String>::new());
}
