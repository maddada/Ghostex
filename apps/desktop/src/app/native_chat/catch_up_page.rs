//! The Live page Catch up shows inside its centered card (inbox_catch_up.rs): the page itself, a
//! browser view placed in the card, to read, scroll and answer there. The GPUI web build has its
//! own copy of this file (apps/gpui-web/src/app/native_chat/catch_up_page.rs), a frame over its
//! canvas.
//!
//! CDXC:Coordinators 2026-12-08 WHY:
//! The page is made the way the Files view makes a published page (native_docs/published_page.rs):
//! the floating page window's own browser profile, no bridge into the app, `?gx-page-script=1` for
//! its picture viewer and scroll memory, and answers the page posts to its own gxserver route. A
//! browser view is a native view drawn above everything GPUI paints in the window, so it lives
//! only while the card shows it: it is dropped when the card moves to another card, closes, or
//! the chat's pane is hidden, never left behind at its last place.

use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div,
};
use serde_json::json;

use super::state::NativeChatView;
use crate::app::element::CefSurface;

/// The page Catch up shows now, once its browser is made.
#[derive(Default)]
pub(super) struct CatchUpPage {
    url: String,
    surface: Option<Entity<CefSurface>>,
    /// Making the browser is on its way (the next turn of the loop).
    making: bool,
    /// The browser could not be made; the card shows the page's picture instead.
    failed: bool,
}

/// `url` as the card loads it: the app's theme, and the page script the floating window adds.
fn page_url(url: &str, light: bool) -> String {
    let base = url.split('#').next().unwrap_or(url);
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let query = if query.split('&').any(|pair| pair == "gx-page-script=1") {
        query.to_string()
    } else if query.is_empty() {
        "gx-page-script=1".to_string()
    } else {
        format!("{query}&gx-page-script=1")
    };
    let theme = if light { "light" } else { "dark" };
    format!("{path}?{query}#gx-theme={theme}")
}

impl NativeChatView {
    /// The page at `url` for the card, `None` while its browser is being made or could not be
    /// (the card shows the page's picture meanwhile).
    pub(super) fn catch_up_page_element(
        &mut self,
        url: &str,
        light: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.board.catch_up_page.url != url {
            self.drop_catch_up_page(cx);
            self.board.catch_up_page.url = url.to_string();
        }
        let page = &mut self.board.catch_up_page;
        if let Some(surface) = &page.surface {
            return Some(
                div()
                    .id("inbox-catch-up-page")
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(surface.clone())
                    .into_any_element(),
            );
        }
        if page.failed || page.making {
            return None;
        }
        let Some(parent) = self.drawn_native_view else {
            return None;
        };
        page.making = true;
        let load = page_url(url, light);
        let wanted = url.to_string();
        // Made on the next turn of the loop: making a browser waits for Chromium, and this runs
        // while the card is drawn.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| {
                let page = &mut this.board.catch_up_page;
                if page.url != wanted || !page.making {
                    return;
                }
                page.making = false;
                let chat = cx.weak_entity();
                let async_cx = cx.to_async();
                let foreground = cx.foreground_executor().clone();
                // A link the page opens goes where the chat's links go.
                let links: crate::cef::BrowserPopupOpenHandler =
                    std::rc::Rc::new(move |href, _| {
                        let chat = chat.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                let _ = chat.update(&mut async_cx, |chat, cx| {
                                    chat.invoke(
                                        json!({"type": "openMarkdownLink", "href": href, "external": true}),
                                        cx,
                                    );
                                });
                            })
                            .detach();
                    });
                match CefSurface::try_new(
                    "ghostex-gpui-catch-up-page".to_string(),
                    parent,
                    load,
                    crate::app::window::visual_page_modal::VISUAL_PAGE_CEF_PROFILE_ID.to_string(),
                    crate::app::helpers::pane_prepaint_background_color(),
                    false,
                    gpui::transparent_black(),
                    None,
                    false,
                    Some(links),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    cx,
                ) {
                    Ok(surface) => {
                        CefSurface::hold_until_first_paint(&surface, cx);
                        surface.update(cx, |surface, _| {
                            surface.show_when_placed();
                            surface.set_visible(true);
                        });
                        this.board.catch_up_page.surface = Some(surface);
                    }
                    Err(error) => {
                        crate::support_logs::append_always(
                            crate::support_logs::GpuiSupportLog::AppModal,
                            "gpui.catchUp.pageFailed",
                            json!({ "error": error }),
                        );
                        this.board.catch_up_page.failed = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Takes the page's browser down (the card moved on, closed, or the pane hid): its view
    /// leaves the screen at once, and the browser goes with the entity.
    pub(super) fn drop_catch_up_page(&mut self, cx: &mut Context<Self>) {
        let page = std::mem::take(&mut self.board.catch_up_page);
        if let Some(surface) = page.surface {
            surface.update(cx, |surface, _| surface.set_visible(false));
        }
    }
}
