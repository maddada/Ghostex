//! A project's Folders › rows (gx-core `sidebar_menu/project_folders.rs`) and its folder rows'
//! clicks: Add Folder… (this computer's folder picker, then `/api/addProjectFolder`), Remove from
//! Project, Make Main Folder and Open Folder of an extra folder. gxserver republishes the project,
//! which redraws the chip and the rows. The GPUI web build compiles this file too.

use ghostex_gx_core::ProjectKey;
use serde_json::{Value, json};

use super::gx_rpc;
use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn gx_store_run_project_folders(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let message = &command["message"];
        if command["type"] != "command" {
            return false;
        }
        let kind = message["type"].as_str().unwrap_or_default();
        if !matches!(
            kind,
            "addProjectFolder"
                | "removeProjectFolder"
                | "setProjectMainFolder"
                | "openProjectFolderPath"
        ) {
            return false;
        }
        let Some(project) = message["groupId"]
            .as_str()
            .and_then(ProjectKey::parse_sidebar_group_id)
        else {
            return true;
        };
        let folder = message["folder"].as_str().map(str::to_string);
        match (kind, folder) {
            ("addProjectFolder", _) => self.pick_project_folder_to_add(project, cx),
            ("openProjectFolderPath", Some(folder)) => self.open_project_folder_path(&folder, cx),
            ("removeProjectFolder", Some(folder)) => self.call_project_folder(
                project,
                "/api/removeProjectFolder",
                folder,
                "Couldn't remove the folder",
                cx,
            ),
            ("setProjectMainFolder", Some(folder)) => self.call_project_folder(
                project,
                "/api/setProjectMainFolder",
                folder,
                "Couldn't change the main folder",
                cx,
            ),
            _ => {}
        }
        true
    }

    /// One of the project-folder calls on the project's own computer.
    fn call_project_folder(
        &mut self,
        project: ProjectKey,
        endpoint: &'static str,
        folder: String,
        failure: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = match project.machine.remote_id() {
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "error",
                        failure,
                        "That computer isn't connected.",
                        cx,
                    );
                    return;
                }
            },
            None => None,
        };
        let params = json!({ "projectId": project.project_id, "folder": folder });
        cx.spawn(async move |this, cx| {
            if let Err(error) = gx_rpc(target, endpoint, params).await {
                let _ = this.update(cx, |this, cx| {
                    this.dispatch_gpui_workspace_action_toast("error", failure, &error.message, cx);
                });
            }
        })
        .detach();
    }

    #[cfg(not(ghostex_web))]
    fn open_project_folder_path(&mut self, folder: &str, cx: &mut gpui::Context<Self>) {
        if let Err(error) =
            crate::app::helpers::gpui_open_project_folder(std::path::Path::new(folder))
        {
            self.dispatch_gpui_workspace_action_toast(
                "error",
                "Couldn't open the folder",
                &error,
                cx,
            );
        }
    }

    #[cfg(ghostex_web)]
    fn open_project_folder_path(&mut self, _folder: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Open the folder on the computer",
            "This page can't open folders. Use the Ghostex app on that computer.",
            cx,
        );
    }

    /// Add Folder…: this computer's folder picker, then the folder joins the project.
    #[cfg(not(ghostex_web))]
    fn pick_project_folder_to_add(&mut self, project: ProjectKey, cx: &mut gpui::Context<Self>) {
        if !project.machine.is_local() {
            return;
        }
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add Folder to Project".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            #[cfg(target_os = "windows")]
            let folder = match cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    async move {
                        crate::windows_terminal_backend::wsl_path_for_windows_path(path.as_path())
                    }
                })
                .await
            {
                Ok(path) => path,
                Err(_) => return,
            };
            #[cfg(not(target_os = "windows"))]
            let folder = path.to_string_lossy().to_string();
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| folder.clone());
            let result = gx_rpc(
                None,
                "/api/addProjectFolder",
                json!({ "projectId": project.project_id, "folder": folder }),
            )
            .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(_) => this.dispatch_gpui_workspace_action_toast(
                    "success",
                    "Folder added",
                    &format!("{name} is now part of this project."),
                    cx,
                ),
                Err(error) => this.dispatch_gpui_workspace_action_toast(
                    "error",
                    "Couldn't add the folder",
                    &error.message,
                    cx,
                ),
            });
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    fn pick_project_folder_to_add(&mut self, _project: ProjectKey, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Add folders in the app",
            "Adding a folder needs the folder picker of the Ghostex app on that computer.",
            cx,
        );
    }
}
