//! Download, wherever the app shows a file (a chat, the picture viewers, Files, Media Gen): the
//! file goes to this computer's Downloads folder, from another computer or from where it is on this
//! one, with a toast that counts it in (Cancel) and then shows where it is (Show in Folder).
//! `download_transfer.rs` moves the bytes.
//!
//! CDXC:Docs 2026-12-29 DECISION:
//! User: "make sure for all videos/images/audio/pdf etc media we have button to download (to download on another machine if the chat is on another machine, or to copy the file to my downloads folder no matter where they are so i can find the files i care about". A file on this computer has Download too, beside Show in Folder: it is copied to Downloads. This supersedes the rule that only a file of another computer had Download.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghostex_gx_chat_core::composer::links::private_secret_file;
use ghostex_i18n::{tr, tr_args};
use gpui::{Context, WeakEntity};
use serde_json::{Value, json};

pub(crate) use super::download_transfer::{DownloadError, DownloadProgress};
use super::download_transfer::{
    DownloadSource, RemoteFile, copy_here, download, save_edited, save_here,
};
use super::entry::is_review_path;
use crate::app::consts::GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS;
use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::manage_docs::files_bridge::*;
use crate::app::helpers::os_cli::open_target::*;
use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::types::{GpuiRemoteAttachSessionKey, GpuiRemoteProjectReference};
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::native_chat::file_actions::chat_file_can_download;
use crate::app::session_chat_context_menu::{
    gpui_chat_file_url_path, gpui_remote_chat_file_place, resolve_session_chat_file,
    session_chat_file_resolution_error_message,
};
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
    GpuiChatUndoToast,
};
use crate::{GhostexGpuiApp, GpuiRemoteGxserverRequestTarget, TerminalSessionId};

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

fn progress_line(progress: &DownloadProgress, computer: &str) -> String {
    if progress.waiting.load(Ordering::Relaxed) {
        return tr_args("Waiting for {computer}…", &[("computer", computer)]);
    }
    match progress.total.load(Ordering::Relaxed) {
        0 => tr("Starting…").to_string(),
        total => tr_args(
            "{done} of {total}",
            &[
                ("done", &megabytes(progress.bytes.load(Ordering::Relaxed))),
                ("total", &megabytes(total)),
            ],
        ),
    }
}

/// One file of another computer to bring here.
struct FileDownload {
    /// Which download it is among the running ones.
    key: String,
    machine_id: String,
    project_id: String,
    place: DownloadPlace,
}

/// A file as Files shows it, with where it was then: Files may show another project by the time
/// Download is pressed (the large picture view stays open over it).
#[derive(Clone)]
pub(crate) struct DocsDownload {
    key: String,
    /// As Files names it.
    path: String,
    place: DocsPlace,
}

#[derive(Clone)]
enum DocsPlace {
    Here(PathBuf),
    There {
        machine_id: String,
        project_id: String,
    },
}

pub(crate) enum DownloadPlace {
    /// A file of the project, as Files names it.
    Files(String),
    /// A file as the chat of `session_id` names it.
    Chat { session_id: String, path: String },
}

fn chat_download_key(machine_id: &str, project_id: &str, path: &str) -> String {
    format!("chat\n{machine_id}\n{project_id}\n{path}")
}

/// The Downloads folder, or the home folder without one.
fn downloads_folder() -> PathBuf {
    let home = gpui_home_dir();
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

/// Whether a chat's file is on its way here now.
pub(crate) fn is_downloading_chat_file(machine_id: &str, project_id: &str, path: &str) -> bool {
    is_running(&chat_download_key(machine_id, project_id, path))
}

fn is_running(key: &str) -> bool {
    RUNNING.with(|running| running.borrow().contains_key(key))
}

/// Cancels the download of `key` when one is running.
fn cancel_running(key: &str) -> bool {
    let running = RUNNING.with(|running| running.borrow_mut().remove(key));
    if let Some(progress) = &running {
        progress.cancelled.store(true, Ordering::Relaxed);
    }
    running.is_some()
}

/// Whether a chat's path starts at the root, a drive or a network share.
fn is_whole_path(path: &str) -> bool {
    path.starts_with(['/', '\\']) || path.get(1..2) == Some(":")
}

/// `path` as a whole path without `..`. A relative one is named from `folder`: the session's, or
/// the home folder for `~/…`.
fn whole_chat_path(path: &str, folder: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    // A network share, which is refused on its text.
    if path.starts_with("//") {
        return Some(path);
    }
    let folder = folder.replace('\\', "/");
    let (start, rest) = if path.starts_with('/') {
        ("", path.as_str())
    } else if is_whole_path(&path) {
        path.split_at(2)
    } else if folder.is_empty() {
        return None;
    } else {
        (folder.trim_end_matches('/'), path.trim_start_matches("~/"))
    };
    let mut parts: Vec<&str> = start.split('/').collect();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            // Never above the root or the drive, the first part.
            ".." if parts.len() > 1 => {
                parts.pop();
            }
            ".." => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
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
                clock: Default::default(),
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
    /// Whether Files offers Download for the file at `path`: any file of this computer, and one
    /// inside a project on another computer. A private lock-link file never has it.
    pub(crate) fn native_docs_can_download(&self, path: &str) -> bool {
        let outside_project = path.starts_with(['/', '~', '\\']) || path.get(1..2) == Some(":");
        let private = self.native_docs.project.as_ref().is_some_and(|project| {
            private_secret_file(&project.absolute_path(Path::new(path)).to_string_lossy())
        });
        !private
            && !private_secret_file(path)
            && !is_review_path(path)
            && !super::published_page::is_page_path(path)
            && (!outside_project || !self.native_docs_on_another_computer())
    }

    /// Whether the project Files shows is on another computer.
    pub(crate) fn native_docs_on_another_computer(&self) -> bool {
        self.native_docs_remote_target().is_some()
    }

    fn native_docs_download_key(&self, path: &str) -> String {
        let project = self.native_docs.project.as_ref();
        let project = project.map(|project| project.project_id.clone());
        format!("{}\n{path}", project.unwrap_or_default())
    }

    /// The Download row's words: it cancels while the file is on its way.
    pub(crate) fn native_docs_download_label(&self, path: &str) -> &'static str {
        let key = self.native_docs_download_key(path);
        if is_running(&key) {
            "Cancel Download"
        } else {
            "Download"
        }
    }

    /// The download of `path` as Files shows it now, when it offers one.
    pub(crate) fn native_docs_download_of(&self, path: &str) -> Option<DocsDownload> {
        let other = self.native_docs_remote_target();
        self.native_docs_download_from(path, other.as_ref().map(|(reference, _)| reference))
    }

    /// `native_docs_download_of` with the other computer already looked up, for a whole folder.
    pub(super) fn native_docs_download_from(
        &self,
        path: &str,
        other: Option<&GpuiRemoteProjectReference>,
    ) -> Option<DocsDownload> {
        if !self.native_docs_can_download(path) {
            return None;
        }
        let place = match other {
            Some(reference) => DocsPlace::There {
                machine_id: reference.remote_machine_id.clone(),
                project_id: reference.project_id.clone(),
            },
            None => {
                let project = self.native_docs.project.as_ref()?;
                DocsPlace::Here(project.absolute_path(Path::new(path)))
            }
        };
        Some(DocsDownload {
            key: self.native_docs_download_key(path),
            path: path.to_string(),
            place,
        })
    }

    pub(crate) fn native_docs_download(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(file) = self.native_docs_download_of(path) {
            self.native_docs_start_download(file, cx);
        }
    }

    /// Whether the download of `file` is running now.
    pub(crate) fn is_downloading(file: &DocsDownload) -> bool {
        is_running(&file.key)
    }

    /// Downloads `file`, or cancels its download when one is running. With unsaved edits the copy
    /// has what the editor shows, and the file itself stays as it is: edits are saved only by the
    /// person (CDXC:Docs 2026-09-15 DECISION on `native_docs_save_active`).
    pub(crate) fn native_docs_start_download(
        &mut self,
        file: DocsDownload,
        cx: &mut Context<Self>,
    ) {
        if cancel_running(&file.key) {
            return;
        }
        // Only while Files still shows that project is a document of this name the same file.
        let shown = self.native_docs_download_key(&file.path) == file.key;
        match shown.then(|| self.native_docs_unsaved_text(&file.path, cx)) {
            Some(Some(text)) => self.save_edited_file(file, text, cx),
            _ => self.bring_docs_file(file, cx),
        }
    }

    /// What the editor shows of a document with unsaved edits; a tab from the last run has them
    /// only as its draft.
    fn native_docs_unsaved_text(&self, path: &str, cx: &gpui::App) -> Option<String> {
        let document = self.native_docs.document(path)?;
        if !document.dirty {
            return None;
        }
        super::live::document_text(document, cx).or_else(|| {
            let draft = self.native_docs.drafts.get(path)?;
            Some(draft.draft.clone())
        })
    }

    fn save_edited_file(&mut self, file: DocsDownload, text: String, cx: &mut Context<Self>) {
        let DocsDownload { key, path, place } = file;
        let name = file_name_of(&path);
        let original = match place {
            DocsPlace::Here(original) => Some(original),
            DocsPlace::There { .. } => None,
        };
        self.run_download(
            key,
            name.clone(),
            None,
            |_| {},
            move |folder, progress| {
                save_edited(&name, original.as_deref(), &text, folder, progress)
            },
            cx,
        );
    }

    fn bring_docs_file(&mut self, file: DocsDownload, cx: &mut Context<Self>) {
        let DocsDownload { key, path, place } = file;
        match place {
            DocsPlace::Here(file) => self.start_local_copy(key, file, cx),
            DocsPlace::There {
                machine_id,
                project_id,
            } => self.start_file_download(
                FileDownload {
                    key,
                    machine_id,
                    project_id,
                    place: DownloadPlace::Files(path),
                },
                cx,
            ),
        }
    }

    /// Download on a file of a chat (native_chat/file_actions.rs), or its cancel while it runs.
    /// `near` are the folders a click on it looks in too (`open_session_chat_file_near`).
    pub(crate) fn download_session_chat_file(
        &mut self,
        session_id: TerminalSessionId,
        path: &str,
        near: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.remote_chat_file_key(session_id) {
            self.download_chat_file(session, path, cx);
            return;
        }
        let context = match self.session_chat_file_resolution_context(session_id) {
            Ok(context) => context.with_near_folders(near),
            Err(error) => {
                self.download_failed_toast(session_chat_file_resolution_error_message(error), cx);
                return;
            }
        };
        let key = chat_download_key("local", context.project_id(), path);
        if cancel_running(&key) {
            return;
        }
        let path = match gpui_chat_file_url_path(path.trim()) {
            Ok(path) => path,
            Err(reason) => {
                self.download_failed_toast(reason, cx);
                return;
            }
        };
        let name = file_name_of(&path);
        self.run_download(
            key,
            name,
            None,
            |_| {},
            move |folder, progress| {
                let file = resolve_session_chat_file(context, &path).map_err(|error| {
                    DownloadError::from(session_chat_file_resolution_error_message(error))
                })?;
                copy_here(&file.file_path, folder, progress)
            },
            cx,
        );
    }

    /// Copies `file`, which is on this computer, to Downloads.
    pub(crate) fn start_local_copy(&mut self, key: String, file: PathBuf, cx: &mut Context<Self>) {
        if cancel_running(&key) {
            return;
        }
        let name = file_name_of(&file.to_string_lossy());
        self.run_download(
            key,
            name,
            None,
            |_| {},
            move |folder, progress| copy_here(&file, folder, progress),
            cx,
        );
    }

    /// Saves bytes the app holds (a picture without a file, a picture another computer made) in
    /// Downloads as `name`.
    pub(crate) fn save_to_downloads(
        &mut self,
        name: String,
        bytes: impl AsRef<[u8]> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let key = format!("bytes\n{}", uuid::Uuid::new_v4());
        self.run_download(
            key,
            name.clone(),
            None,
            |_| {},
            move |folder, progress| save_here(&name, bytes.as_ref(), folder, progress),
            cx,
        );
    }

    /// A click on a video or sound of another computer that Ghostex can't play: says so, with
    /// Download when that computer hands the file out. `folder` is the project's.
    pub(crate) fn offer_chat_file_download(
        &mut self,
        session: GpuiRemoteAttachSessionKey,
        path: &str,
        folder: &str,
        cx: &mut Context<Self>,
    ) {
        let offered = chat_file_can_download(path, folder);
        let (line, button) = if offered {
            let (app, path) = (cx.weak_entity(), path.to_string());
            let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.download_chat_file(session.clone(), &path, cx)
                });
            });
            let line = tr("Download it to play it on this computer.").to_string();
            (line, Some((tr("Download"), run)))
        } else {
            let computer = self.download_computer_name(&session.remote_machine_id);
            let line = tr_args("Open it on {computer}.", &[("computer", &computer)]);
            (line, None)
        };
        self.upsert_gpui_app_toast(
            toast(
                "chat-file-not-playable",
                GpuiAppToastLevel::Warning,
                tr("Ghostex can't play this kind of file").to_string(),
                line,
                button,
            ),
            cx,
        );
    }

    fn download_computer_name(&self, machine_id: &str) -> String {
        self.coordinator_remote_computer_name(&ghostex_gx_core::MachineId::Remote(
            machine_id.to_string(),
        ))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| tr("that computer").to_string())
    }

    /// Download of a file a chat of another computer names, or the Library lists there.
    pub(crate) fn download_chat_file(
        &mut self,
        session: GpuiRemoteAttachSessionKey,
        path: &str,
        cx: &mut Context<Self>,
    ) {
        let path = path.trim();
        if path.is_empty()
            || path.contains('\0')
            || path.chars().count() > GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS
        {
            return;
        }
        let key = chat_download_key(&session.remote_machine_id, &session.project_id, path);
        if cancel_running(&key) || self.offer_link_access(&session.remote_machine_id, cx) {
            return;
        }
        let path = match gpui_chat_file_url_path(path) {
            Ok(path) => path,
            Err(reason) => {
                self.download_failed_toast(reason, cx);
                return;
            }
        };
        let file = FileDownload {
            key,
            machine_id: session.remote_machine_id,
            project_id: session.project_id,
            place: DownloadPlace::Chat {
                session_id: session.session_id,
                path,
            },
        };
        self.start_file_download(file, cx);
    }

    pub(crate) fn download_failed_toast(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.dispatch_gpui_workspace_action_toast(
            "error",
            tr("Couldn't download the file"),
            reason,
            cx,
        );
    }

    fn start_file_download(&mut self, file: FileDownload, cx: &mut Context<Self>) {
        let FileDownload {
            key,
            machine_id,
            project_id,
            place,
        } = file;
        let named = match &place {
            DownloadPlace::Files(path) | DownloadPlace::Chat { path, .. } => path,
        };
        let name = file_name_of(named);
        let computer = self.download_computer_name(&machine_id);
        let Some(target) = self.gpui_remote_gxserver_request_target(&machine_id) else {
            self.download_failed_toast(tr("Reconnect that computer, then try again."), cx);
            return;
        };
        // Its address changes when the connection comes back, which only the app knows.
        let target = Arc::new(Mutex::new(Some(target)));
        let additional_docs_folders =
            gpui_manage_additional_docs_folders_text(&self.sidebar_runtime_settings_snapshot);
        let reached = target.clone();
        self.run_download(
            key,
            name,
            Some(computer),
            move |this| {
                let now = this.gpui_remote_gxserver_request_target(&machine_id);
                *reached.lock().unwrap_or_else(|error| error.into_inner()) = now;
            },
            move |folder, progress| {
                bring_file(
                    &place,
                    &project_id,
                    &target,
                    &additional_docs_folders,
                    folder,
                    progress,
                )
            },
            cx,
        );
    }

    /// Runs `save` (Downloads folder, progress) off the main thread as the download `key`, with its
    /// toasts. `computer` is the other computer the file comes from; `each_time` runs every
    /// [`PROGRESS_EVERY`] meanwhile.
    fn run_download(
        &mut self,
        key: String,
        name: String,
        computer: Option<String>,
        each_time: impl Fn(&Self) + 'static,
        save: impl FnOnce(&Path, &DownloadProgress) -> Result<PathBuf, DownloadError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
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
        let title = tr_args("Downloading {name}", &[("name", &name)]);
        let running_toast = {
            let (toast_id, progress) = (toast_id.clone(), progress.clone());
            let computer = computer.clone().unwrap_or_default();
            move || {
                toast(
                    &toast_id,
                    GpuiAppToastLevel::Info,
                    title.clone(),
                    progress_line(&progress, &computer),
                    Some((tr("Cancel"), cancel.clone())),
                )
            }
        };
        // A copy on this computer is mostly done before anyone could read this toast.
        let mut shown = computer.is_some();
        if shown {
            self.upsert_gpui_app_toast(running_toast(), cx);
        }
        self.native_docs_notify(cx);

        let task = {
            let progress = progress.clone();
            cx.background_executor()
                .spawn(async move { save(&downloads_folder(), &progress) })
        };

        // Counts the bytes in while the toast is up; one the person closed stays closed.
        let (counting_id, counting) = (toast_id.clone(), progress.clone());
        let counting_key = key.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_EVERY).await;
                let going = this.update(cx, |this, cx| {
                    let going = download_is_running(&counting_key, &counting);
                    each_time(this);
                    if going
                        && (!shown || this.app_toasts.iter().any(|toast| toast.id == counting_id))
                    {
                        shown = true;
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
                        let title = tr_args("Saved to {folder}", &[("folder", &folder)]);
                        let name = name.into_owned();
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
                            name,
                            Some((tr("Show in Folder"), show)),
                        )
                    }
                    Err(DownloadError::Cancelled) => {
                        this.remove_gpui_app_toast(&toast_id, cx);
                        return;
                    }
                    Err(error) => toast(
                        &toast_id,
                        GpuiAppToastLevel::Error,
                        tr_args("Couldn't download {name}", &[("name", &name)]),
                        match (&computer, &error) {
                            (None, DownloadError::NotFound) => {
                                tr("The file was moved or deleted.").to_string()
                            }
                            _ => error.reason(computer.as_deref().unwrap_or_default()),
                        },
                        None,
                    ),
                };
                this.upsert_gpui_app_toast(finished, cx);
            });
        })
        .detach();
    }
}

/// The last part of a path as any computer writes it.
fn file_name_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.to_string()
}

/// Saves the file at `place` on another computer in `folder`. Blocking. `target` is that computer
/// as the app reaches it now, `None` while the connection is down.
pub(crate) fn bring_file(
    place: &DownloadPlace,
    project_id: &str,
    target: &Mutex<Option<GpuiRemoteGxserverRequestTarget>>,
    additional_docs_folders: &str,
    folder: &Path,
    progress: &DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    let now = || {
        let target = target.lock().unwrap_or_else(|error| error.into_inner());
        target.clone()
    };
    let session = match place {
        DownloadPlace::Files(_) => None,
        DownloadPlace::Chat { session_id, .. } => Some(session_id),
    };
    let ask = |mut params: Value| {
        let target = now().ok_or("The computer is not connected.")?;
        params["additionalDocsFolders"] = json!(additional_docs_folders);
        params["projectId"] = json!(project_id);
        params["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        params["scope"] = json!("project");
        if let Some(session) = session {
            params["sessionId"] = json!(session);
        }
        gpui_remote_gxserver_rpc_result(&target, "/api/runProjectDocsAction", &params, ASK_TIMEOUT)
    };
    let origin = || now()?.tunnel_origin();
    let from = |file: RemoteFile<'_>| {
        let source = DownloadSource {
            ask: &ask,
            origin: &origin,
            file,
        };
        download(&source, folder, progress)
    };
    match place {
        DownloadPlace::Files(path) => from(RemoteFile::Project(path)),
        DownloadPlace::Chat { path, .. } => {
            // Where the file is can't be told without the project's folder.
            let project = now()
                .and_then(|target| {
                    gpui_remote_gxserver_project_path_by_id(&target, project_id).ok()
                })
                .ok_or(DownloadError::Dropped)?;
            let from_place = |path: &str| {
                let (inside, outside) = gpui_remote_chat_file_place(path, &project);
                // A share's path is refused on its text, as a click on it is
                // (session_chat_context_menu/remote_files.rs).
                if inside.starts_with("//") {
                    return Err(tr("Copy it from the network share instead.").into());
                }
                if outside {
                    return from(RemoteFile::Named(path));
                }
                // Any kind of file of the project comes the way Files brings it.
                from(RemoteFile::Project(&inside))
            };
            // A link to one file takes a whole path, so `~/` is made one first, with
            // the home folder Add Project's list there starts from. A relative path is
            // the project's, or from the session's own folder.
            let whole = || {
                if is_whole_path(path) {
                    return whole_chat_path(path, "");
                }
                let (endpoint, params, field) = if path.starts_with("~/") {
                    let params = json!({ "partialPath": "~", "limit": 1 });
                    ("/api/browseProjectDirectories", params, "parentPath")
                } else {
                    let params = json!({
                        "projectId": project_id,
                        "sessionId": session.as_deref()?,
                    });
                    ("/api/readSessionWhere", params, "folder")
                };
                let answer =
                    gpui_remote_gxserver_rpc_result(&now()?, endpoint, &params, ASK_TIMEOUT);
                whole_chat_path(path, answer.ok()?[field].as_str()?)
            };
            let climbs = path.split(['/', '\\']).any(|part| part == "..");
            if !path.starts_with("~/") && !climbs {
                let saved = from_place(path);
                if is_whole_path(path) || !matches!(saved, Err(DownloadError::NotFound)) {
                    return saved;
                }
            }
            match whole().map(|path| from_place(&path)) {
                // The other computer also finds a path a chat shortened (`.../x`).
                None | Some(Err(DownloadError::NotFound)) => from(RemoteFile::Named(path)),
                Some(saved) => saved,
            }
        }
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

#[cfg(test)]
mod tests {
    use super::whole_chat_path;

    /// A whole path is never joined to the session's folder, and a share's path stays one.
    #[test]
    fn a_chat_path_is_made_whole() {
        for (path, folder, whole) in [
            ("sub/../x.blend", "/home/a/proj", "/home/a/proj/x.blend"),
            ("../x.mov", "/home/a/proj/", "/home/a/x.mov"),
            ("~/Desktop/x.mov", "/home/a", "/home/a/Desktop/x.mov"),
            (
                "/home/a/proj/sub/../x.blend",
                "/home/a/proj",
                "/home/a/proj/x.blend",
            ),
            (r"C:\p\sub\..\x.blend", r"C:\p", "C:/p/x.blend"),
            (r"sub\..\x.blend", r"C:\p", "C:/p/x.blend"),
            (r"\\nas\share\..\x.mov", "/home/a", "//nas/share/../x.mov"),
        ] {
            assert_eq!(whole_chat_path(path, folder).as_deref(), Some(whole));
        }
        assert_eq!(whole_chat_path("../../x.mov", "/home"), None);
        assert_eq!(whole_chat_path("x.mov", ""), None);
    }
}
