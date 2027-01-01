//! The Git settings every `git` that Ghostex starts gets, so a project cannot choose programs for it.
//!
//! CDXC:Git 2026-12-24 DECISION:
//! User (Q2710) chose "quiet": Git calls Ghostex makes on its own never start a project's commands, and nothing asks or tells the user about it: no trust question, no new card, no setting.
//!
//! CDXC:Git 2026-12-24 WHY:
//! Git settings that travel with a project can name programs, and Git starts them on plain reads: `core.fsmonitor` and a `post-index-change` hook on `status`, `filter.*.clean` on `status` and `diff` of changed files, `diff.external` and `diff.*.textconv` on `diff`, `gpg.program` through `log.showSignature`, and `core.sshCommand` or an `ext::` address when a partial clone lacks an object. A copied folder brings its own `.git/config`, and a clone can hold a folder laid out as a bare repository. Ghostex reads projects without the user asking, so its reads take none of those programs from the project. What the user set up in their own Git config stays: only settings from the project's files are switched off, and only when the project has them.
//! Commands the user asked for (commit, push, a new worktree) keep the project's hooks, filters and sign-in; only `core.fsmonitor` is off there, which changes nothing but speed.
//! SEE-ALSO: server/src/platform/git_program.rs, server/src/typed_operations/values.rs, apps/desktop/src/app/helpers/manage_docs/git_baseline.rs.

use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

/// For every command. `false` also keeps Git's own watcher daemon from being started.
const EVERY_COMMAND: &[&str] = &["core.fsmonitor=false"];

/// For reads and Ghostex's own bookkeeping, on top of `EVERY_COMMAND`. `diff.submodule` because the other forms run a second
/// `git diff` inside each submodule, without the flags `diff_flags` adds.
const READS: &[&str] = &[
    "core.hooksPath=/dev/null",
    "log.showSignature=false",
    "diff.submodule=short",
    "tag.gpgSign=false",
];

/// Git then takes a bare repository only when it is named, never because a folder looks like one.
const NAMED_BARE_ONLY: &str = "safe.bareRepository=explicit";

/// How long looking at the project's own Git files may take. Some folders (a stalled network
/// drive) block every read for good, and callers put their time limit on the `git` they start.
const LOOK_TIMEOUT: Duration = Duration::from_secs(5);

/// Git refuses this flag, so a call whose project could not be looked at fails and reads nothing.
const REFUSED: &str = "--ghostex-could-not-check-this-project";

/// More nested repositories than any real project has.
const MAX_REPOSITORIES: usize = 2000;

/// What to start `git` with in place of the plain arguments. The caller sets the folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct GitCall {
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

/// Who wanted a command that changes something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedBy {
    /// The user, or something they set up to run: the project's hooks and filters run as they
    /// would in a terminal. A read is a read here too, and starts nothing.
    User,
    /// Ghostex, for its own bookkeeping (a hidden ref, a temporary branch's name).
    Ghostex,
}

/// The arguments and variables for `program args` in `cwd`. `path` is the PATH the caller gives
/// the command, when it is not this process's own.
pub fn git_call<S: AsRef<OsStr>>(
    asked_by: AskedBy,
    program: &OsStr,
    path: Option<&OsStr>,
    cwd: &Path,
    args: &[S],
) -> GitCall {
    let args: Vec<OsString> = args.iter().map(|arg| arg.as_ref().to_os_string()).collect();
    let words = Words::of(cwd, &args);
    let mut call = GitCall::default();
    settings(&mut call.args, EVERY_COMMAND);
    let read = match (words.read, asked_by) {
        (Some(read), _) => read,
        (None, AskedBy::Ghostex) => Read {
            files: true,
            submodules: true,
            diff_flags: &[],
        },
        (None, AskedBy::User) => {
            call.args.extend(args);
            return call;
        }
    };
    settings(&mut call.args, READS);
    let git = Git {
        program: program.to_os_string(),
        path: path.map(OsStr::to_os_string),
    };
    let mut folders = vec![(words.folder.clone(), words.git_dir)];
    if let Some(worktree) = words.worktree {
        folders.insert(0, (words.folder.join(worktree), None));
    }
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(look(&git, folders, read));
    });
    match receiver.recv_timeout(LOOK_TIMEOUT).ok().flatten() {
        Some(found) => {
            if !found.is_bare_project {
                settings(&mut call.args, &[NAMED_BARE_ONLY]);
            }
            let mut spelled = Vec::new();
            for (key, value) in found.switched_off() {
                // `-c` splits at the first `=`, so a name that holds one goes through variables.
                if key.contains('=') {
                    spelled.push((key, value));
                } else {
                    settings(&mut call.args, &[&format!("{key}={value}")]);
                }
            }
            call.env = settings_in_environment(&spelled);
            if found.names_transport_program {
                call.env.push(("GIT_ALLOW_PROTOCOL".into(), "none".into()));
            }
        }
        None => call.args.push(REFUSED.into()),
    }
    for (index, arg) in args.into_iter().enumerate() {
        call.args.push(arg);
        if index == words.subcommand {
            call.args.extend(read.diff_flags.iter().map(OsString::from));
        }
    }
    call
}

/// `program args` in `cwd` with the settings above, ready to start.
pub fn git_command<S: AsRef<OsStr>>(
    asked_by: AskedBy,
    program: impl AsRef<OsStr>,
    cwd: &Path,
    args: &[S],
) -> Command {
    let call = git_call(asked_by, program.as_ref(), None, cwd, args);
    let mut command = Command::new(program);
    command.args(call.args).envs(call.env).current_dir(cwd);
    command
}

/// `EVERY_COMMAND` as variables, for a program that starts `git` itself (`gh`, `glab`, `bd`).
pub fn environment_for_git_users() -> Vec<(OsString, OsString)> {
    settings_in_environment(&[("core.fsmonitor".to_string(), "false")])
}

/// The folder to ask Git about files in `folder`: `folder` itself, or the main folder of the
/// project around it when `folder` is in a bare repository's layout inside that project. Git takes
/// such a folder for a repository of its own, or refuses it under `NAMED_BARE_ONLY`; its files
/// belong to the project.
pub fn folder_to_ask(folder: &Path) -> PathBuf {
    match Surroundings::of(folder) {
        Surroundings {
            nested_bare: true,
            project: Some(project),
            ..
        } => project,
        _ => folder.to_path_buf(),
    }
}

fn settings<S: AsRef<str>>(args: &mut Vec<OsString>, settings: &[S]) {
    for setting in settings {
        args.push("-c".into());
        args.push(setting.as_ref().into());
    }
}

/// Settings as `GIT_CONFIG_*` variables (Git 2.31 and later), after any the user already has.
fn settings_in_environment(settings: &[(String, &str)]) -> Vec<(OsString, OsString)> {
    if settings.is_empty() {
        return Vec::new();
    }
    let first = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|count| count.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut env = vec![(
        "GIT_CONFIG_COUNT".into(),
        (first + settings.len()).to_string().into(),
    )];
    for (index, (key, value)) in settings.iter().enumerate() {
        let index = first + index;
        env.push((format!("GIT_CONFIG_KEY_{index}").into(), key.into()));
        env.push((format!("GIT_CONFIG_VALUE_{index}").into(), value.into()));
    }
    env
}

/// What a read looks at beyond Git's own database.
#[derive(Clone, Copy, Default)]
struct Read {
    /// Files in the work tree, which Git runs through `filter.*` before it compares them.
    files: bool,
    /// The files of the submodules too.
    submodules: bool,
    diff_flags: &'static [&'static str],
}

struct Words {
    folder: PathBuf,
    git_dir: Option<PathBuf>,
    /// Where the subcommand is in the arguments.
    subcommand: usize,
    /// `None` for a command that changes something, and for one `read_of` does not know.
    read: Option<Read>,
    /// The worktree `git worktree remove` checks for changes, another folder than its own.
    worktree: Option<PathBuf>,
}

impl Words {
    fn of(cwd: &Path, args: &[OsString]) -> Self {
        let mut words = Self {
            folder: cwd.to_path_buf(),
            git_dir: None,
            subcommand: args.len(),
            read: None,
            worktree: None,
        };
        let mut index = 0;
        while let Some(arg) = args.get(index) {
            let text = arg.to_string_lossy();
            let value = args.get(index + 1);
            match text.as_ref() {
                "-C" => {
                    if let Some(value) = value {
                        words.folder.push(value);
                    }
                    index += 2;
                }
                "--git-dir" => {
                    words.git_dir = value.map(|value| words.folder.join(value));
                    index += 2;
                }
                "-c" | "--work-tree" | "--namespace" | "--config-env" => index += 2,
                option if option.starts_with('-') => {
                    if let Some(value) = option.strip_prefix("--git-dir=") {
                        words.git_dir = Some(words.folder.join(value));
                    }
                    index += 1;
                }
                subcommand => {
                    words.subcommand = index;
                    let rest = &args[index + 1..];
                    words.read = read_of(subcommand, rest);
                    if subcommand == "worktree" && rest.first().is_some_and(|arg| arg == "remove") {
                        words.worktree = rest.last().map(PathBuf::from);
                    }
                    break;
                }
            }
        }
        words
    }
}

/// How `subcommand` reads, `None` when it may change something. A new kind of background read
/// belongs in this list.
fn read_of(subcommand: &str, rest: &[OsString]) -> Option<Read> {
    let rest: Vec<_> = rest.iter().map(|arg| arg.to_string_lossy()).collect();
    let first = rest.first().map(|arg| arg.as_ref()).unwrap_or_default();
    let has = |wanted: &[&str]| rest.iter().any(|arg| wanted.contains(&arg.as_ref()));
    let submodules = !has(&["--ignore-submodules=dirty", "--ignore-submodules=all"]);
    const NO_PROGRAMS: &[&str] = &["--no-ext-diff", "--no-textconv"];
    let database = Some(Read::default());
    match subcommand {
        "rev-parse" | "cat-file" | "check-ignore" | "for-each-ref" | "rev-list" | "merge-base"
        | "cherry" | "show-ref" | "ls-tree" => database,
        "symbolic-ref" if rest.iter().filter(|arg| !arg.starts_with('-')).count() < 2 => database,
        "worktree" | "stash" if first == "list" => database,
        // Neither runs a hook. Removing compares the worktree's files first, as `status` does, and
        // refuses one with submodules.
        "worktree" if first == "prune" => database,
        "worktree" if first == "remove" => Some(Read {
            files: true,
            ..Read::default()
        }),
        "remote" if matches!(first, "" | "-v" | "get-url") => database,
        "branch" if first == "--show-current" => database,
        "log" | "show" => Some(Read {
            diff_flags: NO_PROGRAMS,
            ..Read::default()
        }),
        "ls-files" => Some(Read {
            files: true,
            ..Read::default()
        }),
        "status" => Some(Read {
            files: true,
            submodules,
            diff_flags: &[],
        }),
        "submodule" if first == "status" => Some(Read {
            files: true,
            submodules: true,
            diff_flags: &[],
        }),
        "diff" | "diff-files" | "diff-index" | "diff-tree" => Some(Read {
            files: true,
            submodules: submodules && !has(&["--cached", "--staged", "--no-index"]),
            diff_flags: NO_PROGRAMS,
        }),
        _ => None,
    }
}

/// What a project's own Git files ask for.
#[derive(Default)]
struct Found {
    /// The project is itself a bare repository, in no other project.
    is_bare_project: bool,
    /// `filter.<name>` sections that name a program, by `<name>`.
    filters: Vec<String>,
    /// A fetch could start a program the project names.
    names_transport_program: bool,
}

impl Found {
    fn switched_off(&self) -> impl Iterator<Item = (String, &'static str)> + '_ {
        self.filters.iter().flat_map(|name| {
            [("clean", ""), ("process", ""), ("required", "false")]
                .map(|(key, value)| (format!("filter.{name}.{key}"), value))
        })
    }
}

/// Reads the settings of the repositories around `folders` (each with its Git folder when that one
/// was named; the command's own is last), and of their submodules when the read goes into them.
/// `None` when they could not be read.
fn look(git: &Git, folders: Vec<(PathBuf, Option<PathBuf>)>, read: Read) -> Option<Found> {
    let mut found = Found::default();
    let mut seen = HashSet::new();
    let mut waiting = folders;
    let mut is_first = true;
    while let Some((folder, git_dir)) = waiting.pop() {
        if !seen.insert(folder.clone()) {
            continue;
        }
        if seen.len() > MAX_REPOSITORIES {
            return None;
        }
        let git_dirs = match &git_dir {
            Some(git_dir) => vec![git_dir.clone()],
            None => {
                let around = Surroundings::of(&folder);
                if is_first {
                    found.is_bare_project = around.is_bare_project;
                }
                around.git_dirs
            }
        };
        is_first = false;
        let config = config_text(&git_dirs)?;
        let names = |word: &str| config.contains(word);
        // An included file can hold anything.
        let includes = names("[include");
        found.names_transport_program |= includes
            || [
                "sshcommand",
                "protocol",
                "vcs",
                "uploadpack",
                "gitproxy",
                "askpass",
                "helper",
            ]
            .into_iter()
            .any(names);
        // Only the quoted part of a section name can be written with needless backslashes.
        let lfs_extension = names("[lfs") && (names("extension.") || names("\\"));
        if read.files && (includes || names("[filter") || lfs_extension) {
            for name in git.project_filters(&folder, git_dir.as_deref())? {
                if !found.filters.contains(&name) {
                    found.filters.push(name);
                }
            }
        }
        if read.submodules
            && git_dirs
                .iter()
                .any(|git_dir| may_have_submodules(git_dir, &config))
        {
            // Git goes into a submodule with its own Git folder named, and skips one without.
            waiting.extend(
                git.submodule_folders(&folder, git_dir.as_deref())?
                    .into_iter()
                    .filter_map(|sub| git_dir_in(&sub).map(|git_dir| (sub, Some(git_dir)))),
            );
        }
    }
    Some(found)
}

struct Git {
    program: OsString,
    path: Option<OsString>,
}

impl Git {
    /// Exit code and output of a question that itself starts nothing.
    fn ask(&self, folder: &Path, git_dir: Option<&Path>, args: &[&str]) -> Option<(i32, Vec<u8>)> {
        let mut settings_and_args = Vec::new();
        settings(&mut settings_and_args, EVERY_COMMAND);
        settings(&mut settings_and_args, READS);
        // Which repository Git takes here is the caller's question; the owner check is too.
        settings(&mut settings_and_args, &["safe.directory=*"]);
        if let Some(git_dir) = git_dir {
            settings_and_args.push("--git-dir".into());
            settings_and_args.push(git_dir.into());
        }
        let mut command = Command::new(&self.program);
        command
            .args(settings_and_args)
            .args(args)
            .current_dir(folder)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_ALLOW_PROTOCOL", "none")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command.output().ok()?;
        Some((output.status.code()?, output.stdout))
    }

    /// The `<name>` of each `filter.<name>` the project's own settings give a program to.
    fn project_filters(&self, folder: &Path, git_dir: Option<&Path>) -> Option<Vec<String>> {
        const KEYS: &str = r"^(filter\..*\.(clean|process)|lfs\.extension\..*\.clean)$";
        let list = |scope: &str| {
            self.ask(
                folder,
                git_dir,
                &[
                    "config",
                    scope,
                    "--includes",
                    "--null",
                    "--get-regexp",
                    KEYS,
                ],
            )
        };
        let mut names = Vec::new();
        // `--worktree` fails in a repository without settings of its own for each worktree.
        let worktree = list("--worktree").filter(|(code, _)| *code == 0);
        // 1 is "none"; 128 is "no repository here", where nothing applies either.
        let local = list("--local").filter(|(code, _)| matches!(code, 0 | 1 | 128))?;
        for entry in worktree
            .iter()
            .chain([&local])
            .flat_map(|(_, output)| output.split(|byte| *byte == 0))
        {
            let entry = std::str::from_utf8(entry).ok()?;
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            let name = if key.starts_with("lfs.") {
                // Git LFS runs these itself, from whichever config names its filter.
                "lfs"
            } else if value.is_empty() || is_known_filter(value) {
                continue;
            } else {
                match key
                    .strip_prefix("filter.")
                    .and_then(|key| key.rsplit_once('.'))
                {
                    Some((name, _)) => name,
                    None => continue,
                }
            };
            names.push(name.to_string());
        }
        Some(names)
    }

    fn submodule_folders(&self, folder: &Path, git_dir: Option<&Path>) -> Option<Vec<PathBuf>> {
        let (0, top) = self.ask(folder, git_dir, &["rev-parse", "--show-toplevel"])? else {
            return Some(Vec::new());
        };
        let top = path_from_git(top.strip_suffix(b"\n").unwrap_or(&top))?;
        let (0, listed) = self.ask(
            folder,
            git_dir,
            &["ls-files", "--stage", "--full-name", "-z", "--", ":/"],
        )?
        else {
            return None;
        };
        let mut folders = Vec::new();
        for entry in listed.split(|byte| *byte == 0) {
            if entry.is_empty() {
                continue;
            }
            let tab = entry.iter().position(|byte| *byte == b'\t')?;
            let mode = entry[..tab].split(|byte| *byte == b' ').next()?;
            let mode = u32::from_str_radix(std::str::from_utf8(mode).ok()?, 8).ok()?;
            if is_submodule_mode(mode) {
                folders.push(top.join(path_from_git(&entry[tab + 1..])?));
            }
        }
        Some(folders)
    }
}

#[cfg(unix)]
fn path_from_git(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_from_git(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

/// Whether `command` is exactly what `git lfs install --local` or `git-crypt unlock` writes into a
/// project. Both programs are the user's own, and without them their files would all look changed.
fn is_known_filter(command: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || " -_=%\"".contains(c);
    if !command.chars().all(plain) {
        return false;
    }
    let command = command.replace('"', "");
    let mut words = command.split_whitespace();
    matches!(
        (words.next(), words.next()),
        (Some("git-lfs"), Some("clean" | "filter-process")) | (Some("git-crypt"), Some("clean"))
    )
}

/// The Git folders at and above a folder.
#[derive(Default)]
struct Surroundings {
    /// Every one of them, nearest first. Git's own idea of a valid one is stricter than
    /// `is_git_dir`, so it may take a later one.
    git_dirs: Vec<PathBuf>,
    /// The nearest folder with a `.git`.
    project: Option<PathBuf>,
    /// The nearest one is a bare layout inside `project`, and not that project's own database.
    nested_bare: bool,
    is_bare_project: bool,
}

impl Surroundings {
    fn of(folder: &Path) -> Self {
        let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let mut around = Self::default();
        let mut bare: Option<PathBuf> = None;
        for ancestor in folder.ancestors() {
            if let Some(git_dir) = git_dir_in(ancestor) {
                if around.project.is_none() {
                    around.project = Some(ancestor.to_path_buf());
                    around.nested_bare = bare.as_ref().is_some_and(|bare| {
                        *bare != canonical(&git_dir) && *bare != canonical(&common_dir(&git_dir))
                    });
                }
                around.git_dirs.push(git_dir);
            }
            if is_git_dir(ancestor) {
                if around.project.is_none() && bare.is_none() {
                    bare = Some(ancestor.to_path_buf());
                }
                around.git_dirs.push(ancestor.to_path_buf());
            }
        }
        around.is_bare_project = bare.is_some() && !around.nested_bare;
        around
    }
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The Git folder `<folder>/.git` is or points to.
fn git_dir_in(folder: &Path) -> Option<PathBuf> {
    let dot_git = folder.join(".git");
    if fs::metadata(&dot_git).ok()?.is_dir() {
        return is_git_dir(&dot_git).then_some(dot_git);
    }
    let pointer = fs::read(&dot_git).ok()?;
    let target = pointer.strip_prefix(b"gitdir:")?;
    Some(folder.join(path_from_git(target.trim_ascii())?))
}

fn is_git_dir(folder: &Path) -> bool {
    let has = |name: &str| folder.join(name).symlink_metadata().is_ok();
    has("HEAD") && (has("commondir") || (has("objects") && has("refs")))
}

/// Where a worktree's Git folder keeps what it shares with the main checkout, else itself.
fn common_dir(git_dir: &Path) -> PathBuf {
    fs::read(git_dir.join("commondir"))
        .ok()
        .and_then(|shared| Some(git_dir.join(path_from_git(shared.trim_ascii())?)))
        .unwrap_or_else(|| git_dir.to_path_buf())
}

/// The project's settings files as one lowercase text. Section and key names are written out in
/// them, a section's right after its `[`, so what is not in it is not set. `None` when one exists and cannot be read.
fn config_text(git_dirs: &[PathBuf]) -> Option<String> {
    let mut text = String::new();
    for git_dir in git_dirs {
        for file in [
            common_dir(git_dir).join("config"),
            git_dir.join("config.worktree"),
        ] {
            match fs::read(file) {
                Ok(bytes) => text.push_str(&String::from_utf8_lossy(&bytes).to_ascii_lowercase()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return None,
            }
            text.push('\n');
        }
    }
    Some(text)
}

/// Whether a Git file mode has the gitlink type bits (`S_IFGITLINK`).
fn is_submodule_mode(mode: u32) -> bool {
    mode & 0o170000 == 0o160000
}

/// Whether the index can hold a submodule: walks SHA-1 v2–v4 entries and answers `true` for modes
/// other than plain files, executables and symlinks, for unexpected layouts, and for SHA-256
/// repositories. Saves listing every file of a project without any.
fn may_have_submodules(git_dir: &Path, config: &str) -> bool {
    let index = match fs::read(git_dir.join("index")) {
        Ok(index) => index,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    if config.contains("objectformat") || config.contains("[include") {
        return true;
    }
    index_may_have_submodules(&index)
}

fn index_may_have_submodules(index: &[u8]) -> bool {
    const HEADER: usize = 12;
    const CHECKSUM: usize = 20;
    const ENTRY_FIXED: usize = 62;
    const EXTENDED_FLAG: u16 = 0x4000;
    const NAME_MASK: u16 = 0x0fff;

    let Some(end) = index.len().checked_sub(CHECKSUM) else {
        return true;
    };
    if end < HEADER || &index[..4] != b"DIRC" {
        return true;
    }
    let version = u32::from_be_bytes([index[4], index[5], index[6], index[7]]);
    if !matches!(version, 2..=4) {
        return true;
    }
    let count = u32::from_be_bytes([index[8], index[9], index[10], index[11]]) as usize;
    let body = &index[..end];
    if end >= 32 && &body[end - 32..end - 28] == b"EOIE" {
        return true;
    }

    let mut pos = HEADER;
    let mut prev_name_len = 0usize;
    for _ in 0..count {
        let Some(entry) = body.get(pos..) else {
            return true;
        };
        if entry.len() < ENTRY_FIXED {
            return true;
        }
        let mode = u32::from_be_bytes([entry[24], entry[25], entry[26], entry[27]]);
        if is_submodule_mode(mode) || !matches!(mode, 0o100644 | 0o100755 | 0o120000) {
            return true;
        }
        let flags = u16::from_be_bytes([entry[60], entry[61]]);
        let extended = flags & EXTENDED_FLAG != 0;
        if extended && version == 2 {
            return true;
        }
        let header_len = if extended {
            ENTRY_FIXED + 2
        } else {
            ENTRY_FIXED
        };
        if entry.len() < header_len {
            return true;
        }
        let stored_len = usize::from(flags & NAME_MASK);

        if version == 4 {
            let mut offset = header_len;
            let Some(strip) = decode_varint(entry, &mut offset) else {
                return true;
            };
            let Some(suffix_len) = entry[offset..].iter().position(|byte| *byte == 0) else {
                return true;
            };
            let Some(full_len) = prev_name_len
                .checked_sub(strip)
                .and_then(|kept| kept.checked_add(suffix_len))
            else {
                return true;
            };
            if full_len == 0 || stored_len != full_len.min(usize::from(NAME_MASK)) {
                return true;
            }
            prev_name_len = full_len;
            let Some(next) = pos
                .checked_add(offset)
                .and_then(|after| after.checked_add(suffix_len))
                .and_then(|after| after.checked_add(1))
            else {
                return true;
            };
            if next > end {
                return true;
            }
            pos = next;
        } else {
            let Some(actual_len) = entry[header_len..].iter().position(|byte| *byte == 0) else {
                return true;
            };
            if actual_len == 0 || stored_len != actual_len.min(usize::from(NAME_MASK)) {
                return true;
            }
            let Some(entry_len) = header_len
                .checked_add(actual_len)
                .and_then(|len| len.checked_add(8))
                .map(|len| len & !7)
            else {
                return true;
            };
            let Some(next) = pos.checked_add(entry_len) else {
                return true;
            };
            if next > end {
                return true;
            }
            if entry[header_len + actual_len..entry_len]
                .iter()
                .any(|byte| *byte != 0)
            {
                return true;
            }
            pos = next;
        }
    }

    if body[pos..]
        .windows(4)
        .any(|bytes| bytes == b"EOIE" || bytes == b"IEOT")
    {
        return true;
    }

    while pos < end {
        let Some(header) = pos
            .checked_add(8)
            .and_then(|hdr_end| body.get(pos..hdr_end))
        else {
            return true;
        };
        if !matches!(&header[..4], b"TREE" | b"REUC" | b"UNTR" | b"FSMN") {
            return true;
        }
        let ext_len = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let Some(next) = pos
            .checked_add(8)
            .and_then(|after| after.checked_add(ext_len))
        else {
            return true;
        };
        if next > end {
            return true;
        }
        pos = next;
    }

    pos != end
}

fn decode_varint(bytes: &[u8], offset: &mut usize) -> Option<usize> {
    let mut byte = *bytes.get(*offset)?;
    *offset += 1;
    let mut value = usize::from(byte & 0x7f);
    while byte & 0x80 != 0 {
        value = value.checked_add(1)?;
        byte = *bytes.get(*offset)?;
        *offset += 1;
        value = value
            .checked_mul(128)?
            .checked_add(usize::from(byte & 0x7f))?;
    }
    Some(value)
}

#[cfg(test)]
#[path = "git_safety_tests.rs"]
mod tests;
