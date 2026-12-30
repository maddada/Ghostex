//! Opening and saving a file from the browser: the computer hands out a link to the one file.

use std::rc::Rc;

use ghostex_i18n::tr;
use gpui::{Context, Task, Window};
use serde_json::{Value, json};
use wasm_bindgen::JsCast as _;

use super::groups::Item;
use super::model::LibraryPage;
use crate::app::sound_player::{SoundData, SoundFailure};

impl LibraryPage {
    pub(super) fn open_file(
        &mut self,
        item: &Rc<Item>,
        _machine: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tab opens while the press still counts as the reader's, or the browser blocks it.
        let tab = web_sys::window()
            .and_then(|window| {
                window
                    .open_with_url_and_target("about:blank", "_blank")
                    .ok()
            })
            .flatten();
        let Some(tab) = tab else {
            return;
        };
        self.with_link(item, window, cx, move |link| match link {
            Ok(link) => {
                let _ = tab.location().set_href(link);
            }
            Err(_) => {
                let _ = tab.close();
            }
        });
    }

    pub(super) fn download(
        &mut self,
        item: &Rc<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = item.name.clone();
        self.with_link(item, window, cx, move |link| {
            let element = web_sys::window()
                .and_then(|window| window.document())
                .and_then(|document| document.create_element("a").ok())
                .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
            if let (Ok(link), Some(element)) = (link, element) {
                let _ = element.set_attribute("href", &format!("{link}?raw=1"));
                let _ = element.set_attribute("download", &name);
                element.click();
            }
        });
    }

    /// Asks for the file's link, and says why when there is none.
    fn with_link(
        &mut self,
        item: &Rc<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&Result<String, String>) + 'static,
    ) {
        let Some(project) = self.project_for(&self.machine_of(item), item, cx) else {
            return;
        };
        let session = item.session_id.clone().unwrap_or_default();
        let path = item.path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let link = link_to(&project.id, &session, &path).await;
            run(&link);
            if let Err(why) = link {
                let _ = this.update_in(cx, |page, window, cx| {
                    page.with_app(window, cx, move |app, _, cx| {
                        app.dispatch_gpui_workspace_action_toast(
                            "warning",
                            tr("Could not open the file"),
                            &why,
                            cx,
                        );
                    });
                });
            }
        })
        .detach();
    }

    /// A browser shows no folders.
    pub(super) fn reveal(&mut self, _path: String, _: &mut Window, _: &mut Context<Self>) {}

    pub(super) fn open_folder(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    pub(super) fn fetch_sound(
        &mut self,
        machine: String,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Task<Result<SoundData, SoundFailure>> {
        let Some(project) = self.project_for(&machine, item, cx) else {
            return Task::ready(Err(SoundFailure::Unreachable));
        };
        crate::app::chat_sounds::session_chat_sound(
            project.id,
            item.session_id.clone().unwrap_or_default(),
            item.path.clone(),
            false,
            cx,
        )
    }
}

/// The address of the link to one file: pictures, films, sounds and PDFs have one, and what a
/// browser shows as text or as a page has the other.
async fn link_to(project_id: &str, session_id: &str, path: &str) -> Result<String, String> {
    let base = crate::app::gx_store::web_transport::current_endpoint()
        .map(|endpoint| endpoint.base_url)
        .ok_or_else(|| tr("Ghostex is not connected yet.").to_string())?;
    let mut why = tr("A browser can't show this kind of file.").to_string();
    for (action, field) in [("openSessionFileLink", "filePath"), ("browserLink", "path")] {
        let params = json!({
            "action": action, "projectId": project_id, "sessionId": session_id, field: path,
        });
        let answer = crate::app::gx_store::gx_rpc(None, "/api/runProjectDocsAction", params).await;
        match answer {
            Ok(answer) => match answer["linkPath"].as_str() {
                Some(link) if link.starts_with('/') => return Ok(format!("{base}{link}")),
                _ => {
                    if let Some(said) = answer.get("error").and_then(Value::as_str) {
                        why = said.to_string();
                    }
                }
            },
            Err(error) => why = error.message,
        }
    }
    Err(why)
}
