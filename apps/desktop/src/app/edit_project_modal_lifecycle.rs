//! Opens the Edit Project window and saves what it asks for, on the computer the project is on.
//! SEE-ALSO: apps/desktop/src/app/window/edit_project_modal.rs (the window), server/src/server/route_http/projects.rs (`/api/renameProject`, `/api/setProjectIcon`, `/api/findProjectIcon`).
use crate::app::gx_store::GxRpcError;
use crate::app::gx_store::git::calls::call;
use crate::app::gx_store::git::scope::GitScope;
use crate::app::window::*;
use crate::*;
use ghostex_gx_core::Intent;
use ghostex_i18n::tr;
use serde_json::{Value, json};

const RENAME_PATH: &str = "/api/renameProject";
pub(crate) const SET_ICON_PATH: &str = "/api/setProjectIcon";
const FIND_ICON_PATH: &str = "/api/findProjectIcon";

impl GhostexGpuiApp {
    /// Edit Project in a project's menu; `group_id` is its sidebar group.
    pub(crate) fn open_edit_project_modal(&mut self, group_id: &str, cx: &mut gpui::Context<Self>) {
        #[cfg(not(ghostex_web))]
        if self.gx_air_on() {
            return self.open_name_and_face(group_id, cx);
        }
        let Some(scope) = self.project_edit_scope(group_id, cx) else {
            return;
        };
        let machine = self
            .gx_store
            .core
            .presentation()
            .machine(&scope.key.machine);
        let project_id = scope.project_id();
        let identity_icon = machine
            .and_then(|machine| machine.domain_project(&project_id))
            .map_or(Value::Null, |project| project["identityIcon"].clone());
        let found_url = machine
            .and_then(|machine| machine.loaded()?.project(&project_id))
            .and_then(|project| project.discovered_icon_data_url.clone());
        let refused = self
            .native_sidebar
            .refused_project_edit
            .take_if(|(refused, _)| refused == group_id)
            .map(|(_, edit)| edit);
        let config = EditProjectModalConfig {
            project: scope.key.clone(),
            name: scope.title.clone(),
            identity_icon,
            refused,
            found_url,
            palette: self.gpui_native_dialog_palette(),
        };
        self.look_for_project_logo(&scope, cx);
        let group_id = group_id.to_owned();
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            match command {
                EditProjectModalCommand::LookAgain => {
                    return app.look_for_project_logo(&scope, cx);
                }
                EditProjectModalCommand::Save(edit) => {
                    app.save_project_edit(&group_id, scope.clone(), edit, cx)
                }
                EditProjectModalCommand::Cancel => {}
            }
            app.release_native_app_modal_window(GpuiAppModalKind::EditProject, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::EditProject,
            EDIT_PROJECT_MODAL_WIDTH,
            EDIT_PROJECT_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiEditProjectModalWindow::new(config, host, window, cx))
            },
            cx,
        );
    }

    /// The project whose name and icon are changed; it says so when its computer is away.
    pub(crate) fn project_edit_scope(
        &mut self,
        group_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Option<GitScope> {
        let scope = self.git_scope_for_group(group_id).ok();
        if scope.is_none() {
            self.gx_store_create_toast(
                "error",
                tr("Could not open the project"),
                Some(tr(
                    "Its computer isn't connected right now. Try again once it is.",
                )),
                cx,
            );
        }
        scope
    }

    /// Has gxserver look for a logo in the project's folder, and tells the window what it found.
    fn look_for_project_logo(&self, scope: &GitScope, cx: &mut gpui::Context<Self>) {
        let remote = scope.remote.clone();
        let project = scope.key.clone();
        let params = json!({ "projectId": scope.project_id() });
        cx.spawn(async move |this, cx| {
            let result = call(remote, FIND_ICON_PATH, params, None).await;
            let (found, url) = match result {
                Ok(answer) => (
                    match answer["source"].as_str() {
                        Some(source) if source.starts_with("builtin:") => FoundLogo::BuiltIn,
                        Some(source) => FoundLogo::At(source.to_owned()),
                        None => FoundLogo::None,
                    },
                    answer["discoveredIconDataUrl"].as_str().map(str::to_owned),
                ),
                Err(_) => (FoundLogo::Unknown, None),
            };
            let _ = this.update(cx, |this, cx| {
                this.update_native_app_modal(
                    GpuiAppModalKind::EditProject,
                    cx,
                    |modal: &mut GpuiEditProjectModalWindow, _window, cx| {
                        // Another project's window may be open by now.
                        if modal.project == project {
                            modal.set_found(found, url, cx)
                        }
                    },
                );
            });
        })
        .detach();
    }

    /// The new name shows at once (CDXC:Projects 2026-12-24 in gx_store/create/projects.rs); the
    /// icon with gxserver's next project update, which every client gets.
    pub(crate) fn save_project_edit(
        &mut self,
        group_id: &str,
        scope: GitScope,
        edit: ProjectEdit,
        cx: &mut gpui::Context<Self>,
    ) {
        let project = scope.key.clone();
        let project_id = scope.project_id();
        let renamed = edit.name != scope.title;
        self.native_sidebar.refused_project_edit = None;
        if renamed {
            self.gx_store_run_project_intent(
                Intent::RenameProject {
                    project: project.clone(),
                    title: edit.name.clone(),
                },
                cx,
            );
        }
        let group_id = group_id.to_owned();
        cx.spawn(async move |this, cx| {
            // The name first: gxserver draws a chosen letter from it.
            let mut name_error = None;
            if renamed {
                let params = json!({ "projectId": project_id, "newName": edit.name });
                let result = call(scope.remote.clone(), RENAME_PATH, params, None).await;
                name_error = result.err();
            }
            let mut icon_error = None;
            if let Some(icon) = &edit.icon {
                let params = json!({ "projectId": project_id, "icon": icon });
                icon_error = call(scope.remote, SET_ICON_PATH, params, None).await.err();
            }
            if name_error.is_none() && icon_error.is_none() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let title = match name_error {
                    Some(_) => tr("Could not rename project"),
                    None => tr("Could not change the icon"),
                };
                if name_error.is_some() {
                    this.gx_store_run_project_intent(
                        Intent::TakeBackProjectRename {
                            project,
                            title: edit.name.clone(),
                        },
                        cx,
                    );
                }
                let description = refusal(name_error.or(icon_error).as_ref(), edit.try_again);
                this.native_sidebar.refused_project_edit = Some((group_id, edit));
                this.gx_store_create_toast("error", title, Some(&description), cx);
            });
        })
        .detach();
    }
}

fn refusal(error: Option<&GxRpcError>, try_again: &str) -> String {
    let message = error.map_or("", |error| error.message.as_str());
    // An older gxserver answers "No gxserver endpoint for POST <path>".
    if message.contains(RENAME_PATH) || message.contains(SET_ICON_PATH) {
        return tr("That computer's Ghostex is too old for this. Update it, then try again.")
            .to_owned();
    }
    format!("{message} {}", tr(try_again))
}
