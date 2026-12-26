//! Download for a file of a project on another computer: the file goes to this computer's Downloads
//! folder, with a toast that counts it in (Cancel) and then shows where it is (Show in Folder).
//! `download_transfer.rs` moves the bytes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui::{Context, WeakEntity};
use serde_json::{Value, json};

use super::download_transfer::{DownloadError, DownloadProgress, DownloadSource, download};
use super::entry::is_review_path;
use crate::GhostexGpuiApp;
use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::manage_docs::files_bridge::*;
use crate::app::helpers::os_cli::open_target::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
    GpuiChatUndoToast,
};

const PROGRESS_EVERY: Duration = Duration::from_millis(300);
const ASK_TIMEOUT: Duration = Duration::from_secs(60);

thread_local! {
    /// The downloads running now, by project and file (`download_key`).
    static RUNNING: RefCell<HashMap<String, Arc<DownloadProgress>>> = RefCell::default();
}

fn megabytes(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

fn progress_line(progress: &DownloadProgress) -> String {
    match progress.total.load(Ordering::Relaxed) {
        0 => "Starting…".to_string(),
        total => format!(
            "{} of {}",
            megabytes(progress.bytes.load(Ordering::Relaxed)),
            megabytes(total)
        ),
    }
}

fn toast(
    id: &str,
    level: GpuiAppToastLevel,
    title: String,
    description: String,
    button: Option<(&str, Rc<dyn Fn(&mut gpui::App)>)>,
) -> GpuiAppToast {
    let running = level == GpuiAppToastLevel::Info;
    GpuiAppToast {
        id: id.to_string(),
        level,
        title,
        description: Some(description),
        copy_text: None,
        // The toast with a button that stays in the corner instead of asking in the middle.
        action: button.map(|(label, run)| {
            GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: WeakEntity::new_invalid(),
                command: json!({ "filesDownload": id }),
                label: Some(label.to_string()),
                run: Some(run),
            }))
        }),
        loading: running,
        persistent: running,
        duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
        epoch: 0,
    }
}

impl GhostexGpuiApp {
    /// Whether Files offers Download for the file at `path`: one inside a project on another
    /// computer (a file on this computer has Show in Folder instead).
    pub(crate) fn native_docs_can_download(&self, path: &str) -> bool {
        let outside_project = path.starts_with(['/', '~', '\\']) || path.get(1..2) == Some(":");
        !outside_project
            && !is_review_path(path)
            && !super::published_page::is_page_path(path)
            && self.native_docs_remote_target().is_some()
    }

    fn native_docs_download_key(&self, path: &str) -> String {
        let project = self.native_docs.project.as_ref();
        let project = project.map(|project| project.project_id.clone());
        format!("{}\n{path}", project.unwrap_or_default())
    }

    /// The Download row's words: it cancels while the file is on its way.
    pub(crate) fn native_docs_download_label(&self, path: &str) -> &'static str {
        let key = self.native_docs_download_key(path);
        if RUNNING.with(|running| running.borrow().contains_key(&key)) {
            "Cancel Download"
        } else {
            "Download"
        }
    }

    /// Downloads `path`, or cancels its download when one is running. Unsaved edits are saved
    /// first, so the copy has what the editor shows.
    pub(crate) fn native_docs_download(&mut self, path: &str, cx: &mut Context<Self>) {
        let key = self.native_docs_download_key(path);
        if let Some(progress) = RUNNING.with(|running| running.borrow_mut().remove(&key)) {
            progress.cancelled.store(true, Ordering::Relaxed);
            return;
        }
        let dirty = self
            .native_docs
            .document(path)
            .is_some_and(|document| document.dirty);
        if dirty {
            let saved = path.to_string();
            self.native_docs_save(path, cx, move |this, cx| {
                this.native_docs_start_download(saved, key, cx)
            });
        } else {
            self.native_docs_start_download(path.to_string(), key, cx);
        }
    }

    fn native_docs_start_download(&mut self, path: String, key: String, cx: &mut Context<Self>) {
        let Some((reference, target)) = self.native_docs_remote_target() else {
            return;
        };
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let Some(target) = target else {
            self.dispatch_gpui_workspace_action_toast(
                "error",
                "Couldn't download the file",
                "Reconnect that computer, then try again.",
                cx,
            );
            return;
        };
        let additional_docs_folders =
            gpui_manage_additional_docs_folders_text(&self.sidebar_runtime_settings_snapshot);
        let toast_id = format!("files-download-{}", uuid::Uuid::new_v4());
        let progress = Arc::new(DownloadProgress::default());
        RUNNING.with(|running| running.borrow_mut().insert(key.clone(), progress.clone()));

        let cancel: Rc<dyn Fn(&mut gpui::App)> = {
            let (key, progress) = (key.clone(), progress.clone());
            Rc::new(move |_: &mut gpui::App| {
                progress.cancelled.store(true, Ordering::Relaxed);
                forget_download(&key, &progress);
            })
        };
        let title = format!("Downloading {name}");
        let running_toast = {
            let (toast_id, progress) = (toast_id.clone(), progress.clone());
            move || {
                toast(
                    &toast_id,
                    GpuiAppToastLevel::Info,
                    title.clone(),
                    progress_line(&progress),
                    Some(("Cancel", cancel.clone())),
                )
            }
        };
        self.upsert_gpui_app_toast(running_toast(), cx);
        self.native_docs_notify(cx);

        let task = {
            let progress = progress.clone();
            cx.background_executor().spawn(async move {
                let ask = |mut params: Value| {
                    params["additionalDocsFolders"] = json!(additional_docs_folders);
                    params["projectId"] = json!(reference.project_id);
                    params["requestId"] = json!(uuid::Uuid::new_v4().to_string());
                    params["scope"] = json!("project");
                    gpui_remote_gxserver_rpc_result(
                        &target,
                        "/api/runProjectDocsAction",
                        &params,
                        ASK_TIMEOUT,
                    )
                };
                let home = gpui_home_dir();
                let downloads = home.join("Downloads");
                let folder = if downloads.is_dir() { downloads } else { home };
                let source = DownloadSource {
                    ask: &ask,
                    origin: target.tunnel_origin(),
                    path: &path,
                };
                download(&source, &folder, &progress)
            })
        };

        // Counts the bytes in while the toast is up; one the person closed stays closed.
        let (counting_id, counting) = (toast_id.clone(), progress.clone());
        let counting_key = key.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_EVERY).await;
                let going = this.update(cx, |this, cx| {
                    let going = download_is_running(&counting_key, &counting);
                    if going && this.app_toasts.iter().any(|toast| toast.id == counting_id) {
                        this.upsert_gpui_app_toast(running_toast(), cx);
                    }
                    going
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let saved = task.await;
            forget_download(&key, &progress);
            let _ = this.update(cx, |this, cx| {
                this.native_docs_notify(cx);
                let finished = match saved {
                    Ok(saved) => {
                        let name = saved.file_name().unwrap_or_default().to_string_lossy();
                        let folder = saved.parent().and_then(|folder| folder.file_name());
                        let folder = folder.unwrap_or_default().to_string_lossy();
                        let (title, saved_to) =
                            (format!("Downloaded {name}"), format!("Saved to {folder}"));
                        let app = cx.weak_entity();
                        let show: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx| {
                            if let Err(error) = gpui_reveal_path_in_finder(&saved) {
                                let _ = app.update(cx, |app, cx| {
                                    app.dispatch_gpui_workspace_action_toast(
                                        "error",
                                        "Couldn't show the file",
                                        &error,
                                        cx,
                                    )
                                });
                            }
                        });
                        toast(
                            &toast_id,
                            GpuiAppToastLevel::Success,
                            title,
                            saved_to,
                            Some(("Show in Folder", show)),
                        )
                    }
                    Err(DownloadError::Cancelled) => {
                        this.remove_gpui_app_toast(&toast_id, cx);
                        return;
                    }
                    Err(DownloadError::Failed(error)) => toast(
                        &toast_id,
                        GpuiAppToastLevel::Error,
                        format!("Couldn't download {name}"),
                        error,
                        None,
                    ),
                };
                this.upsert_gpui_app_toast(finished, cx);
            });
        })
        .detach();
    }
}

fn download_is_running(key: &str, progress: &Arc<DownloadProgress>) -> bool {
    RUNNING.with(|running| {
        running
            .borrow()
            .get(key)
            .is_some_and(|running| Arc::ptr_eq(running, progress))
    })
}

/// Drops the download from the running ones, unless another one of the same file took its place.
fn forget_download(key: &str, progress: &Arc<DownloadProgress>) {
    if download_is_running(key, progress) {
        RUNNING.with(|running| running.borrow_mut().remove(key));
    }
}
