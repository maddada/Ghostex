//! A Live page open in the Files view keeps what it typed that its computer does not have yet on
//! this computer's disk, as the page window does: read every couple of seconds while it is open,
//! sent before the page loads there again, removed once the page saved it.
//!
//! SEE-ALSO: app/window/visual_page_modal/kept_draft.rs (the user's decisions, Q548 A and Q571, and
//! the copy itself; the page window and the Files view share its key, so either sends what the
//! other kept).

use std::collections::HashMap;

use gpui::{Context, Entity};

use super::published_page::DocsPageSource;
use crate::app::core::*;
use crate::app::element::cef_surface::*;
use crate::app::window::visual_page_modal::kept_draft::{
    PageCopy, READ_EVERY, index_has, kept_key, read_page, send_kept,
};
use crate::app::window::visual_page_modal::page_id;

/// The key of the copy kept for `source`'s page.
pub(crate) fn page_key(source: &DocsPageSource) -> Option<String> {
    let id = page_id(&source.url)?;
    let machine = source
        .remote_project
        .as_ref()
        .map(|remote| remote.remote_machine_id.as_str());
    Some(kept_key(machine, &id))
}

impl GhostexGpuiApp {
    /// A page document got its page: a copy kept from before is sent first, and the page's
    /// browser waits for it (`native_docs_page_browser_area_url`).
    pub(crate) fn native_docs_send_kept_page_draft(
        &mut self,
        source: &DocsPageSource,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = page_key(source) else {
            return;
        };
        // No copy kept for this page: it loads at once (`KeptIndex`).
        if index_has(&key) == Some(false) {
            return;
        }
        // Looked for off the app's thread; a page with no copy waits only for that read.
        if self.native_docs.page_drafts_sending.contains(&key) {
            return;
        }
        self.native_docs.page_drafts_sending.insert(key.clone());
        let sent = send_kept(
            key.clone(),
            source.url.clone(),
            cx.background_executor().clone(),
        );
        cx.spawn(async move |this, cx| {
            sent.await;
            let _ = this.update(cx, |this, cx| {
                this.native_docs.page_drafts_sending.remove(&key);
                this.native_docs_notify(cx);
            });
        })
        .detach();
    }

    /// Whether the page's browser waits for a copy from before to be sent.
    pub(crate) fn native_docs_page_waits_for_kept_draft(&self, source: &DocsPageSource) -> bool {
        page_key(source).is_some_and(|key| self.native_docs.page_drafts_sending.contains(&key))
    }

    /// Reads what the page in the Files view's page browser has not saved yet, every
    /// `READ_EVERY` while that browser lives. The browser moves between page documents, so each
    /// answer names its page, and the machine comes from the open document showing it.
    pub(crate) fn native_docs_watch_page_drafts(
        &mut self,
        surface: &Entity<CefSurface>,
        cx: &mut Context<Self>,
    ) {
        let surface = surface.downgrade();
        self.native_docs.page_draft_watch = Some(cx.spawn(async move |this, cx| {
            let mut copies: HashMap<String, PageCopy> = HashMap::new();
            loop {
                cx.background_executor().timer(READ_EVERY).await;
                if surface.upgrade().is_none() {
                    return;
                }
                let Some((Some(id), draft)) = read_page(&surface, cx).await else {
                    continue;
                };
                let Ok(key) = this.read_with(cx, |this, _| {
                    this.native_docs
                        .documents
                        .iter()
                        .filter_map(|document| document.page.as_ref())
                        .find(|source| page_id(&source.url).as_deref() == Some(id.as_str()))
                        .and_then(page_key)
                }) else {
                    return;
                };
                let Some(key) = key else {
                    continue;
                };
                let copy = copies
                    .entry(key.clone())
                    .or_insert_with(|| PageCopy::new(key));
                copy.take(draft, cx.background_executor()).await;
            }
        }));
    }
}
