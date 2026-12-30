//! Which folder it is on this computer, and the folder of each project in it.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ghostex_paths::agents_folder::{
    agents_folder, may_be_agents_folder, safe_name, AGENTS_FOLDER_NAME, AGENTS_FOLDER_SETTING,
    NO_PROJECT_FOLDER_NAME,
};
use serde_json::Value;

use crate::paths::GxserverPaths;

/// The folder new files go to. A folder named in Settings that may not be one any more counts as
/// none.
pub(crate) fn root(paths: &GxserverPaths) -> PathBuf {
    let settings = crate::shared_settings_file::read_shared_settings_arc(paths);
    let named = settings
        .as_ref()
        .and_then(|settings| settings.get(AGENTS_FOLDER_SETTING))
        .and_then(Value::as_str);
    let folder = agents_folder(&paths.home_dir, named);
    if named.is_some() && (refusal(paths, &folder).is_some() || is_a_projects(&folder)) {
        return paths.home_dir.join(AGENTS_FOLDER_NAME);
    }
    folder
}

/// The folder named in Settings that turned out to be a project's: added as a project later, or
/// written into the settings without the question Settings asks. Found by the worker, which knows
/// the projects.
static A_PROJECTS: Mutex<Option<PathBuf>> = Mutex::new(None);

fn is_a_projects(folder: &Path) -> bool {
    A_PROJECTS
        .lock()
        .is_ok_and(|found| found.as_deref() == Some(folder))
}

/// Whether the folder named in Settings is left aside because of a project.
pub(super) fn is_left_aside() -> bool {
    A_PROJECTS.lock().is_ok_and(|found| found.is_some())
}

/// Looks at the folder named in Settings again with the `projects` (real folders) there are now.
pub(super) fn check_projects(paths: &GxserverPaths, projects: &[PathBuf]) {
    let Ok(mut found) = A_PROJECTS.lock() else {
        return;
    };
    let settings = crate::shared_settings_file::read_shared_settings_arc(paths);
    let named = settings
        .as_ref()
        .and_then(|settings| settings.get(AGENTS_FOLDER_SETTING))
        .and_then(Value::as_str);
    let folder = agents_folder(&paths.home_dir, named);
    let real = real_place(&folder);
    *found = (folder != paths.home_dir.join(AGENTS_FOLDER_NAME)
        && projects.iter().any(|project| real.starts_with(project)))
    .then_some(folder);
}

/// Why `folder` can't be the agents' folder, by its place; [`project_refusal`] has the rest.
pub(super) fn refusal(paths: &GxserverPaths, folder: &Path) -> Option<&'static str> {
    if folder == paths.home_dir.join(AGENTS_FOLDER_NAME) {
        return None;
    }
    if !may_be_agents_folder(&paths.home_dir, folder) {
        return Some(
            "Choose a folder of its own that isn't hidden, not your home folder or a whole disk.",
        );
    }
    let real = real_place(folder);
    if !may_be_agents_folder(&real_place(&paths.home_dir), &real)
        || crate::file_links::is_protected_place(&real)
        || is_top_of_a_disk(&real)
    {
        return Some("Ghostex doesn't put files in this folder. Choose another one.");
    }
    None
}

/// Why `folder` can't be it because of the user's projects: it is one, lies in one, or has one in
/// it.
pub(super) fn project_refusal(
    folder: &Path,
    home_dir: &Path,
    projects: &[Value],
) -> Option<&'static str> {
    let folder = real_place(folder);
    let home = real_place(home_dir);
    let projects: Vec<PathBuf> = projects
        .iter()
        .filter_map(|project| project_folder(project, &home))
        .collect();
    if projects.iter().any(|project| folder.starts_with(project)) {
        return Some("This folder belongs to a project. Choose one outside your projects.");
    }
    projects
        .iter()
        .any(|project| project.starts_with(&folder))
        .then_some("There is a project in this folder. Choose one without projects.")
}

/// The real folder of `project`, unless it holds the home folder (`home`, its real place): then
/// everything would be the project's, the default folder too.
pub(super) fn project_folder(project: &Value, home: &Path) -> Option<PathBuf> {
    let path = project.get("path").and_then(Value::as_str)?.trim();
    let folder = (!path.is_empty()).then(|| real_place(Path::new(path)))?;
    (!home.starts_with(&folder)).then_some(folder)
}

/// The projects that lie in the agents' folder `root` (a real place). Their files are the
/// project's and never the Library's, however they got there.
pub(super) fn projects_in<'a>(
    root: &'a Path,
    projects: &'a [PathBuf],
) -> impl Iterator<Item = &'a PathBuf> {
    projects
        .iter()
        .filter(move |project| project.as_path() != root && project.starts_with(root))
}

/// Whether `file` (a real place) is a file of the agents' folder `root` and of no project in it.
/// Where that folder is a project itself, only what lies in a folder of a kind is the Library's.
pub(super) fn is_the_librarys(file: &Path, root: &Path, projects: &[PathBuf]) -> bool {
    let Ok(below) = file.strip_prefix(root) else {
        return false;
    };
    let of_a_kind = || {
        let mut folders = below.iter().skip(1);
        let kind = folders.next().and_then(|folder| folder.to_str());
        folders.next().is_some() && kind.and_then(AgentsFolderKind::from_folder_name).is_some()
    };
    if projects.iter().any(|project| root.starts_with(project)) && !of_a_kind() {
        return false;
    }
    !projects_in(root, projects).any(|project| file.starts_with(project))
}

/// The real path of `folder`, or of the part of it that exists with the rest behind it.
pub(super) fn real_place(folder: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = folder;
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            let real = rest
                .iter()
                .rev()
                .fold(plain(real), |path: PathBuf, name| path.join(name));
            return real;
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                at = parent;
            }
            _ => return folder.to_path_buf(),
        }
    }
}

/// Windows answers `\\?\C:\…` for a real path.
fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(text) if cfg!(windows) && !text.starts_with("UNC") => PathBuf::from(text),
        _ => path,
    }
}

#[cfg(unix)]
fn is_top_of_a_disk(folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let device = |path: &Path| std::fs::metadata(path).ok().map(|metadata| metadata.dev());
    match (device(folder), folder.parent().and_then(device)) {
        (Some(own), Some(above)) => own != above,
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_top_of_a_disk(folder: &Path) -> bool {
    folder.parent().is_none()
}

/// Whether `path` lies in the agents' folder of this computer. Checks that hand out a page's whole
/// folder ask this first (`project_docs/browser_link.rs`): the folder holds every project's files.
pub(crate) fn is_in_agents_folder(paths: &GxserverPaths, path: &Path) -> bool {
    let root = root(paths);
    path.starts_with(&root) || path.starts_with(real_place(&root))
}

/// The folder name of a project: its title, or its worktree's parent's.
pub(super) fn project_folder_name(title: Option<&str>) -> String {
    safe_name(title.unwrap_or_default(), NO_PROJECT_FOLDER_NAME)
}

/// Makes `folder` and the folders above it that are missing, for this account only.
pub(super) fn make_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}
