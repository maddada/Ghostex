//! What a gallery item's file offers: Copy Path, Show in Folder on the computer it is on, and
//! Download everywhere else.

use std::time::Duration;

use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, ClipboardItem, Context, IntoElement as _, ParentElement as _, Styled as _, px,
};
use gpui_component::h_flex;
use serde_json::json;

use super::model::{GalleryItem, MediaGenPage};
use super::sound::file_bytes;
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::window::native_modal_kit::{ModalButtonTone, ModalPalette};

const FILE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

impl MediaGenPage {
    pub(super) fn render_file_actions(
        &self,
        p: &ModalPalette,
        item: &GalleryItem,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let path = item.file_path.clone().filter(|path| !path.is_empty())?;
        let elsewhere = (self.main_state != "here").then(|| self.main_name.clone());
        let show_or_download = match self.file_here(item) {
            #[cfg(not(ghostex_web))]
            Some(file) => self.action_button(
                p,
                "mg-show-in-folder",
                tr("Show in Folder"),
                ModalButtonTone::Neutral,
                false,
                move |this: &mut Self, _, cx| {
                    if let Err(error) = crate::app::helpers::gpui_reveal_path_in_finder(&file) {
                        this.file_note(Err(error), cx);
                    }
                },
                cx,
            ),
            _ => {
                let item = item.clone();
                self.action_button(
                    p,
                    "mg-download",
                    if self.downloading {
                        tr("Downloading...")
                    } else {
                        tr("Download")
                    },
                    ModalButtonTone::Neutral,
                    self.downloading,
                    move |this: &mut Self, _, cx| this.download_item(&item, cx),
                    cx,
                )
            }
        };
        Some(
            h_flex()
                .gap(px(8.0))
                .flex_wrap()
                .child(show_or_download)
                .child(self.action_button(
                    p,
                    "mg-copy-path",
                    ghostex_gx_core::copy_path::copy_path_button(elsewhere.as_deref()),
                    ModalButtonTone::Neutral,
                    false,
                    move |this: &mut Self, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                        let words =
                            ghostex_gx_core::copy_path::copied_path_notice(elsewhere.as_deref())
                                .unwrap_or_else(|| tr("Copied file path.").to_string());
                        this.file_note(Ok(words), cx);
                    },
                    cx,
                ))
                .into_any_element(),
        )
    }

    fn file_note(&mut self, note: Result<String, String>, cx: &mut Context<Self>) {
        self.copied_note = Some(match note {
            Ok(words) => (true, words),
            Err(words) => (false, words),
        });
        cx.notify();
    }

    fn download_item(&mut self, item: &GalleryItem, cx: &mut Context<Self>) {
        let (id, name) = (
            item.id.clone(),
            item.file_name.clone().unwrap_or_else(|| item.id.clone()),
        );
        self.downloading = true;
        self.copied_note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc_with_timeout(
                None,
                "/api/readMediaFile",
                json!({ "id": id }),
                FILE_TIMEOUT,
            )
            .await;
            let saved = match answer {
                Err(error) => Err(error.message),
                Ok(answer) => match file_bytes(&answer) {
                    None => Err(tr("The file couldn't be read.").to_string()),
                    Some(bytes) => {
                        let mime = answer["mimeType"].as_str().unwrap_or_default().to_string();
                        cx.background_executor()
                            .spawn(async move { save(&name, &mime, &bytes) })
                            .await
                    }
                },
            };
            let _ = this.update(cx, |page, cx| {
                page.downloading = false;
                page.file_note(saved, cx);
            });
        })
        .detach();
    }
}

/// Saves to this computer's Downloads folder, never over a file that is there.
#[cfg(not(ghostex_web))]
fn save(name: &str, _mime: &str, bytes: &[u8]) -> Result<String, String> {
    use std::io::Write as _;
    use std::path::Path;

    let home = crate::app::helpers::gpui_home_dir();
    let downloads = home.join("Downloads");
    let folder = if downloads.is_dir() { downloads } else { home };
    // Another computer named it: only its last part counts.
    let name = Path::new(name).file_name().and_then(|name| name.to_str());
    let name = Path::new(name.unwrap_or("media"));
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ending = name
        .extension()
        .map(|ending| format!(".{}", ending.to_string_lossy()))
        .unwrap_or_default();
    for copy in 1..100 {
        let shown = if copy == 1 {
            format!("{stem}{ending}")
        } else {
            format!("{stem} ({copy}){ending}")
        };
        let mut file = match std::fs::File::create_new(folder.join(&shown)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        };
        file.write_all(bytes).map_err(|error| error.to_string())?;
        return Ok(tr_args(
            "Saved to {folder}",
            &[("folder", &folder.join(&shown).to_string_lossy())],
        ));
    }
    Err(tr("The Downloads folder already has many copies of this file.").to_string())
}

/// Hands the bytes to the browser as a download.
#[cfg(ghostex_web)]
fn save(name: &str, mime: &str, bytes: &[u8]) -> Result<String, String> {
    use wasm_bindgen::JsCast as _;

    let failed = |_: wasm_bindgen::JsValue| tr("The browser didn't take the file.").to_string();
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob =
        web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).map_err(failed)?;
    let address = web_sys::Url::create_object_url_with_blob(&blob).map_err(failed)?;
    let link = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.create_element("a").ok())
        .and_then(|link| link.dyn_into::<web_sys::HtmlElement>().ok())
        .ok_or_else(|| tr("The browser didn't take the file.").to_string())?;
    link.set_attribute("href", &address).map_err(failed)?;
    link.set_attribute("download", name).map_err(failed)?;
    link.click();
    let _ = web_sys::Url::revoke_object_url(&address);
    Ok(tr_args("Downloaded {name}", &[("name", name)]))
}
