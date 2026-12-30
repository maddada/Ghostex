//! Opening, saving and showing a file from the desktop app: itself on this computer, through the
//! calls a chat's files go through on another.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ghostex_i18n::tr;
use gpui::{Context, Task, Window};
use serde_json::json;

use super::actions::picture;
use super::groups::Item;
use super::model::{LibraryPage, say};
use crate::app::helpers::remote::types::GpuiRemoteAttachSessionKey;
use crate::app::native_docs::picture_viewer::{GalleryPicture, PictureReader};
use crate::app::session_chat_context_menu::GpuiResolvedSessionChatFile;
use crate::app::sound_player::{SoundData, SoundFailure};

/// The pictures the viewer goes through, on each side of the one that was pressed.
const AROUND: usize = 60;
const READ_TIMEOUT: Duration = Duration::from_secs(60);

impl LibraryPage {
    pub(super) fn open_file(
        &mut self,
        item: &Rc<Item>,
        machine: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_picture(item) {
            self.open_gallery(item, window, cx);
            return;
        }
        let Some(project) = self.project_for(&machine, item, cx) else {
            if machine.is_empty() {
                self.reveal(item.path.clone(), window, cx);
            } else {
                self.with_app(window, cx, |app, _, cx| {
                    app.dispatch_gpui_workspace_action_toast(
                        "warning",
                        tr("Could not open the file"),
                        "",
                        cx,
                    );
                });
            }
            return;
        };
        if !machine.is_empty() {
            let key = GpuiRemoteAttachSessionKey {
                remote_machine_id: machine,
                project_id: project.id,
                session_id: item.session_id.clone().unwrap_or_default(),
            };
            let path = item.path.clone();
            self.with_app(window, cx, move |app, window, cx| {
                app.open_remote_chat_file_in_browser(key, &path, false, window, cx);
            });
            return;
        }
        let file = GpuiResolvedSessionChatFile {
            file_path: PathBuf::from(&item.path),
            is_directory: false,
            project_id: project.id,
            project_root: std::fs::canonicalize(&project.path)
                .unwrap_or_else(|_| project.path.clone()),
            project_path: project.path,
        };
        self.with_app(window, cx, move |app, window, cx| {
            app.open_resolved_project_file(file, None, None, None, None, window, cx);
        });
    }

    /// The pictures around `item` in the list, large, with it in front.
    fn open_gallery(&mut self, item: &Rc<Item>, window: &mut Window, cx: &mut Context<Self>) {
        let mut around: Vec<Rc<Item>> = Vec::new();
        for known in self
            .known()
            .filter(|known| is_picture(known) && !known.gone)
        {
            around.push(known);
        }
        let same = |it: &Rc<Item>| (it.on, it.id) == (item.on, item.id);
        let Some(at) = around.iter().position(same) else {
            return;
        };
        let from = at.saturating_sub(AROUND);
        let around: Vec<_> = (around.into_iter())
            .skip(from)
            .take(2 * AROUND + 1)
            .collect();
        let pictures: Vec<GalleryPicture> = around
            .iter()
            .map(|item| GalleryPicture {
                path: item.path.clone(),
                computer: Some(self.computer_name(item.on).to_string())
                    .filter(|name| !name.is_empty()),
                download: None,
                small: self.pictures.have(item).map(Into::into),
            })
            .collect();
        let files: Vec<(String, String)> = (around.iter())
            .map(|item| (self.machine_of(item), item.path.clone()))
            .collect();
        let page = cx.weak_entity();
        let read: PictureReader = Rc::new(move |at, cx| {
            let Some((machine, path)) = files.get(at).cloned() else {
                return Task::ready(Err(tr("This picture is not in the list.").to_string()));
            };
            let page = page.clone();
            cx.spawn(async move |cx| {
                let params = json!({ "path": path });
                let endpoint = "/api/readSessionChatImage";
                let answer = say(&page, &machine, endpoint, params, READ_TIMEOUT, cx).await;
                match answer {
                    Ok(answer) => picture(&answer)
                        .map(Arc::new)
                        .ok_or_else(|| tr("This picture could not be read.").to_string()),
                    Err(Some(error)) if !error.unanswered => Err(error.message),
                    Err(_) => Err(tr("That computer can't be reached now.").to_string()),
                }
            })
        });
        self.with_app(window, cx, move |app, _, cx| {
            app.open_picture_gallery(pictures, at - from, read, cx);
        });
    }

    pub(super) fn download(
        &mut self,
        item: &Rc<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let machine = self.machine_of(item);
        let path = item.path.clone();
        if machine.is_empty() {
            let key = format!("library\n{}", item.id);
            self.with_app(window, cx, move |app, _, cx| {
                app.start_local_copy(key, path.into(), cx);
            });
            return;
        }
        let project = self.project_for(&machine, item, cx);
        let session = GpuiRemoteAttachSessionKey {
            remote_machine_id: machine,
            project_id: project.map(|project| project.id).unwrap_or_default(),
            session_id: item.session_id.clone().unwrap_or_default(),
        };
        self.with_app(window, cx, move |app, _, cx| {
            app.download_chat_file(session, &path, cx);
        });
    }

    pub(super) fn reveal(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.with_app(window, cx, move |app, _, cx| {
            let shown = crate::app::helpers::gpui_reveal_path_in_finder(path.as_ref());
            if let Err(message) = shown {
                app.dispatch_gpui_workspace_action_toast(
                    "error",
                    tr("Couldn't show that folder"),
                    &message,
                    cx,
                );
            }
        });
    }

    /// The Agents folder in the computer's file manager, once there is one.
    pub(super) fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = (self.computers.first())
            .and_then(|here| here.answer["folder"].as_str())
            .map(PathBuf::from);
        self.with_app(window, cx, move |app, _, cx| {
            let opened = match &folder {
                Some(folder) if folder.is_dir() => {
                    crate::app::helpers::os_cli::open_target::gpui_open_project_folder(folder)
                }
                _ => Err(tr("It is made when the first file goes in.").to_string()),
            };
            if let Err(message) = opened {
                app.dispatch_gpui_workspace_action_toast(
                    "info",
                    tr("The Agents folder isn't there yet"),
                    &message,
                    cx,
                );
            }
        });
    }

    /// A sound of another computer, copied here to be played.
    pub(super) fn fetch_sound(
        &mut self,
        machine: String,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Task<Result<SoundData, SoundFailure>> {
        let Some(project) = self.project_for(&machine, item, cx) else {
            return Task::ready(Err(SoundFailure::Unreachable));
        };
        let key = GpuiRemoteAttachSessionKey {
            remote_machine_id: machine,
            project_id: project.id,
            session_id: item.session_id.clone().unwrap_or_default(),
        };
        let path = item.path.clone();
        self.app
            .update(cx, |app, cx| app.remote_sound(key, path, false, cx))
            .unwrap_or_else(|_| Task::ready(Err(SoundFailure::Unreachable)))
    }
}

/// Formats GPUI's picture gallery can decode (`gpui::ImageFormat`). Others (such as `.excalidraw`,
/// `.avif`, `.heic`) open through the file viewer instead.
pub(super) fn is_picture(item: &Item) -> bool {
    matches!(
        item.ending().to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "ico"
    )
}
