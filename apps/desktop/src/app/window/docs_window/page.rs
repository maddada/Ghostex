//! The docs page in the Docs window: ghostex.dev/docs in a browser view of the window's own, with
//! the site's header and menus hidden (docs_page.js), links to other sites sent to the default
//! browser, and the page's address followed so the page list keeps up with links clicked in it.

use super::model::{page_url, route_of_path};
use super::view::{DocsWindowCommand, GpuiDocsWindow};
use crate::app::element::CefSurface;
use crate::app::helpers::cef_parent_native_view;
use crate::cef;
use gpui::{Context, Window};
use serde_json::Value;
use std::rc::Rc;

/// The browser profile the docs page keeps its cookies and cache in.
const DOCS_CEF_PROFILE_ID: &str = "ghostex-docs";
const DOCS_PAGE_SCRIPT: &str = include_str!("docs_page.js");

impl GpuiDocsWindow {
    /// Shows the page the window is at: in the browser view it has, or a new one.
    pub(super) fn show_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = page_url(&self.route, self.section.as_deref());
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| surface.load_url(&url));
            return;
        }
        let external: cef::BrowserPopupOpenHandler = {
            let view = cx.weak_entity();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            Rc::new(move |url: String, _placement| {
                let view = view.clone();
                let mut async_cx = async_cx.clone();
                // Called from inside CEF's message pump: act on the next turn.
                foreground
                    .spawn(async move {
                        let _ = view.update(&mut async_cx, |this, cx| {
                            (this.host)(DocsWindowCommand::OpenExternal(url), cx)
                        });
                    })
                    .detach();
            })
        };
        let created = cef_parent_native_view(window)
            .map_err(|error| error.to_string())
            .and_then(|parent| {
                CefSurface::try_new(
                    "ghostex-gpui-docs-page".to_string(),
                    parent,
                    url,
                    DOCS_CEF_PROFILE_ID.to_string(),
                    0xff00_0000
                        | if self.palette.light {
                            0xffffff
                        } else {
                            0x0e0e0e
                        },
                    false,
                    gpui::transparent_black(),
                    None,
                    true,
                    Some(external),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    cx,
                )
            });
        match created {
            Ok(surface) => {
                let dark = if self.palette.light { "false" } else { "true" };
                surface.read(cx).add_page_script(&format!(
                    "window.__ghostexDocsDark={dark};\n{DOCS_PAGE_SCRIPT}"
                ));
                if let Some(mut bridge) = CefSurface::install_page_bridge(&surface, "", cx) {
                    self._page_bridge = Some(cx.spawn_in(window, async move |this, cx| {
                        while let Some(message) = bridge.next().await {
                            let Ok(message) = serde_json::from_str::<Value>(&message) else {
                                continue;
                            };
                            if message["type"] != "docsAt" {
                                continue;
                            }
                            let Some(route) = message["path"].as_str().and_then(route_of_path)
                            else {
                                continue;
                            };
                            let section = message["hash"].as_str().unwrap_or("").to_string();
                            if this
                                .update(cx, |this, cx| this.page_moved(route, section, cx))
                                .is_err()
                            {
                                return;
                            }
                        }
                    }));
                }
                surface.update(cx, |surface, _| surface.show_when_placed());
                self.surface = Some(surface);
            }
            Err(error) => {
                log::warn!("docs page did not open: {error}");
                self.page_error = Some(
                    "This window couldn't show the docs page. Open ghostex.dev/docs in your browser instead."
                        .to_string(),
                );
            }
        }
    }
}
