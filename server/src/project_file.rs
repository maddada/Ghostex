//! A repository's own worktree setup and cleanup commands, read from the files two other apps
//! already keep in repositories, so a repo set up for them works in Ghostex with nothing to add:
//! Cursor's `.cursor/worktrees.json` (setup commands, per OS) and Conductor's
//! `.conductor/settings.toml` (with `.conductor/settings.local.toml` over it) or `conductor.json`
//! (setup, and archive as the cleanup command).
//!
//! CDXC:Worktrees 2026-12-03 DECISION:
//! User, on the chat features page: "I believe see already support a file that does this that's a
//! standard format". Picks: Q5412 "Your settings win" (a project's own worktree command in Ghostex
//! beats the file), Q5828 ["cursor", "conductor"] (read Cursor's .cursor/worktrees.json and
//! Conductor's conductor.json and .conductor/settings.toml; no Ghostex file of its own), Q5829
//! "trust once" ("One yes per repo, then any command in its file runs, changed or not"). Ghostex
//! asks "Trust <project>'s project file?" with Not now and Trust this project before the first
//! worktree that would run the file's commands, remembers a yes for the repository, and never runs
//! a file it was not told to trust: a client that cannot ask (an older phone, the CLI, an
//! automation) gets today's behaviour, the Global Default, until the user trusts the project.
//!
//! CDXC:Worktrees 2026-12-03 WHY:
//! Order: the project's own worktree command, then a trusted project file, then the Global Default.
//! The file beats the Global Default because trusting a project would otherwise change nothing for
//! anyone who set a Global Default, and the file is the more specific of the two.
//! SEE-ALSO: server/src/typed_operations/project_setup.rs (runs the setup),
//! server/src/server/worktree_ops/project_file.rs (the ask, the cleanup and `/api/projectFile`),
//! apps/desktop/src/app/project_file_trust.rs (the desktop's dialog).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

/// A client that can show the trust dialog sets this on a worktree-creating request; gxserver then
/// refuses with [`TRUST_ERROR_CODE`] instead of creating a worktree whose file it may not run.
pub(crate) const ASK_PARAM: &str = "askProjectFileTrust";
/// The refusal's error code. The client asks, then sends the request again.
pub(crate) const TRUST_ERROR_CODE: &str = "projectFileTrust";

const CURSOR_FILE: &str = ".cursor/worktrees.json";
const CONDUCTOR_TOML: &str = ".conductor/settings.toml";
const CONDUCTOR_LOCAL_TOML: &str = ".conductor/settings.local.toml";
const CONDUCTOR_JSON: &str = "conductor.json";
const TRUST_STORE_FILE: &str = "project-file-trust.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectFileKind {
    Cursor,
    Conductor,
}

/// The commands one project file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectFile {
    pub(crate) kind: ProjectFileKind,
    /// The file as the dialog names it (".cursor/worktrees.json").
    pub(crate) name: &'static str,
    /// Run one after another in each new worktree; the first that fails stops the rest.
    pub(crate) setup: Vec<String>,
    /// Run in a worktree before Ghostex deletes it (Conductor's archive script).
    pub(crate) cleanup: Vec<String>,
}

impl ProjectFile {
    fn has_commands(&self) -> bool {
        !self.setup.is_empty() || !self.cleanup.is_empty()
    }

    pub(crate) fn json(&self) -> Value {
        json!({
            "name": self.name,
            "kind": match self.kind {
                ProjectFileKind::Cursor => "cursor",
                ProjectFileKind::Conductor => "conductor",
            },
            "setup": self.setup,
            "cleanup": self.cleanup,
        })
    }
}

/// The project file in `worktree` (the new checkout, which may carry a newer file than the main
/// one, as Cursor reads it) or else in `root`, the repository's main checkout.
pub(crate) fn read_project_file(worktree: Option<&Path>, root: &Path) -> Option<ProjectFile> {
    worktree
        .and_then(read_project_file_in)
        .or_else(|| read_project_file_in(root))
}

/// The first project file in `folder`: Cursor's, then Conductor's.
pub(crate) fn read_project_file_in(folder: &Path) -> Option<ProjectFile> {
    read_cursor_file(folder)
        .or_else(|| read_conductor_file(folder))
        .filter(ProjectFile::has_commands)
}

/// `.cursor/worktrees.json`: `setup-worktree-unix` (macOS and Linux) or `setup-worktree-windows`
/// first, then `setup-worktree`; each is a list of commands or the path of a script next to the
/// file.
fn read_cursor_file(folder: &Path) -> Option<ProjectFile> {
    let path = folder.join(CURSOR_FILE);
    let value: Value = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
    let os_key = if cfg!(windows) {
        "setup-worktree-windows"
    } else {
        "setup-worktree-unix"
    };
    let entry = value
        .get(os_key)
        .filter(|entry| !entry.is_null())
        .or_else(|| value.get("setup-worktree"));
    let setup = match entry {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(script)) => path
            .parent()
            .and_then(|dir| script_command(folder, dir, script.trim()))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    Some(ProjectFile {
        kind: ProjectFileKind::Cursor,
        name: CURSOR_FILE,
        setup,
        cleanup: Vec::new(),
    })
}

/// The command that runs the script `relative` (next to `.cursor/worktrees.json`), or nothing
/// when it leaves the repository or is not there.
fn script_command(folder: &Path, dir: &Path, relative: &str) -> Option<String> {
    let relative_path = Path::new(relative);
    if relative.is_empty()
        || relative_path.is_absolute()
        || relative_path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::Prefix(_)))
    {
        return None;
    }
    let script = dir.join(relative_path);
    if !script.is_file() || !script.starts_with(folder) {
        return None;
    }
    let text = script.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        Some(format!(
            "& '{}'",
            crate::platform::shell::powershell_single_quoted_content(&text)
        ))
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let quoted = crate::platform::shell::shell_quote(&text);
        let executable = fs::metadata(&script)
            .map(|meta| meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        if executable {
            return Some(quoted);
        }
        let first_line = fs::read_to_string(&script)
            .ok()
            .and_then(|body| body.lines().next().map(str::to_string))
            .unwrap_or_default();
        let shell = if first_line.starts_with("#!") && first_line.contains("bash") {
            "bash"
        } else {
            "sh"
        };
        Some(format!("{shell} {quoted}"))
    }
}

/// Conductor's committed `.conductor/settings.toml` with `.conductor/settings.local.toml` over it
/// (`[scripts] setup`, `archive`), or, in a repository without the TOML file, `conductor.json`
/// (`scripts.setup`, `scripts.archive`), as Conductor itself read them.
fn read_conductor_file(folder: &Path) -> Option<ProjectFile> {
    let (name, scripts) = match read_toml_scripts(&folder.join(CONDUCTOR_TOML)) {
        Some(mut scripts) => {
            if let Some(local) = read_toml_scripts(&folder.join(CONDUCTOR_LOCAL_TOML)) {
                scripts.extend(local);
            }
            (CONDUCTOR_TOML, scripts)
        }
        None => (
            CONDUCTOR_JSON,
            read_json_scripts(&folder.join(CONDUCTOR_JSON))?,
        ),
    };
    let script = |key: &str| -> Vec<String> {
        scripts
            .get(key)
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .map(|text| vec![text.to_string()])
            .unwrap_or_default()
    };
    Some(ProjectFile {
        kind: ProjectFileKind::Conductor,
        name,
        setup: script("setup"),
        cleanup: script("archive"),
    })
}

fn read_toml_scripts(path: &Path) -> Option<BTreeMap<String, String>> {
    let document = fs::read_to_string(path)
        .ok()?
        .parse::<toml_edit::DocumentMut>()
        .ok()?;
    let mut scripts = BTreeMap::new();
    if let Some(table) = document
        .get("scripts")
        .and_then(|item| item.as_table_like())
    {
        for key in ["setup", "archive"] {
            if let Some(text) = table.get(key).and_then(|item| item.as_str()) {
                scripts.insert(key.to_string(), text.to_string());
            }
        }
    }
    Some(scripts)
}

fn read_json_scripts(path: &Path) -> Option<BTreeMap<String, String>> {
    let value: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let scripts = value.get("scripts")?.as_object()?;
    Some(
        ["setup", "archive"]
            .into_iter()
            .filter_map(|key| {
                scripts
                    .get(key)
                    .and_then(Value::as_str)
                    .map(|text| (key.to_string(), text.to_string()))
            })
            .collect(),
    )
}

/// The variables the file's own app gives its scripts, so `cp $ROOT_WORKTREE_PATH/.env .env` and
/// `cp "$CONDUCTOR_ROOT_PATH/.env" .env` work as they do there.
pub(crate) fn script_environment(
    kind: ProjectFileKind,
    root: &Path,
    worktree: &Path,
) -> Vec<(String, String)> {
    let root = root.to_string_lossy().to_string();
    match kind {
        ProjectFileKind::Cursor => vec![("ROOT_WORKTREE_PATH".to_string(), root)],
        ProjectFileKind::Conductor => vec![
            ("CONDUCTOR_ROOT_PATH".to_string(), root),
            (
                "CONDUCTOR_WORKSPACE_PATH".to_string(),
                worktree.to_string_lossy().to_string(),
            ),
            (
                "CONDUCTOR_WORKSPACE_NAME".to_string(),
                worktree
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
            ("CONDUCTOR_IS_LOCAL".to_string(), "1".to_string()),
        ],
    }
}

/// The repository's main checkout for `path`: a linked worktree's `.git` file names its gitdir
/// inside the main checkout's `.git/worktrees/`, so all worktrees of a repo share one trust.
pub(crate) fn main_checkout_root(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let Ok(text) = fs::read_to_string(resolved.join(".git")) else {
        return resolved;
    };
    let Some(gitdir) = text.trim().strip_prefix("gitdir:").map(str::trim) else {
        return resolved;
    };
    let gitdir = resolved.join(gitdir);
    // <main>/.git/worktrees/<name>
    let main = gitdir
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|name| name == "worktrees"))
        .and_then(Path::parent)
        .filter(|dir| dir.file_name().is_some_and(|name| name == ".git"))
        .and_then(Path::parent);
    match main {
        Some(main) => fs::canonicalize(main).unwrap_or_else(|_| main.to_path_buf()),
        None => resolved,
    }
}

fn trust_key(root: &Path) -> String {
    main_checkout_root(root).to_string_lossy().to_string()
}

static TRUST_STORE_WRITE: Mutex<()> = Mutex::new(());

fn trust_store_path() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .app_state_dir
        .join(TRUST_STORE_FILE)
}

fn read_trust_store() -> Map<String, Value> {
    fs::read_to_string(trust_store_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("trusted").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn write_trust_store(trusted: Map<String, Value>) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&json!({ "version": 1, "trusted": trusted }))
        .map_err(std::io::Error::other)?;
    crate::agent_folder_trust::files::write_atomically(&trust_store_path(), &text)
}

/// Whether the user trusted the project file of the repository `root` belongs to.
pub(crate) fn is_trusted(root: &Path) -> bool {
    read_trust_store().contains_key(&trust_key(root))
}

/// Remembers (or, with `trusted` false, forgets) the user's yes for the repository of `root`.
pub(crate) fn set_trusted(root: &Path, trusted: bool) -> std::io::Result<()> {
    let _guard = TRUST_STORE_WRITE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut store = read_trust_store();
    let key = trust_key(root);
    if trusted {
        store.insert(key, json!({ "trustedAt": chrono::Utc::now().to_rfc3339() }));
    } else {
        store.remove(&key);
    }
    write_trust_store(store)
}

/// The project's own worktree command in Ghostex, when it has one.
pub(crate) fn own_worktree_command(project: Option<&Value>) -> Option<String> {
    project
        .and_then(|project| project.get("gitConfig"))
        .and_then(Value::as_object)
        .and_then(|config| config.get("worktreeCommand"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .map(str::to_string)
}

/// The setup a new worktree gets.
#[derive(Clone, Debug)]
pub(crate) enum WorktreeSetup {
    /// The project's own command, or the Global Default.
    Command(String),
    /// A trusted project file's setup commands.
    File { file: ProjectFile, root: PathBuf },
}

/// What runs in a new worktree of `setup_project` (see the WHY above for the order), or nothing.
/// `worktree` is the new checkout, when it exists yet.
pub(crate) fn resolve_worktree_setup(
    setup_project: Option<&Value>,
    worktree: Option<&Path>,
) -> Option<WorktreeSetup> {
    if let Some(command) = own_worktree_command(setup_project) {
        return Some(WorktreeSetup::Command(command));
    }
    if let Some(root) = project_root(setup_project) {
        if is_trusted(&root) {
            if let Some(file) =
                read_project_file(worktree, &root).filter(|file| !file.setup.is_empty())
            {
                return Some(WorktreeSetup::File { file, root });
            }
        }
    }
    crate::global_project_defaults::resolve_with_global_default(
        None,
        &crate::global_project_defaults::read_global_project_defaults().worktree_command,
    )
    .map(WorktreeSetup::Command)
}

/// The main checkout of `project`'s repository.
pub(crate) fn project_root(project: Option<&Value>) -> Option<PathBuf> {
    project
        .and_then(|project| project.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| main_checkout_root(&crate::typed_operations::expand_user_path(path)))
}

/// The project file a new worktree of `setup_project` would use but may not yet: no own command,
/// a file with commands, and no yes for its repository.
pub(crate) fn file_waiting_for_trust(setup_project: Option<&Value>) -> Option<ProjectFile> {
    if own_worktree_command(setup_project).is_some() {
        return None;
    }
    let root = project_root(setup_project)?;
    let file = read_project_file_in(&root)?;
    (!is_trusted(&root)).then_some(file)
}

/// The project's name as the dialog says it ("webapp").
pub(crate) fn project_display_name(project: &Value) -> String {
    project
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| {
            project_root(Some(project)).and_then(|root| {
                root.file_name()
                    .map(|name| name.to_string_lossy().to_string())
            })
        })
        .unwrap_or_else(|| "This project".to_string())
}

/// `/api/projectFile`'s `status` answer for `project`.
pub(crate) fn project_file_status(project: &Value) -> Value {
    let root = project_root(Some(project));
    let file = root.as_deref().and_then(read_project_file_in);
    let trusted = root.as_deref().is_some_and(is_trusted);
    let own_command = own_worktree_command(Some(project)).is_some();
    json!({
        "projectId": project.get("projectId").cloned().unwrap_or(Value::Null),
        "projectName": project_display_name(project),
        "file": file.as_ref().map(ProjectFile::json),
        "trusted": trusted,
        "ownCommand": own_command,
        "needsTrust": file.is_some() && !trusted && !own_command,
    })
}
