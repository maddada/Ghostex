//! What a gallery item's file offers: Download (native_docs/download.rs), Copy Path, and Show in
//! Folder on the computer it is on.

use std::rc::Rc;
use std::time::Duration;

use ghostex_i18n::tr;
#[cfg(ghostex_web)]
use ghostex_i18n::tr_args;
use gpui::{
    AnyElement, ClipboardItem, Context, IntoElement as _, ParentElement as _, Styled as _, px,
};
use gpui_component::h_flex;
use serde_json::json;

use super::model::{GalleryItem, MediaGenPage};
use super::sound::file_bytes;
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::helpers::download_button::DownloadPress;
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
        #[cfg(not(ghostex_web))]
        let show = self.file_here(item).map(|file| {
            self.action_button(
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
            )
        });
        #[cfg(ghostex_web)]
        let show: Option<AnyElement> = None;
        let wanted = item.clone();
        let download = self.action_button(
            p,
            "mg-download",
            if self.downloading {
                tr("Downloading...")
            } else {
                tr("Download")
            },
            ModalButtonTone::Neutral,
            self.downloading,
            move |this: &mut Self, _, cx| this.download_item(&wanted, cx),
            cx,
        );
        Some(
            h_flex()
                .gap(px(8.0))
                .flex_wrap()
                .child(download)
                .children(show)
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

    /// The Download button on an item's card, for one with a file.
    pub(super) fn item_download_press(
        &self,
        item: &GalleryItem,
        cx: &Context<Self>,
    ) -> Option<DownloadPress> {
        item.file_path.as_ref().filter(|path| !path.is_empty())?;
        let (page, item) = (cx.weak_entity(), item.clone());
        Some(DownloadPress {
            label: Rc::new(|| tr("Download")),
            press: Rc::new(move |cx| {
                let _ = page.update(cx, |page, cx| page.download_item(&item, cx));
            }),
        })
    }

    fn download_item(&mut self, item: &GalleryItem, cx: &mut Context<Self>) {
        #[cfg(not(ghostex_web))]
        if let Some(file) = self.file_here(item) {
            let key = format!("media-gen\n{}", item.id);
            let _ = self
                .app
                .update(cx, |app, cx| app.start_local_copy(key, file, cx));
            return;
        }
        if self.downloading {
            return;
        }
        let id = item.id.clone();
        let name = item.file_name.clone().or_else(|| {
            let path = item.file_path.as_deref()?;
            path.rsplit(['/', '\\']).next().map(str::to_string)
        });
        let name = name.unwrap_or_else(|| item.id.clone());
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
            let _ = this.update(cx, |page, cx| {
                page.downloading = false;
                cx.notify();
                let bytes = answer.map_err(|error| error.message).and_then(|answer| {
                    let bytes = file_bytes(&answer)
                        .ok_or_else(|| tr("The file couldn't be read.").to_string())?;
                    let mime = answer["mimeType"].as_str().unwrap_or_default().to_string();
                    Ok((bytes, mime))
                });
                page.keep_download(name, bytes, cx);
            });
        })
        .detach();
    }

    /// Saves what came in Downloads; the app's toast says where, or what went wrong.
    #[cfg(not(ghostex_web))]
    fn keep_download(
        &mut self,
        name: String,
        came: Result<(Vec<u8>, String), String>,
        cx: &mut Context<Self>,
    ) {
        let _ = self.app.update(cx, |app, cx| match came {
            Ok((bytes, _)) => app.save_to_downloads(name, bytes, cx),
            Err(error) => app.download_failed_toast(&error, cx),
        });
    }

    #[cfg(ghostex_web)]
    fn keep_download(
        &mut self,
        name: String,
        came: Result<(Vec<u8>, String), String>,
        cx: &mut Context<Self>,
    ) {
        self.file_note(
            came.and_then(|(bytes, mime)| save(&name, &mime, &bytes)),
            cx,
        );
    }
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
