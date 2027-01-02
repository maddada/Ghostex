use std::fs;
use std::path::{Path, PathBuf};

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::project_board_images::*;
use crate::app::helpers::os_cli::open_target::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::window::toast::*;
use crate::prelude::*;
use crate::support_logs;
#[cfg(target_os = "windows")]
use crate::windows_terminal_backend;

mod remote_files;
pub(crate) use remote_files::{
    gpui_chat_file_url_path, gpui_remote_chat_file_place, open_remote_source_file,
};

pub(crate) struct GpuiResolvedSessionChatFile {
    pub(crate) file_path: PathBuf,
    pub(crate) is_directory: bool,
    pub(crate) project_id: String,
    /// CDXC:SessionChat 2026-09-15 WHY:
    /// Code identifies its workspace by the registered project path, including symlinks; using the canonical root leaves chat file opens waiting forever for a different workspace.
    pub(crate) project_path: PathBuf,
    pub(crate) project_root: PathBuf,
}

pub(crate) enum GpuiSessionChatFileResolutionError {
    InvalidPath,
    ProjectUnavailable,
    NotFound,
    NotFile,
}

#[derive(Clone)]
pub(crate) struct GpuiSessionChatFileResolutionContext {
    project_id: String,
    project_path: PathBuf,
    working_directory: Option<PathBuf>,
    /// Folders of files the chat's tool calls named, newest first (GitHub #1583).
    near_folders: Vec<PathBuf>,
}

impl GpuiSessionChatFileResolutionContext {
    pub(crate) fn project_id(&self) -> &str {
        &self.project_id
    }
}

impl GpuiSessionChatFileResolutionContext {
    pub(crate) fn with_near_folders(mut self, near_folders: Vec<PathBuf>) -> Self {
        self.near_folders = near_folders;
        self
    }
}

fn local_session_chat_path(path: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    if path.to_string_lossy().starts_with('/') && !path.is_absolute() {
        return windows_terminal_backend::windows_path_for_wsl_path(path).ok();
    }
    Some(path.to_path_buf())
}

impl GhostexGpuiApp {
    pub(crate) fn session_chat_file_resolution_context(
        &mut self,
        session_id: TerminalSessionId,
    ) -> Result<GpuiSessionChatFileResolutionContext, GpuiSessionChatFileResolutionError> {
        // The chat's own project, which is not always the one Classic has on screen: Ghostex Flow
        // shows chats of any of them.
        let Some(GpuiWorkspaceTerminalSessionKey::Local(session_key)) =
            self.workspace_terminal_key_for_shell_session(session_id)
        else {
            return Err(GpuiSessionChatFileResolutionError::ProjectUnavailable);
        };
        let project = ghostex_gx_core::ProjectKey::local(session_key.project_id.clone());
        let project_path = self
            .gx_store
            .core
            .presentation()
            .project(&project)
            .and_then(|project| project.path.as_deref())
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from)
            .ok_or(GpuiSessionChatFileResolutionError::ProjectUnavailable)?;
        let working_directory = self
            .agents_terminal_runtime_sessions
            .runtime_session_id_for_shell_session(session_id)
            .and_then(|runtime_session_id| {
                self.agents_terminal_runtime_osc_states
                    .get(&runtime_session_id)
            })
            .and_then(|state| state.pwd.as_deref())
            .map(str::trim)
            .filter(|working_directory| !working_directory.is_empty())
            .map(PathBuf::from);
        Ok(GpuiSessionChatFileResolutionContext {
            project_id: session_key.project_id,
            project_path,
            working_directory,
            near_folders: Vec::new(),
        })
    }
}

pub(crate) fn resolve_session_chat_file(
    context: GpuiSessionChatFileResolutionContext,
    path: &str,
) -> Result<GpuiResolvedSessionChatFile, GpuiSessionChatFileResolutionError> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.chars().count() > GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS {
        return Err(GpuiSessionChatFileResolutionError::InvalidPath);
    }

    let local_project_path = local_session_chat_path(&context.project_path)
        .ok_or(GpuiSessionChatFileResolutionError::ProjectUnavailable)?;
    let project_root = ghostex_paths::chat_link::real_path(&local_project_path)
        .ok_or(GpuiSessionChatFileResolutionError::ProjectUnavailable)?;
    if !fs::metadata(&project_root).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(GpuiSessionChatFileResolutionError::ProjectUnavailable);
    }

    let explicit_candidate = if Path::new(trimmed).is_absolute() || trimmed.starts_with('/') {
        // A link that cannot be translated (a POSIX path in a native PowerShell session) is a
        // missing file, so it falls back to copying the path like before.
        Some(
            local_session_chat_path(Path::new(trimmed))
                .ok_or(GpuiSessionChatFileResolutionError::NotFound)?,
        )
    } else if trimmed == "~" {
        Some(home_dir())
    } else {
        trimmed
            .strip_prefix("~/")
            .or_else(|| trimmed.strip_prefix("~\\"))
            .map(|relative| home_dir().join(relative))
    };

    // A relative link resolves against the project, then the session's working folder, wherever
    // that leads, and a shortened `.../x` link finds its one file there (CDXC:SessionChat
    // 2026-12-11 in packages/paths/src/chat_link.rs, GitHub #1562); then beside the files the
    // chat's tool calls named, and last as the one file in the project ending with it
    // (CDXC:SessionChat 2026-12-12 there, GitHub #1583).
    // What was tried, for the warning a link that does not open leaves in the log.
    let mut tried: Vec<PathBuf> = Vec::new();
    let candidate = match explicit_candidate {
        Some(candidate) => {
            tried.push(candidate.clone());
            ghostex_paths::chat_link::real_path(&candidate).or_else(|| {
                ghostex_paths::chat_link::resolve_elided_absolute_path(&candidate.to_string_lossy())
            })
        }
        None => {
            let mut bases = vec![project_root.clone()];
            if let Some(working_directory) = context
                .working_directory
                .as_deref()
                .filter(|working_directory| {
                    working_directory.is_absolute()
                        || working_directory.to_string_lossy().starts_with('/')
                })
                .and_then(local_session_chat_path)
                .and_then(|working_directory| {
                    ghostex_paths::chat_link::real_path(&working_directory)
                })
                .filter(|working_directory| working_directory != &project_root)
            {
                bases.push(working_directory);
            }
            tried.extend(bases.iter().map(|base| base.join(trimmed)));
            let near: Vec<PathBuf> = context
                .near_folders
                .iter()
                .filter_map(|folder| local_session_chat_path(folder))
                .collect();
            ghostex_paths::chat_link::resolve_relative_chat_link_near(trimmed, &bases, &near)
        }
    };

    let mut found_non_file = false;
    if let Some(file_path) = candidate
        && let Ok(metadata) = fs::metadata(&file_path)
    {
        if metadata.is_file() || metadata.is_dir() {
            return Ok(GpuiResolvedSessionChatFile {
                file_path,
                is_directory: metadata.is_dir(),
                project_id: context.project_id,
                project_path: context.project_path,
                project_root,
            });
        }
        found_non_file = true;
    }

    // A link that did not open leaves one line saying why (`link_check_details`).
    support_logs::append_always(
        support_logs::GpuiSupportLog::SessionChat,
        "sessionChat.fileLinkNotOpened",
        serde_json::json!({
            "reason": if found_non_file { "notAFile" } else { "notFound" },
            "link": ghostex_paths::chat_link::link_check_details(trimmed, &tried),
        }),
    );
    Err(if found_non_file {
        GpuiSessionChatFileResolutionError::NotFile
    } else {
        GpuiSessionChatFileResolutionError::NotFound
    })
}

pub(crate) fn session_chat_file_resolution_error_message(
    error: GpuiSessionChatFileResolutionError,
) -> &'static str {
    match error {
        GpuiSessionChatFileResolutionError::InvalidPath => "That file path is invalid.",
        GpuiSessionChatFileResolutionError::ProjectUnavailable => {
            "That session's project folder is unavailable."
        }
        GpuiSessionChatFileResolutionError::NotFound => "That file could not be found.",
        GpuiSessionChatFileResolutionError::NotFile => "That path is not a file.",
    }
}

impl GhostexGpuiApp {
    pub(crate) fn locate_session_chat_file(
        &mut self,
        session_id: TerminalSessionId,
        path: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let trimmed = path.trim();
        if trimmed.is_empty() || trimmed.chars().count() > GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS {
            self.report_session_chat_file_locate_failure(
                session_chat_file_resolution_error_message(
                    GpuiSessionChatFileResolutionError::InvalidPath,
                ),
                cx,
            );
            return;
        }
        let context = match self.session_chat_file_resolution_context(session_id) {
            Ok(context) => context,
            Err(error) => {
                self.report_session_chat_file_locate_failure(
                    session_chat_file_resolution_error_message(error),
                    cx,
                );
                return;
            }
        };
        let path = trimmed.to_string();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let resolution = background
                .spawn(async move { resolve_session_chat_file(context, &path) })
                .await;
            let result = match resolution {
                Ok(resolved) => {
                    let file_path = resolved.file_path;
                    background
                        .spawn(async move { gpui_reveal_path_in_finder(&file_path) })
                        .await
                }
                Err(error) => Err(session_chat_file_resolution_error_message(error).to_string()),
            };
            if let Err(message) = result {
                let _ = this.update(cx, |this, cx| {
                    this.report_session_chat_file_locate_failure(&message, cx);
                });
            }
        })
        .detach();
    }

    fn report_session_chat_file_locate_failure(
        &mut self,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                copy_text: None,
                id: "gpui-session-chat-file-locate-failed".to_string(),
                level: GpuiAppToastLevel::from_raw(Some("warning")),
                title: "Could not locate file".to_string(),
                description: Some(description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }
}
