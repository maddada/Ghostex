//! The browser area: HTML files, Excalidraw drawings, video, audio, PDFs, AVIF pictures and fonts
//! need a browser engine, so the Docs page runs in embed mode
//! (`apps/desktop/views/manage/embed.tsx`) as a normal child of the document area, showing that
//! one file.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div};

use super::state::DocsFileKind;
use crate::GhostexGpuiApp;
use crate::app::model::runtime_state::*;

impl GhostexGpuiApp {
    /// The embed page's URL for the open HTML file or drawing, or `None` when another kind of
    /// file (or nothing) is open, which leaves the slot without a page.
    ///
    /// CDXC:Docs 2026-10-26 WHY:
    /// A project switch applies the new project before the next render brings back its Files state (`native_docs_sync_project`), so meanwhile the open file is still the old project's. An address built from both made a throwaway page for a file this project never had open, and with Keep views loaded on that page replaced the one held for the file it did have open.
    pub(crate) fn native_docs_browser_area_url(
        &self,
        snapshot: &crate::GpuiProjectSnapshot,
    ) -> Option<ProjectWorkareaRealRuntimeUrl> {
        let project = self.native_docs.project.as_ref()?;
        if snapshot.active_project_id.as_ref().map(|id| id.0.as_str())
            != Some(project.project_id.as_str())
            || snapshot.in_memory_project_path.as_ref() != Some(&project.project_path)
        {
            return None;
        }
        let document = self.native_docs.active_document()?;
        if !document.kind.uses_browser_area()
            || !crate::app::helpers::web_runtime::web_runtime_available()
        {
            return None;
        }
        // An HTML file waits for gxserver to say whether it is a Ghostex page.
        if document.kind == DocsFileKind::Html
            && document.load != super::state::DocsDocumentLoad::Ready
        {
            return None;
        }
        // A published page, or a Ghostex page file, loads from its gxserver, not through the
        // embed page (`published_page.rs`).
        if document.kind == DocsFileKind::Page || self.native_docs_active_page().is_some() {
            // A copy of its notes kept from before goes to its computer first
            // (page_kept_draft.rs), so the page loads with it.
            if self
                .native_docs_active_page()
                .is_some_and(|source| self.native_docs_page_waits_for_kept_draft(source))
            {
                return None;
            }
            return ProjectWorkareaRealRuntimeUrl::from_authorized_runtime_url(
                self.native_docs_page_surface_url()?,
            );
        }
        let media = match document.kind {
            DocsFileKind::Video => "video",
            DocsFileKind::Audio => "audio",
            DocsFileKind::Pdf => "pdf",
            DocsFileKind::BrowserImage => "image",
            DocsFileKind::Font => "font",
            _ => "",
        };
        let base =
            crate::app::helpers::manage_workarea_runtime_url_from_project_snapshot(snapshot)?;
        ProjectWorkareaRealRuntimeUrl::from_authorized_runtime_url(
            crate::app::helpers::append_url_query_params(
                base.value,
                &[
                    ("embed", "1".to_string()),
                    ("path", document.path.to_string()),
                    // Where its sibling stylesheets, scripts and media load from.
                    (
                        "resourcePath",
                        self.native_docs_resource_path(&document.path),
                    ),
                    ("revision", document.embed_revision.to_string()),
                    ("media", media.to_string()),
                ],
            ),
        )
    }

    /// Creates, replaces or hides the page after the open file changed. The notes list, the
    /// composer and the rename dialog draw over the page, which shows its picture under them
    /// meanwhile (`app/element/page_cover.rs`).
    pub(crate) fn native_docs_sync_browser_area(&mut self, cx: &mut Context<Self>) {
        let key = self
            .native_docs
            .active_document()
            .filter(|document| document.kind.uses_browser_area())
            .map(|document| {
                // Annotate is not part of it: the page switches it without reloading.
                (document.path.clone(), document.embed_revision)
            });
        if self.native_docs.browser_area_key.as_ref() == Some(&key) {
            return;
        }
        self.native_docs.browser_area_key = Some(key);
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |this, cx| {
                this.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
                this.prune_project_workarea_runtime_cef_surfaces_for_current_gates(cx);
                this.update_project_workarea_runtime_cef_surface_visibility(cx);
                this.native_docs_apply_pending_html_scroll(cx);
            });
        });
    }

    /// The page, placed in the document area once it exists.
    pub(crate) fn render_native_docs_browser_area(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slot = ProjectWorkareaCefSurfaceSlotKey::Manage;
        let page_id = self
            .native_docs_active_page()
            .and_then(|page| crate::app::window::visual_page_modal::page_id(&page.url));
        self.native_docs.change_box.keep_for(page_id.as_deref());
        let surface = self.project_workarea_runtime_cef_surface_for_render(slot)?;
        let page = self
            .render_project_workarea_runtime_cef_surface(slot, surface, cx)
            .into_any_element();
        let Some(change_box) = self.native_docs.change_box.shown() else {
            return Some(page);
        };
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().w_full().child(page))
                .child(change_box)
                .into_any_element(),
        )
    }
}
