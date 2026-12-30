//! Making a project in Gx Air, and changing one's name and face. Both are Gx Max's own: the project
//! goes through Add Project's request, a change through Edit Project's.

use std::path::Path;

use ghostex_gx_core::{ADD_PROJECT_ACTION, MachineId};
use ghostex_i18n::tr;
use gpui::{AppContext as _, Context};
use serde_json::{Value, json};

use super::name_and_face::{
    GpuiNameAndFaceWindow, NameAndFace, NameAndFaceCommand, NameAndFaceHost, Subject,
};
use crate::GhostexGpuiApp;
use crate::app::edit_project_modal_lifecycle::SET_ICON_PATH;
use crate::app::gx_store::git::calls::call;
use crate::app::helpers::{GpuiAddProjectDialogOperation, gpui_home_dir};
use crate::app::model::{GpuiAppModalKind, NAME_AND_FACE_HEIGHT, NAME_AND_FACE_WIDTH};
use crate::app::window::{ProjectEdit, new_project_folder, new_project_parent_beside};

/// The folder new projects go in, and whether the first one made there saves it as the Default
/// projects folder, as in Add Project.
#[derive(Clone)]
pub(super) struct Parent {
    pub(super) folder: String,
    save: bool,
}

/// The folder with `~` written out.
pub(super) fn in_home(path: &str) -> String {
    let home = gpui_home_dir();
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest).to_string_lossy().into_owned(),
        None => path.to_string(),
    }
}

impl GhostexGpuiApp {
    pub(super) fn gx_air_projects_parent(&mut self) -> Parent {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let default_folder = settings
            .object()
            .get("defaultProjectsFolder")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|folder| !folder.is_empty());
        match default_folder {
            Some(folder) => Parent {
                folder: folder.to_string(),
                save: false,
            },
            None => Parent {
                folder: new_project_parent_beside(self.gx_store_new_project_placement(None).1),
                save: true,
            },
        }
    }

    pub(super) fn gx_air_new_project(&mut self, cx: &mut Context<Self>) {
        let parent = self.gx_air_projects_parent();
        let subject = Subject::New {
            parent: parent.folder.clone(),
            projects: self.gx_air.sidebar.list.projects().count(),
        };
        let host = self.native_app_modal_host(cx, move |app, command, cx| match command {
            NameAndFaceCommand::Done(made) => app.gx_air_make_project(&parent, made, cx),
            NameAndFaceCommand::AddFolder => {
                app.release_native_app_modal_window(GpuiAppModalKind::NameAndFace, cx);
                app.dispatch_native_sidebar_ui(
                    json!({ "type": "sidebarAction", "action": ADD_PROJECT_ACTION }),
                    cx,
                );
            }
            NameAndFaceCommand::Cancel => {
                app.release_native_app_modal_window(GpuiAppModalKind::NameAndFace, cx);
            }
        });
        self.show_name_and_face(subject, host, cx);
    }

    /// `group_id` is the project's group in the sidebar.
    pub(crate) fn open_name_and_face(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let list = self.gx_air.sidebar.list.clone();
        let Some(project) = list.all().find(|project| project.group_id == group_id) else {
            return;
        };
        let Some(scope) = self.project_edit_scope(group_id, cx) else {
            return;
        };
        let group_id = group_id.to_string();
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            if let NameAndFaceCommand::Done(NameAndFace { name, icon }) = command {
                let edit = ProjectEdit {
                    name,
                    icon,
                    try_again: "Open Name and face again to retry.",
                };
                app.save_project_edit(&group_id, scope.clone(), edit, cx);
            }
            app.release_native_app_modal_window(GpuiAppModalKind::NameAndFace, cx);
        });
        self.show_name_and_face(Subject::Known(project.clone()), host, cx);
    }

    fn show_name_and_face(
        &mut self,
        subject: Subject,
        host: NameAndFaceHost,
        cx: &mut Context<Self>,
    ) {
        let palette = self.gpui_native_dialog_palette();
        let big = self.gx_air.big_face;
        self.open_native_app_modal(
            GpuiAppModalKind::NameAndFace,
            NAME_AND_FACE_WIDTH,
            NAME_AND_FACE_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiNameAndFaceWindow::new(subject, big, palette, host, window, cx))
            },
            cx,
        );
    }

    /// Whether a project of this computer is in `folder` already.
    fn has_project_in(&self, folder: &str) -> bool {
        let presentation = self.gx_store.core.presentation();
        let wanted = in_home(folder);
        presentation
            .loaded(&MachineId::Local)
            .is_some_and(|loaded| {
                loaded
                    .projects()
                    .iter()
                    .filter_map(|project| project.path.as_deref())
                    .any(|path| Path::new(path) == Path::new(&wanted))
            })
    }

    fn gx_air_make_project(&mut self, parent: &Parent, made: NameAndFace, cx: &mut Context<Self>) {
        self.gx_air_add_project(
            parent,
            made,
            None,
            |app, result, cx| match result {
                Ok(()) => {
                    let open = app.native_app_modal.as_ref();
                    if open.is_some_and(|modal| modal.kind == GpuiAppModalKind::NameAndFace) {
                        app.close_native_app_modal_from_bridge(cx);
                    }
                }
                Err(error) => app.name_and_face_refused(error, cx),
            },
            cx,
        );
    }

    /// The project with its folder, its face and its first coordinator, which starts on `request` when
    /// there is one.
    pub(super) fn gx_air_add_project(
        &mut self,
        parent: &Parent,
        made: NameAndFace,
        request: Option<String>,
        done: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let folder = new_project_folder(&parent.folder, &made.name);
        if self.has_project_in(&folder) {
            let taken = tr("There is a project with this name already. Choose another name.");
            return done(self, Err(taken.to_string()), cx);
        }
        let space_id = self.gx_store_new_project_placement(None).0.space_id;
        let params = json!({
            "createIfMissing": true,
            "path": folder,
            "newProject": {
                "saveDefaultFolder": parent.save.then_some(&parent.folder),
                "spaceId": space_id,
                "start": "coordinator",
                "request": request,
            },
        });
        let icon = made.icon;
        self.run_gpui_add_project_dialog_operation(
            GpuiAddProjectDialogOperation::Add,
            None,
            params.as_object().unwrap_or(&Default::default()),
            move |app, result, cx| match result {
                Ok(added) => {
                    done(app, Ok(()), cx);
                    app.gx_air_unfold_space(space_id.as_deref(), cx);
                    let project_id = added["project"]["projectId"].as_str();
                    if let (Some(project_id), Some(icon)) = (project_id, icon) {
                        let params = json!({ "projectId": project_id, "icon": icon });
                        // Without it the project has the colour and letter it gets by itself.
                        cx.spawn(async move |_, _| {
                            let _ = call(None, SET_ICON_PATH, params, None).await;
                        })
                        .detach();
                    }
                }
                Err(error) => done(app, Err(error), cx),
            },
            cx,
        );
    }

    fn name_and_face_refused(&mut self, error: String, cx: &mut Context<Self>) {
        self.update_native_app_modal(
            GpuiAppModalKind::NameAndFace,
            cx,
            |modal: &mut GpuiNameAndFaceWindow, _, cx| modal.refused(error, cx),
        );
    }
}
