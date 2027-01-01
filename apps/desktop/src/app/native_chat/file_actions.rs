//! Copy Path and the folder row for every file the chat shows: file links, file edit cards,
//! pictures, attachments and the Files and links list. A right-click on any of them opens the same
//! menu a file link opens (the core's `reference_menu.rs` rows); file edit cards and the Files and
//! links rows also carry the two actions as buttons.
//!
//! CDXC:SessionChat 2026-10-17 DECISION:
//! User: "also we should have "show in folder" and copy path for all files in the chat view yea?". Every file the chat shows offers Copy Path and the folder row next to its other file actions. The folder row keeps the "Open File/Folder Location" wording of CDXC:OsIntegration 2026-09-16. It shows only where this app can reveal the file: a chat on this computer in the desktop app, not a remote session's file (it is on the other computer, and has only Download) and not Ghostex web. The phone gets Copy Path only, in its long-press menus (apps/mobile/app/src/chat/).
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "pls allow me to download video from other machine that's posted in the chat". A file of a chat on another computer has Download where a file here has the folder row: in its menu, in Files and links and on file edit cards. It comes through the links Files' Download, the phone and the browser rows already use, with their limits (native_docs/download_transfer.rs), so a kind of file those refuse outside the project has no Download. Since 2026-12-29 a file on this computer has Download too, beside the folder row (the decision in native_docs/download.rs), and pictures, sounds and file cards carry it as a button.

use super::state::NativeChatView;
use std::rc::Rc;

use crate::app::helpers::download_button::DownloadPress;
use gpui::{Context, MouseDownEvent, Window};
use serde_json::{Value, json};

/// The English label of the core's Copy Path row (`reference_menu.rs`).
const COPY_PATH_ROW: &str = "Copy Path";

/// The path of a picture's file, when it has one on the session's computer: `copyPath`, or the
/// path it is read from. A pasted `data:` picture or a web address has none.
pub(super) fn image_file_path(image: &Value) -> Option<String> {
    let copy_path = image["copyPath"].as_str().unwrap_or_default();
    let path = if copy_path.is_empty() {
        if image["transport"] != "read" {
            return None;
        }
        image["path"].as_str().unwrap_or_default()
    } else {
        copy_path
    };
    let lowered = path.to_ascii_lowercase();
    (!path.is_empty()
        && !lowered.starts_with("http://")
        && !lowered.starts_with("https://")
        && !lowered.starts_with("data:"))
    .then(|| path.to_string())
}

/// Whether the links of another computer hand out the file a chat there names `path`. Inside
/// `folder`, the project's or the session's, that is every file, as Files' Download has it, and a
/// relative path is taken to be there; outside it only the kinds a link serves
/// (`ONE_FILE_EXTENSIONS` in server/src/file_links/registry.rs, `BROWSER_EXTENSIONS` and
/// `downloads_only` in server/src/project_docs/browser_link.rs).
pub(crate) fn chat_file_can_download(path: &str, folder: &str) -> bool {
    use ghostex_gx_chat_core::composer::reference_pills::{
        ReferenceKind, opens_in_browser, reference_kind,
    };
    use ghostex_gx_chat_core::transcript::media_files::document_or_archive_noun;
    if path.is_empty() || reference_kind("", path) == ReferenceKind::Folder {
        return false;
    }
    let lowered = path.to_ascii_lowercase();
    if opens_in_browser(path)
        || lowered.ends_with(".mov")
        || lowered.ends_with(".excalidraw")
        || document_or_archive_noun(path).is_some()
    {
        return true;
    }
    let path = path.replace('\\', "/");
    let path = path.strip_prefix("file://").unwrap_or(&path);
    let folder = folder.replace('\\', "/");
    let folder = folder.trim_end_matches('/');
    let absolute = path.starts_with(['/', '~']) || path.get(1..2) == Some(":");
    !absolute
        || (!folder.is_empty()
            && path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/')))
}

impl NativeChatView {
    /// Whether this app can show a file of this chat in the system file manager.
    pub(super) fn file_locate_available(&self) -> bool {
        self.config.machine_id == "local" && !cfg!(ghostex_web)
    }

    /// The other computer this chat's files are on, as its sidebar tab names it; `None` for a
    /// chat on this computer.
    pub(super) fn file_computer(&self) -> Option<String> {
        if self.config.machine_id == "local" {
            return None;
        }
        let (_, computers) = crate::app::gx_chat::computers::current();
        computers
            .get(&self.config.machine_id)
            .map(|computer| computer.name.trim().to_string())
            .filter(|name| !name.is_empty())
            // A Cloud Box is not among them; the where pill names it.
            .or_else(|| {
                let name = self.where_pill()?["machine"]["name"].as_str()?.trim();
                (!name.is_empty()).then(|| name.to_string())
            })
    }

    /// Whether Download is offered for a file of this chat: any file on this computer, and one on
    /// another computer that gxserver there hands out.
    pub(super) fn file_downloadable(&self, path: &str) -> bool {
        // A private lock-link file is never copied anywhere (`private_secret_file`).
        if cfg!(ghostex_web)
            || path.is_empty()
            || ghostex_gx_chat_core::composer::links::private_secret_file(path)
        {
            return false;
        }
        if self.config.machine_id == "local" {
            use ghostex_gx_chat_core::composer::reference_pills::{ReferenceKind, reference_kind};
            return reference_kind("", path) != ReferenceKind::Folder;
        }
        let folder = self
            .where_pill()
            .and_then(|pill| pill["card"]["rows"].as_array())
            .and_then(|rows| rows.iter().find(|row| row["id"] == "folder"))
            .and_then(|row| row["copy"].as_str())
            .unwrap_or_default();
        chat_file_can_download(path, folder)
    }

    /// The Download row's words: it cancels while the file is on its way.
    pub(super) fn file_download_label(&self, path: &str) -> &'static str {
        download_label(&self.config.machine_id, &self.config.project_id, path)
    }

    /// The Download button of a card that shows the file at `path`, when it has one.
    pub(super) fn file_download_press(
        &self,
        path: &str,
        cx: &Context<Self>,
    ) -> Option<DownloadPress> {
        if !self.file_downloadable(path) {
            return None;
        }
        let chat = cx.weak_entity();
        let (machine, project) = (
            self.config.machine_id.clone(),
            self.config.project_id.clone(),
        );
        let (path, saved) = (path.to_string(), path.to_string());
        Some(DownloadPress {
            label: Rc::new(move || download_label(&machine, &project, &path)),
            press: Rc::new(move |cx| {
                let _ = chat.update(cx, |chat, cx| chat.download_file(&saved, cx));
            }),
        })
    }

    /// The Download button of a picture: its file, or what the chat shows of a pasted picture and
    /// of one whose file no link hands out.
    pub(super) fn picture_download_press(
        &self,
        image: &Value,
        cx: &Context<Self>,
    ) -> Option<DownloadPress> {
        let path = image_file_path(image);
        if let Some(press) = path.and_then(|path| self.file_download_press(&path, cx)) {
            return Some(press);
        }
        if cfg!(ghostex_web) {
            return None;
        }
        let (chat, image) = (cx.weak_entity(), image.clone());
        Some(DownloadPress {
            label: Rc::new(|| ghostex_i18n::tr("Download")),
            press: Rc::new(move |cx| {
                let _ = chat.update(cx, |chat, cx| chat.save_shown_picture(&image, cx));
            }),
        })
    }

    /// The words of Download in a picture's preview, asked while they show.
    pub(super) fn picture_download_label(
        &self,
        image: &Value,
    ) -> impl Fn() -> &'static str + 'static {
        let file = image_file_path(image).filter(|path| self.file_downloadable(path));
        let (machine, project) = (
            self.config.machine_id.clone(),
            self.config.project_id.clone(),
        );
        move || match &file {
            Some(path) => download_label(&machine, &project, path),
            None => ghostex_i18n::tr("Download"),
        }
    }

    /// Whether a picture's file is on its way now, so that its Download cancels.
    pub(super) fn picture_downloading(&self, image: &Value) -> bool {
        image_file_path(image).is_some_and(|path| {
            is_downloading(&self.config.machine_id, &self.config.project_id, &path)
        })
    }

    /// Download on a picture (its tile, its preview).
    pub(super) fn download_picture(&mut self, image: &Value, cx: &mut Context<Self>) {
        match image_file_path(image).filter(|path| self.file_downloadable(path)) {
            Some(path) => self.download_file(&path, cx),
            None => self.save_shown_picture(image, cx),
        }
    }

    /// Saves a picture from the bytes the chat shows, read again first when it let them go.
    #[cfg(not(ghostex_web))]
    fn save_shown_picture(&mut self, image: &Value, cx: &mut Context<Self>) {
        use super::images::ChatImageSource;
        const TRIES: usize = 60;
        const EVERY: std::time::Duration = std::time::Duration::from_millis(500);

        let Some(app) = self.config.app.clone() else {
            return;
        };
        let image = image.clone();
        cx.spawn(async move |this, cx| {
            let mut shown = None;
            for _ in 0..TRIES {
                match this.update(cx, |chat, cx| chat.chat_image(&image, cx)) {
                    Ok(ChatImageSource::Loading) => cx.background_executor().timer(EVERY).await,
                    Ok(ChatImageSource::Bytes(picture)) => {
                        shown = Some(picture);
                        break;
                    }
                    _ => break,
                }
            }
            let _ = app.update(cx, |app, cx| match shown {
                Some(picture) => {
                    let name = picture_file_name(&image, picture.format);
                    app.save_to_downloads(name, picture.bytes.clone(), cx);
                }
                None => {
                    app.download_failed_toast(ghostex_i18n::tr("The picture couldn't be read."), cx)
                }
            });
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    fn save_shown_picture(&mut self, _image: &Value, cx: &mut Context<Self>) {
        // Says that only the app can save it (apps/gpui-web/src/app/chat_host.rs).
        self.host("saveImageStart", json!({}), cx);
    }

    /// Makes a menu's file rows fit where the file is: Copy Path names another computer, Download
    /// comes after it, and the folder row goes when [`Self::file_locate_available`] says it cannot
    /// work. A Slack link's menu gets Open in Slack (slack_links.rs).
    pub(super) fn keep_available_file_rows(&self, rows: &mut Vec<Value>) {
        if let Some(at) = rows
            .iter()
            .position(|row| row["label"] == COPY_PATH_ROW && row["command"]["type"] == "copyText")
        {
            let path = rows[at]["command"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            rows[at]["command"]["filePath"] = json!(true);
            rows[at]["label"] = json!(ghostex_gx_core::copy_path::copy_path_row(
                self.file_computer().as_deref()
            ));
            if self.file_downloadable(&path) {
                rows.insert(
                    at + 1,
                    json!({
                        "label": self.file_download_label(&path),
                        "iconPath": "titlebar/download.svg",
                        "command": { "type": "host", "action": "downloadFile", "path": path },
                    }),
                );
            }
        }
        if !self.file_locate_available() {
            rows.retain(|row| row["command"]["action"] != "locateFile");
        }
        #[cfg(not(ghostex_web))]
        crate::app::slack_links::add_to_chat_menu(rows);
        // Ghostex web has no Browser of its own: Open in External Browser opens a tab of the
        // browser it runs in, so the Embedded row would only repeat it.
        if cfg!(ghostex_web) {
            rows.retain(|row| {
                row["command"]["action"] != "openInBrowser" || row["command"]["external"] == true
            });
        }
    }

    /// A right press on something that shows a file: the file's menu, led by the transcript menu's
    /// selection rows on the main transcript, as a file link does (`markdown_links.rs`).
    pub(super) fn file_secondary_press(
        &mut self,
        path: String,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_empty() {
            return;
        }
        let shown = if self.in_main_transcript(event.position) {
            self.show_transcript_menu(Some(path), event.position, window, cx)
        } else {
            self.show_reference_menu(path, event.position, window, cx)
        };
        if shown {
            cx.stop_propagation();
        }
    }

    /// Copy Path's button: the same copy the menu row makes.
    pub(super) fn copy_file_path(&mut self, path: &str, cx: &mut Context<Self>) {
        crate::app::helpers::gpui_copy_path_to_clipboard(
            path.to_owned(),
            self.file_computer().as_deref(),
            cx,
        );
    }

    /// Download: the host puts the file in this computer's Downloads folder, or cancels that while
    /// it runs.
    pub(super) fn download_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut fields = json!({ "path": path });
        let near = self
            .runtime
            .as_ref()
            .filter(|_| self.config.machine_id == "local")
            .and_then(|runtime| {
                let wait = std::time::Duration::from_millis(200);
                runtime.query_for_gesture("nearFolders", vec![json!(path)], wait)
            });
        if let Some(near) = near {
            fields["near"] = near;
        }
        self.host("downloadFile", fields, cx);
        cx.notify();
    }

    /// The folder row's button: the host shows the file selected in the system file manager.
    pub(super) fn locate_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.host("locateFile", json!({ "path": path }), cx);
    }
}

fn download_label(machine_id: &str, project_id: &str, path: &str) -> &'static str {
    if is_downloading(machine_id, project_id, path) {
        ghostex_i18n::tr("Cancel Download")
    } else {
        ghostex_i18n::tr("Download")
    }
}

#[cfg(not(ghostex_web))]
use crate::app::native_docs::download::is_downloading_chat_file as is_downloading;

/// The web version has no file downloads.
#[cfg(ghostex_web)]
fn is_downloading(_machine_id: &str, _project_id: &str, _path: &str) -> bool {
    false
}

/// What a picture saved from its bytes is called, with the ending its bytes call for.
#[cfg(not(ghostex_web))]
fn picture_file_name(image: &Value, format: gpui::ImageFormat) -> String {
    let named = image_file_path(image).unwrap_or_else(|| {
        let name = image["fileName"].as_str().unwrap_or_default();
        if name.is_empty() { "image" } else { name }.to_string()
    });
    let name = named.rsplit(['/', '\\']).next().unwrap_or(&named);
    // Any other dot is part of the name: "Screenshot 10.30".
    const PICTURES: &[&str] = &[
        "png", "jpg", "jpeg", "jfif", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "avif",
        "heic", "heif", "pbm", "pgm", "ppm", "pnm",
    ];
    let ending = std::path::Path::new(name).extension();
    let ending = ending
        .and_then(|ending| ending.to_str())
        .unwrap_or_default();
    if PICTURES.contains(&ending.to_ascii_lowercase().as_str()) {
        return name.to_string();
    }
    let ending = format.mime_type().rsplit('/').next().unwrap_or("png");
    let ending = ending.split('+').next().unwrap_or(ending);
    format!("{name}.{}", if ending == "jpeg" { "jpg" } else { ending })
}

/// Puts a file's right-click menu on an element that shows the file (a picture tile, an
/// attachment); nothing for an element with no file behind it.
pub(super) trait FileMenuExt: Sized {
    fn file_menu(self, path: Option<String>, cx: &Context<NativeChatView>) -> Self;
}

impl FileMenuExt for gpui::Stateful<gpui::Div> {
    fn file_menu(self, path: Option<String>, cx: &Context<NativeChatView>) -> Self {
        use gpui::InteractiveElement as _;
        match path {
            Some(path) => self.on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |chat, event: &MouseDownEvent, window, cx| {
                    chat.file_secondary_press(path.clone(), event, window, cx);
                }),
            ),
            None => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::chat_file_can_download;

    #[test]
    fn documents_and_archives_outside_the_project_have_a_download() {
        for path in [
            "/srv/out/Trip kit.zip",
            "~/Contract.docx",
            "C:\\out\\Setup.exe",
        ] {
            assert!(chat_file_can_download(path, "/srv/project"), "{path}");
        }
        assert!(!chat_file_can_download(
            "/srv/out/scene.blend",
            "/srv/project"
        ));
        assert!(chat_file_can_download(
            "/srv/project/scene.blend",
            "/srv/project"
        ));
    }
}
