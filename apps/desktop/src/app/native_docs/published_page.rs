//! A page an agent published in chat (`ghostex show`) opened in the Files view, which Settings >
//! Chat > Open Ghostex pages in can choose instead of the floating page window: a document with no
//! file behind it whose browser area loads the page from the gxserver that serves it.
//!
//! CDXC:SessionChat 2026-10-24 WHY:
//! The page is the agent's own HTML, so it never runs inside the Files view's embed page and never gets that page's file bridge (`postManageFilesRequest`, which the bridged load handler installs into whatever the browser loads). Its browser is made the way the floating page window makes its own: no bridge, links sent to the reader's browser. Its answers go back as they do from the floating window: the page posts them to its own `/visual/<id>/answers` route and gxserver queues them for the session that published it.
//! SEE-ALSO: apps/desktop/src/app/visual_page_modal_lifecycle.rs (the setting), apps/desktop/src/app/window/visual_page_modal.rs (the floating window's browser), server/src/visual_pages/serve.rs (`?gx-page-script=1`).

use std::rc::Rc;
use std::time::Duration;

use gpui::{Context, Entity};
use serde_json::{Value, json};

use super::state::{DocsDocument, DocsDocumentLoad, DocsFileKind};
use crate::app::core::*;
use crate::app::element::cef_surface::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::manage_docs::files_bridge::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::open_link_outside::LinkIn;
use crate::app::page_change_box::{ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost};
use crate::app::pending_actions::PageSentFrom;
use crate::cef;
use crate::prelude::*;

/// Where page documents live; never read from or written to disk.
pub(crate) const PAGE_DOCUMENT_ROOT: &str = ".ghostex-page";

pub(crate) fn is_page_path(path: &str) -> bool {
    path.starts_with(&format!("{PAGE_DOCUMENT_ROOT}/"))
}

/// Where a page document's page is served from.
#[derive(Clone, Debug)]
pub(crate) struct DocsPageSource {
    /// The page's address on its gxserver (a remote machine's already resolved for this computer).
    pub(crate) url: String,
    /// The remote machine whose session published it, `None` for this computer's.
    pub(crate) remote_project: Option<GpuiRemoteProjectReference>,
}

/// A page waiting for the Files view to sync to the current project.
#[derive(Clone, Debug)]
pub(crate) struct DocsPendingPage {
    pub(crate) source: DocsPageSource,
    pub(crate) title: String,
    /// The chat whose card opened it.
    pub(crate) origin: Option<ghostex_gx_core::SessionKey>,
}

impl PageChangeHost for GhostexGpuiApp {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.native_docs.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, cx: &mut Context<Self>) {
        if let Some(surface) = self
            .native_docs
            .page_surface
            .as_ref()
            .and_then(gpui::WeakEntity::upgrade)
        {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&state.script())
            });
        }
    }

    fn close_asked_page(&mut self, cx: &mut Context<Self>) {
        let url = self.native_docs.change_box.page_url().to_string();
        self.native_docs_close_asked_page(&url, cx);
    }
}

impl GhostexGpuiApp {
    /// Opens the page as a document (or selects it when it is already open). Waits for the
    /// project's files when Docs has not synced to the current project yet.
    pub(crate) fn native_docs_open_page(&mut self, page: DocsPendingPage, cx: &mut Context<Self>) {
        let current = self.native_docs_project();
        if current.is_none() || self.native_docs.project != current {
            self.native_docs.pending_page = Some(page);
            self.native_docs_notify(cx);
            return;
        }
        let Some(id) = crate::app::window::visual_page_modal::page_id(&page.source.url) else {
            return;
        };
        let path = format!("{PAGE_DOCUMENT_ROOT}/{id}.html");
        self.native_docs_send_kept_page_draft(&page.source, cx);
        match self.native_docs.document_mut(&path) {
            Some(document) => {
                document.page = Some(page.source);
                document.origin_session = page.origin;
            }
            None => {
                let mut document = DocsDocument::new(path.clone(), page.title);
                document.kind = DocsFileKind::Page;
                document.page = Some(page.source);
                document.origin_session = page.origin;
                document.load = DocsDocumentLoad::Ready;
                self.native_docs.documents.push(document);
            }
        }
        self.native_docs_record_history_visit(&path, cx);
        self.native_docs.active = Some(path);
        self.native_docs_close_drawer(cx);
        self.native_docs_notify(cx);
    }

    /// The open document's page, when the open document is a published page or a Ghostex page
    /// file (`native_docs_open_page_file`).
    pub(crate) fn native_docs_active_page(&self) -> Option<&DocsPageSource> {
        let document = self.native_docs.active_document()?;
        matches!(document.kind, DocsFileKind::Page | DocsFileKind::Html)
            .then_some(document.page.as_ref())
            .flatten()
    }

    /// An HTML file being opened: asks the project's gxserver whether it is a Ghostex page
    /// (`<meta name="ghostex-page" content="v2">`) and, when it is, shows the page gxserver serves
    /// for it, with the page kit, instead of the file as it is. Any other HTML file opens as before.
    ///
    /// CDXC:SessionChat 2026-11-06 SEE-ALSO:
    /// The user's decision is on server/src/visual_pages/file_page.rs, which decides what a page file is and which session it answers to.
    pub(crate) fn native_docs_open_page_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let request = self.native_docs_request("openPage", json!({ "path": path }));
        let additional_docs_folders =
            gpui_manage_additional_docs_folders_text(&self.sidebar_runtime_settings_snapshot);
        let remote = self.native_docs_remote_target();
        let generation = self.native_docs.generation;
        let background = cx.background_executor().clone();
        let path = path.to_string();
        cx.spawn(async move |this, cx| {
            let answer = background
                .spawn(async move {
                    let mut params = json!({
                        "action": "openPage",
                        "additionalDocsFolders": additional_docs_folders,
                        "path": request["path"],
                        "projectId": request["projectId"],
                        "requestId": request["requestId"],
                        "scope": "project",
                    });
                    let timeout = Duration::from_secs(15);
                    match remote {
                        Some((reference, target)) => {
                            let target = target.ok_or_else(|| {
                                "Reconnect the remote machine to open its files.".to_string()
                            })?;
                            params["projectId"] = Value::String(reference.project_id.clone());
                            let response = gpui_remote_gxserver_rpc_result(
                                &target,
                                "/api/runProjectDocsAction",
                                &params,
                                timeout,
                            )?;
                            Ok::<_, String>((
                                format!("http://127.0.0.1:{}", target.local_port),
                                Some(reference),
                                response,
                            ))
                        }
                        None => Ok((
                            format!(
                                "http://{GPUI_GXSERVER_LOCAL_API_HOST}:{}",
                                gpui_local_gxserver_api_port()
                            ),
                            None,
                            gpui_gxserver_rpc_result(
                                "/api/runProjectDocsAction",
                                &params,
                                timeout,
                            )?,
                        )),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.native_docs.generation != generation {
                    return;
                }
                // A gxserver that cannot tell (an older one, or one that could not be reached)
                // shows the file as it is, as before.
                let page = answer.ok().and_then(|(base, remote_project, response)| {
                    let link = response["page"]["path"]
                        .as_str()
                        .filter(|link| link.starts_with('/'))?;
                    Some(DocsPageSource {
                        url: format!("{base}{link}"),
                        remote_project,
                    })
                });
                if let Some(source) = &page {
                    this.native_docs_send_kept_page_draft(source, cx);
                }
                let Some(document) = this.native_docs.document_mut(&path) else {
                    return;
                };
                document.page = page;
                document.html_annotate &= document.page.is_none();
                document.embed_revision += 1;
                document.load = DocsDocumentLoad::Ready;
                this.native_docs_notify(cx);
            });
        })
        .detach();
    }

    /// The address the browser area loads for the open page: with the page script and the app's
    /// theme (`visual_page_reader_url`).
    pub(crate) fn native_docs_page_browser_area_url(&self) -> Option<String> {
        let light = CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed);
        crate::app::visual_page_modal_lifecycle::visual_page_reader_url(
            &self.native_docs_active_page()?.url,
            light,
        )
    }

    /// The address the Files view's own browser loads the open page from: the reader's address
    /// asking the page for no Dark / Light switch, which the header's ⋯ menu holds instead
    /// (`native_docs_show_page_theme_menu`). Open in browser keeps the switch on the page.
    pub(crate) fn native_docs_page_surface_url(&self) -> Option<String> {
        let url = self.native_docs_page_browser_area_url()?;
        let (base, fragment) = url.split_once('#').unwrap_or((url.as_str(), ""));
        let base = crate::app::window::visual_page_modal::with_theme_menu_query(base);
        let sep = if base.contains('?') { '&' } else { '?' };
        let base = format!("{base}{sep}gx-surface=files_view");
        Some(if fragment.is_empty() {
            base
        } else {
            format!("{base}#{fragment}")
        })
    }

    /// The browser that shows the open page in the Files view's browser area: the page and
    /// nothing of the app, in the floating page window's own browser profile. A link the page
    /// opens goes where a chat link opens (`open_visual_page_link`), routed by the machine the page came from.
    pub(crate) fn native_docs_create_page_surface(
        &mut self,
        surface_id: String,
        parent_ns_view: *mut std::ffi::c_void,
        url: String,
        background: gpui::Hsla,
        page_load_end_handler: cef::PageLoadEndHandler,
        cx: &mut Context<Self>,
    ) -> Result<Entity<CefSurface>, String> {
        let remote_project = self
            .native_docs_active_page()
            .and_then(|page| page.remote_project.clone());
        let popup_open_handler: cef::BrowserPopupOpenHandler = {
            let app = cx.weak_entity();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            Rc::new(move |requested_url, placement| {
                let app = app.clone();
                let remote_project = remote_project.clone();
                let mut async_cx = async_cx.clone();
                // Run on the next turn: this is called from inside CEF's message pump.
                foreground
                    .spawn(async move {
                        let _ = app.update(&mut async_cx, |this, cx| {
                            if placement == cef::BrowserPopupPlacement::DefaultBrowser {
                                this.open_page_link_outside(
                                    LinkIn::App,
                                    &requested_url,
                                    remote_project.as_ref(),
                                    cx,
                                );
                                return;
                            }
                            this.open_visual_page_link(requested_url, remote_project, cx);
                        });
                    })
                    .detach();
            })
        };
        // Made hidden and shown only by a paint that placed it, so no frame from before its real
        // size is seen (CDXC:SessionChat 2026-11-11 WHY in element/cef_surface.rs
        // `show_when_placed`). The Files view shows it once it loaded, through `set_visible`.
        let surface = CefSurface::try_new(
            surface_id,
            parent_ns_view,
            url,
            crate::app::window::visual_page_modal::VISUAL_PAGE_CEF_PROFILE_ID.to_string(),
            pane_prepaint_background_color(),
            false,
            background,
            None,
            false,
            Some(popup_open_handler),
            None,
            None,
            None,
            None,
            None,
            Some(page_load_end_handler),
            None,
            None,
            cx,
        )?;
        surface.update(cx, |surface, _| surface.show_when_placed());
        self.native_docs.page_surface = Some(surface.downgrade());
        self.native_docs_watch_page_drafts(&surface, cx);
        // Dictate starts only while this browser shows a page in the Files view, in a Ghostex
        // window the reader is using (app/page_dictation.rs).
        let shown: crate::app::page_dictation::PageShown = {
            let app = cx.weak_entity();
            let page = surface.downgrade();
            Rc::new(move |cx| {
                cx.active_window().is_some()
                    && page
                        .upgrade()
                        .is_some_and(|page| page.read(cx).is_visible())
                    && app
                        .read_with(cx, |app, _| app.native_docs_active_page().is_some())
                        .unwrap_or(false)
            })
        };
        let (page_url, page_machine_id) = self
            .native_docs_active_page()
            .map(|page| {
                (
                    page.url.clone(),
                    page.remote_project
                        .as_ref()
                        .map(|remote| remote.remote_machine_id.clone()),
                )
            })
            .unwrap_or_default();
        let change_sent: Rc<dyn Fn(&mut App)> = {
            let app = cx.weak_entity();
            let url = page_url.clone();
            Rc::new(move |cx| {
                let _ = app.update(cx, |this, cx| this.native_docs_close_asked_page(&url, cx));
            })
        };
        let show_again: Rc<dyn Fn(&mut App)> = {
            let app = cx.weak_entity();
            let (url, machine_id) = (page_url.clone(), page_machine_id.clone());
            Rc::new(move |cx| {
                let _ = app.update(cx, |this, cx| {
                    this.native_docs_show_page_again(&url, machine_id.clone(), cx)
                });
            })
        };
        let ask_changes: Rc<dyn Fn(&serde_json::Value, &mut gpui::App)> = {
            let app = cx.weak_entity();
            let url = page_url.clone();
            Rc::new(move |message, cx| {
                let _ = app.update(cx, |this, cx| {
                    this.native_docs_take_change_box_message(&url, message, cx)
                });
            })
        };
        self.native_docs.page_dictation = crate::app::page_dictation::PageDictation::attach(
            &surface,
            shown,
            page_url,
            page_machine_id,
            change_sent,
            show_again,
            ask_changes,
            cx,
        );
        Ok(surface)
    }

    /// The open page's "Ask for changes" (app/page_change_box.rs).
    fn native_docs_take_change_box_message(
        &mut self,
        url: &str,
        message: &serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self
            .native_docs_active_page()
            .filter(|page| page.url == url)
            .cloned()
        else {
            return;
        };
        let Some(id) = crate::app::window::visual_page_modal::page_id(&page.url) else {
            return;
        };
        let machine_id = page
            .remote_project
            .as_ref()
            .map(|remote| remote.remote_machine_id.clone());
        let title = message["title"].as_str().map(str::trim).unwrap_or_default();
        let page = ChangePage {
            id,
            url: page.url.clone(),
            remote: machine_id
                .as_deref()
                .and_then(|machine_id| self.gpui_remote_gxserver_request_target(machine_id)),
            machine_id,
            title: if title.is_empty() { "Page" } else { title }.to_string(),
            sent_from: self.native_docs_page_sent_from(&page.url, page.remote_project.as_ref(), cx),
        };
        crate::app::page_change_box::take_page_message(self, page, message, cx);
    }

    fn native_docs_page_sent_from(
        &self,
        url: &str,
        remote: Option<&GpuiRemoteProjectReference>,
        cx: &Context<Self>,
    ) -> PageSentFrom {
        let app = cx.weak_entity();
        let url = url.to_string();
        let machine_id = remote.map(|remote| remote.remote_machine_id.clone());
        PageSentFrom::Page(Rc::new(move |cx| {
            let _ = app.update(cx, |this, cx| {
                this.native_docs_show_page_again(&url, machine_id.clone(), cx)
            });
        }))
    }

    /// Undo on what the page at `url` sent: it opens again, or is loaded again where it is still
    /// open, as it says there that it was sent.
    fn native_docs_show_page_again(
        &mut self,
        url: &str,
        machine_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .native_docs_active_page()
            .is_some_and(|page| page.url == url)
            && let Some(surface) = self
                .native_docs
                .page_surface
                .as_ref()
                .and_then(|page| page.upgrade())
        {
            surface.update(cx, |surface, _| surface.reload());
            return;
        }
        let remote = machine_id.map(|remote_machine_id| GpuiRemoteProjectReference {
            remote_machine_id,
            project_id: String::new(),
        });
        self.open_linked_visual_page(url.to_string(), remote, cx);
    }

    /// Closes the page at `url`, which the reader just asked to be changed.
    fn native_docs_close_asked_page(&mut self, url: &str, cx: &mut Context<Self>) {
        let open = self
            .native_docs
            .documents
            .iter()
            .find(|document| document.page.as_ref().is_some_and(|page| page.url == url))
            .map(|document| document.path.to_string());
        if let Some(path) = open {
            self.native_docs_close(&path, cx);
        }
    }
}
