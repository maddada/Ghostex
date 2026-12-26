//! The Add Project dialog's data: the shapes of packages/core-ui/add-project-modal/types.ts (deleted 2026-10-01) and
//! the result readers of apps/desktop/views/modal-host/add-project-requests.ts (deleted 2026-10-01) (`readAddProject*`), which turn a
//! gxserver answer into those shapes and refuse anything unexpected with the same messages.
use serde_json::Value;

/// A clone source row: a plain Git URL or one of the four providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddProjectSourceId {
    Url,
    Github,
    Gitlab,
    Bitbucket,
    AzureDevops,
}

impl AddProjectSourceId {
    pub const PROVIDERS: [Self; 4] = [
        Self::Github,
        Self::Gitlab,
        Self::Bitbucket,
        Self::AzureDevops,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Url => "url",
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Bitbucket => "bitbucket",
            Self::AzureDevops => "azure-devops",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "url" => Some(Self::Url),
            "github" => Some(Self::Github),
            "gitlab" => Some(Self::Gitlab),
            "bitbucket" => Some(Self::Bitbucket),
            "azure-devops" => Some(Self::AzureDevops),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Url => 0,
            Self::Github => 1,
            Self::Gitlab => 2,
            Self::Bitbucket => 3,
            Self::AzureDevops => 4,
        }
    }
}

/// A machine the dialog can add a project on (`AddProjectMachineOption`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddProjectMachineOption {
    pub add_project_base_directory: Option<String>,
    pub description: Option<String>,
    pub label: String,
    pub machine_id: String,
    pub platform: Option<String>,
    pub starts_at_drive_list: bool,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn required_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}

/// The machine list the app builds (`gpui_add_project_dialog_machine_options`): entries without
/// a label or a machine id are dropped.
pub fn parse_add_project_machine_options(value: &Value) -> Vec<AddProjectMachineOption> {
    value
        .as_array()
        .map(|machines| {
            machines
                .iter()
                .filter_map(|machine| {
                    Some(AddProjectMachineOption {
                        add_project_base_directory: text(machine, "addProjectBaseDirectory"),
                        description: text(machine, "description"),
                        label: required_text(machine, "label")?,
                        machine_id: required_text(machine, "machineId")?,
                        platform: text(machine, "platform"),
                        starts_at_drive_list: machine
                            .get("startsAtDriveList")
                            .and_then(Value::as_bool)
                            == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddProjectBrowseEntry {
    pub full_path: String,
    pub name: String,
    /// What the folder is, when the machine was asked (`details`) and had time to look.
    pub git: bool,
    pub branch: Option<String>,
    pub language: Option<String>,
    /// Already a Ghostex project on that machine.
    pub project_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddProjectInspectionKind {
    Directory,
    File,
    Missing,
}

/// What gxserver found at the full typed path (`AddProjectPathInspection`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddProjectPathInspection {
    pub kind: Option<AddProjectInspectionKind>,
    pub project_path: Option<String>,
    pub project_id: Option<String>,
    pub git_root: Option<String>,
    /// The repository a folder sits inside (never the folder itself); older machines omit it.
    pub repo_root: Option<String>,
    pub branch: Option<String>,
    pub language: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddProjectBrowseResult {
    pub entries: Vec<AddProjectBrowseEntry>,
    pub is_drive_list: bool,
    pub parent_path: String,
    pub inspection: Option<AddProjectPathInspection>,
}

pub const UNEXPECTED_ANSWER: &str = "The machine returned an unexpected answer.";

fn result_object<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    value
        .get(key)
        .filter(|entry| entry.is_object())
        .ok_or_else(|| UNEXPECTED_ANSWER.to_string())
}

fn required(value: &Value, key: &str) -> Result<String, String> {
    required_text(value, key).ok_or_else(|| UNEXPECTED_ANSWER.to_string())
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.is_empty())
}

/// `readAddProjectBrowseResult`.
pub fn read_add_project_browse_result(value: &Value) -> Result<AddProjectBrowseResult, String> {
    let parent_path = value
        .get("parentPath")
        .and_then(Value::as_str)
        .ok_or_else(|| UNEXPECTED_ANSWER.to_string())?;
    let entries = value
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| UNEXPECTED_ANSWER.to_string())?
        .iter()
        .map(|entry| {
            Some(AddProjectBrowseEntry {
                full_path: entry.get("fullPath")?.as_str()?.to_string(),
                name: entry.get("name")?.as_str()?.to_string(),
                git: entry.get("git").and_then(Value::as_bool) == Some(true),
                branch: non_empty(text(entry, "branch")),
                language: non_empty(text(entry, "language")),
                project_id: non_empty(text(entry, "projectId")),
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| UNEXPECTED_ANSWER.to_string())?;
    let inspection = value
        .get("inspection")
        .filter(|inspection| inspection.is_object())
        .map(|inspection| AddProjectPathInspection {
            kind: match inspection.get("kind").and_then(Value::as_str) {
                Some("directory") => Some(AddProjectInspectionKind::Directory),
                Some("file") => Some(AddProjectInspectionKind::File),
                Some("missing") => Some(AddProjectInspectionKind::Missing),
                _ => None,
            },
            project_path: non_empty(text(inspection, "projectPath")),
            project_id: non_empty(text(inspection, "projectId")),
            git_root: non_empty(text(inspection, "gitRoot")),
            repo_root: non_empty(text(inspection, "repoRoot")),
            branch: non_empty(text(inspection, "branch")),
            language: non_empty(text(inspection, "language")),
        });
    Ok(AddProjectBrowseResult {
        entries,
        is_drive_list: value.get("isDriveList").and_then(Value::as_bool) == Some(true),
        parent_path: parent_path.to_string(),
        inspection,
    })
}

/// A place in the picker's sidebar: a disk, a folder, a recent or pinned folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddProjectPlace {
    pub name: String,
    pub path: String,
    /// For a disk: `startup`, `external`, `network`, `drive` or `wsl`.
    pub kind: Option<String>,
}

/// A Git repository the picker suggests adding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddProjectSuggestion {
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub language: Option<String>,
    /// `otherApps` (another coding app opened it) or `projectFolder` (it sits in `from`).
    pub source: String,
    pub from: Option<String>,
}

/// What a machine answers for the picker's sidebar (`/api/projectPickerPlaces`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddProjectPlaces {
    pub home: String,
    pub platform: String,
    pub volumes: Vec<AddProjectPlace>,
    pub standard: Vec<AddProjectPlace>,
    pub project_folders: Vec<AddProjectPlace>,
    pub other_apps: Vec<AddProjectPlace>,
    pub recent: Vec<AddProjectPlace>,
    pub pinned: Vec<AddProjectPlace>,
    pub suggested: Vec<AddProjectSuggestion>,
}

fn read_places_list(value: &Value, key: &str) -> Vec<AddProjectPlace> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|places| {
            places
                .iter()
                .filter_map(|place| {
                    Some(AddProjectPlace {
                        name: required_text(place, "name")?,
                        path: required_text(place, "path")?,
                        kind: non_empty(text(place, "kind")),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `/api/projectPickerPlaces`'s answer; every list is optional so an older shape still reads.
pub fn read_add_project_places(value: &Value) -> Result<AddProjectPlaces, String> {
    let home = required(value, "home")?;
    let suggested = value
        .get("suggested")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some(AddProjectSuggestion {
                        name: required_text(item, "name")?,
                        path: required_text(item, "path")?,
                        branch: non_empty(text(item, "branch")),
                        language: non_empty(text(item, "language")),
                        source: text(item, "source").unwrap_or_default(),
                        from: non_empty(text(item, "from")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(AddProjectPlaces {
        home,
        platform: text(value, "platform").unwrap_or_default(),
        volumes: read_places_list(value, "volumes"),
        standard: read_places_list(value, "standard"),
        project_folders: read_places_list(value, "projectFolders"),
        other_apps: read_places_list(value, "otherApps"),
        recent: read_places_list(value, "recent"),
        pinned: read_places_list(value, "pinned"),
        suggested,
    })
}

/// `readAddProjectCreateDirectoryResult`: the server-normalized path of the new folder.
pub fn read_add_project_created_directory(value: &Value) -> Result<String, String> {
    required(value, "path")
}

/// `readAddProjectAddResult`: only the answer's shape is checked; the app activates the project.
pub fn read_add_project_add_result(value: &Value) -> Result<(), String> {
    result_object(value, "project").map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddProjectProviderAuthStatus {
    Authenticated,
    Unauthenticated,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddProjectProviderDiscovery {
    pub auth: Option<(AddProjectProviderAuthStatus, Option<String>)>,
    pub install_hint: Option<String>,
    /// The `/api/managedTools` tool that installs this provider's missing CLI (`gh`, `glab`).
    pub install_tool: Option<String>,
    /// `auth.runInTerminal`: the sign-in command's Run in terminal id while signed out; `None` from
    /// an older gxserver.
    pub sign_in_run_in_terminal: Option<String>,
    pub provider: Option<AddProjectSourceId>,
    pub available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddProjectSourceControlDiscovery {
    pub providers: Vec<AddProjectProviderDiscovery>,
}

/// `readAddProjectDiscovery`.
pub fn read_add_project_discovery(
    value: &Value,
) -> Result<AddProjectSourceControlDiscovery, String> {
    let discovery = result_object(value, "discovery")?;
    let providers = discovery
        .get("providers")
        .and_then(Value::as_array)
        .ok_or_else(|| UNEXPECTED_ANSWER.to_string())?;
    Ok(AddProjectSourceControlDiscovery {
        providers: providers
            .iter()
            .map(|provider| AddProjectProviderDiscovery {
                auth: provider
                    .get("auth")
                    .filter(|auth| auth.is_object())
                    .map(|auth| {
                        let status = match auth.get("status").and_then(Value::as_str) {
                            Some("authenticated") => AddProjectProviderAuthStatus::Authenticated,
                            Some("unauthenticated") => {
                                AddProjectProviderAuthStatus::Unauthenticated
                            }
                            _ => AddProjectProviderAuthStatus::Unknown,
                        };
                        (status, text(auth, "detail"))
                    }),
                install_hint: text(provider, "installHint"),
                install_tool: text(provider, "installTool")
                    .filter(|tool| matches!(tool.as_str(), "gh" | "glab")),
                sign_in_run_in_terminal: provider
                    .get("auth")
                    .and_then(|auth| text(auth, "runInTerminal")),
                provider: provider
                    .get("provider")
                    .and_then(Value::as_str)
                    .and_then(AddProjectSourceId::from_wire),
                available: provider.get("status").and_then(Value::as_str) == Some("available"),
            })
            .collect(),
    })
}

/// `AddProjectRepositoryInfo`, the provider lookup's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddProjectRepositoryInfo {
    pub name_with_owner: String,
    pub url: String,
}

/// `readAddProjectRepositoryInfo`.
pub fn read_add_project_repository(value: &Value) -> Result<AddProjectRepositoryInfo, String> {
    let repository = result_object(value, "repository")?;
    let name_with_owner = required(repository, "nameWithOwner")?;
    required(repository, "provider")?;
    required(repository, "sshUrl")?;
    Ok(AddProjectRepositoryInfo {
        name_with_owner,
        url: required(repository, "url")?,
    })
}

/// `AddProjectClonePreview`: what the review step shows about the destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddProjectClonePreview {
    pub destination_blocked: bool,
    pub destination_exists: bool,
    pub destination_is_empty: Option<bool>,
    pub destination_path: String,
    pub warning: Option<String>,
}

/// `readAddProjectClonePreview`.
pub fn read_add_project_clone_preview(value: &Value) -> Result<AddProjectClonePreview, String> {
    let preview = result_object(value, "preview")?;
    if let Some(kind) = preview.get("destinationExistsKind")
        && !matches!(kind.as_str(), Some("directory" | "file" | "other"))
    {
        return Err("The machine returned an unexpected clone destination.".to_string());
    }
    required(preview, "cloneUrl")?;
    required(preview, "destinationFolderName")?;
    let destination_path = required(preview, "destinationPath")?;
    required(preview, "parentPath")?;
    required(preview, "repositoryName")?;
    let flag = |key: &str| preview.get(key).and_then(Value::as_bool) == Some(true);
    Ok(AddProjectClonePreview {
        destination_blocked: flag("destinationBlocked"),
        destination_exists: flag("destinationExists"),
        destination_is_empty: preview.get("destinationIsEmpty").and_then(Value::as_bool),
        destination_path,
        warning: text(preview, "warning"),
    })
}

/// `readAddProjectCloneHandle`: the started job's id.
pub fn read_add_project_clone_handle(value: &Value) -> Result<String, String> {
    required(result_object(value, "job")?, "jobId")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddProjectCloneJobState {
    Canceled,
    Completed,
    Failed,
    Running,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddProjectCloneJob {
    pub error: Option<String>,
    pub message: Option<String>,
    /// git's latest progress line while the job runs.
    pub progress: Option<String>,
    pub project_path: Option<String>,
    pub state: AddProjectCloneJobState,
    /// Run in terminal's id beside a failed clone's sentence (`ghAuthLogin` when git needs a
    /// sign-in; server/src/shown_commands/); `None` from an older gxserver.
    pub run_in_terminal: Option<String>,
}

/// `readAddProjectCloneJob`.
pub fn read_add_project_clone_job(value: &Value) -> Result<AddProjectCloneJob, String> {
    let job = result_object(value, "job")?;
    let state = match required(job, "state")?.as_str() {
        "canceled" => AddProjectCloneJobState::Canceled,
        "completed" => AddProjectCloneJobState::Completed,
        "failed" => AddProjectCloneJobState::Failed,
        "running" => AddProjectCloneJobState::Running,
        _ => return Err("The machine returned an unexpected clone state.".to_string()),
    };
    required(job, "jobId")?;
    Ok(AddProjectCloneJob {
        error: text(job, "error"),
        message: text(job, "message"),
        progress: text(job, "progress"),
        project_path: text(job, "projectPath"),
        state,
        run_in_terminal: text(job, "runInTerminal"),
    })
}

/// `describeError`: the host's own text, or the step's fallback when it is blank.
pub fn describe_add_project_error(error: &str, fallback: &str) -> String {
    let trimmed = error.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}
