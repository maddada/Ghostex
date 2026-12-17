//! The remote screen window's Files panel: the viewed computer's shared folder in a column beside
//! the screen. A click on a file saves it to this computer's Downloads (a folder arrives as a zip),
//! and Send files, or files dropped on the panel, go into the folder shown.
//!
//! CDXC:RemoteScreen 2026-12-17 WHY: the app draws this and moves the files itself, on every
//! system, instead of opening the viewer page's own panel. A WKWebView has no file picker and no
//! downloads without more native code, the Linux viewer has no page, and the page's panel lies over
//! the screen, which the user asked the controls not to do.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui::{
    AnyElement, Context, EventEmitter, ExternalPaths, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, rgb, rgba, svg, uniform_list,
};

use super::screen_link::{Progress, ScreenLink, SharedFile};
use super::top_bar::ICON;
use crate::app::helpers::{gpui_home_dir, gpui_reveal_path_in_finder};

pub(super) const FILES_PANEL_WIDTH: f32 = 320.0;
const MUTED: u32 = 0x9a9da6;
const ROW_HEIGHT: f32 = 32.0;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Finished transfers stay listed up to this many.
const KEPT_TRANSFERS: usize = 6;

enum TransferState {
    Moving,
    /// Where a download is; none for a file that was sent.
    Done(Option<PathBuf>),
    Failed(SharedString),
}

struct Transfer {
    id: u64,
    name: SharedString,
    sending: bool,
    /// 0 when it is not known (a folder is zipped on the way).
    size: u64,
    progress: Arc<Progress>,
    state: TransferState,
}

pub(super) enum FilesEvent {
    Closed,
    /// A control was used: the keyboard belongs to the viewed computer again.
    Refocus,
}

pub(super) struct FilesPanel {
    link: ScreenLink,
    can_send: bool,
    can_save: bool,
    /// The folder shown, relative to the shared root.
    folder: String,
    /// None while the folder is being read.
    files: Option<Result<Vec<SharedFile>, String>>,
    scroll: UniformListScrollHandle,
    transfers: Vec<Transfer>,
    next_transfer: u64,
    _reading: Task<()>,
    _ticking: Option<Task<()>>,
}

impl EventEmitter<FilesEvent> for FilesPanel {}

impl FilesPanel {
    pub(super) fn new(
        link: ScreenLink,
        folder: String,
        can_save: bool,
        can_send: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            link,
            can_send,
            can_save,
            folder: String::new(),
            files: None,
            scroll: UniformListScrollHandle::new(),
            transfers: Vec::new(),
            next_transfer: 0,
            _reading: Task::ready(()),
            _ticking: None,
        };
        panel.open_folder(folder, cx);
        panel
    }

    fn open_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        self.folder = folder;
        self.files = None;
        self.scroll = UniformListScrollHandle::new();
        self.read_folder(cx);
        cx.notify();
    }

    /// Reads the folder shown again, keeping what is listed until the answer.
    pub(super) fn read_folder(&mut self, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let folder = self.folder.clone();
        self._reading = cx.spawn(async move |panel, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { link.list(&folder) })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                panel.files = Some(files);
                cx.notify();
            });
        });
    }

    fn path_of(&self, name: &str) -> String {
        if self.folder.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.folder)
        }
    }

    fn open_parent(&mut self, cx: &mut Context<Self>) {
        let parent = self
            .folder
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_default();
        self.open_folder(parent, cx);
    }

    fn add_transfer(
        &mut self,
        name: String,
        sending: bool,
        size: u64,
        cx: &mut Context<Self>,
    ) -> (u64, Arc<Progress>) {
        let id = self.next_transfer;
        self.next_transfer += 1;
        let progress = Arc::new(Progress::default());
        self.transfers.push(Transfer {
            id,
            name: name.into(),
            sending,
            size,
            progress: progress.clone(),
            state: TransferState::Moving,
        });
        self.drop_old_transfers();
        // Draws the bytes moved while anything moves.
        self._ticking = Some(cx.spawn(async move |panel, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_EVERY).await;
                let moving = panel.update(cx, |panel, cx| {
                    cx.notify();
                    panel
                        .transfers
                        .iter()
                        .any(|transfer| matches!(transfer.state, TransferState::Moving))
                });
                if !moving.unwrap_or(false) {
                    break;
                }
            }
        }));
        (id, progress)
    }

    fn drop_old_transfers(&mut self) {
        while self.transfers.len() > KEPT_TRANSFERS
            && let Some(finished) = self
                .transfers
                .iter()
                .position(|transfer| !matches!(transfer.state, TransferState::Moving))
        {
            self.transfers.remove(finished);
        }
    }

    /// A transfer the person stopped is no longer listed, and has no end to show.
    fn finish(&mut self, id: u64, state: TransferState, cx: &mut Context<Self>) {
        if let Some(transfer) = self.transfers.iter_mut().find(|transfer| transfer.id == id) {
            transfer.state = state;
        }
        self.drop_old_transfers();
        cx.notify();
    }

    fn save(&mut self, file: SharedFile, cx: &mut Context<Self>) {
        let path = self.path_of(&file.name);
        let name = if file.folder {
            format!("{}.zip", file.name)
        } else {
            file.name.clone()
        };
        let size = if file.folder { 0 } else { file.size };
        let (id, progress) = self.add_transfer(name.clone(), false, size, cx);
        let link = self.link.clone();
        cx.spawn(async move |panel, cx| {
            let saved = cx
                .background_executor()
                .spawn(async move {
                    let home = gpui_home_dir();
                    let downloads = home.join("Downloads");
                    let into = if downloads.is_dir() { downloads } else { home };
                    link.download(&path, &name, &into, &progress)
                })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                let state = match saved {
                    Ok(path) => TransferState::Done(Some(path)),
                    Err(error) => TransferState::Failed(error.into()),
                };
                panel.finish(id, state, cx);
            });
        })
        .detach();
    }

    fn send(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        for file in files {
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let size = std::fs::metadata(&file).map(|meta| meta.len()).unwrap_or(0);
            let (id, progress) = self.add_transfer(name, true, size, cx);
            if file.is_dir() {
                let state = TransferState::Failed(
                    ghostex_i18n::tr("Folders can't be sent. Zip it first.").into(),
                );
                self.finish(id, state, cx);
                continue;
            }
            let link = self.link.clone();
            let folder = self.folder.clone();
            cx.spawn(async move |panel, cx| {
                let sent = cx
                    .background_executor()
                    .spawn(async move { link.upload(&file, &folder, progress) })
                    .await;
                let _ = panel.update(cx, |panel, cx| {
                    let state = match sent {
                        Ok(()) => TransferState::Done(None),
                        Err(error) => TransferState::Failed(error.into()),
                    };
                    panel.finish(id, state, cx);
                    panel.read_folder(cx);
                });
            })
            .detach();
        }
    }

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |panel, cx| {
            if let Ok(Ok(Some(files))) = chosen.await {
                let _ = panel.update(cx, |panel, cx| panel.send(files, cx));
            }
        })
        .detach();
    }

    fn icon_button(
        &self,
        id: impl Into<gpui::ElementId>,
        icon: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label))
            .flex_none()
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|this| this.bg(rgba(0xffffff1f)))
            .child(svg().path(icon).size(px(14.0)).text_color(rgb(MUTED)))
            .on_click(cx.listener(move |panel, _, _, cx| {
                cx.stop_propagation();
                press(panel, cx);
                cx.emit(FilesEvent::Refocus);
            }))
    }

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Ok(files)) = &self.files else {
            return Vec::new();
        };
        range
            .filter_map(|index| Some((index, files.get(index)?.clone())))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(index, file)| {
                let group = SharedString::from(format!("remote-file-{index}"));
                let opened = file.clone();
                div()
                    .id(("remote-screen-file", index))
                    .group(group.clone())
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .when(file.folder || self.can_save, |row| {
                        row.cursor_pointer()
                            .hover(|row| row.bg(rgba(0xffffff14)))
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                if opened.folder {
                                    panel.open_folder(panel.path_of(&opened.name), cx);
                                } else {
                                    panel.save(opened.clone(), cx);
                                }
                                cx.emit(FilesEvent::Refocus);
                            }))
                    })
                    .child(
                        svg()
                            .path(if file.folder {
                                "titlebar/folder.svg"
                            } else {
                                "titlebar/file.svg"
                            })
                            .flex_none()
                            .size(px(15.0))
                            .text_color(rgb(MUTED)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(crate::app::screenshot_mode::masked_string(
                                file.name.clone(),
                            )),
                    )
                    .when(!file.folder, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(px(11.0))
                                .text_color(rgb(MUTED))
                                .child(size_text(file.size)),
                        )
                    })
                    .when(file.folder && self.can_save, |row| {
                        let saved = file.clone();
                        row.child(
                            self.icon_button(
                                ("remote-screen-file-zip", index),
                                "titlebar/download.svg",
                                "Download as a zip",
                                cx,
                                move |panel, cx| panel.save(saved.clone(), cx),
                            )
                            .invisible()
                            .group_hover(group, |this| this.visible()),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    }

    fn render_transfer(&self, transfer: &Transfer, cx: &mut Context<Self>) -> AnyElement {
        let id = transfer.id;
        let moved = transfer.progress.bytes.load(Ordering::Relaxed);
        let (color, line): (u32, SharedString) = match &transfer.state {
            TransferState::Moving if transfer.size > 0 => {
                let percent = (moved * 100 / transfer.size).min(100);
                (MUTED, format!("{percent}%").into())
            }
            TransferState::Moving => (MUTED, size_text(moved).into()),
            TransferState::Done(Some(_)) => (0x3fb950, ghostex_i18n::tr("Show").into()),
            TransferState::Done(None) => (0x3fb950, ghostex_i18n::tr("Sent").into()),
            TransferState::Failed(error) => (0xf15555, error.clone()),
        };
        let failed = matches!(transfer.state, TransferState::Failed(_));
        let place = match &transfer.state {
            TransferState::Done(place) => place.clone(),
            _ => None,
        };
        let moving = matches!(transfer.state, TransferState::Moving);
        div()
            .id(("remote-screen-transfer", id as usize))
            .min_h(px(ROW_HEIGHT))
            .px(px(8.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(8.0))
            .rounded(px(6.0))
            .when_some(place, |row, place| {
                row.cursor_pointer()
                    .hover(|row| row.bg(rgba(0xffffff14)))
                    .on_click(move |_, _, _| reveal(&place))
            })
            .child(
                svg()
                    .path(if transfer.sending {
                        "titlebar/upload.svg"
                    } else {
                        "titlebar/download.svg"
                    })
                    .flex_none()
                    .size(px(14.0))
                    .text_color(rgb(MUTED)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(crate::app::screenshot_mode::masked_string(
                        transfer.name.to_string(),
                    )),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(color))
                    .when(failed, |line| line.w_full().pb(px(4.0)))
                    .child(line),
            )
            .when(moving, |row| {
                row.child(self.icon_button(
                    ("remote-screen-transfer-stop", id as usize),
                    "titlebar/x.svg",
                    "Stop",
                    cx,
                    move |panel, cx| {
                        // Gone at once: a connection that hangs notices only when it wakes.
                        panel.transfers.retain(|transfer| {
                            if transfer.id == id {
                                transfer.progress.stopped.store(true, Ordering::Relaxed);
                            }
                            transfer.id != id
                        });
                        cx.notify();
                    },
                ))
            })
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let say = |text: SharedString| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .text_center()
                .text_color(rgb(MUTED))
                .child(text)
                .into_any_element()
        };
        match &self.files {
            None => say(ghostex_i18n::tr("Opening…").into()),
            Some(Err(error)) => say(error.clone().into()),
            Some(Ok(files)) if files.is_empty() => {
                say(ghostex_i18n::tr("This folder is empty.").into())
            }
            Some(Ok(files)) => uniform_list(
                "remote-screen-files",
                files.len(),
                cx.processor(Self::render_rows),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .px(px(6.0))
            .into_any_element(),
        }
    }
}

fn reveal(path: &Path) {
    if let Err(error) = gpui_reveal_path_in_finder(path) {
        log::warn!("remote screen: could not show the download: {error}");
    }
}

fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

impl Render for FilesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.folder.rsplit('/').next().unwrap_or_default();
        let title: SharedString = if name.is_empty() {
            ghostex_i18n::tr("Home").into()
        } else {
            crate::app::screenshot_mode::masked_string(name.to_string()).into()
        };
        let in_folder = !self.folder.is_empty();
        let transfers: Vec<AnyElement> = self
            .transfers
            .iter()
            .rev()
            .map(|transfer| self.render_transfer(transfer, cx))
            .collect();
        div()
            .id("remote-screen-files-panel")
            .flex_none()
            .w(px(FILES_PANEL_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1c1c1c))
            .border_l_1()
            .border_color(rgb(0x2e2e2e))
            .text_size(px(13.0))
            .text_color(rgb(ICON))
            .when(self.can_send, |panel| {
                panel
                    .drag_over::<ExternalPaths>(|panel, _, _, _| panel.bg(rgb(0x262a31)))
                    .on_drop(cx.listener(|panel, files: &ExternalPaths, _, cx| {
                        panel.send(files.paths().to_vec(), cx)
                    }))
            })
            .child(
                div()
                    .flex_none()
                    .h(px(40.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(in_folder, |head| {
                        head.child(self.icon_button(
                            "remote-screen-files-back",
                            "titlebar/arrow-left.svg",
                            "Back",
                            cx,
                            |panel, cx| panel.open_parent(cx),
                        ))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(if in_folder { 0.0 } else { 6.0 }))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(self.can_send, |head| {
                        head.child(
                            div()
                                .id("remote-screen-send-files")
                                .role(gpui::Role::Button)
                                .flex_none()
                                .h(px(24.0))
                                .px(px(10.0))
                                .flex()
                                .items_center()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(rgb(0x3a3a3a))
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .hover(|this| this.bg(rgba(0xffffff14)))
                                .child(ghostex_i18n::tr("Send files"))
                                .on_click(cx.listener(|panel, _, _, cx| panel.choose_files(cx))),
                        )
                    })
                    .child(self.icon_button(
                        "remote-screen-files-close",
                        "titlebar/x.svg",
                        "Close",
                        cx,
                        |_, cx| cx.emit(FilesEvent::Closed),
                    )),
            )
            .child(self.render_list(cx))
            .when(!transfers.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex_none()
                        .p(px(6.0))
                        .border_t_1()
                        .border_color(rgb(0x2e2e2e))
                        .children(transfers),
                )
            })
            // The panel's own presses never reach the screen beside it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}
